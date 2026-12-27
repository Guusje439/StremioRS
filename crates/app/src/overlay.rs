//! Windows Media Player-style translucent fullscreen controls backed by real
//! Windows 11 DWM Acrylic (`DWMSBT_TRANSIENTWINDOW`).
//!
//! The libmpv video surface is a child HWND, which always renders above the
//! WinUI 3 XAML content, so XAML controls can never overlay the video. These
//! popup windows stack above the video surface only while fullscreen:
//! - `StremioRsOverlayBar`: DWM Acrylic bottom control bar exposing every
//!   player setting (title, seek bar, timestamps, -10s / play-pause / +30s /
//!   next episode, mute, interactive volume slider, speed, audio tracks,
//!   subtitles including online Stremio addon subs, external player, exit).
//! - `StremioRsOverlayMenu`: DWM Acrylic floating popup menu anchored above
//!   Speed, Audio, or Subtitles with check marks, hover states, and wheel scroll.
//! - `StremioRsOverlayFlash`: layered per-pixel-alpha center play/pause flash.
//!
//! Everything here is confined to the UI thread: the windows are owned by the
//! main window, and every entry point runs on that same UI thread.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::time::{Duration, Instant};

use stremio_core_rs::Subtitle;
use windows::core::{Interface, Result, PCWSTR};
use windows::Win32::Foundation::{
    BOOL, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Brush, ID2D1Factory, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWINDOWATTRIBUTE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection, CreatedHDC, DeleteDC,
    DeleteObject, EndPaint, GetDC, InvalidateRect, ReleaseDC, SelectObject, UpdateWindow,
    AC_SRC_ALPHA, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ, PAINTSTRUCT, RGBQUAD, SRCCOPY,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmap, IWICImagingFactory,
    WICBitmapCacheOnDemand, WICBitmapLockRead,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, KillTimer, RegisterClassW,
    SetTimer, SetWindowPos, ShowWindow, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, HTTRANSPARENT,
    HWND_TOP, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE,
    ULW_ALPHA, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCHITTEST, WM_PAINT, WM_TIMER, WNDCLASSW, WNDPROC, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

const DWMWA_SYSTEMBACKDROP_TYPE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(38);
const DWMSBT_TRANSIENTWINDOW: i32 = 3; // Fallback if SetWindowCompositionAttribute unavailable
const DWMWCP_ROUND: i32 = 2;
const WCA_ACCENT_POLICY: i32 = 19;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: i32 = 4;
const ACCENT_FLAG_DRAW_ALL_BORDERS: i32 = 2;
const ACRYLIC_BAR_GRADIENT: u32 = 0xAA_18_12_10; // ABGR: ~67% smoked dark #101218
const ACRYLIC_MENU_GRADIENT: u32 = 0xBA_18_12_10; // ABGR: ~73% smoked dark #101218

#[repr(C)]
struct AccentPolicy {
    accent_state: i32,
    accent_flags: i32,
    gradient_color: u32,
    animation_id: i32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attribute: i32,
    data: *mut c_void,
    size_of_data: usize,
}

type SetWindowCompositionAttributeFn =
    unsafe extern "system" fn(HWND, *mut WindowCompositionAttribData) -> BOOL;

const BAR_CLASS: &str = "StremioRsOverlayBar";
const MENU_CLASS: &str = "StremioRsOverlayMenu";
const FLASH_CLASS: &str = "StremioRsOverlayFlash";
const FLASH_TIMER_ID: usize = 2;
const TIMER_MS: u32 = 16;

const BAR_HEIGHT_DIPS: f32 = 98.0;
const BAR_MAX_WIDTH_DIPS: f32 = 1120.0;
const BAR_BOTTOM_MARGIN_DIPS: f32 = 24.0;
const BAR_SIDE_MARGIN_DIPS: f32 = 28.0;

const MENU_PAD_Y_DIPS: f32 = 6.0;
const MENU_ROW_H_DIPS: f32 = 34.0;
const MENU_SEP_H_DIPS: f32 = 9.0;
const MENU_MAX_H_DIPS: f32 = 340.0;
const MENU_GAP_DIPS: f32 = 8.0;
const MENU_SPEED_W_DIPS: f32 = 170.0;
const MENU_TRACK_W_DIPS: f32 = 310.0;

const FLASH_SIZE_DIPS: f32 = 160.0;
const FLASH_HOLD: Duration = Duration::from_millis(350);
const FLASH_FADE: Duration = Duration::from_millis(300);

const GLYPH_FONT: &str = "Segoe Fluent Icons";
const TEXT_FONT: &str = "Segoe UI Variable";

const SPEED_OPTIONS: &[(f64, &str)] = &[
    (0.5, "0.5×"),
    (0.75, "0.75×"),
    (1.0, "1.0× (Normal)"),
    (1.25, "1.25×"),
    (1.5, "1.5×"),
    (2.0, "2.0×"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Back10,
    PlayPause,
    Fwd30,
    NextEpisode,
    Mute,
    Speed,
    Audio,
    Subtitles,
    External,
    ExitFullscreen,
}

impl Button {
    fn glyph(self, playing: bool, muted: bool) -> char {
        match self {
            Button::Back10 => '\u{ED3C}',
            Button::PlayPause => {
                if playing {
                    '\u{E769}'
                } else {
                    '\u{E768}'
                }
            }
            Button::Fwd30 => '\u{ED3D}',
            Button::NextEpisode => '\u{E893}',
            Button::Mute => {
                if muted {
                    '\u{E74F}'
                } else {
                    '\u{E767}'
                }
            }
            Button::Speed => ' ',
            Button::Audio => '\u{E8D6}',
            Button::Subtitles => '\u{E7F0}',
            Button::External => '\u{E8A7}',
            Button::ExitFullscreen => '\u{E73F}',
        }
    }

    fn menu_kind(self) -> Option<MenuKind> {
        match self {
            Button::Speed => Some(MenuKind::Speed),
            Button::Audio => Some(MenuKind::Audio),
            Button::Subtitles => Some(MenuKind::Subtitles),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuKind {
    Speed,
    Audio,
    Subtitles,
}

#[derive(Clone)]
enum MenuAction {
    None,
    SetSpeed(f64),
    SelectAudio(i64),
    SelectSub(Option<i64>),
    SelectExternalSub {
        url: String,
        title: String,
        lang: String,
    },
}

#[derive(Clone)]
enum MenuEntry {
    Item {
        label: String,
        checked: bool,
        enabled: bool,
        action: MenuAction,
    },
    Separator,
}

impl MenuEntry {
    fn height(&self, s: f32) -> f32 {
        match self {
            MenuEntry::Item { .. } => MENU_ROW_H_DIPS * s,
            MenuEntry::Separator => MENU_SEP_H_DIPS * s,
        }
    }
}

#[derive(Clone)]
struct Factories {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    wic: IWICImagingFactory,
}

impl Factories {
    unsafe fn create() -> Result<Self> {
        let mut raw: *mut core::ffi::c_void = std::ptr::null_mut();
        D2D1CreateFactory(
            D2D1_FACTORY_TYPE_SINGLE_THREADED,
            &ID2D1Factory::IID,
            std::ptr::null(),
            &mut raw,
        )?;
        let d2d: ID2D1Factory = std::mem::transmute(raw);
        let dwrite = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, &IDWriteFactory::IID)?
            .cast::<IDWriteFactory>()?;
        let wic: IWICImagingFactory = CoCreateInstance(
            &CLSID_WICImagingFactory,
            None::<windows::core::IUnknown>,
            CLSCTX_INPROC_SERVER,
        )?;
        Ok(Self { d2d, dwrite, wic })
    }
}

/// Rendering surface: D2D draws into a WIC bitmap whose pixels are copied into
/// a top-down 32bpp DIB selected into a memory DC. DWM Acrylic windows present
/// via `WM_PAINT` (`BitBlt` `SRCCOPY`), while the center flash uses
/// `UpdateLayeredWindow`.
struct Surface {
    hwnd: HWND,
    bitmap: IWICBitmap,
    target: ID2D1RenderTarget,
    mem_dc: CreatedHDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
    bits: usize,
    width: i32,
    height: i32,
}

impl Surface {
    unsafe fn create(factories: &Factories, hwnd: HWND, width: i32, height: i32) -> Result<Self> {
        let w = width.max(8);
        let h = height.max(8);
        let bitmap = factories.wic.CreateBitmap(
            w as u32,
            h as u32,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapCacheOnDemand,
        )?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let target = factories.d2d.CreateWicBitmapRenderTarget(&bitmap, &props)?;
        let screen = GetDC(HWND(0));
        let mem_dc = CreateCompatibleDC(screen);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down DIB matches WIC bitmap orientation
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [RGBQUAD::default(); 1],
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(
            screen,
            &bmi,
            DIB_RGB_COLORS,
            &mut bits,
            HANDLE::default(),
            0,
        )?;
        let old_obj = SelectObject(mem_dc, HGDIOBJ(dib.0));
        ReleaseDC(HWND(0), screen);
        Ok(Self {
            hwnd,
            bitmap,
            target,
            mem_dc,
            dib,
            old_obj,
            bits: bits as usize,
            width: w,
            height: h,
        })
    }

    unsafe fn destroy(self) {
        SelectObject(self.mem_dc, self.old_obj);
        let _ = DeleteObject(HGDIOBJ(self.dib.0));
        let _ = DeleteDC(self.mem_dc);
    }

    unsafe fn copy_wic_to_dib(&self) -> bool {
        let lock = match self
            .bitmap
            .Lock(std::ptr::null(), WICBitmapLockRead.0 as u32)
        {
            Ok(l) => l,
            Err(err) => {
                log_overlay_error(&format!("WICBitmap::Lock failed: {err}"));
                return false;
            }
        };
        let Ok(stride) = lock.GetStride() else {
            return false;
        };
        let mut size: u32 = 0;
        let mut data: *mut u8 = std::ptr::null_mut();
        if lock.GetDataPointer(&mut size, &mut data).is_err() || data.is_null() {
            return false;
        }
        let bytes = (stride as usize) * (self.height as usize);
        std::ptr::copy_nonoverlapping(data, self.bits as *mut u8, bytes.min(size as usize));
        true
    }

    /// Marks a DWM Acrylic popup surface dirty for `WM_PAINT` + `BitBlt(SRCCOPY)`.
    /// Call `flush_paint(hwnd)` strictly after releasing any `STATE` borrow.
    unsafe fn present_paint(&self) {
        if !self.copy_wic_to_dib() {
            return;
        }
        let _ = InvalidateRect(self.hwnd, std::ptr::null(), BOOL(0));
    }

    /// Presents a layered per-pixel-alpha surface via `UpdateLayeredWindow`.
    unsafe fn present_layered(&self) {
        if !self.copy_wic_to_dib() {
            return;
        }
        let blend = BLENDFUNCTION {
            BlendOp: 0, // AC_SRC_OVER
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let src = POINT { x: 0, y: 0 };
        let wnd_size = SIZE {
            cx: self.width,
            cy: self.height,
        };
        let ok = UpdateLayeredWindow(
            self.hwnd,
            HDC::default(),
            std::ptr::null(),
            &wnd_size,
            self.mem_dc,
            &src,
            0,
            &blend,
            ULW_ALPHA,
        );
        if !ok.as_bool() {
            let err = windows::core::Error::from_win32();
            log_overlay_error(&format!(
                "UpdateLayeredWindow failed ({}x{}): {err}",
                self.width, self.height
            ));
        }
    }
}

fn log_overlay_error(msg: &str) {
    tracing::warn!("overlay: {msg}");
    if let Ok(dir) = std::env::var("LOCALAPPDATA") {
        let path = std::path::Path::new(&dir)
            .join("StremioRS")
            .join("overlay-diagnostics.txt");
        let _ = std::fs::write(&path, format!("{msg}\n"));
    }
}

struct OverlayState {
    initialized: bool,
    parent: HWND,
    factories: Option<Factories>,
    bar: Option<Surface>,
    menu: Option<Surface>,
    flash: Option<Surface>,
    client: (i32, i32),
    scale: f32,
    bar_visible: bool,
    hover: Option<Button>,
    seek_hover: bool,
    vol_hover: bool,
    pressed: Option<Button>,
    dragging_seek: bool,
    drag_fraction: f32,
    dragging_volume: bool,
    pos: f64,
    dur: f64,
    playing: bool,
    muted: bool,
    volume: f64,
    speed: f64,
    drawn_pos_sec: u64,
    drawn_playing: bool,
    drawn_muted: bool,
    drawn_volume_pct: i32,
    drawn_speed_x100: i32,
    drawn_dur: f64,
    last_bar_input: Option<Instant>,
    flash_pause_glyph: bool,
    flash_start: Option<Instant>,
    flash_timer: bool,
    title: String,
    online_subs: Vec<Subtitle>,
    has_next_episode: bool,
    external_uri: Option<String>,
    exit_handler: Option<fn()>,
    next_episode_handler: Option<fn()>,
    menu_kind: Option<MenuKind>,
    menu_entries: Vec<MenuEntry>,
    menu_hover: Option<usize>,
    menu_scroll: f32,
    menu_content_h: f32,
    menu_anchor_x: i32,
    menu_anchor_right: i32,
}

impl OverlayState {
    const fn new() -> Self {
        Self {
            initialized: false,
            parent: HWND(0),
            factories: None,
            bar: None,
            menu: None,
            flash: None,
            client: (0, 0),
            scale: 1.0,
            bar_visible: false,
            hover: None,
            seek_hover: false,
            vol_hover: false,
            pressed: None,
            dragging_seek: false,
            drag_fraction: 0.0,
            dragging_volume: false,
            pos: 0.0,
            dur: 0.0,
            playing: false,
            muted: false,
            volume: 1.0,
            speed: 1.0,
            drawn_pos_sec: u64::MAX,
            drawn_playing: false,
            drawn_muted: false,
            drawn_volume_pct: -1,
            drawn_speed_x100: -1,
            drawn_dur: -1.0,
            last_bar_input: None,
            flash_pause_glyph: false,
            flash_start: None,
            flash_timer: false,
            title: String::new(),
            online_subs: Vec::new(),
            has_next_episode: false,
            external_uri: None,
            exit_handler: None,
            next_episode_handler: None,
            menu_kind: None,
            menu_entries: Vec::new(),
            menu_hover: None,
            menu_scroll: 0.0,
            menu_content_h: 0.0,
            menu_anchor_x: 0,
            menu_anchor_right: 0,
        }
    }
}

thread_local! {
    static STATE: RefCell<OverlayState> = RefCell::new(OverlayState::new());
}

struct BarLayout {
    seek_track: D2D_RECT_F,
    seek_hit: D2D_RECT_F,
    vol_track: D2D_RECT_F,
    vol_hit: D2D_RECT_F,
    elapsed: D2D_RECT_F,
    duration: D2D_RECT_F,
    title: D2D_RECT_F,
    buttons: Vec<(Button, D2D_RECT_F)>,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

fn in_rect(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

fn bar_layout(w: f32, h: f32, s: f32, has_next_episode: bool, has_external: bool) -> BarLayout {
    let margin = 20.0 * s;
    let time_w = 56.0 * s;
    let gap = 8.0 * s;
    let seek_y = 17.0 * s;
    let track_h = (3.0 * s).max(2.0);
    let elapsed = rect(margin, 8.0 * s, time_w, 20.0 * s);
    let duration = rect(w - margin - time_w, 8.0 * s, time_w, 20.0 * s);
    let track_x = margin + time_w + gap;
    let track_w = (w - 2.0 * track_x).max(10.0);
    let seek_track = rect(track_x, seek_y, track_w, track_h);
    let seek_hit = rect(
        seek_track.left,
        seek_track.top - 12.0 * s,
        track_w,
        track_h + 24.0 * s,
    );

    let btn = 36.0 * s;
    let play_sz = 40.0 * s;
    let spacing = 5.0 * s;
    let cy = h - 30.0 * s;

    // Right zone laid out right-to-left so all player settings are always accessible.
    let mut rx = w - margin;
    let mut buttons = Vec::with_capacity(10);

    let exit_r = rect(rx - btn, cy - btn / 2.0, btn, btn);
    rx = exit_r.left - spacing;
    buttons.push((Button::ExitFullscreen, exit_r));

    if has_external {
        let ext_r = rect(rx - btn, cy - btn / 2.0, btn, btn);
        rx = ext_r.left - spacing;
        buttons.push((Button::External, ext_r));
    }

    let sub_r = rect(rx - btn, cy - btn / 2.0, btn, btn);
    rx = sub_r.left - spacing;
    buttons.push((Button::Subtitles, sub_r));

    let audio_r = rect(rx - btn, cy - btn / 2.0, btn, btn);
    rx = audio_r.left - spacing;
    buttons.push((Button::Audio, audio_r));

    let speed_w = 46.0 * s;
    let speed_r = rect(rx - speed_w, cy - btn / 2.0, speed_w, btn);
    rx = speed_r.left - 8.0 * s;
    buttons.push((Button::Speed, speed_r));

    let vol_w = if w < 900.0 * s { 54.0 * s } else { 76.0 * s };
    let vol_track = rect(rx - vol_w, cy - track_h / 2.0, vol_w, track_h);
    let vol_hit = rect(
        vol_track.left - 4.0 * s,
        cy - 14.0 * s,
        vol_w + 8.0 * s,
        28.0 * s,
    );
    rx = vol_track.left - 6.0 * s;

    let mute_r = rect(rx - btn, cy - btn / 2.0, btn, btn);
    buttons.push((Button::Mute, mute_r));

    // Center transport cluster.
    let center_w = if has_next_episode {
        btn * 3.0 + play_sz + spacing * 3.0
    } else {
        btn * 2.0 + play_sz + spacing * 2.0
    };
    let ideal_x0 = (w - center_w) / 2.0;
    let max_x0 = (mute_r.left - 14.0 * s - center_w).max(margin);
    let x0 = ideal_x0.min(max_x0);

    let back_r = rect(x0, cy - btn / 2.0, btn, btn);
    let play_r = rect(back_r.right + spacing, cy - play_sz / 2.0, play_sz, play_sz);
    let fwd_r = rect(play_r.right + spacing, cy - btn / 2.0, btn, btn);
    buttons.push((Button::Back10, back_r));
    buttons.push((Button::PlayPause, play_r));
    buttons.push((Button::Fwd30, fwd_r));
    if has_next_episode {
        let next_r = rect(fwd_r.right + spacing, cy - btn / 2.0, btn, btn);
        buttons.push((Button::NextEpisode, next_r));
    }

    let title_w = (back_r.left - margin - 14.0 * s).max(0.0);
    let title = rect(margin, cy - 16.0 * s, title_w, 32.0 * s);

    BarLayout {
        seek_track,
        seek_hit,
        vol_track,
        vol_hit,
        elapsed,
        duration,
        title,
        buttons,
    }
}

fn button_rect(layout: &BarLayout, target: Button) -> Option<D2D_RECT_F> {
    layout
        .buttons
        .iter()
        .find(|(b, _)| *b == target)
        .map(|(_, r)| *r)
}

fn hit_test(layout: &BarLayout, x: f32, y: f32) -> Option<Button> {
    layout
        .buttons
        .iter()
        .find(|(_, r)| in_rect(r, x, y))
        .map(|(b, _)| *b)
}

fn color(r: f32, g: f32, b: f32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r,
        g,
        b,
        a: a.clamp(0.0, 1.0),
    }
}

fn argb(value: u32, alpha: f32) -> D2D1_COLOR_F {
    let a = ((value >> 24) & 0xFF) as f32 / 255.0;
    let r = ((value >> 16) & 0xFF) as f32 / 255.0;
    let g = ((value >> 8) & 0xFF) as f32 / 255.0;
    let b = (value & 0xFF) as f32 / 255.0;
    color(r, g, b, a * alpha)
}

fn format_time(seconds: f64) -> String {
    let total = seconds.max(0.0).floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{:02}:{:02}", m, s)
    } else {
        format!("{m}:{:02}", s)
    }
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

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn solid(rt: &ID2D1RenderTarget, c: &D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush> {
    rt.CreateSolidColorBrush(c, std::ptr::null())
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_text(
    factories: &Factories,
    rt: &ID2D1RenderTarget,
    text: &str,
    layout_rect: D2D_RECT_F,
    size: f32,
    family: &str,
    c: D2D1_COLOR_F,
    center: bool,
    right_align: bool,
    semibold: bool,
) -> Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let family_wide = wide_null(family);
    // DirectWrite requires a non-null locale pointer; empty string selects user default locale.
    let locale_wide = wide_null("");
    let weight = if semibold {
        DWRITE_FONT_WEIGHT_SEMI_BOLD
    } else {
        DWRITE_FONT_WEIGHT_NORMAL
    };
    let format: IDWriteTextFormat = factories.dwrite.CreateTextFormat(
        PCWSTR(family_wide.as_ptr()),
        None::<IDWriteFontCollection>,
        weight,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        size,
        PCWSTR(locale_wide.as_ptr()),
    )?;
    let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    if center {
        format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
    } else if right_align {
        format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?;
    }
    format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
    let brush = solid(rt, &c)?.cast::<ID2D1Brush>()?;
    rt.DrawText(
        &wide,
        &format,
        &layout_rect,
        &brush,
        D2D1_DRAW_TEXT_OPTIONS_NONE,
        DWRITE_MEASURING_MODE_NATURAL,
    );
    Ok(())
}

unsafe fn draw_bar(st: &OverlayState, surface: &Surface, factories: &Factories) -> Result<()> {
    let rt = &surface.target;
    let w = surface.width as f32;
    let h = surface.height as f32;
    let s = st.scale;
    let layout = bar_layout(w, h, s, st.has_next_episode, st.external_uri.is_some());

    rt.BeginDraw();
    // Transparent base so Windows 11 DWM Acrylic blur shows through.
    rt.Clear(&color(0.0, 0.0, 0.0, 0.0));
    let draw_result = draw_bar_contents(st, w, h, s, &layout, rt, factories);
    let end_result = rt.EndDraw(std::ptr::null_mut(), std::ptr::null_mut());
    draw_result?;
    end_result
}

unsafe fn draw_bar_contents(
    st: &OverlayState,
    w: f32,
    h: f32,
    s: f32,
    layout: &BarLayout,
    rt: &ID2D1RenderTarget,
    factories: &Factories,
) -> Result<()> {
    let _ = (w, h);
    // Seek bar track, accent fill, hover/drag thumb knob.
    let fraction = if st.dragging_seek {
        st.drag_fraction
    } else if st.dur > 0.0 {
        (st.pos / st.dur).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let track = &layout.seek_track;
    let track_r = (track.bottom - track.top) / 2.0;
    let track_brush = solid(rt, &color(1.0, 1.0, 1.0, 0.28))?.cast::<ID2D1Brush>()?;
    rt.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: *track,
            radiusX: track_r,
            radiusY: track_r,
        },
        &track_brush,
    );
    let accent = argb(crate::theme::accent(), 1.0);
    let fill_w = (track.right - track.left) * fraction;
    if fill_w > 0.5 {
        let fill_brush = solid(rt, &accent)?.cast::<ID2D1Brush>()?;
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: rect(track.left, track.top, fill_w, track.bottom - track.top),
                radiusX: track_r,
                radiusY: track_r,
            },
            &fill_brush,
        );
    }
    let kr = if st.seek_hover || st.dragging_seek {
        6.0 * s
    } else {
        4.5 * s
    };
    let knob = solid(rt, &color(1.0, 1.0, 1.0, 0.96))?.cast::<ID2D1Brush>()?;
    rt.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: track.left + fill_w,
                y: (track.top + track.bottom) / 2.0,
            },
            radiusX: kr,
            radiusY: kr,
        },
        &knob,
    );

    // Elapsed / duration labels.
    let shown_pos = if st.dragging_seek {
        st.drag_fraction as f64 * st.dur
    } else {
        st.pos
    };
    let time_color = color(1.0, 1.0, 1.0, 0.92);
    draw_text(
        factories,
        rt,
        &format_time(shown_pos),
        layout.elapsed,
        12.0 * s,
        TEXT_FONT,
        time_color,
        false,
        false,
        false,
    )?;
    draw_text(
        factories,
        rt,
        &format_time(st.dur),
        layout.duration,
        12.0 * s,
        TEXT_FONT,
        time_color,
        false,
        true,
        false,
    )?;

    // Left-aligned media title truncated to fit cleanly before center controls.
    let title_w = layout.title.right - layout.title.left;
    if !st.title.is_empty() && title_w > 40.0 * s {
        let max_chars = (title_w / (7.2 * s)).floor() as usize;
        let label = truncate_chars(&st.title, max_chars.max(4));
        draw_text(
            factories,
            rt,
            &label,
            layout.title,
            13.5 * s,
            TEXT_FONT,
            color(1.0, 1.0, 1.0, 0.95),
            false,
            false,
            true,
        )?;
    }

    // Volume slider (track + accent fill + thumb knob).
    let vol_frac = if st.muted {
        0.0
    } else {
        st.volume.clamp(0.0, 1.0) as f32
    };
    let vtrack = &layout.vol_track;
    let vr = (vtrack.bottom - vtrack.top) / 2.0;
    rt.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: *vtrack,
            radiusX: vr,
            radiusY: vr,
        },
        &track_brush,
    );
    let vfill_w = (vtrack.right - vtrack.left) * vol_frac;
    if vfill_w > 0.5 {
        let fill_brush = solid(rt, &accent)?.cast::<ID2D1Brush>()?;
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: rect(vtrack.left, vtrack.top, vfill_w, vtrack.bottom - vtrack.top),
                radiusX: vr,
                radiusY: vr,
            },
            &fill_brush,
        );
    }
    let vkr = if st.vol_hover || st.dragging_volume {
        5.5 * s
    } else {
        4.0 * s
    };
    rt.FillEllipse(
        &D2D1_ELLIPSE {
            point: D2D_POINT_2F {
                x: vtrack.left + vfill_w,
                y: (vtrack.top + vtrack.bottom) / 2.0,
            },
            radiusX: vkr,
            radiusY: vkr,
        },
        &knob,
    );

    // Transport and settings buttons.
    for (button, brect) in &layout.buttons {
        let hovered = st.hover == Some(*button);
        let pressed = st.pressed == Some(*button);
        let menu_active = button.menu_kind().is_some() && button.menu_kind() == st.menu_kind;

        if *button == Button::PlayPause {
            let cx = (brect.left + brect.right) / 2.0;
            let cy = (brect.top + brect.bottom) / 2.0;
            let r = (brect.right - brect.left) / 2.0;
            let disc = solid(rt, &accent)?.cast::<ID2D1Brush>()?;
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F { x: cx, y: cy },
                    radiusX: r,
                    radiusY: r,
                },
                &disc,
            );
            if hovered || pressed {
                let ov = solid(rt, &color(1.0, 1.0, 1.0, if pressed { 0.20 } else { 0.12 }))?
                    .cast::<ID2D1Brush>()?;
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x: cx, y: cy },
                        radiusX: r,
                        radiusY: r,
                    },
                    &ov,
                );
            }
        } else if hovered || pressed || menu_active {
            let bg_alpha = if pressed {
                0.22
            } else if menu_active {
                0.18
            } else {
                0.11
            };
            let bg = solid(rt, &color(1.0, 1.0, 1.0, bg_alpha))?.cast::<ID2D1Brush>()?;
            let rr = 7.0 * s;
            rt.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: *brect,
                    radiusX: rr,
                    radiusY: rr,
                },
                &bg,
            );
        }

        if *button == Button::Speed {
            draw_text(
                factories,
                rt,
                &format_speed(st.speed),
                *brect,
                12.0 * s,
                TEXT_FONT,
                color(1.0, 1.0, 1.0, 0.96),
                true,
                false,
                true,
            )?;
        } else {
            let glyph_size = if *button == Button::PlayPause {
                18.0 * s
            } else {
                16.0 * s
            };
            draw_text(
                factories,
                rt,
                &button.glyph(st.playing, st.muted).to_string(),
                *brect,
                glyph_size,
                GLYPH_FONT,
                color(1.0, 1.0, 1.0, 0.96),
                true,
                false,
                false,
            )?;
        }
    }

    Ok(())
}

