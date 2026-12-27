//! Windows Media Player-style translucent fullscreen controls.
//!
//! The libmpv video surface is a child HWND, which always renders above the
//! WinUI 3 XAML content, so XAML controls can never overlay the video. These
//! two small layered (per-pixel alpha) child windows stack above the video
//! surface instead: a bottom control bar and a center play/pause flash. Both
//! are drawn with Direct2D into a WIC bitmap and presented with
//! UpdateLayeredWindow, and only exist while the player is fullscreen.
//!
//! Everything here is confined to the UI thread: the windows are children of
//! the main window, and every entry point is called either from the 250 ms UI
//! tick or from the windows' own message procedures on that same thread.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use windows::core::{Interface, Result, PCWSTR};
use windows::Win32::Foundation::{
    HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Brush, ID2D1Factory, ID2D1RenderTarget, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2,
    D2D1_GRADIENT_STOP, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, IDWriteTextFormat,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateCompatibleDC, CreateDIBSection, CreatedHDC, DeleteDC, DeleteObject,
    GetDC, ReleaseDC, SelectObject, AC_SRC_ALPHA, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, RGBQUAD,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmap, IWICImagingFactory,
    WICBitmapCacheOnDemand, WICBitmapLockRead,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, KillTimer, RegisterClassW,
    SetTimer, SetWindowPos, ShowWindow, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, HTTRANSPARENT,
    HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, WM_TIMER, WNDCLASSW, WNDPROC,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

const BAR_CLASS: &str = "StremioRsOverlayBar";
const FLASH_CLASS: &str = "StremioRsOverlayFlash";
const BAR_TIMER_ID: usize = 1;
const FLASH_TIMER_ID: usize = 2;
const TIMER_MS: u32 = 16;
const FADE_STEP: f32 = 0.16;
const BAR_HEIGHT_DIPS: f32 = 96.0;
const BAR_MAX_WIDTH_DIPS: f32 = 960.0;
const BAR_BOTTOM_MARGIN_DIPS: f32 = 24.0;
const BAR_SIDE_MARGIN_DIPS: f32 = 32.0;
const FLASH_SIZE_DIPS: f32 = 160.0;
const FLASH_HOLD: Duration = Duration::from_millis(350);
const FLASH_FADE: Duration = Duration::from_millis(300);
const GLYPH_FONT: &str = "Segoe Fluent Icons";
const TEXT_FONT: &str = "Segoe UI Variable";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Back10,
    PlayPause,
    Fwd30,
    Mute,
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
            Button::Mute => {
                if muted {
                    '\u{E74F}'
                } else {
                    '\u{E767}'
                }
            }
            Button::ExitFullscreen => '\u{E73F}',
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

/// A layered window's rendering surface: D2D draws into a WIC bitmap, whose
/// pixels are copied into a top-down 32bpp DIB selected into a memory DC and
/// presented with UpdateLayeredWindow (premultiplied alpha).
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
        let bitmap = factories.wic.CreateBitmap(
            width as u32,
            height as u32,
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
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down DIB matches the WIC bitmap orientation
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
            width,
            height,
        })
    }

    unsafe fn destroy(self) {
        SelectObject(self.mem_dc, self.old_obj);
        let _ = DeleteObject(HGDIOBJ(self.dib.0));
        let _ = DeleteDC(self.mem_dc);
    }

    /// Copies the rendered WIC bitmap into the DIB and presents it.
    unsafe fn present(&self) {
        let lock = match self
            .bitmap
            .Lock(std::ptr::null(), WICBitmapLockRead.0 as u32)
        {
            Ok(l) => l,
            Err(err) => {
                log_overlay_error(&format!("WICBitmap::Lock failed: {err}"));
                return;
            }
        };
        let Ok(stride) = lock.GetStride() else {
            return;
        };
        let mut size: u32 = 0;
        let mut data: *mut u8 = std::ptr::null_mut();
        if lock.GetDataPointer(&mut size, &mut data).is_err() || data.is_null() {
            return;
        }
        let bytes = (stride as usize) * (self.height as usize);
        std::ptr::copy_nonoverlapping(data, self.bits as *mut u8, bytes.min(size as usize));
        drop(lock);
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
    flash: Option<Surface>,
    client: (i32, i32),
    scale: f32,
    bar_target_visible: bool,
    bar_alpha: f32,
    bar_timer: bool,
    hover: Option<Button>,
    seek_hover: bool,
    pressed: Option<Button>,
    dragging_seek: bool,
    drag_fraction: f32,
    pos: f64,
    dur: f64,
    playing: bool,
    muted: bool,
    drawn_pos_sec: u64,
    drawn_playing: bool,
    drawn_muted: bool,
    drawn_dur: f64,
    last_bar_input: Option<Instant>,
    flash_pause_glyph: bool,
    flash_start: Option<Instant>,
    flash_timer: bool,
    title: String,
    exit_handler: Option<fn()>,
}

