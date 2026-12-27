use crate::mica::{
    apply_titlebar_colors, configure_app_window, current_window_size, exit_fullscreen_if_active,
    open_uri, set_fullscreen_chrome, toggle_fullscreen, window_hwnd, BackdropController, MicaStyle,
};
use crate::overlay;
use crate::player;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use stremio_core_rs::addon::AddonResource;
use stremio_core_rs::{
    format_date_short, AppAction, AppState, AppStore, CatalogItem, LibraryItem, MetaDetail, Stream,
    Subtitle, ThemePreference, View,
};
use windows::core::{implement, IInspectable, Interface, Result, HSTRING};
use windows::Foundation::TypedEventHandler;
use windows::System::{VirtualKey, VirtualKeyModifiers};
use windows::UI::Text::FontWeight;
use windows::UI::Xaml::Interop::TypeName;
use windows_app::Microsoft::UI::Dispatching::{DispatcherQueue, DispatcherQueueHandler};
use windows_app::Microsoft::UI::Windowing::AppWindow;
use windows_app::Microsoft::UI::Xaml as mux;
use windows_app::Microsoft::UI::Xaml::Automation::AutomationProperties;
use windows_app::Microsoft::UI::Xaml::Controls as mxc;
use windows_app::Microsoft::UI::Xaml::Controls::Primitives::RangeBaseValueChangedEventHandler;
use windows_app::Microsoft::UI::Xaml::Controls::XamlControlsResources;
use windows_app::Microsoft::UI::Xaml::Input::{
    DoubleTappedEventHandler, KeyboardAccelerator, KeyboardAcceleratorInvokedEventArgs,
    KeyboardAcceleratorPlacementMode, PointerEventHandler,
};
use windows_app::Microsoft::UI::Xaml::Markup::{
    IXamlMetadataProvider, IXamlMetadataProvider_Impl, XmlnsDefinition,
};
use windows_app::Microsoft::UI::Xaml::Media as mxm;
use windows_app::Microsoft::UI::Xaml::XamlTypeInfo::XamlControlsXamlMetaDataProvider;
use windows_app::Microsoft::UI::Xaml::{
    Application, IApplicationOverrides, IApplicationOverrides_Impl, LaunchActivatedEventArgs,
    Window, WindowEventArgs,
};

fn h(s: &str) -> HSTRING {
    HSTRING::from(s)
}

const FONT_FAMILY_WIN11: &str = "Segoe UI Variable";
const FONT_SEMIBOLD: FontWeight = FontWeight { Weight: 600 };
const FONT_BOLD: FontWeight = FontWeight { Weight: 700 };
const MAX_IMAGE_CACHE: usize = 256;

// Refined Windows 11 Media Player / Fluent dark surfaces tuned for crisp rendering over Mica.
const SURFACE_TRANSPARENT: u32 = 0x00_00_00_00;
const SURFACE_TOPBAR: u32 = 0x1A_0E_0E_14;
const SURFACE_RAIL: u32 = 0x28_11_11_18;
const SURFACE_CARD: u32 = 0x6E_1E_1E_28;
const SURFACE_CARD_ELEVATED: u32 = 0x8C_24_24_30;
const SURFACE_CARD_ACTIVE: u32 = 0x9E_2C_27_46;
const SURFACE_POSTER_FALLBACK: u32 = 0xCC_1E_1E_28;
const SURFACE_HERO_SCRIM: u32 = 0xC8_0A_0A_10;
const SURFACE_PLAYER_DECK: u32 = 0xEC_12_12_18;
const BORDER_SUBTLE: u32 = 0x16_FF_FF_FF;
const BORDER_ACCENT: u32 = 0xCC_8B_6B_FF;
const STREMIO_PURPLE: u32 = 0xFF_7B_5B_F5;
const STREMIO_PURPLE_SOFT: u32 = 0x34_8B_6B_FF;
const TEXT_PRIMARY: u32 = 0xFF_F5_F5_F8;
const TEXT_SECONDARY: u32 = 0xFF_B4_B4_C2;
const TEXT_MUTED: u32 = 0xFF_84_84_96;
const WARNING_SURFACE: u32 = 0xEA_2C_1E_0A;
const WARNING_BORDER: u32 = 0xA8_FF_B9_00;
const WARNING_ACCENT: u32 = 0xFF_FF_B9_00;
const WARNING_TEXT_DARK: u32 = 0xFF_14_12_0E;
const STATUS_OK_BG: u32 = 0x38_22_B3_65;
const STATUS_WARN_BG: u32 = 0x48_FF_9D_00;
/// White text for accent-colored backgrounds — stays white in both themes.
const TEXT_ON_ACCENT: u32 = 0xFF_FF_FF_FF;

/// Maps a dark-palette color to its light-theme equivalent when the effective theme
/// is light. Unlisted colors (video black, image scrims' text, warning amber, status
/// badges, over-image elements) pass through unchanged. Accent-driven colors follow
/// the Windows system accent in both themes.
fn map_color(color: u32) -> u32 {
    if !crate::theme::is_light() {
        return match color {
            STREMIO_PURPLE => crate::theme::accent(),
            STREMIO_PURPLE_SOFT => crate::theme::accent_with_alpha(0x34),
            BORDER_ACCENT => crate::theme::accent_with_alpha(0xCC),
            SURFACE_CARD_ACTIVE => crate::theme::accent_with_alpha(0x9E),
            other => other,
        };
    }
    match color {
        STREMIO_PURPLE => crate::theme::accent(),
        STREMIO_PURPLE_SOFT => crate::theme::accent_with_alpha(0x34),
        BORDER_ACCENT => crate::theme::accent_with_alpha(0xCC),
        SURFACE_CARD_ACTIVE => crate::theme::accent_with_alpha(0x33),
        SURFACE_TOPBAR => 0x1A_FA_FA_FC,
        SURFACE_RAIL => 0x28_FA_FA_FC,
        SURFACE_CARD => 0x6E_FF_FF_FF,
        SURFACE_CARD_ELEVATED => 0x8C_FF_FF_FF,
        SURFACE_POSTER_FALLBACK => 0xCC_E8_E8_EC,
        SURFACE_HERO_SCRIM => 0xC8_F6_F6_F8,
        SURFACE_PLAYER_DECK => 0xEC_F6_F6_FA,
        BORDER_SUBTLE => 0x1F_00_00_00,
        TEXT_PRIMARY => 0xFF_1B_1B_1F,
        TEXT_SECONDARY => 0xFF_5D_5D_66,
        TEXT_MUTED => 0xFF_6E_6E_78,
        // Inline literals used at call sites:
        0xFF_0E_0D_16 => 0xFF_F3_F3_F6, // root fallback background
        0x2A_FF_FF_FF => 0x2A_00_00_00, // play button fill
        other => other,
    }
}

fn requested_theme(pref: ThemePreference) -> mux::ElementTheme {
    match pref {
        ThemePreference::System => mux::ElementTheme::Default,
        ThemePreference::Light => mux::ElementTheme::Light,
        ThemePreference::Dark => mux::ElementTheme::Dark,
    }
}

#[implement(IApplicationOverrides, IXamlMetadataProvider)]
pub struct App {
    window: RefCell<Option<Window>>,
    provider: XamlControlsXamlMetaDataProvider,
    store: Arc<AppStore>,
}

struct UiHandles {
    window: Window,
    dispatcher_queue: DispatcherQueue,
    app_window: Option<AppWindow>,
    backdrop: Option<BackdropController>,
    root: mxc::Grid,
    top_row: mxc::RowDefinition,
    title_bar: mxc::Grid,
    top_bar_border: mxc::Border,
    brand_title: mxc::TextBlock,
    right_actions: mxc::StackPanel,
    last_theme_rev: u32,
    rail_host: mxc::Border,
    rail_stack: mxc::StackPanel,
    rail_settings_host: mxc::Grid,
    back_btn: mxc::Button,
    content: mxc::Grid,
    loading_bar: mxc::ProgressBar,
    error_bar: mxc::InfoBar,
    status_text: mxc::TextBlock,
    search_box: mxc::AutoSuggestBox,
    codec_warning_btn: mxc::Button,
    store: Arc<AppStore>,
    last_rendered_rev: u64,
    was_search_view: bool,
    was_in_player: bool,
}

struct PlayerUiHandles {
    video_stage: mxc::Grid,
    seek_slider: mxc::Slider,
    elapsed_tb: mxc::TextBlock,
    duration_tb: mxc::TextBlock,
    play_pause_btn: mxc::Button,
    was_fullscreen: bool,
    last_input: Instant,
    last_cursor: Option<(i32, i32)>,
    last_playing: Option<bool>,
    last_elapsed_sec: u64,
    last_duration_sec: u64,
    last_synced_sec: u64,
    active_meta: Option<MetaDetail>,
    active_video_id: Option<String>,
    store: Arc<AppStore>,
    poller_alive: Arc<AtomicBool>,
}

impl Drop for PlayerUiHandles {
    fn drop(&mut self) {
        self.poller_alive.store(false, Ordering::Relaxed);
    }
}

static SYNCING_SEEK: AtomicBool = AtomicBool::new(false);
static BOARD_CODEC_BANNER_DISMISSED: AtomicBool = AtomicBool::new(false);
static IS_FULLSCREEN: AtomicBool = AtomicBool::new(false);

thread_local! {
    static UI: RefCell<Option<UiHandles>> = RefCell::new(None);
    static PLAYER_UI: RefCell<Option<PlayerUiHandles>> = RefCell::new(None);
    static IMAGE_CACHE: RefCell<HashMap<(String, i32), mxm::Imaging::BitmapImage>> =
        RefCell::new(HashMap::new());
    static UI_SETTINGS: RefCell<Option<windows::UI::ViewManagement::UISettings>> =
        RefCell::new(None);
}

/// Persists and cloud-syncs the current playback position before closing or switching away.
fn flush_playback_progress() {
    let progress = player::playback_progress();
    PLAYER_UI.with(|slot| {
        if let Some(ui) = slot.borrow().as_ref() {
            if let (Some((pos, dur, _)), Some(meta)) = (progress, ui.active_meta.as_ref()) {
                if dur > 10.0 && pos >= 3.0 {
                    ui.store.dispatch(AppAction::RecordPlaybackProgress {
                        meta: meta.clone(),
                        video_id: ui.active_video_id.clone(),
                        position_seconds: pos,
                        duration_seconds: dur,
                    });
                }
            }
        }
    });
}

/// Releases all WinUI/WinRT COM handles stored in thread-local state before WinUI/COM shutdown.
/// Prevents `combase.dll` access violations when thread-locals drop after `Application::Start`.
pub fn shutdown_ui() {
    flush_playback_progress();
    PLAYER_UI.with(|slot| *slot.borrow_mut() = None);
    player::shutdown();
    overlay::shutdown();
    IMAGE_CACHE.with(|cache| cache.borrow_mut().clear());
    UI.with(|ui| {
        if let Some(mut handles) = ui.borrow_mut().take() {
            if let Some(backdrop) = handles.backdrop.as_mut() {
                backdrop.close();
            }
            handles.backdrop = None;
        }
    });
}

impl App {
    pub fn new(store: Arc<AppStore>) -> Result<Self> {
        Ok(Self {
            window: RefCell::new(None),
            provider: XamlControlsXamlMetaDataProvider::new()?,
            store,
        })
    }
}

impl IApplicationOverrides_Impl for App {
    fn OnLaunched(&self, _: &Option<LaunchActivatedEventArgs>) -> Result<()> {
        Application::Current()?
            .Resources()?
            .MergedDictionaries()?
            .Append(XamlControlsResources::new()?)?;

        let initial_state = self.store.snapshot();
        let initial_style = MicaStyle::from_alt_flag(initial_state.preferences.mica_alt);

        // Apply the themed palette before any brush is created: the effective mode comes
        // from the user's preference combined with the system mode tracked in theme.rs.
        let initial_light = match initial_state.preferences.theme {
            ThemePreference::System => crate::theme::system_is_light(),
            ThemePreference::Light => true,
            ThemePreference::Dark => false,
        };
        crate::theme::set_effective_light(initial_light);

        let window = Window::new()?;
        let _ = window.SetTitle(&h("StremioRS"));
        let _ = window.SetExtendsContentIntoTitleBar(true);

        let app_window = configure_app_window(
            &window,
            initial_state.preferences.window_width,
            initial_state.preferences.window_height,
        );

        let backdrop = match BackdropController::attach(&window, initial_style) {
            Ok(controller) => Some(controller),
            Err(error) => {
                tracing::warn!("Unable to attach Windows 11 Mica backdrop: {error}");
                None
            }
        };

        let (
            root,
            top_row,
            title_bar,
            top_bar_border,
            brand_title,
            right_actions,
            rail_host,
            rail_stack,
            rail_settings_host,
            back_btn,
            content,
            loading_bar,
            error_bar,
            status_text,
            search_box,
            codec_warning_btn,
            dispatcher_queue,
        ) = build_shell(&window, backdrop.is_some(), &self.store)?;
        let init_theme = requested_theme(initial_state.preferences.theme);
        root.SetRequestedTheme(init_theme)?;
        let _ = title_bar.SetRequestedTheme(init_theme);
        window.SetContent(&root)?;
        let _ = window.SetTitleBar(&title_bar);

        let handles = UiHandles {
            window: window.clone(),
            dispatcher_queue: dispatcher_queue.clone(),
            app_window: app_window.clone(),
            backdrop,
            root: root.clone(),
            top_row,
            title_bar,
            top_bar_border,
            brand_title,
            right_actions,
            last_theme_rev: crate::theme::rev(),
            rail_host,
            rail_stack,
            rail_settings_host,
            back_btn,
            content,
            loading_bar,
            error_bar,
            status_text,
            search_box,
            codec_warning_btn,
            store: Arc::clone(&self.store),
            last_rendered_rev: 0,
            was_search_view: false,
            was_in_player: false,
        };
        wire_search(&handles)?;
        UI.with(|ui| *ui.borrow_mut() = Some(handles));

        // Follow Windows system theme + accent changes at runtime. The handler re-reads
        // UISettings and re-renders on the UI thread; render_state applies the new palette.
        if let Some(settings) = crate::theme::ui_settings() {
            let dq = dispatcher_queue.clone();
            let settings_handler = TypedEventHandler::<
                windows::UI::ViewManagement::UISettings,
                IInspectable,
            >::new(move |_s, _a| {
                crate::theme::refresh_from_system();
                let _ = dq.TryEnqueue(&DispatcherQueueHandler::new(move || {
                    force_rerender_current_page();
                    Ok(())
                }));
                Ok(())
            });
            let _ = settings.ColorValuesChanged(&settings_handler);
            UI_SETTINGS.with(|slot| *slot.borrow_mut() = Some(settings));
        }

        let store_close = Arc::clone(&self.store);
        let closed_handler =
            TypedEventHandler::<IInspectable, WindowEventArgs>::new(move |_sender, _args| {
                UI.with(|ui| {
                    if let Some(handles) = ui.borrow().as_ref() {
                        if let Some(app_win) = handles.app_window.as_ref() {
                            if let Some(size) = current_window_size(app_win) {
                                store_close.dispatch(AppAction::UpdatePreferences {
                                    mica_alt: None,
                                    theme: None,
                                    streaming_server_url: None,
                                    window_size: Some(size),
                                });
                            }
                        }
                    }
                });
                shutdown_ui();
                Ok(())
            });
        let _ = window.Closed(&closed_handler);

        // Track AppWindow presenter changes so fullscreen chrome hiding stays in sync
        // even when the user triggers fullscreen via Win+Shift+Enter or the title bar.
        if let Some(ref app_win) = app_window {
            let dq_fs = dispatcher_queue.clone();
            let changed_handler = TypedEventHandler::<
                AppWindow,
                windows_app::Microsoft::UI::Windowing::AppWindowChangedEventArgs,
            >::new(move |sender, args| {
                if let (Some(sender), Some(args)) = (sender, args) {
                    if args.DidPresenterChange().unwrap_or(false) {
                        let is_fs = sender
                                    .Presenter()
                                    .ok()
                                    .and_then(|p| p.Kind().ok())
                                    .map(|k| {
                                        k == windows_app::Microsoft::UI::Windowing::AppWindowPresenterKind::FullScreen
                                    })
                                    .unwrap_or(false);
                        set_fullscreen_chrome(&sender, is_fs);
                        IS_FULLSCREEN.store(is_fs, Ordering::SeqCst);
                        let _ = dq_fs.TryEnqueue(&DispatcherQueueHandler::new(move || {
                            force_rerender_current_page();
                            Ok(())
                        }));
                    }
                }
                Ok(())
            });
            let _ = app_win.Changed(&changed_handler);
        }

        let store = Arc::clone(&self.store);
        let dq = dispatcher_queue.clone();
        store.subscribe(Box::new(move |state| {
            let state = state.clone();
            let _ = dq.TryEnqueue(&DispatcherQueueHandler::new(move || {
                let _ = render_state(state.clone());
                Ok(())
            }));
        }));
        // Always render a fresh snapshot taken AFTER `subscribe` so concurrent Bootstrap
        // updates that completed during window creation are never missed.
        render_state(self.store.snapshot())?;

        *self.window.borrow_mut() = Some(window.clone());
        window.Activate()?;
        Ok(())
    }
}

impl IXamlMetadataProvider_Impl for App {
    fn GetXamlType(
        &self,
        r#type: &TypeName,
    ) -> Result<windows_app::Microsoft::UI::Xaml::Markup::IXamlType> {
        self.provider.GetXamlType(r#type)
    }

    fn GetXamlTypeByFullName(
        &self,
        fullname: &HSTRING,
    ) -> Result<windows_app::Microsoft::UI::Xaml::Markup::IXamlType> {
        self.provider.GetXamlTypeByFullName(fullname)
    }

    fn GetXmlnsDefinitions(&self) -> Result<windows::core::Array<XmlnsDefinition>> {
        self.provider.GetXmlnsDefinitions()
    }
}

#[allow(clippy::type_complexity)]
fn build_shell(
    window: &Window,
    has_mica: bool,
    store: &Arc<AppStore>,
) -> Result<(
    mxc::Grid,
    mxc::RowDefinition,
    mxc::Grid,
    mxc::Border,
    mxc::TextBlock,
    mxc::StackPanel,
    mxc::Border,
    mxc::StackPanel,
    mxc::Grid,
    mxc::Button,
    mxc::Grid,
    mxc::ProgressBar,
    mxc::InfoBar,
    mxc::TextBlock,
    mxc::AutoSuggestBox,
    mxc::Button,
    DispatcherQueue,
)> {
    let root = mxc::Grid::new()?;
    // RequestedTheme is applied by OnLaunched from the user's preference; built-in
    // controls then follow it while custom brushes go through map_color.
    let root_bg = if has_mica {
        SURFACE_TRANSPARENT
    } else {
        0xFF_0E_0D_16
    };
    root.SetBackground(&solid_brush(root_bg)?)?;

    let row_defs = root.RowDefinitions()?;
    let top_row = mxc::RowDefinition::new()?;
    top_row.SetHeight(mux::GridLength {
        Value: 48.0,
        GridUnitType: mux::GridUnitType::Pixel,
    })?;
    let body_row = mxc::RowDefinition::new()?;
    body_row.SetHeight(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    row_defs.Append(&top_row)?;
    row_defs.Append(&body_row)?;

    // Unified Windows 11 48px title bar across all views (including Player) so the
    // Back button never shifts position or duplicates across screens.
    let top_bar_border = mxc::Border::new()?;
    top_bar_border.SetBackground(&solid_brush(SURFACE_TOPBAR)?)?;
    mxc::Grid::SetRow(&top_bar_border, 0)?;

    let top_bar = mxc::Grid::new()?;
    top_bar.SetBackground(&solid_brush(SURFACE_TRANSPARENT)?)?;
    let top_cols = top_bar.ColumnDefinitions()?;
    for (val, unit) in [
        (54.0, mux::GridUnitType::Pixel), // Fixed consistent Back button slot across all views
        (240.0, mux::GridUnitType::Pixel), // App logo + contextual title ("StremioRS" / film name)
        (1.0, mux::GridUnitType::Star),   // Centered Search pill + drag area
        (240.0, mux::GridUnitType::Pixel), // Status + Codec warning + Account
        (148.0, mux::GridUnitType::Pixel), // Native Windows 11 Min/Max/Close reserve
    ] {
        let cd = mxc::ColumnDefinition::new()?;
        cd.SetWidth(mux::GridLength {
            Value: val,
            GridUnitType: unit,
        })?;
        top_cols.Append(&cd)?;
    }

    // Col 0: Consistent top-left Back button (identical position in Browse, Detail & Player)
    let back_btn = fluent_icon_button(mxc::Symbol::Back, 34.0, "Back", "Back (Alt+Left)")?;
    back_btn.SetHorizontalAlignment(mux::HorizontalAlignment::Center)?;
    back_btn.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    back_btn.SetIsEnabled(false)?;
    attach_accelerator(&back_btn, VirtualKey::Left, VirtualKeyModifiers::Menu, None);
    let store_back = Arc::clone(store);
    let back_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        if store_back.snapshot().active_view == View::Player {
            flush_playback_progress();
            PLAYER_UI.with(|slot| *slot.borrow_mut() = None);
            player::shutdown();
            overlay::hide_all();
            store_back.dispatch(AppAction::ClosePlayer);
        } else {
            store_back.dispatch(AppAction::GoBack);
        }
        Ok(())
    });
    back_btn.Click(&back_handler)?;
    mxc::Grid::SetColumn(&back_btn, 0)?;
    top_bar.Children()?.Append(&back_btn)?;

    // Col 1: StremioRS Fluent app logo + title ("StremioRS" or playing film title)
    let left_nav = mxc::StackPanel::new()?;
    left_nav.SetOrientation(mxc::Orientation::Horizontal)?;
    left_nav.SetSpacing(10.0)?;
    left_nav.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    left_nav.SetMargin(mux::Thickness {
        Left: 2.0,
        Top: 0.0,
        Right: 8.0,
        Bottom: 0.0,
    })?;