unsafe fn draw_menu(st: &OverlayState, surface: &Surface, factories: &Factories) -> Result<()> {
    let rt = &surface.target;
    let w = surface.width as f32;
    let h = surface.height as f32;
    let s = st.scale;

    rt.BeginDraw();
    // Transparent base so Windows 11 DWM Acrylic blur shows through.
    rt.Clear(&color(0.0, 0.0, 0.0, 0.0));
    let draw_result = draw_menu_contents(st, w, h, s, rt, factories);
    let end_result = rt.EndDraw(std::ptr::null_mut(), std::ptr::null_mut());
    draw_result?;
    end_result
}

unsafe fn draw_menu_contents(
    st: &OverlayState,
    w: f32,
    h: f32,
    s: f32,
    rt: &ID2D1RenderTarget,
    factories: &Factories,
) -> Result<()> {
    let clip_rect = rect(
        0.0,
        MENU_PAD_Y_DIPS * s,
        w,
        (h - 2.0 * MENU_PAD_Y_DIPS * s).max(0.0),
    );
    let mut y = MENU_PAD_Y_DIPS * s - st.menu_scroll;
    let pad_x = 6.0 * s;
    let max_chars = ((w - 48.0 * s) / (6.8 * s)).floor().max(8.0) as usize;
    let scrollable = st.menu_content_h > h + 0.5;
    let row_right_pad = if scrollable { 12.0 * s } else { pad_x };

    rt.PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    let rows_result = (|| -> Result<()> {
        for (idx, entry) in st.menu_entries.iter().enumerate() {
            let eh = entry.height(s);
            let row_top = y;
            let row_bot = y + eh;
            y = row_bot;

            if row_bot < clip_rect.top || row_top > clip_rect.bottom {
                continue;
            }

            match entry {
                MenuEntry::Separator => {
                    let sy = (row_top + row_bot) / 2.0;
                    let sep = solid(rt, &color(1.0, 1.0, 1.0, 0.14))?.cast::<ID2D1Brush>()?;
                    rt.FillRectangle(&rect(12.0 * s, sy, (w - 24.0 * s).max(0.0), 1.0), &sep);
                }
                MenuEntry::Item {
                    label,
                    checked,
                    enabled,
                    ..
                } => {
                    let hovered = *enabled && st.menu_hover == Some(idx);
                    if hovered || *checked {
                        let bg_alpha = if hovered { 0.13 } else { 0.08 };
                        let bg =
                            solid(rt, &color(1.0, 1.0, 1.0, bg_alpha))?.cast::<ID2D1Brush>()?;
                        let rr = 6.0 * s;
                        rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: rect(
                                    pad_x,
                                    row_top + 2.0 * s,
                                    (w - pad_x - row_right_pad).max(0.0),
                                    (eh - 4.0 * s).max(0.0),
                                ),
                                radiusX: rr,
                                radiusY: rr,
                            },
                            &bg,
                        );
                    }

                    let fg = if !*enabled {
                        color(1.0, 1.0, 1.0, 0.45)
                    } else {
                        color(1.0, 1.0, 1.0, 0.96)
                    };

                    if *checked {
                        draw_text(
                            factories,
                            rt,
                            "\u{E73E}",
                            rect(pad_x + 4.0 * s, row_top, 24.0 * s, eh),
                            12.0 * s,
                            GLYPH_FONT,
                            fg,
                            true,
                            false,
                            false,
                        )?;
                    }

                    let text_x = pad_x + 30.0 * s;
                    let text_w = (w - text_x - row_right_pad - 6.0 * s).max(0.0);
                    let shown = truncate_chars(label, max_chars);
                    draw_text(
                        factories,
                        rt,
                        &shown,
                        rect(text_x, row_top, text_w, eh),
                        12.5 * s,
                        TEXT_FONT,
                        fg,
                        false,
                        false,
                        *checked,
                    )?;
                }
            }
        }
        Ok(())
    })();
    rt.PopAxisAlignedClip();
    rows_result?;

    // Slim scroll thumb when items exceed max height.
    if scrollable {
        let track_top = MENU_PAD_Y_DIPS * s;
        let track_h = (h - 2.0 * track_top).max(16.0);
        let ratio = (h / st.menu_content_h).clamp(0.12, 1.0);
        let thumb_h = (track_h * ratio).max(20.0 * s);
        let max_scroll = (st.menu_content_h - h).max(1.0);
        let frac = (st.menu_scroll / max_scroll).clamp(0.0, 1.0);
        let thumb_y = track_top + (track_h - thumb_h) * frac;
        let tw = (3.5 * s).max(2.0);
        let thumb = solid(rt, &color(1.0, 1.0, 1.0, 0.36))?.cast::<ID2D1Brush>()?;
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: rect(w - tw - 4.0 * s, thumb_y, tw, thumb_h),
                radiusX: tw / 2.0,
                radiusY: tw / 2.0,
            },
            &thumb,
        );
    }

    Ok(())
}

