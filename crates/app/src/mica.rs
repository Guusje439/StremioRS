use std::ffi::c_void;
use std::marker::PhantomData;
use std::mem::size_of;
use std::sync::atomic::{AtomicU32, Ordering};
use stremio_core_rs::{sanitize_external_uri, BackdropPreference};
use windows::core::{
    IInspectable, IInspectableVtbl, IUnknown, IUnknownVtbl, Interface, RawPtr, Result, GUID,
    HRESULT, HSTRING, PCWSTR,
};
use windows::Foundation::{IReference, IReference_Vtbl, TypedEventHandler};
use windows::Graphics::{PointInt32, SizeInt32};
use windows::System::{DispatcherQueue, DispatcherQueueController};
use windows::Win32::Foundation::{BOOL, HWND, POINT};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWINDOWATTRIBUTE,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, SW_SHOWNORMAL};
use windows::UI::Color;
use windows_app::Microsoft::UI::Composition::ICompositionSupportsSystemBackdrop;
use windows_app::Microsoft::UI::Composition::SystemBackdrops::{
    DesktopAcrylicController, MicaController, MicaKind, SystemBackdropConfiguration,
    SystemBackdropTheme,
};
use windows_app::Microsoft::UI::WindowId;
use windows_app::Microsoft::UI::Windowing::{
    AppWindow, AppWindowPresenterKind, AppWindowTitleBar, DisplayArea, DisplayAreaFallback,
    TitleBarHeightOption,
};
use windows_app::Microsoft::UI::Xaml::{
    IWindowNative, Window, WindowActivatedEventArgs, WindowActivationState,
};

const DWMWA_BORDER_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(34);
const DWMWA_SYSTEMBACKDROP_TYPE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(38);
const DWMSBT_MAINWINDOW: i32 = 2; // Mica
const DWMSBT_TRANSIENTWINDOW: i32 = 3; // Acrylic
const DWMSBT_TABBEDWINDOW: i32 = 4; // Mica Alt
const DWMWCP_DEFAULT: i32 = 0;
const DWMWCP_DONOTROUND: i32 = 1;
const DWMWA_COLOR_NONE: u32 = 0xFFFFFFFE;
const DWMWA_COLOR_DEFAULT: u32 = 0xFFFFFFFF;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MicaStyle {
    Acrylic,
    Base,
    BaseAlt,
}

impl MicaStyle {
    pub fn from_backdrop(pref: BackdropPreference) -> Self {
        match pref {
            BackdropPreference::Acrylic => MicaStyle::Acrylic,
            BackdropPreference::MicaBase => MicaStyle::Base,
            BackdropPreference::MicaAlt => MicaStyle::BaseAlt,
        }
    }

    pub fn to_backdrop(self) -> BackdropPreference {
        match self {
            MicaStyle::Acrylic => BackdropPreference::Acrylic,
            MicaStyle::Base => BackdropPreference::MicaBase,
            MicaStyle::BaseAlt => BackdropPreference::MicaAlt,
        }
    }

    fn to_kind(self) -> MicaKind {
        match self {
            MicaStyle::BaseAlt => MicaKind::BaseAlt,
            MicaStyle::Base | MicaStyle::Acrylic => MicaKind::Base,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MicaStyle::Acrylic => "Windows 11 Acrylic",
            MicaStyle::Base => "Windows 11 Mica",
            MicaStyle::BaseAlt => "Windows 11 Mica Alt",
        }
    }
}

enum ActiveController {
    Mica(MicaController),
    Acrylic(DesktopAcrylicController),
    DwmOnly,
}

pub struct BackdropController {
    _dispatcher_queue_controller: Option<DispatcherQueueController>,
    controller: ActiveController,
    config: Option<SystemBackdropConfiguration>,
    target: Option<ICompositionSupportsSystemBackdrop>,
    style: MicaStyle,
    label: &'static str,
}

