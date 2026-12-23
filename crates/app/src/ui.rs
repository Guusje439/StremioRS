use std::cell::RefCell;
use std::sync::Arc;
use stremio_core_rs::{AppAction, AppState, AppStore, CatalogItem, View};
use windows::core::{implement, IInspectable, Interface, Result, HSTRING};
use windows::Foundation::TypedEventHandler;
use windows::UI::Xaml::Interop::TypeName;
use windows_app::Microsoft::UI::Dispatching::{DispatcherQueue, DispatcherQueueHandler};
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
    Window,
};

fn h(s: &str) -> HSTRING {
    HSTRING::from(s)
}

#[implement(IApplicationOverrides, IXamlMetadataProvider)]
pub struct App {
    window: RefCell<Option<Window>>,
    provider: XamlControlsXamlMetaDataProvider,
    store: Arc<AppStore>,
}

struct UiHandles {
    content: mxc::Grid,
    status_text: mxc::TextBlock,
    search_box: mxc::AutoSuggestBox,
    nav: mxc::NavigationView,
    store: Arc<AppStore>,
}

thread_local! {
    static UI: RefCell<Option<UiHandles>> = RefCell::new(None);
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
        let window = Window::new()?;
        let (root, content, status_text, search_box, nav, dispatcher_queue) = build_xaml(&window)?;
        window.SetContent(&root)?;

        let handles = UiHandles {
            content,
            status_text,
            search_box,
            nav,
            store: Arc::clone(&self.store),
        };
        wire_nav(&handles)?;
        wire_search(&handles)?;
        UI.with(|ui| *ui.borrow_mut() = Some(handles));

        let store = Arc::clone(&self.store);
        let dq = dispatcher_queue.clone();
        store.subscribe(Box::new(move |state| {
            let state = state.clone();
            let _ = dq.TryEnqueue(&DispatcherQueueHandler::new(move || {
                let _ = render_state(state.clone());
                Ok(())
            }));
        }));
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

fn build_xaml(
    window: &Window,
) -> Result<(
    mxc::Grid,
    mxc::Grid,
    mxc::TextBlock,
    mxc::AutoSuggestBox,
    mxc::NavigationView,
    DispatcherQueue,
)> {
    let root = mxc::Grid::new()?;
    root.SetBackground(&solid_brush(0xFF_0F_10_14u32)?)?;

    let row_defs = root.RowDefinitions()?;
    let row0 = mxc::RowDefinition::new()?;
    row0.SetHeight(mux::GridLength {
        Value: 56.0,
        GridUnitType: mux::GridUnitType::Pixel,
    })?;
    let row1 = mxc::RowDefinition::new()?;
    row1.SetHeight(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    row_defs.Append(&row0)?;
    row_defs.Append(&row1)?;

    let top_bar = mxc::Grid::new()?;
    top_bar.SetBackground(&solid_brush(0xFF_16_17_20u32)?)?;
    let col_defs = top_bar.ColumnDefinitions()?;
    for w in [260.0, 1.0, 360.0] {
        let cd = mxc::ColumnDefinition::new()?;
        let unit = if w == 1.0 {
            mux::GridUnitType::Star
        } else {
            mux::GridUnitType::Pixel
        };
        cd.SetWidth(mux::GridLength {
            Value: w,
            GridUnitType: unit,
        })?;
        col_defs.Append(&cd)?;
    }
    mxc::Grid::SetRow(&top_bar, 0)?;

    let title = mxc::TextBlock::new()?;
    title.SetText(&h("StremioRS"))?;
    title.SetForeground(&solid_brush(0xFF_F5_F5_F5u32)?)?;
    title.SetFontSize(22.0)?;
    title.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    title.SetMargin(mux::Thickness {
        Left: 20.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    mxc::Grid::SetColumn(&title, 0)?;
    top_bar.Children()?.Append(&title)?;

    let status_text = mxc::TextBlock::new()?;
    status_text.SetText(&h("Starting..."))?;
    status_text.SetForeground(&solid_brush(0xFF_AA_AA_AAu32)?)?;
    status_text.SetFontSize(13.0)?;
    status_text.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    status_text.SetMargin(mux::Thickness {
        Left: 12.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    mxc::Grid::SetColumn(&status_text, 1)?;
    top_bar.Children()?.Append(&status_text)?;

    let search_box = mxc::AutoSuggestBox::new()?;
    search_box.SetPlaceholderText(&h("Search movies, series..."))?;
    search_box.SetQueryIcon(&mxc::SymbolIcon::CreateInstanceWithSymbol(
        mxc::Symbol::Find,
    )?)?;
    search_box.SetVerticalAlignment(mux::VerticalAlignment::Center)?;
    search_box.SetMargin(mux::Thickness {
        Left: 8.0,
        Top: 8.0,
        Right: 20.0,
        Bottom: 8.0,
    })?;
    mxc::Grid::SetColumn(&search_box, 2)?;
    top_bar.Children()?.Append(&search_box)?;
    root.Children()?.Append(&top_bar)?;

    let body = mxc::Grid::new()?;
    mxc::Grid::SetRow(&body, 1)?;
    let body_cols = body.ColumnDefinitions()?;
    let nav_col = mxc::ColumnDefinition::new()?;
    nav_col.SetWidth(mux::GridLength {
        Value: 220.0,
        GridUnitType: mux::GridUnitType::Pixel,
    })?;
    body_cols.Append(&nav_col)?;
    let content_col = mxc::ColumnDefinition::new()?;
    content_col.SetWidth(mux::GridLength {
        Value: 1.0,
        GridUnitType: mux::GridUnitType::Star,
    })?;
    body_cols.Append(&content_col)?;

    let nav = mxc::NavigationView::new()?;
    nav.SetIsBackButtonVisible(mxc::NavigationViewBackButtonVisible::Collapsed)?;
    nav.SetIsSettingsVisible(true)?;
    nav.SetPaneDisplayMode(mxc::NavigationViewPaneDisplayMode::Left)?;
    nav.SetIsPaneToggleButtonVisible(false)?;
    nav.SetOpenPaneLength(220.0)?;
    nav.SetBackground(&solid_brush(0xFF_12_13_18u32)?)?;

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
    mxc::Grid::SetColumn(&nav, 0)?;
    body.Children()?.Append(&nav)?;

    let content = mxc::Grid::new()?;
    content.SetPadding(mux::Thickness {
        Left: 24.0,
        Top: 20.0,
        Right: 24.0,
        Bottom: 20.0,
    })?;
    mxc::Grid::SetColumn(&content, 1)?;
    body.Children()?.Append(&content)?;
    root.Children()?.Append(&body)?;

    let dispatcher_queue = window.DispatcherQueue()?;
    Ok((
        root,
        content,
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
        if let Some(args) = args {
            if args.IsSettingsSelected()? {
                store.dispatch(AppAction::SetView(View::Settings));
                return Ok(());
            }
            if let Some(item) = args.SelectedItem()?.cast::<mxc::NavigationViewItem>().ok() {
                let tag = item.Name()?.to_string();
                let view = match tag.as_str() {
                    "board" => View::Board,
                    "discover" => View::Discover,
                    "library" => View::Library,
                    "search" => View::Search,
                    _ => View::Board,
                };
                match view {
                    View::Board => store.dispatch(AppAction::LoadBoard),
                    View::Search => store.dispatch(AppAction::SetView(View::Search)),
                    _ => store.dispatch(AppAction::SetView(view)),
                }
            }
        }
        Ok(())
    });
    handles.nav.SelectionChanged(&handler)?;
    Ok(())
}

fn wire_search(handles: &UiHandles) -> Result<()> {
    let store = Arc::clone(&handles.store);
    let handler = windows::Foundation::TypedEventHandler::<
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
        let guard = ui.borrow();
        let Some(handles) = guard.as_ref() else { return Ok(()); };

    handles.status_text.SetText(&h(&state.status))?;

    let children = handles.content.Children()?;
    children.Clear()?;

    match state.active_view {
        View::Board | View::Discover | View::Search => {
            let page = build_catalog_page(&state, &handles.store)?;
            children.Append(&page)?;
        }
        View::Detail => {
            let page = build_detail_page(&state, &handles.store)?;
            children.Append(&page)?;
        }
        View::Library => {
            let page = build_placeholder_page("Library", "Library sync is not wired yet. Sign-in and local library persistence can be added next.")?;
            children.Append(&page)?;
        }
        View::Settings => {
            let page = build_settings_page(&state, &handles.store)?;
            children.Append(&page)?;
        }
    }

    // show error as a simple infobar-like banner if present
    if let Some(err) = &state.error {
        let banner = mxc::InfoBar::new()?;
        banner.SetIsOpen(true)?;
        banner.SetSeverity(mxc::InfoBarSeverity::Error)?;
        banner.SetTitle(&h("Error"))?;
        banner.SetMessage(&h(err))?;
        banner.SetVerticalAlignment(mux::VerticalAlignment::Top)?;
        // overlay by adding on top (Grid allows overlap) - put at end
        handles.content.Children()?.Append(&banner)?;
    }

        Ok(())
    })
}

fn build_catalog_page(state: &AppState, store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let scroll = mxc::ScrollViewer::new()?;
    scroll.SetVerticalScrollBarVisibility(mxc::ScrollBarVisibility::Auto)?;
    scroll.SetHorizontalScrollBarVisibility(mxc::ScrollBarVisibility::Disabled)?;

    let stack = mxc::StackPanel::new()?;
    stack.SetSpacing(18.0)?;

    let header = mxc::TextBlock::new()?;
    let title = match state.active_view {
        View::Search => {
            if state.search_query.is_empty() {
                "Search".to_string()
            } else {
                format!("Results for \"{}\"", state.search_query)
            }
        }
        View::Discover => "Discover".to_string(),
        _ => "Board".to_string(),
    };
    header.SetText(&h(&title))?;
    header.SetFontSize(30.0)?;
    header.SetForeground(&solid_brush(0xFF_F5_F5_F5u32)?)?;
    header.SetMargin(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 8.0,
    })?;
    stack.Children()?.Append(&header)?;

    if state.loading && state.catalogs.is_empty() {
        let ring = mxc::ProgressRing::new()?;
        ring.SetIsActive(true)?;
        ring.SetWidth(48.0)?;
        ring.SetHeight(48.0)?;
        stack.Children()?.Append(&ring)?;
    }

    for catalog in &state.catalogs {
        let section = build_catalog_section(catalog, store)?;
        stack.Children()?.Append(&section)?;
    }

    if !state.loading && state.catalogs.is_empty() {
        let empty = mxc::TextBlock::new()?;
        let msg = if state.active_view == View::Search {
            "No results. Try another query."
        } else {
            "No catalogs loaded. Check your connection or addon configuration."
        };
        empty.SetText(&h(msg))?;
        empty.SetForeground(&solid_brush(0xFF_B0_B0_B0u32)?)?;
        empty.SetFontSize(16.0)?;
        stack.Children()?.Append(&empty)?;
    }

    scroll.SetContent(&stack)?;
    Ok(scroll.cast()?)
}

fn build_catalog_section(
    catalog: &stremio_core_rs::Catalog,
    store: &Arc<AppStore>,
) -> Result<mux::UIElement> {
    let panel = mxc::StackPanel::new()?;
    panel.SetSpacing(10.0)?;

    let title = mxc::TextBlock::new()?;
    title.SetText(&h(&format!(
        "{} - {}",
        catalog.addon_name, catalog.catalog_name
    )))?;
    title.SetFontSize(20.0)?;
    title.SetForeground(&solid_brush(0xFF_F0_F0_F0u32)?)?;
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
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    btn.SetBackground(&solid_brush(0x00_00_00_00u32)?)?;
    btn.SetBorderThickness(mux::Thickness {
        Left: 0.0,
        Top: 0.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;

    let card = mxc::StackPanel::new()?;
    card.SetWidth(150.0)?;
    card.SetSpacing(6.0)?;

    let image_border = mxc::Border::new()?;
    image_border.SetWidth(150.0)?;
    image_border.SetHeight(225.0)?;
    image_border.SetCornerRadius(mux::CornerRadius {
        TopLeft: 8.0,
        TopRight: 8.0,
        BottomRight: 8.0,
        BottomLeft: 8.0,
    })?;
    image_border.SetBackground(&solid_brush(0xFF_2A_2B_32u32)?)?;

    let img = mxc::Image::new()?;
    img.SetStretch(mxm::Stretch::UniformToFill)?;
    if let Some(poster) = &item.poster {
        if let Ok(uri) = windows::Foundation::Uri::CreateUri(&h(poster)) {
            if let Ok(bitmap) = windows_app::Microsoft::UI::Xaml::Media::Imaging::BitmapImage::CreateInstanceWithUriSource(&uri) {
                img.SetSource(&bitmap)?;
            }
        }
    }
    image_border.SetChild(&img)?;
    card.Children()?.Append(&image_border)?;

    let name = mxc::TextBlock::new()?;
    name.SetText(&h(&item.name))?;
    name.SetForeground(&solid_brush(0xFF_EA_EA_EAu32)?)?;
    name.SetFontSize(13.0)?;
    name.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
    name.SetMaxLines(2)?;
    card.Children()?.Append(&name)?;

    let meta_line = mxc::TextBlock::new()?;
    let meta_text = match (&item.release_info, &item.imdb_rating) {
        (Some(y), Some(r)) => format!("{}  •  {}", y, r),
        (Some(y), None) => y.clone(),
        (None, Some(r)) => format!("IMDb {}", r),
        _ => "".to_string(),
    };
    meta_line.SetText(&h(&meta_text))?;
    meta_line.SetForeground(&solid_brush(0xFF_99_99_99u32)?)?;
    meta_line.SetFontSize(11.0)?;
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
    root.SetSpacing(16.0)?;

    let Some(meta) = &state.selected_meta else {
        let t = mxc::TextBlock::new()?;
        t.SetText(&h("No item selected."))?;
        t.SetForeground(&solid_brush(0xFF_F0_F0_F0u32)?)?;
        root.Children()?.Append(&t)?;
        scroll.SetContent(&root)?;
        return Ok(scroll.cast()?);
    };

    // Hero area
    let hero = mxc::Grid::new()?;
    hero.SetHeight(320.0)?;
    hero.SetCornerRadius(mux::CornerRadius {
        TopLeft: 12.0,
        TopRight: 12.0,
        BottomRight: 12.0,
        BottomLeft: 12.0,
    })?;

    if let Some(bg) = meta.background.as_ref().or(meta.poster.as_ref()) {
        let bg_img = mxc::Image::new()?;
        bg_img.SetStretch(mxm::Stretch::UniformToFill)?;
        if let Ok(uri) = windows::Foundation::Uri::CreateUri(&h(bg)) {
            if let Ok(bitmap) = windows_app::Microsoft::UI::Xaml::Media::Imaging::BitmapImage::CreateInstanceWithUriSource(&uri) {
                bg_img.SetSource(&bitmap)?;
            }
        }
        hero.Children()?.Append(&bg_img)?;
    } else {
        hero.SetBackground(&solid_brush(0xFF_2A_2B_32u32)?)?;
    }

    // Overlay
    let overlay = mxc::Grid::new()?;
    overlay.SetBackground(&solid_brush(0xAA_00_00_00u32)?)?;
    overlay.SetPadding(mux::Thickness {
        Left: 24.0,
        Top: 24.0,
        Right: 24.0,
        Bottom: 24.0,
    })?;
    let overlay_col = overlay.ColumnDefinitions()?;
    let c1 = mxc::ColumnDefinition::new()?;
    c1.SetWidth(mux::GridLength {
        Value: 180.0,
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
    poster_border.SetWidth(160.0)?;
    poster_border.SetHeight(240.0)?;
    poster_border.SetCornerRadius(mux::CornerRadius {
        TopLeft: 8.0,
        TopRight: 8.0,
        BottomRight: 8.0,
        BottomLeft: 8.0,
    })?;
    if let Some(poster) = &meta.poster {
        let pimg = mxc::Image::new()?;
        pimg.SetStretch(mxm::Stretch::UniformToFill)?;
        if let Ok(uri) = windows::Foundation::Uri::CreateUri(&h(poster)) {
            if let Ok(bitmap) = windows_app::Microsoft::UI::Xaml::Media::Imaging::BitmapImage::CreateInstanceWithUriSource(&uri) {
                pimg.SetSource(&bitmap)?;
            }
        }
        poster_border.SetChild(&pimg)?;
    }
    mxc::Grid::SetColumn(&poster_border, 0)?;
    overlay.Children()?.Append(&poster_border)?;

    let info = mxc::StackPanel::new()?;
    info.SetSpacing(8.0)?;
    info.SetVerticalAlignment(mux::VerticalAlignment::Bottom)?;
    mxc::Grid::SetColumn(&info, 1)?;

    let name = mxc::TextBlock::new()?;
    name.SetText(&h(&meta.name))?;
    name.SetFontSize(34.0)?;
    name.SetForeground(&solid_brush(0xFF_FF_FF_FFu32)?)?;
    info.Children()?.Append(&name)?;

    let facts = mxc::TextBlock::new()?;
    let mut parts: Vec<String> = Vec::new();
    if let Some(y) = &meta.release_info {
        parts.push(y.clone());
    }
    if let Some(r) = &meta.imdb_rating {
        parts.push(format!("IMDb {}", r));
    }
    if let Some(rt) = &meta.runtime {
        parts.push(rt.clone());
    }
    if !meta.genres.is_empty() {
        parts.push(meta.genres.join(", "));
    }
    facts.SetText(&h(&parts.join("  •  ")))?;
    facts.SetForeground(&solid_brush(0xFF_DD_DD_DDu32)?)?;
    facts.SetFontSize(14.0)?;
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
    load_streams_btn.SetContent(&text_content("Load streams")?)?;
    let store_clone = Arc::clone(store);
    let meta_type = meta.r#type.clone().unwrap_or_else(|| "movie".to_string());
    let meta_id = meta.id.clone();
    let handler = mux::RoutedEventHandler::new(move |_s, _a| {
        store_clone.dispatch(AppAction::LoadStreams {
            r#type: meta_type.clone(),
            id: meta_id.clone(),
        });
        Ok(())
    });
    load_streams_btn.Click(&handler)?;
    actions.Children()?.Append(&load_streams_btn)?;

    let back_btn = mxc::Button::new()?;
    back_btn.SetContent(&text_content("Back to board")?)?;
    let store_back = Arc::clone(store);
    let back_handler = mux::RoutedEventHandler::new(move |_s, _a| {
        store_back.dispatch(AppAction::LoadBoard);
        Ok(())
    });
    back_btn.Click(&back_handler)?;
    actions.Children()?.Append(&back_btn)?;

    info.Children()?.Append(&actions)?;
    overlay.Children()?.Append(&info)?;
    hero.Children()?.Append(&overlay)?;
    root.Children()?.Append(&hero)?;

    if let Some(desc) = &meta.description {
        let desc_tb = mxc::TextBlock::new()?;
        desc_tb.SetText(&h(desc))?;
        desc_tb.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
        desc_tb.SetForeground(&solid_brush(0xFF_D5_D5_D5u32)?)?;
        desc_tb.SetFontSize(15.0)?;
        desc_tb.SetMargin(mux::Thickness {
            Left: 0.0,
            Top: 8.0,
            Right: 0.0,
            Bottom: 0.0,
        })?;
        root.Children()?.Append(&desc_tb)?;
    }

    // Streams
    let streams_header = mxc::TextBlock::new()?;
    streams_header.SetText(&h("Streams"))?;
    streams_header.SetFontSize(22.0)?;
    streams_header.SetForeground(&solid_brush(0xFF_F0_F0_F0u32)?)?;
    streams_header.SetMargin(mux::Thickness {
        Left: 0.0,
        Top: 10.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    root.Children()?.Append(&streams_header)?;

    if state.selected_streams.is_empty() {
        let hint = mxc::TextBlock::new()?;
        hint.SetText(&h(
            "No streams available. Click \"Load streams\" or install a stream addon.",
        ))?;
        hint.SetForeground(&solid_brush(0xFF_AA_AA_AAu32)?)?;
        root.Children()?.Append(&hint)?;
    } else {
        let list = mxc::StackPanel::new()?;
        list.SetSpacing(8.0)?;
        for s in state.selected_streams.iter().take(30) {
            let card = mxc::Border::new()?;
            card.SetBackground(&solid_brush(0xFF_1D_1F_27u32)?)?;
            card.SetCornerRadius(mux::CornerRadius {
                TopLeft: 8.0,
                TopRight: 8.0,
                BottomRight: 8.0,
                BottomLeft: 8.0,
            })?;
            card.SetPadding(mux::Thickness {
                Left: 12.0,
                Top: 10.0,
                Right: 12.0,
                Bottom: 10.0,
            })?;

            let sp = mxc::StackPanel::new()?;
            sp.SetSpacing(4.0)?;
            let name = mxc::TextBlock::new()?;
            let title = s
                .name
                .clone()
                .or_else(|| s.title.clone())
                .unwrap_or_else(|| "Stream".to_string());
            name.SetText(&h(&title))?;
            name.SetForeground(&solid_brush(0xFF_F0_F0_F0u32)?)?;
            name.SetFontSize(14.0)?;
            sp.Children()?.Append(&name)?;

            let detail = mxc::TextBlock::new()?;
            let mut line = s
                .description
                .clone()
                .or_else(|| s.title.clone())
                .unwrap_or_default();
            if let Some(url) = &s.url {
                if line.is_empty() {
                    line = url.clone();
                }
            }
            if let Some(hash) = &s.info_hash {
                if line.is_empty() {
                    line = format!("infoHash: {}", hash);
                }
            }
            detail.SetText(&h(&line))?;
            detail.SetForeground(&solid_brush(0xFF_AA_AA_AAu32)?)?;
            detail.SetFontSize(12.0)?;
            detail.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
            sp.Children()?.Append(&detail)?;

            card.SetChild(&sp)?;
            list.Children()?.Append(&card)?;
        }
        root.Children()?.Append(&list)?;
    }

    if !state.selected_streams.is_empty() {
        let playback_header = mxc::TextBlock::new()?;
        playback_header.SetText(&h("Playback"))?;
        playback_header.SetFontSize(22.0)?;
        playback_header.SetForeground(&solid_brush(0xFF_F0_F0_F0u32)?)?;
        root.Children()?.Append(&playback_header)?;

        let playback_panel = mxc::SwapChainPanel::new()?;
        playback_panel.SetWidth(960.0)?;
        playback_panel.SetHeight(540.0)?;
        playback_panel.SetMargin(mux::Thickness {
            Left: 0.0,
            Top: 8.0,
            Right: 0.0,
            Bottom: 8.0,
        })?;
        root.Children()?.Append(&playback_panel)?;
        if let Err(error) = crate::dx12::attach(&playback_panel) {
            tracing::error!("D3D12 initialization failed: {error}");
        }
    }

    scroll.SetContent(&root)?;
    Ok(scroll.cast()?)
}
fn build_settings_page(state: &AppState, store: &Arc<AppStore>) -> Result<mux::UIElement> {
    let scroll = mxc::ScrollViewer::new()?;
    let panel = mxc::StackPanel::new()?;
    panel.SetSpacing(14.0)?;
    panel.SetMaxWidth(720.0)?;

    let title = mxc::TextBlock::new()?;
    title.SetText(&h("Settings"))?;
    title.SetFontSize(30.0)?;
    title.SetForeground(&solid_brush(0xFF_F5_F5_F5u32)?)?;
    panel.Children()?.Append(&title)?;

    // Account section
    let acct = mxc::TextBlock::new()?;
    acct.SetText(&h("Account"))?;
    acct.SetFontSize(20.0)?;
    acct.SetForeground(&solid_brush(0xFF_EAEAEAu32)?)?;
    panel.Children()?.Append(&acct)?;

    let acct_status = mxc::TextBlock::new()?;
    let acct_msg = if let Some(email) = &state.credentials.email {
        format!("Signed in as {}", email)
    } else {
        "Not signed in. You can browse the public board without signing in.".to_string()
    };
    acct_status.SetText(&h(&acct_msg))?;
    acct_status.SetForeground(&solid_brush(0xFF_B0_B0_B0u32)?)?;
    panel.Children()?.Append(&acct_status)?;

    let email_box = mxc::TextBox::new()?;
    email_box.SetHeader(&text_content("Email")?)?;
    email_box.SetPlaceholderText(&h("you@example.com"))?;
    panel.Children()?.Append(&email_box)?;

    let pass_box = mxc::PasswordBox::new()?;
    pass_box.SetHeader(&text_content("Password")?)?;
    panel.Children()?.Append(&pass_box)?;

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
    panel.Children()?.Append(&login_btn)?;

    // Addon section
    let addon_title = mxc::TextBlock::new()?;
    addon_title.SetText(&h("Addons"))?;
    addon_title.SetFontSize(20.0)?;
    addon_title.SetForeground(&solid_brush(0xFF_EAEAEAu32)?)?;
    addon_title.SetMargin(mux::Thickness {
        Left: 0.0,
        Top: 10.0,
        Right: 0.0,
        Bottom: 0.0,
    })?;
    panel.Children()?.Append(&addon_title)?;

    let addon_box = mxc::TextBox::new()?;
    addon_box.SetHeader(&text_content("Addon manifest URL")?)?;
    addon_box.SetPlaceholderText(&h("https://.../manifest.json"))?;
    panel.Children()?.Append(&addon_box)?;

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
    panel.Children()?.Append(&add_btn)?;

    let list_header = mxc::TextBlock::new()?;
    list_header.SetText(&h("Installed addons"))?;
    list_header.SetForeground(&solid_brush(0xFF_CC_CC_CCu32)?)?;
    panel.Children()?.Append(&list_header)?;

    for addon in &state.addons {
        let row = mxc::StackPanel::new()?;
        row.SetSpacing(2.0)?;
        row.SetMargin(mux::Thickness {
            Left: 0.0,
            Top: 4.0,
            Right: 0.0,
            Bottom: 4.0,
        })?;
        let name = mxc::TextBlock::new()?;
        name.SetText(&h(&format!(
            "{}  (v{})",
            addon.manifest.name, addon.manifest.version
        )))?;
        name.SetForeground(&solid_brush(0xFF_F0_F0_F0u32)?)?;
        row.Children()?.Append(&name)?;
        let url = mxc::TextBlock::new()?;
        url.SetText(&h(&addon.manifest_url))?;
        url.SetForeground(&solid_brush(0xFF_88_88_88u32)?)?;
        url.SetFontSize(12.0)?;
        row.Children()?.Append(&url)?;
        panel.Children()?.Append(&row)?;
    }

    scroll.SetContent(&panel)?;
    Ok(scroll.cast()?)
}

fn build_placeholder_page(title: &str, body: &str) -> Result<mux::UIElement> {
    let panel = mxc::StackPanel::new()?;
    panel.SetSpacing(10.0)?;
    let t = mxc::TextBlock::new()?;
    t.SetText(&h(title))?;
    t.SetFontSize(30.0)?;
    t.SetForeground(&solid_brush(0xFF_F5_F5_F5u32)?)?;
    panel.Children()?.Append(&t)?;
    let b = mxc::TextBlock::new()?;
    b.SetText(&h(body))?;
    b.SetForeground(&solid_brush(0xFF_B0_B0_B0u32)?)?;
    b.SetTextWrapping(mux::TextWrapping::WrapWholeWords)?;
    panel.Children()?.Append(&b)?;
    Ok(panel.cast()?)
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