unsafe fn draw_flash(
    st: &OverlayState,
    surface: &Surface,
    factories: &Factories,
    alpha: f32,
) -> Result<()> {
    let rt = &surface.target;
    let w = surface.width as f32;
    let h = surface.height as f32;
    let s = st.scale;

    rt.BeginDraw();
    rt.Clear(&color(0.0, 0.0, 0.0, 0.0));
    let draw_result = (|| -> Result<()> {
        let disc = solid(rt, &color(0.0, 0.0, 0.0, 0.42 * alpha))?.cast::<ID2D1Brush>()?;
        let r = 62.0 * s;
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: D2D_POINT_2F {
                    x: w / 2.0,
                    y: h / 2.0,
                },
                radiusX: r,
                radiusY: r,
            },
            &disc,
        );
        let glyph = if st.flash_pause_glyph {
            '\u{E769}'
        } else {
            '\u{E768}'
        };
        draw_text(
            factories,
            rt,
            &glyph.to_string(),
            rect(0.0, 0.0, w, h),
            54.0 * s,
            GLYPH_FONT,
            color(1.0, 1.0, 1.0, 0.96 * alpha),
            true,
            false,
            false,
        )
    })();
    let end_result = rt.EndDraw(std::ptr::null_mut(), std::ptr::null_mut());
    draw_result?;
    end_result
}

