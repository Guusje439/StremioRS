use crate::mica::{
    configure_app_window, current_window_size, open_uri, toggle_fullscreen, BackdropController,
    MicaStyle,
};
use crate::player;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use stremio_core_rs::{AppAction, AppState, AppStore, CatalogItem, LibraryItem, Stream, View};
use windows::core::{implement, IInspectable, Interface, Result, HSTRING};
use windows::Foundation::TypedEventHandler;
use windows::UI::Text::FontWeight;
use windows::UI::Xaml::Interop::TypeName;
use windows_app::Microsoft::UI::Dispatching::{DispatcherQueue, DispatcherQueueHandler};
use windows_app::Microsoft::UI::Windowing::AppWindow;
use windows_app::Microsoft::UI::Xaml as mux;
use windows_app::Microsoft::UI::Xaml::Controls as mxc;
use windows_app::Microsoft::UI::Xaml::Controls::XamlControlsResources;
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

// Translucent Fluent surface layers tuned for native Windows 11 Mica / Mica Alt.
const SURFACE_TRANSPARENT: u32 = 0x00_00_00_00;
const SURFACE_CARD: u32 = 0x7A_1C_1E_27;
const SURFACE_CARD_ACTIVE: u32 = 0xA8_2A_2E_42;
const SURFACE_POSTER_FALLBACK: u32 = 0xCC_24_26_30;
const SURFACE_HERO_SCRIM: u32 = 0xB8_0B_0C_12;
const BORDER_SUBTLE: u32 = 0x26_FF_FF_FF;
const BORDER_ACCENT: u32 = 0xCC_7C_6A_FF;
const TEXT_PRIMARY: u32 = 0xFF_F5_F5_F7;
const TEXT_SECONDARY: u32 = 0xFF_B4_B7_C2;
const TEXT_MUTED: u32 = 0xFF_8D_91_9E;
const ACCENT_PILL: u32 = 0x44_7C_6A_FF;

#[implement(IApplicationOverrides, IXamlMetadataProvider)]
pub struct App {
    window: RefCell<Option<Window>>,
    provider: XamlControlsXamlMetaDataProvider,
    store: Arc<AppStore>,
}

struct UiHandles {
    window: Window,
    app_window: Option<AppWindow>,
    backdrop: Option<BackdropController>,
    content: mxc::Grid,
    loading_bar: mxc::ProgressBar,
    error_bar: mxc::InfoBar,
    status_text: mxc::TextBlock,
    search_box: mxc::AutoSuggestBox,
    nav: mxc::NavigationView,
    store: Arc<AppStore>,
    last_rendered_rev: u64,
    syncing_nav: bool,
}

thread_local! {
    static UI: RefCell<Option<UiHandles>> = RefCell::new(None);
    static IMAGE_CACHE: RefCell<HashMap<(String, i32), mxm::Imaging::BitmapImage>> = RefCell::new(HashMap::new());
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
            drag_bar,
            content,
            loading_bar,
            error_bar,
            status_text,
            search_box,
            nav,
            dispatcher_queue,
        ) = build_xaml(&window, backdrop.is_some(), &self.store)?;
        window.SetContent(&root)?;
        let _ = window.SetTitleBar(&drag_bar);

        let handles = UiHandles {
            window: window.clone(),
            app_window,
            backdrop,
            content,
            loading_bar,
            error_bar,
            status_text,
            search_box,
            nav,
            store: Arc::clone(&self.store),
            last_rendered_rev: 0,
            syncing_nav: false,
        };
        wire_nav(&handles)?;
        wire_search(&handles)?;
        UI.with(|ui| *ui.borrow_mut() = Some(handles));

        let store_close = Arc::clone(&self.store);
        let closed_handler =
            TypedEventHandler::<IInspectable, WindowEventArgs>::new(move |_sender, _args| {
                player::shutdown();
                UI.with(|ui| {
                    if let Some(handles) = ui.borrow_mut().as_mut() {
                        if let Some(app_win) = handles.app_window.as_ref() {
                            if let Some(size) = current_window_size(app_win) {
                                store_close.dispatch(AppAction::UpdatePreferences {
                                    mica_alt: None,
                                    streaming_server_url: None,
                                    window_size: Some(size),
                                });
                            }
                        }
                        if let Some(backdrop) = handles.backdrop.as_mut() {
                            backdrop.close();
                        }
                    }
                });
                Ok(())
            });
        let _ = window.Closed(&closed_handler);

        let store = Arc::clone(&self.store);
        let dq = dispatcher_queue.clone();
        store.subscribe(Box::new(move |state| {
            let state = state.clone();
            let _ = dq.TryEnqueue(&DispatcherQueueHandler::new(move || {
                let _ = render_state(state.clone());
                Ok(())
            }));
        }));
        render_state(initial_state)?;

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

