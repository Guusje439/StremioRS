use crate::addon::AddonTransport;
use crate::catalog::{Catalog, CatalogItem};
use crate::library::{now_iso8601_utc, LibraryItem};
use crate::meta::{parse_stremio_protocol_uri, MetaDetail, Stream, Subtitle};
use crate::storage::{
    default_state_path, load_state, save_state, AppPreferences, BackdropPreference, PersistedState,
    ThemePreference,
};
use crate::stremio_api::{StremioApiClient, StremioCredentials};
use anyhow::Result;
use parking_lot::RwLock;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::runtime::Handle;
use tokio::task::JoinSet;
use tracing::{error, info, warn};

#[derive(Debug, Clone)]
pub struct AppState {
    pub loading: bool,
    pub status: String,
    pub error: Option<String>,
    /// Incremented only when visible page content or active view changes (not pure status/loading ticks).
    pub content_rev: u64,
    pub credentials: StremioCredentials,
    pub preferences: AppPreferences,
    pub addons: Vec<AddonTransport>,
    /// Addon requested by an external `stremio://` link, awaiting the user's approval.
    pub pending_addon: Option<AddonTransport>,
    pub catalogs: Vec<Catalog>,
    pub discover_catalogs: Vec<Catalog>,
    pub discover_type: String,
    pub discover_catalog_id: Option<String>,
    pub discover_genre: Option<String>,
    pub discover_preview: Option<CatalogItem>,
    pub library_filter: String,
    pub search_catalogs: Vec<Catalog>,
    pub selected_meta: Option<MetaDetail>,
    pub selected_season: Option<i32>,
    pub selected_video_id: Option<String>,
    pub selected_streams: Vec<Stream>,
    pub selected_subtitles: Vec<Subtitle>,
    pub active_stream: Option<Stream>,
    pub library: Vec<LibraryItem>,
    pub search_query: String,
    pub active_view: View,
    pub nav_history: Vec<View>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            loading: false,
            status: String::new(),
            error: None,
            content_rev: 1,
            credentials: StremioCredentials::default(),
            preferences: AppPreferences::default(),
            addons: Vec::new(),
            pending_addon: None,
            catalogs: Vec::new(),
            discover_catalogs: Vec::new(),
            discover_type: "movie".to_string(),
            discover_catalog_id: None,
            discover_genre: None,
            discover_preview: None,
            library_filter: "all".to_string(),
            search_catalogs: Vec::new(),
            selected_meta: None,
            selected_season: None,
            selected_video_id: None,
            selected_streams: Vec::new(),
            selected_subtitles: Vec::new(),
            active_stream: None,
            library: Vec::new(),
            search_query: String::new(),
            active_view: View::Board,
            nav_history: Vec::new(),
        }
    }
}

impl AppState {
    pub fn can_go_back(&self) -> bool {
        !self.nav_history.is_empty()
    }

    pub fn active_library_items(&self) -> Vec<&LibraryItem> {
        let mut items: Vec<&LibraryItem> = self
            .library
            .iter()
            .filter(|item| item.is_active())
            .collect();
        items.sort_by(|a, b| b.sort_timestamp().cmp(a.sort_timestamp()));
        items
    }

    pub fn continue_watching_items(&self) -> Vec<&LibraryItem> {
        self.active_library_items()
            .into_iter()
            .filter(|item| item.is_continue_watching())
            .collect()
    }

    pub fn filtered_library_items(&self) -> Vec<&LibraryItem> {
        self.active_library_items()
            .into_iter()
            .filter(|item| {
                self.library_filter == "all"
                    || item.r#type.eq_ignore_ascii_case(&self.library_filter)
            })
            .collect()
    }

    pub fn library_item(&self, id: &str) -> Option<&LibraryItem> {
        self.library.iter().find(|item| item.id == id)
    }

    pub fn is_in_library(&self, id: &str) -> bool {
        self.library
            .iter()
            .any(|item| item.id == id && item.is_active())
    }

    pub fn is_watched(&self, id: &str) -> bool {
        self.library_item(id)
            .map(|item| item.is_watched())
            .unwrap_or(false)
    }

    pub fn resume_position_seconds(&self, id: &str, video_id: Option<&str>) -> Option<f64> {
        self.library_item(id)
            .and_then(|item| item.resume_position_seconds(video_id))
    }

    pub fn watched_count(&self) -> usize {
        self.library
            .iter()
            .filter(|item| !item.removed && item.is_watched())
            .count()
    }

    pub fn total_watch_time_minutes(&self) -> u64 {
        let total_ms: u64 = self
            .library
            .iter()
            .map(|item| {
                if item.state.overall_time_watched > 0 {
                    item.state.overall_time_watched
                } else {
                    item.state.time_watched
                }
            })
            .sum();
        total_ms / 60_000
    }