impl BackdropController {
    pub fn attach(window: &Window, style: MicaStyle) -> Result<Self> {
        let hwnd = window_hwnd(window);
        if let Some(hwnd) = hwnd {
            apply_dark_dwm_chrome(hwnd);
        }

        let dispatcher_queue_controller = ensure_system_dispatcher_queue();
        let target = window.cast::<ICompositionSupportsSystemBackdrop>()?;
        let config = SystemBackdropConfiguration::new()?;
        config.SetIsInputActive(true)?;
        config.SetTheme(backdrop_theme())?;
        wire_activation(window, &config)?;

        let (controller, label) = attach_controller(style, &target, &config, hwnd);
        Ok(Self {
            _dispatcher_queue_controller: dispatcher_queue_controller,
            controller,
            config: Some(config),
            target: Some(target),
            style,
            label,
        })
    }

    /// Switches the backdrop between light and dark mode at runtime.
    pub fn set_dark(&mut self, dark: bool, window: &Window) {
        let theme = if dark {
            SystemBackdropTheme::Dark
        } else {
            SystemBackdropTheme::Light
        };
        if let Some(config) = self.config.as_ref() {
            let _ = config.SetTheme(theme);
        }
        if let ActiveController::Acrylic(acrylic) = &self.controller {
            apply_acrylic_tint(acrylic, dark);
        }
        if let Some(hwnd) = window_hwnd(window) {
            apply_dark_dwm_chrome(hwnd);
            if matches!(self.controller, ActiveController::DwmOnly) {
                apply_dwm_mica_fallback(hwnd, self.style);
            }
        }
    }

    pub fn set_style(&mut self, style: MicaStyle, window: &Window) -> Result<()> {
        if self.style == style {
            return Ok(());
        }
        self.style = style;
        let hwnd = window_hwnd(window);

        if style != MicaStyle::Acrylic {
            if let ActiveController::Mica(mica) = &self.controller {
                mica.SetKind(style.to_kind())?;
                self.label = style.label();
                return Ok(());
            }
        }

        match &self.controller {
            ActiveController::Mica(mica) => {
                let _ = mica.Close();
            }
            ActiveController::Acrylic(acrylic) => {
                let _ = acrylic.Close();
            }
            ActiveController::DwmOnly => {}
        }

        if let (Some(target), Some(config)) = (self.target.as_ref(), self.config.as_ref()) {
            let (controller, label) = attach_controller(style, target, config, hwnd);
            self.controller = controller;
            self.label = label;
        } else if let Some(hwnd) = hwnd {
            apply_dwm_mica_fallback(hwnd, style);
            self.controller = ActiveController::DwmOnly;
            self.label = style.label();
        }
        Ok(())
    }

    pub fn style(&self) -> MicaStyle {
        self.style
    }

    pub fn label(&self) -> &'static str {
        self.label
    }

    pub fn close(&mut self) {
        match &self.controller {
            ActiveController::Mica(mica) => {
                let _ = mica.Close();
            }
            ActiveController::Acrylic(acrylic) => {
                let _ = acrylic.Close();
            }
            ActiveController::DwmOnly => {}
        }
        self.controller = ActiveController::DwmOnly;
        self.target = None;
        self.config = None;
    }
}

fn attach_controller(
    style: MicaStyle,
    target: &ICompositionSupportsSystemBackdrop,
    config: &SystemBackdropConfiguration,
    hwnd: Option<HWND>,
) -> (ActiveController, &'static str) {
    let dark = !crate::theme::is_light();
    if style == MicaStyle::Acrylic {
        if DesktopAcrylicController::IsSupported().unwrap_or(false) {
            if let Ok(acrylic) = DesktopAcrylicController::new() {
                apply_acrylic_tint(&acrylic, dark);
                if acrylic.AddSystemBackdropTarget(target).is_ok()
                    && acrylic.SetSystemBackdropConfiguration(config).is_ok()
                {
                    tracing::info!("Attached WinUI 3 Windows 11 Acrylic");
                    return (ActiveController::Acrylic(acrylic), style.label());
                }
                let _ = acrylic.Close();
            }
        }
        if let Some(hwnd) = hwnd {
            apply_dwm_mica_fallback(hwnd, style);
        }
        return (ActiveController::DwmOnly, "DWM Acrylic (Fallback)");
    }

    if MicaController::IsSupported().unwrap_or(false) {
        if let Ok(mica) = MicaController::new() {
            let _ = mica.SetKind(style.to_kind());
            if mica.AddSystemBackdropTarget(target).is_ok()
                && mica.SetSystemBackdropConfiguration(config).is_ok()
            {
                tracing::info!("Attached WinUI 3 {}", style.label());
                return (ActiveController::Mica(mica), style.label());
            }
            let _ = mica.Close();
        }
    }

    if DesktopAcrylicController::IsSupported().unwrap_or(false) {
        if let Ok(acrylic) = DesktopAcrylicController::new() {
            apply_acrylic_tint(&acrylic, dark);
            if acrylic.AddSystemBackdropTarget(target).is_ok()
                && acrylic.SetSystemBackdropConfiguration(config).is_ok()
            {
                tracing::info!("Mica unsupported; attached WinUI 3 Desktop Acrylic");
                return (
                    ActiveController::Acrylic(acrylic),
                    "Desktop Acrylic (Fallback)",
                );
            }
            let _ = acrylic.Close();
        }
    }

    if let Some(hwnd) = hwnd {
        apply_dwm_mica_fallback(hwnd, style);
    }
    (ActiveController::DwmOnly, "DWM Mica (Fallback)")
}