fn flush_paint(hwnd: HWND) {
    if hwnd.0 != 0 {
        unsafe {
            let _ = UpdateWindow(hwnd);
        }
    }
}

fn present_bar(st: &OverlayState) -> HWND {
    let (Some(surface), Some(factories)) = (st.bar.as_ref(), st.factories.as_ref()) else {
        return HWND(0);
    };
    unsafe {
        match draw_bar(st, surface, factories) {
            Ok(()) => {
                surface.present_paint();
                surface.hwnd
            }
            Err(err) => {
                log_overlay_error(&format!("draw_bar failed: {err}"));
                HWND(0)
            }
        }
    }
}

fn present_menu(st: &OverlayState) -> HWND {
    let (Some(surface), Some(factories)) = (st.menu.as_ref(), st.factories.as_ref()) else {
        return HWND(0);
    };
    unsafe {
        match draw_menu(st, surface, factories) {
            Ok(()) => {
                surface.present_paint();
                surface.hwnd
            }
            Err(err) => {
                log_overlay_error(&format!("draw_menu failed: {err}"));
                HWND(0)
            }
        }
    }
}

fn present_flash(st: &OverlayState, alpha: f32) {
    let (Some(surface), Some(factories)) = (st.flash.as_ref(), st.factories.as_ref()) else {
        return;
    };
    if alpha <= 0.003 {
        return;
    }
    unsafe {
        match draw_flash(st, surface, factories, alpha) {
            Ok(()) => surface.present_layered(),
            Err(err) => log_overlay_error(&format!("draw_flash failed: {err}")),
        }
    }
}

fn client_metrics(parent: HWND) -> (i32, i32, f32) {
    unsafe {
        let mut rc = RECT::default();
        let (mut cw, mut ch) = (0, 0);
        if GetClientRect(parent, &mut rc).as_bool() {
            cw = rc.right - rc.left;
            ch = rc.bottom - rc.top;
        }
        let dpi = GetDpiForWindow(parent);
        let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
        (cw.max(8), ch.max(8), scale)
    }
}