fn build_xaml(
    window: &Window,
    has_mica: bool,
    store: &Arc<AppStore>,
) -> Result<(
    mxc::Grid,
    mxc::Grid,
    mxc::Grid,
    mxc::ProgressBar,
    mxc::InfoBar,
    mxc::TextBlock,
    mxc::AutoSuggestBox,
    mxc::NavigationView,
    DispatcherQueue,
)> {
    let root = mxc::Grid::new()?;
    root.SetRequestedTheme(mux::ElementTheme::Dark)?;
    let root_bg = if has_mica {
        SURFACE_TRANSPARENT
    } else {
        0xFF_0F_10_14
    };
    root.SetBackground(&solid_brush(root_bg)?)?;

    let row_defs = root.RowDefinitions()?;
    let title_row = mxc::RowDefinition::new()?;
    title_row.SetHeight(mux::GridLength {
        Value: 48.0,
        GridUnitType: mux::GridUnitType::Pixel,
    })?;
    let body_row = mxc::RowDefinition::new()?;
    body_row.SetHeight(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    row_defs.Append(&title_row)?;
    row_defs.Append(&body_row)?;

    // Native tall Windows 11 Mica drag title bar
    let title_bar = mxc::Grid::new()?;
    title_bar.SetBackground(&solid_brush(SURFACE_TRANSPARENT)?)?;
    mxc::Grid::SetRow(&title_bar, 0)?;

    let title_cols = title_bar.ColumnDefinitions()?;
    for (val, unit) in [
        (230.0, mux::GridUnitType::Pixel),
        (1.0, mux::GridUnitType::Star),
        (160.0, mux::GridUnitType::Pixel),
    ] {
        let cd = mxc::ColumnDefinition::new()?;
        cd.SetWidth(mux::GridLength {
            Value: val,
            GridUnitType: unit,
        })?;
        title_cols.Append(&cd)?;
    }

    let brand_row = mxc::StackPanel::new()?;
    brand_row.SetOrientation(mxc::Orientation::Horizontal)?;
    brand_row.SetSpacing(10.0)?;
    brand_row.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    brand_row.SetMargin(mux::Thickness {
        Left: 18.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;

    let brand_dot = mxc::Border::new()?;
    brand_dot.SetWidth(10.0)?;
    brand_dot.SetHeight(10.0)?;
    brand_dot.SetCornerRadius(corner_radius(5.0))?;
    brand_dot.SetBackground(&solid_brush(BORDER_ACCENT)?)?;
    brand_dot.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    brand_row.Children()?.Append(&brand_dot)?;

    let title = styled_text("StremioRS", 14.0, TEXT_PRIMARY, Some(FONT_SEMIBOLD))?;
    title.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    brand_row.Children()?.Append(&title)?;

    mxc::Grid::SetColumn(&brand_row, 0)?;
    title_bar.Children()?.Append(&brand_row)?;

    let status_text = styled_text("Starting StremioRS...", 12.0, TEXT_MUTED, None)?;
    status_text.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    status_text.SetMargin(mux::Thickness {
        Left: 8.0,
        Top: 0.0,
        Right: 12.0,
        Bottom: 0.0,
    })?;
    mxc::Grid::SetColumn(&status_text, 1)?;
    title_bar.Children()?.Append(&status_text)?;

    root.Children()?.Append(&title_bar)?;

    // Native Windows 11 NavigationView wrapping content directly (responsive Auto pane + Back button + Search)
    let nav = mxc::NavigationView::new()?;
    mxc::Grid::SetRow(&nav, 1)?;
    nav.SetIsBackButtonVisible(mxc::NavigationViewBackButtonVisible::Visible)?;
    nav.SetIsBackEnabled(false)?;
    nav.SetIsSettingsVisible(true)?;
    nav.SetPaneDisplayMode(mxc::NavigationViewPaneDisplayMode::Auto)?;
    nav.SetIsPaneToggleButtonVisible(true)?;
    nav.SetOpenPaneLength(230.0)?;
    nav.SetBackground(&solid_brush(SURFACE_TRANSPARENT)?)?;

    let search_box = mxc::AutoSuggestBox::new()?;
    search_box.SetPlaceholderText(&h("Search StremioRS..."))?;
    search_box.SetQueryIcon(&mxc::SymbolIcon::CreateInstanceWithSymbol(
        mxc::Symbol::Find,
    )?)?;
    nav.SetAutoSuggestBox(&search_box)?;

    let menu = nav.MenuItems()?;
    menu.Append(&nav_item("Board", mxc::Symbol::Home, "board")?)?;
    menu.Append(&nav_item("Discover", mxc::Symbol::ViewAll, "discover")?)?;
    menu.Append(&nav_item("Library", mxc::Symbol::Library, "library")?)?;
    menu.Append(&nav_item("Search", mxc::Symbol::Find, "search")?)?;
    if let Some(first) = menu
        .GetAt(0)
        .ok()
        .and_then(|o| o.cast::<mxc::NavigationViewItem>().ok())
    {
        nav.SetSelectedItem(&first)?;
    }

    // Content shell hosted inside NavigationView::Content with persistent ProgressBar & InfoBar overlays
    let content_shell = mxc::Grid::new()?;
    let shell_rows = content_shell.RowDefinitions()?;
    let bar_row = mxc::RowDefinition::new()?;
    bar_row.SetHeight(mux::GridLength {
        Value: 4.0,
        GridUnitType: mux::GridUnitType::Pixel,
    })?;
    let page_row = mxc::RowDefinition::new()?;
    page_row.SetHeight(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    shell_rows.Append(&bar_row)?;
    shell_rows.Append(&page_row)?;

    let loading_bar = mxc::ProgressBar::new()?;
    loading_bar.SetIsIndeterminate(true)?;
    loading_bar.SetVisibility(mux::Visibility::Collapsed)?;
    mxc::Grid::SetRow(&loading_bar, 0)?;
    content_shell.Children()?.Append(&loading_bar)?;

    let content = mxc::Grid::new()?;
    content.SetPadding(mux::Thickness {
        Left: 24.0,
        Top: 14.0,
        Right: 24.0,
        Bottom: 20.0,
    })?;
    mxc::Grid::SetRow(&content, 1)?;
    content_shell.Children()?.Append(&content)?;

    let error_bar = mxc::InfoBar::new()?;
    error_bar.SetIsOpen(false)?;
    error_bar.SetSeverity(mxc::InfoBarSeverity::Error)?;
    error_bar.SetTitle(&h("StremioRS"))?;
    error_bar.SetVerticalAlignment(mux::VerticalAlignment::Top)?;
    error_bar.SetMargin(mux::Thickness {
        Left: 24.0,
        Top: 8.0,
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
    content_shell.Children()?.Append(&error_bar)?;

    nav.SetContent(&content_shell)?;
    root.Children()?.Append(&nav)?;

    let dispatcher_queue = window.DispatcherQueue()?;
    Ok((
        root,
        title_bar,
        content,
        loading_bar,
        error_bar,
        status_text,
        search_box,
        nav,
        dispatcher_queue,
    ))
}

fn text_content(text: &str) -> Result<IInspectable> {
    Ok(IInspectable::try_from(text)?)
}

fn nav_item(label: &str, symbol: mxc::Symbol, tag: &str) -> Result<mxc::NavigationViewItem> {
    let item = mxc::NavigationViewItem::new()?;
    item.SetContent(&text_content(label)?)?;
    item.SetIcon(&mxc::SymbolIcon::CreateInstanceWithSymbol(symbol)?)?;
    item.SetName(&h(tag))?;
    Ok(item)
}

fn wire_nav(handles: &UiHandles) -> Result<()> {
    let store = Arc::clone(&handles.store);
    let handler = TypedEventHandler::<
        mxc::NavigationView,
        mxc::NavigationViewSelectionChangedEventArgs,
    >::new(move |_sender, args| {
        let is_syncing = UI.with(|ui| ui.borrow().as_ref().map(|h| h.syncing_nav).unwrap_or(false));
        if is_syncing {
            return Ok(());
        }
        if let Some(args) = args {
            if args.IsSettingsSelected()? {
                store.dispatch(AppAction::SetView(View::Settings));
                return Ok(());
            }
            if let Some(item) = args.SelectedItem()?.cast::<mxc::NavigationViewItem>().ok() {
                let tag = item.Name()?.to_string();
                match tag.as_str() {
                    "board" => {
                        let snapshot = store.snapshot();
                        if snapshot.catalogs.is_empty() {
                            store.dispatch(AppAction::LoadBoard);
                        } else {
                            store.dispatch(AppAction::SetView(View::Board));
                        }
                    }
                    "discover" => {
                        let snapshot = store.snapshot();
                        if snapshot.discover_catalogs.is_empty() {
                            store.dispatch(AppAction::LoadDiscover {
                                media_type: snapshot.discover_type,
                                genre: snapshot.discover_genre,
                            });
                        } else {
                            store.dispatch(AppAction::SetView(View::Discover));
                        }
                    }
                    "library" => store.dispatch(AppAction::LoadLibrary),
                    "search" => store.dispatch(AppAction::SetView(View::Search)),
                    _ => store.dispatch(AppAction::SetView(View::Board)),
                }
            }
        }
        Ok(())
    });
    handles.nav.SelectionChanged(&handler)?;

    let store_back = Arc::clone(&handles.store);
    let back_handler = TypedEventHandler::<
        mxc::NavigationView,
        mxc::NavigationViewBackRequestedEventArgs,
    >::new(move |_sender, _args| {
        store_back.dispatch(AppAction::GoBack);
        Ok(())
    });
    handles.nav.BackRequested(&back_handler)?;
    Ok(())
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

fn sync_nav_selection(handles: &mut UiHandles, view: View) {
    let target_index = match view {
        View::Board => Some(0u32),
        View::Discover => Some(1u32),
        View::Library => Some(2u32),
        View::Search => Some(3u32),
        View::Detail | View::Settings => None,
    };
    handles.syncing_nav = true;
    if let Some(idx) = target_index {
        if let Ok(menu) = handles.nav.MenuItems() {
            if let Ok(item) = menu.GetAt(idx) {
                let _ = handles.nav.SetSelectedItem(&item);
            }
        }
    }
    handles.syncing_nav = false;
}

fn render_state(state: AppState) -> Result<()> {
    UI.with(|ui| {
        let mut guard = ui.borrow_mut();
        let Some(handles) = guard.as_mut() else {
            return Ok(());
        };

        // Always update lightweight chrome in place without rebuilding the page visual tree.
        handles.status_text.SetText(&h(&state.status))?;
        let _ = handles.loading_bar.SetVisibility(if state.loading {
            mux::Visibility::Visible
        } else {
            mux::Visibility::Collapsed
        });
        let _ = handles.nav.SetIsBackEnabled(state.can_go_back());

        if let Some(err) = &state.error {
            let _ = handles.error_bar.SetMessage(&h(err));
            let _ = handles.error_bar.SetIsOpen(true);
        } else {
            let _ = handles.error_bar.SetIsOpen(false);
        }

        // Skip expensive visual tree rebuild when only status/loading/error changed.
        if handles.last_rendered_rev == state.content_rev {
            return Ok(());
        }
        handles.last_rendered_rev = state.content_rev;

        if state.active_view != View::Detail {
            player::shutdown();
        }
        sync_nav_selection(handles, state.active_view);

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

        match state.active_view {
            View::Board => {
                let page = build_board_page(&state, &handles.store)?;
                children.Append(&page)?;
            }
            View::Discover => {
                let page = build_discover_page(&state, &handles.store)?;
                children.Append(&page)?;
            }
            View::Search => {
                let page = build_search_page(&state, &handles.store)?;
                children.Append(&page)?;
            }
            View::Detail => {
                let page = build_detail_page(&state, &handles.store)?;
                children.Append(&page)?;
            }
            View::Library => {
                let page = build_library_page(&state, &handles.store)?;
                children.Append(&page)?;
            }
            View::Settings => {
                let page =
                    build_settings_page(&state, &handles.store, backdrop_label, backdrop_style)?;
                children.Append(&page)?;
            }
        }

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
    stack.SetSpacing(20.0)?;

    let header_row = mxc::StackPanel::new()?;
    header_row.SetOrientation(mxc::Orientation::Horizontal)?;
    header_row.SetSpacing(14.0)?;
    header_row.Children()?.Append(&page_title("Board")?)?;

    let refresh_btn = mxc::Button::new()?;
    refresh_btn.SetContent(&text_content("Refresh")?)?;
    refresh_btn.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    let store_refresh = Arc::clone(store);
    let refresh_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        store_refresh.dispatch(AppAction::RefreshBoard);
        Ok(())
    });
    refresh_btn.Click(&refresh_handler)?;
    header_row.Children()?.Append(&refresh_btn)?;

    stack.Children()?.Append(&header_row)?;

    let active_library = state.active_library_items();
    if !active_library.is_empty() {
        let lib_section = build_library_strip(&active_library, store)?;
        stack.Children()?.Append(&lib_section)?;
    }

    if state.loading && state.catalogs.is_empty() {
        let ring = mxc::ProgressRing::new()?;
        ring.SetIsActive(true)?;
        ring.SetWidth(42.0)?;
        ring.SetHeight(42.0)?;
        stack.Children()?.Append(&ring)?;
    }

    for catalog in &state.catalogs {
        let section = build_catalog_section(catalog, store)?;
        stack.Children()?.Append(&section)?;
    }

    if !state.loading && state.catalogs.is_empty() {
        stack.Children()?.Append(&muted_text(
            "No catalogs loaded yet. Check your internet connection or installed addons in Settings.",
        )?)?;
    }

    scroll.SetContent(&stack)?;
    Ok(scroll.cast()?)
}

fn build_discover_page(state: &AppState, store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let scroll = mxc::ScrollViewer::new()?;
    scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
    scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Disabled)?;

    let stack = mxc::StackPanel::new()?;
    stack.SetSpacing(16.0)?;
    stack.Children()?.Append(&page_title("Discover")?)?;

    let type_bar = mxc::StackPanel::new()?;
    type_bar.SetOrientation(mxc::Orientation::Horizontal)?;
    type_bar.SetSpacing(8.0)?;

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
                genre: None,
            });
            Ok(())
        });
        btn.Click(&handler)?;
        type_bar.Children()?.Append(&btn)?;
    }
    stack.Children()?.Append(&type_bar)?;

    let genres = state.available_discover_genres();
    if !genres.is_empty() {
        let genre_scroll = mxc::ScrollViewer::new()?;
        genre_scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
        genre_scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Disabled)?;

        let genre_row = mxc::StackPanel::new()?;
        genre_row.SetOrientation(mxc::Orientation::Horizontal)?;
        genre_row.SetSpacing(6.0)?;

        let all_btn = filter_chip("All", state.discover_genre.is_none())?;
        let store_all = Arc::clone(store);
        let current_type = state.discover_type.clone();
        let all_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            store_all.dispatch(AppAction::LoadDiscover {
                media_type: current_type.clone(),
                genre: None,
            });
            Ok(())
        });
        all_btn.Click(&all_handler)?;
        genre_row.Children()?.Append(&all_btn)?;

        for genre in genres.iter().take(16) {
            let is_selected = state.discover_genre.as_deref() == Some(genre.as_str());
            let chip = filter_chip(genre, is_selected)?;
            let store_g = Arc::clone(store);
            let current_type = state.discover_type.clone();
            let chosen_genre = genre.clone();
            let handler = mux::RoutedEventHandler::new(move |_s, _a| {
                store_g.dispatch(AppAction::LoadDiscover {
                    media_type: current_type.clone(),
                    genre: Some(chosen_genre.clone()),
                });
                Ok(())
            });
            chip.Click(&handler)?;
            genre_row.Children()?.Append(&chip)?;
        }

        genre_scroll.SetContent(&genre_row)?;
        stack.Children()?.Append(&genre_scroll)?;
    }

    if state.loading && state.discover_catalogs.is_empty() {
        let ring = mxc::ProgressRing::new()?;
        ring.SetIsActive(true)?;
        ring.SetWidth(42.0)?;
        ring.SetHeight(42.0)?;
        stack.Children()?.Append(&ring)?;
    }

    for catalog in &state.discover_catalogs {
        let section = build_catalog_section(catalog, store)?;
        stack.Children()?.Append(&section)?;
    }

    if !state.loading && state.discover_catalogs.is_empty() {
        stack
            .Children()?
            .Append(&muted_text("No titles match the current Discover filter.")?)?;
    }

    scroll.SetContent(&stack)?;
    Ok(scroll.cast()?)
}