fn apply_acrylic_tint(acrylic: &DesktopAcrylicController, dark: bool) {
    if dark {
        let _ = acrylic.SetTintColor(Color {
            A: 255,
            R: 18,
            G: 18,
            B: 26,
        });
        let _ = acrylic.SetTintOpacity(0.55);
        let _ = acrylic.SetLuminosityOpacity(0.76);
        let _ = acrylic.SetFallbackColor(Color {
            A: 255,
            R: 20,
            G: 20,
            B: 28,
        });
    } else {
        let _ = acrylic.SetTintColor(Color {
            A: 255,
            R: 246,
            G: 246,
            B: 250,
        });
        let _ = acrylic.SetTintOpacity(0.55);
        let _ = acrylic.SetLuminosityOpacity(0.82);
        let _ = acrylic.SetFallbackColor(Color {
            A: 255,
            R: 243,
            G: 243,
            B: 246,
        });
    }
}

/// Configures Windows 11 `AppWindow` title, tall Mica title bar, icon, initial size, and centered position.
pub fn configure_app_window(
    window: &Window,
    preferred_width: i32,
    preferred_height: i32,
) -> Option<AppWindow> {
    let hwnd = window_hwnd(window)?;
    let window_id = WindowId {
        Value: hwnd.0 as u64,
    };
    let app_window = AppWindow::GetFromWindowId(window_id).ok()?;
    let _ = app_window.SetTitle(&HSTRING::from("StremioRS"));

    if AppWindowTitleBar::IsCustomizationSupported().unwrap_or(false) {
        if let Ok(title_bar) = app_window.TitleBar() {
            let _ = title_bar.SetPreferredHeightOption(TitleBarHeightOption::Tall);
        }
        apply_titlebar_colors(&app_window, !crate::theme::is_light());
    }

    // Clamp preferred dimensions to the current monitor work area and center on launch.
    let mut width = preferred_width.clamp(800, 3840);
    let mut height = preferred_height.clamp(560, 2160);
    if let Ok(display) = DisplayArea::GetFromWindowId(window_id, DisplayAreaFallback::Primary) {
        if let Ok(work) = display.WorkArea() {
            width = width.min((work.Width - 40).max(800));
            height = height.min((work.Height - 40).max(560));
            let x = work.X + ((work.Width - width) / 2).max(0);
            let y = work.Y + ((work.Height - height) / 2).max(0);
            let _ = app_window.Resize(SizeInt32 {
                Width: width,
                Height: height,
            });
            let _ = app_window.Move(PointInt32 { X: x, Y: y });
        }
    } else {
        let _ = app_window.Resize(SizeInt32 {
            Width: width,
            Height: height,
        });
    }

    // Attach packaged StremioRS logo icon when available beside the executable.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for candidate in [
                "Assets\\AppIcon.ico",
                "Assets\\Square44x44Logo.png",
                "Assets\\StoreLogo.png",
            ] {
                let icon_path = dir.join(candidate);
                if icon_path.is_file() {
                    if let Some(path_str) = icon_path.to_str() {
                        let _ = app_window.SetIcon(&HSTRING::from(path_str));
                        break;
                    }
                }
            }
        }
    }

    Some(app_window)
}

/// Saved window geometry before entering fullscreen, restored on exit.
static SAVED_BOUNDS: std::sync::Mutex<Option<(i32, i32, i32, i32)>> = std::sync::Mutex::new(None);