fn bar_pixel_dims(cw: i32, s: f32) -> (i32, i32) {
    let side_margin = (BAR_SIDE_MARGIN_DIPS * s * 2.0) as i32;
    let max_w = (BAR_MAX_WIDTH_DIPS * s) as i32;
    let bar_w = (cw - side_margin).clamp(360, max_w.max(360));
    let bar_h = ((BAR_HEIGHT_DIPS * s) as i32).max(8);
    (bar_w, bar_h)
}

fn bar_origin_client(st: &OverlayState) -> (i32, i32, i32, i32) {
    let (cw, ch) = st.client;
    let (bar_w, bar_h) = bar_pixel_dims(cw, st.scale);
    let bottom_margin = (BAR_BOTTOM_MARGIN_DIPS * st.scale) as i32;
    ((cw - bar_w) / 2, ch - bar_h - bottom_margin, bar_w, bar_h)
}

fn position_windows(st: &OverlayState) {
    let (cw, ch) = st.client;
    let s = st.scale;
    let (bx, by, bar_w, bar_h) = bar_origin_client(st);
    let flash_size = (FLASH_SIZE_DIPS * s) as i32;

    let mut bar_pt = POINT { x: bx, y: by };
    let mut flash_pt = POINT {
        x: (cw - flash_size) / 2,
        y: (ch - flash_size) / 2,
    };
    unsafe {
        let _ = ClientToScreen(st.parent, &mut bar_pt);
        let _ = ClientToScreen(st.parent, &mut flash_pt);
        if let Some(bar) = st.bar.as_ref() {
            let _ = SetWindowPos(
                bar.hwnd,
                HWND_TOP,
                bar_pt.x,
                bar_pt.y,
                bar_w,
                bar_h,
                SWP_NOACTIVATE,
            );
        }
        if let Some(flash) = st.flash.as_ref() {
            let _ = SetWindowPos(
                flash.hwnd,
                HWND_TOP,
                flash_pt.x,
                flash_pt.y,
                flash_size,
                flash_size,
                SWP_NOACTIVATE,
            );
        }
    }
    if st.menu_kind.is_some() {
        position_menu(st);
    }
}

fn position_menu(st: &OverlayState) {
    let (Some(menu), Some(kind)) = (st.menu.as_ref(), st.menu_kind) else {
        return;
    };
    let (cw, _ch) = st.client;
    let s = st.scale;
    let (_bx, by, _bw, _bh) = bar_origin_client(st);
    let menu_w = menu.width;
    let menu_h = menu.height;
    let gap = (MENU_GAP_DIPS * s) as i32;
    let pad = (12.0 * s) as i32;
    let desired_x = match kind {
        MenuKind::Speed => {
            st.menu_anchor_x - (menu_w - (st.menu_anchor_right - st.menu_anchor_x)) / 2
        }
        MenuKind::Audio | MenuKind::Subtitles => st.menu_anchor_right - menu_w,
    };
    let mx = desired_x.clamp(pad, (cw - menu_w - pad).max(pad));
    let my = (by - gap - menu_h).max(pad);
    let mut pt = POINT { x: mx, y: my };
    unsafe {
        let _ = ClientToScreen(st.parent, &mut pt);
        let _ = SetWindowPos(
            menu.hwnd,
            HWND_TOP,
            pt.x,
            pt.y,
            menu_w,
            menu_h,
            SWP_NOACTIVATE,
        );
    }
}

unsafe fn apply_dwm_acrylic(hwnd: HWND, gradient_color: u32) {
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    let dark = BOOL(1);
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

    // DWMSBT_TRANSIENTWINDOW renders flat gray on WS_EX_NOACTIVATE popups; use
    // SetWindowCompositionAttribute (ACCENT_ENABLE_ACRYLICBLURBEHIND) for live blur.
    let mut applied = false;
    let user32_name = wide_null("user32.dll");
    if let Ok(user32) = GetModuleHandleW(PCWSTR(user32_name.as_ptr())) {
        if let Some(proc_addr) = GetProcAddress(user32, "SetWindowCompositionAttribute") {
            let set_wca: SetWindowCompositionAttributeFn = std::mem::transmute(proc_addr);
            let mut policy = AccentPolicy {
                accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
                accent_flags: ACCENT_FLAG_DRAW_ALL_BORDERS,
                gradient_color,
                animation_id: 0,
            };
            let mut data = WindowCompositionAttribData {
                attribute: WCA_ACCENT_POLICY,
                data: (&mut policy as *mut AccentPolicy).cast::<c_void>(),
                size_of_data: size_of::<AccentPolicy>(),
            };
            applied = set_wca(hwnd, &mut data).as_bool();
        }
    }

    if !applied {
        let acrylic = DWMSBT_TRANSIENTWINDOW;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&acrylic as *const i32).cast::<c_void>(),
            size_of::<i32>() as u32,
        );
    }
}

unsafe fn register_class(hinstance: HINSTANCE, name: &str, proc: WNDPROC) {
    let class_name = wide_null(name);
    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: proc,
        hInstance: hinstance,
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    let _ = RegisterClassW(&wc);
}

unsafe fn create_acrylic_popup(
    hinstance: HINSTANCE,
    class: &str,
    owner: HWND,
    gradient_color: u32,
) -> HWND {
    let class_w = wide_null(class);
    let hwnd = CreateWindowExW(
        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
        PCWSTR(class_w.as_ptr()),
        PCWSTR::default(),
        WS_POPUP,
        0,
        0,
        8,
        8,
        owner,
        None,
        hinstance,
        std::ptr::null(),
    );
    if hwnd.0 != 0 {
        apply_dwm_acrylic(hwnd, gradient_color);
    }
    hwnd
}

unsafe fn create_layered_popup(hinstance: HINSTANCE, class: &str, owner: HWND) -> HWND {
    let class_w = wide_null(class);
    CreateWindowExW(
        WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
        PCWSTR(class_w.as_ptr()),
        PCWSTR::default(),
        WS_POPUP,
        0,
        0,
        8,
        8,
        owner,
        None,
        hinstance,
        std::ptr::null(),
    )
}

fn build_menu_entries(st: &OverlayState, kind: MenuKind) -> Vec<MenuEntry> {
    match kind {
        MenuKind::Speed => {
            let current = crate::player::speed();
            SPEED_OPTIONS
                .iter()
                .map(|(val, label)| MenuEntry::Item {
                    label: (*label).to_string(),
                    checked: (current - *val).abs() < 0.01,
                    enabled: true,
                    action: MenuAction::SetSpeed(*val),
                })
                .collect()
        }
        MenuKind::Audio => {
            let tracks = crate::player::audio_tracks();
            if tracks.is_empty() {
                vec![MenuEntry::Item {
                    label: "No audio tracks available yet".to_string(),
                    checked: false,
                    enabled: false,
                    action: MenuAction::None,
                }]
            } else {
                tracks
                    .into_iter()
                    .map(|t| MenuEntry::Item {
                        label: t.label,
                        checked: t.selected,
                        enabled: true,
                        action: MenuAction::SelectAudio(t.id),
                    })
                    .collect()
            }
        }
        MenuKind::Subtitles => {
            let tracks = crate::player::subtitle_tracks();
            let active_ext = crate::player::active_external_subtitle_url();
            let any_active = tracks.iter().any(|t| t.selected) || active_ext.is_some();

            let mut entries = Vec::new();
            entries.push(MenuEntry::Item {
                label: "Off".to_string(),
                checked: !any_active,
                enabled: true,
                action: MenuAction::SelectSub(None),
            });

            for t in &tracks {
                entries.push(MenuEntry::Item {
                    label: t.label.clone(),
                    checked: t.selected && active_ext.is_none(),
                    enabled: true,
                    action: MenuAction::SelectSub(Some(t.id)),
                });
            }

            if !st.online_subs.is_empty() {
                entries.push(MenuEntry::Separator);
                let mut per_lang: HashMap<String, usize> = HashMap::new();
                let mut added = 0usize;
                for sub in &st.online_subs {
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
                    entries.push(MenuEntry::Item {
                        label: label.clone(),
                        checked: active_ext.as_deref() == Some(sub.url.as_str()),
                        enabled: true,
                        action: MenuAction::SelectExternalSub {
                            url: sub.url.clone(),
                            title: label,
                            lang: sub.lang.clone(),
                        },
                    });
                    added += 1;
                    if added >= 24 {
                        break;
                    }
                }
            }
            entries
        }
    }
}

fn menu_total_height(entries: &[MenuEntry], s: f32) -> f32 {
    let inner: f32 = entries.iter().map(|e| e.height(s)).sum();
    inner + 2.0 * MENU_PAD_Y_DIPS * s
}