    let emblem_btn = mxc::Button::new()?;
    emblem_btn.SetWidth(32.0)?;
    emblem_btn.SetHeight(32.0)?;
    emblem_btn.SetPadding(mux::Thickness {
        Left: 2.0,
        Top: 2.0,
        Right: 2.0,
        Bottom: 2.0,
    })?;
    emblem_btn.SetCornerRadius(corner_radius(8.0))?;
    emblem_btn.SetBackground(&solid_brush(SURFACE_TRANSPARENT)?)?;
    emblem_btn.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    emblem_btn.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    set_accessibility(&emblem_btn, "Home", "Go to Board");
    if let Some(logo_img) = load_local_logo_image(26.0) {
        emblem_btn.SetContent(&logo_img)?;
    } else {
        emblem_btn.SetBackground(&solid_brush(STREMIO_PURPLE)?)?;
        emblem_btn.SetForeground(&solid_brush(TEXT_ON_ACCENT)?)?;
        let emblem_icon = mxc::SymbolIcon::CreateInstanceWithSymbol(mxc::Symbol::Play)?;
        emblem_btn.SetContent(&emblem_icon)?;
    }
    let store_home = Arc::clone(store);
    let home_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        if store_home.snapshot().active_view == View::Player {
            flush_playback_progress();
            PLAYER_UI.with(|slot| *slot.borrow_mut() = None);
            player::shutdown();
            overlay::hide_all();
        }
        store_home.dispatch(AppAction::SetView(View::Board));
        Ok(())
    });
    emblem_btn.Click(&home_handler)?;
    left_nav.Children()?.Append(&emblem_btn)?;

    let brand_title = styled_text("StremioRS", 15.0, TEXT_PRIMARY, Some(FONT_SEMIBOLD))?;
    brand_title.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    brand_title.SetMaxWidth(185.0)?;
    brand_title.SetMaxLines(1)?;
    brand_title.SetTextTrimming(mux::TextTrimming::CharacterEllipsis)?;
    left_nav.Children()?.Append(&brand_title)?;

    mxc::Grid::SetColumn(&left_nav, 1)?;
    top_bar.Children()?.Append(&left_nav)?;

    // Col 2: Stremio's iconic centered Search or paste link pill bar
    let search_box = mxc::AutoSuggestBox::new()?;
    search_box.SetPlaceholderText(&h("Search or paste link"))?;
    search_box.SetQueryIcon(&mxc::SymbolIcon::CreateInstanceWithSymbol(
        mxc::Symbol::Find,
    )?)?;
    search_box.SetCornerRadius(corner_radius(16.0))?;
    search_box.SetWidth(420.0)?;
    search_box.SetMaxWidth(460.0)?;
    search_box.SetHorizontalAlignment(mux::HorizontalAlignment::Center)?;
    search_box.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    let _ = AutomationProperties::SetName(&search_box, &h("Search or paste link"));
    mxc::Grid::SetColumn(&search_box, 2)?;
    top_bar.Children()?.Append(&search_box)?;

    // Col 3: Compact status + Account button
    let right_actions = mxc::StackPanel::new()?;
    right_actions.SetOrientation(mxc::Orientation::Horizontal)?;
    right_actions.SetSpacing(8.0)?;
    right_actions.SetHorizontalAlignment(mux::HorizontalAlignment::Right)?;
    right_actions.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    right_actions.SetMargin(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 8.0,
        Bottom: 0.0,
    })?;

    let status_text = styled_text("Ready", 11.0, TEXT_MUTED, None)?;
    status_text.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    status_text.SetMaxWidth(175.0)?;
    status_text.SetMaxLines(1)?;
    status_text.SetTextTrimming(mux::TextTrimming::CharacterEllipsis)?;
    right_actions.Children()?.Append(&status_text)?;

    // Persistent HEVC / Dolby codec warning button — visible whenever required Microsoft
    // Store extensions are missing. Clicking opens the Store page or codec settings.
    let codec_warning_btn = mxc::Button::new()?;
    codec_warning_btn.SetWidth(34.0)?;
    codec_warning_btn.SetHeight(34.0)?;
    codec_warning_btn.SetPadding(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    codec_warning_btn.SetCornerRadius(corner_radius(8.0))?;
    codec_warning_btn.SetBackground(&solid_brush(WARNING_ACCENT)?)?;
    codec_warning_btn.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    codec_warning_btn.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    if let Ok(warn_icon) = mxc::SymbolIcon::CreateInstanceWithSymbol(mxc::Symbol::Important) {
        let _ = warn_icon.SetForeground(&solid_brush(WARNING_TEXT_DARK)?);
        let _ = codec_warning_btn.SetContent(&warn_icon);
    }
    set_accessibility(
        &codec_warning_btn,
        "Missing HEVC codec — install from Microsoft Store",
        "HEVC Video Extension missing! Click to install from Microsoft Store",
    );
    codec_warning_btn.SetVisibility(mux::Visibility::Collapsed)?;
    let store_codec = Arc::clone(store);
    let codec_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        let codecs = player::codec_support();
        if !codecs.hevc {
            let _ = open_uri(player::MS_STORE_HEVC_URL);
        } else if !codecs.dolby_audio() {
            let _ = open_uri(player::MS_STORE_DOLBY_URL);
        } else {
            store_codec.dispatch(AppAction::SetView(View::Settings));
        }
        Ok(())
    });
    codec_warning_btn.Click(&codec_handler)?;
    right_actions.Children()?.Append(&codec_warning_btn)?;

    let acct_btn = fluent_icon_button(
        mxc::Symbol::Contact,
        34.0,
        "Account and Settings",
        "Account & Settings",
    )?;
    let store_acct = Arc::clone(store);
    let acct_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        store_acct.dispatch(AppAction::SetView(View::Settings));
        Ok(())
    });
    acct_btn.Click(&acct_handler)?;
    right_actions.Children()?.Append(&acct_btn)?;

    mxc::Grid::SetColumn(&right_actions, 3)?;
    top_bar.Children()?.Append(&right_actions)?;

    top_bar_border.SetChild(&top_bar)?;
    root.Children()?.Append(&top_bar_border)?;

    // Body: Slim 84px Stremio Left Rail + Main Content Workspace
    let body = mxc::Grid::new()?;
    mxc::Grid::SetRow(&body, 1)?;
    let body_cols = body.ColumnDefinitions()?;
    let rail_col = mxc::ColumnDefinition::new()?;
    rail_col.SetWidth(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Auto,
    })?;
    let main_col = mxc::ColumnDefinition::new()?;
    main_col.SetWidth(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    body_cols.Append(&rail_col)?;
    body_cols.Append(&main_col)?;

    // Left slim vertical rail (Windows 11 Media Player / Stremio icon rail without harsh edges)
    let rail_host = mxc::Border::new()?;
    rail_host.SetWidth(80.0)?;
    rail_host.SetBackground(&solid_brush(SURFACE_RAIL)?)?;
    mxc::Grid::SetColumn(&rail_host, 0)?;

    let rail_grid = mxc::Grid::new()?;
    let rail_rows = rail_grid.RowDefinitions()?;
    let rail_top_row = mxc::RowDefinition::new()?;
    rail_top_row.SetHeight(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    let rail_bottom_row = mxc::RowDefinition::new()?;
    rail_bottom_row.SetHeight(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Auto,
    })?;
    rail_rows.Append(&rail_top_row)?;
    rail_rows.Append(&rail_bottom_row)?;

    let rail_stack = mxc::StackPanel::new()?;
    rail_stack.SetSpacing(6.0)?;
    rail_stack.SetMargin(mux::Thickness {
        Left: 6.0,
        Top: 12.0,
        Right: 6.0,
        Bottom: 8.0,
    })?;
    mxc::Grid::SetRow(&rail_stack, 0)?;
    rail_grid.Children()?.Append(&rail_stack)?;

    let rail_settings_host = mxc::Grid::new()?;
    rail_settings_host.SetMargin(mux::Thickness {
        Left: 6.0,
        Top: 6.0,
        Right: 6.0,
        Bottom: 12.0,
    })?;
    mxc::Grid::SetRow(&rail_settings_host, 1)?;
    rail_grid.Children()?.Append(&rail_settings_host)?;

    rail_host.SetChild(&rail_grid)?;
    body.Children()?.Append(&rail_host)?;

    // Right content stage with persistent top loading bar & dismissible InfoBar
    let stage = mxc::Grid::new()?;
    mxc::Grid::SetColumn(&stage, 1)?;
    let stage_rows = stage.RowDefinitions()?;
    let bar_row = mxc::RowDefinition::new()?;
    bar_row.SetHeight(mux::GridLength {
        Value: 3.0,
        GridUnitType: mux::GridUnitType::Pixel,
    })?;
    let page_row = mxc::RowDefinition::new()?;
    page_row.SetHeight(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    stage_rows.Append(&bar_row)?;
    stage_rows.Append(&page_row)?;

    let loading_bar = mxc::ProgressBar::new()?;
    loading_bar.SetIsIndeterminate(true)?;
    loading_bar.SetVisibility(mux::Visibility::Collapsed)?;
    mxc::Grid::SetRow(&loading_bar, 0)?;
    stage.Children()?.Append(&loading_bar)?;

    let content = mxc::Grid::new()?;
    mxc::Grid::SetRow(&content, 1)?;
    stage.Children()?.Append(&content)?;

    let error_bar = mxc::InfoBar::new()?;
    error_bar.SetIsOpen(false)?;
    error_bar.SetSeverity(mxc::InfoBarSeverity::Error)?;
    error_bar.SetTitle(&h("StremioRS"))?;
    error_bar.SetVerticalAlignment(mux::VerticalAlignment::Top)?;
    error_bar.SetMargin(mux::Thickness {
        Left: 24.0,
        Top: 10.0,
        Right: 24.0,
        Bottom: 0.0,
    })?;
    let store_clear = Arc::clone(store);
    let close_handler = TypedEventHandler::<mxc::InfoBar, mxc::InfoBarClosedEventArgs>::new(
        move |_sender, _args| {
            store_clear.dispatch(AppAction::ClearError);
            Ok(())
        },
    );
    let _ = error_bar.Closed(&close_handler);
    mxc::Grid::SetRow(&error_bar, 1)?;
    stage.Children()?.Append(&error_bar)?;

    body.Children()?.Append(&stage)?;
    root.Children()?.Append(&body)?;

    let dispatcher_queue = window.DispatcherQueue()?;
    Ok((
        root,
        top_row,
        top_bar,
        top_bar_border,
        brand_title,
        right_actions,
        rail_host,
        rail_stack,
        rail_settings_host,
        back_btn,
        content,
        loading_bar,
        error_bar,
        status_text,
        search_box,
        codec_warning_btn,
        dispatcher_queue,
    ))
}

fn rebuild_rail(
    rail_stack: &mxc::StackPanel,
    rail_settings_host: &mxc::Grid,
    active: View,
    store: &Arc<AppStore>,
) -> Result<()> {
    rail_stack.Children()?.Clear()?;
    rail_settings_host.Children()?.Clear()?;

    let items = [
        ("Board", mxc::Symbol::Home, View::Board),
        ("Discover", mxc::Symbol::ViewAll, View::Discover),
        ("Library", mxc::Symbol::Library, View::Library),
        ("Calendar", mxc::Symbol::Calendar, View::Calendar),
        ("Addons", mxc::Symbol::Shop, View::Addons),
    ];

    for (label, symbol, target) in items {
        let btn = rail_button(label, symbol, active == target, target, store)?;
        rail_stack.Children()?.Append(&btn)?;
    }

    let settings_btn = rail_button(
        "Settings",
        mxc::Symbol::Setting,
        active == View::Settings,
        View::Settings,
        store,
    )?;
    rail_settings_host.Children()?.Append(&settings_btn)?;
    Ok(())
}

fn rail_button(
    label: &str,
    symbol: mxc::Symbol,
    is_active: bool,
    target: View,
    store: &Arc<AppStore>,
) -> Result<mux::UIElement> {
    let container = mxc::Grid::new()?;

    let btn = mxc::Button::new()?;
    btn.SetHorizontalAlignment(mux::HorizontalAlignment::Stretch)?;
    btn.SetHeight(56.0)?;
    btn.SetPadding(mux::Thickness {
        Left: 4.0,
        Top: 6.0,
        Right: 4.0,
        Bottom: 6.0,
    })?;
    btn.SetCornerRadius(corner_radius(6.0))?;
    btn.SetBackground(&solid_brush(if is_active {
        STREMIO_PURPLE_SOFT
    } else {
        SURFACE_TRANSPARENT
    })?)?;
    btn.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;

    let stack = mxc::StackPanel::new()?;
    stack.SetSpacing(4.0)?;
    stack.SetHorizontalAlignment(mux::HorizontalAlignment::Center)?;

    let icon = mxc::SymbolIcon::CreateInstanceWithSymbol(symbol)?;
    stack.Children()?.Append(&icon)?;

    let text = styled_text(
        label,
        11.0,
        if is_active {
            TEXT_PRIMARY
        } else {
            TEXT_SECONDARY
        },
        if is_active { Some(FONT_SEMIBOLD) } else { None },
    )?;
    text.SetHorizontalAlignment(mux::HorizontalAlignment::Center)?;
    stack.Children()?.Append(&text)?;

    btn.SetContent(&stack)?;

    let store_clone = Arc::clone(store);
    let handler = mux::RoutedEventHandler::new(move |_s, _a| {
        match target {
            View::Board => {
                if store_clone.snapshot().catalogs.is_empty() {
                    store_clone.dispatch(AppAction::LoadBoard);
                } else {
                    store_clone.dispatch(AppAction::SetView(View::Board));
                }
            }
            View::Discover => {
                let snap = store_clone.snapshot();
                if snap.discover_catalogs.is_empty() {
                    store_clone.dispatch(AppAction::LoadDiscover {
                        media_type: snap.discover_type,
                        catalog_id: snap.discover_catalog_id,
                        genre: snap.discover_genre,
                    });
                } else {
                    store_clone.dispatch(AppAction::SetView(View::Discover));
                }
            }
            View::Library => store_clone.dispatch(AppAction::LoadLibrary),
            other => store_clone.dispatch(AppAction::SetView(other)),
        }
        Ok(())
    });
    btn.Click(&handler)?;
    container.Children()?.Append(&btn)?;

    if is_active {
        let accent = mxc::Border::new()?;
        accent.SetWidth(3.0)?;
        accent.SetHeight(20.0)?;
        accent.SetCornerRadius(corner_radius(1.5))?;
        accent.SetBackground(&solid_brush(STREMIO_PURPLE)?)?;
        accent.SetHorizontalAlignment(mux::HorizontalAlignment::Left)?;
        accent.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
        container.Children()?.Append(&accent)?;
    }

    Ok(container.cast()?)
}

fn wire_search(handles: &UiHandles) -> Result<()> {
    let store = Arc::clone(&handles.store);
    let handler = TypedEventHandler::<
        mxc::AutoSuggestBox,
        mxc::AutoSuggestBoxQuerySubmittedEventArgs,
    >::new(move |sender, _args| {
        if let Some(sender) = sender {
            let q = sender.Text()?.to_string();
            if !q.trim().is_empty() {
                store.dispatch(AppAction::Search { query: q });
            }
        }
        Ok(())
    });
    handles.search_box.QuerySubmitted(&handler)?;
    Ok(())
}

fn render_state(state: AppState) -> Result<()> {
    UI.with(|ui| {
        let mut guard = ui.borrow_mut();
        let Some(handles) = guard.as_mut() else {
            return Ok(());
        };

        // Theme changes (preference edits or system light/dark + accent changes) require
        // new brushes everywhere: update the effective mode, RequestedTheme, the Mica
        // backdrop, and shell chrome brushes, then force a full page rebuild below.
        let pref = state.preferences.theme;
        let want_light = match pref {
            ThemePreference::System => crate::theme::system_is_light(),
            ThemePreference::Light => true,
            ThemePreference::Dark => false,
        };
        let theme_rev = crate::theme::rev();
        let theme_changed =
            theme_rev != handles.last_theme_rev || want_light != crate::theme::is_light();
        if theme_changed {
            crate::theme::set_effective_light(want_light);
            handles.last_theme_rev = crate::theme::rev();
            let req = requested_theme(pref);
            let _ = handles.root.SetRequestedTheme(req);
            let _ = handles.title_bar.SetRequestedTheme(req);
            let _ = handles
                .root
                .SetBackground(&solid_brush(if handles.backdrop.is_some() {
                    SURFACE_TRANSPARENT
                } else {
                    0xFF_0E_0D_16
                })?);
            let _ = handles
                .top_bar_border
                .SetBackground(&solid_brush(SURFACE_TOPBAR)?);
            let _ = handles.rail_host.SetBackground(&solid_brush(SURFACE_RAIL)?);
            let _ = handles
                .brand_title
                .SetForeground(&solid_brush(TEXT_PRIMARY)?);
            let _ = handles.status_text.SetForeground(&solid_brush(TEXT_MUTED)?);
            if let Some(backdrop) = handles.backdrop.as_mut() {
                backdrop.set_dark(!want_light, &handles.window);
            }
            let _ = handles.window.SetTitleBar(&handles.title_bar);
            handles.last_rendered_rev = state.content_rev.wrapping_sub(1);
        }

        // Clear stale search text automatically when navigating away from Search.
        let in_search = state.active_view == View::Search;
        if handles.was_search_view && !in_search {
            let _ = handles.search_box.SetText(&h(""));
        }
        handles.was_search_view = in_search;

        // Lightweight chrome updates (no page tree rebuild).
        let is_fs = IS_FULLSCREEN.load(Ordering::SeqCst);
        let in_player = state.active_view == View::Player;
        if theme_changed || in_player != handles.was_in_player {
            if let Some(app_win) = handles.app_window.as_ref() {
                apply_titlebar_colors(app_win, in_player || !want_light);
            }
            handles.was_in_player = in_player;
        }
        let clean_status = single_line(&state.status);
        handles.status_text.SetText(&h(&clean_status))?;
        let _ = handles
            .loading_bar
            .SetVisibility(if state.loading && !is_fs {
                mux::Visibility::Visible
            } else {
                mux::Visibility::Collapsed
            });
        let _ = handles
            .back_btn
            .SetIsEnabled(state.can_go_back() || in_player);

        // Unified 48px Windows 11 title bar across ALL windowed views (including Player);
        // only collapse Row 0 to 0px in Fullscreen so cinema playback goes edge-to-edge.
        let _ = handles.top_row.SetHeight(mux::GridLength {
            Value: if is_fs { 0.0 } else { 48.0 },
            GridUnitType: mux::GridUnitType::Pixel,
        });
        let _ = handles.top_bar_border.SetVisibility(if is_fs {
            mux::Visibility::Collapsed
        } else {
            mux::Visibility::Visible
        });
        let media_title = player_media_title(&state);
        let title_label = if in_player {
            media_title.as_str()
        } else {
            "StremioRS"
        };
        let _ = handles.brand_title.SetText(&h(title_label));
        if in_player {
            overlay::set_title(&media_title);
        }
        let browse_vis = if in_player {
            mux::Visibility::Collapsed
        } else {
            mux::Visibility::Visible
        };
        let _ = handles.search_box.SetVisibility(browse_vis);
        let _ = handles.right_actions.SetVisibility(browse_vis);
        let topbar_bg = if in_player {
            0xE6_0A_0A_0E
        } else {
            SURFACE_TOPBAR
        };
        let title_fg = if in_player {
            TEXT_ON_ACCENT
        } else {
            TEXT_PRIMARY
        };
        let bar_theme = if in_player {
            mux::ElementTheme::Dark
        } else {
            requested_theme(pref)
        };
        let _ = handles
            .top_bar_border
            .SetBackground(&solid_brush(topbar_bg)?);
        let _ = handles.brand_title.SetForeground(&solid_brush(title_fg)?);
        let _ = handles.title_bar.SetRequestedTheme(bar_theme);
        let _ = handles.back_btn.SetRequestedTheme(bar_theme);

        // Show/hide the persistent top-bar codec warning button based on installed codecs.
        let codecs = player::codec_support();
        let _ = handles.codec_warning_btn.SetVisibility(
            if codecs.missing_required_codecs() && !is_fs {
                mux::Visibility::Visible
            } else {
                mux::Visibility::Collapsed
            },
        );

        if let Some(err) = &state.error {
            let _ = handles.error_bar.SetMessage(&h(err));
            let _ = handles.error_bar.SetIsOpen(true);
        } else {
            let _ = handles.error_bar.SetIsOpen(false);
        }

        if handles.last_rendered_rev == state.content_rev {
            return Ok(());
        }
        handles.last_rendered_rev = state.content_rev;

        if state.active_view != View::Player {
            flush_playback_progress();
            PLAYER_UI.with(|slot| *slot.borrow_mut() = None);
            player::shutdown();
            overlay::hide_all();
        }

        // Hide left icon rail during immersive cinema playback or fullscreen.
        let _ = handles
            .rail_host
            .SetVisibility(if state.active_view == View::Player || is_fs {
                mux::Visibility::Collapsed
            } else {
                mux::Visibility::Visible
            });
        rebuild_rail(
            &handles.rail_stack,
            &handles.rail_settings_host,
            state.active_view,
            &handles.store,
        )?;

        let children = handles.content.Children()?;
        children.Clear()?;

        let backdrop_label = handles
            .backdrop
            .as_ref()
            .map(|b| b.label())
            .unwrap_or("Standard Dark Surface");
        let backdrop_style = handles
            .backdrop
            .as_ref()
            .map(|b| b.style())
            .unwrap_or(MicaStyle::BaseAlt);

        let page = match state.active_view {
            View::Board => build_board_page(&state, &handles.store)?,
            View::Discover => build_discover_page(&state, &handles.store)?,
            View::Library => build_library_page(&state, &handles.store)?,
            View::Calendar => build_calendar_page(&state, &handles.store)?,
            View::Addons => build_addons_page(&state, &handles.store)?,
            View::Search => build_search_page(&state, &handles.store)?,
            View::Detail => build_detail_page(&state, &handles.store)?,
            View::Player => {
                let dq = handles.dispatcher_queue.clone();
                let parent_hwnd = crate::mica::window_hwnd(&handles.window);
                build_player_page(&state, &handles.store, dq, parent_hwnd)?
            }
            View::Settings => {
                build_settings_page(&state, &handles.store, backdrop_label, backdrop_style)?
            }
        };
        children.Append(&page)?;

        Ok(())
    })
}

/// Loads and caches a decoded `BitmapImage` capped to `decode_width` logical pixels (~95% lower RAM).
fn cached_bitmap(url: &str, decode_width: i32) -> Option<mxm::Imaging::BitmapImage> {
    let key = (url.to_string(), decode_width);
    IMAGE_CACHE.with(|cache_cell| {
        let mut cache = cache_cell.borrow_mut();
        if let Some(existing) = cache.get(&key) {
            return Some(existing.clone());
        }
        let uri = windows::Foundation::Uri::CreateUri(&h(url)).ok()?;
        let bitmap = mxm::Imaging::BitmapImage::CreateInstanceWithUriSource(&uri).ok()?;
        let _ = bitmap.SetDecodePixelType(mxm::Imaging::DecodePixelType::Logical);
        let _ = bitmap.SetDecodePixelWidth(decode_width);
        if cache.len() >= MAX_IMAGE_CACHE {
            cache.clear();
        }
        cache.insert(key, bitmap.clone());
        Some(bitmap)
    })
}

fn build_board_page(state: &AppState, store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let scroll = mxc::ScrollViewer::new()?;
    scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
    scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Disabled)?;

    let stack = mxc::StackPanel::new()?;
    stack.SetSpacing(12.0)?;
    stack.SetMargin(mux::Thickness {
        Left: 28.0,
        Top: 22.0,
        Right: 28.0,
        Bottom: 28.0,
    })?;

    // Prominent Windows 11 codec setup banner whenever HEVC or Dolby Audio extensions are missing.
    // When HEVC is missing the banner is non-dismissible; Dolby-only warnings can be dismissed.
    let codecs = player::codec_support();
    let show_codec_banner = codecs.missing_required_codecs()
        && (!codecs.hevc || !BOARD_CODEC_BANNER_DISMISSED.load(Ordering::Relaxed));
    if show_codec_banner {
        stack
            .Children()?
            .Append(&build_board_codec_warning_banner(&codecs, store)?)?;
    }

    // Top Continue Watching landscape row (signature default Stremio Board section):
    // only show in-progress, unwatched items.
    let continue_items = state.continue_watching_items();
    if !continue_items.is_empty() {
        stack
            .Children()?
            .Append(&build_continue_watching_row(&continue_items, store)?)?;
    }

    if state.loading && state.catalogs.is_empty() {
        let ring = mxc::ProgressRing::new()?;
        ring.SetIsActive(true)?;
        ring.SetWidth(42.0)?;
        ring.SetHeight(42.0)?;
        stack.Children()?.Append(&ring)?;
    }

    for catalog in &state.catalogs {
        let section = build_board_catalog_row(catalog, store, true)?;
        stack.Children()?.Append(&section)?;
    }

    if !state.loading && state.catalogs.is_empty() {
        let empty_row = mxc::StackPanel::new()?;
        empty_row.SetSpacing(12.0)?;
        empty_row.Children()?.Append(&muted_text(
            "No catalogs loaded yet. Check your internet connection or manage addons in the Addons tab.",
        )?)?;
        let retry = accent_button("Reload Board")?;
        let store_retry = Arc::clone(store);
        let handler = mux::RoutedEventHandler::new(move |_s, _a| {
            store_retry.dispatch(AppAction::RefreshBoard);
            Ok(())
        });
        retry.Click(&handler)?;
        empty_row.Children()?.Append(&retry)?;
        stack.Children()?.Append(&empty_row)?;
    }

    scroll.SetContent(&stack)?;
    Ok(scroll.cast()?)
}