impl OverlayState {
    const fn new() -> Self {
        Self {
            initialized: false,
            parent: HWND(0),
            factories: None,
            bar: None,
            flash: None,
            client: (0, 0),
            scale: 1.0,
            bar_target_visible: false,
            bar_alpha: 0.0,
            bar_timer: false,
            hover: None,
            seek_hover: false,
            pressed: None,
            dragging_seek: false,
            drag_fraction: 0.0,
            pos: 0.0,
            dur: 0.0,
            playing: false,
            muted: false,
            drawn_pos_sec: u64::MAX,
            drawn_playing: false,
            drawn_muted: false,
            drawn_dur: -1.0,
            last_bar_input: None,
            flash_pause_glyph: false,
            flash_start: None,
            flash_timer: false,
            title: String::new(),
            exit_handler: None,
        }
    }
}

thread_local! {
    static STATE: RefCell<OverlayState> = RefCell::new(OverlayState::new());
}

struct BarLayout {
    seek_track: D2D_RECT_F,
    seek_hit: D2D_RECT_F,
    elapsed: D2D_RECT_F,
    duration: D2D_RECT_F,
    title: D2D_RECT_F,
    buttons: [(Button, D2D_RECT_F); 5],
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

fn bar_layout(w: f32, h: f32, s: f32) -> BarLayout {
    let margin = 24.0 * s;
    let time_w = 72.0 * s;
    let gap = 10.0 * s;
    let seek_y = 22.0 * s;
    let track_h = (3.0 * s).max(2.0);
    let elapsed = rect(margin, 6.0 * s, time_w, 18.0 * s);
    let duration = rect(w - margin - time_w, 6.0 * s, time_w, 18.0 * s);
    let track_x = margin + time_w + gap;
    let track_w = (w - 2.0 * track_x).max(10.0);
    let track = rect(track_x, seek_y, track_w, track_h);
    let hit = rect(
        track.left,
        track.top - 12.0 * s,
        track_w,
        track_h + 24.0 * s,
    );
    let btn = 46.0 * s;
    let spacing = 6.0 * s;
    let cy = h - btn / 2.0 - 8.0 * s;
    let center_total = btn * 3.0 + spacing * 2.0;
    let x0 = (w - center_total) / 2.0;
    let back = rect(x0, cy - btn / 2.0, btn, btn);
    let play = rect(x0 + btn + spacing, cy - btn / 2.0, btn, btn);
    let fwd = rect(x0 + 2.0 * (btn + spacing), cy - btn / 2.0, btn, btn);
    let exit = rect(w - margin - btn, cy - btn / 2.0, btn, btn);
    let mute = rect(w - margin - 2.0 * btn - spacing, cy - btn / 2.0, btn, btn);
    let title_w = (x0 - margin - 14.0 * s).max(0.0);
    let title = rect(margin, cy - 16.0 * s, title_w, 32.0 * s);
    BarLayout {
        seek_track: track,
        seek_hit: hit,
        elapsed,
        duration,
        title,
        buttons: [
            (Button::Back10, back),
            (Button::PlayPause, play),
            (Button::Fwd30, fwd),
            (Button::Mute, mute),
            (Button::ExitFullscreen, exit),
        ],
    }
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
) -> Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let family_wide = wide_null(family);
    // DirectWrite requires a non-null locale pointer; empty string selects the user default locale.
    let locale_wide = wide_null("");
    let weight = if family == TEXT_FONT && !center && !right_align && size >= 13.0 {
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

unsafe fn draw_bar(
    st: &OverlayState,
    surface: &Surface,
    factories: &Factories,
    alpha: f32,
) -> Result<()> {
    let rt = &surface.target;
    let w = surface.width as f32;
    let h = surface.height as f32;
    let s = st.scale;
    let layout = bar_layout(w, h, s);

    rt.BeginDraw();
    rt.Clear(&color(0.0, 0.0, 0.0, 0.0));
    let draw_result = draw_bar_contents(st, w, h, s, &layout, rt, factories, alpha);
    let end_result = rt.EndDraw(std::ptr::null_mut(), std::ptr::null_mut());
    draw_result?;
    end_result
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_bar_contents(
    st: &OverlayState,
    w: f32,
    h: f32,
    s: f32,
    layout: &BarLayout,
    rt: &ID2D1RenderTarget,
    factories: &Factories,
    alpha: f32,
) -> Result<()> {
    // Sleek floating Windows 11 frosted glass capsule with subtle 1px border.
    let corner_r = 16.0 * s;
    let glass = D2D1_ROUNDED_RECT {
        rect: rect(0.5, 0.5, w - 1.0, h - 1.0),
        radiusX: corner_r,
        radiusY: corner_r,
    };
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: color(0.08, 0.08, 0.12, 0.84 * alpha),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: color(0.05, 0.05, 0.08, 0.92 * alpha),
        },
    ];
    let collection =
        rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
    let gradient_props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: D2D_POINT_2F { x: 0.0, y: 0.0 },
        endPoint: D2D_POINT_2F { x: 0.0, y: h },
    };
    let background = rt
        .CreateLinearGradientBrush(&gradient_props, std::ptr::null(), &collection)?
        .cast::<ID2D1Brush>()?;
    rt.FillRoundedRectangle(&glass, &background);
    let border = solid(rt, &color(1.0, 1.0, 1.0, 0.16 * alpha))?.cast::<ID2D1Brush>()?;
    rt.DrawRoundedRectangle(
        &glass,
        &border,
        (1.0 * s).max(1.0),
        None::<ID2D1StrokeStyle>,
    );