fn toggle_menu(kind: MenuKind, anchor_rect: D2D_RECT_F) {
    let mut show_hwnd = HWND(0);
    let mut hide_hwnd = HWND(0);
    let mut bar_flush = HWND(0);
    let mut menu_flush = HWND(0);
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if st.menu_kind == Some(kind) {
            st.menu_kind = None;
            st.menu_entries.clear();
            st.menu_hover = None;
            st.menu_scroll = 0.0;
            hide_hwnd = st.menu.as_ref().map(|m| m.hwnd).unwrap_or(HWND(0));
            bar_flush = present_bar(&st);
            return;
        }
        let Some(factories) = st.factories.clone() else {
            return;
        };
        let menu_hwnd = match st.menu.as_ref() {
            Some(m) => m.hwnd,
            None => return,
        };
        let entries = build_menu_entries(&st, kind);
        let scale = st.scale;
        let content_h = menu_total_height(&entries, scale);
        let view_h = content_h.min(MENU_MAX_H_DIPS * scale).ceil() as i32;
        let width_dips = match kind {
            MenuKind::Speed => MENU_SPEED_W_DIPS,
            MenuKind::Audio | MenuKind::Subtitles => MENU_TRACK_W_DIPS,
        };
        let menu_w = (width_dips * scale).ceil() as i32;
        let menu_h = view_h.max((MENU_ROW_H_DIPS * scale).ceil() as i32);

        if let Some(old) = st.menu.take() {
            unsafe { old.destroy() };
        }
        if let Ok(surface) = unsafe { Surface::create(&factories, menu_hwnd, menu_w, menu_h) } {
            st.menu = Some(surface);
        } else {
            return;
        }

        let (bx, _by, _bw, _bh) = bar_origin_client(&st);
        st.menu_anchor_x = bx + anchor_rect.left.round() as i32;
        st.menu_anchor_right = bx + anchor_rect.right.round() as i32;
        st.menu_kind = Some(kind);
        st.menu_entries = entries;
        st.menu_hover = None;
        st.menu_scroll = 0.0;
        st.menu_content_h = content_h;
        st.last_bar_input = Some(Instant::now());
        position_menu(&st);
        menu_flush = present_menu(&st);
        bar_flush = present_bar(&st);
        show_hwnd = menu_hwnd;
    });
    unsafe {
        if hide_hwnd.0 != 0 {
            let _ = ShowWindow(hide_hwnd, SW_HIDE);
        }
        if show_hwnd.0 != 0 {
            let _ = ShowWindow(show_hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                show_hwnd,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
    flush_paint(menu_flush);
    flush_paint(bar_flush);
}

fn hide_menu_inner() -> bool {
    let mut hide_hwnd = HWND(0);
    let mut bar_flush = HWND(0);
    let was_open = STATE.with(|s| {
        let mut st = s.borrow_mut();
        if st.menu_kind.is_none() {
            return false;
        }
        st.menu_kind = None;
        st.menu_entries.clear();
        st.menu_hover = None;
        st.menu_scroll = 0.0;
        st.menu_content_h = 0.0;
        hide_hwnd = st.menu.as_ref().map(|m| m.hwnd).unwrap_or(HWND(0));
        bar_flush = present_bar(&st);
        true
    });
    if hide_hwnd.0 != 0 {
        unsafe {
            let _ = ShowWindow(hide_hwnd, SW_HIDE);
        }
    }
    flush_paint(bar_flush);
    was_open
}

/// Closes the floating Speed / Audio / Subtitles popup menu if open.
pub fn close_menu_if_open() -> bool {
    hide_menu_inner()
}

/// Returns whether a fullscreen popup menu is currently open (keeps the control bar visible).
pub fn is_menu_open() -> bool {
    STATE.with(|s| s.borrow().menu_kind.is_some())
}

/// Registers the exit-fullscreen callback invoked by the overlay bar button.
pub fn set_exit_fullscreen_handler(handler: fn()) {
    STATE.with(|s| s.borrow_mut().exit_handler = Some(handler));
}

/// Registers the next-episode callback invoked by the overlay bar button.
pub fn set_next_episode_handler(handler: fn()) {
    STATE.with(|s| s.borrow_mut().next_episode_handler = Some(handler));
}

/// Sets the media title, online Stremio addon subtitles, Next Episode availability,
/// and external player URI used by the fullscreen overlay bar and popup menus.
pub fn set_player_context(
    title: &str,
    online_subs: Vec<Subtitle>,
    has_next_episode: bool,
    external_uri: Option<String>,
) {
    let mut bar_flush = HWND(0);
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        let changed = st.title != title
            || st.has_next_episode != has_next_episode
            || st.external_uri != external_uri;
        st.title = title.to_string();
        st.online_subs = online_subs;
        st.has_next_episode = has_next_episode;
        st.external_uri = external_uri;
        if changed && st.initialized && st.bar_visible {
            bar_flush = present_bar(&st);
        }
    });
    flush_paint(bar_flush);
}

/// Updates only the displayed title on the fullscreen control bar.
pub fn set_title(title: &str) {
    let mut bar_flush = HWND(0);
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if st.title == title {
            return;
        }
        st.title = title.to_string();
        if st.initialized && st.bar_visible {
            bar_flush = present_bar(&st);
        }
    });
    flush_paint(bar_flush);
}

/// Creates the overlay windows and rendering surfaces on first use.
pub fn ensure_created(parent: HWND) {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if st.initialized {
            st.parent = parent;
            return;
        }
        unsafe {
            let Ok(factories) = Factories::create() else {
                tracing::warn!("overlay: failed to create D2D/DWrite/WIC factories");
                return;
            };
            let hinstance = GetModuleHandleW(PCWSTR::default()).unwrap_or_default();
            register_class(hinstance, BAR_CLASS, Some(bar_wndproc));
            register_class(hinstance, MENU_CLASS, Some(menu_wndproc));
            register_class(hinstance, FLASH_CLASS, Some(flash_wndproc));
            let bar_hwnd = create_acrylic_popup(hinstance, BAR_CLASS, parent, ACRYLIC_BAR_GRADIENT);
            let menu_hwnd =
                create_acrylic_popup(hinstance, MENU_CLASS, parent, ACRYLIC_MENU_GRADIENT);
            let flash_hwnd = create_layered_popup(hinstance, FLASH_CLASS, parent);
            if bar_hwnd.0 == 0 || menu_hwnd.0 == 0 || flash_hwnd.0 == 0 {
                tracing::warn!("overlay: failed to create overlay windows");
                return;
            }
            let (cw, ch, scale) = client_metrics(parent);
            let (bar_w, bar_h) = bar_pixel_dims(cw, scale);
            let flash_size = ((FLASH_SIZE_DIPS * scale) as i32).max(8);
            let (Ok(bar), Ok(menu), Ok(flash)) = (
                Surface::create(&factories, bar_hwnd, bar_w, bar_h),
                Surface::create(
                    &factories,
                    menu_hwnd,
                    (MENU_SPEED_W_DIPS * scale) as i32,
                    64,
                ),
                Surface::create(&factories, flash_hwnd, flash_size, flash_size),
            ) else {
                tracing::warn!("overlay: failed to create rendering surfaces");
                return;
            };
            st.factories = Some(factories);
            st.bar = Some(bar);
            st.menu = Some(menu);
            st.flash = Some(flash);
            st.parent = parent;
            st.client = (cw, ch);
            st.scale = scale;
            st.initialized = true;
            position_windows(&st);
        }
    });
}

/// Repositions the overlay windows to the parent client area and recreates
/// rendering surfaces when the pixel dimensions or DPI changed.
pub fn sync_to_client_area() {
    let mut bar_flush = HWND(0);
    let mut menu_flush = HWND(0);
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if !st.initialized {
            return;
        }
        let (cw, ch, scale) = client_metrics(st.parent);
        if (cw, ch) == st.client && (scale - st.scale).abs() < 0.01 {
            position_windows(&st);
            return;
        }
        st.client = (cw, ch);
        st.scale = scale;
        let (bar_w, bar_h) = bar_pixel_dims(cw, scale);
        let flash_size = ((FLASH_SIZE_DIPS * scale) as i32).max(8);
        let bar_size_changed = st
            .bar
            .as_ref()
            .map(|b| b.width != bar_w || b.height != bar_h)
            .unwrap_or(false);
        let flash_size_changed = st
            .flash
            .as_ref()
            .map(|f| f.width != flash_size || f.height != flash_size)
            .unwrap_or(false);
        if bar_size_changed || flash_size_changed {
            if let Some(factories) = st.factories.clone() {
                unsafe {
                    if bar_size_changed {
                        if let Some(old) = st.bar.take() {
                            let hwnd = old.hwnd;
                            old.destroy();
                            if let Ok(surface) = Surface::create(&factories, hwnd, bar_w, bar_h) {
                                st.bar = Some(surface);
                            }
                        }
                    }
                    if flash_size_changed {
                        if let Some(old) = st.flash.take() {
                            let hwnd = old.hwnd;
                            old.destroy();
                            if let Ok(surface) =
                                Surface::create(&factories, hwnd, flash_size, flash_size)
                            {
                                st.flash = Some(surface);
                            }
                        }
                    }
                }
            }
        }
        position_windows(&st);
        if st.bar_visible {
            bar_flush = present_bar(&st);
        }
        if st.menu_kind.is_some() {
            menu_flush = present_menu(&st);
        }
        if st.flash_start.is_some() {
            present_flash(&st, 1.0);
        }
    });
    flush_paint(bar_flush);
    flush_paint(menu_flush);
}

