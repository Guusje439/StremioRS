use crate::addon::AddonTransport;
use crate::catalog::Catalog;
use crate::library::LibraryItem;
use crate::meta::{MetaDetail, Stream};
use crate::stremio_api::{StremioApiClient, StremioCredentials};
use anyhow::Result;
use parking_lot::RwLock;
use std::sync::Arc;
use tokio::runtime::Handle;
use tracing::{error, info, warn};

#[derive(Debug, Clone, Default)]
pub struct AppState {
    pub loading: bool,
    pub status: String,
    pub error: Option<String>,
    pub credentials: StremioCredentials,
    pub addons: Vec<AddonTransport>,
    pub catalogs: Vec<Catalog>,
    pub selected_meta: Option<MetaDetail>,
    pub selected_streams: Vec<Stream>,
    pub library: Vec<LibraryItem>,
    pub search_query: String,
    pub active_view: View,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Board,
    Discover,
    Library,
    Search,
    Detail,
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
    Login { email: String, password: String },
    LoadBoard,
    Search { query: String },
    OpenDetail { r#type: String, id: String },
    LoadStreams { r#type: String, id: String },
    AddAddon { manifest_url: String },
    SetView(View),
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
}

impl AppStore {
    pub fn new(runtime: Handle) -> Result<Arc<Self>> {
        let state = RwLock::new(AppState {
            status: "Ready".to_string(),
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
                this.update(|s| {
                    s.loading = false;
                    s.error = Some(format!("{:#}", e));
                    s.status = "Error".to_string();
                });
            }
        });
    }

    fn update<F: FnOnce(&mut AppState)>(&self, f: F) {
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

    async fn handle(self: &Arc<Self>, action: AppAction) -> Result<()> {
        match action {
            AppAction::Bootstrap => self.bootstrap().await?,
            AppAction::Login { email, password } => self.login(email, password).await?,
            AppAction::LoadBoard => self.load_board().await?,
            AppAction::Search { query } => self.search(query).await?,
            AppAction::OpenDetail { r#type, id } => self.open_detail(r#type, id).await?,
            AppAction::LoadStreams { r#type, id } => self.load_streams(r#type, id).await?,
            AppAction::AddAddon { manifest_url } => self.add_addon(manifest_url).await?,
            AppAction::SetView(view) => self.update(|s| s.active_view = view),
            AppAction::ClearError => self.update(|s| s.error = None),
        }
        Ok(())
    }

    async fn bootstrap(&self) -> Result<()> {
        self.update(|s| {
            s.loading = true;
            s.status = "Loading addons...".to_string();
            s.error = None;
        });
        let addon = self
            .api
            .fetch_addon(StremioApiClient::default_addon_url())
            .await?;
        let addons = vec![addon];
        self.update(|s| {
            s.addons = addons;
            s.status = "Loading board...".to_string();
        });
        self.load_board().await?;
        Ok(())
    }

    async fn login(&self, email: String, password: String) -> Result<()> {
        self.update(|s| {
            s.loading = true;
            s.status = "Signing in...".to_string();
            s.error = None;
        });
        let creds = self.api.login(&email, &password).await?;
        let addons = self.api.fetch_addon_collection(&creds).await?;
        self.update(|s| {
            s.credentials = creds;
            s.addons = addons;
            s.status = "Signed in".to_string();
        });
        self.load_board().await?;
        Ok(())
    }

    async fn load_board(&self) -> Result<()> {
        let addons = self.state.read().addons.clone();
        if addons.is_empty() {
            self.update(|s| {
                s.loading = false;
                s.status = "No addons installed".to_string();
            });
            return Ok(());
        }
        self.update(|s| {
            s.loading = true;
            s.status = "Loading catalogs...".to_string();
            s.error = None;
            s.active_view = View::Board;
        });

        let mut catalogs = Vec::new();
        for addon in &addons {
            for cat in addon
                .manifest
                .catalogs
                .iter()
                .filter(|c| c.extra.iter().all(|e| !e.is_required))
            {
                match self.api.fetch_catalog(addon, cat, &[]).await {
                    Ok(catalog) => catalogs.push(catalog),
                    Err(e) => {
                        warn!(
                            "catalog load failed for {}/{}: {:#}",
                            addon.manifest.name, cat.id, e
                        );
                    }
                }
                if catalogs.len() >= 8 {
                    break;
                }
            }
            if catalogs.len() >= 8 {
                break;
            }
        }

        self.update(|s| {
            s.catalogs = catalogs;
            s.loading = false;
            s.status = "Board ready".to_string();
        });
        info!("board loaded");
        Ok(())
    }

    async fn search(&self, query: String) -> Result<()> {
        let q = query.trim().to_string();
        self.update(|s| {
            s.loading = true;
            s.status = format!("Searching for \"{}\"...", q);
            s.search_query = q.clone();
            s.error = None;
            s.active_view = View::Search;
        });
        if q.is_empty() {
            self.update(|s| {
                s.catalogs.clear();
                s.loading = false;
                s.status = "Enter a search query".to_string();
            });
            return Ok(());
        }
        let addons = self.state.read().addons.clone();
        let mut catalogs = Vec::new();
        for addon in &addons {
            for cat in addon.manifest.catalogs.iter() {
                let supports_search = cat.extra.iter().any(|e| e.name == "search");
                if !supports_search {
                    continue;
                }
                match self
                    .api
                    .fetch_catalog(addon, cat, &[("search", q.as_str())])
                    .await
                {
                    Ok(catalog) => {
                        if !catalog.items.is_empty() {
                            catalogs.push(catalog);
                        }
                    }
                    Err(e) => warn!(
                        "search failed for {}/{}: {:#}",
                        addon.manifest.name, cat.id, e
                    ),
                }
            }
        }
        self.update(|s| {
            s.catalogs = catalogs;
            s.loading = false;
            s.status = if s.catalogs.is_empty() {
                "No results".to_string()
            } else {
                "Search results".to_string()
            };
        });
        Ok(())
    }

    async fn open_detail(&self, r#type: String, id: String) -> Result<()> {
        self.update(|s| {
            s.loading = true;
            s.status = "Loading details...".to_string();
            s.error = None;
            s.selected_streams.clear();
            s.active_view = View::Detail;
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
        self.update(|s| {
            s.selected_meta = Some(meta);
            s.loading = false;
            s.status = "Details loaded".to_string();
        });
        Ok(())
    }

    async fn load_streams(&self, r#type: String, id: String) -> Result<()> {
        self.update(|s| {
            s.loading = true;
            s.status = "Loading streams...".to_string();
            s.error = None;
        });
        let addons = self.state.read().addons.clone();
        let mut streams = Vec::new();
        for addon in &addons {
            if !self
                .api
                .addon_supports(addon, "stream", Some(r#type.as_str()), Some(id.as_str()))
            {
                continue;
            }
            match self.api.fetch_streams(addon, &r#type, &id).await {
                Ok(mut s) => {
                    // annotate stream names with addon when missing
                    for st in &mut s {
                        if st.name.is_none() {
                            st.name = Some(addon.manifest.name.clone());
                        }
                    }
                    streams.extend(s);
                }
                Err(e) => warn!("stream fetch failed on {}: {:#}", addon.manifest.name, e),
            }
        }
        self.update(|s| {
            s.selected_streams = streams;
            s.loading = false;
            s.status = if s.selected_streams.is_empty() {
                "No streams found. Install a stream addon.".to_string()
            } else {
                "Streams loaded".to_string()
            };
        });
        Ok(())
    }

    async fn add_addon(&self, manifest_url: String) -> Result<()> {
        self.update(|s| {
            s.loading = true;
            s.status = "Installing addon...".to_string();
            s.error = None;
        });
        let addon = self.api.fetch_addon(manifest_url.trim()).await?;
        self.update(|s| {
            if !s.addons.iter().any(|a| a.manifest.id == addon.manifest.id) {
                s.addons.push(addon);
            }
            s.loading = false;
            s.status = "Addon installed".to_string();
        });
        self.load_board().await?;
        Ok(())
    }
}