    // Seek bar: track, accent fill, hover/drag knob.
    let fraction = if st.dragging_seek {
        st.drag_fraction
    } else if st.dur > 0.0 {
        (st.pos / st.dur).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let track = &layout.seek_track;
    let track_radius = (track.bottom - track.top) / 2.0;
    let track_brush = solid(rt, &color(1.0, 1.0, 1.0, 0.28 * alpha))?.cast::<ID2D1Brush>()?;
    rt.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: *track,
            radiusX: track_radius,
            radiusY: track_radius,
        },
        &track_brush,
    );
    let fill_w = (track.right - track.left) * fraction;
    if fill_w > 0.5 {
        let fill_brush = solid(rt, &argb(crate::theme::accent(), alpha))?.cast::<ID2D1Brush>()?;
        rt.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: rect(track.left, track.top, fill_w, track.bottom - track.top),
                radiusX: track_radius,
                radiusY: track_radius,
            },
            &fill_brush,
        );
    }
    if st.seek_hover || st.dragging_seek {
        let knob = solid(rt, &color(1.0, 1.0, 1.0, 0.95 * alpha))?.cast::<ID2D1Brush>()?;
        let kr = 5.0 * s;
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
    }

    // Elapsed / duration texts (drag previews the target position).
    let shown_pos = if st.dragging_seek {
        st.drag_fraction as f64 * st.dur
    } else {
        st.pos
    };
    let text_color = color(1.0, 1.0, 1.0, 0.92 * alpha);
    draw_text(
        factories,
        rt,
        &format_time(shown_pos),
        layout.elapsed,
        12.0 * s,
        TEXT_FONT,
        text_color,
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
        text_color,
        false,
        true,
    )?;

    // Left-aligned media title (truncated cleanly to stay clear of center controls).
    if !st.title.is_empty() && layout.title.right - layout.title.left > 48.0 * s {
        let label = truncate_title(&st.title, 34);
        draw_text(
            factories,
            rt,
            &label,
            layout.title,
            13.5 * s,
            TEXT_FONT,
            color(1.0, 1.0, 1.0, 0.92 * alpha),
            false,
            false,
        )?;
    }

    // Transport buttons with hover/pressed discs.
    for (button, brect) in &layout.buttons {
        let hovered = st.hover == Some(*button);
        let pressed = st.pressed == Some(*button);
        if hovered || pressed {
            let bg_alpha = if pressed { 0.22 } else { 0.12 } * alpha;
            let bg = solid(rt, &color(1.0, 1.0, 1.0, bg_alpha))?.cast::<ID2D1Brush>()?;
            let r = (brect.right - brect.left) / 2.0;
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: D2D_POINT_2F {
                        x: (brect.left + brect.right) / 2.0,
                        y: (brect.top + brect.bottom) / 2.0,
                    },
                    radiusX: r,
                    radiusY: r,
                },
                &bg,
            );
        }
        let glyph_size = if *button == Button::PlayPause {
            22.0 * s
        } else {
            18.0 * s
        };
        draw_text(
            factories,
            rt,
            &button.glyph(st.playing, st.muted).to_string(),
            *brect,
            glyph_size,
            GLYPH_FONT,
            color(1.0, 1.0, 1.0, 0.95 * alpha),
            true,
            false,
        )?;
    }

    Ok(())
}