fn build_continue_watching_row(
    items: &[&LibraryItem],
    store: &Arc<AppStore>,
) -> Result<mux::UIElement> {
    let panel = mxc::StackPanel::new()?;
    panel.SetSpacing(12.0)?;

    let header = row_header("Continue Watching", "See All >", {
        let store_lib = Arc::clone(store);
        move || store_lib.dispatch(AppAction::LoadLibrary)
    })?;
    panel.Children()?.Append(&header)?;

    let scroll = mxc::ScrollViewer::new()?;
    scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
    scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Disabled)?;

    let row = mxc::StackPanel::new()?;
    row.SetOrientation(mxc::Orientation::Horizontal)?;
    row.SetSpacing(14.0)?;
    row.SetMargin(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 20.0,
    })?;

    for item in items.iter().take(12) {
        let card = build_continue_card(item, store)?;
        row.Children()?.Append(&card)?;
    }

    scroll.SetContent(&row)?;
    panel.Children()?.Append(&scroll)?;
    Ok(panel.cast()?)
}

fn build_continue_card(item: &LibraryItem, store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let btn = mxc::Button::new()?;
    btn.SetVerticalAlignment(mux::VerticalAlignment::Top)?;
    btn.SetPadding(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    btn.SetBackground(&solid_brush(SURFACE_CARD)?)?;
    btn.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    btn.SetCornerRadius(corner_radius(8.0))?;

    let card = mxc::StackPanel::new()?;
    card.SetWidth(236.0)?;

    let media_box = mxc::Grid::new()?;
    media_box.SetWidth(236.0)?;
    media_box.SetHeight(132.0)?;
    media_box.SetBackground(&solid_brush(SURFACE_POSTER_FALLBACK)?)?;

    if let Some(poster) = &item.poster {
        if let Some(bitmap) = cached_bitmap(poster, 280) {
            let img = mxc::Image::new()?;
            img.SetStretch(mxm::Stretch::UniformToFill)?;
            img.SetSource(&bitmap)?;
            media_box.Children()?.Append(&img)?;
        }
    }

    // Play pill badge centered in Continue Watching card (borderless smooth Fluent disc)
    let play_badge = mxc::Border::new()?;
    play_badge.SetWidth(40.0)?;
    play_badge.SetHeight(40.0)?;
    play_badge.SetCornerRadius(corner_radius(20.0))?;
    play_badge.SetBackground(&solid_brush(0xCC_14_14_20)?)?;
    play_badge.SetHorizontalAlignment(mux::HorizontalAlignment::Center)?;
    play_badge.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    play_badge.SetChild(&mxc::SymbolIcon::CreateInstanceWithSymbol(
        mxc::Symbol::Play,
    )?)?;
    media_box.Children()?.Append(&play_badge)?;

    // Watch progress bar along bottom edge
    let pct = item.progress_fraction().unwrap_or(0.0);
    if pct > 0.0 {
        let track = mxc::Grid::new()?;
        track.SetHeight(4.0)?;
        track.SetVerticalAlignment(mux::VerticalAlignment::Bottom)?;
        track.SetBackground(&solid_brush(0x66_FF_FF_FF)?)?;

        let fill = mxc::Border::new()?;
        fill.SetHeight(4.0)?;
        fill.SetWidth((236.0 * pct as f64).clamp(12.0, 236.0))?;
        fill.SetHorizontalAlignment(mux::HorizontalAlignment::Left)?;
        fill.SetBackground(&solid_brush(STREMIO_PURPLE)?)?;
        track.Children()?.Append(&fill)?;
        media_box.Children()?.Append(&track)?;
    }

    card.Children()?.Append(&media_box)?;

    let footer = mxc::StackPanel::new()?;
    footer.SetPadding(mux::Thickness {
        Left: 10.0,
        Top: 8.0,
        Right: 10.0,
        Bottom: 8.0,
    })?;
    footer.SetSpacing(2.0)?;
    let title_text = if item.name.is_empty() {
        item.id.as_str()
    } else {
        item.name.as_str()
    };
    let name = styled_text(title_text, 13.0, TEXT_PRIMARY, Some(FONT_SEMIBOLD))?;
    name.SetMaxLines(1)?;
    footer.Children()?.Append(&name)?;

    let ep_badge = item
        .state
        .video_id
        .as_deref()
        .and_then(parse_season_episode_badge);
    let sub = match (ep_badge, item.is_watched(), pct > 0.0) {
        (Some(badge), true, _) => format!("{badge}  •  Watched"),
        (Some(badge), false, true) => {
            format!("{badge}  •  {}% watched", (pct * 100.0).round() as u32)
        }
        (Some(badge), false, false) => format!("{badge}  •  {}", item.r#type),
        (None, true, _) => format!("{}  •  Watched", item.r#type),
        (None, false, true) => format!(
            "{}  •  {}% watched",
            item.r#type,
            (pct * 100.0).round() as u32
        ),
        (None, false, false) => format!("In Library  •  {}", item.r#type),
    };
    footer
        .Children()?
        .Append(&styled_text(&sub, 11.0, TEXT_MUTED, None)?)?;
    card.Children()?.Append(&footer)?;

    btn.SetContent(&card)?;
    let store_clone = Arc::clone(store);
    let item_type = item.r#type.clone();
    let item_id = item.id.clone();
    let handler = mux::RoutedEventHandler::new(move |_s, _a| {
        store_clone.dispatch(AppAction::OpenDetail {
            r#type: item_type.clone(),
            id: item_id.clone(),
        });
        Ok(())
    });
    btn.Click(&handler)?;
    Ok(btn.cast()?)
}

fn build_board_catalog_row(
    catalog: &stremio_core_rs::Catalog,
    store: &Arc<AppStore>,
    show_see_all: bool,
) -> Result<mux::UIElement> {
    let panel = mxc::StackPanel::new()?;
    panel.SetSpacing(12.0)?;

    let display_type = capitalize(&catalog.r#type);
    let row_title = format!("{} - {}", catalog.catalog_name, display_type);
    if show_see_all {
        let store_more = Arc::clone(store);
        let cat_type = catalog.r#type.clone();
        let cat_id = catalog.catalog_id.clone();
        let header = row_header(&row_title, "See All >", move || {
            store_more.dispatch(AppAction::LoadDiscover {
                media_type: cat_type.clone(),
                catalog_id: Some(cat_id.clone()),
                genre: None,
            });
        })?;
        panel.Children()?.Append(&header)?;
    } else {
        panel.Children()?.Append(&section_title(&row_title)?)?;
    }

    let scroll = mxc::ScrollViewer::new()?;
    scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
    scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Disabled)?;

    let row = mxc::StackPanel::new()?;
    row.SetOrientation(mxc::Orientation::Horizontal)?;
    row.SetSpacing(14.0)?;
    row.SetMargin(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 20.0,
    })?;

    for item in catalog.items.iter().take(20) {
        let card = build_poster_card(item, &catalog.r#type, false, store, None)?;
        row.Children()?.Append(&card)?;
    }

    scroll.SetContent(&row)?;
    panel.Children()?.Append(&scroll)?;
    Ok(panel.cast()?)
}

fn row_header<F: Fn() + Send + 'static>(
    title: &str,
    action_label: &str,
    on_action: F,
) -> Result<mux::UIElement> {
    let grid = mxc::Grid::new()?;
    let cols = grid.ColumnDefinitions()?;
    let c0 = mxc::ColumnDefinition::new()?;
    c0.SetWidth(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    let c1 = mxc::ColumnDefinition::new()?;
    c1.SetWidth(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Auto,
    })?;
    cols.Append(&c0)?;
    cols.Append(&c1)?;

    let title_tb = section_title(title)?;
    title_tb.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    mxc::Grid::SetColumn(&title_tb, 0)?;
    grid.Children()?.Append(&title_tb)?;

    let btn = mxc::Button::new()?;
    btn.SetContent(&text_content(action_label)?)?;
    btn.SetBackground(&solid_brush(SURFACE_TRANSPARENT)?)?;
    btn.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    btn.SetForeground(&solid_brush(TEXT_SECONDARY)?)?;
    let handler = mux::RoutedEventHandler::new(move |_s, _a| {
        on_action();
        Ok(())
    });
    btn.Click(&handler)?;
    mxc::Grid::SetColumn(&btn, 1)?;
    grid.Children()?.Append(&btn)?;

    Ok(grid.cast()?)
}

/// Default Stremio Discover: top 3-filter bar + 2-column split (Poster Grid on left, Live Meta Preview Sidebar on right).
fn build_discover_page(state: &AppState, store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let outer = mxc::Grid::new()?;
    let cols = outer.ColumnDefinitions()?;
    let left_col = mxc::ColumnDefinition::new()?;
    left_col.SetWidth(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    let right_col = mxc::ColumnDefinition::new()?;
    right_col.SetWidth(mux::GridLength {
        Value: 330.0,
        GridUnitType: mux::GridUnitType::Pixel,
    })?;
    cols.Append(&left_col)?;
    cols.Append(&right_col)?;

    // Left: Filter bar + scrollable poster grid
    let left_grid = mxc::Grid::new()?;
    mxc::Grid::SetColumn(&left_grid, 0)?;
    let left_rows = left_grid.RowDefinitions()?;
    let filter_row = mxc::RowDefinition::new()?;
    filter_row.SetHeight(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Auto,
    })?;
    let catalog_row = mxc::RowDefinition::new()?;
    catalog_row.SetHeight(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    left_rows.Append(&filter_row)?;
    left_rows.Append(&catalog_row)?;

    let filters = mxc::StackPanel::new()?;
    filters.SetSpacing(10.0)?;
    filters.SetMargin(mux::Thickness {
        Left: 24.0,
        Top: 18.0,
        Right: 20.0,
        Bottom: 12.0,
    })?;

    // Row 1: Type + Catalog filter pills
    let primary_filters = mxc::StackPanel::new()?;
    primary_filters.SetOrientation(mxc::Orientation::Horizontal)?;
    primary_filters.SetSpacing(8.0)?;
    for (media_type, label) in [
        ("movie", "Movies"),
        ("series", "Series"),
        ("channel", "Channels"),
    ] {
        let btn = filter_chip(label, state.discover_type == media_type)?;
        let store_clone = Arc::clone(store);
        let target_type = media_type.to_string();
        let handler = mux::RoutedEventHandler::new(move |_s, _a| {
            store_clone.dispatch(AppAction::LoadDiscover {
                media_type: target_type.clone(),
                catalog_id: None,
                genre: None,
            });
            Ok(())
        });
        btn.Click(&handler)?;
        primary_filters.Children()?.Append(&btn)?;
    }

    let available_cats = state.available_discover_catalogs();
    if !available_cats.is_empty() {
        let sep = styled_text("  |  ", 13.0, TEXT_MUTED, None)?;
        sep.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
        primary_filters.Children()?.Append(&sep)?;

        let all_cats = filter_chip("All Catalogs", state.discover_catalog_id.is_none())?;
        let store_all_cats = Arc::clone(store);
        let cur_type = state.discover_type.clone();
        let cur_genre = state.discover_genre.clone();
        let handler = mux::RoutedEventHandler::new(move |_s, _a| {
            store_all_cats.dispatch(AppAction::LoadDiscover {
                media_type: cur_type.clone(),
                catalog_id: None,
                genre: cur_genre.clone(),
            });
            Ok(())
        });
        all_cats.Click(&handler)?;
        primary_filters.Children()?.Append(&all_cats)?;

        for (cat_id, cat_name) in available_cats.iter().take(4) {
            let active = state.discover_catalog_id.as_deref() == Some(cat_id.as_str());
            let btn = filter_chip(cat_name, active)?;
            let store_c = Arc::clone(store);
            let cur_type = state.discover_type.clone();
            let chosen_cat = cat_id.clone();
            let cur_genre = state.discover_genre.clone();
            let handler = mux::RoutedEventHandler::new(move |_s, _a| {
                store_c.dispatch(AppAction::LoadDiscover {
                    media_type: cur_type.clone(),
                    catalog_id: Some(chosen_cat.clone()),
                    genre: cur_genre.clone(),
                });
                Ok(())
            });
            btn.Click(&handler)?;
            primary_filters.Children()?.Append(&btn)?;
        }
    }
    filters.Children()?.Append(&primary_filters)?;

    // Row 2: Genre chips (with dedicated bottom clearance so the horizontal scrollbar never overlaps chips)
    let genres = state.available_discover_genres();
    if !genres.is_empty() {
        let genre_scroll = mxc::ScrollViewer::new()?;
        genre_scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
        genre_scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Disabled)?;
        genre_scroll.SetMinHeight(56.0)?;
        let genre_row = mxc::StackPanel::new()?;
        genre_row.SetOrientation(mxc::Orientation::Horizontal)?;
        genre_row.SetSpacing(6.0)?;
        genre_row.SetMargin(mux::Thickness {
            Left: 0.0,
            Top: 0.0,
            Right: 0.0,
            Bottom: 20.0,
        })?;

        let all_btn = filter_chip("All Genres", state.discover_genre.is_none())?;
        let store_all = Arc::clone(store);
        let cur_type = state.discover_type.clone();
        let cur_cat = state.discover_catalog_id.clone();
        let all_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            store_all.dispatch(AppAction::LoadDiscover {
                media_type: cur_type.clone(),
                catalog_id: cur_cat.clone(),
                genre: None,
            });
            Ok(())
        });
        all_btn.Click(&all_handler)?;
        genre_row.Children()?.Append(&all_btn)?;

        for genre in genres.iter().take(16) {
            let selected = state.discover_genre.as_deref() == Some(genre.as_str());
            let chip = filter_chip(genre, selected)?;
            let store_g = Arc::clone(store);
            let cur_type = state.discover_type.clone();
            let cur_cat = state.discover_catalog_id.clone();
            let chosen_genre = genre.clone();
            let handler = mux::RoutedEventHandler::new(move |_s, _a| {
                store_g.dispatch(AppAction::LoadDiscover {
                    media_type: cur_type.clone(),
                    catalog_id: cur_cat.clone(),
                    genre: Some(chosen_genre.clone()),
                });
                Ok(())
            });
            chip.Click(&handler)?;
            genre_row.Children()?.Append(&chip)?;
        }
        genre_scroll.SetContent(&genre_row)?;
        filters.Children()?.Append(&genre_scroll)?;
    }

    mxc::Grid::SetRow(&filters, 0)?;
    left_grid.Children()?.Append(&filters)?;

    // Poster grid
    let grid_scroll = mxc::ScrollViewer::new()?;
    grid_scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
    grid_scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
    mxc::Grid::SetRow(&grid_scroll, 1)?;

    let grid_stack = mxc::StackPanel::new()?;
    grid_stack.SetSpacing(14.0)?;
    grid_stack.SetMargin(mux::Thickness {
        Left: 24.0,
        Top: 4.0,
        Right: 20.0,
        Bottom: 24.0,
    })?;

    let mut all_items: Vec<(&CatalogItem, &str)> = Vec::new();
    for cat in &state.discover_catalogs {
        for item in &cat.items {
            all_items.push((item, cat.r#type.as_str()));
        }
    }

    if state.loading && all_items.is_empty() {
        let ring = mxc::ProgressRing::new()?;
        ring.SetIsActive(true)?;
        ring.SetWidth(42.0)?;
        ring.SetHeight(42.0)?;
        grid_stack.Children()?.Append(&ring)?;
    } else if all_items.is_empty() {
        grid_stack
            .Children()?
            .Append(&muted_text("No titles match the current Discover filter.")?)?;
    } else {
        let preview_id = state.discover_preview.as_ref().map(|p| p.id.as_str());
        for chunk in all_items.chunks(6) {
            let row = mxc::StackPanel::new()?;
            row.SetOrientation(mxc::Orientation::Horizontal)?;
            row.SetSpacing(14.0)?;
            for (item, fallback_type) in chunk {
                let is_selected = preview_id == Some(item.id.as_str());
                let card = build_poster_card(
                    item,
                    fallback_type,
                    is_selected,
                    store,
                    Some(PosterClickMode::Preview),
                )?;
                row.Children()?.Append(&card)?;
            }
            grid_stack.Children()?.Append(&row)?;
        }
    }

    grid_scroll.SetContent(&grid_stack)?;
    left_grid.Children()?.Append(&grid_scroll)?;
    outer.Children()?.Append(&left_grid)?;

    // Right: Default Stremio Live Meta Preview Sidebar
    let preview_border = mxc::Border::new()?;
    preview_border.SetBackground(&solid_brush(SURFACE_RAIL)?)?;
    preview_border.SetBorderBrush(&solid_brush(BORDER_SUBTLE)?)?;
    preview_border.SetBorderThickness(mux::Thickness {
        Left: 1.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    preview_border.SetPadding(mux::Thickness {
        Left: 20.0,
        Top: 20.0,
        Right: 20.0,
        Bottom: 20.0,
    })?;
    mxc::Grid::SetColumn(&preview_border, 1)?;

    let preview_scroll = mxc::ScrollViewer::new()?;
    preview_scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;

    let preview_stack = mxc::StackPanel::new()?;
    preview_stack.SetSpacing(12.0)?;

    if let Some(preview) = &state.discover_preview {
        let poster_frame = mxc::Border::new()?;
        poster_frame.SetHeight(240.0)?;
        poster_frame.SetCornerRadius(corner_radius(10.0))?;
        poster_frame.SetBackground(&solid_brush(SURFACE_POSTER_FALLBACK)?)?;
        if let Some(img_url) = preview.background.as_ref().or(preview.poster.as_ref()) {
            if let Some(bitmap) = cached_bitmap(img_url, 320) {
                let img = mxc::Image::new()?;
                img.SetStretch(mxm::Stretch::UniformToFill)?;
                img.SetSource(&bitmap)?;
                poster_frame.SetChild(&img)?;
            }
        }
        preview_stack.Children()?.Append(&poster_frame)?;

        let title = styled_text(&preview.name, 22.0, TEXT_PRIMARY, Some(FONT_BOLD))?;
        title.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
        preview_stack.Children()?.Append(&title)?;

        let mut facts = Vec::new();
        if let Some(y) = non_empty(preview.release_info.as_deref()) {
            facts.push(y.to_string());
        }
        if let Some(r) = non_empty(preview.imdb_rating.as_deref()) {
            facts.push(format!("★ {r}"));
        }
        if !preview.genres.is_empty() {
            facts.push(preview.genres.join(", "));
        }
        if !facts.is_empty() {
            let f = styled_text(&facts.join("  •  "), 12.0, TEXT_SECONDARY, None)?;
            f.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
            preview_stack.Children()?.Append(&f)?;
        }

        if let Some(desc) = &preview.description {
            let d = styled_text(desc, 13.0, TEXT_SECONDARY, None)?;
            d.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
            d.SetMaxLines(8)?;
            preview_stack.Children()?.Append(&d)?;
        }

        let show_btn = accent_button("Show Details & Streams")?;
        show_btn.SetHorizontalAlignment(mux::HorizontalAlignment::Stretch)?;
        let store_open = Arc::clone(store);
        let item_type = preview
            .r#type
            .clone()
            .unwrap_or_else(|| state.discover_type.clone());
        let item_id = preview.id.clone();
        let open_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            store_open.dispatch(AppAction::OpenDetail {
                r#type: item_type.clone(),
                id: item_id.clone(),
            });
            Ok(())
        });
        show_btn.Click(&open_handler)?;
        preview_stack.Children()?.Append(&show_btn)?;
    } else {
        preview_stack.Children()?.Append(&muted_text(
            "Select any poster on the left to preview details and jump straight to streams.",
        )?)?;
    }

    preview_scroll.SetContent(&preview_stack)?;
    preview_border.SetChild(&preview_scroll)?;
    outer.Children()?.Append(&preview_border)?;

    Ok(outer.cast()?)
}

fn build_library_page(state: &AppState, store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let scroll = mxc::ScrollViewer::new()?;
    scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
    scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Disabled)?;

    let stack = mxc::StackPanel::new()?;
    stack.SetSpacing(18.0)?;
    stack.SetMargin(mux::Thickness {
        Left: 28.0,
        Top: 22.0,
        Right: 28.0,
        Bottom: 28.0,
    })?;

    let top_row = mxc::StackPanel::new()?;
    top_row.SetOrientation(mxc::Orientation::Horizontal)?;
    top_row.SetSpacing(10.0)?;
    top_row.Children()?.Append(&page_title("Library")?)?;

    for (key, label) in [
        ("all", "All"),
        ("movie", "Movies"),
        ("series", "Series"),
        ("channel", "Channels"),
    ] {
        let chip = filter_chip(label, state.library_filter == key)?;
        let store_f = Arc::clone(store);
        let filter_val = key.to_string();
        let handler = mux::RoutedEventHandler::new(move |_s, _a| {
            store_f.dispatch(AppAction::SetLibraryFilter {
                filter: filter_val.clone(),
            });
            Ok(())
        });
        chip.Click(&handler)?;
        top_row.Children()?.Append(&chip)?;
    }

    let sync_btn = mxc::Button::new()?;
    sync_btn.SetContent(&text_content(if state.credentials.auth_key.is_some() {
        "Sync Stremio"
    } else {
        "Refresh"
    })?)?;
    sync_btn.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    let store_sync = Arc::clone(store);
    let sync_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        store_sync.dispatch(AppAction::LoadLibrary);
        Ok(())
    });
    sync_btn.Click(&sync_handler)?;
    top_row.Children()?.Append(&sync_btn)?;
    stack.Children()?.Append(&top_row)?;

    let items = state.filtered_library_items();
    if items.is_empty() {
        let hint = if state.credentials.auth_key.is_some() {
            "No items in this Library filter yet. Open any title and click \"Add to Library\"."
        } else {
            "Your local Library is empty. Bookmark titles or sign in under Settings to sync your Stremio account."
        };
        stack.Children()?.Append(&muted_text(hint)?)?;
    } else {
        for chunk in items.chunks(5) {
            let row = mxc::StackPanel::new()?;
            row.SetOrientation(mxc::Orientation::Horizontal)?;
            row.SetSpacing(14.0)?;
            for item in chunk {
                let card = build_library_card(item, store)?;
                row.Children()?.Append(&card)?;
            }
            stack.Children()?.Append(&row)?;
        }
    }

    scroll.SetContent(&stack)?;
    Ok(scroll.cast()?)
}