/// Shows or hides the DWM Acrylic control bar cleanly (keeping it open while a
/// popup menu is active).
pub fn set_bar_visible(visible: bool) {
    let mut hwnd = HWND(0);
    let mut do_show = false;
    let mut do_hide = false;
    let mut bar_flush = HWND(0);
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if !st.initialized || st.bar.is_none() {
            return;
        }
        let target = visible || st.menu_kind.is_some();
        if st.bar_visible == target {
            return;
        }
        st.bar_visible = target;
        hwnd = st.bar.as_ref().map(|b| b.hwnd).unwrap_or(HWND(0));
        if target {
            st.muted = crate::player::is_muted();
            st.volume = crate::player::volume();
            st.speed = crate::player::speed();
            do_show = true;
            bar_flush = present_bar(&st);
        } else {
            do_hide = true;
        }
    });
    if hwnd.0 == 0 {
        return;
    }
    unsafe {
        if do_show {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        } else if do_hide {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
    flush_paint(bar_flush);
}

/// Updates playback progress, volume, mute, and speed state and redraws the bar
/// when anything visible changed.
pub fn update_progress(pos: f64, dur: f64, playing: bool) {
    let mut bar_flush = HWND(0);
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if !st.initialized {
            return;
        }
        let muted = crate::player::is_muted();
        let volume = crate::player::volume();
        let speed = crate::player::speed();
        let pos_sec = pos.max(0.0).floor() as u64;
        let vol_pct = (volume * 100.0).round() as i32;
        let speed_x100 = (speed * 100.0).round() as i32;
        let changed = pos_sec != st.drawn_pos_sec
            || playing != st.drawn_playing
            || muted != st.drawn_muted
            || vol_pct != st.drawn_volume_pct
            || speed_x100 != st.drawn_speed_x100
            || (dur - st.drawn_dur).abs() > 0.5;
        st.pos = pos;
        st.dur = dur;
        st.playing = playing;
        st.muted = muted;
        st.volume = volume;
        st.speed = speed;
        if !changed {
            return;
        }
        st.drawn_pos_sec = pos_sec;
        st.drawn_playing = playing;
        st.drawn_muted = muted;
        st.drawn_volume_pct = vol_pct;
        st.drawn_speed_x100 = speed_x100;
        st.drawn_dur = dur;
        if st.bar_visible {
            bar_flush = present_bar(&st);
        }
    });
    flush_paint(bar_flush);
}

/// Flashes the large center play/pause glyph (WMP-style pause feedback).
pub fn flash_play_pause(paused: bool) {
    let mut hwnd = HWND(0);
    let mut start_timer = false;
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if !st.initialized || st.flash.is_none() {
            return;
        }
        hwnd = st.flash.as_ref().map(|f| f.hwnd).unwrap_or(HWND(0));
        st.flash_pause_glyph = paused;
        st.flash_start = Some(Instant::now());
        present_flash(&st, 1.0);
        if !st.flash_timer {
            st.flash_timer = true;
            start_timer = true;
        }
    });
    if hwnd.0 == 0 {
        return;
    }
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            hwnd,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        if start_timer {
            SetTimer(hwnd, FLASH_TIMER_ID, TIMER_MS, None);
        }
    }
}

/// Time since the last mouse input inside the control bar or popup menu.
pub fn bar_input_elapsed() -> Option<Duration> {
    STATE.with(|s| s.borrow().last_bar_input.map(|t| t.elapsed()))
}

/// Hides all overlay windows (fullscreen exit, player close).
pub fn hide_all() {
    let mut bar = HWND(0);
    let mut menu = HWND(0);
    let mut flash = HWND(0);
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.bar_visible = false;
        st.flash_start = None;
        st.flash_timer = false;
        st.hover = None;
        st.seek_hover = false;
        st.vol_hover = false;
        st.pressed = None;
        st.dragging_seek = false;
        st.dragging_volume = false;
        st.menu_kind = None;
        st.menu_entries.clear();
        st.menu_hover = None;
        st.menu_scroll = 0.0;
        bar = st.bar.as_ref().map(|b| b.hwnd).unwrap_or(HWND(0));
        menu = st.menu.as_ref().map(|m| m.hwnd).unwrap_or(HWND(0));
        flash = st.flash.as_ref().map(|f| f.hwnd).unwrap_or(HWND(0));
    });
    unsafe {
        if menu.0 != 0 {
            let _ = ShowWindow(menu, SW_HIDE);
        }
        if bar.0 != 0 {
            let _ = ShowWindow(bar, SW_HIDE);
        }
        if flash.0 != 0 {
            let _ = KillTimer(flash, FLASH_TIMER_ID);
            let _ = ShowWindow(flash, SW_HIDE);
        }
    }
}

/// Destroys the overlay windows and releases all COM references. Called from
/// `ui::shutdown_ui()` before WinUI/COM shutdown.
pub fn shutdown() {
    let mut bar = HWND(0);
    let mut menu = HWND(0);
    let mut flash = HWND(0);
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        bar = st.bar.as_ref().map(|b| b.hwnd).unwrap_or(HWND(0));
        menu = st.menu.as_ref().map(|m| m.hwnd).unwrap_or(HWND(0));
        flash = st.flash.as_ref().map(|f| f.hwnd).unwrap_or(HWND(0));
        if let Some(surface) = st.bar.take() {
            unsafe { surface.destroy() };
        }
        if let Some(surface) = st.menu.take() {
            unsafe { surface.destroy() };
        }
        if let Some(surface) = st.flash.take() {
            unsafe { surface.destroy() };
        }
        st.factories = None;
        st.initialized = false;
        st.menu_kind = None;
        st.menu_entries.clear();
    });
    unsafe {
        if menu.0 != 0 {
            let _ = DestroyWindow(menu);
        }
        if bar.0 != 0 {
            let _ = DestroyWindow(bar);
        }
        if flash.0 != 0 {
            let _ = DestroyWindow(flash);
        }
    }
}

fn mouse_xy(lparam: LPARAM) -> (f32, f32) {
    let x = lparam.0 as i16 as i32;
    let y = (lparam.0 >> 16) as i16 as i32;
    (x as f32, y as f32)
}

fn paint_surface(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        if hdc.0 != 0 {
            STATE.with(|s| {
                // Use try_borrow so OS-initiated WM_PAINT can never panic on re-entrancy.
                if let Ok(st) = s.try_borrow() {
                    let surface = if st.bar.as_ref().map(|b| b.hwnd) == Some(hwnd) {
                        st.bar.as_ref()
                    } else if st.menu.as_ref().map(|m| m.hwnd) == Some(hwnd) {
                        st.menu.as_ref()
                    } else {
                        None
                    };
                    if let Some(surface) = surface {
                        let _ = BitBlt(
                            hdc,
                            0,
                            0,
                            surface.width,
                            surface.height,
                            surface.mem_dc,
                            0,
                            0,
                            SRCCOPY,
                        );
                    }
                }
            });
        }
        let _ = EndPaint(hwnd, &ps);
    }
}

fn menu_row_at(st: &OverlayState, y_px: f32) -> Option<usize> {
    let s = st.scale;
    let mut y = MENU_PAD_Y_DIPS * s - st.menu_scroll;
    for (idx, entry) in st.menu_entries.iter().enumerate() {
        let eh = entry.height(s);
        if y_px >= y && y_px < y + eh {
            return match entry {
                MenuEntry::Item { enabled: true, .. } => Some(idx),
                _ => None,
            };
        }
        y += eh;
    }
    None
}