fn truncate_title(title: &str, max_chars: usize) -> String {
    let mut chars = title.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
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
        )
    })();
    let end_result = rt.EndDraw(std::ptr::null_mut(), std::ptr::null_mut());
    draw_result?;
    end_result
}

fn present_bar(st: &OverlayState) {
    let (Some(surface), Some(factories)) = (st.bar.as_ref(), st.factories.as_ref()) else {
        return;
    };
    if st.bar_alpha <= 0.003 {
        return;
    }
    unsafe {
        match draw_bar(st, surface, factories, st.bar_alpha) {
            Ok(()) => surface.present(),
            Err(err) => log_overlay_error(&format!("draw_bar failed: {err}")),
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
            Ok(()) => surface.present(),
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
    let bar_w = (cw - side_margin).clamp(240, max_w.max(240));
    let bar_h = ((BAR_HEIGHT_DIPS * s) as i32).max(8);
    (bar_w, bar_h)
}

fn position_windows(st: &OverlayState) {
    let (cw, ch) = st.client;
    let s = st.scale;
    let (bar_w, bar_h) = bar_pixel_dims(cw, s);
    let bottom_margin = (BAR_BOTTOM_MARGIN_DIPS * s) as i32;
    let flash_size = (FLASH_SIZE_DIPS * s) as i32;

    let mut bar_pt = windows::Win32::Foundation::POINT {
        x: (cw - bar_w) / 2,
        y: ch - bar_h - bottom_margin,
    };
    let mut flash_pt = windows::Win32::Foundation::POINT {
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

/// Registers the exit-fullscreen callback invoked by the overlay bar button.
pub fn set_exit_fullscreen_handler(handler: fn()) {
    STATE.with(|s| s.borrow_mut().exit_handler = Some(handler));
}

/// Sets the title displayed on the left side of the floating fullscreen control capsule.
pub fn set_title(title: &str) {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if st.title == title {
            return;
        }
        st.title = title.to_string();
        if st.initialized && (st.bar_target_visible || st.bar_alpha > 0.003) {
            present_bar(&st);
        }
    });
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
            register_class(hinstance, FLASH_CLASS, Some(flash_wndproc));
            let bar_hwnd = create_layered_popup(hinstance, BAR_CLASS, parent);
            let flash_hwnd = create_layered_popup(hinstance, FLASH_CLASS, parent);
            if bar_hwnd.0 == 0 || flash_hwnd.0 == 0 {
                tracing::warn!("overlay: failed to create layered windows");
                return;
            }
            let (cw, ch, scale) = client_metrics(parent);
            let (bar_w, bar_h) = bar_pixel_dims(cw, scale);
            let flash_size = ((FLASH_SIZE_DIPS * scale) as i32).max(8);
            let (Ok(bar), Ok(flash)) = (
                Surface::create(&factories, bar_hwnd, bar_w, bar_h),
                Surface::create(&factories, flash_hwnd, flash_size, flash_size),
            ) else {
                tracing::warn!("overlay: failed to create rendering surfaces");
                return;
            };
            st.factories = Some(factories);
            st.bar = Some(bar);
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
            let factories = st.factories.clone();
            if let Some(factories) = factories {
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
        present_bar(&st);
        if st.flash_start.is_some() {
            present_flash(&st, 1.0);
        }
    });
}

/// Fades the control bar in or out. Repeated calls with the same target are
/// no-ops once the fade has settled.
pub fn set_bar_visible(visible: bool) {
    let mut hwnd = HWND(0);
    let mut show_now = false;
    let mut start_timer = false;
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if !st.initialized || st.bar.is_none() {
            return;
        }
        hwnd = st.bar.as_ref().map(|b| b.hwnd).unwrap_or(HWND(0));
        let settled = if visible {
            st.bar_alpha >= 0.999
        } else {
            st.bar_alpha <= 0.001
        };
        if st.bar_target_visible == visible && settled && !st.bar_timer {
            return;
        }
        st.bar_target_visible = visible;
        if visible && st.bar_alpha <= 0.001 {
            show_now = true;
            st.bar_alpha = st.bar_alpha.max(0.05);
        }
        if !st.bar_timer {
            st.bar_timer = true;
            start_timer = true;
        }
        present_bar(&st);
    });
    if hwnd.0 == 0 {
        return;
    }
    unsafe {
        if show_now {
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
        }
        if start_timer {
            SetTimer(hwnd, BAR_TIMER_ID, TIMER_MS, None);
        }
    }
}