fn build_calendar_page(state: &AppState, store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let scroll = mxc::ScrollViewer::new()?;
    scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;

    let stack = mxc::StackPanel::new()?;
    stack.SetSpacing(18.0)?;
    stack.SetMargin(mux::Thickness {
        Left: 28.0,
        Top: 22.0,
        Right: 28.0,
        Bottom: 28.0,
    })?;

    stack.Children()?.Append(&page_title("Calendar")?)?;
    stack.Children()?.Append(&muted_text(
        "Track your saved series and jump directly into episodes.",
    )?)?;

    let series_items: Vec<&LibraryItem> = state
        .active_library_items()
        .into_iter()
        .filter(|i| i.r#type.eq_ignore_ascii_case("series"))
        .collect();

    if series_items.is_empty() {
        let card = surface_card()?;
        let inner = mxc::StackPanel::new()?;
        inner.SetSpacing(10.0)?;
        inner
            .Children()?
            .Append(&section_title("No series tracked yet")?)?;
        inner.Children()?.Append(&muted_text(
            "Add TV series to your Library (or sign in to your Stremio account in Settings) to track upcoming and recent episodes here.",
        )?)?;
        let browse_btn = accent_button("Discover Series")?;
        let store_disc = Arc::clone(store);
        let handler = mux::RoutedEventHandler::new(move |_s, _a| {
            store_disc.dispatch(AppAction::LoadDiscover {
                media_type: "series".to_string(),
                catalog_id: None,
                genre: None,
            });
            Ok(())
        });
        browse_btn.Click(&handler)?;
        inner.Children()?.Append(&browse_btn)?;
        card.SetChild(&inner)?;
        stack.Children()?.Append(&card)?;
    } else {
        stack
            .Children()?
            .Append(&section_title("Tracked Series in Library")?)?;
        for item in series_items {
            let card = surface_card()?;
            let row = mxc::Grid::new()?;
            let cols = row.ColumnDefinitions()?;
            let c_thumb = mxc::ColumnDefinition::new()?;
            c_thumb.SetWidth(mux::GridLength {
                Value: 56.0,
                GridUnitType: mux::GridUnitType::Pixel,
            })?;
            let c0 = mxc::ColumnDefinition::new()?;
            c0.SetWidth(mux::GridLength {
                Value: 1.0,
                GridUnitType: mux::GridUnitType::Star,
            })?;
            let c1 = mxc::ColumnDefinition::new()?;
            c1.SetWidth(mux::GridLength {
                Value: 1.0,
                GridUnitType: mux::GridUnitType::Auto,
            })?;
            cols.Append(&c_thumb)?;
            cols.Append(&c0)?;
            cols.Append(&c1)?;

            let poster_box = mxc::Border::new()?;
            poster_box.SetWidth(44.0)?;
            poster_box.SetHeight(66.0)?;
            poster_box.SetCornerRadius(corner_radius(6.0))?;
            poster_box.SetBackground(&solid_brush(SURFACE_POSTER_FALLBACK)?)?;
            poster_box.SetHorizontalAlignment(mux::HorizontalAlignment::Left)?;
            poster_box.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
            if let Some(poster) = &item.poster {
                if let Some(bitmap) = cached_bitmap(poster, 96) {
                    let img = mxc::Image::new()?;
                    img.SetStretch(mxm::Stretch::UniformToFill)?;
                    img.SetSource(&bitmap)?;
                    poster_box.SetChild(&img)?;
                }
            }
            mxc::Grid::SetColumn(&poster_box, 0)?;
            row.Children()?.Append(&poster_box)?;

            let info = mxc::StackPanel::new()?;
            info.SetSpacing(3.0)?;
            info.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
            info.Children()?.Append(&styled_text(
                &item.name,
                16.0,
                TEXT_PRIMARY,
                Some(FONT_SEMIBOLD),
            )?)?;
            let status = item
                .state
                .last_watched
                .as_deref()
                .map(|d| format!("Last watched: {}", format_date_short(d)))
                .unwrap_or_else(|| "Open to browse seasons and episode air dates".to_string());
            info.Children()?
                .Append(&styled_text(&status, 12.0, TEXT_MUTED, None)?)?;
            mxc::Grid::SetColumn(&info, 1)?;
            row.Children()?.Append(&info)?;

            let open_btn = accent_button("Open Episodes")?;
            open_btn.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
            let store_open = Arc::clone(store);
            let id = item.id.clone();
            let handler = mux::RoutedEventHandler::new(move |_s, _a| {
                store_open.dispatch(AppAction::OpenDetail {
                    r#type: "series".to_string(),
                    id: id.clone(),
                });
                Ok(())
            });
            open_btn.Click(&handler)?;
            mxc::Grid::SetColumn(&open_btn, 2)?;
            row.Children()?.Append(&open_btn)?;

            card.SetChild(&row)?;
            stack.Children()?.Append(&card)?;
        }
    }

    scroll.SetContent(&stack)?;
    Ok(scroll.cast()?)
}

/// Dedicated Default Stremio Addons Manager view.
fn build_addons_page(state: &AppState, store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let scroll = mxc::ScrollViewer::new()?;
    scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;

    let stack = mxc::StackPanel::new()?;
    stack.SetSpacing(18.0)?;
    stack.SetMargin(mux::Thickness {
        Left: 28.0,
        Top: 22.0,
        Right: 28.0,
        Bottom: 28.0,
    })?;
    stack.SetMaxWidth(920.0)?;
    stack.SetHorizontalAlignment(mux::HorizontalAlignment::Left)?;

    stack.Children()?.Append(&page_title("Addons")?)?;

    // + Add Addon bar
    let install_card = surface_card()?;
    let install_stack = mxc::StackPanel::new()?;
    install_stack.SetSpacing(10.0)?;
    install_stack
        .Children()?
        .Append(&section_title("Install Addon")?)?;
    install_stack.Children()?.Append(&muted_text(
        "Paste an addon manifest.json URL (or stremio:// link) here or directly into the top search bar.",
    )?)?;

    let input_row = mxc::Grid::new()?;
    let cols = input_row.ColumnDefinitions()?;
    let c0 = mxc::ColumnDefinition::new()?;
    c0.SetWidth(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    let c1 = mxc::ColumnDefinition::new()?;
    c1.SetWidth(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Auto,
    })?;
    cols.Append(&c0)?;
    cols.Append(&c1)?;

    let addon_box = mxc::TextBox::new()?;
    addon_box.SetPlaceholderText(&h("https://.../manifest.json or stremio://..."))?;
    addon_box.SetMargin(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 10.0,
        Bottom: 0.0,
    })?;
    mxc::Grid::SetColumn(&addon_box, 0)?;
    input_row.Children()?.Append(&addon_box)?;

    let add_btn = accent_button("+ Add Addon")?;
    let store_add = Arc::clone(store);
    let addon_box_ref = addon_box.clone();
    let add_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        let url = addon_box_ref.Text()?.to_string();
        if !url.trim().is_empty() {
            if url.trim().to_ascii_lowercase().starts_with("stremio://") {
                store_add.dispatch(AppAction::HandleProtocolUri { uri: url });
            } else {
                store_add.dispatch(AppAction::AddAddon { manifest_url: url });
            }
        }
        Ok(())
    });
    add_btn.Click(&add_handler)?;
    mxc::Grid::SetColumn(&add_btn, 1)?;
    input_row.Children()?.Append(&add_btn)?;

    install_stack.Children()?.Append(&input_row)?;
    let has_opensubtitles = state.addons.iter().any(|a| {
        a.manifest.id.to_ascii_lowercase().contains("opensubtitles")
            || a.manifest
                .name
                .to_ascii_lowercase()
                .contains("opensubtitles")
    });
    if !has_opensubtitles {
        let quick_row = mxc::StackPanel::new()?;
        quick_row.SetOrientation(mxc::Orientation::Horizontal)?;
        quick_row.SetSpacing(8.0)?;
        let sub_addon_btn = mxc::Button::new()?;
        sub_addon_btn.SetContent(&text_content("+ Install OpenSubtitles v3")?)?;
        sub_addon_btn.SetCornerRadius(corner_radius(6.0))?;
        sub_addon_btn.SetPadding(mux::Thickness {
            Left: 14.0,
            Top: 7.0,
            Right: 14.0,
            Bottom: 7.0,
        })?;
        sub_addon_btn.SetBackground(&solid_brush(SURFACE_CARD_ELEVATED)?)?;
        sub_addon_btn.SetBorderThickness(mux::Thickness {
            Left: 0.0,
            Top: 0.0,
            Right: 0.0,
            Bottom: 0.0,
        })?;
        let store_os = Arc::clone(store);
        let os_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            store_os.dispatch(AppAction::AddAddon {
                manifest_url: "https://opensubtitles-v3.strem.io/manifest.json".to_string(),
            });
            Ok(())
        });
        sub_addon_btn.Click(&os_handler)?;
        quick_row.Children()?.Append(&sub_addon_btn)?;
        install_stack.Children()?.Append(&quick_row)?;
    }
    install_card.SetChild(&install_stack)?;
    stack.Children()?.Append(&install_card)?;

    // Installed addons list
    stack.Children()?.Append(&section_title(&format!(
        "Installed Addons ({})",
        state.addons.len()
    ))?)?;

    let can_remove = state.addons.len() > 1;
    for addon in &state.addons {
        let card = surface_card()?;
        let row = mxc::Grid::new()?;
        let cols = row.ColumnDefinitions()?;
        let c_logo = mxc::ColumnDefinition::new()?;
        c_logo.SetWidth(mux::GridLength {
            Value: 54.0,
            GridUnitType: mux::GridUnitType::Pixel,
        })?;
        let c0 = mxc::ColumnDefinition::new()?;
        c0.SetWidth(mux::GridLength {
            Value: 1.0,
            GridUnitType: mux::GridUnitType::Star,
        })?;
        let c1 = mxc::ColumnDefinition::new()?;
        c1.SetWidth(mux::GridLength {
            Value: 1.0,
            GridUnitType: mux::GridUnitType::Auto,
        })?;
        cols.Append(&c_logo)?;
        cols.Append(&c0)?;
        cols.Append(&c1)?;

        let logo_box = mxc::Border::new()?;
        logo_box.SetWidth(40.0)?;
        logo_box.SetHeight(40.0)?;
        logo_box.SetCornerRadius(corner_radius(8.0))?;
        logo_box.SetBackground(&solid_brush(SURFACE_POSTER_FALLBACK)?)?;
        logo_box.SetHorizontalAlignment(mux::HorizontalAlignment::Left)?;
        logo_box.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
        if let Some(logo_url) = addon
            .manifest
            .logo
            .as_deref()
            .filter(|u| !u.trim().is_empty())
        {
            if let Some(bitmap) = cached_bitmap(logo_url, 80) {
                let img = mxc::Image::new()?;
                img.SetStretch(mxm::Stretch::UniformToFill)?;
                img.SetSource(&bitmap)?;
                logo_box.SetChild(&img)?;
            }
        }
        mxc::Grid::SetColumn(&logo_box, 0)?;
        row.Children()?.Append(&logo_box)?;

        let info = mxc::StackPanel::new()?;
        info.SetSpacing(4.0)?;
        info.Children()?.Append(&styled_text(
            &format!("{}  v{}", addon.manifest.name, addon.manifest.version),
            16.0,
            TEXT_PRIMARY,
            Some(FONT_SEMIBOLD),
        )?)?;
        if let Some(desc) = &addon.manifest.description {
            let d = styled_text(desc, 13.0, TEXT_SECONDARY, None)?;
            d.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
            info.Children()?.Append(&d)?;
        }
        let resources: Vec<String> = addon
            .manifest
            .resources
            .iter()
            .map(|r| match r {
                AddonResource::Name(n) => n.clone(),
                AddonResource::Full { name, .. } => name.clone(),
            })
            .collect();
        let meta_line = if resources.is_empty() {
            addon.manifest_url.clone()
        } else {
            format!(
                "Resources: {}  •  {}",
                resources.join(", "),
                addon.manifest_url
            )
        };
        let url_tb = styled_text(&meta_line, 11.0, TEXT_MUTED, None)?;
        url_tb.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
        info.Children()?.Append(&url_tb)?;
        mxc::Grid::SetColumn(&info, 1)?;
        row.Children()?.Append(&info)?;

        if can_remove {
            let rm_btn = mxc::Button::new()?;
            rm_btn.SetContent(&text_content("Uninstall")?)?;
            rm_btn.SetCornerRadius(corner_radius(6.0))?;
            rm_btn.SetPadding(mux::Thickness {
                Left: 14.0,
                Top: 7.0,
                Right: 14.0,
                Bottom: 7.0,
            })?;
            rm_btn.SetMargin(mux::Thickness {
                Left: 16.0,
                Top: 0.0,
                Right: 0.0,
                Bottom: 0.0,
            })?;
            rm_btn.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
            let store_rm = Arc::clone(store);
            let addon_id = addon.manifest.id.clone();
            let rm_handler = mux::RoutedEventHandler::new(move |_s, _a| {
                store_rm.dispatch(AppAction::RemoveAddon {
                    addon_id: addon_id.clone(),
                });
                Ok(())
            });
            rm_btn.Click(&rm_handler)?;
            mxc::Grid::SetColumn(&rm_btn, 2)?;
            row.Children()?.Append(&rm_btn)?;
        }

        card.SetChild(&row)?;
        stack.Children()?.Append(&card)?;
    }

    scroll.SetContent(&stack)?;
    Ok(scroll.cast()?)
}

fn build_search_page(state: &AppState, store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let scroll = mxc::ScrollViewer::new()?;
    scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
    scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Disabled)?;

    let stack = mxc::StackPanel::new()?;
    stack.SetSpacing(20.0)?;
    stack.SetMargin(mux::Thickness {
        Left: 28.0,
        Top: 22.0,
        Right: 28.0,
        Bottom: 28.0,
    })?;

    let title = if state.search_query.is_empty() {
        "Search".to_string()
    } else {
        format!("Search: \"{}\"", state.search_query)
    };
    stack.Children()?.Append(&page_title(&title)?)?;

    if state.loading && state.search_catalogs.is_empty() {
        let ring = mxc::ProgressRing::new()?;
        ring.SetIsActive(true)?;
        ring.SetWidth(42.0)?;
        ring.SetHeight(42.0)?;
        stack.Children()?.Append(&ring)?;
    }

    for catalog in &state.search_catalogs {
        let section = build_board_catalog_row(catalog, store, false)?;
        stack.Children()?.Append(&section)?;
    }

    if !state.loading && state.search_catalogs.is_empty() {
        let msg = if state.search_query.is_empty() {
            "Use the centered search bar at the top to search movies, series, or paste an addon link."
        } else {
            "No results found across your installed addons."
        };
        stack.Children()?.Append(&muted_text(msg)?)?;
    }

    scroll.SetContent(&stack)?;
    Ok(scroll.cast()?)
}