pub fn toggle_fullscreen(app_window: &AppWindow) -> bool {
    let is_fullscreen = app_window
        .Presenter()
        .ok()
        .and_then(|p| p.Kind().ok())
        .map(|k| k == AppWindowPresenterKind::FullScreen)
        .unwrap_or(false);
    if is_fullscreen {
        exit_fullscreen_inner(app_window);
        false
    } else {
        // Save current window geometry so we can restore it on exit.
        if let Ok(pos) = app_window.Position() {
            if let Ok(size) = app_window.Size() {
                if let Ok(mut saved) = SAVED_BOUNDS.lock() {
                    *saved = Some((pos.X, pos.Y, size.Width, size.Height));
                }
            }
        }
        // A custom title bar (ExtendsContentIntoTitleBar) survives the FullScreen
        // presenter as a frame-colored strip across the top of the screen. Disable
        // content extension first so the presenter produces a truly borderless window.
        if let Ok(title_bar) = app_window.TitleBar() {
            let _ = title_bar.SetExtendsContentIntoTitleBar(false);
        }
        let _ = app_window.SetPresenterByKind(AppWindowPresenterKind::FullScreen);
        set_fullscreen_chrome(app_window, true);
        true
    }
}

fn exit_fullscreen_inner(app_window: &AppWindow) {
    let _ = app_window.SetPresenterByKind(AppWindowPresenterKind::Default);
    set_fullscreen_chrome(app_window, false);
    // Re-enable custom title bar content extension for windowed mode; the page
    // re-render re-applies the XAML drag region via Window::SetTitleBar.
    if let Ok(title_bar) = app_window.TitleBar() {
        let _ = title_bar.SetExtendsContentIntoTitleBar(true);
    }
    // Restore saved window geometry — SetPresenterByKind(Default) alone may not
    // restore the exact pre-fullscreen size/position with a custom title bar.
    if let Ok(saved) = SAVED_BOUNDS.lock() {
        if let Some((x, y, w, h)) = *saved {
            let _ = app_window.Move(PointInt32 { X: x, Y: y });
            let _ = app_window.Resize(SizeInt32 {
                Width: w.max(800),
                Height: h.max(560),
            });
        }
    }
}

pub fn exit_fullscreen_if_active(app_window: &AppWindow) -> bool {
    let is_fullscreen = app_window
        .Presenter()
        .ok()
        .and_then(|p| p.Kind().ok())
        .map(|k| k == AppWindowPresenterKind::FullScreen)
        .unwrap_or(false);
    if is_fullscreen {
        exit_fullscreen_inner(app_window);
        true
    } else {
        false
    }
}

pub fn current_window_size(app_window: &AppWindow) -> Option<(i32, i32)> {
    let size = app_window.Size().ok()?;
    if size.Width >= 640 && size.Height >= 480 {
        Some((size.Width, size.Height))
    } else {
        None
    }
}

fn wire_activation(window: &Window, config: &SystemBackdropConfiguration) -> Result<()> {
    let config_ref = config.clone();
    let handler =
        TypedEventHandler::<IInspectable, WindowActivatedEventArgs>::new(move |_sender, args| {
            if let Some(args) = args {
                let active = args.WindowActivationState()? != WindowActivationState::Deactivated;
                let _ = config_ref.SetIsInputActive(active);
            }
            Ok(())
        });
    window.Activated(&handler)?;
    Ok(())
}

fn ensure_system_dispatcher_queue() -> Option<DispatcherQueueController> {
    if DispatcherQueue::GetForCurrentThread().is_ok() {
        return None;
    }
    let options = DispatcherQueueOptions {
        dwSize: size_of::<DispatcherQueueOptions>() as u32,
        threadType: DQTYPE_THREAD_CURRENT,
        apartmentType: DQTAT_COM_NONE,
    };
    unsafe { CreateDispatcherQueueController(options).ok() }
}

pub fn window_hwnd(window: &Window) -> Option<HWND> {
    let native = window.cast::<IWindowNative>().ok()?;
    let mut hwnd = HWND::default();
    unsafe {
        native.WindowHandle(&mut hwnd).ok()?;
    }
    if hwnd.0 == 0 {
        None
    } else {
        Some(hwnd)
    }
}