/// Updates the progress state and redraws the bar when anything visible changed.
pub fn update_progress(pos: f64, dur: f64, playing: bool) {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if !st.initialized {
            return;
        }
        let muted = crate::player::is_muted();
        let pos_sec = pos.max(0.0).floor() as u64;
        let changed = pos_sec != st.drawn_pos_sec
            || playing != st.drawn_playing
            || muted != st.drawn_muted
            || (dur - st.drawn_dur).abs() > 0.5;
        st.pos = pos;
        st.dur = dur;
        st.playing = playing;
        st.muted = muted;
        if !changed {
            return;
        }
        st.drawn_pos_sec = pos_sec;
        st.drawn_playing = playing;
        st.drawn_muted = muted;
        st.drawn_dur = dur;
        if st.bar_target_visible || st.bar_alpha > 0.003 {
            present_bar(&st);
        }
    });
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

/// Time since the last mouse input inside the control bar (keeps it visible).
pub fn bar_input_elapsed() -> Option<Duration> {
    STATE.with(|s| s.borrow().last_bar_input.map(|t| t.elapsed()))
}

/// Hides both overlay windows (fullscreen exit, player close).
pub fn hide_all() {
    let mut bar = HWND(0);
    let mut flash = HWND(0);
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.bar_target_visible = false;
        st.bar_alpha = 0.0;
        st.bar_timer = false;
        st.flash_start = None;
        st.flash_timer = false;
        st.hover = None;
        st.seek_hover = false;
        st.pressed = None;
        st.dragging_seek = false;
        bar = st.bar.as_ref().map(|b| b.hwnd).unwrap_or(HWND(0));
        flash = st.flash.as_ref().map(|f| f.hwnd).unwrap_or(HWND(0));
    });
    unsafe {
        if bar.0 != 0 {
            let _ = KillTimer(bar, BAR_TIMER_ID);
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
    let mut flash = HWND(0);
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        bar = st.bar.as_ref().map(|b| b.hwnd).unwrap_or(HWND(0));
        flash = st.flash.as_ref().map(|f| f.hwnd).unwrap_or(HWND(0));
        if let Some(surface) = st.bar.take() {
            unsafe { surface.destroy() };
        }
        if let Some(surface) = st.flash.take() {
            unsafe { surface.destroy() };
        }
        st.factories = None;
        st.initialized = false;
    });
    unsafe {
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

unsafe extern "system" fn bar_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let (fx, fy) = mouse_xy(lparam);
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
                let layout = bar_layout(bw as f32, bh as f32, st.scale);
                if st.dragging_seek {
                    let track = &layout.seek_track;
                    st.drag_fraction =
                        ((fx - track.left) / (track.right - track.left)).clamp(0.0, 1.0);
                    present_bar(&st);
                    return;
                }
                let new_hover = hit_test(&layout, fx, fy);
                let seek_hover = in_rect(&layout.seek_hit, fx, fy);
                if new_hover != st.hover || seek_hover != st.seek_hover {
                    st.hover = new_hover;
                    st.seek_hover = seek_hover;
                    present_bar(&st);
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let (fx, fy) = mouse_xy(lparam);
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
                let layout = bar_layout(bw as f32, bh as f32, st.scale);
                if in_rect(&layout.seek_hit, fx, fy) {
                    let track = &layout.seek_track;
                    st.dragging_seek = true;
                    st.drag_fraction =
                        ((fx - track.left) / (track.right - track.left)).clamp(0.0, 1.0);
                    present_bar(&st);
                } else if let Some(button) = hit_test(&layout, fx, fy) {
                    st.pressed = Some(button);
                    st.hover = Some(button);
                    present_bar(&st);
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let (fx, fy) = mouse_xy(lparam);
            let mut exit_requested = false;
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
                let layout = bar_layout(bw as f32, bh as f32, st.scale);
                if st.dragging_seek {
                    st.dragging_seek = false;
                    let fraction = st.drag_fraction as f64;
                    let dur = st.dur;
                    st.hover = hit_test(&layout, fx, fy);
                    st.seek_hover = in_rect(&layout.seek_hit, fx, fy);
                    present_bar(&st);
                    if dur > 1.0 {
                        crate::player::seek_to_seconds(fraction * dur);
                    }
                    return;
                }
                let pressed = st.pressed.take();
                st.hover = hit_test(&layout, fx, fy);
                st.seek_hover = in_rect(&layout.seek_hit, fx, fy);
                if let Some(button) = pressed {
                    if st.hover == Some(button) {
                        match button {
                            Button::Back10 => crate::player::seek_relative(-10),
                            Button::PlayPause => {
                                crate::player::toggle_play_pause();
                            }
                            Button::Fwd30 => crate::player::seek_relative(30),
                            Button::Mute => {
                                crate::player::toggle_mute();
                                st.muted = crate::player::is_muted();
                            }
                            Button::ExitFullscreen => {
                                exit_requested = st.exit_handler.is_some();
                            }
                        }
                    }
                }
                present_bar(&st);
            });
            if exit_requested {
                let handler = STATE.with(|s| s.borrow().exit_handler);
                if let Some(handler) = handler {
                    handler();
                }
            }
            return LRESULT(0);
        }
        WM_TIMER if wparam.0 == BAR_TIMER_ID => {
            let mut hide = false;
            let mut kill = false;
            STATE.with(|s| {
                let mut st = s.borrow_mut();
                if st.bar.as_ref().map(|b| b.hwnd) != Some(hwnd) {
                    return;
                }
                let target = if st.bar_target_visible { 1.0 } else { 0.0 };
                if (st.bar_alpha - target).abs() <= FADE_STEP {
                    st.bar_alpha = target;
                    kill = true;
                } else if st.bar_target_visible {
                    st.bar_alpha += FADE_STEP;
                } else {
                    st.bar_alpha -= FADE_STEP;
                }
                present_bar(&st);
                if kill {
                    st.bar_timer = false;
                    if !st.bar_target_visible {
                        hide = true;
                    }
                }
            });
            if kill {
                let _ = KillTimer(hwnd, BAR_TIMER_ID);
            }
            if hide {
                let _ = ShowWindow(hwnd, SW_HIDE);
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