/// Default Stremio Detail Page: full-bleed backdrop + 2-column split (Left: Meta & Episodes | Right: Streams Panel).
fn build_detail_page(state: &AppState, store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let Some(meta) = &state.selected_meta else {
        let box_grid = mxc::Grid::new()?;
        box_grid.SetPadding(mux::Thickness {
            Left: 28.0,
            Top: 22.0,
            Right: 28.0,
            Bottom: 22.0,
        })?;
        box_grid
            .Children()?
            .Append(&muted_text("No title selected.")?)?;
        return Ok(box_grid.cast()?);
    };

    let root = mxc::Grid::new()?;

    // Full-bleed background artwork + translucent scrim over Mica
    if let Some(bg) = meta.background.as_ref().or(meta.poster.as_ref()) {
        if let Some(bitmap) = cached_bitmap(bg, 1100) {
            let bg_img = mxc::Image::new()?;
            bg_img.SetStretch(mxm::Stretch::UniformToFill)?;
            bg_img.SetSource(&bitmap)?;
            root.Children()?.Append(&bg_img)?;
        }
    }
    let scrim = mxc::Border::new()?;
    scrim.SetBackground(&solid_brush(SURFACE_HERO_SCRIM)?)?;
    root.Children()?.Append(&scrim)?;

    // Classic Stremio 2-column split: Left Meta & Episodes (~56%) | Right Streams (~44%)
    let split = mxc::Grid::new()?;
    let cols = split.ColumnDefinitions()?;
    let left_col = mxc::ColumnDefinition::new()?;
    left_col.SetWidth(mux::GridLength {
        Value: 1.15,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    let right_col = mxc::ColumnDefinition::new()?;
    right_col.SetWidth(mux::GridLength {
        Value: 0.85,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    cols.Append(&left_col)?;
    cols.Append(&right_col)?;

    // LEFT COLUMN: Title Info + Actions + Series Episodes
    let left_scroll = mxc::ScrollViewer::new()?;
    left_scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
    mxc::Grid::SetColumn(&left_scroll, 0)?;

    let left_stack = mxc::StackPanel::new()?;
    left_stack.SetSpacing(16.0)?;
    left_stack.SetMargin(mux::Thickness {
        Left: 28.0,
        Top: 24.0,
        Right: 20.0,
        Bottom: 28.0,
    })?;

    // Poster + Primary Info Header
    let header_grid = mxc::Grid::new()?;
    let hcols = header_grid.ColumnDefinitions()?;
    let hc0 = mxc::ColumnDefinition::new()?;
    hc0.SetWidth(mux::GridLength {
        Value: 168.0,
        GridUnitType: mux::GridUnitType::Pixel,
    })?;
    let hc1 = mxc::ColumnDefinition::new()?;
    hc1.SetWidth(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    hcols.Append(&hc0)?;
    hcols.Append(&hc1)?;

    let poster_border = mxc::Border::new()?;
    poster_border.SetWidth(152.0)?;
    poster_border.SetHeight(228.0)?;
    poster_border.SetCornerRadius(corner_radius(10.0))?;
    poster_border.SetBackground(&solid_brush(SURFACE_POSTER_FALLBACK)?)?;
    poster_border.SetHorizontalAlignment(mux::HorizontalAlignment::Left)?;
    if let Some(poster) = &meta.poster {
        if let Some(bitmap) = cached_bitmap(poster, 240) {
            let pimg = mxc::Image::new()?;
            pimg.SetStretch(mxm::Stretch::UniformToFill)?;
            pimg.SetSource(&bitmap)?;
            poster_border.SetChild(&pimg)?;
        }
    }
    mxc::Grid::SetColumn(&poster_border, 0)?;
    header_grid.Children()?.Append(&poster_border)?;

    let info_stack = mxc::StackPanel::new()?;
    info_stack.SetSpacing(8.0)?;
    info_stack.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    mxc::Grid::SetColumn(&info_stack, 1)?;

    let name_tb = styled_text(&meta.name, 32.0, TEXT_PRIMARY, Some(FONT_BOLD))?;
    name_tb.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
    info_stack.Children()?.Append(&name_tb)?;

    let mut facts: Vec<String> = Vec::new();
    if let Some(y) = non_empty(meta.release_info.as_deref()) {
        facts.push(y.to_string());
    }
    if let Some(rt) = non_empty(meta.runtime.as_deref()) {
        facts.push(rt.to_string());
    }
    if let Some(r) = non_empty(meta.imdb_rating.as_deref()) {
        facts.push(format!("★ IMDb {r}"));
    }
    if !facts.is_empty() {
        let facts_tb = styled_text(
            &facts.join("   •   "),
            14.0,
            TEXT_SECONDARY,
            Some(FONT_SEMIBOLD),
        )?;
        info_stack.Children()?.Append(&facts_tb)?;
    }

    if !meta.genres.is_empty() {
        let genre_row = mxc::StackPanel::new()?;
        genre_row.SetOrientation(mxc::Orientation::Horizontal)?;
        genre_row.SetSpacing(6.0)?;
        for g in meta.genres.iter().take(5) {
            let pill = mxc::Border::new()?;
            pill.SetBackground(&solid_brush(SURFACE_CARD_ELEVATED)?)?;
            pill.SetBorderBrush(&solid_brush(BORDER_SUBTLE)?)?;
            pill.SetBorderThickness(mux::Thickness {
                Left: 1.0,
                Top: 1.0,
                Right: 1.0,
                Bottom: 1.0,
            })?;
            pill.SetCornerRadius(corner_radius(12.0))?;
            pill.SetPadding(mux::Thickness {
                Left: 10.0,
                Top: 3.0,
                Right: 10.0,
                Bottom: 3.0,
            })?;
            pill.SetChild(&styled_text(g, 11.0, TEXT_SECONDARY, None)?)?;
            genre_row.Children()?.Append(&pill)?;
        }
        info_stack.Children()?.Append(&genre_row)?;
    }

    // Stremio action buttons: Watch / Add to Library / Trailer
    let actions = mxc::StackPanel::new()?;
    actions.SetOrientation(mxc::Orientation::Horizontal)?;
    actions.SetSpacing(10.0)?;
    actions.SetMargin(mux::Thickness {
        Left: 0.0,
        Top: 8.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;

    let resume_sec = state.resume_position_seconds(&meta.id, state.selected_video_id.as_deref());
    if let Some(first_stream) = state.selected_streams.first() {
        let play_label = match resume_sec {
            Some(sec) => format!("▶  Resume ({})", format_duration(sec)),
            None => "▶  Watch Now".to_string(),
        };
        let play_btn = accent_button(&play_label)?;
        play_btn.SetPadding(mux::Thickness {
            Left: 14.0,
            Top: 8.0,
            Right: 14.0,
            Bottom: 8.0,
        })?;
        let store_play = Arc::clone(store);
        let first_clone = first_stream.clone();
        let server_url = state.preferences.streaming_server_url.clone();
        let play_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            trigger_stream_playback(&first_clone, &server_url, &store_play);
            Ok(())
        });
        play_btn.Click(&play_handler)?;
        actions.Children()?.Append(&play_btn)?;
    }

    let in_library = state.is_in_library(&meta.id);
    let lib_btn = mxc::Button::new()?;
    lib_btn.SetContent(&text_content(if in_library {
        "✓  In Library"
    } else {
        "+  Add to Library"
    })?)?;
    lib_btn.SetCornerRadius(corner_radius(6.0))?;
    lib_btn.SetPadding(mux::Thickness {
        Left: 14.0,
        Top: 8.0,
        Right: 14.0,
        Bottom: 8.0,
    })?;
    lib_btn.SetBackground(&solid_brush(if in_library {
        0x38_22_B3_65
    } else {
        SURFACE_CARD_ELEVATED
    })?)?;
    lib_btn.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    let store_lib = Arc::clone(store);
    let meta_clone = meta.clone();
    let lib_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        store_lib.dispatch(AppAction::ToggleLibraryItem {
            meta: meta_clone.clone(),
        });
        Ok(())
    });
    lib_btn.Click(&lib_handler)?;
    actions.Children()?.Append(&lib_btn)?;

    let is_watched = state.is_watched(&meta.id);
    let watched_btn = mxc::Button::new()?;
    watched_btn.SetContent(&text_content(if is_watched {
        "✓  Watched"
    } else {
        "Mark Watched"
    })?)?;
    watched_btn.SetCornerRadius(corner_radius(6.0))?;
    watched_btn.SetPadding(mux::Thickness {
        Left: 14.0,
        Top: 8.0,
        Right: 14.0,
        Bottom: 8.0,
    })?;
    watched_btn.SetBackground(&solid_brush(if is_watched {
        STREMIO_PURPLE_SOFT
    } else {
        SURFACE_CARD_ELEVATED
    })?)?;
    watched_btn.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    let store_watch = Arc::clone(store);
    let meta_watch = meta.clone();
    let watch_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        store_watch.dispatch(AppAction::ToggleWatched {
            meta: meta_watch.clone(),
        });
        Ok(())
    });
    watched_btn.Click(&watch_handler)?;
    actions.Children()?.Append(&watched_btn)?;

    if resume_sec.is_some() {
        let reset_btn = mxc::Button::new()?;
        reset_btn.SetContent(&text_content("Reset Progress")?)?;
        reset_btn.SetCornerRadius(corner_radius(6.0))?;
        reset_btn.SetPadding(mux::Thickness {
            Left: 14.0,
            Top: 8.0,
            Right: 14.0,
            Bottom: 8.0,
        })?;
        reset_btn.SetBackground(&solid_brush(SURFACE_CARD)?)?;
        reset_btn.SetBorderThickness(mux::Thickness {
            Left: 0.0,
            Top: 0.0,
            Right: 0.0,
            Bottom: 0.0,
        })?;
        let store_reset = Arc::clone(store);
        let reset_id = meta.id.clone();
        let reset_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            store_reset.dispatch(AppAction::ClearProgress {
                meta_id: reset_id.clone(),
            });
            Ok(())
        });
        reset_btn.Click(&reset_handler)?;
        actions.Children()?.Append(&reset_btn)?;
    }

    if let Some(trailer_id) = meta
        .trailers
        .iter()
        .find_map(|t| t.source.as_deref())
        .filter(|s| !s.trim().is_empty())
    {
        let tr_btn = mxc::Button::new()?;
        tr_btn.SetContent(&text_content("Trailer")?)?;
        tr_btn.SetCornerRadius(corner_radius(6.0))?;
        tr_btn.SetPadding(mux::Thickness {
            Left: 14.0,
            Top: 8.0,
            Right: 14.0,
            Bottom: 8.0,
        })?;
        tr_btn.SetBackground(&solid_brush(SURFACE_CARD_ELEVATED)?)?;
        tr_btn.SetBorderThickness(mux::Thickness {
            Left: 0.0,
            Top: 0.0,
            Right: 0.0,
            Bottom: 0.0,
        })?;
        let url = format!("https://www.youtube.com/watch?v={trailer_id}");
        let tr_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            let _ = open_uri(&url);
            Ok(())
        });
        tr_btn.Click(&tr_handler)?;
        actions.Children()?.Append(&tr_btn)?;
    }

    info_stack.Children()?.Append(&actions)?;
    header_grid.Children()?.Append(&info_stack)?;
    left_stack.Children()?.Append(&header_grid)?;

    if let Some(desc) = &meta.description {
        let desc_tb = styled_text(desc, 14.0, TEXT_SECONDARY, None)?;
        desc_tb.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
        left_stack.Children()?.Append(&desc_tb)?;
    }

    if !meta.director.is_empty() || !meta.cast.is_empty() {
        let credits = mxc::StackPanel::new()?;
        credits.SetSpacing(4.0)?;
        if !meta.director.is_empty() {
            let line = format!("Director: {}", meta.director.join(", "));
            let tb = styled_text(&line, 12.5, TEXT_MUTED, None)?;
            tb.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
            credits.Children()?.Append(&tb)?;
        }
        if !meta.cast.is_empty() {
            let top_cast: Vec<&str> = meta.cast.iter().take(5).map(String::as_str).collect();
            let line = format!("Cast: {}", top_cast.join(", "));
            let tb = styled_text(&line, 12.5, TEXT_MUTED, None)?;
            tb.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
            credits.Children()?.Append(&tb)?;
        }
        left_stack.Children()?.Append(&credits)?;
    }

    // Series Seasons & Episodes (in left column, matching default Stremio!)
    let seasons = meta.seasons();
    if !seasons.is_empty() {
        left_stack.Children()?.Append(&section_title("Episodes")?)?;

        let season_scroll = mxc::ScrollViewer::new()?;
        season_scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
        season_scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Disabled)?;
        season_scroll.SetMinHeight(56.0)?;
        let season_row = mxc::StackPanel::new()?;
        season_row.SetOrientation(mxc::Orientation::Horizontal)?;
        season_row.SetSpacing(8.0)?;
        season_row.SetMargin(mux::Thickness {
            Left: 0.0,
            Top: 0.0,
            Right: 0.0,
            Bottom: 20.0,
        })?;

        let active_season = state.selected_season.unwrap_or(seasons[0]);
        for season in &seasons {
            let label = if *season == 0 {
                "Specials".to_string()
            } else {
                format!("Season {season}")
            };
            let btn = filter_chip(&label, *season == active_season)?;
            let store_s = Arc::clone(store);
            let s_num = *season;
            let handler = mux::RoutedEventHandler::new(move |_s, _a| {
                store_s.dispatch(AppAction::SelectSeason { season: s_num });
                Ok(())
            });
            btn.Click(&handler)?;
            season_row.Children()?.Append(&btn)?;
        }
        season_scroll.SetContent(&season_row)?;
        left_stack.Children()?.Append(&season_scroll)?;

        let ep_list = mxc::StackPanel::new()?;
        ep_list.SetSpacing(6.0)?;
        let media_type = meta.r#type.clone().unwrap_or_else(|| "series".to_string());
        for ep in meta.episodes_for_season(active_season) {
            let is_selected = state.selected_video_id.as_deref() == Some(ep.id.as_str());
            let ep_btn = mxc::Button::new()?;
            ep_btn.SetHorizontalAlignment(mux::HorizontalAlignment::Stretch)?;
            ep_btn.SetHorizontalContentAlignment(mux::HorizontalAlignment::Left)?;
            ep_btn.SetPadding(mux::Thickness {
                Left: 12.0,
                Top: 10.0,
                Right: 12.0,
                Bottom: 10.0,
            })?;
            ep_btn.SetBackground(&solid_brush(if is_selected {
                SURFACE_CARD_ACTIVE
            } else {
                SURFACE_CARD
            })?)?;
            ep_btn.SetBorderBrush(&solid_brush(if is_selected {
                BORDER_ACCENT
            } else {
                BORDER_SUBTLE
            })?)?;
            ep_btn.SetCornerRadius(corner_radius(8.0))?;

            let ep_row = mxc::Grid::new()?;
            let ecols = ep_row.ColumnDefinitions()?;
            let ec0 = mxc::ColumnDefinition::new()?;
            ec0.SetWidth(mux::GridLength {
                Value: 136.0,
                GridUnitType: mux::GridUnitType::Pixel,
            })?;
            let ec1 = mxc::ColumnDefinition::new()?;
            ec1.SetWidth(mux::GridLength {
                Value: 1.0,
                GridUnitType: mux::GridUnitType::Star,
            })?;
            ecols.Append(&ec0)?;
            ecols.Append(&ec1)?;

            let ep_thumb = mxc::Border::new()?;
            ep_thumb.SetWidth(124.0)?;
            ep_thumb.SetHeight(70.0)?;
            ep_thumb.SetCornerRadius(corner_radius(6.0))?;
            ep_thumb.SetBackground(&solid_brush(SURFACE_POSTER_FALLBACK)?)?;
            ep_thumb.SetHorizontalAlignment(mux::HorizontalAlignment::Left)?;
            ep_thumb.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
            if let Some(thumb_url) = ep.thumbnail.as_deref().filter(|u| !u.trim().is_empty()) {
                if let Some(bitmap) = cached_bitmap(thumb_url, 180) {
                    let img = mxc::Image::new()?;
                    img.SetStretch(mxm::Stretch::UniformToFill)?;
                    img.SetSource(&bitmap)?;
                    ep_thumb.SetChild(&img)?;
                }
            }
            mxc::Grid::SetColumn(&ep_thumb, 0)?;
            ep_row.Children()?.Append(&ep_thumb)?;

            let ep_stack = mxc::StackPanel::new()?;
            ep_stack.SetSpacing(3.0)?;
            ep_stack.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
            let heading = match (ep.episode, ep.title.as_deref()) {
                (Some(num), Some(t)) => format!("E{num}  •  {t}"),
                (Some(num), None) => format!("Episode {num}"),
                (None, Some(t)) => t.to_string(),
                (None, None) => ep.id.clone(),
            };
            ep_stack.Children()?.Append(&styled_text(
                &heading,
                14.0,
                TEXT_PRIMARY,
                Some(FONT_SEMIBOLD),
            )?)?;
            if let Some(rel) = ep.released.as_deref().filter(|s| !s.trim().is_empty()) {
                ep_stack.Children()?.Append(&styled_text(
                    format_date_short(rel),
                    11.5,
                    TEXT_SECONDARY,
                    None,
                )?)?;
            }
            if let Some(ov) = &ep.overview {
                let ov_tb = styled_text(ov, 12.0, TEXT_MUTED, None)?;
                ov_tb.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
                ov_tb.SetMaxLines(2)?;
                ep_stack.Children()?.Append(&ov_tb)?;
            }
            mxc::Grid::SetColumn(&ep_stack, 1)?;
            ep_row.Children()?.Append(&ep_stack)?;
            ep_btn.SetContent(&ep_row)?;

            let store_ep = Arc::clone(store);
            let target_type = media_type.clone();
            let video_id = ep.id.clone();
            let handler = mux::RoutedEventHandler::new(move |_s, _a| {
                store_ep.dispatch(AppAction::SelectEpisode {
                    r#type: target_type.clone(),
                    video_id: video_id.clone(),
                });
                Ok(())
            });
            ep_btn.Click(&handler)?;
            ep_list.Children()?.Append(&ep_btn)?;
        }
        left_stack.Children()?.Append(&ep_list)?;
    }

    left_scroll.SetContent(&left_stack)?;
    split.Children()?.Append(&left_scroll)?;

    // RIGHT COLUMN: Default Stremio Streams Side Panel
    let right_border = mxc::Border::new()?;
    right_border.SetBackground(&solid_brush(SURFACE_RAIL)?)?;
    right_border.SetBorderBrush(&solid_brush(BORDER_SUBTLE)?)?;
    right_border.SetBorderThickness(mux::Thickness {
        Left: 1.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    mxc::Grid::SetColumn(&right_border, 1)?;

    let right_scroll = mxc::ScrollViewer::new()?;
    right_scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;

    let right_stack = mxc::StackPanel::new()?;
    right_stack.SetSpacing(12.0)?;
    right_stack.SetMargin(mux::Thickness {
        Left: 20.0,
        Top: 22.0,
        Right: 22.0,
        Bottom: 24.0,
    })?;

    let stream_header_text = match (
        &state.selected_season,
        state
            .selected_video_id
            .as_deref()
            .and_then(|vid| meta.find_video(vid)),
    ) {
        (Some(s), Some(ep)) => {
            let ep_num = ep.episode.map(|e| format!(" E{e}")).unwrap_or_default();
            match non_empty(ep.title.as_deref()) {
                Some(t) => format!("Streams  •  S{s}{ep_num} — {t}"),
                None => format!("Streams  •  S{s}{ep_num}"),
            }
        }
        (Some(s), None) => format!("Streams  •  S{s}"),
        _ => format!("Streams ({})", state.selected_streams.len()),
    };
    let reload_store = Arc::clone(store);
    let reload_type = meta.r#type.clone().unwrap_or_else(|| "movie".to_string());
    let reload_id = state
        .selected_video_id
        .clone()
        .unwrap_or_else(|| meta.id.clone());
    let s_header = row_header(&stream_header_text, "Reload", move || {
        reload_store.dispatch(AppAction::LoadStreams {
            r#type: reload_type.clone(),
            id: reload_id.clone(),
        });
    })?;
    right_stack.Children()?.Append(&s_header)?;

    if state.selected_streams.is_empty() {
        let hint = if state.loading {
            "Searching your installed addons for streams..."
        } else {
            "No streams found for this title. Install a stream addon in the Addons tab."
        };
        right_stack.Children()?.Append(&muted_text(hint)?)?;
    } else {
        let server_url = state.preferences.streaming_server_url.clone();
        for stream in state.selected_streams.iter().take(40) {
            let is_active = state.active_stream.as_ref() == Some(stream);
            let card = build_stream_button(stream, is_active, &server_url, store)?;
            right_stack.Children()?.Append(&card)?;
        }
    }

    right_scroll.SetContent(&right_stack)?;
    right_border.SetChild(&right_scroll)?;
    split.Children()?.Append(&right_border)?;

    root.Children()?.Append(&split)?;
    Ok(root.cast()?)
}

/// Native Windows 11 Media Player cinema view: unified top bar sits in the shell,
/// leaving pure video stage (`Row 0`) + sleek docked control deck (`Row 1`).
fn build_player_page(
    state: &AppState,
    store: &Arc<AppStore>,
    dispatcher_queue: DispatcherQueue,
    parent_hwnd: Option<windows::Win32::Foundation::HWND>,
) -> Result<mux::UIElement> {
    let root = mxc::Grid::new()?;
    root.SetBackground(&solid_brush(0xFF_00_00_00)?)?;
    let is_fs = IS_FULLSCREEN.load(Ordering::SeqCst);
    let prows = root.RowDefinitions()?;
    // Single video stage + bottom deck (collapses to 0px in fullscreen so video fills 100%).
    for (val, unit) in [
        (1.0, mux::GridUnitType::Star),
        (if is_fs { 0.0 } else { 98.0 }, mux::GridUnitType::Pixel),
    ] {
        let rd = mxc::RowDefinition::new()?;
        rd.SetHeight(mux::GridLength {
            Value: val,
            GridUnitType: unit,
        })?;
        prows.Append(&rd)?;
    }

    let media_title = player_media_title(state);
    let title_str = media_title.as_str();
    let stream_label = state
        .active_stream
        .as_ref()
        .map(|s| single_line(&s.display_title()))
        .unwrap_or_else(|| "Now Playing".to_string());
    let stream_hint = state
        .active_stream
        .as_ref()
        .map(|s| format!("{} {}", s.display_title(), s.display_subtitle()))
        .unwrap_or_default();

    // Row 0: Pure #000000 cinema stage. libmpv renders into a child HWND positioned
    // symmetrically over this stage (with video-align=0 so films stay mathematically centered).
    let video_stage = mxc::Grid::new()?;
    video_stage.SetBackground(&solid_brush(0xFF_00_00_00)?)?;
    mxc::Grid::SetRow(&video_stage, 0)?;

    let double_tap_handler = DoubleTappedEventHandler::new(move |_sender, _args| {
        let now_fs = UI.with(|ui| {
            if let Some(handles) = ui.borrow().as_ref() {
                if let Some(app_win) = handles.app_window.as_ref() {
                    return toggle_fullscreen(app_win);
                }
            }
            false
        });
        IS_FULLSCREEN.store(now_fs, Ordering::SeqCst);
        force_rerender_current_page();
        Ok(())
    });
    let _ = video_stage.DoubleTapped(&double_tap_handler);

    let server_url = state.preferences.streaming_server_url.as_str();
    let embedded_url = state
        .active_stream
        .as_ref()
        .and_then(|s| s.embedded_playback_url(Some(server_url)));
    let launch_uri = state.active_stream.as_ref().and_then(|s| s.launch_uri());
    let poster = state
        .selected_meta
        .as_ref()
        .and_then(|m| m.poster.as_deref());

    let resume_seconds = state.selected_meta.as_ref().and_then(|meta| {
        state.resume_position_seconds(&meta.id, state.selected_video_id.as_deref())
    });

    let mut player_ok = false;
    if let Some(ref play_url) = embedded_url {
        if let Some(hwnd) = parent_hwnd {
            match player::attach_and_play(
                hwnd,
                play_url,
                title_str,
                &stream_hint,
                poster,
                resume_seconds,
            ) {
                Ok(()) => player_ok = true,
                Err(err) => {
                    tracing::warn!("libmpv playback unavailable: {err}");
                }
            }
        }
    }

    if !player_ok {
        let msg = if embedded_url.is_some() {
            "Playback engine unavailable — make sure libmpv-2.dll sits next to StremioRS.exe"
        } else {
            "This stream cannot be played internally — use the External Player button below"
        };
        let err_tb = styled_text(msg, 16.0, TEXT_SECONDARY, Some(FONT_SEMIBOLD))?;
        let _ = err_tb.SetTextWrapping(mux::TextWrapping::WrapWholeWords);
        err_tb.SetHorizontalAlignment(mux::HorizontalAlignment::Center)?;
        err_tb.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
        err_tb.SetMaxWidth(560.0)?;
        video_stage.Children()?.Append(&err_tb)?;
    }

    // Transparent 1x1 focus anchor so Space/Left/Right/M/F/Esc accelerators stay
    // active in both windowed and fullscreen modes even when the deck collapses.
    let focus_anchor = mxc::Button::new()?;
    focus_anchor.SetWidth(1.0)?;
    focus_anchor.SetHeight(1.0)?;
    focus_anchor.SetOpacity(0.0)?;
    let _ = focus_anchor.SetIsTabStop(true);
    focus_anchor.SetHorizontalAlignment(mux::HorizontalAlignment::Left)?;
    focus_anchor.SetVerticalAlignment(mux::VerticalAlignment::Top)?;
    let _ =
        focus_anchor.SetKeyboardAcceleratorPlacementMode(KeyboardAcceleratorPlacementMode::Hidden);
    let focus_loaded_ref = focus_anchor.clone();
    let focus_loaded_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        let _ = focus_loaded_ref.Focus(mux::FocusState::Programmatic);
        Ok(())
    });
    let _ = focus_anchor.Loaded(&focus_loaded_handler);
    let focus_click_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        player::toggle_play_pause();
        Ok(())
    });
    let _ = focus_anchor.Click(&focus_click_handler);
    video_stage.Children()?.Append(&focus_anchor)?;

    // Sync the libmpv host HWND to the stage's absolute position within the window.
    let stage_for_loaded = video_stage.clone();
    let loaded_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        sync_mpv_bounds(&stage_for_loaded);
        Ok(())
    });
    let _ = video_stage.Loaded(&loaded_handler);

    let stage_for_size = video_stage.clone();
    let stage_size_handler = mux::SizeChangedEventHandler::new(move |_sender, _args| {
        sync_mpv_bounds(&stage_for_size);
        Ok(())
    });
    let _ = video_stage.SizeChanged(&stage_size_handler);

    root.Children()?.Append(&video_stage)?;

    // Windows Media Player behavior: moving the mouse anywhere resets the idle timer.
    let pointer_handler = PointerEventHandler::new(move |_s, _a| {
        PLAYER_UI.with(|slot| {
            let mut guard = slot.borrow_mut();
            if let Some(ui) = guard.as_mut() {
                ui.last_input = Instant::now();
            }
        });
        Ok(())
    });
    let _ = root.PointerMoved(&pointer_handler);

    // Row 1: Sleek docked Windows 11 Media Player bottom control deck (98px height)
    let deck = mxc::Border::new()?;
    deck.SetHeight(98.0)?;
    deck.SetBackground(&solid_brush(SURFACE_PLAYER_DECK)?)?;
    deck.SetBorderBrush(&solid_brush(BORDER_SUBTLE)?)?;
    deck.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 1.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    deck.SetPadding(mux::Thickness {
        Left: 24.0,
        Top: 6.0,
        Right: 24.0,
        Bottom: 10.0,
    })?;
    deck.SetHorizontalAlignment(mux::HorizontalAlignment::Stretch)?;
    deck.SetVerticalAlignment(mux::VerticalAlignment::Stretch)?;
    mxc::Grid::SetRow(&deck, 1)?;

    let deck_stack = mxc::StackPanel::new()?;
    deck_stack.SetSpacing(4.0)?;

    // Row 1: Full-width Windows 11 timeline seek slider with elapsed & duration
    let timeline_grid = mxc::Grid::new()?;
    let tcols = timeline_grid.ColumnDefinitions()?;
    for (val, unit) in [
        (56.0, mux::GridUnitType::Pixel),
        (1.0, mux::GridUnitType::Star),
        (56.0, mux::GridUnitType::Pixel),
    ] {
        let cd = mxc::ColumnDefinition::new()?;
        cd.SetWidth(mux::GridLength {
            Value: val,
            GridUnitType: unit,
        })?;
        tcols.Append(&cd)?;
    }

    let elapsed_tb = styled_text("0:00", 12.0, TEXT_SECONDARY, None)?;
    elapsed_tb.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    elapsed_tb.SetHorizontalAlignment(mux::HorizontalAlignment::Left)?;
    mxc::Grid::SetColumn(&elapsed_tb, 0)?;
    timeline_grid.Children()?.Append(&elapsed_tb)?;

    let seek_slider = mxc::Slider::new()?;
    seek_slider.SetMinimum(0.0)?;
    seek_slider.SetMaximum(100.0)?;
    let _ = seek_slider.SetIsThumbToolTipEnabled(false);
    set_slider_value(&seek_slider, 0.0)?;
    let _ = AutomationProperties::SetName(&seek_slider, &h("Playback timeline"));
    seek_slider.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    seek_slider.SetMargin(mux::Thickness {
        Left: 8.0,
        Top: 0.0,
        Right: 8.0,
        Bottom: 0.0,
    })?;
    let seek_handler = RangeBaseValueChangedEventHandler::new(move |_sender, args| {
        if SYNCING_SEEK.load(Ordering::SeqCst) {
            return Ok(());
        }
        if let Some(args) = args {
            if let Ok(val) = args.NewValue() {
                player::seek_to_seconds(val);
            }
        }
        Ok(())
    });
    let _ = seek_slider.ValueChanged(&seek_handler);
    mxc::Grid::SetColumn(&seek_slider, 1)?;
    timeline_grid.Children()?.Append(&seek_slider)?;

    let duration_tb = styled_text("0:00", 12.0, TEXT_MUTED, None)?;
    duration_tb.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    duration_tb.SetHorizontalAlignment(mux::HorizontalAlignment::Right)?;
    mxc::Grid::SetColumn(&duration_tb, 2)?;
    timeline_grid.Children()?.Append(&duration_tb)?;
    deck_stack.Children()?.Append(&timeline_grid)?;

    // Row 2: Windows 11 Media Player 3-Zone Bar
    // Left: Now Playing artwork + title | Center: -10s, circular Play/Pause, +30s | Right: Volume + External + Fullscreen
    let controls_grid = mxc::Grid::new()?;
    let ccols = controls_grid.ColumnDefinitions()?;
    for (val, unit) in [
        (1.0, mux::GridUnitType::Star),
        (1.0, mux::GridUnitType::Auto),
        (1.0, mux::GridUnitType::Star),
    ] {
        let cd = mxc::ColumnDefinition::new()?;
        cd.SetWidth(mux::GridLength {
            Value: val,
            GridUnitType: unit,
        })?;
        ccols.Append(&cd)?;
    }

    // Left Zone: Now Playing poster thumbnail + title & source (Windows 11 Media Player signature)
    let now_playing = mxc::StackPanel::new()?;
    now_playing.SetOrientation(mxc::Orientation::Horizontal)?;
    now_playing.SetSpacing(12.0)?;
    now_playing.SetHorizontalAlignment(mux::HorizontalAlignment::Left)?;
    now_playing.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    mxc::Grid::SetColumn(&now_playing, 0)?;

    let thumb_border = mxc::Border::new()?;
    thumb_border.SetWidth(40.0)?;
    thumb_border.SetHeight(40.0)?;
    thumb_border.SetCornerRadius(corner_radius(6.0))?;
    thumb_border.SetBackground(&solid_brush(SURFACE_POSTER_FALLBACK)?)?;
    if let Some(p_url) = poster {
        if let Some(bitmap) = cached_bitmap(p_url, 96) {
            let p_img = mxc::Image::new()?;
            p_img.SetStretch(mxm::Stretch::UniformToFill)?;
            p_img.SetSource(&bitmap)?;
            thumb_border.SetChild(&p_img)?;
        }
    }
    now_playing.Children()?.Append(&thumb_border)?;

    let meta_stack = mxc::StackPanel::new()?;
    meta_stack.SetSpacing(1.0)?;
    meta_stack.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    meta_stack.SetMaxWidth(280.0)?;
    let np_title = styled_text(title_str, 13.0, TEXT_PRIMARY, Some(FONT_SEMIBOLD))?;
    np_title.SetMaxLines(1)?;
    np_title.SetTextTrimming(mux::TextTrimming::CharacterEllipsis)?;
    meta_stack.Children()?.Append(&np_title)?;
    let np_sub = styled_text(&stream_label, 11.0, TEXT_MUTED, None)?;
    np_sub.SetMaxLines(1)?;
    np_sub.SetTextTrimming(mux::TextTrimming::CharacterEllipsis)?;
    meta_stack.Children()?.Append(&np_sub)?;
    now_playing.Children()?.Append(&meta_stack)?;
    controls_grid.Children()?.Append(&now_playing)?;

    // Center Zone: Borderless -10s, Smooth Borderless Circular Play/Pause, Borderless +30s
    let center_row = mxc::StackPanel::new()?;
    center_row.SetOrientation(mxc::Orientation::Horizontal)?;
    center_row.SetSpacing(12.0)?;
    center_row.SetHorizontalAlignment(mux::HorizontalAlignment::Center)?;
    center_row.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    mxc::Grid::SetColumn(&center_row, 1)?;

    let back10 = fluent_glyph_button(
        '\u{ED3C}',
        40.0,
        "Seek back 10 seconds",
        "Seek back 10s (Left)",
    )?;
    attach_accelerator(
        &back10,
        VirtualKey::Left,
        VirtualKeyModifiers::None,
        Some(&root),
    );
    let back10_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        player::seek_relative(-10);
        Ok(())
    });
    back10.Click(&back10_handler)?;
    center_row.Children()?.Append(&back10)?;

    let play_pause_btn = mxc::Button::new()?;
    play_pause_btn.SetWidth(40.0)?;
    play_pause_btn.SetHeight(40.0)?;
    play_pause_btn.SetPadding(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    play_pause_btn.SetCornerRadius(corner_radius(20.0))?;
    play_pause_btn.SetBackground(&solid_brush(STREMIO_PURPLE)?)?;
    play_pause_btn.SetForeground(&solid_brush(TEXT_ON_ACCENT)?)?;
    play_pause_btn.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    set_accessibility(&play_pause_btn, "Play or Pause", "Play / Pause (Space)");
    attach_accelerator(
        &play_pause_btn,
        VirtualKey::Space,
        VirtualKeyModifiers::None,
        Some(&root),
    );
    let initial_paused = player::is_paused();
    play_pause_btn.SetContent(&mxc::SymbolIcon::CreateInstanceWithSymbol(
        if initial_paused {
            mxc::Symbol::Play
        } else {
            mxc::Symbol::Pause
        },
    )?)?;
    let play_handler = mux::RoutedEventHandler::new(move |sender, _a| {
        let now_playing = player::toggle_play_pause();
        if let Some(btn) = sender.as_ref().and_then(|s| s.cast::<mxc::Button>().ok()) {
            let sym = if now_playing {
                mxc::Symbol::Pause
            } else {
                mxc::Symbol::Play
            };
            if let Ok(icon) = mxc::SymbolIcon::CreateInstanceWithSymbol(sym) {
                let _ = btn.SetContent(&icon);
            }
        }
        Ok(())
    });
    play_pause_btn.Click(&play_handler)?;
    center_row.Children()?.Append(&play_pause_btn)?;

    let fwd30 = fluent_glyph_button(
        '\u{ED3D}',
        40.0,
        "Seek forward 30 seconds",
        "Seek forward 30s (Right)",
    )?;
    attach_accelerator(
        &fwd30,
        VirtualKey::Right,
        VirtualKeyModifiers::None,
        Some(&root),
    );
    let fwd30_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        player::seek_relative(30);
        Ok(())
    });
    fwd30.Click(&fwd30_handler)?;
    center_row.Children()?.Append(&fwd30)?;

    if let (Some(meta), Some(vid)) = (&state.selected_meta, &state.selected_video_id) {
        if let Some(next_ep) = meta.next_episode(vid) {
            let next_btn =
                fluent_icon_button(mxc::Symbol::Next, 40.0, "Next Episode", "Play Next Episode")?;
            let store_next = Arc::clone(store);
            let next_type = meta.r#type.clone().unwrap_or_else(|| "series".to_string());
            let next_vid = next_ep.id.clone();
            let next_handler = mux::RoutedEventHandler::new(move |_s, _a| {
                flush_playback_progress();
                PLAYER_UI.with(|slot| *slot.borrow_mut() = None);
                player::shutdown();
                overlay::hide_all();
                store_next.dispatch(AppAction::ClosePlayer);
                store_next.dispatch(AppAction::SelectEpisode {
                    r#type: next_type.clone(),
                    video_id: next_vid.clone(),
                });
                Ok(())
            });
            next_btn.Click(&next_handler)?;
            center_row.Children()?.Append(&next_btn)?;
        }
    }
    controls_grid.Children()?.Append(&center_row)?;

    // Right Zone: Borderless Mute + Volume Slider + External + Fullscreen
    let right_row = mxc::StackPanel::new()?;
    right_row.SetOrientation(mxc::Orientation::Horizontal)?;
    right_row.SetSpacing(6.0)?;
    right_row.SetHorizontalAlignment(mux::HorizontalAlignment::Right)?;
    right_row.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    mxc::Grid::SetColumn(&right_row, 2)?;

    let initial_muted = player::is_muted();
    let mute_btn = fluent_icon_button(
        if initial_muted {
            mxc::Symbol::Mute
        } else {
            mxc::Symbol::Volume
        },
        36.0,
        "Mute or Unmute",
        "Mute / Unmute (M)",
    )?;
    attach_accelerator(
        &mute_btn,
        VirtualKey::M,
        VirtualKeyModifiers::None,
        Some(&root),
    );
    let mute_handler = mux::RoutedEventHandler::new(move |sender, _a| {
        let muted = player::toggle_mute();
        if let Some(btn) = sender.as_ref().and_then(|s| s.cast::<mxc::Button>().ok()) {
            let sym = if muted {
                mxc::Symbol::Mute
            } else {
                mxc::Symbol::Volume
            };
            if let Ok(icon) = mxc::SymbolIcon::CreateInstanceWithSymbol(sym) {
                let _ = btn.SetContent(&icon);
            }
        }
        Ok(())
    });
    mute_btn.Click(&mute_handler)?;
    right_row.Children()?.Append(&mute_btn)?;

    let initial_vol = (player::volume() * 100.0).round().clamp(0.0, 100.0);
    let vol_slider = mxc::Slider::new()?;
    vol_slider.SetMinimum(0.0)?;
    vol_slider.SetMaximum(100.0)?;
    set_slider_value(&vol_slider, initial_vol)?;
    set_accessibility(&vol_slider, "Volume", "Volume");
    vol_slider.SetWidth(104.0)?;
    vol_slider.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    vol_slider.SetMargin(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 8.0,
        Bottom: 0.0,
    })?;
    let vol_handler = RangeBaseValueChangedEventHandler::new(move |_s, args| {
        if let Some(args) = args {
            if let Ok(val) = args.NewValue() {
                player::set_volume(val / 100.0);
            }
        }
        Ok(())
    });
    let _ = vol_slider.ValueChanged(&vol_handler);
    right_row.Children()?.Append(&vol_slider)?;

    // Native Windows 11 WinUI 3 Playback Speed MenuFlyout picker
    let speed_btn = mxc::Button::new()?;
    speed_btn.SetWidth(42.0)?;
    speed_btn.SetHeight(36.0)?;
    speed_btn.SetPadding(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    speed_btn.SetCornerRadius(corner_radius(6.0))?;
    speed_btn.SetBackground(&solid_brush(SURFACE_TRANSPARENT)?)?;
    speed_btn.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    speed_btn.SetContent(&styled_text(
        &format_speed(player::speed()),
        12.0,
        TEXT_PRIMARY,
        Some(FONT_SEMIBOLD),
    )?)?;
    set_accessibility(&speed_btn, "Playback speed", "Playback speed");
    let speed_handler = mux::RoutedEventHandler::new(move |sender, _a| {
        if let Some(btn) = sender.as_ref().and_then(|s| s.cast::<mxc::Button>().ok()) {
            let _ = show_speed_flyout(&btn);
        }
        Ok(())
    });
    speed_btn.Click(&speed_handler)?;
    right_row.Children()?.Append(&speed_btn)?;

    // Native Windows 11 WinUI 3 Audio Language MenuFlyout picker
    let audio_btn =
        fluent_icon_button(mxc::Symbol::Audio, 36.0, "Audio language", "Audio language")?;
    let audio_handler = mux::RoutedEventHandler::new(move |sender, _a| {
        if let Some(btn) = sender.as_ref().and_then(|s| s.cast::<mxc::Button>().ok()) {
            let _ = show_audio_language_flyout(&btn);
        }
        Ok(())
    });
    audio_btn.Click(&audio_handler)?;
    right_row.Children()?.Append(&audio_btn)?;

    // Native Windows 11 WinUI 3 Subtitles / Closed Captions MenuFlyout picker
    let sub_btn = fluent_icon_button(mxc::Symbol::ClosedCaption, 36.0, "Subtitles", "Subtitles")?;
    let online_subs = state.selected_subtitles.clone();
    let sub_handler = mux::RoutedEventHandler::new(move |sender, _a| {
        if let Some(btn) = sender.as_ref().and_then(|s| s.cast::<mxc::Button>().ok()) {
            let _ = show_subtitles_flyout(&btn, &online_subs);
        }
        Ok(())
    });
    sub_btn.Click(&sub_handler)?;
    right_row.Children()?.Append(&sub_btn)?;

    if let Some(uri) = launch_uri {
        let ext_btn = fluent_icon_button(
            mxc::Symbol::OpenWith,
            36.0,
            "Open in external player",
            "Open in external player",
        )?;
        let ext_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            let _ = open_uri(&uri);
            Ok(())
        });
        ext_btn.Click(&ext_handler)?;
        right_row.Children()?.Append(&ext_btn)?;
    }

    let fs_btn = fluent_icon_button(
        mxc::Symbol::FullScreen,
        36.0,
        "Toggle Fullscreen",
        "Toggle Fullscreen (F)",
    )?;
    attach_accelerator(
        &fs_btn,
        VirtualKey::F,
        VirtualKeyModifiers::None,
        Some(&root),
    );
    let fs_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        let now_fs = UI.with(|ui| {
            if let Some(handles) = ui.borrow().as_ref() {
                if let Some(app_win) = handles.app_window.as_ref() {
                    return toggle_fullscreen(app_win);
                }
            }
            false
        });
        IS_FULLSCREEN.store(now_fs, Ordering::SeqCst);
        force_rerender_current_page();
        Ok(())
    });
    fs_btn.Click(&fs_handler)?;
    right_row.Children()?.Append(&fs_btn)?;
    controls_grid.Children()?.Append(&right_row)?;

    deck_stack.Children()?.Append(&controls_grid)?;
    deck.SetChild(&deck_stack)?;
    root.Children()?.Append(&deck)?;

    // Escape exits Fullscreen first, or closes the player back to Detail.
    // Attached to focus_anchor with KeyboardAcceleratorPlacementMode::Hidden so no stray tooltip shows.
    if let Ok(esc_accel) = KeyboardAccelerator::new() {
        let _ = esc_accel.SetKey(VirtualKey::Escape);
        let _ = esc_accel.SetModifiers(VirtualKeyModifiers::None);
        let store_esc = Arc::clone(store);
        let esc_handler = TypedEventHandler::<
            KeyboardAccelerator,
            KeyboardAcceleratorInvokedEventArgs,
        >::new(move |_sender, args| {
            let exited_fs = UI.with(|ui| {
                ui.borrow()
                    .as_ref()
                    .and_then(|h| h.app_window.as_ref())
                    .map(exit_fullscreen_if_active)
                    .unwrap_or(false)
            });
            if exited_fs {
                IS_FULLSCREEN.store(false, Ordering::SeqCst);
                force_rerender_current_page();
            } else {
                flush_playback_progress();
                PLAYER_UI.with(|slot| *slot.borrow_mut() = None);
                player::shutdown();
                overlay::hide_all();
                store_esc.dispatch(AppAction::ClosePlayer);
            }
            if let Some(args) = args {
                let _ = args.SetHandled(true);
            }
            Ok(())
        });
        let _ = esc_accel.Invoked(&esc_handler);
        let _ = focus_anchor
            .SetKeyboardAcceleratorPlacementMode(KeyboardAcceleratorPlacementMode::Hidden);
        if let Ok(list) = focus_anchor.KeyboardAccelerators() {
            let _ = list.Append(&esc_accel);
        }
    }

    // Start low-overhead progress poller (subtitles render natively inside libmpv).
    let poller_alive = Arc::new(AtomicBool::new(true));
    let alive_flag = Arc::clone(&poller_alive);
    let initial_synced = resume_seconds.unwrap_or(0.0).floor() as u64;
    overlay::set_exit_fullscreen_handler(exit_fullscreen_from_overlay);
    overlay::set_title(title_str);
    PLAYER_UI.with(|slot| {
        *slot.borrow_mut() = Some(PlayerUiHandles {
            video_stage: video_stage.clone(),
            seek_slider,
            elapsed_tb,
            duration_tb,
            play_pause_btn,
            // Deliberately inverted: the first tick after any page build performs
            // the correct overlay transition (enter/exit fullscreen).
            was_fullscreen: !is_fs,
            last_input: Instant::now(),
            last_cursor: crate::mica::cursor_position(),
            last_playing: Some(!initial_paused),
            last_elapsed_sec: u64::MAX,
            last_duration_sec: 0,
            last_synced_sec: initial_synced,
            active_meta: state.selected_meta.clone(),
            active_video_id: state.selected_video_id.clone(),
            store: Arc::clone(store),
            poller_alive,
        });
    });

    std::thread::spawn(move || {
        while alive_flag.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(200));
            if !alive_flag.load(Ordering::Relaxed) {
                break;
            }
            let _ = dispatcher_queue.TryEnqueue(&DispatcherQueueHandler::new(move || {
                tick_player_ui();
                Ok(())
            }));
        }
    });

    Ok(root.cast()?)
}