fn build_search_page(state: &AppState, store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let scroll = mxc::ScrollViewer::new()?;
    scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
    scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Disabled)?;

    let stack = mxc::StackPanel::new()?;
    stack.SetSpacing(18.0)?;

    let title = if state.search_query.is_empty() {
        "Search".to_string()
    } else {
        format!("Results for \"{}\"", state.search_query)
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
        let section = build_catalog_section(catalog, store)?;
        stack.Children()?.Append(&section)?;
    }

    if !state.loading && state.search_catalogs.is_empty() {
        let msg = if state.search_query.is_empty() {
            "Use the search box in the navigation pane to search across all installed StremioRS addons."
        } else {
            "No results found. Try a different title or install additional catalog addons."
        };
        stack.Children()?.Append(&muted_text(msg)?)?;
    }

    scroll.SetContent(&stack)?;
    Ok(scroll.cast()?)
}

fn build_library_page(state: &AppState, store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let scroll = mxc::ScrollViewer::new()?;
    scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
    scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Disabled)?;

    let stack = mxc::StackPanel::new()?;
    stack.SetSpacing(16.0)?;

    let header_row = mxc::StackPanel::new()?;
    header_row.SetOrientation(mxc::Orientation::Horizontal)?;
    header_row.SetSpacing(14.0)?;
    header_row.Children()?.Append(&page_title("Library")?)?;

    let sync_btn = mxc::Button::new()?;
    let sync_label = if state.credentials.auth_key.is_some() {
        "Sync with Stremio"
    } else {
        "Refresh local library"
    };
    sync_btn.SetContent(&text_content(sync_label)?)?;
    sync_btn.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    let store_sync = Arc::clone(store);
    let sync_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        store_sync.dispatch(AppAction::LoadLibrary);
        Ok(())
    });
    sync_btn.Click(&sync_handler)?;
    header_row.Children()?.Append(&sync_btn)?;
    stack.Children()?.Append(&header_row)?;

    let items = state.active_library_items();
    if items.is_empty() {
        let hint = if state.credentials.auth_key.is_some() {
            "Your Stremio library is empty. Open any movie or series and click \"Add to Library\"."
        } else {
            "No titles saved yet. Bookmark movies or series locally, or sign in under Settings to sync your Stremio account library."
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

fn build_library_strip(items: &[&LibraryItem], store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let panel = mxc::StackPanel::new()?;
    panel.SetSpacing(10.0)?;
    panel.Children()?.Append(&section_title("Your Library")?)?;

    let scroll = mxc::ScrollViewer::new()?;
    scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
    scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Disabled)?;

    let row = mxc::StackPanel::new()?;
    row.SetOrientation(mxc::Orientation::Horizontal)?;
    row.SetSpacing(12.0)?;

    for item in items.iter().take(15) {
        let card = build_library_card(item, store)?;
        row.Children()?.Append(&card)?;
    }

    scroll.SetContent(&row)?;
    panel.Children()?.Append(&scroll)?;
    Ok(panel.cast()?)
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
    build_poster_card(&catalog_item, &item.r#type, store)
}

fn build_catalog_section(
    catalog: &stremio_core_rs::Catalog,
    store: &Arc<AppStore>,
) -> Result<mux::UIElement> {
    let panel = mxc::StackPanel::new()?;
    panel.SetSpacing(10.0)?;

    let title = section_title(&format!(
        "{} — {}",
        catalog.addon_name, catalog.catalog_name
    ))?;
    panel.Children()?.Append(&title)?;

    let scroll = mxc::ScrollViewer::new()?;
    scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
    scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Disabled)?;

    let row = mxc::StackPanel::new()?;
    row.SetOrientation(mxc::Orientation::Horizontal)?;
    row.SetSpacing(12.0)?;

    for item in catalog.items.iter().take(20) {
        let card = build_poster_card(item, &catalog.r#type, store)?;
        row.Children()?.Append(&card)?;
    }

    scroll.SetContent(&row)?;
    panel.Children()?.Append(&scroll)?;
    Ok(panel.cast()?)
}

fn build_poster_card(
    item: &CatalogItem,
    fallback_type: &str,
    store: &Arc<AppStore>,
) -> Result<mux::UIElement> {
    let btn = mxc::Button::new()?;
    btn.SetPadding(mux::Thickness {
        Left: 6.0,
        Top: 6.0,
        Right: 6.0,
        Bottom: 8.0,
    })?;
    btn.SetBackground(&solid_brush(SURFACE_CARD)?)?;
    btn.SetBorderBrush(&solid_brush(BORDER_SUBTLE)?)?;
    btn.SetBorderThickness(mux::Thickness {
        Left: 1.0,
        Top: 1.0,
        Right: 1.0,
        Bottom: 1.0,
    })?;
    btn.SetCornerRadius(corner_radius(10.0))?;

    let card = mxc::StackPanel::new()?;
    card.SetWidth(150.0)?;
    card.SetSpacing(6.0)?;

    let image_border = mxc::Border::new()?;
    image_border.SetWidth(150.0)?;
    image_border.SetHeight(220.0)?;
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
    card.Children()?.Append(&name)?;

    let meta_text = match (&item.release_info, &item.imdb_rating) {
        (Some(y), Some(r)) => format!("{y}  •  ★ {r}"),
        (Some(y), None) => y.clone(),
        (None, Some(r)) => format!("★ {r}"),
        _ => String::new(),
    };
    let meta_line = styled_text(&meta_text, 11.0, TEXT_MUTED, None)?;
    card.Children()?.Append(&meta_line)?;

    btn.SetContent(&card)?;

    let store = Arc::clone(store);
    let id = item.id.clone();
    let item_type = item
        .r#type
        .clone()
        .unwrap_or_else(|| fallback_type.to_string());
    let handler = mux::RoutedEventHandler::new(move |_sender, _args| {
        store.dispatch(AppAction::OpenDetail {
            r#type: item_type.clone(),
            id: id.clone(),
        });
        Ok(())
    });
    btn.Click(&handler)?;

    Ok(btn.cast()?)
}

fn build_detail_page(state: &AppState, store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let scroll = mxc::ScrollViewer::new()?;
    scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
    let root = mxc::StackPanel::new()?;
    root.SetSpacing(18.0)?;

    let Some(meta) = &state.selected_meta else {
        root.Children()?.Append(&muted_text("No item selected.")?)?;
        scroll.SetContent(&root)?;
        return Ok(scroll.cast()?);
    };

    // Hero area
    let hero = mxc::Grid::new()?;
    hero.SetHeight(320.0)?;
    hero.SetCornerRadius(corner_radius(12.0))?;
    hero.SetBorderBrush(&solid_brush(BORDER_SUBTLE)?)?;
    hero.SetBorderThickness(mux::Thickness {
        Left: 1.0,
        Top: 1.0,
        Right: 1.0,
        Bottom: 1.0,
    })?;

    if let Some(bg) = meta.background.as_ref().or(meta.poster.as_ref()) {
        let bg_img = mxc::Image::new()?;
        bg_img.SetStretch(mxm::Stretch::UniformToFill)?;
        if let Some(bitmap) = cached_bitmap(bg, 960) {
            bg_img.SetSource(&bitmap)?;
        }
        hero.Children()?.Append(&bg_img)?;
    } else {
        hero.SetBackground(&solid_brush(SURFACE_CARD)?)?;
    }

    let overlay = mxc::Grid::new()?;
    overlay.SetBackground(&solid_brush(SURFACE_HERO_SCRIM)?)?;
    overlay.SetPadding(mux::Thickness {
        Left: 24.0,
        Top: 24.0,
        Right: 24.0,
        Bottom: 24.0,
    })?;
    let overlay_col = overlay.ColumnDefinitions()?;
    let c1 = mxc::ColumnDefinition::new()?;
    c1.SetWidth(mux::GridLength {
        Value: 184.0,
        GridUnitType: mux::GridUnitType::Pixel,
    })?;
    overlay_col.Append(&c1)?;
    let c2 = mxc::ColumnDefinition::new()?;
    c2.SetWidth(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    overlay_col.Append(&c2)?;

    let poster_border = mxc::Border::new()?;
    poster_border.SetWidth(164.0)?;
    poster_border.SetHeight(246.0)?;
    poster_border.SetCornerRadius(corner_radius(8.0))?;
    poster_border.SetBackground(&solid_brush(SURFACE_POSTER_FALLBACK)?)?;
    if let Some(poster) = &meta.poster {
        let pimg = mxc::Image::new()?;
        pimg.SetStretch(mxm::Stretch::UniformToFill)?;
        if let Some(bitmap) = cached_bitmap(poster, 240) {
            pimg.SetSource(&bitmap)?;
        }
        poster_border.SetChild(&pimg)?;
    }
    mxc::Grid::SetColumn(&poster_border, 0)?;
    overlay.Children()?.Append(&poster_border)?;

    let info = mxc::StackPanel::new()?;
    info.SetSpacing(8.0)?;
    info.SetVerticalAlignment(mux::VerticalAlignment::Bottom)?;
    mxc::Grid::SetColumn(&info, 1)?;

    let name = styled_text(&meta.name, 34.0, TEXT_PRIMARY, Some(FONT_BOLD))?;
    info.Children()?.Append(&name)?;

    let mut parts: Vec<String> = Vec::new();
    if let Some(y) = &meta.release_info {
        parts.push(y.clone());
    }
    if let Some(r) = &meta.imdb_rating {
        parts.push(format!("★ IMDb {r}"));
    }
    if let Some(rt) = &meta.runtime {
        parts.push(rt.clone());
    }
    if !meta.genres.is_empty() {
        parts.push(meta.genres.join(", "));
    }
    let facts = styled_text(&parts.join("  •  "), 14.0, TEXT_SECONDARY, None)?;
    info.Children()?.Append(&facts)?;

    let actions = mxc::StackPanel::new()?;
    actions.SetOrientation(mxc::Orientation::Horizontal)?;
    actions.SetSpacing(10.0)?;
    actions.SetMargin(mux::Thickness {
        Left: 0.0,
        Top: 10.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;

    let load_streams_btn = mxc::Button::new()?;
    load_streams_btn.SetContent(&text_content("Reload streams")?)?;
    let store_streams = Arc::clone(store);
    let meta_type = meta.r#type.clone().unwrap_or_else(|| "movie".to_string());
    let stream_target_id = state
        .selected_video_id
        .clone()
        .unwrap_or_else(|| meta.id.clone());
    let streams_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        store_streams.dispatch(AppAction::LoadStreams {
            r#type: meta_type.clone(),
            id: stream_target_id.clone(),
        });
        Ok(())
    });
    load_streams_btn.Click(&streams_handler)?;
    actions.Children()?.Append(&load_streams_btn)?;

    let in_library = state.is_in_library(&meta.id);
    let library_btn = mxc::Button::new()?;
    library_btn.SetContent(&text_content(if in_library {
        "Remove from Library"
    } else {
        "Add to Library"
    })?)?;
    let store_lib = Arc::clone(store);
    let meta_clone = meta.clone();
    let lib_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        store_lib.dispatch(AppAction::ToggleLibraryItem {
            meta: meta_clone.clone(),
        });
        Ok(())
    });
    library_btn.Click(&lib_handler)?;
    actions.Children()?.Append(&library_btn)?;

    info.Children()?.Append(&actions)?;
    overlay.Children()?.Append(&info)?;
    hero.Children()?.Append(&overlay)?;
    root.Children()?.Append(&hero)?;

    if let Some(desc) = &meta.description {
        let desc_tb = styled_text(desc, 15.0, TEXT_SECONDARY, None)?;
        desc_tb.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
        root.Children()?.Append(&desc_tb)?;
    }

    // Embedded native Windows 11 Media Foundation + GPU playback stage when a stream is selected
    if let Some(active) = &state.active_stream {
        root.Children()?
            .Append(&section_title("StremioRS Player")?)?;

        let server_url = state.preferences.streaming_server_url.as_str();
        let embedded_url = active.embedded_playback_url(Some(server_url));
        let launch_uri = active.launch_uri();

        let player_card = surface_card()?;
        let player_stack = mxc::StackPanel::new()?;
        player_stack.SetSpacing(10.0)?;

        let title_line = styled_text(
            &format!("{} — {}", meta.name, active.display_title()),
            15.0,
            TEXT_PRIMARY,
            Some(FONT_SEMIBOLD),
        )?;
        player_stack.Children()?.Append(&title_line)?;

        let playback_panel = mxc::SwapChainPanel::new()?;
        playback_panel.SetWidth(960.0)?;
        playback_panel.SetHeight(540.0)?;
        playback_panel.SetHorizontalAlignment(mux::HorizontalAlignment::Left)?;
        player_stack.Children()?.Append(&playback_panel)?;

        if let Some(ref play_url) = embedded_url {
            if let Err(err) = player::attach_and_play(
                &playback_panel,
                play_url,
                &meta.name,
                meta.poster.as_deref(),
            ) {
                tracing::warn!("Native Windows MediaPlayer fallback to DX12 surface: {err}");
                let _ = crate::dx12::attach(&playback_panel);
            }
        } else {
            let _ = crate::dx12::attach(&playback_panel);
        }

        // Native Windows 11 transport bar
        let controls = mxc::StackPanel::new()?;
        controls.SetOrientation(mxc::Orientation::Horizontal)?;
        controls.SetSpacing(8.0)?;

        if embedded_url.is_some() {
            let play_btn = mxc::Button::new()?;
            play_btn.SetContent(&text_content("Play / Pause")?)?;
            let play_handler = mux::RoutedEventHandler::new(move |_s, _a| {
                let _ = player::toggle_play_pause();
                Ok(())
            });
            play_btn.Click(&play_handler)?;
            controls.Children()?.Append(&play_btn)?;

            let back15 = mxc::Button::new()?;
            back15.SetContent(&text_content("-15s")?)?;
            let back15_handler = mux::RoutedEventHandler::new(move |_s, _a| {
                player::seek_relative(-15);
                Ok(())
            });
            back15.Click(&back15_handler)?;
            controls.Children()?.Append(&back15)?;

            let fwd15 = mxc::Button::new()?;
            fwd15.SetContent(&text_content("+15s")?)?;
            let fwd15_handler = mux::RoutedEventHandler::new(move |_s, _a| {
                player::seek_relative(15);
                Ok(())
            });
            fwd15.Click(&fwd15_handler)?;
            controls.Children()?.Append(&fwd15)?;

            let mute_btn = mxc::Button::new()?;
            mute_btn.SetContent(&text_content("Mute / Unmute")?)?;
            let mute_handler = mux::RoutedEventHandler::new(move |_s, _a| {
                let _ = player::toggle_mute();
                Ok(())
            });
            mute_btn.Click(&mute_handler)?;
            controls.Children()?.Append(&mute_btn)?;

            let fs_btn = mxc::Button::new()?;
            fs_btn.SetContent(&text_content("Fullscreen")?)?;
            let fs_handler = mux::RoutedEventHandler::new(move |_s, _a| {
                UI.with(|ui| {
                    if let Some(handles) = ui.borrow().as_ref() {
                        if let Some(app_win) = handles.app_window.as_ref() {
                            let _ = toggle_fullscreen(app_win);
                        }
                    }
                });
                Ok(())
            });
            fs_btn.Click(&fs_handler)?;
            controls.Children()?.Append(&fs_btn)?;

            let stop_btn = mxc::Button::new()?;
            stop_btn.SetContent(&text_content("Stop")?)?;
            let stop_handler = mux::RoutedEventHandler::new(move |_s, _a| {
                player::shutdown();
                Ok(())
            });
            stop_btn.Click(&stop_handler)?;
            controls.Children()?.Append(&stop_btn)?;
        }

        if let Some(uri) = launch_uri {
            let ext_btn = mxc::Button::new()?;
            ext_btn.SetContent(&text_content("Open in External Player")?)?;
            let uri_clone = uri.clone();
            let ext_handler = mux::RoutedEventHandler::new(move |_s, _a| {
                let _ = open_uri(&uri_clone);
                Ok(())
            });
            ext_btn.Click(&ext_handler)?;
            controls.Children()?.Append(&ext_btn)?;
        }

        player_stack.Children()?.Append(&controls)?;
        player_card.SetChild(&player_stack)?;
        root.Children()?.Append(&player_card)?;
    }

    // Series season & episode picker
    let seasons = meta.seasons();
    if !seasons.is_empty() {
        root.Children()?.Append(&section_title("Episodes")?)?;

        let season_scroll = mxc::ScrollViewer::new()?;
        season_scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
        season_scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Disabled)?;
        let season_row = mxc::StackPanel::new()?;
        season_row.SetOrientation(mxc::Orientation::Horizontal)?;
        season_row.SetSpacing(8.0)?;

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
        root.Children()?.Append(&season_scroll)?;

        let ep_list = mxc::StackPanel::new()?;
        ep_list.SetSpacing(6.0)?;
        let media_type = meta.r#type.clone().unwrap_or_else(|| "series".to_string());
        for ep in meta.episodes_for_season(active_season) {
            let is_selected = state.selected_video_id.as_deref() == Some(ep.id.as_str());
            let ep_btn = mxc::Button::new()?;
            ep_btn.SetHorizontalAlignment(mux::HorizontalAlignment::Stretch)?;
            ep_btn.SetHorizontalContentAlignment(mux::HorizontalAlignment::Left)?;
            ep_btn.SetPadding(mux::Thickness {
                Left: 14.0,
                Top: 10.0,
                Right: 14.0,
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

            let ep_stack = mxc::StackPanel::new()?;
            ep_stack.SetSpacing(3.0)?;
            let ep_heading = match (ep.episode, ep.title.as_deref()) {
                (Some(num), Some(t)) => format!("E{num}  •  {t}"),
                (Some(num), None) => format!("Episode {num}"),
                (None, Some(t)) => t.to_string(),
                (None, None) => ep.id.clone(),
            };
            let ep_title = styled_text(&ep_heading, 14.0, TEXT_PRIMARY, Some(FONT_SEMIBOLD))?;
            ep_stack.Children()?.Append(&ep_title)?;

            if let Some(overview) = &ep.overview {
                let ov = styled_text(overview, 12.0, TEXT_MUTED, None)?;
                ov.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
                ov.SetMaxLines(2)?;
                ep_stack.Children()?.Append(&ov)?;
            }

            ep_btn.SetContent(&ep_stack)?;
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
        root.Children()?.Append(&ep_list)?;
    }

    // Streams section
    root.Children()?.Append(&section_title("Streams")?)?;

    if state.selected_streams.is_empty() {
        let hint = if state.loading {
            "Querying installed addons concurrently for streams..."
        } else {
            "No streams available yet. Install a stream addon in Settings or click \"Reload streams\"."
        };
        root.Children()?.Append(&muted_text(hint)?)?;
    } else {
        let list = mxc::StackPanel::new()?;
        list.SetSpacing(8.0)?;
        let server_url = state.preferences.streaming_server_url.clone();
        for stream in state.selected_streams.iter().take(30) {
            let is_active = state.active_stream.as_ref() == Some(stream);
            let card = build_stream_button(stream, is_active, &server_url, store)?;
            list.Children()?.Append(&card)?;
        }
        root.Children()?.Append(&list)?;
    }

    scroll.SetContent(&root)?;
    Ok(scroll.cast()?)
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
    btn.SetCornerRadius(corner_radius(8.0))?;
    btn.SetPadding(mux::Thickness {
        Left: 14.0,
        Top: 10.0,
        Right: 14.0,
        Bottom: 10.0,
    })?;

    let sp = mxc::StackPanel::new()?;
    sp.SetSpacing(4.0)?;

    let can_embed = stream
        .embedded_playback_url(Some(streaming_server_url))
        .is_some();
    let badge = if stream.url.is_some() {
        "DIRECTX 12"
    } else if stream.info_hash.is_some() && can_embed {
        "SERVER / MAGNET"
    } else if stream.info_hash.is_some() {
        "MAGNET"
    } else if stream.yt_id.is_some() {
        "YOUTUBE"
    } else if stream.external_url.is_some() {
        "EXTERNAL"
    } else {
        "STREAM"
    };

    let name = styled_text(
        &format!("[{badge}]  {}", stream.display_title()),
        14.0,
        TEXT_PRIMARY,
        Some(FONT_SEMIBOLD),
    )?;
    sp.Children()?.Append(&name)?;

    let detail = styled_text(&stream.display_subtitle(), 12.0, TEXT_MUTED, None)?;
    detail.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
    sp.Children()?.Append(&detail)?;

    btn.SetContent(&sp)?;

    let store_clone = Arc::clone(store);
    let stream_clone = stream.clone();
    let server = streaming_server_url.to_string();
    let handler = mux::RoutedEventHandler::new(move |_s, _a| {
        if stream_clone.embedded_playback_url(Some(&server)).is_none() {
            if let Some(uri) = stream_clone.launch_uri() {
                let _ = open_uri(&uri);
            }
        }
        store_clone.dispatch(AppAction::SelectStream {
            stream: stream_clone.clone(),
        });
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
    panel.SetSpacing(16.0)?;
    panel.SetMaxWidth(760.0)?;
    panel.SetHorizontalAlignment(mux::HorizontalAlignment::Left)?;

    panel.Children()?.Append(&page_title("Settings")?)?;

    // Windows 11 Mica appearance card
    let mica_card = surface_card()?;
    let mica_stack = mxc::StackPanel::new()?;
    mica_stack.SetSpacing(10.0)?;
    mica_stack
        .Children()?
        .Append(&section_title("Windows 11 Appearance & Mica")?)?;
    mica_stack.Children()?.Append(&muted_text(&format!(
        "Active material: {backdrop_label}  •  StremioRS Native WinUI 3"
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
                streaming_server_url: None,
                window_size: None,
            });
            Ok(())
        });
        btn.Click(&handler)?;
        mica_row.Children()?.Append(&btn)?;
    }
    mica_stack.Children()?.Append(&mica_row)?;
    mica_card.SetChild(&mica_stack)?;
    panel.Children()?.Append(&mica_card)?;

    // Native playback / streaming server card
    let player_card = surface_card()?;
    let player_stack = mxc::StackPanel::new()?;
    player_stack.SetSpacing(10.0)?;
    player_stack
        .Children()?
        .Append(&section_title("Playback & Local Streaming Server")?)?;
    player_stack.Children()?.Append(&muted_text(
        "Direct HTTP/HTTPS streams render natively through DirectX 12 (SwapChainPanel + Windows Media Foundation) with Windows 11 media controls. Optionally point torrent infoHash streams to a local Stremio streaming server.",
    )?)?;

    let server_box = mxc::TextBox::new()?;
    server_box.SetHeader(&text_content("Streaming server URL")?)?;
    server_box.SetPlaceholderText(&h("http://127.0.0.1:11470"))?;
    server_box.SetText(&h(&state.preferences.streaming_server_url))?;
    player_stack.Children()?.Append(&server_box)?;

    let save_server_btn = mxc::Button::new()?;
    save_server_btn.SetContent(&text_content("Save streaming server")?)?;
    let store_srv = Arc::clone(store);
    let server_box_ref = server_box.clone();
    let srv_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        let url = server_box_ref.Text()?.to_string();
        store_srv.dispatch(AppAction::UpdatePreferences {
            mica_alt: None,
            streaming_server_url: Some(url),
            window_size: None,
        });
        Ok(())
    });
    save_server_btn.Click(&srv_handler)?;
    player_stack.Children()?.Append(&save_server_btn)?;
    player_card.SetChild(&player_stack)?;
    panel.Children()?.Append(&player_card)?;

    // Account card
    let acct_card = surface_card()?;
    let acct_stack = mxc::StackPanel::new()?;
    acct_stack.SetSpacing(10.0)?;
    acct_stack
        .Children()?
        .Append(&section_title("Stremio Account")?)?;

    if let Some(email) = &state.credentials.email {
        acct_stack
            .Children()?
            .Append(&muted_text(&format!("Signed in as {email}"))?)?;

        let acct_actions = mxc::StackPanel::new()?;
        acct_actions.SetOrientation(mxc::Orientation::Horizontal)?;
        acct_actions.SetSpacing(10.0)?;

        let sync_btn = mxc::Button::new()?;
        sync_btn.SetContent(&text_content("Sync Library")?)?;
        let store_sync = Arc::clone(store);
        let sync_handler = mux::RoutedEventHandler::new(move |_s, _a| {
            store_sync.dispatch(AppAction::LoadLibrary);
            Ok(())
        });
        sync_btn.Click(&sync_handler)?;
        acct_actions.Children()?.Append(&sync_btn)?;

        let logout_btn = mxc::Button::new()?;
        logout_btn.SetContent(&text_content("Sign out")?)?;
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
            "Not signed in. Browse publicly or sign in to sync your Stremio addons and library.",
        )?)?;

        let email_box = mxc::TextBox::new()?;
        email_box.SetHeader(&text_content("Email")?)?;
        email_box.SetPlaceholderText(&h("you@example.com"))?;
        acct_stack.Children()?.Append(&email_box)?;

        let pass_box = mxc::PasswordBox::new()?;
        pass_box.SetHeader(&text_content("Password")?)?;
        acct_stack.Children()?.Append(&pass_box)?;

        let login_btn = mxc::Button::new()?;
        login_btn.SetContent(&text_content("Sign in")?)?;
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
        acct_stack.Children()?.Append(&login_btn)?;
    }
    acct_card.SetChild(&acct_stack)?;
    panel.Children()?.Append(&acct_card)?;

    // Addons card
    let addon_card = surface_card()?;
    let addon_stack = mxc::StackPanel::new()?;
    addon_stack.SetSpacing(10.0)?;
    addon_stack.Children()?.Append(&section_title("Addons")?)?;
    addon_stack.Children()?.Append(&muted_text(
        "Install addons by manifest URL or open stremio:// links directly in StremioRS.",
    )?)?;

    let addon_box = mxc::TextBox::new()?;
    addon_box.SetHeader(&text_content("Addon manifest URL")?)?;
    addon_box.SetPlaceholderText(&h("https://.../manifest.json"))?;
    addon_stack.Children()?.Append(&addon_box)?;

    let add_btn = mxc::Button::new()?;
    add_btn.SetContent(&text_content("Install addon")?)?;
    let store_add = Arc::clone(store);
    let addon_box_ref = addon_box.clone();
    let add_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        let url = addon_box_ref.Text()?.to_string();
        if !url.trim().is_empty() {
            store_add.dispatch(AppAction::AddAddon { manifest_url: url });
        }
        Ok(())
    });
    add_btn.Click(&add_handler)?;
    addon_stack.Children()?.Append(&add_btn)?;

    let list_header = styled_text(
        &format!("Installed addons ({})", state.addons.len()),
        14.0,
        TEXT_SECONDARY,
        Some(FONT_SEMIBOLD),
    )?;
    addon_stack.Children()?.Append(&list_header)?;

    let can_remove = state.addons.len() > 1;
    for addon in &state.addons {
        let row = mxc::Grid::new()?;
        let cols = row.ColumnDefinitions()?;
        let info_col = mxc::ColumnDefinition::new()?;
        info_col.SetWidth(mux::GridLength {
            Value: 1.0,
            GridUnitType: mux::GridUnitType::Star,
        })?;
        let action_col = mxc::ColumnDefinition::new()?;
        action_col.SetWidth(mux::GridLength {
            Value: 100.0,
            GridUnitType: mux::GridUnitType::Pixel,
        })?;
        cols.Append(&info_col)?;
        cols.Append(&action_col)?;

        let meta_stack = mxc::StackPanel::new()?;
        meta_stack.SetSpacing(2.0)?;
        let name = styled_text(
            &format!("{}  (v{})", addon.manifest.name, addon.manifest.version),
            14.0,
            TEXT_PRIMARY,
            Some(FONT_SEMIBOLD),
        )?;
        meta_stack.Children()?.Append(&name)?;

        let url = styled_text(&addon.manifest_url, 12.0, TEXT_MUTED, None)?;
        meta_stack.Children()?.Append(&url)?;
        mxc::Grid::SetColumn(&meta_stack, 0)?;
        row.Children()?.Append(&meta_stack)?;

        if can_remove {
            let remove_btn = mxc::Button::new()?;
            remove_btn.SetContent(&text_content("Remove")?)?;
            remove_btn.SetHorizontalAlignment(mux::HorizontalAlignment::Right)?;
            remove_btn.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
            let store_rm = Arc::clone(store);
            let addon_id = addon.manifest.id.clone();
            let rm_handler = mux::RoutedEventHandler::new(move |_s, _a| {
                store_rm.dispatch(AppAction::RemoveAddon {
                    addon_id: addon_id.clone(),
                });
                Ok(())
            });
            remove_btn.Click(&rm_handler)?;
            mxc::Grid::SetColumn(&remove_btn, 1)?;
            row.Children()?.Append(&remove_btn)?;
        }

        addon_stack.Children()?.Append(&row)?;
    }

    addon_card.SetChild(&addon_stack)?;
    panel.Children()?.Append(&addon_card)?;

    scroll.SetContent(&panel)?;
    Ok(scroll.cast()?)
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
    styled_text(text, 28.0, TEXT_PRIMARY, Some(FONT_BOLD))
}

fn section_title(text: &str) -> Result<mxc::TextBlock> {
    styled_text(text, 19.0, TEXT_PRIMARY, Some(FONT_SEMIBOLD))
}

fn muted_text(text: &str) -> Result<mxc::TextBlock> {
    let tb = styled_text(text, 14.0, TEXT_SECONDARY, None)?;
    tb.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
    Ok(tb)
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

fn filter_chip(label: &str, active: bool) -> Result<mxc::Button> {
    let btn = mxc::Button::new()?;
    btn.SetContent(&text_content(label)?)?;
    btn.SetCornerRadius(corner_radius(16.0))?;
    btn.SetPadding(mux::Thickness {
        Left: 14.0,
        Top: 6.0,
        Right: 14.0,
        Bottom: 6.0,
    })?;
    btn.SetBackground(&solid_brush(if active {
        ACCENT_PILL
    } else {
        SURFACE_CARD
    })?)?;
    btn.SetBorderBrush(&solid_brush(if active {
        BORDER_ACCENT
    } else {
        BORDER_SUBTLE
    })?)?;
    Ok(btn)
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