unsafe extern "system" fn bar_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint_surface(hwnd);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let (fx, fy) = mouse_xy(lparam);
            let mut bar_flush = HWND(0);
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                if st.bar.as_ref().map(|b| b.hwnd) != Some(hwnd) {
                    return;
                }
                st.last_bar_input = Some(Instant::now());
                let (bw, bh) = st
                    .bar
                    .as_ref()
                    .map(|b| (b.width, b.height))
                    .unwrap_or((0, 0));
                let layout = bar_layout(
                    bw as f32,
                    bh as f32,
                    st.scale,
                    st.has_next_episode,
                    st.external_uri.is_some(),
                );
                if st.dragging_seek {
                    let track = &layout.seek_track;
                    st.drag_fraction =
                        ((fx - track.left) / (track.right - track.left)).clamp(0.0, 1.0);
                    bar_flush = present_bar(&st);
                    return;
                }
                if st.dragging_volume {
                    let vtrack = &layout.vol_track;
                    let frac = ((fx - vtrack.left) / (vtrack.right - vtrack.left)).clamp(0.0, 1.0);
                    crate::player::set_volume(frac as f64);
                    st.volume = frac as f64;
                    st.muted = crate::player::is_muted();
                    bar_flush = present_bar(&st);
                    return;
                }
                let new_hover = hit_test(&layout, fx, fy);
                let seek_hover = in_rect(&layout.seek_hit, fx, fy);
                let vol_hover = in_rect(&layout.vol_hit, fx, fy);
                if new_hover != st.hover || seek_hover != st.seek_hover || vol_hover != st.vol_hover
                {
                    st.hover = new_hover;
                    st.seek_hover = seek_hover;
                    st.vol_hover = vol_hover;
                    bar_flush = present_bar(&st);
                }
            });
            flush_paint(bar_flush);
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let (fx, fy) = mouse_xy(lparam);
            let mut capture = false;
            let mut close_menu = false;
            let mut bar_flush = HWND(0);
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                if st.bar.as_ref().map(|b| b.hwnd) != Some(hwnd) {
                    return;
                }
                st.last_bar_input = Some(Instant::now());
                let (bw, bh) = st
                    .bar
                    .as_ref()
                    .map(|b| (b.width, b.height))
                    .unwrap_or((0, 0));
                let layout = bar_layout(
                    bw as f32,
                    bh as f32,
                    st.scale,
                    st.has_next_episode,
                    st.external_uri.is_some(),
                );
                if in_rect(&layout.seek_hit, fx, fy) {
                    close_menu = st.menu_kind.is_some();
                    let track = &layout.seek_track;
                    st.dragging_seek = true;
                    st.drag_fraction =
                        ((fx - track.left) / (track.right - track.left)).clamp(0.0, 1.0);
                    capture = true;
                    bar_flush = present_bar(&st);
                } else if in_rect(&layout.vol_hit, fx, fy) {
                    close_menu = st.menu_kind.is_some();
                    let vtrack = &layout.vol_track;
                    let frac = ((fx - vtrack.left) / (vtrack.right - vtrack.left)).clamp(0.0, 1.0);
                    st.dragging_volume = true;
                    crate::player::set_volume(frac as f64);
                    st.volume = frac as f64;
                    st.muted = crate::player::is_muted();
                    capture = true;
                    bar_flush = present_bar(&st);
                } else if let Some(button) = hit_test(&layout, fx, fy) {
                    if button.menu_kind().is_none() {
                        close_menu = st.menu_kind.is_some();
                    }
                    st.pressed = Some(button);
                    st.hover = Some(button);
                    bar_flush = present_bar(&st);
                } else {
                    close_menu = st.menu_kind.is_some();
                }
            });
            flush_paint(bar_flush);
            if close_menu {
                hide_menu_inner();
            }
            if capture {
                let _ = SetCapture(hwnd);
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let (fx, fy) = mouse_xy(lparam);
            let mut exit_requested = false;
            let mut next_requested = false;
            let mut open_menu: Option<(MenuKind, D2D_RECT_F)> = None;
            let mut ext_uri: Option<String> = None;
            let mut release = false;
            let mut bar_flush = HWND(0);
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                if st.bar.as_ref().map(|b| b.hwnd) != Some(hwnd) {
                    return;
                }
                st.last_bar_input = Some(Instant::now());
                let (bw, bh) = st
                    .bar
                    .as_ref()
                    .map(|b| (b.width, b.height))
                    .unwrap_or((0, 0));
                let layout = bar_layout(
                    bw as f32,
                    bh as f32,
                    st.scale,
                    st.has_next_episode,
                    st.external_uri.is_some(),
                );
                if st.dragging_seek {
                    st.dragging_seek = false;
                    release = true;
                    let fraction = st.drag_fraction as f64;
                    let dur = st.dur;
                    st.hover = hit_test(&layout, fx, fy);
                    st.seek_hover = in_rect(&layout.seek_hit, fx, fy);
                    bar_flush = present_bar(&st);
                    if dur > 1.0 {
                        crate::player::seek_to_seconds(fraction * dur);
                    }
                    return;
                }
                if st.dragging_volume {
                    st.dragging_volume = false;
                    release = true;
                    st.hover = hit_test(&layout, fx, fy);
                    st.vol_hover = in_rect(&layout.vol_hit, fx, fy);
                    bar_flush = present_bar(&st);
                    return;
                }
                let pressed = st.pressed.take();
                st.hover = hit_test(&layout, fx, fy);
                st.seek_hover = in_rect(&layout.seek_hit, fx, fy);
                st.vol_hover = in_rect(&layout.vol_hit, fx, fy);
                if let Some(button) = pressed {
                    if st.hover == Some(button) {
                        match button {
                            Button::Back10 => crate::player::seek_relative(-10),
                            Button::PlayPause => {
                                crate::player::toggle_play_pause();
                            }
                            Button::Fwd30 => crate::player::seek_relative(30),
                            Button::NextEpisode => {
                                next_requested = st.next_episode_handler.is_some();
                            }
                            Button::Mute => {
                                crate::player::toggle_mute();
                                st.muted = crate::player::is_muted();
                            }
                            Button::Speed | Button::Audio | Button::Subtitles => {
                                if let (Some(kind), Some(rect)) =
                                    (button.menu_kind(), button_rect(&layout, button))
                                {
                                    open_menu = Some((kind, rect));
                                }
                            }
                            Button::External => {
                                ext_uri = st.external_uri.clone();
                            }
                            Button::ExitFullscreen => {
                                exit_requested = st.exit_handler.is_some();
                            }
                        }
                    }
                }
                bar_flush = present_bar(&st);
            });
            flush_paint(bar_flush);
            if release {
                let _ = ReleaseCapture();
            }
            if let Some((kind, rect)) = open_menu {
                toggle_menu(kind, rect);
            }
            if let Some(uri) = ext_uri {
                let _ = crate::mica::open_uri(&uri);
            }
            if next_requested {
                let handler = STATE.with(|s| s.borrow().next_episode_handler);
                if let Some(handler) = handler {
                    handler();
                }
            }
            if exit_requested {
                let handler = STATE.with(|s| s.borrow().exit_handler);
                if let Some(handler) = handler {
                    handler();
                }
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn menu_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint_surface(hwnd);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let (_fx, fy) = mouse_xy(lparam);
            let mut menu_flush = HWND(0);
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                if st.menu.as_ref().map(|m| m.hwnd) != Some(hwnd) {
                    return;
                }
                st.last_bar_input = Some(Instant::now());
                let new_hover = menu_row_at(&st, fy);
                if new_hover != st.menu_hover {
                    st.menu_hover = new_hover;
                    menu_flush = present_menu(&st);
                }
            });
            flush_paint(menu_flush);
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let delta = (wparam.0 >> 16) as i16 as f32;
            let mut menu_flush = HWND(0);
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                if st.menu.as_ref().map(|m| m.hwnd) != Some(hwnd) {
                    return;
                }
                st.last_bar_input = Some(Instant::now());
                let view_h = st.menu.as_ref().map(|m| m.height as f32).unwrap_or(0.0);
                let max_scroll = (st.menu_content_h - view_h).max(0.0);
                if max_scroll > 0.0 {
                    let step = (delta / 120.0) * (MENU_ROW_H_DIPS * st.scale * 2.0);
                    let next = (st.menu_scroll - step).clamp(0.0, max_scroll);
                    if (next - st.menu_scroll).abs() > 0.5 {
                        st.menu_scroll = next;
                        menu_flush = present_menu(&st);
                    }
                }
            });
            flush_paint(menu_flush);
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let (_fx, fy) = mouse_xy(lparam);
            let mut action = MenuAction::None;
            let mut close = false;
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                if st.menu.as_ref().map(|m| m.hwnd) != Some(hwnd) {
                    return;
                }
                st.last_bar_input = Some(Instant::now());
                if let Some(idx) = menu_row_at(&st, fy) {
                    if let Some(MenuEntry::Item {
                        enabled: true,
                        action: act,
                        ..
                    }) = st.menu_entries.get(idx)
                    {
                        action = act.clone();
                        close = true;
                    }
                }
            });
            match action {
                MenuAction::None => {}
                MenuAction::SetSpeed(val) => {
                    crate::player::set_speed(val);
                    let mut bar_flush = HWND(0);
                    STATE.with(|s| {
                        let mut st = s.borrow_mut();
                        st.speed = val;
                        bar_flush = present_bar(&st);
                    });
                    flush_paint(bar_flush);
                }
                MenuAction::SelectAudio(id) => {
                    crate::player::select_audio_track(id);
                }
                MenuAction::SelectSub(id) => {
                    crate::player::select_subtitle_track(id);
                }
                MenuAction::SelectExternalSub { url, title, lang } => {
                    crate::player::add_external_subtitle(&url, &title, &lang);
                }
            }
            if close {
                hide_menu_inner();
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn flash_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCHITTEST {
        // Never interactive: clicks fall through to the video surface/XAML below.
        return LRESULT(HTTRANSPARENT as isize);
    }
    if msg == WM_TIMER && wparam.0 == FLASH_TIMER_ID {
        let mut hide = false;
        let mut kill = false;
        STATE.with(|s| {
            let mut st = s.borrow_mut();
            if st.flash.as_ref().map(|f| f.hwnd) != Some(hwnd) {
                return;
            }
            let Some(start) = st.flash_start else {
                kill = true;
                st.flash_timer = false;
                return;
            };
            let elapsed = start.elapsed();
            let alpha = if elapsed < FLASH_HOLD {
                1.0
            } else if elapsed < FLASH_HOLD + FLASH_FADE {
                1.0 - (elapsed - FLASH_HOLD).as_secs_f32() / FLASH_FADE.as_secs_f32()
            } else {
                0.0
            };
            if alpha <= 0.0 {
                st.flash_start = None;
                st.flash_timer = false;
                hide = true;
                kill = true;
            } else {
                present_flash(&st, alpha);
            }
        });
        if kill {
            let _ = KillTimer(hwnd, FLASH_TIMER_ID);
        }
        if hide {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