/// Positions the libmpv video host HWND exactly over the player's video stage.
/// Uses TransformToVisual so the bounds stay correct through window resizes, DPI
/// changes, and fullscreen transitions (where the stage expands to the whole window).
fn sync_mpv_bounds(stage: &mxc::Grid) {
    UI.with(|ui| {
        let borrowed = ui.borrow();
        let Some(handles) = borrowed.as_ref() else {
            return;
        };
        let Ok(content) = handles.window.Content() else {
            return;
        };
        let Ok(transform) = stage.TransformToVisual(&content) else {
            return;
        };
        let Ok(origin) = transform.TransformPoint(windows::Foundation::Point { X: 0.0, Y: 0.0 })
        else {
            return;
        };
        let w = stage.ActualWidth().unwrap_or(0.0);
        let h = stage.ActualHeight().unwrap_or(0.0);
        if w > 1.0 && h > 1.0 {
            player::set_video_bounds(origin.X as f64, origin.Y as f64, w, h);
        }
    });
}

/// Exit-fullscreen callback for the overlay bar's fullscreen button.
fn exit_fullscreen_from_overlay() {
    let exited = UI.with(|ui| {
        ui.borrow()
            .as_ref()
            .and_then(|h| h.app_window.as_ref())
            .map(exit_fullscreen_if_active)
            .unwrap_or(false)
    });
    if exited {
        IS_FULLSCREEN.store(false, Ordering::SeqCst);
        force_rerender_current_page();
    }
}

fn tick_player_ui() {
    let progress = player::playback_progress();
    let fg_hwnd = UI.with(|ui| ui.borrow().as_ref().and_then(|h| window_hwnd(&h.window)));

    PLAYER_UI.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(ui) = guard.as_mut() else {
            return;
        };

        let is_fs = IS_FULLSCREEN.load(Ordering::SeqCst);
        // Poll physical cursor movement so moving the mouse anywhere over libmpv's
        // video HWND in fullscreen wakes the floating control capsule immediately.
        if is_fs {
            if let Some(hwnd) = fg_hwnd {
                if crate::mica::is_foreground_window(hwnd) {
                    if let Some(cur) = crate::mica::cursor_position() {
                        if let Some(prev) = ui.last_cursor {
                            if (cur.0 - prev.0).abs() >= 2 || (cur.1 - prev.1).abs() >= 2 {
                                ui.last_input = Instant::now();
                            }
                        }
                        ui.last_cursor = Some(cur);
                    }
                }
            }
        }
        // Safety-net re-sync of the libmpv host HWND. The FullScreen presenter
        // transition can leave the surface at stale bounds because the stage's
        // SizeChanged does not fire when its DIP size is unchanged; re-syncing
        // every tick converges within 250 ms of any layout change. In fullscreen
        // the XAML chrome rows stay collapsed, so pin straight to the client area.
        if is_fs {
            player::fill_client_area();
        } else {
            sync_mpv_bounds(&ui.video_stage);
        }

        // Fullscreen transition hook — catches every toggle path (button,
        // double-tap, Win+Shift+Enter, Escape). The translucent overlay
        // controls exist only while fullscreen.
        if is_fs != ui.was_fullscreen {
            ui.was_fullscreen = is_fs;
            if is_fs {
                let hwnd = UI.with(|ui| ui.borrow().as_ref().and_then(|h| window_hwnd(&h.window)));
                if let Some(hwnd) = hwnd {
                    overlay::ensure_created(hwnd);
                    overlay::sync_to_client_area();
                    overlay::set_bar_visible(true);
                }
            } else {
                overlay::hide_all();
            }
        }

        let Some((pos, dur, is_playing)) = progress else {
            return;
        };
        let pos_sec = pos.max(0.0).floor() as u64;
        let dur_sec = dur.max(0.0).floor() as u64;

        // One-shot pipeline diagnostics once the stream is actually decoding. Written to
        // %LOCALAPPDATA%\StremioRS\playback-diagnostics.txt so hardware acceleration can
        // be verified (hwdec-current should name a real decoder, not "no").
        if dur_sec > 0 && ui.last_duration_sec == 0 {
            if let Some(diag) = player::playback_diagnostics() {
                tracing::info!("libmpv pipeline: {diag}");
                if let Ok(dir) = std::env::var("LOCALAPPDATA") {
                    let path = std::path::Path::new(&dir)
                        .join("StremioRS")
                        .join("playback-diagnostics.txt");
                    let _ = std::fs::write(&path, format!("{diag}\n"));
                }
            }
        }

        if is_fs {
            // Windows Media Player behavior: the translucent overlay bar stays
            // up while paused or while there is recent input (including inside
            // the bar itself), and fades out after 3s of idle playback.
            let bar_active = overlay::bar_input_elapsed()
                .map(|e| e < std::time::Duration::from_secs(3))
                .unwrap_or(false);
            let idle = ui.last_input.elapsed() >= std::time::Duration::from_secs(3) && !bar_active;
            overlay::set_bar_visible(!is_playing || !idle);
            overlay::sync_to_client_area();
            overlay::update_progress(pos, dur, is_playing);
        }

        SYNCING_SEEK.store(true, Ordering::SeqCst);
        if dur_sec > 0 && dur_sec != ui.last_duration_sec {
            ui.last_duration_sec = dur_sec;
            let _ = ui.seek_slider.SetMaximum(dur);
            let _ = ui.duration_tb.SetText(&h(&format_duration(dur)));
        }
        if pos_sec != ui.last_elapsed_sec {
            ui.last_elapsed_sec = pos_sec;
            if dur > 1.0 {
                let _ = set_slider_value(&ui.seek_slider, pos.min(dur));
            }
            let _ = ui.elapsed_tb.SetText(&h(&format_duration(pos)));
        }
        SYNCING_SEEK.store(false, Ordering::SeqCst);

        if ui.last_playing != Some(is_playing) {
            ui.last_playing = Some(is_playing);
            if is_fs {
                overlay::flash_play_pause(!is_playing);
            }
            let sym = if is_playing {
                mxc::Symbol::Pause
            } else {
                mxc::Symbol::Play
            };
            if let Ok(icon) = mxc::SymbolIcon::CreateInstanceWithSymbol(sym) {
                let _ = ui.play_pause_btn.SetContent(&icon);
            }
        }

        // Periodically save & cloud-sync watch progress every ~20s of playback.
        if dur_sec >= 10 && pos_sec >= 5 && pos_sec.abs_diff(ui.last_synced_sec) >= 20 {
            ui.last_synced_sec = pos_sec;
            if let Some(meta) = ui.active_meta.as_ref() {
                ui.store.dispatch(AppAction::RecordPlaybackProgress {
                    meta: meta.clone(),
                    video_id: ui.active_video_id.clone(),
                    position_seconds: pos,
                    duration_seconds: dur,
                });
            }
        }
    });
}

fn show_speed_flyout(anchor: &mxc::Button) -> Result<()> {
    let flyout = mxc::MenuFlyout::new()?;
    let _ = flyout.SetPlacement(mxc::Primitives::FlyoutPlacementMode::TopEdgeAlignedRight);
    let items = flyout.Items()?;
    let current = player::speed();

    for (val, label) in [
        (0.5, "0.5×"),
        (0.75, "0.75×"),
        (1.0, "1.0× (Normal)"),
        (1.25, "1.25×"),
        (1.5, "1.5×"),
        (2.0, "2.0×"),
    ] {
        let item = mxc::ToggleMenuFlyoutItem::new()?;
        item.SetText(&h(label))?;
        item.SetIsChecked((current - val).abs() < 0.01)?;
        let btn_ref = anchor.clone();
        let handler = mux::RoutedEventHandler::new(move |_s, _a| {
            player::set_speed(val);
            if let Ok(tb) = styled_text(&format_speed(val), 12.0, TEXT_PRIMARY, Some(FONT_SEMIBOLD))
            {
                let _ = btn_ref.SetContent(&tb);
            }
            Ok(())
        });
        item.Click(&handler)?;
        items.Append(&item.cast::<mxc::MenuFlyoutItemBase>()?)?;
    }

    let _ = flyout.ShowAt(&anchor.cast::<mux::FrameworkElement>()?);
    Ok(())
}

fn format_speed(speed: f64) -> String {
    if (speed - speed.round()).abs() < 0.01 {
        format!("{:.0}×", speed.round())
    } else if ((speed * 10.0) - (speed * 10.0).round()).abs() < 0.01 {
        format!("{speed:.1}×")
    } else {
        format!("{speed:.2}×")
    }
}

fn parse_season_episode_badge(video_id: &str) -> Option<String> {
    let mut parts = video_id.rsplit(':');
    let ep: i32 = parts.next()?.parse().ok()?;
    let season: i32 = parts.next()?.parse().ok()?;
    if season >= 0 && ep >= 0 {
        Some(format!("S{season} E{ep}"))
    } else {
        None
    }
}

fn player_media_title(state: &AppState) -> String {
    let Some(meta) = state.selected_meta.as_ref() else {
        return "Now Playing".to_string();
    };
    if let Some(vid) = state.selected_video_id.as_deref() {
        if let Some(ep) = meta.find_video(vid) {
            if let (Some(s), Some(e)) = (ep.season, ep.episode) {
                return format!("{} — S{s} E{e}", meta.name);
            }
        } else if let Some(badge) = parse_season_episode_badge(vid) {
            return format!("{} — {badge}", meta.name);
        }
    }
    meta.name.clone()
}

fn show_audio_language_flyout(anchor: &mxc::Button) -> Result<()> {
    let flyout = mxc::MenuFlyout::new()?;
    let _ = flyout.SetPlacement(mxc::Primitives::FlyoutPlacementMode::TopEdgeAlignedRight);
    let items = flyout.Items()?;

    let tracks = player::audio_tracks();
    if tracks.is_empty() {
        let empty = mxc::MenuFlyoutItem::new()?;
        empty.SetText(&h("No audio tracks available yet"))?;
        empty.SetIsEnabled(false)?;
        items.Append(&empty.cast::<mxc::MenuFlyoutItemBase>()?)?;
    } else {
        for track in tracks {
            let item = mxc::ToggleMenuFlyoutItem::new()?;
            item.SetText(&h(&track.label))?;
            item.SetIsChecked(track.selected)?;
            let id = track.id;
            let handler = mux::RoutedEventHandler::new(move |_s, _a| {
                player::select_audio_track(id);
                Ok(())
            });
            item.Click(&handler)?;
            items.Append(&item.cast::<mxc::MenuFlyoutItemBase>()?)?;
        }
    }

    let _ = flyout.ShowAt(&anchor.cast::<mux::FrameworkElement>()?);
    Ok(())
}