fn backdrop_theme() -> SystemBackdropTheme {
    if crate::theme::is_light() {
        SystemBackdropTheme::Light
    } else {
        SystemBackdropTheme::Dark
    }
}

/// Removes rounded corners and window border outline in fullscreen, and restores
/// Windows 11 default rounding and border color in windowed mode.
pub fn set_fullscreen_chrome(app_window: &AppWindow, fullscreen: bool) {
    let Ok(window_id) = app_window.Id() else {
        return;
    };
    let hwnd = HWND(window_id.Value as isize);
    if hwnd.0 == 0 {
        return;
    }
    let corner_pref = if fullscreen {
        DWMWCP_DONOTROUND
    } else {
        DWMWCP_DEFAULT
    };
    let border_color = if fullscreen {
        DWMWA_COLOR_NONE
    } else {
        DWMWA_COLOR_DEFAULT
    };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner_pref as *const i32).cast::<c_void>(),
            size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&border_color as *const u32).cast::<c_void>(),
            size_of::<u32>() as u32,
        );
    }
}

fn apply_dark_dwm_chrome(hwnd: HWND) {
    unsafe {
        let dark = BOOL(if crate::theme::is_light() { 0 } else { 1 });
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const BOOL).cast::<c_void>(),
            size_of::<BOOL>() as u32,
        );
    }
}

fn apply_dwm_mica_fallback(hwnd: HWND, style: MicaStyle) {
    let backdrop_type = match style {
        MicaStyle::Acrylic => DWMSBT_TRANSIENTWINDOW,
        MicaStyle::Base => DWMSBT_MAINWINDOW,
        MicaStyle::BaseAlt => DWMSBT_TABBEDWINDOW,
    };
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&backdrop_type as *const i32).cast::<c_void>(),
            size_of::<i32>() as u32,
        );
    }
}

/// Minimal WinRT `IReference<Color>` box for `windows 0.37` (which lacks `#[implement]`
/// support for generic WinRT interfaces).
#[repr(C)]
struct ColorReference {
    vtable: &'static IReference_Vtbl<Color>,
    ref_count: AtomicU32,
    value: Color,
}

const COLOR_REF_VTABLE: IReference_Vtbl<Color> = IReference_Vtbl {
    base__: IInspectableVtbl {
        base: IUnknownVtbl {
            QueryInterface: color_ref_query_interface,
            AddRef: color_ref_add_ref,
            Release: color_ref_release,
        },
        GetIids: color_ref_get_iids,
        GetRuntimeClassName: color_ref_get_runtime_class_name,
        GetTrustLevel: color_ref_get_trust_level,
    },
    Value: color_ref_value,
    T: PhantomData,
};

unsafe extern "system" fn color_ref_query_interface(
    this: RawPtr,
    iid: &GUID,
    interface: *mut *const c_void,
) -> HRESULT {
    if interface.is_null() {
        return HRESULT(0x80004003u32 as i32); // E_POINTER
    }
    if *iid == IUnknown::IID || *iid == IInspectable::IID || *iid == IReference::<Color>::IID {
        *interface = this as *const c_void;
        color_ref_add_ref(this);
        HRESULT(0)
    } else {
        *interface = std::ptr::null();
        HRESULT(0x80004002u32 as i32) // E_NOINTERFACE
    }
}

unsafe extern "system" fn color_ref_add_ref(this: RawPtr) -> u32 {
    let obj = &*(this as *const ColorReference);
    obj.ref_count.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn color_ref_release(this: RawPtr) -> u32 {
    let obj = &*(this as *const ColorReference);
    let prev = obj.ref_count.fetch_sub(1, Ordering::Release);
    if prev == 1 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw(this as *mut ColorReference));
    }
    prev - 1
}

unsafe extern "system" fn color_ref_get_iids(
    _this: RawPtr,
    count: *mut u32,
    values: *mut *mut GUID,
) -> HRESULT {
    if !count.is_null() {
        *count = 0;
    }
    if !values.is_null() {
        *values = std::ptr::null_mut();
    }
    HRESULT(0)
}

unsafe extern "system" fn color_ref_get_runtime_class_name(
    _this: RawPtr,
    value: *mut RawPtr,
) -> HRESULT {
    if value.is_null() {
        return HRESULT(0x80004003u32 as i32); // E_POINTER
    }
    let name = HSTRING::from("Windows.Foundation.IReference`1<Windows.UI.Color>");
    let raw: RawPtr = std::mem::transmute_copy(&name);
    std::mem::forget(name);
    *value = raw;
    HRESULT(0)
}

