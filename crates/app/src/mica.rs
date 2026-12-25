use std::ffi::c_void;
use std::mem::size_of;
use windows::core::{IInspectable, Interface, Result, HSTRING, PCWSTR};
use windows::Foundation::TypedEventHandler;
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
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, SW_SHOWNORMAL,
};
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

const DWMWA_SYSTEMBACKDROP_TYPE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(38);
const DWMSBT_MAINWINDOW: i32 = 2; // Mica
const DWMSBT_TABBEDWINDOW: i32 = 4; // Mica Alt
const DWMWCP_ROUND: i32 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MicaStyle {
    Base,
    BaseAlt,
}

impl MicaStyle {
    pub fn from_alt_flag(mica_alt: bool) -> Self {
        if mica_alt {
            MicaStyle::BaseAlt
        } else {
            MicaStyle::Base
        }
    }

    fn to_kind(self) -> MicaKind {
        match self {
            MicaStyle::Base => MicaKind::Base,
            MicaStyle::BaseAlt => MicaKind::BaseAlt,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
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
    _config: Option<SystemBackdropConfiguration>,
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

        if MicaController::IsSupported().unwrap_or(false) {
            let config = SystemBackdropConfiguration::new()?;
            config.SetIsInputActive(true)?;
            config.SetTheme(backdrop_theme())?;
            wire_activation(window, &config)?;

            let mica = MicaController::new()?;
            let _ = mica.SetKind(style.to_kind());
            mica.AddSystemBackdropTarget(&target)?;
            mica.SetSystemBackdropConfiguration(&config)?;

            tracing::info!("Attached WinUI 3 {}", style.label());
            return Ok(Self {
                _dispatcher_queue_controller: dispatcher_queue_controller,
                controller: ActiveController::Mica(mica),
                _config: Some(config),
                style,
                label: style.label(),
            });
        }

        if DesktopAcrylicController::IsSupported().unwrap_or(false) {
            let config = SystemBackdropConfiguration::new()?;
            config.SetIsInputActive(true)?;
            config.SetTheme(backdrop_theme())?;
            wire_activation(window, &config)?;

            let acrylic = DesktopAcrylicController::new()?;
            acrylic.AddSystemBackdropTarget(&target)?;
            acrylic.SetSystemBackdropConfiguration(&config)?;

            tracing::info!("Mica unsupported; attached WinUI 3 Desktop Acrylic");
            return Ok(Self {
                _dispatcher_queue_controller: dispatcher_queue_controller,
                controller: ActiveController::Acrylic(acrylic),
                _config: Some(config),
                style,
                label: "Desktop Acrylic (Fallback)",
            });
        }

        if let Some(hwnd) = hwnd {
            apply_dwm_mica_fallback(hwnd, style);
        }

        Ok(Self {
            _dispatcher_queue_controller: dispatcher_queue_controller,
            controller: ActiveController::DwmOnly,
            _config: None,
            style,
            label: "DWM Mica (Fallback)",
        })
    }

    /// Switches the backdrop between light and dark mode at runtime.
    pub fn set_dark(&mut self, dark: bool, window: &Window) {
        let theme = if dark {
            SystemBackdropTheme::Dark
        } else {
            SystemBackdropTheme::Light
        };
        if let Some(config) = self._config.as_ref() {
            let _ = config.SetTheme(theme);
        }
        if let Some(hwnd) = window_hwnd(window) {
            apply_dark_dwm_chrome(hwnd);
            if matches!(self.controller, ActiveController::DwmOnly) {
                apply_dwm_mica_fallback(hwnd, self.style);
            }
        }
    }

    pub fn set_style(&mut self, style: MicaStyle, window: &Window) -> Result<()> {
        self.style = style;
        match &self.controller {
            ActiveController::Mica(mica) => {
                mica.SetKind(style.to_kind())?;
                self.label = style.label();
            }
            ActiveController::Acrylic(_) => {}
            ActiveController::DwmOnly => {
                if let Some(hwnd) = window_hwnd(window) {
                    apply_dwm_mica_fallback(hwnd, style);
                }
            }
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
        true
    }
}

fn exit_fullscreen_inner(app_window: &AppWindow) {
    let _ = app_window.SetPresenterByKind(AppWindowPresenterKind::Default);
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

fn apply_dark_dwm_chrome(hwnd: HWND) {
    unsafe {
        let dark = BOOL(if crate::theme::is_light() { 0 } else { 1 });
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const BOOL).cast::<c_void>(),
            size_of::<BOOL>() as u32,
        );

        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&round as *const i32).cast::<c_void>(),
            size_of::<i32>() as u32,
        );
    }
}

fn apply_dwm_mica_fallback(hwnd: HWND, style: MicaStyle) {
    let backdrop_type = match style {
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