fn show_subtitles_flyout(anchor: &mxc::Button, online_subs: &[Subtitle]) -> Result<()> {
    let flyout = mxc::MenuFlyout::new()?;
    let _ = flyout.SetPlacement(mxc::Primitives::FlyoutPlacementMode::TopEdgeAlignedRight);
    let items = flyout.Items()?;

    let tracks = player::subtitle_tracks();
    let active_external = player::active_external_subtitle_url();
    let any_active = tracks.iter().any(|t| t.selected) || active_external.is_some();

    let off_item = mxc::ToggleMenuFlyoutItem::new()?;
    off_item.SetText(&h("Off"))?;
    off_item.SetIsChecked(!any_active)?;
    let off_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        player::select_subtitle_track(None);
        Ok(())
    });
    off_item.Click(&off_handler)?;
    items.Append(&off_item.cast::<mxc::MenuFlyoutItemBase>()?)?;

    for track in &tracks {
        let item = mxc::ToggleMenuFlyoutItem::new()?;
        item.SetText(&h(&track.label))?;
        item.SetIsChecked(track.selected && active_external.is_none())?;
        let id = track.id;
        let handler = mux::RoutedEventHandler::new(move |_s, _a| {
            player::select_subtitle_track(Some(id));
            Ok(())
        });
        item.Click(&handler)?;
        items.Append(&item.cast::<mxc::MenuFlyoutItemBase>()?)?;
    }

    if !online_subs.is_empty() {
        let sep = mxc::MenuFlyoutSeparator::new()?;
        items.Append(&sep.cast::<mxc::MenuFlyoutItemBase>()?)?;

        let mut per_lang: HashMap<String, usize> = HashMap::new();
        let mut added = 0usize;
        for sub in online_subs {
            if sub.url.trim().is_empty() {
                continue;
            }
            let lang_key = sub.lang.trim().to_ascii_lowercase();
            let count = per_lang.entry(lang_key).or_insert(0);
            if *count >= 2 {
                continue;
            }
            *count += 1;
            let base_label = sub.display_label();
            let label = if *count > 1 {
                format!("{base_label} #{}", *count)
            } else {
                base_label
            };
            let item = mxc::ToggleMenuFlyoutItem::new()?;
            item.SetText(&h(&label))?;
            item.SetIsChecked(active_external.as_deref() == Some(sub.url.as_str()))?;
            let url = sub.url.clone();
            let lang = sub.lang.clone();
            let title = label.clone();
            let handler = mux::RoutedEventHandler::new(move |_s, _a| {
                player::add_external_subtitle(&url, &title, &lang);
                Ok(())
            });
            item.Click(&handler)?;
            items.Append(&item.cast::<mxc::MenuFlyoutItemBase>()?)?;
            added += 1;
            if added >= 24 {
                break;
            }
        }
    }

    let _ = flyout.ShowAt(&anchor.cast::<mux::FrameworkElement>()?);
    Ok(())
}

fn force_rerender_current_page() {
    let snapshot = UI.with(|ui| {
        let mut guard = ui.borrow_mut();
        let handles = guard.as_mut()?;
        handles.last_rendered_rev = 0;
        Some(handles.store.snapshot())
    });
    if let Some(state) = snapshot {
        let _ = render_state(state);
    }
}

fn build_board_codec_warning_banner(
    codecs: &player::CodecSupport,
    store: &Arc<AppStore>,
) -> Result<mux::UIElement> {
    let outer = mxc::Border::new()?;
    outer.SetBackground(&solid_brush(WARNING_SURFACE)?)?;
    outer.SetBorderBrush(&solid_brush(WARNING_BORDER)?)?;
    outer.SetBorderThickness(mux::Thickness {
        Left: 6.0,
        Top: 2.0,
        Right: 2.0,
        Bottom: 2.0,
    })?;
    outer.SetCornerRadius(corner_radius(12.0))?;
    outer.SetPadding(mux::Thickness {
        Left: 28.0,
        Top: 22.0,
        Right: 28.0,
        Bottom: 22.0,
    })?;
    outer.SetMargin(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 16.0,
    })?;

    let stack = mxc::StackPanel::new()?;
    stack.SetSpacing(14.0)?;

    let heading_row = mxc::StackPanel::new()?;
    heading_row.SetOrientation(mxc::Orientation::Horizontal)?;
    heading_row.SetSpacing(14.0)?;
    heading_row.SetVerticalAlignment(mux::VerticalAlignment::Center)?;

    let warn_icon = mxc::SymbolIcon::CreateInstanceWithSymbol(mxc::Symbol::Important)?;
    warn_icon.SetForeground(&solid_brush(WARNING_ACCENT)?)?;
    let _ = warn_icon.SetWidth(28.0);
    let _ = warn_icon.SetHeight(28.0);
    heading_row.Children()?.Append(&warn_icon)?;

    let heading_text = if !codecs.hevc && !codecs.dolby_audio() {
        "VIDEO WILL NOT PLAY — Install HEVC & Dolby Audio from Microsoft Store"
    } else if !codecs.hevc {
        "VIDEO WILL NOT PLAY — Install HEVC Video Extension from Microsoft Store"
    } else {
        "NO SURROUND SOUND — Install Dolby Audio Extension from Microsoft Store"
    };
    let heading_tb = styled_text(heading_text, 20.0, WARNING_ACCENT, Some(FONT_BOLD))?;
    heading_tb.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
    heading_row.Children()?.Append(&heading_tb)?;
    stack.Children()?.Append(&heading_row)?;

    let body_text = if !codecs.hevc && !codecs.dolby_audio() {
        "Windows 11 does NOT include HEVC (H.265) or Dolby Digital codecs. The vast majority of 4K, HDR, and modern 1080p streams on Stremio use HEVC and will NOT play until you install Microsoft's free HEVC Video Extensions from the Microsoft Store. Dolby 5.1 surround audio also needs a separate free extension on Windows 11 24H2+. Installation takes under a minute."
    } else if !codecs.hevc {
        "The HEVC (H.265) codec is NOT installed on this PC. Most 4K HDR and modern 1080p Stremio streams use HEVC and WILL NOT PLAY without it. Install Microsoft's free HEVC Video Extensions from the Microsoft Store — it takes under a minute and unlocks all 4K/HDR content."
    } else {
        "Windows 11 24H2+ removed built-in Dolby Digital (AC-3/E-AC-3) decoding. Streams with 5.1 surround sound will play WITHOUT AUDIO until you install the free Dolby Audio extension from the Microsoft Store, or switch to an AAC/Stereo track."
    };
    let body_tb = styled_text(body_text, 15.0, TEXT_PRIMARY, None)?;
    body_tb.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
    stack.Children()?.Append(&body_tb)?;

    let actions = mxc::StackPanel::new()?;
    actions.SetOrientation(mxc::Orientation::Horizontal)?;
    actions.SetSpacing(10.0)?;
    actions.SetMargin(mux::Thickness {
        Left: 0.0,
        Top: 2.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;

    if !codecs.hevc {
        let hevc_btn = warning_accent_button("Install HEVC (Microsoft Store)")?;
        let hevc_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            let _ = open_uri(player::MS_STORE_HEVC_URL);
            Ok(())
        });
        hevc_btn.Click(&hevc_handler)?;
        actions.Children()?.Append(&hevc_btn)?;

        let oem_btn = mxc::Button::new()?;
        oem_btn.SetContent(&text_content("HEVC (Device Manufacturer)")?)?;
        oem_btn.SetCornerRadius(corner_radius(6.0))?;
        let oem_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            let _ = open_uri(player::MS_STORE_HEVC_OEM_URL);
            Ok(())
        });
        oem_btn.Click(&oem_handler)?;
        actions.Children()?.Append(&oem_btn)?;
    }

    if !codecs.dolby_audio() {
        let dolby_btn = if codecs.hevc {
            warning_accent_button("Dolby Audio (Microsoft Store)")?
        } else {
            let btn = mxc::Button::new()?;
            btn.SetContent(&text_content("Dolby Audio (Microsoft Store)")?)?;
            btn.SetCornerRadius(corner_radius(6.0))?;
            btn
        };
        let dolby_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            let _ = open_uri(player::MS_STORE_DOLBY_URL);
            Ok(())
        });
        dolby_btn.Click(&dolby_handler)?;
        actions.Children()?.Append(&dolby_btn)?;
    }

    let settings_btn = mxc::Button::new()?;
    settings_btn.SetContent(&text_content("Codec Status")?)?;
    settings_btn.SetCornerRadius(corner_radius(6.0))?;
    let store_settings = Arc::clone(store);
    let settings_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        store_settings.dispatch(AppAction::SetView(View::Settings));
        Ok(())
    });
    settings_btn.Click(&settings_handler)?;
    actions.Children()?.Append(&settings_btn)?;

    // Only allow dismissing when HEVC is installed (Dolby-only warning is less critical).
    // When HEVC is missing the banner stays until the codec is installed.
    if codecs.hevc {
        let dismiss_btn = mxc::Button::new()?;
        dismiss_btn.SetContent(&text_content("Dismiss")?)?;
        dismiss_btn.SetBackground(&solid_brush(SURFACE_TRANSPARENT)?)?;
        dismiss_btn.SetBorderThickness(mux::Thickness {
            Left: 0.0,
            Top: 0.0,
            Right: 0.0,
            Bottom: 0.0,
        })?;
        dismiss_btn.SetForeground(&solid_brush(TEXT_SECONDARY)?)?;
        let dismiss_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            BOARD_CODEC_BANNER_DISMISSED.store(true, Ordering::SeqCst);
            force_rerender_current_page();
            Ok(())
        });
        dismiss_btn.Click(&dismiss_handler)?;
        actions.Children()?.Append(&dismiss_btn)?;
    }

    stack.Children()?.Append(&actions)?;
    outer.SetChild(&stack)?;
    Ok(outer.cast()?)
}

fn build_settings_codecs_card() -> Result<mux::UIElement> {
    let codecs = player::codec_support();
    let card = surface_card()?;
    if codecs.missing_required_codecs() {
        card.SetBorderBrush(&solid_brush(WARNING_BORDER)?)?;
    }

    let stack = mxc::StackPanel::new()?;
    stack.SetSpacing(12.0)?;

    let title_row = mxc::StackPanel::new()?;
    title_row.SetOrientation(mxc::Orientation::Horizontal)?;
    title_row.SetSpacing(10.0)?;
    title_row.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    title_row
        .Children()?
        .Append(&section_title("Playback Engine")?)?;
    title_row.Children()?.Append(&account_badge(
        "libmpv — All Codecs Built In",
        STATUS_OK_BG,
        TEXT_PRIMARY,
    )?)?;
    stack.Children()?.Append(&title_row)?;

    stack.Children()?.Append(&muted_text(
        "StremioRS plays video through libmpv (ffmpeg) with WASAPI audio and D3D11 hardware acceleration. Every codec — HEVC, AV1, HDR, Dolby TrueHD, DTS, AC-3/E-AC-3, Atmos, AAC, Opus, FLAC — is decoded internally, so no Microsoft Store codec extensions are required. The system extensions below are listed for reference only.",
    )?)?;

    stack.Children()?.Append(&build_codec_status_row(
        "HEVC Video Extensions (H.265 / 4K HDR)",
        "Required for most 4K HDR and modern 1080p streams",
        codecs.hevc,
        true,
        player::MS_STORE_HEVC_URL,
        Some(("OEM Version", player::MS_STORE_HEVC_OEM_URL)),
    )?)?;

    stack.Children()?.Append(&build_codec_status_row(
        "Dolby Digital Audio (AC-3 / E-AC-3)",
        "Required for 5.1 & Atmos surround tracks on Windows 11 24H2+",
        codecs.dolby_audio(),
        true,
        player::MS_STORE_DOLBY_URL,
        None,
    )?)?;

    stack.Children()?.Append(&build_codec_status_row(
        "AV1 Video Extension",
        "Hardware-accelerated next-gen streaming",
        codecs.av1,
        false,
        player::MS_STORE_AV1_URL,
        None,
    )?)?;

    let recheck_btn = mxc::Button::new()?;
    recheck_btn.SetContent(&text_content("Re-check Installed Codecs")?)?;
    recheck_btn.SetCornerRadius(corner_radius(6.0))?;
    let recheck_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        let updated = player::recheck_codecs();
        if !updated.missing_required_codecs() {
            BOARD_CODEC_BANNER_DISMISSED.store(false, Ordering::SeqCst);
        }
        force_rerender_current_page();
        Ok(())
    });
    recheck_btn.Click(&recheck_handler)?;
    stack.Children()?.Append(&recheck_btn)?;

    card.SetChild(&stack)?;
    Ok(card.cast()?)
}

fn build_codec_status_row(
    name: &str,
    description: &str,
    installed: bool,
    required: bool,
    store_url: &'static str,
    secondary_link: Option<(&'static str, &'static str)>,
) -> Result<mux::UIElement> {
    let row_card = mxc::Border::new()?;
    row_card.SetBackground(&solid_brush(SURFACE_CARD_ELEVATED)?)?;
    row_card.SetCornerRadius(corner_radius(8.0))?;
    row_card.SetPadding(mux::Thickness {
        Left: 14.0,
        Top: 12.0,
        Right: 14.0,
        Bottom: 12.0,
    })?;

    let grid = mxc::Grid::new()?;
    let cols = grid.ColumnDefinitions()?;
    let c0 = mxc::ColumnDefinition::new()?;
    c0.SetWidth(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    let c1 = mxc::ColumnDefinition::new()?;
    c1.SetWidth(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Auto,
    })?;
    cols.Append(&c0)?;
    cols.Append(&c1)?;

    let left = mxc::StackPanel::new()?;
    left.SetSpacing(4.0)?;
    left.SetVerticalAlignment(mux::VerticalAlignment::Center)?;

    let name_line = mxc::StackPanel::new()?;
    name_line.SetOrientation(mxc::Orientation::Horizontal)?;
    name_line.SetSpacing(8.0)?;
    name_line.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    name_line
        .Children()?
        .Append(&styled_text(name, 14.0, TEXT_PRIMARY, Some(FONT_SEMIBOLD))?)?;
    let (badge_label, badge_bg, badge_fg) = if installed {
        ("✓ Installed", STATUS_OK_BG, TEXT_PRIMARY)
    } else if required {
        ("⚠ Missing — Required", STATUS_WARN_BG, WARNING_ACCENT)
    } else {
        ("Not Installed", SURFACE_CARD, TEXT_SECONDARY)
    };
    name_line
        .Children()?
        .Append(&account_badge(badge_label, badge_bg, badge_fg)?)?;
    left.Children()?.Append(&name_line)?;

    let desc_tb = styled_text(description, 12.0, TEXT_MUTED, None)?;
    desc_tb.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
    left.Children()?.Append(&desc_tb)?;
    mxc::Grid::SetColumn(&left, 0)?;
    grid.Children()?.Append(&left)?;

    if !installed {
        let btns = mxc::StackPanel::new()?;
        btns.SetOrientation(mxc::Orientation::Horizontal)?;
        btns.SetSpacing(6.0)?;
        btns.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
        btns.SetMargin(mux::Thickness {
            Left: 12.0,
            Top: 0.0,
            Right: 0.0,
            Bottom: 0.0,
        })?;

        let primary = if required {
            warning_accent_button("Microsoft Store")?
        } else {
            let b = mxc::Button::new()?;
            b.SetContent(&text_content("Microsoft Store")?)?;
            b.SetCornerRadius(corner_radius(6.0))?;
            b
        };
        let p_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            let _ = open_uri(store_url);
            Ok(())
        });
        primary.Click(&p_handler)?;
        btns.Children()?.Append(&primary)?;

        if let Some((sec_label, sec_url)) = secondary_link {
            let sec_btn = mxc::Button::new()?;
            sec_btn.SetContent(&text_content(sec_label)?)?;
            sec_btn.SetCornerRadius(corner_radius(6.0))?;
            let s_handler = mux::RoutedEventHandler::new(move |_s, _a| {
                let _ = open_uri(sec_url);
                Ok(())
            });
            sec_btn.Click(&s_handler)?;
            btns.Children()?.Append(&sec_btn)?;
        }

        mxc::Grid::SetColumn(&btns, 1)?;
        grid.Children()?.Append(&btns)?;
    }

    row_card.SetChild(&grid)?;
    Ok(row_card.cast()?)
}

fn warning_accent_button(label: &str) -> Result<mxc::Button> {
    let btn = mxc::Button::new()?;
    btn.SetContent(&styled_text(
        label,
        15.0,
        WARNING_TEXT_DARK,
        Some(FONT_BOLD),
    )?)?;
    btn.SetCornerRadius(corner_radius(8.0))?;
    btn.SetPadding(mux::Thickness {
        Left: 22.0,
        Top: 12.0,
        Right: 22.0,
        Bottom: 12.0,
    })?;
    btn.SetBackground(&solid_brush(WARNING_ACCENT)?)?;
    btn.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    Ok(btn)
}

fn set_slider_value(slider: &mxc::Slider, value: f64) -> Result<()> {
    let prop = mxc::Primitives::RangeBase::ValueProperty()?;
    let boxed = windows::Foundation::PropertyValue::CreateDouble(value)?;
    slider.SetValue(&prop, &boxed)
}

fn format_duration(seconds: f64) -> String {
    let total = seconds.max(0.0).floor() as u64;
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins}:{secs:02}")
    }
}

fn load_local_logo_image(size: f64) -> Option<mxc::Image> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    for candidate in ["Assets\\AppIcon.png", "Assets\\Square150x150Logo.png"] {
        let path = dir.join(candidate);
        if path.is_file() {
            let url = format!("file:///{}", path.to_string_lossy().replace('\\', "/"));
            let uri = windows::Foundation::Uri::CreateUri(&h(&url)).ok()?;
            let bitmap = mxm::Imaging::BitmapImage::CreateInstanceWithUriSource(&uri).ok()?;
            let _ = bitmap.SetDecodePixelType(mxm::Imaging::DecodePixelType::Logical);
            let _ = bitmap.SetDecodePixelWidth((size * 2.0) as i32);
            let img = mxc::Image::new().ok()?;
            let _ = img.SetWidth(size);
            let _ = img.SetHeight(size);
            let _ = img.SetStretch(mxm::Stretch::Uniform);
            let _ = img.SetSource(&bitmap);
            return Some(img);
        }
    }
    None
}

fn set_accessibility<T: Interface>(element: &T, name: &str, tooltip: &str) {
    if let Ok(dep) = element.cast::<mux::DependencyObject>() {
        let _ = AutomationProperties::SetName(&dep, &h(name));
        if let Ok(tip) = text_content(tooltip) {
            let _ = mxc::ToolTipService::SetToolTip(&dep, &tip);
        }
    }
}

fn attach_accelerator(
    btn: &mxc::Button,
    key: VirtualKey,
    modifiers: VirtualKeyModifiers,
    scope_owner: Option<&mxc::Grid>,
) {
    if let Ok(accel) = KeyboardAccelerator::new() {
        let _ = accel.SetKey(key);
        let _ = accel.SetModifiers(modifiers);
        if let Some(owner) = scope_owner {
            if let Ok(dep) = owner.cast::<mux::DependencyObject>() {
                let _ = accel.SetScopeOwner(&dep);
            }
        }
        let _ = btn.SetKeyboardAcceleratorPlacementMode(KeyboardAcceleratorPlacementMode::Hidden);
        if let Ok(list) = btn.KeyboardAccelerators() {
            let _ = list.Append(&accel);
        }
    }
}