unsafe extern "system" fn color_ref_get_trust_level(_this: RawPtr, value: *mut i32) -> HRESULT {
    if !value.is_null() {
        *value = 0; // BaseTrust
    }
    HRESULT(0)
}

unsafe extern "system" fn color_ref_value(this: *mut c_void, result: *mut Color) -> HRESULT {
    if result.is_null() {
        return HRESULT(0x80004003u32 as i32); // E_POINTER
    }
    let obj = &*(this as *const ColorReference);
    *result = obj.value;
    HRESULT(0)
}

fn color_ref(a: u8, r: u8, g: u8, b: u8) -> IReference<Color> {
    let boxed = Box::new(ColorReference {
        vtable: &COLOR_REF_VTABLE,
        ref_count: AtomicU32::new(1),
        value: Color {
            A: a,
            R: r,
            G: g,
            B: b,
        },
    });
    let raw = Box::into_raw(boxed) as *mut c_void;
    unsafe { std::mem::transmute(raw) }
}

/// Applies matching Windows 11 caption button (`-`, `□`, `×`) colors for dark/light themes.
pub fn apply_titlebar_colors(app_window: &AppWindow, dark: bool) {
    if !AppWindowTitleBar::IsCustomizationSupported().unwrap_or(false) {
        return;
    }
    let Ok(title_bar) = app_window.TitleBar() else {
        return;
    };
    let transparent = color_ref(0, 0, 0, 0);
    let _ = title_bar.SetButtonBackgroundColor(&transparent);
    let _ = title_bar.SetButtonInactiveBackgroundColor(&transparent);
    if dark {
        let fg = color_ref(255, 245, 245, 248);
        let inactive_fg = color_ref(160, 245, 245, 248);
        let hover_bg = color_ref(24, 255, 255, 255);
        let pressed_bg = color_ref(40, 255, 255, 255);
        let _ = title_bar.SetButtonForegroundColor(&fg);
        let _ = title_bar.SetButtonHoverForegroundColor(&fg);
        let _ = title_bar.SetButtonPressedForegroundColor(&fg);
        let _ = title_bar.SetButtonInactiveForegroundColor(&inactive_fg);
        let _ = title_bar.SetButtonHoverBackgroundColor(&hover_bg);
        let _ = title_bar.SetButtonPressedBackgroundColor(&pressed_bg);
    } else {
        let fg = color_ref(255, 27, 27, 31);
        let inactive_fg = color_ref(145, 27, 27, 31);
        let hover_bg = color_ref(22, 0, 0, 0);
        let pressed_bg = color_ref(38, 0, 0, 0);
        let _ = title_bar.SetButtonForegroundColor(&fg);
        let _ = title_bar.SetButtonHoverForegroundColor(&fg);
        let _ = title_bar.SetButtonPressedForegroundColor(&fg);
        let _ = title_bar.SetButtonInactiveForegroundColor(&inactive_fg);
        let _ = title_bar.SetButtonHoverBackgroundColor(&hover_bg);
        let _ = title_bar.SetButtonPressedBackgroundColor(&pressed_bg);
    }
}

pub fn cursor_position() -> Option<(i32, i32)> {
    let mut pt = POINT::default();
    unsafe {
        if GetCursorPos(&mut pt).as_bool() {
            Some((pt.x, pt.y))
        } else {
            None
        }
    }
}

pub fn is_foreground_window(hwnd: HWND) -> bool {
    unsafe { GetForegroundWindow() == hwnd }
}

pub fn open_uri(uri: &str) -> Result<()> {
    let Some(uri) = sanitize_external_uri(uri) else {
        tracing::warn!("Blocked external link with a disallowed scheme: {uri}");
        return Ok(());
    };
    let operation: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let target: Vec<u16> = uri.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let result = ShellExecuteW(
            HWND::default(),
            PCWSTR(operation.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::default(),
            PCWSTR::default(),
            SW_SHOWNORMAL.0 as i32,
        );
        if result.0 <= 32 {
            tracing::warn!("ShellExecuteW returned {} for {}", result.0, uri);
        }
    }
    Ok(())
}