    pub fn available_discover_catalogs(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        for addon in &self.addons {
            for cat in &addon.manifest.catalogs {
                if cat.r#type != self.discover_type {
                    continue;
                }
                let requires_search = cat
                    .extra
                    .iter()
                    .any(|e| e.is_required && e.name == "search");
                if requires_search {
                    continue;
                }
                if !out.iter().any(|(id, _)| id == &cat.id) {
                    let label = cat.name.clone().unwrap_or_else(|| cat.id.clone());
                    out.push((cat.id.clone(), label));
                }
            }
        }
        out
    }

    pub fn available_discover_genres(&self) -> Vec<String> {
        let mut genres = Vec::new();
        for addon in &self.addons {
            for cat in &addon.manifest.catalogs {
                if cat.r#type != self.discover_type {
                    continue;
                }
                if let Some(target_id) = &self.discover_catalog_id {
                    if &cat.id != target_id {
                        continue;
                    }
                }
                for extra in &cat.extra {
                    if extra.name == "genre" {
                        for option in &extra.options {
                            if !genres.iter().any(|existing| existing == option) {
                                genres.push(option.clone());
                            }
                        }
                    }
                }
            }
        }
        genres
    }

    fn navigate_to(&mut self, next: View) {
        if self.active_view != next {
            let prev = self.active_view;
            if self.nav_history.last().copied() != Some(prev) {
                self.nav_history.push(prev);
                if self.nav_history.len() > 24 {
                    self.nav_history.remove(0);
                }
            }
            self.active_view = next;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Board,
    Discover,
    Library,
    Calendar,
    Addons,
    Search,
    Detail,
    Player,
    Settings,
}

impl Default for View {
    fn default() -> Self {
        View::Board
    }
}

#[derive(Debug, Clone)]
pub enum AppAction {
    Bootstrap,
    Login {
        email: String,
        password: String,
    },
    Register {
        email: String,
        password: String,
    },
    SyncAccount,
    Logout,
    LoadBoard,
    RefreshBoard,
    LoadDiscover {
        media_type: String,
        catalog_id: Option<String>,
        genre: Option<String>,
    },
    SelectDiscoverPreview {
        item: CatalogItem,
    },
    LoadLibrary,
    SetLibraryFilter {
        filter: String,
    },
    ToggleLibraryItem {
        meta: MetaDetail,
    },
    ToggleWatched {
        meta: MetaDetail,
    },
    RecordPlaybackProgress {
        meta: MetaDetail,
        video_id: Option<String>,
        position_seconds: f64,
        duration_seconds: f64,
    },
    ClearProgress {
        meta_id: String,
    },
    Search {
        query: String,
    },
    OpenDetail {
        r#type: String,
        id: String,
    },
    SelectSeason {
        season: i32,
    },
    SelectEpisode {
        r#type: String,
        video_id: String,
    },
    LoadStreams {
        r#type: String,
        id: String,
    },
    SelectStream {
        stream: Stream,
    },
    PlayStream {
        stream: Stream,
    },
    ClosePlayer,
    AddAddon {
        manifest_url: String,
    },
    RemoveAddon {
        addon_id: String,
    },
    HandleProtocolUri {
        uri: String,
    },
    ConfirmPendingAddon,
    DismissPendingAddon,
    UpdatePreferences {
        backdrop: Option<BackdropPreference>,
        mica_alt: Option<bool>,
        theme: Option<ThemePreference>,
        streaming_server_url: Option<String>,
        window_size: Option<(i32, i32)>,
    },
    SetView(View),
    GoBack,
    ClearError,
}

#[derive(Debug, Clone)]
pub enum AppEvent {
    StateChanged(AppState),
}

pub struct AppStore {
    state: RwLock<AppState>,
    api: StremioApiClient,
    listeners: RwLock<Vec<Box<dyn Fn(AppState) + Send + Sync>>>,
    runtime: Handle,
    action_lock: tokio::sync::Mutex<()>,
    storage_path: PathBuf,
}

impl AppStore {
    pub fn new(runtime: Handle) -> Result<Arc<Self>> {
        Self::with_storage_path(runtime, default_state_path())
    }

    pub fn with_storage_path(runtime: Handle, storage_path: PathBuf) -> Result<Arc<Self>> {
        let initial_prefs = load_state(&storage_path)
            .map(|s| s.preferences)
            .unwrap_or_default();
        let state = RwLock::new(AppState {
            status: "Ready".to_string(),
            preferences: initial_prefs,
            ..Default::default()
        });
        let api = StremioApiClient::new()?;
        let listeners = RwLock::new(Vec::new());
        Ok(Arc::new(Self {
            state,
            api,
            listeners,
            runtime,
            action_lock: tokio::sync::Mutex::new(()),
            storage_path,
        }))
    }

    pub fn subscribe(&self, listener: Box<dyn Fn(AppState) + Send + Sync>) {
        self.listeners.write().push(listener);
    }

    pub fn snapshot(&self) -> AppState {
        self.state.read().clone()
    }

    pub fn dispatch(self: &Arc<Self>, action: AppAction) {
        let this = Arc::clone(self);
        self.runtime.spawn(async move {
            let _guard = this.action_lock.lock().await;
            if let Err(e) = this.handle(action).await {
                error!("action failed: {:#}", e);
                this.update_status(|s| {
                    s.loading = false;
                    s.error = Some(format!("{:#}", e));
                    s.status = "Error".to_string();
                });
            }
        });
    }

    /// Updates visible state and bumps `content_rev` so the UI re-renders the active view.
    fn update_content<F: FnOnce(&mut AppState)>(&self, f: F) {
        let snapshot = {
            let mut state = self.state.write();
            f(&mut state);
            state.content_rev = state.content_rev.wrapping_add(1);
            state.clone()
        };
        let listeners = self.listeners.read();
        for l in listeners.iter() {
            l(snapshot.clone());
        }
    }

    /// Updates chrome-only fields (`status`, `loading`, `error`, window size) without rebuilding the page tree.
    fn update_status<F: FnOnce(&mut AppState)>(&self, f: F) {
        let snapshot = {
            let mut state = self.state.write();
            f(&mut state);
            state.clone()
        };
        let listeners = self.listeners.read();
        for l in listeners.iter() {
            l(snapshot.clone());
        }
    }

    fn persist_current_state(&self) {
        let persisted = {
            let state = self.state.read();
            PersistedState {
                credentials: state.credentials.clone(),
                addons: state.addons.clone(),
                library: state.library.clone(),
                preferences: state.preferences.clone(),
            }
        };
        if let Err(err) = save_state(&self.storage_path, &persisted) {
            warn!("failed to persist local state: {:#}", err);
        }
    }

    async fn handle(self: &Arc<Self>, action: AppAction) -> Result<()> {
        match action {
            AppAction::Bootstrap => self.bootstrap().await?,
            AppAction::Login { email, password } => self.login(email, password).await?,
            AppAction::Register { email, password } => self.register(email, password).await?,
            AppAction::SyncAccount => self.sync_account().await?,
            AppAction::Logout => self.logout().await?,
            AppAction::LoadBoard => self.load_board().await?,
            AppAction::RefreshBoard => {
                self.api.clear_cache();
                self.load_board().await?;
            }
            AppAction::LoadDiscover {
                media_type,
                catalog_id,
                genre,
            } => self.load_discover(media_type, catalog_id, genre).await?,
            AppAction::SelectDiscoverPreview { item } => {
                self.update_content(|s| {
                    s.discover_preview = Some(item);
                });
            }
            AppAction::LoadLibrary => self.load_library().await?,
            AppAction::SetLibraryFilter { filter } => {
                self.update_content(|s| {
                    s.library_filter = filter;
                });
            }
            AppAction::ToggleLibraryItem { meta } => self.toggle_library_item(meta).await?,
            AppAction::ToggleWatched { meta } => self.toggle_watched(meta).await?,
            AppAction::RecordPlaybackProgress {
                meta,
                video_id,
                position_seconds,
                duration_seconds,
            } => {
                self.record_playback_progress(meta, video_id, position_seconds, duration_seconds)
                    .await?
            }
            AppAction::ClearProgress { meta_id } => self.clear_progress(meta_id).await?,
            AppAction::Search { query } => self.search(query).await?,
            AppAction::OpenDetail { r#type, id } => self.open_detail(r#type, id).await?,
            AppAction::SelectSeason { season } => self.select_season(season).await?,
            AppAction::SelectEpisode { r#type, video_id } => {
                self.select_episode(r#type, video_id).await?
            }
            AppAction::LoadStreams { r#type, id } => self.load_streams(r#type, id).await?,
            AppAction::SelectStream { stream } => {
                let label = stream.display_title();
                self.update_content(|s| {
                    s.active_stream = Some(stream);
                    s.status = format!("Selected: {label}");
                });
            }
            AppAction::PlayStream { stream } => {
                let label = stream.display_title();
                self.update_content(|s| {
                    s.active_stream = Some(stream);
                    s.navigate_to(View::Player);
                    s.status = format!("Playing: {label}");
                });
            }
            AppAction::ClosePlayer => {
                self.update_content(|s| {
                    s.active_stream = None;
                    if let Some(prev) = s.nav_history.pop() {
                        s.active_view = prev;
                    } else {
                        s.active_view = View::Detail;
                    }
                    s.status = "Playback stopped".to_string();
                });
            }
            AppAction::AddAddon { manifest_url } => self.add_addon(manifest_url).await?,
            AppAction::RemoveAddon { addon_id } => self.remove_addon(addon_id).await?,
            AppAction::HandleProtocolUri { uri } => {
                if let Some(manifest_url) = parse_stremio_protocol_uri(&uri) {
                    self.request_addon_approval(manifest_url).await?;
                } else {
                    warn!("Ignoring unsupported protocol URI: {uri}");
                }
            }
            AppAction::ConfirmPendingAddon => {
                let pending = self.state.read().pending_addon.clone();
                if let Some(addon) = pending {
                    self.install_addon(addon).await?;
                }
            }
            AppAction::DismissPendingAddon => self.update_content(|s| {
                s.pending_addon = None;
                s.status = "Addon not installed".to_string();
            }),
            AppAction::UpdatePreferences {
                backdrop,
                mica_alt,
                theme,
                streaming_server_url,
                window_size,
            } => {
                let mut ui_dirty = false;
                self.update_status(|s| {
                    if let Some(b) = backdrop {
                        s.preferences.backdrop = b;
                        s.preferences.mica_alt = matches!(b, BackdropPreference::MicaAlt);
                        ui_dirty = true;
                    }
                    if let Some(alt) = mica_alt {
                        s.preferences.mica_alt = alt;
                        if backdrop.is_none() {
                            s.preferences.backdrop = if alt {
                                BackdropPreference::MicaAlt
                            } else {
                                BackdropPreference::MicaBase
                            };
                        }
                        ui_dirty = true;
                    }
                    if let Some(theme) = theme {
                        s.preferences.theme = theme;
                        ui_dirty = true;
                    }
                    if let Some(url) = streaming_server_url {
                        s.preferences.streaming_server_url = url.trim().to_string();
                        s.status = "Streaming server settings saved".to_string();
                        ui_dirty = true;
                    }
                    if let Some((w, h)) = window_size {
                        if w >= 640 && h >= 480 {
                            s.preferences.window_width = w;
                            s.preferences.window_height = h;
                        }
                    }
                });
                if ui_dirty {
                    self.update_content(|_| {});
                }
                self.persist_current_state();
            }
            AppAction::SetView(view) => {
                let changed = self.state.read().active_view != view;
                if changed {
                    self.update_content(|s| s.navigate_to(view));
                }
            }
            AppAction::GoBack => {
                let prev = self.state.read().nav_history.last().copied();
                if let Some(target) = prev {
                    self.update_content(|s| {
                        s.nav_history.pop();
                        if s.active_view == View::Player {
                            s.active_stream = None;
                        }
                        s.active_view = target;
                    });
                }
            }
            AppAction::ClearError => self.update_status(|s| s.error = None),
        }
        Ok(())
    }

    async fn bootstrap(&self) -> Result<()> {
        self.update_status(|s| {
            s.loading = true;
            s.status = "Starting StremioRS...".to_string();
            s.error = None;
        });

        if let Some(saved) = load_state(&self.storage_path) {
            self.update_content(|s| {
                s.credentials = saved.credentials;
                s.addons = saved.addons;
                s.library = saved.library;
                s.preferences = saved.preferences;
            });
        }

        let creds = self.state.read().credentials.clone();
        if creds.auth_key.is_some() {
            let (profile_res, addons_res, lib_res) = tokio::join!(
                self.api.fetch_user_profile(&creds),
                self.api.fetch_addon_collection(&creds),
                self.api.fetch_library(&creds)
            );
            if let Ok(Some(profile)) = profile_res {
                self.update_content(|s| {
                    if let Some(email) = profile.email.clone() {
                        s.credentials.email = Some(email);
                    }
                    s.credentials.profile = Some(profile);
                });
            }
            if let Ok(remote_addons) = addons_res {
                self.update_content(|s| s.addons = remote_addons);
            }
            if let Ok(remote_library) = lib_res {
                self.update_content(|s| s.library = remote_library);
            }
        }

        if self.state.read().addons.is_empty() {
            self.update_status(|s| s.status = "Loading Cinemeta catalog...".to_string());
            let addon = self
                .api
                .fetch_addon(StremioApiClient::default_addon_url())
                .await?;
            self.update_content(|s| s.addons = vec![addon]);
        }

        self.persist_current_state();
        let result = self.load_board().await;
        // A startup `stremio://` link can be handled before bootstrap: loading the board must not
        // hide its approval prompt.
        if self.state.read().pending_addon.is_some() {
            self.update_content(|s| s.navigate_to(View::Addons));
        }
        result
    }

    async fn login(&self, email: String, password: String) -> Result<()> {
        self.update_status(|s| {
            s.loading = true;
            s.status = "Signing in...".to_string();
            s.error = None;
        });
        let mut creds = self.api.login(&email, &password).await?;
        let (profile_res, addons_res, lib_res) = tokio::join!(
            self.api.fetch_user_profile(&creds),
            self.api.fetch_addon_collection(&creds),
            self.api.fetch_library(&creds)
        );
        if let Ok(Some(profile)) = profile_res {
            if let Some(em) = profile.email.clone() {
                creds.email = Some(em);
            }
            creds.profile = Some(profile);
        }
        let addons = addons_res?;
        let library = match lib_res {
            Ok(items) => items,
            Err(err) => {
                warn!("library sync failed after login: {:#}", err);
                self.state.read().library.clone()
            }
        };
        self.api.clear_cache();
        self.update_content(|s| {
            s.credentials = creds;
            s.addons = addons;
            s.library = library;
            s.status = "Signed in".to_string();
        });
        self.persist_current_state();
        self.load_board().await?;
        Ok(())
    }

    async fn register(&self, email: String, password: String) -> Result<()> {
        self.update_status(|s| {
            s.loading = true;
            s.status = "Creating Stremio account...".to_string();
            s.error = None;
        });
        let mut creds = self.api.register(&email, &password).await?;
        let (profile_res, addons_res, lib_res) = tokio::join!(
            self.api.fetch_user_profile(&creds),
            self.api.fetch_addon_collection(&creds),
            self.api.fetch_library(&creds)
        );
        if let Ok(Some(profile)) = profile_res {
            creds.profile = Some(profile);
        }
        let addons = addons_res.unwrap_or_else(|_| self.state.read().addons.clone());
        let library = lib_res.unwrap_or_default();
        self.api.clear_cache();
        self.update_content(|s| {
            s.credentials = creds;
            s.addons = addons;
            s.library = library;
            s.status = "Account created and signed in".to_string();
        });
        self.persist_current_state();
        self.load_board().await?;
        Ok(())
    }

    async fn sync_account(&self) -> Result<()> {
        let mut creds = self.state.read().credentials.clone();
        if creds.auth_key.is_none() {
            self.update_status(|s| {
                s.status = "Sign in to sync your Stremio account".to_string();
            });
            return Ok(());
        }
        self.update_status(|s| {
            s.loading = true;
            s.status = "Syncing profile, addons & library...".to_string();
            s.error = None;
        });
        let (profile_res, addons_res, lib_res) = tokio::join!(
            self.api.fetch_user_profile(&creds),
            self.api.fetch_addon_collection(&creds),
            self.api.fetch_library(&creds)
        );
        if let Ok(Some(profile)) = profile_res {
            if let Some(em) = profile.email.clone() {
                creds.email = Some(em);
            }
            creds.profile = Some(profile);
        }
        let addons = addons_res?;
        let library = lib_res?;
        let addon_count = addons.len();
        let active_lib_count = library.iter().filter(|i| i.is_active()).count();
        self.api.clear_cache();
        self.update_content(|s| {
            s.credentials = creds;
            s.addons = addons;
            s.library = library;
            s.loading = false;
            s.status = format!("Synced {addon_count} addons & {active_lib_count} library items");
        });
        self.persist_current_state();
        Ok(())
    }

    async fn logout(&self) -> Result<()> {
        let prev_creds = self.state.read().credentials.clone();
        self.update_status(|s| {
            s.loading = true;
            s.status = "Signing out...".to_string();
            s.error = None;
        });
        if prev_creds.auth_key.is_some() {
            if let Err(err) = self.api.logout(&prev_creds).await {
                warn!(
                    "server-side logout failed (continuing local sign-out): {:#}",
                    err
                );
            }
        }
        self.api.clear_cache();
        self.update_content(|s| {
            s.credentials = StremioCredentials::default();
            s.library.clear();
            s.status = "Signed out".to_string();
            s.loading = false;
        });
        if self.state.read().addons.is_empty() {
            if let Ok(addon) = self
                .api
                .fetch_addon(StremioApiClient::default_addon_url())
                .await
            {
                self.update_content(|s| s.addons = vec![addon]);
            }
        }
        self.persist_current_state();
        Ok(())
    }

    async fn load_board(&self) -> Result<()> {
        let addons = self.state.read().addons.clone();
        if addons.is_empty() {
            self.update_content(|s| {
                s.loading = false;
                s.navigate_to(View::Board);
                s.status = "No addons installed".to_string();
            });
            return Ok(());
        }

        let switched_view = self.state.read().active_view != View::Board;
        if switched_view {
            self.update_content(|s| {
                s.loading = true;
                s.status = "Loading Board...".to_string();
                s.error = None;
                s.navigate_to(View::Board);
            });
        } else {
            self.update_status(|s| {
                s.loading = true;
                s.status = "Loading Board...".to_string();
                s.error = None;
            });
        }

        let mut targets = Vec::new();
        for addon in &addons {
            for cat in addon
                .manifest
                .catalogs
                .iter()
                .filter(|c| c.extra.iter().all(|e| !e.is_required))
            {
                targets.push((addon.clone(), cat.clone()));
                if targets.len() >= 8 {
                    break;
                }
            }
            if targets.len() >= 8 {
                break;
            }
        }

        let mut join_set = JoinSet::new();
        for (idx, (addon, cat)) in targets.into_iter().enumerate() {
            let api = self.api.clone();
            join_set.spawn(async move {
                let res = api.fetch_catalog(&addon, &cat, &[]).await;
                (idx, addon.manifest.name, cat.id, res)
            });
        }

        let mut ordered: Vec<(usize, Catalog)> = Vec::new();
        while let Some(joined) = join_set.join_next().await {
            if let Ok((idx, addon_name, cat_id, res)) = joined {
                match res {
                    Ok(catalog) if !catalog.items.is_empty() => ordered.push((idx, catalog)),
                    Ok(_) => {}
                    Err(e) => warn!("catalog load failed for {addon_name}/{cat_id}: {:#}", e),
                }
            }
        }
        ordered.sort_by_key(|(idx, _)| *idx);
        let catalogs: Vec<Catalog> = ordered.into_iter().map(|(_, c)| c).collect();

        self.update_content(|s| {
            s.catalogs = catalogs;
            s.loading = false;
            s.status = "Board ready".to_string();
        });
        info!("board loaded concurrently");
        Ok(())
    }

    async fn load_discover(
        &self,
        media_type: String,
        catalog_id: Option<String>,
        genre: Option<String>,
    ) -> Result<()> {
        let cleaned_catalog = catalog_id
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty());
        let cleaned_genre = genre
            .map(|g| g.trim().to_string())
            .filter(|g| !g.is_empty() && !g.eq_ignore_ascii_case("All"));

        self.update_content(|s| {
            s.loading = true;
            s.navigate_to(View::Discover);
            s.discover_type = media_type.clone();
            s.discover_catalog_id = cleaned_catalog.clone();
            s.discover_genre = cleaned_genre.clone();
            s.status = match &cleaned_genre {
                Some(g) => format!("Discovering {media_type} ({g})..."),
                None => format!("Discovering {media_type}..."),
            };
            s.error = None;
        });

        let addons = self.state.read().addons.clone();
        let mut targets = Vec::new();
        for addon in &addons {
            for cat in addon
                .manifest
                .catalogs
                .iter()
                .filter(|c| c.r#type == media_type)
            {
                if let Some(target_cat) = &cleaned_catalog {
                    if &cat.id != target_cat {
                        continue;
                    }
                }
                let supports_genre = cat.extra.iter().any(|e| e.name == "genre");
                let requires_other = cat
                    .extra
                    .iter()
                    .any(|e| e.is_required && !(e.name == "genre" && cleaned_genre.is_some()));
                if requires_other || (cleaned_genre.is_some() && !supports_genre) {
                    continue;
                }
                targets.push((addon.clone(), cat.clone()));
                if targets.len() >= 6 {
                    break;
                }
            }
            if targets.len() >= 6 {
                break;
            }
        }

        let mut join_set = JoinSet::new();
        for (idx, (addon, cat)) in targets.into_iter().enumerate() {
            let api = self.api.clone();
            let genre_opt = cleaned_genre.clone();
            join_set.spawn(async move {
                let res = match genre_opt.as_deref() {
                    Some(g) => api.fetch_catalog(&addon, &cat, &[("genre", g)]).await,
                    None => api.fetch_catalog(&addon, &cat, &[]).await,
                };
                (idx, addon.manifest.name, cat.id, res)
            });
        }

        let mut ordered: Vec<(usize, Catalog)> = Vec::new();
        while let Some(joined) = join_set.join_next().await {
            if let Ok((idx, addon_name, cat_id, res)) = joined {
                match res {
                    Ok(catalog) if !catalog.items.is_empty() => ordered.push((idx, catalog)),
                    Ok(_) => {}
                    Err(e) => warn!("discover load failed for {addon_name}/{cat_id}: {:#}", e),
                }
            }
        }
        ordered.sort_by_key(|(idx, _)| *idx);
        let catalogs: Vec<Catalog> = ordered.into_iter().map(|(_, c)| c).collect();
        let first_preview = catalogs.first().and_then(|c| c.items.first()).cloned();

        self.update_content(|s| {
            s.discover_catalogs = catalogs;
            s.discover_preview = first_preview;
            s.loading = false;
            s.status = if s.discover_catalogs.is_empty() {
                "No discover items found".to_string()
            } else {
                "Discover ready".to_string()
            };
        });
        Ok(())
    }

    async fn load_library(&self) -> Result<()> {
        let creds = self.state.read().credentials.clone();
        self.update_content(|s| {
            s.navigate_to(View::Library);
            s.error = None;
        });

        if creds.auth_key.is_some() {
            self.update_status(|s| {
                s.loading = true;
                s.status = "Syncing library...".to_string();
            });
            let remote = self.api.fetch_library(&creds).await?;
            self.update_content(|s| {
                s.library = remote;
                s.loading = false;
                s.status = format!("Library synced ({} items)", s.active_library_items().len());
            });
            self.persist_current_state();
        } else {
            self.update_status(|s| {
                s.loading = false;
                s.status = format!("Library ({} items)", s.active_library_items().len());
            });
        }
        Ok(())
    }

    async fn toggle_library_item(&self, meta: MetaDetail) -> Result<()> {
        let now = now_iso8601_utc();
        let (updated_item, added, creds) = {
            let mut state = self.state.write();
            let creds = state.credentials.clone();
            if let Some(existing) = state.library.iter_mut().find(|i| i.id == meta.id) {
                existing.removed = !existing.removed;
                existing.temp = false;
                existing.mtime = Some(now);
                let now_added = !existing.removed;
                (existing.clone(), now_added, creds)
            } else {
                let item = LibraryItem::from_meta(&meta);
                state.library.insert(0, item.clone());
                (item, true, creds)
            }
        };

        self.update_content(|s| {
            s.status = if added {
                format!("Added \"{}\" to library", updated_item.name)
            } else {
                format!("Removed \"{}\" from library", updated_item.name)
            };
        });
        self.persist_current_state();

        if creds.auth_key.is_some() {
            if let Err(err) = self.api.save_library_item(&creds, &updated_item).await {
                warn!("failed to sync library change to Stremio API: {:#}", err);
            }
        }
        Ok(())
    }

    async fn toggle_watched(&self, meta: MetaDetail) -> Result<()> {
        let now = now_iso8601_utc();
        let (updated_item, now_watched, creds) = {
            let mut state = self.state.write();
            let creds = state.credentials.clone();
            if let Some(existing) = state.library.iter_mut().find(|i| i.id == meta.id) {
                let target_watched = !existing.is_watched();
                if target_watched {
                    existing.state.times_watched = existing.state.times_watched.max(1);
                    existing.state.flagged_watched = 1;
                    existing.state.last_watched = Some(now.clone());
                    if existing.state.duration > 0 {
                        existing.state.time_offset = existing.state.duration;
                    }
                } else {
                    existing.state.times_watched = 0;
                    existing.state.flagged_watched = 0;
                    existing.state.time_offset = 0;
                }
                existing.mtime = Some(now);
                (existing.clone(), target_watched, creds)
            } else {
                let mut item = LibraryItem::from_meta(&meta);
                item.state.times_watched = 1;
                item.state.flagged_watched = 1;
                item.state.last_watched = Some(now);
                state.library.insert(0, item.clone());
                (item, true, creds)
            }
        };

        self.update_content(|s| {
            s.status = if now_watched {
                format!("Marked \"{}\" as watched", updated_item.name)
            } else {
                format!("Marked \"{}\" as unwatched", updated_item.name)
            };
        });
        self.persist_current_state();

        if creds.auth_key.is_some() {
            if let Err(err) = self.api.save_library_item(&creds, &updated_item).await {
                warn!("failed to sync watched state to Stremio API: {:#}", err);
            }
        }
        Ok(())
    }

    async fn record_playback_progress(
        &self,
        meta: MetaDetail,
        video_id: Option<String>,
        position_seconds: f64,
        duration_seconds: f64,
    ) -> Result<()> {
        if duration_seconds <= 1.0 || position_seconds < 0.0 {
            return Ok(());
        }
        let now = now_iso8601_utc();
        let pos_ms = (position_seconds.min(duration_seconds) * 1000.0).round() as u64;
        let dur_ms = (duration_seconds * 1000.0).round() as u64;
        let completed = (pos_ms as f64 / dur_ms.max(1) as f64) >= 0.90;

        let (updated_item, creds) = {
            let mut state = self.state.write();
            let creds = state.credentials.clone();
            if let Some(existing) = state.library.iter_mut().find(|i| i.id == meta.id) {
                let delta_ms = pos_ms
                    .saturating_sub(existing.state.time_offset)
                    .min(30_000);
                existing.state.time_offset = pos_ms;
                existing.state.duration = dur_ms;
                existing.state.time_watched = existing.state.time_watched.saturating_add(delta_ms);
                existing.state.overall_time_watched =
                    existing.state.overall_time_watched.saturating_add(delta_ms);
                existing.state.last_watched = Some(now.clone());
                if let Some(vid) = video_id {
                    existing.state.video_id = Some(vid);
                }
                if completed {
                    existing.state.flagged_watched = 1;
                    existing.state.times_watched = existing.state.times_watched.max(1);
                }
                existing.removed = false;
                existing.temp = false;
                existing.mtime = Some(now);
                (existing.clone(), creds)
            } else {
                let mut item = LibraryItem::from_meta(&meta);
                item.state.time_offset = pos_ms;
                item.state.duration = dur_ms;
                item.state.time_watched = pos_ms.min(30_000);
                item.state.overall_time_watched = pos_ms.min(30_000);
                item.state.last_watched = Some(now);
                item.state.video_id = video_id;
                if completed {
                    item.state.flagged_watched = 1;
                    item.state.times_watched = 1;
                }
                state.library.insert(0, item.clone());
                (item, creds)
            }
        };

        self.persist_current_state();
        if creds.auth_key.is_some() {
            if let Err(err) = self.api.save_library_item(&creds, &updated_item).await {
                warn!("failed to sync watch progress to Stremio API: {:#}", err);
            }
        }
        Ok(())
    }

    async fn clear_progress(&self, meta_id: String) -> Result<()> {
        let now = now_iso8601_utc();
        let (updated_item, creds) = {
            let mut state = self.state.write();
            let creds = state.credentials.clone();
            let item = state
                .library
                .iter_mut()
                .find(|i| i.id == meta_id)
                .map(|it| {
                    it.state.time_offset = 0;
                    it.state.flagged_watched = 0;
                    it.state.times_watched = 0;
                    it.mtime = Some(now);
                    it.clone()
                });
            (item, creds)
        };
        if let Some(item) = updated_item {
            self.update_content(|s| {
                s.status = format!("Cleared watch progress for \"{}\"", item.name);
            });
            self.persist_current_state();
            if creds.auth_key.is_some() {
                if let Err(err) = self.api.save_library_item(&creds, &item).await {
                    warn!("failed to sync cleared progress to Stremio API: {:#}", err);
                }
            }
        }
        Ok(())
    }

    async fn search(&self, query: String) -> Result<()> {
        let q = query.trim().to_string();

        // Match default Stremio's "Search or paste link" bar behavior:
        // pasting a `stremio://` or `manifest.json` URL installs the addon directly.
        if let Some(manifest_url) = parse_stremio_protocol_uri(&q) {
            return self.add_addon(manifest_url).await;
        }
        if (q.starts_with("http://") || q.starts_with("https://")) && q.ends_with("manifest.json") {
            return self.add_addon(q).await;
        }

        self.update_content(|s| {
            s.loading = true;
            s.status = format!("Searching for \"{}\"...", q);
            s.search_query = q.clone();
            s.error = None;
            s.navigate_to(View::Search);
        });
        if q.is_empty() {
            self.update_content(|s| {
                s.search_catalogs.clear();
                s.loading = false;
                s.status = "Enter a search query".to_string();
            });
            return Ok(());
        }

        let addons = self.state.read().addons.clone();
        let mut join_set = JoinSet::new();
        let mut idx = 0usize;
        for addon in addons {
            for cat in addon.manifest.catalogs.clone() {
                if !cat.extra.iter().any(|e| e.name == "search") {
                    continue;
                }
                let api = self.api.clone();
                let addon_clone = addon.clone();
                let query_clone = q.clone();
                let order = idx;
                idx += 1;
                join_set.spawn(async move {
                    let res = api
                        .fetch_catalog(&addon_clone, &cat, &[("search", query_clone.as_str())])
                        .await;
                    (order, addon_clone.manifest.name, cat.id, res)
                });
            }
        }

        let mut ordered: Vec<(usize, Catalog)> = Vec::new();
        while let Some(joined) = join_set.join_next().await {
            if let Ok((order, addon_name, cat_id, res)) = joined {
                match res {
                    Ok(catalog) if !catalog.items.is_empty() => ordered.push((order, catalog)),
                    Ok(_) => {}
                    Err(e) => warn!("search failed for {addon_name}/{cat_id}: {:#}", e),
                }
            }
        }
        ordered.sort_by_key(|(order, _)| *order);
        let catalogs: Vec<Catalog> = ordered.into_iter().map(|(_, c)| c).collect();

        self.update_content(|s| {
            s.search_catalogs = catalogs;
            s.loading = false;
            s.status = if s.search_catalogs.is_empty() {
                "No results".to_string()
            } else {
                "Search results".to_string()
            };
        });
        Ok(())
    }

    async fn open_detail(&self, r#type: String, id: String) -> Result<()> {
        self.update_content(|s| {
            s.loading = true;
            s.status = "Loading details...".to_string();
            s.error = None;
            s.selected_streams.clear();
            s.selected_subtitles.clear();
            s.active_stream = None;
            s.selected_season = None;
            s.selected_video_id = None;
            s.navigate_to(View::Detail);
        });
        let addons = self.state.read().addons.clone();
        let mut meta: Option<MetaDetail> = None;
        for addon in &addons {
            if !self
                .api
                .addon_supports(addon, "meta", Some(r#type.as_str()), Some(id.as_str()))
            {
                continue;
            }
            match self.api.fetch_meta(addon, &r#type, &id).await {
                Ok(m) => {
                    meta = Some(m);
                    break;
                }
                Err(e) => warn!("meta fetch failed on {}: {:#}", addon.manifest.name, e),
            }
        }
        let meta =
            meta.ok_or_else(|| anyhow::anyhow!("No metadata found for {}/{}", r#type, id))?;
        let saved_video = {
            let state = self.state.read();
            state
                .library_item(&meta.id)
                .and_then(|item| item.state.video_id.as_deref())
                .and_then(|vid| meta.find_video(vid))
                .map(|v| (v.season, v.id.clone()))
        };
        let (initial_season, initial_video_id) = match saved_video {
            Some((season, vid)) => (
                season.or_else(|| meta.seasons().first().copied()),
                Some(vid),
            ),
            None => {
                let first_season = meta.seasons().first().copied();
                let first_video_id = first_season
                    .and_then(|season| {
                        meta.episodes_for_season(season)
                            .first()
                            .map(|v| v.id.clone())
                    })
                    .or_else(|| meta.videos.first().map(|v| v.id.clone()));
                (first_season, first_video_id)
            }
        };
        let stream_target_id = initial_video_id.clone().unwrap_or_else(|| meta.id.clone());
        let stream_type = meta.r#type.clone().unwrap_or(r#type);

        self.update_content(|s| {
            s.selected_meta = Some(meta);
            s.selected_season = initial_season;
            s.selected_video_id = initial_video_id;
            s.loading = false;
            s.status = "Details loaded".to_string();
        });

        let _ = self.load_streams(stream_type, stream_target_id).await;
        Ok(())
    }

    async fn select_season(&self, season: i32) -> Result<()> {
        let next_episode = {
            let state = self.state.read();
            state.selected_meta.as_ref().and_then(|meta| {
                let media_type = meta.r#type.clone().unwrap_or_else(|| "series".to_string());
                meta.episodes_for_season(season)
                    .first()
                    .map(|v| (media_type, v.id.clone()))
            })
        };

        self.update_content(|s| {
            s.selected_season = Some(season);
            s.selected_streams.clear();
            s.selected_subtitles.clear();
            s.active_stream = None;
            s.selected_video_id = next_episode.as_ref().map(|(_, id)| id.clone());
        });

        if let Some((media_type, video_id)) = next_episode {
            let _ = self.load_streams(media_type, video_id).await;
        }
        Ok(())
    }

    async fn select_episode(&self, r#type: String, video_id: String) -> Result<()> {
        self.update_content(|s| {
            s.selected_video_id = Some(video_id.clone());
            s.selected_streams.clear();
            s.selected_subtitles.clear();
            s.active_stream = None;
        });
        self.load_streams(r#type, video_id).await
    }

    async fn load_streams(&self, r#type: String, id: String) -> Result<()> {
        self.update_status(|s| {
            s.loading = true;
            s.status = "Loading streams...".to_string();
            s.error = None;
        });
        let addons = self.state.read().addons.clone();
        let mut join_set = JoinSet::new();
        let mut sub_set = JoinSet::new();
        let mut order = 0usize;
        let mut sub_order = 0usize;
        let t = Some(r#type.as_str());
        let tid = Some(id.as_str());
        for addon in addons {
            if self.api.addon_supports(&addon, "stream", t, tid) {
                let api = self.api.clone();
                let addon_clone = addon.clone();
                let media_type = r#type.clone();
                let target_id = id.clone();
                let idx = order;
                order += 1;
                join_set.spawn(async move {
                    let res = api
                        .fetch_streams(&addon_clone, &media_type, &target_id)
                        .await;
                    (idx, addon_clone.manifest.name, res)
                });
            }
            if self.api.addon_supports(&addon, "subtitles", t, tid) {
                let api = self.api.clone();
                let media_type = r#type.clone();
                let target_id = id.clone();
                let idx = sub_order;
                sub_order += 1;
                sub_set.spawn(async move {
                    let res = api.fetch_subtitles(&addon, &media_type, &target_id).await;
                    (idx, addon.manifest.name, res)
                });
            }
        }
        if sub_order == 0 && id.starts_with("tt") {
            let api = self.api.clone();
            let media_type = r#type.clone();
            let target_id = id.clone();
            sub_set.spawn(async move {
                let res = api
                    .fetch_opensubtitles_fallback(&media_type, &target_id)
                    .await;
                (0usize, "OpenSubtitles".to_string(), res)
            });
        }

        let mut ordered: Vec<(usize, Vec<Stream>)> = Vec::new();
        while let Some(joined) = join_set.join_next().await {
            if let Ok((idx, addon_name, res)) = joined {
                match res {
                    Ok(mut streams) => {
                        for st in &mut streams {
                            if st.name.is_none() {
                                st.name = Some(addon_name.clone());
                            }
                        }
                        ordered.push((idx, streams));
                    }
                    Err(e) => warn!("stream fetch failed on {addon_name}: {:#}", e),
                }
            }
        }
        ordered.sort_by_key(|(idx, _)| *idx);
        let streams: Vec<Stream> = ordered.into_iter().flat_map(|(_, s)| s).collect();

        let mut ordered_subs: Vec<(usize, Vec<Subtitle>)> = Vec::new();
        while let Some(joined) = sub_set.join_next().await {
            if let Ok((idx, addon_name, res)) = joined {
                match res {
                    Ok(mut subs) => {
                        for sub in &mut subs {
                            if sub.addon_name.is_none() {
                                sub.addon_name = Some(addon_name.clone());
                            }
                        }
                        ordered_subs.push((idx, subs));
                    }
                    Err(e) => warn!("subtitle fetch failed on {addon_name}: {:#}", e),
                }
            }
        }
        ordered_subs.sort_by_key(|(idx, _)| *idx);
        let subtitles: Vec<Subtitle> = ordered_subs.into_iter().flat_map(|(_, s)| s).collect();

        self.update_content(|s| {
            s.selected_streams = streams;
            s.selected_subtitles = subtitles;
            s.loading = false;
            s.status = if s.selected_streams.is_empty() {
                "No streams found. Install a stream addon.".to_string()
            } else {
                format!("{} streams ready", s.selected_streams.len())
            };
        });
        Ok(())
    }

    /// Any website can open a `stremio://` link, so the addon is only fetched for review here.
    /// Installing it requires an explicit `ConfirmPendingAddon` from the user.
    async fn request_addon_approval(&self, manifest_url: String) -> Result<()> {
        let addon = self.api.fetch_addon(manifest_url.trim()).await?;
        info!("Addon from protocol URI awaiting approval: {manifest_url}");
        self.update_content(|s| {
            s.pending_addon = Some(addon);
            s.status = "Review addon before installing".to_string();
            s.navigate_to(View::Addons);
        });
        Ok(())
    }

    async fn add_addon(&self, manifest_url: String) -> Result<()> {
        self.update_status(|s| {
            s.loading = true;
            s.status = "Installing addon...".to_string();
            s.error = None;
        });
        let addon = self.api.fetch_addon(manifest_url.trim()).await?;
        self.install_addon(addon).await
    }

    async fn install_addon(&self, addon: AddonTransport) -> Result<()> {
        self.api.clear_cache();
        self.update_content(|s| {
            s.pending_addon = None;
            if let Some(existing) = s
                .addons
                .iter_mut()
                .find(|a| a.manifest.id == addon.manifest.id)
            {
                *existing = addon;
            } else {
                s.addons.push(addon);
            }
            s.loading = false;
            s.status = "Addon installed".to_string();
        });
        self.persist_current_state();
        let (creds, addons) = {
            let state = self.state.read();
            (state.credentials.clone(), state.addons.clone())
        };
        if creds.auth_key.is_some() {
            if let Err(err) = self.api.save_addon_collection(&creds, &addons).await {
                warn!(
                    "failed to sync installed addon to Stremio account: {:#}",
                    err
                );
            }
        }
        self.load_board().await?;
        Ok(())
    }

    async fn remove_addon(&self, addon_id: String) -> Result<()> {
        self.api.clear_cache();
        self.update_content(|s| {
            s.addons.retain(|a| a.manifest.id != addon_id);
            s.status = "Addon removed".to_string();
        });
        self.persist_current_state();
        let (creds, addons) = {
            let state = self.state.read();
            (state.credentials.clone(), state.addons.clone())
        };
        if creds.auth_key.is_some() {
            if let Err(err) = self.api.save_addon_collection(&creds, &addons).await {
                warn!("failed to sync removed addon to Stremio account: {:#}", err);
            }
        }
        let _ = self.load_board().await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::addon::{AddonCatalog, AddonCatalogExtra, AddonManifest};

    #[tokio::test]
    async fn protocol_addon_requires_confirmation_before_install() {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut socket in listener.incoming().flatten() {
                let _ = socket.read(&mut [0u8; 2048]);
                let body = r#"{"id":"test.addon","name":"Test","version":"1.0.0"}"#;
                let _ = write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });

        let dir =
            std::env::temp_dir().join(format!("stremio-rs-addon-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store =
            AppStore::with_storage_path(tokio::runtime::Handle::current(), dir.join("state.json"))
                .expect("store should initialize");
        let installed = |store: &AppStore| {
            let state = store.snapshot();
            state.addons.iter().any(|a| a.manifest.id == "test.addon")
        };
        let link = AppAction::HandleProtocolUri {
            uri: format!("stremio://http://127.0.0.1:{port}/manifest.json"),
        };

        store.handle(link.clone()).await.unwrap();
        assert!(store.snapshot().pending_addon.is_some());
        assert_eq!(store.snapshot().active_view, View::Addons);
        assert!(!installed(&store));

        store.handle(AppAction::DismissPendingAddon).await.unwrap();
        assert!(store.snapshot().pending_addon.is_none());
        store.handle(AppAction::ConfirmPendingAddon).await.unwrap();
        assert!(!installed(&store));

        store.handle(link.clone()).await.unwrap();
        // Board loading afterwards depends on the network; only the install matters here.
        let _ = store.handle(AppAction::ConfirmPendingAddon).await;
        assert!(installed(&store));
        assert!(store.snapshot().pending_addon.is_none());

        // Bootstrap finishing after the link must leave the approval prompt visible.
        store.handle(link).await.unwrap();
        let _ = store.handle(AppAction::Bootstrap).await;
        assert!(store.snapshot().pending_addon.is_some());
        assert_eq!(store.snapshot().active_view, View::Addons);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn toggle_library_item_persists_and_toggles() {
        let dir =
            std::env::temp_dir().join(format!("stremio-rs-store-test-{}", std::process::id()));
        let path = dir.join("state.json");
        let _ = std::fs::remove_dir_all(&dir);

        let store = AppStore::with_storage_path(tokio::runtime::Handle::current(), path.clone())
            .expect("store should initialize");
        let meta = MetaDetail {
            id: "tt0133093".to_string(),
            r#type: Some("movie".to_string()),
            name: "The Matrix".to_string(),
            poster: None,
            background: None,
            logo: None,
            description: None,
            release_info: Some("1999".to_string()),
            imdb_rating: Some("8.7".to_string()),
            runtime: None,
            genres: vec!["Sci-Fi".to_string()],
            director: vec![],
            cast: vec![],
            trailers: vec![],
            videos: vec![],
        };

        store.toggle_library_item(meta.clone()).await.unwrap();
        assert!(store.snapshot().is_in_library("tt0133093"));
        assert_eq!(store.snapshot().active_library_items().len(), 1);

        let saved = load_state(&path).expect("state file should be written");
        assert_eq!(saved.library.len(), 1);
        assert!(!saved.library[0].removed);

        store.toggle_library_item(meta).await.unwrap();
        assert!(!store.snapshot().is_in_library("tt0133093"));
        assert_eq!(store.snapshot().active_library_items().len(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn navigation_history_and_content_rev_behave_efficiently() {
        let dir = std::env::temp_dir().join(format!("stremio-rs-nav-test-{}", std::process::id()));
        let path = dir.join("state.json");
        let _ = std::fs::remove_dir_all(&dir);

        let store = AppStore::with_storage_path(tokio::runtime::Handle::current(), path)
            .expect("store should initialize");
        let rev0 = store.snapshot().content_rev;
        assert!(!store.snapshot().can_go_back());

        store.update_status(|s| s.status = "Working...".to_string());
        assert_eq!(store.snapshot().content_rev, rev0);

        store
            .handle(AppAction::SetView(View::Addons))
            .await
            .unwrap();
        let snap1 = store.snapshot();
        assert_eq!(snap1.active_view, View::Addons);
        assert!(snap1.can_go_back());
        assert!(snap1.content_rev > rev0);

        store.handle(AppAction::GoBack).await.unwrap();
        let snap2 = store.snapshot();
        assert_eq!(snap2.active_view, View::Board);
        assert!(!snap2.can_go_back());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn available_discover_genres_and_catalogs_deduplicate() {
        let state = AppState {
            discover_type: "movie".to_string(),
            addons: vec![AddonTransport::new(
                "https://v3-cinemeta.strem.io/manifest.json",
                AddonManifest {
                    id: "com.linvo.cinemeta".to_string(),
                    name: "Cinemeta".to_string(),
                    version: "3.0.0".to_string(),
                    description: None,
                    logo: None,
                    background: None,
                    types: vec!["movie".to_string()],
                    catalogs: vec![
                        AddonCatalog {
                            r#type: "movie".to_string(),
                            id: "top".to_string(),
                            name: Some("Popular".to_string()),
                            extra: vec![AddonCatalogExtra {
                                name: "genre".to_string(),
                                is_required: false,
                                options: vec!["Action".to_string(), "Sci-Fi".to_string()],
                            }],
                        },
                        AddonCatalog {
                            r#type: "movie".to_string(),
                            id: "imdbRating".to_string(),
                            name: Some("Featured".to_string()),
                            extra: vec![AddonCatalogExtra {
                                name: "genre".to_string(),
                                is_required: false,
                                options: vec!["Sci-Fi".to_string(), "Drama".to_string()],
                            }],
                        },
                    ],
                    resources: vec![],
                    id_prefixes: None,
                },
            )],
            ..Default::default()
        };

        assert_eq!(
            state.available_discover_catalogs(),
            vec![
                ("top".to_string(), "Popular".to_string()),
                ("imdbRating".to_string(), "Featured".to_string()),
            ]
        );
        assert_eq!(
            state.available_discover_genres(),
            vec!["Action", "Sci-Fi", "Drama"]
        );
    }

    #[tokio::test]
    async fn record_playback_progress_and_toggle_watched_update_resume_and_stats() {
        let dir =
            std::env::temp_dir().join(format!("stremio-rs-watch-test-{}", std::process::id()));
        let path = dir.join("state.json");
        let _ = std::fs::remove_dir_all(&dir);

        let store = AppStore::with_storage_path(tokio::runtime::Handle::current(), path)
            .expect("store should initialize");
        let meta = MetaDetail {
            id: "tt1160419".to_string(),
            r#type: Some("movie".to_string()),
            name: "Dune".to_string(),
            poster: None,
            background: None,
            logo: None,
            description: None,
            release_info: Some("2021".to_string()),
            imdb_rating: Some("8.0".to_string()),
            runtime: Some("155 min".to_string()),
            genres: vec!["Sci-Fi".to_string()],
            director: vec![],
            cast: vec![],
            trailers: vec![],
            videos: vec![],
        };

        store
            .record_playback_progress(meta.clone(), None, 600.0, 9300.0)
            .await
            .unwrap();
        let snap = store.snapshot();
        assert!(snap.is_in_library("tt1160419"));
        assert!(!snap.is_watched("tt1160419"));
        assert_eq!(snap.continue_watching_items().len(), 1);
        assert_eq!(snap.resume_position_seconds("tt1160419", None), Some(600.0));

        store.toggle_watched(meta.clone()).await.unwrap();
        let snap2 = store.snapshot();
        assert!(snap2.is_watched("tt1160419"));
        assert_eq!(snap2.continue_watching_items().len(), 0);
        assert_eq!(snap2.watched_count(), 1);

        store.clear_progress("tt1160419".to_string()).await.unwrap();
        let snap3 = store.snapshot();
        assert!(!snap3.is_watched("tt1160419"));
        assert_eq!(snap3.resume_position_seconds("tt1160419", None), None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