fn fluent_icon_button(
    symbol: mxc::Symbol,
    size: f64,
    name: &str,
    tooltip: &str,
) -> Result<mxc::Button> {
    let btn = mxc::Button::new()?;
    btn.SetWidth(size)?;
    btn.SetHeight(size)?;
    btn.SetPadding(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    btn.SetCornerRadius(corner_radius(6.0))?;
    btn.SetBackground(&solid_brush(SURFACE_TRANSPARENT)?)?;
    btn.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    set_accessibility(&btn, name, tooltip);
    btn.SetContent(&mxc::SymbolIcon::CreateInstanceWithSymbol(symbol)?)?;
    Ok(btn)
}

/// Borderless icon button using a Segoe Fluent Icons glyph (verified against the
/// system font). Used for transport icons that have no `Symbol` enum equivalent,
/// e.g. SkipBack10 (U+ED3C) and SkipForward30 (U+ED3D) from Windows Media Player.
fn fluent_glyph_button(glyph: char, size: f64, name: &str, tooltip: &str) -> Result<mxc::Button> {
    let btn = mxc::Button::new()?;
    btn.SetWidth(size)?;
    btn.SetHeight(size)?;
    btn.SetPadding(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    btn.SetCornerRadius(corner_radius(6.0))?;
    btn.SetBackground(&solid_brush(SURFACE_TRANSPARENT)?)?;
    btn.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    set_accessibility(&btn, name, tooltip);
    let icon = mxc::FontIcon::new()?;
    icon.SetFontFamily(&mxm::FontFamily::CreateInstanceWithName(&h(
        "Segoe Fluent Icons",
    ))?)?;
    let glyph_str = glyph.to_string();
    icon.SetGlyph(&h(&glyph_str))?;
    icon.SetFontSize(size * 0.58)?;
    icon.SetForeground(&solid_brush(TEXT_PRIMARY)?)?;
    btn.SetContent(&icon)?;
    Ok(btn)
}

fn trigger_stream_playback(stream: &Stream, streaming_server_url: &str, store: &Arc<AppStore>) {
    if stream
        .embedded_playback_url(Some(streaming_server_url))
        .is_some()
    {
        store.dispatch(AppAction::PlayStream {
            stream: stream.clone(),
        });
    } else {
        if let Some(uri) = stream.launch_uri() {
            let _ = open_uri(&uri);
        }
        store.dispatch(AppAction::SelectStream {
            stream: stream.clone(),
        });
    }
}

fn build_stream_button(
    stream: &Stream,
    is_active: bool,
    streaming_server_url: &str,
    store: &Arc<AppStore>,
) -> Result<mux::UIElement> {
    let btn = mxc::Button::new()?;
    btn.SetHorizontalAlignment(mux::HorizontalAlignment::Stretch)?;
    btn.SetHorizontalContentAlignment(mux::HorizontalAlignment::Left)?;
    btn.SetBackground(&solid_brush(if is_active {
        SURFACE_CARD_ACTIVE
    } else {
        SURFACE_CARD
    })?)?;
    btn.SetBorderBrush(&solid_brush(if is_active {
        BORDER_ACCENT
    } else {
        BORDER_SUBTLE
    })?)?;
    btn.SetCornerRadius(corner_radius(10.0))?;
    btn.SetPadding(mux::Thickness {
        Left: 14.0,
        Top: 12.0,
        Right: 14.0,
        Bottom: 12.0,
    })?;

    let sp = mxc::StackPanel::new()?;
    sp.SetSpacing(4.0)?;

    let can_embed = stream
        .embedded_playback_url(Some(streaming_server_url))
        .is_some();
    let heading = if stream.url.is_some() {
        stream.display_title()
    } else if stream.info_hash.is_some() && can_embed {
        format!("[LOCAL SERVER]  {}", stream.display_title())
    } else if stream.info_hash.is_some() {
        format!("[MAGNET]  {}", stream.display_title())
    } else if stream.yt_id.is_some() {
        format!("[YOUTUBE]  {}", stream.display_title())
    } else if stream.external_url.is_some() {
        format!("[EXTERNAL]  {}", stream.display_title())
    } else {
        stream.display_title()
    };

    let name = styled_text(&heading, 14.0, TEXT_PRIMARY, Some(FONT_SEMIBOLD))?;
    sp.Children()?.Append(&name)?;

    let detail = styled_text(&stream.display_subtitle(), 12.0, TEXT_MUTED, None)?;
    detail.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
    sp.Children()?.Append(&detail)?;

    btn.SetContent(&sp)?;

    let store_clone = Arc::clone(store);
    let stream_clone = stream.clone();
    let server = streaming_server_url.to_string();
    let handler = mux::RoutedEventHandler::new(move |_s, _a| {
        trigger_stream_playback(&stream_clone, &server, &store_clone);
        Ok(())
    });
    btn.Click(&handler)?;

    Ok(btn.cast()?)
}

fn build_settings_page(
    state: &AppState,
    store: &Arc<AppStore>,
    backdrop_label: &str,
    backdrop_style: MicaStyle,
) -> Result<mux::UIElement> {
    let scroll = mxc::ScrollViewer::new()?;
    let panel = mxc::StackPanel::new()?;
    panel.SetSpacing(18.0)?;
    panel.SetMaxWidth(780.0)?;
    panel.SetHorizontalAlignment(mux::HorizontalAlignment::Left)?;
    panel.SetMargin(mux::Thickness {
        Left: 28.0,
        Top: 22.0,
        Right: 28.0,
        Bottom: 28.0,
    })?;

    panel.Children()?.Append(&page_title("Settings")?)?;

    // 1. Account (General — Stremio Account Profile, Cloud Sync & Registration)
    let acct_card = surface_card()?;
    let acct_stack = mxc::StackPanel::new()?;
    acct_stack.SetSpacing(14.0)?;
    acct_stack
        .Children()?
        .Append(&section_title("General  •  Stremio Account")?)?;

    if let Some(email) = &state.credentials.email {
        let profile = state.credentials.profile.as_ref();
        let display_name = profile
            .map(|p| p.display_name().to_string())
            .unwrap_or_else(|| email.clone());
        let initials = profile.map(|p| p.initials()).unwrap_or_else(|| {
            email
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "S".to_string())
        });

        // Profile identity header: circular avatar + display name + email + Trakt/member badges
        let profile_row = mxc::StackPanel::new()?;
        profile_row.SetOrientation(mxc::Orientation::Horizontal)?;
        profile_row.SetSpacing(14.0)?;
        profile_row.SetVerticalAlignment(mux::VerticalAlignment::Center)?;

        let avatar_ring = mxc::Border::new()?;
        avatar_ring.SetWidth(54.0)?;
        avatar_ring.SetHeight(54.0)?;
        avatar_ring.SetCornerRadius(corner_radius(27.0))?;
        avatar_ring.SetBackground(&solid_brush(STREMIO_PURPLE)?)?;
        let avatar_loaded = profile
            .and_then(|p| p.avatar.as_deref())
            .map(str::trim)
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
            .and_then(|u| cached_bitmap(u, 112));
        if let Some(bitmap) = avatar_loaded {
            let av_img = mxc::Image::new()?;
            av_img.SetStretch(mxm::Stretch::UniformToFill)?;
            av_img.SetSource(&bitmap)?;
            avatar_ring.SetChild(&av_img)?;
        } else {
            let init_tb = styled_text(&initials, 19.0, TEXT_PRIMARY, Some(FONT_BOLD))?;
            init_tb.SetHorizontalAlignment(mux::HorizontalAlignment::Center)?;
            init_tb.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
            avatar_ring.SetChild(&init_tb)?;
        }
        profile_row.Children()?.Append(&avatar_ring)?;

        let id_col = mxc::StackPanel::new()?;
        id_col.SetSpacing(3.0)?;
        id_col.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
        id_col.Children()?.Append(&styled_text(
            &display_name,
            16.0,
            TEXT_PRIMARY,
            Some(FONT_SEMIBOLD),
        )?)?;

        let mut meta_parts = vec![email.clone()];
        if let Some(since) = profile.and_then(|p| p.member_since_date()) {
            meta_parts.push(format!("Member since {since}"));
        }
        id_col.Children()?.Append(&styled_text(
            &meta_parts.join("  •  "),
            12.0,
            TEXT_MUTED,
            None,
        )?)?;

        let badge_row = mxc::StackPanel::new()?;
        badge_row.SetOrientation(mxc::Orientation::Horizontal)?;
        badge_row.SetSpacing(8.0)?;
        badge_row.SetMargin(mux::Thickness {
            Left: 0.0,
            Top: 4.0,
            Right: 0.0,
            Bottom: 0.0,
        })?;
        badge_row.Children()?.Append(&account_badge(
            "Cloud Sync Active",
            0x34_22_B3_65,
            TEXT_PRIMARY,
        )?)?;
        if profile.map(|p| p.trakt_connected).unwrap_or(false) {
            badge_row.Children()?.Append(&account_badge(
                "Trakt Connected",
                STREMIO_PURPLE_SOFT,
                TEXT_PRIMARY,
            )?)?;
        }
        id_col.Children()?.Append(&badge_row)?;
        profile_row.Children()?.Append(&id_col)?;
        acct_stack.Children()?.Append(&profile_row)?;

        // 4-tile Account Stats bar (Addons, Library, Watched, Watch Time)
        let stats_grid = mxc::Grid::new()?;
        stats_grid.SetColumnSpacing(10.0)?;
        let scols = stats_grid.ColumnDefinitions()?;
        for _ in 0..4 {
            let cd = mxc::ColumnDefinition::new()?;
            cd.SetWidth(mux::GridLength {
                Value: 1.0,
                GridUnitType: mux::GridUnitType::Star,
            })?;
            scols.Append(&cd)?;
        }
        let watch_mins = state.total_watch_time_minutes();
        let watch_label = if watch_mins >= 60 {
            format!("{}h {}m", watch_mins / 60, watch_mins % 60)
        } else {
            format!("{watch_mins}m")
        };
        let stat_items = [
            (state.addons.len().to_string(), "Synced Addons"),
            (
                state.active_library_items().len().to_string(),
                "Library Items",
            ),
            (state.watched_count().to_string(), "Watched Titles"),
            (watch_label, "Watch Time"),
        ];
        for (idx, (value, label)) in stat_items.iter().enumerate() {
            let tile = mxc::Border::new()?;
            tile.SetBackground(&solid_brush(SURFACE_CARD_ELEVATED)?)?;
            tile.SetCornerRadius(corner_radius(8.0))?;
            tile.SetPadding(mux::Thickness {
                Left: 14.0,
                Top: 10.0,
                Right: 14.0,
                Bottom: 10.0,
            })?;
            let ts = mxc::StackPanel::new()?;
            ts.SetSpacing(2.0)?;
            ts.Children()?
                .Append(&styled_text(value, 18.0, TEXT_PRIMARY, Some(FONT_BOLD))?)?;
            ts.Children()?
                .Append(&styled_text(label, 11.0, TEXT_MUTED, None)?)?;
            tile.SetChild(&ts)?;
            mxc::Grid::SetColumn(&tile, idx as i32)?;
            stats_grid.Children()?.Append(&tile)?;
        }
        acct_stack.Children()?.Append(&stats_grid)?;

        let acct_actions = mxc::StackPanel::new()?;
        acct_actions.SetOrientation(mxc::Orientation::Horizontal)?;
        acct_actions.SetSpacing(10.0)?;

        let sync_btn = accent_button("Sync Account Now")?;
        let store_sync = Arc::clone(store);
        let sync_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            store_sync.dispatch(AppAction::SyncAccount);
            Ok(())
        });
        sync_btn.Click(&sync_handler)?;
        acct_actions.Children()?.Append(&sync_btn)?;

        let web_btn = mxc::Button::new()?;
        web_btn.SetContent(&text_content("Manage on stremio.com")?)?;
        web_btn.SetCornerRadius(corner_radius(6.0))?;
        let web_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            let _ = open_uri("https://www.stremio.com/acc-settings");
            Ok(())
        });
        web_btn.Click(&web_handler)?;
        acct_actions.Children()?.Append(&web_btn)?;

        let logout_btn = mxc::Button::new()?;
        logout_btn.SetContent(&text_content("Sign out")?)?;
        logout_btn.SetCornerRadius(corner_radius(6.0))?;
        let store_out = Arc::clone(store);
        let logout_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            store_out.dispatch(AppAction::Logout);
            Ok(())
        });
        logout_btn.Click(&logout_handler)?;
        acct_actions.Children()?.Append(&logout_btn)?;

        acct_stack.Children()?.Append(&acct_actions)?;
    } else {
        acct_stack.Children()?.Append(&muted_text(
            "Sign in or create a free Stremio account to sync your installed addons, Library, watched status, and playback resume points across all devices.",
        )?)?;

        let email_box = mxc::TextBox::new()?;
        email_box.SetHeader(&text_content("Email")?)?;
        email_box.SetPlaceholderText(&h("you@example.com"))?;
        acct_stack.Children()?.Append(&email_box)?;

        let pass_box = mxc::PasswordBox::new()?;
        pass_box.SetHeader(&text_content("Password")?)?;
        acct_stack.Children()?.Append(&pass_box)?;

        let auth_row = mxc::StackPanel::new()?;
        auth_row.SetOrientation(mxc::Orientation::Horizontal)?;
        auth_row.SetSpacing(10.0)?;

        let login_btn = accent_button("Sign in")?;
        let store_login = Arc::clone(store);
        let email_box_ref = email_box.clone();
        let pass_box_ref = pass_box.clone();
        let login_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            let email = email_box_ref.Text()?.to_string();
            let password = pass_box_ref.Password()?.to_string();
            if !email.is_empty() && !password.is_empty() {
                store_login.dispatch(AppAction::Login { email, password });
            }
            Ok(())
        });
        login_btn.Click(&login_handler)?;
        auth_row.Children()?.Append(&login_btn)?;

        let register_btn = mxc::Button::new()?;
        register_btn.SetContent(&text_content("Create Account")?)?;
        register_btn.SetCornerRadius(corner_radius(6.0))?;
        register_btn.SetPadding(mux::Thickness {
            Left: 16.0,
            Top: 8.0,
            Right: 16.0,
            Bottom: 8.0,
        })?;
        let store_reg = Arc::clone(store);
        let email_reg = email_box.clone();
        let pass_reg = pass_box.clone();
        let reg_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            let email = email_reg.Text()?.to_string();
            let password = pass_reg.Password()?.to_string();
            if !email.is_empty() && !password.is_empty() {
                store_reg.dispatch(AppAction::Register { email, password });
            }
            Ok(())
        });
        register_btn.Click(&reg_handler)?;
        auth_row.Children()?.Append(&register_btn)?;

        acct_stack.Children()?.Append(&auth_row)?;
    }
    acct_card.SetChild(&acct_stack)?;
    panel.Children()?.Append(&acct_card)?;

    // 2. Windows 11 Media Codecs (HEVC, Dolby Digital AC-3/E-AC-3, AV1 + MS Store install links)
    panel.Children()?.Append(&build_settings_codecs_card()?)?;

    // 3. Interface (Windows 11 Native Mica)
    let mica_card = surface_card()?;
    let mica_stack = mxc::StackPanel::new()?;
    mica_stack.SetSpacing(10.0)?;
    mica_stack
        .Children()?
        .Append(&section_title("Interface  •  Windows 11 Native Mica")?)?;
    mica_stack.Children()?.Append(&muted_text(&format!(
        "Active backdrop: {backdrop_label}  •  StremioRS WinUI 3"
    ))?)?;

    let mica_row = mxc::StackPanel::new()?;
    mica_row.SetOrientation(mxc::Orientation::Horizontal)?;
    mica_row.SetSpacing(8.0)?;

    for (style, label, is_alt) in [
        (MicaStyle::Base, "Mica Base", false),
        (MicaStyle::BaseAlt, "Mica Alt", true),
    ] {
        let btn = filter_chip(label, backdrop_style == style)?;
        let store_pref = Arc::clone(store);
        let handler = mux::RoutedEventHandler::new(move |_s, _a| {
            UI.with(|ui| {
                if let Some(handles) = ui.borrow_mut().as_mut() {
                    if let Some(backdrop) = handles.backdrop.as_mut() {
                        let _ = backdrop.set_style(style, &handles.window);
                    }
                }
            });
            store_pref.dispatch(AppAction::UpdatePreferences {
                mica_alt: Some(is_alt),
                theme: None,
                streaming_server_url: None,
                window_size: None,
            });
            Ok(())
        });
        btn.Click(&handler)?;
        mica_row.Children()?.Append(&btn)?;
    }
    mica_stack.Children()?.Append(&mica_row)?;

    // Theme: follow Windows or force light/dark. Accent color always follows Windows.
    let theme_label = mxc::StackPanel::new()?;
    theme_label.SetOrientation(mxc::Orientation::Horizontal)?;
    theme_label.SetSpacing(8.0)?;
    theme_label.Children()?.Append(&styled_text(
        "Theme",
        13.0,
        TEXT_SECONDARY,
        Some(FONT_SEMIBOLD),
    )?)?;
    mica_stack.Children()?.Append(&theme_label)?;

    let theme_row = mxc::StackPanel::new()?;
    theme_row.SetOrientation(mxc::Orientation::Horizontal)?;
    theme_row.SetSpacing(8.0)?;
    let current_theme = state.preferences.theme;
    for (pref, label) in [
        (ThemePreference::System, "System"),
        (ThemePreference::Light, "Light"),
        (ThemePreference::Dark, "Dark"),
    ] {
        let btn = filter_chip(label, current_theme == pref)?;
        let store_theme = Arc::clone(store);
        let handler = mux::RoutedEventHandler::new(move |_s, _a| {
            store_theme.dispatch(AppAction::UpdatePreferences {
                mica_alt: None,
                theme: Some(pref),
                streaming_server_url: None,
                window_size: None,
            });
            Ok(())
        });
        btn.Click(&handler)?;
        theme_row.Children()?.Append(&btn)?;
    }
    mica_stack.Children()?.Append(&theme_row)?;
    mica_stack.Children()?.Append(&muted_text(
        "System follows the Windows light/dark mode. Accent color always matches your Windows accent.",
    )?)?;

    mica_card.SetChild(&mica_stack)?;
    panel.Children()?.Append(&mica_card)?;

    // 3. Player & Streaming Server
    let player_card = surface_card()?;
    let player_stack = mxc::StackPanel::new()?;
    player_stack.SetSpacing(10.0)?;
    player_stack
        .Children()?
        .Append(&section_title("Player  •  Playback & Streaming Server")?)?;
    player_stack.Children()?.Append(&muted_text(
        "Hardware-accelerated Windows 11 playback with native media controls. Optionally set a local Stremio streaming server URL to play torrent streams inline.",
    )?)?;

    let server_box = mxc::TextBox::new()?;
    server_box.SetHeader(&text_content("Streaming server URL")?)?;
    server_box.SetPlaceholderText(&h("http://127.0.0.1:11470"))?;
    server_box.SetText(&h(&state.preferences.streaming_server_url))?;
    player_stack.Children()?.Append(&server_box)?;

    let save_server_btn = accent_button("Save Streaming Server")?;
    let store_srv = Arc::clone(store);
    let server_box_ref = server_box.clone();
    let srv_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        let url = server_box_ref.Text()?.to_string();
        store_srv.dispatch(AppAction::UpdatePreferences {
            mica_alt: None,
            theme: None,
            streaming_server_url: Some(url),
            window_size: None,
        });
        Ok(())
    });
    save_server_btn.Click(&srv_handler)?;
    player_stack.Children()?.Append(&save_server_btn)?;
    player_card.SetChild(&player_stack)?;
    panel.Children()?.Append(&player_card)?;

    scroll.SetContent(&panel)?;
    Ok(scroll.cast()?)
}

fn build_library_card(item: &LibraryItem, store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let subtitle = match item.progress_fraction() {
        Some(pct) => format!("{}  •  {}%", item.r#type, (pct * 100.0).round() as u32),
        None => item.r#type.clone(),
    };
    let catalog_item = CatalogItem {
        id: item.id.clone(),
        r#type: Some(item.r#type.clone()),
        name: if item.name.is_empty() {
            item.id.clone()
        } else {
            item.name.clone()
        },
        poster: item.poster.clone(),
        poster_shape: item.poster_shape.clone(),
        background: None,
        logo: None,
        description: None,
        release_info: Some(subtitle),
        imdb_rating: None,
        genres: Vec::new(),
    };
    build_poster_card(&catalog_item, &item.r#type, false, store, None)
}

#[derive(Clone, Copy)]
enum PosterClickMode {
    Preview,
}

fn build_poster_card(
    item: &CatalogItem,
    fallback_type: &str,
    selected: bool,
    store: &Arc<AppStore>,
    click_mode: Option<PosterClickMode>,
) -> Result<mux::UIElement> {
    let btn = mxc::Button::new()?;
    btn.SetVerticalAlignment(mux::VerticalAlignment::Top)?;
    btn.SetPadding(mux::Thickness {
        Left: 6.0,
        Top: 6.0,
        Right: 6.0,
        Bottom: 8.0,
    })?;
    btn.SetBackground(&solid_brush(if selected {
        SURFACE_CARD_ACTIVE
    } else {
        SURFACE_TRANSPARENT
    })?)?;
    btn.SetBorderBrush(&solid_brush(if selected {
        BORDER_ACCENT
    } else {
        SURFACE_TRANSPARENT
    })?)?;
    btn.SetBorderThickness(mux::Thickness {
        Left: if selected { 1.0 } else { 0.0 },
        Top: if selected { 1.0 } else { 0.0 },
        Right: if selected { 1.0 } else { 0.0 },
        Bottom: if selected { 1.0 } else { 0.0 },
    })?;
    btn.SetCornerRadius(corner_radius(10.0))?;

    let card = mxc::StackPanel::new()?;
    card.SetWidth(154.0)?;
    card.SetSpacing(6.0)?;

    let image_border = mxc::Border::new()?;
    image_border.SetWidth(154.0)?;
    image_border.SetHeight(228.0)?;
    image_border.SetCornerRadius(corner_radius(7.0))?;
    image_border.SetBackground(&solid_brush(SURFACE_POSTER_FALLBACK)?)?;

    let img = mxc::Image::new()?;
    img.SetStretch(mxm::Stretch::UniformToFill)?;
    if let Some(poster) = &item.poster {
        if let Some(bitmap) = cached_bitmap(poster, 200) {
            img.SetSource(&bitmap)?;
        }
    }
    image_border.SetChild(&img)?;
    card.Children()?.Append(&image_border)?;

    let name = styled_text(&item.name, 13.0, TEXT_PRIMARY, Some(FONT_SEMIBOLD))?;
    name.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
    name.SetMaxLines(2)?;
    name.SetHeight(36.0)?;
    name.SetTextTrimming(mux::TextTrimming::CharacterEllipsis)?;
    card.Children()?.Append(&name)?;

    let meta_text = match (
        non_empty(item.release_info.as_deref()),
        non_empty(item.imdb_rating.as_deref()),
    ) {
        (Some(y), Some(r)) => format!("{y}  •  ★ {r}"),
        (Some(y), None) => y.to_string(),
        (None, Some(r)) => format!("★ {r}"),
        _ => String::new(),
    };
    let meta_line = styled_text(&meta_text, 11.0, TEXT_MUTED, None)?;
    meta_line.SetHeight(16.0)?;
    card.Children()?.Append(&meta_line)?;

    btn.SetContent(&card)?;

    let store = Arc::clone(store);
    let item_clone = item.clone();
    let fallback = fallback_type.to_string();
    let handler = mux::RoutedEventHandler::new(move |_sender, _args| {
        match click_mode {
            Some(PosterClickMode::Preview) => {
                let mut preview = item_clone.clone();
                if preview.r#type.is_none() {
                    preview.r#type = Some(fallback.clone());
                }
                store.dispatch(AppAction::SelectDiscoverPreview { item: preview });
            }
            None => {
                let item_type = item_clone
                    .r#type
                    .clone()
                    .unwrap_or_else(|| fallback.clone());
                store.dispatch(AppAction::OpenDetail {
                    r#type: item_type,
                    id: item_clone.id.clone(),
                });
            }
        }
        Ok(())
    });
    btn.Click(&handler)?;

    Ok(btn.cast()?)
}

fn text_content(text: &str) -> Result<IInspectable> {
    Ok(IInspectable::try_from(text)?)
}

fn styled_text(
    text: &str,
    size: f64,
    color: u32,
    weight: Option<FontWeight>,
) -> Result<mxc::TextBlock> {
    let tb = mxc::TextBlock::new()?;
    tb.SetText(&h(text))?;
    tb.SetFontSize(size)?;
    tb.SetForeground(&solid_brush(color)?)?;
    if let Ok(family) = mxm::FontFamily::CreateInstanceWithName(&h(FONT_FAMILY_WIN11)) {
        let _ = tb.SetFontFamily(&family);
    }
    if let Some(w) = weight {
        tb.SetFontWeight(w)?;
    }
    Ok(tb)
}

fn page_title(text: &str) -> Result<mxc::TextBlock> {
    styled_text(text, 26.0, TEXT_PRIMARY, Some(FONT_BOLD))
}

fn section_title(text: &str) -> Result<mxc::TextBlock> {
    styled_text(text, 18.0, TEXT_PRIMARY, Some(FONT_SEMIBOLD))
}

fn muted_text(text: &str) -> Result<mxc::TextBlock> {
    let tb = styled_text(text, 14.0, TEXT_SECONDARY, None)?;
    tb.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
    Ok(tb)
}

fn account_badge(label: &str, bg: u32, fg: u32) -> Result<mxc::Border> {
    let badge = mxc::Border::new()?;
    badge.SetBackground(&solid_brush(bg)?)?;
    badge.SetCornerRadius(corner_radius(10.0))?;
    badge.SetPadding(mux::Thickness {
        Left: 10.0,
        Top: 3.0,
        Right: 10.0,
        Bottom: 3.0,
    })?;
    badge.SetChild(&styled_text(label, 11.0, fg, Some(FONT_SEMIBOLD))?)?;
    Ok(badge)
}

fn surface_card() -> Result<mxc::Border> {
    let card = mxc::Border::new()?;
    card.SetBackground(&solid_brush(SURFACE_CARD)?)?;
    card.SetBorderBrush(&solid_brush(BORDER_SUBTLE)?)?;
    card.SetBorderThickness(mux::Thickness {
        Left: 1.0,
        Top: 1.0,
        Right: 1.0,
        Bottom: 1.0,
    })?;
    card.SetCornerRadius(corner_radius(10.0))?;
    card.SetPadding(mux::Thickness {
        Left: 18.0,
        Top: 16.0,
        Right: 18.0,
        Bottom: 16.0,
    })?;
    Ok(card)
}

fn accent_button(label: &str) -> Result<mxc::Button> {
    let btn = mxc::Button::new()?;
    btn.SetContent(&text_content(label)?)?;
    btn.SetCornerRadius(corner_radius(6.0))?;
    btn.SetPadding(mux::Thickness {
        Left: 18.0,
        Top: 8.0,
        Right: 18.0,
        Bottom: 8.0,
    })?;
    btn.SetBackground(&solid_brush(STREMIO_PURPLE)?)?;
    btn.SetForeground(&solid_brush(TEXT_ON_ACCENT)?)?;
    btn.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    Ok(btn)
}

fn filter_chip(label: &str, active: bool) -> Result<mxc::Button> {
    let btn = mxc::Button::new()?;
    btn.SetContent(&text_content(label)?)?;
    btn.SetCornerRadius(corner_radius(6.0))?;
    btn.SetPadding(mux::Thickness {
        Left: 14.0,
        Top: 6.0,
        Right: 14.0,
        Bottom: 6.0,
    })?;
    btn.SetBackground(&solid_brush(if active {
        STREMIO_PURPLE_SOFT
    } else {
        SURFACE_CARD
    })?)?;
    btn.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    Ok(btn)
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn single_line(value: &str) -> String {
    value
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn capitalize(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn corner_radius(radius: f64) -> mux::CornerRadius {
    mux::CornerRadius {
        TopLeft: radius,
        TopRight: radius,
        BottomRight: radius,
        BottomLeft: radius,
    }
}

fn solid_brush(color: u32) -> Result<mxm::SolidColorBrush> {
    let color = map_color(color);
    let a = ((color >> 24) & 0xFF) as u8;
    let r = ((color >> 16) & 0xFF) as u8;
    let g = ((color >> 8) & 0xFF) as u8;
    let b = (color & 0xFF) as u8;
    let brush = mxm::SolidColorBrush::new()?;
    brush.SetColor(windows::UI::Color {
        A: a,
        R: r,
        G: g,
        B: b,
    })?;
    Ok(brush)
}
