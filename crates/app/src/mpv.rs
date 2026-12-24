use std::ffi::{c_char, c_double, c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::sync::Once;
use stremio_core_rs::display_language_name;
use windows::core::{Error, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetStockObject, BLACK_BRUSH, HBRUSH};
use windows::Win32::System::LibraryLoader::{
    FreeLibrary, GetModuleHandleW, GetProcAddress, LoadLibraryW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, RegisterClassW, SetWindowPos,
    CS_HREDRAW, CS_VREDRAW, HTTRANSPARENT, HWND_TOP, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    WINDOW_EX_STYLE, WM_NCHITTEST, WNDCLASSW, WS_CHILD, WS_CLIPSIBLINGS, WS_VISIBLE,
};

const MPV_FORMAT_FLAG: c_int = 3;
const MPV_FORMAT_INT64: c_int = 4;
const MPV_FORMAT_DOUBLE: c_int = 5;

const HOST_CLASS_NAME: &str = "StremioRsVideoHost";
static REGISTER_CLASS: Once = Once::new();

#[derive(Debug, Clone)]
pub struct MediaTrack {
    pub id: i64,
    pub label: String,
    pub selected: bool,
}

type MpvCreateFn = unsafe extern "C" fn() -> *mut c_void;
type MpvInitializeFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type MpvSetOptionFn = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
type MpvSetOptionStringFn =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type MpvCommandFn = unsafe extern "C" fn(*mut c_void, *const *const c_char) -> c_int;
type MpvSetPropertyFn =
    unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
type MpvSetPropertyStringFn =
    unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type MpvGetPropertyFn =
    unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
type MpvGetPropertyStringFn = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char;
type MpvFreeFn = unsafe extern "C" fn(*mut c_void);
type MpvTerminateDestroyFn = unsafe extern "C" fn(*mut c_void);

struct MpvApi {
    module: HINSTANCE,
    create: MpvCreateFn,
    initialize: MpvInitializeFn,
    set_option: MpvSetOptionFn,
    set_option_string: MpvSetOptionStringFn,
    command: MpvCommandFn,
    set_property: MpvSetPropertyFn,
    set_property_string: MpvSetPropertyStringFn,
    get_property: MpvGetPropertyFn,
    get_property_string: MpvGetPropertyStringFn,
    free: MpvFreeFn,
    terminate_destroy: MpvTerminateDestroyFn,
}

impl Drop for MpvApi {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.module);
        }
    }
}

fn find_libmpv_path() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for candidate in ["libmpv-2.dll", "mpv-2.dll"] {
                let p = dir.join(candidate);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

impl MpvApi {
    fn load() -> Option<Self> {
        let path = find_libmpv_path()?;
        let wide = wide_null(&path.to_string_lossy());
        unsafe {
            let module = LoadLibraryW(PCWSTR(wide.as_ptr())).ok()?;
            macro_rules! load_sym {
                ($name:literal, $ty:ty) => {{
                    match GetProcAddress(module, $name) {
                        Some(f) => std::mem::transmute::<_, $ty>(f),
                        None => {
                            let _ = FreeLibrary(module);
                            return None;
                        }
                    }
                }};
            }
            let api = Self {
                module,
                create: load_sym!("mpv_create", MpvCreateFn),
                initialize: load_sym!("mpv_initialize", MpvInitializeFn),
                set_option: load_sym!("mpv_set_option", MpvSetOptionFn),
                set_option_string: load_sym!("mpv_set_option_string", MpvSetOptionStringFn),
                command: load_sym!("mpv_command", MpvCommandFn),
                set_property: load_sym!("mpv_set_property", MpvSetPropertyFn),
                set_property_string: load_sym!("mpv_set_property_string", MpvSetPropertyStringFn),
                get_property: load_sym!("mpv_get_property", MpvGetPropertyFn),
                get_property_string: load_sym!("mpv_get_property_string", MpvGetPropertyStringFn),
                free: load_sym!("mpv_free", MpvFreeFn),
                terminate_destroy: load_sym!("mpv_terminate_destroy", MpvTerminateDestroyFn),
            };
            Some(api)
        }
    }
}

unsafe extern "system" fn video_host_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Pass mouse input (including double-clicks for fullscreen) transparently to the parent WinUI 3 host.
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn ensure_host_window_class(hinstance: HINSTANCE) {
    REGISTER_CLASS.call_once(|| {
        let class_name = wide_null(HOST_CLASS_NAME);
        unsafe {
            let brush = HBRUSH(GetStockObject(BLACK_BRUSH).0);
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(video_host_wndproc),
                hInstance: hinstance,
                hbrBackground: brush,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
        }
    });
}

/// Computes the physical pixel bounds of the video stage inside the WinUI 3 client area:
/// top inset = title bar (54) + loading bar (3) + player header (54) = 111 DIPs;
/// bottom inset = docked Windows 11 Media Player control deck = 112 DIPs.
fn compute_stage_rect(parent: HWND, top_dips: f64, bottom_dips: f64) -> (i32, i32, i32, i32) {
    unsafe {
        let mut rect = RECT::default();
        let _ = GetClientRect(parent, &mut rect);
        let dpi = GetDpiForWindow(parent);
        let scale = if dpi > 0 { dpi as f64 / 96.0 } else { 1.0 };
        let top = (top_dips * scale).round() as i32;
        let bottom_pad = (bottom_dips * scale).round() as i32;
        let width = (rect.right - rect.left).max(1);
        let height = ((rect.bottom - rect.top) - top - bottom_pad).max(1);
        (0, top, width, height)
    }
}

pub struct MpvPlayer {
    api: MpvApi,
    ctx: *mut c_void,
    parent_hwnd: HWND,
    host_hwnd: HWND,
    top_dips: f64,
    bottom_dips: f64,
    muted: bool,
}

impl MpvPlayer {
    pub fn try_create(
        parent_hwnd: HWND,
        url: &str,
        title: &str,
        resume_seconds: Option<f64>,
        top_dips: f64,
        bottom_dips: f64,
    ) -> windows::core::Result<Option<Self>> {
        let Some(api) = MpvApi::load() else {
            return Ok(None);
        };

        unsafe {
            let hinstance = GetModuleHandleW(PCWSTR::default()).unwrap_or_default();
            ensure_host_window_class(hinstance);

            let (x, y, w, h) = compute_stage_rect(parent_hwnd, top_dips, bottom_dips);
            let class_w = wide_null(HOST_CLASS_NAME);
            let host_hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_w.as_ptr()),
                PCWSTR::default(),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                x,
                y,
                w,
                h,
                parent_hwnd,
                None,
                hinstance,
                std::ptr::null(),
            );
            if host_hwnd.0 == 0 {
                return Err(Error::from_win32());
            }

            let ctx = (api.create)();
            if ctx.is_null() {
                let _ = DestroyWindow(host_hwnd);
                return Err(Error::from(E_FAIL));
            }

            let mut wid: i64 = host_hwnd.0 as i64;
            let wid_key = CString::new("wid").unwrap();
            let _ = (api.set_option)(
                ctx,
                wid_key.as_ptr(),
                MPV_FORMAT_INT64,
                (&mut wid as *mut i64).cast::<c_void>(),
            );

            // Configure native Windows 11 WASAPI audio (supports AC-3, E-AC-3, Atmos, DTS, TrueHD,
            // AAC, Opus, FLAC) and GPU hardware decoding with smooth Direct3D presentation.
            for (k, v) in [
                ("vo", "gpu-next"),
                ("gpu-api", "d3d11"),
                ("hwdec", "auto-safe"),
                ("ao", "wasapi"),
                ("audio-channels", "auto-safe"),
                ("audio-fallback-to-null", "yes"),
                ("volume", "100"),
                ("volume-max", "150"),
                ("keep-open", "no"),
                ("osd-level", "0"),
                ("osc", "no"),
                ("input-default-bindings", "no"),
                ("input-vo-keyboard", "no"),
                ("cursor-autohide", "no"),
                ("cache", "yes"),
                ("demuxer-max-bytes", "150MiB"),
                ("demuxer-readahead-secs", "20"),
                ("sub-font", "Segoe UI Variable"),
                ("sub-font-size", "42"),
                ("sub-border-size", "2.2"),
                ("sub-shadow-offset", "1"),
                ("alang", "en,eng,nl,nld"),
                ("user-agent", "StremioRS/0.1 (Windows NT 10.0; Win64; x64)"),
            ] {
                if let (Ok(ck), Ok(cv)) = (CString::new(k), CString::new(v)) {
                    let _ = (api.set_option_string)(ctx, ck.as_ptr(), cv.as_ptr());
                }
            }

            if let Some(sec) = resume_seconds.filter(|s| *s >= 5.0) {
                let start_val = format!("+{sec:.1}");
                if let (Ok(ck), Ok(cv)) = (CString::new("start"), CString::new(start_val)) {
                    let _ = (api.set_option_string)(ctx, ck.as_ptr(), cv.as_ptr());
                }
            }

            let init_rc = (api.initialize)(ctx);
            if init_rc < 0 {
                tracing::warn!("libmpv initialization failed (code {init_rc}); falling back");
                (api.terminate_destroy)(ctx);
                let _ = DestroyWindow(host_hwnd);
                return Ok(None);
            }

            let player = Self {
                api,
                ctx,
                parent_hwnd,
                host_hwnd,
                top_dips,
                bottom_dips,
                muted: false,
            };
            player.load_url(url);
            tracing::info!("Started libmpv (WASAPI + GPU hardware) playback: {title}");
            Ok(Some(player))
        }
    }

    fn load_url(&self, url: &str) {
        if let (Ok(cmd), Ok(target)) = (CString::new("loadfile"), CString::new(url)) {
            let args = [cmd.as_ptr(), target.as_ptr(), std::ptr::null()];
            unsafe {
                let _ = (self.api.command)(self.ctx, args.as_ptr());
            }
        }
    }

    pub fn update_bounds(&self) {
        let (x, y, w, h) = compute_stage_rect(self.parent_hwnd, self.top_dips, self.bottom_dips);
        unsafe {
            let _ = SetWindowPos(
                self.host_hwnd,
                HWND_TOP,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    pub fn toggle_play_pause(&self) -> bool {
        let paused = self.get_flag("pause").unwrap_or(false);
        let next_paused = !paused;
        self.set_flag("pause", next_paused);
        !next_paused
    }

    pub fn seek_relative(&self, delta_seconds: i64) {
        if let (Ok(cmd), Ok(val), Ok(mode)) = (
            CString::new("seek"),
            CString::new(delta_seconds.to_string()),
            CString::new("relative"),
        ) {
            let args = [cmd.as_ptr(), val.as_ptr(), mode.as_ptr(), std::ptr::null()];
            unsafe {
                let _ = (self.api.command)(self.ctx, args.as_ptr());
            }
        }
    }

    pub fn seek_to_seconds(&self, seconds: f64) {
        let mut val: c_double = seconds.max(0.0);
        if let Ok(key) = CString::new("time-pos") {
            unsafe {
                let _ = (self.api.set_property)(
                    self.ctx,
                    key.as_ptr(),
                    MPV_FORMAT_DOUBLE,
                    (&mut val as *mut c_double).cast::<c_void>(),
                );
            }
        }
    }

    pub fn set_volume(&mut self, volume: f64) {
        let clamped = (volume.clamp(0.0, 1.0) * 100.0).round();
        if clamped > 0.0 && self.muted {
            self.muted = false;
            self.set_flag("mute", false);
        }
        let mut val: c_double = clamped;
        if let Ok(key) = CString::new("volume") {
            unsafe {
                let _ = (self.api.set_property)(
                    self.ctx,
                    key.as_ptr(),
                    MPV_FORMAT_DOUBLE,
                    (&mut val as *mut c_double).cast::<c_void>(),
                );
            }
        }
    }

    pub fn toggle_mute(&mut self) -> bool {
        self.muted = !self.muted;
        self.set_flag("mute", self.muted);
        self.muted
    }

    pub fn playback_progress(&self) -> Option<(f64, f64, bool)> {
        let pos = self.get_double("time-pos").unwrap_or(0.0).max(0.0);
        let dur = self.get_double("duration").unwrap_or(0.0).max(0.0);
        let is_playing = !self.get_flag("pause").unwrap_or(false);
        Some((pos, dur, is_playing))
    }

    pub fn audio_tracks(&self) -> Vec<MediaTrack> {
        self.list_tracks("audio")
    }

    pub fn subtitle_tracks(&self) -> Vec<MediaTrack> {
        self.list_tracks("sub")
    }

    pub fn select_audio_track(&self, track_id: i64) {
        self.set_i64("aid", track_id);
    }

    pub fn select_subtitle_track(&self, track_id: Option<i64>) {
        match track_id {
            Some(id) => self.set_i64("sid", id),
            None => self.set_string("sid", "no"),
        }
    }

    pub fn add_external_subtitle(&self, url: &str, title: &str, lang: &str) {
        if let (Ok(cmd), Ok(u), Ok(mode), Ok(t), Ok(l)) = (
            CString::new("sub-add"),
            CString::new(url),
            CString::new("select"),
            CString::new(title),
            CString::new(lang),
        ) {
            let args = [
                cmd.as_ptr(),
                u.as_ptr(),
                mode.as_ptr(),
                t.as_ptr(),
                l.as_ptr(),
                std::ptr::null(),
            ];
            unsafe {
                let _ = (self.api.command)(self.ctx, args.as_ptr());
            }
        }
    }

    fn list_tracks(&self, kind: &str) -> Vec<MediaTrack> {
        let count = self.get_i64("track-list/count").unwrap_or(0).clamp(0, 64);
        let mut tracks = Vec::new();
        for i in 0..count {
            let typ = self
                .get_string(&format!("track-list/{i}/type"))
                .unwrap_or_default();
            if typ != kind {
                continue;
            }
            let Some(id) = self.get_i64(&format!("track-list/{i}/id")) else {
                continue;
            };
            let lang = self.get_string(&format!("track-list/{i}/lang"));
            let title = self.get_string(&format!("track-list/{i}/title"));
            let codec = self.get_string(&format!("track-list/{i}/codec"));
            let selected = self
                .get_flag(&format!("track-list/{i}/selected"))
                .unwrap_or(false);
            let external = self
                .get_flag(&format!("track-list/{i}/external"))
                .unwrap_or(false);

            let mut parts: Vec<String> = Vec::new();
            if let Some(l) = lang.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                parts.push(display_language_name(l));
            }
            if let Some(t) = title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                if parts.first().map(|p| p.eq_ignore_ascii_case(t)) != Some(true) {
                    parts.push(t.to_string());
                }
            }
            let base = if parts.is_empty() {
                format!("Track {id}")
            } else {
                parts.join(" — ")
            };
            let label = if kind == "audio" {
                match codec.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(c) => format!("{base} ({})", c.to_ascii_uppercase()),
                    None => base,
                }
            } else if external {
                format!("{base} [External]")
            } else {
                base
            };

            tracks.push(MediaTrack {
                id,
                label,
                selected,
            });
        }
        tracks
    }

    fn get_i64(&self, name: &str) -> Option<i64> {
        let key = CString::new(name).ok()?;
        let mut out: i64 = 0;
        let rc = unsafe {
            (self.api.get_property)(
                self.ctx,
                key.as_ptr(),
                MPV_FORMAT_INT64,
                (&mut out as *mut i64).cast::<c_void>(),
            )
        };
        if rc >= 0 {
            Some(out)
        } else {
            None
        }
    }

    fn set_i64(&self, name: &str, value: i64) {
        if let Ok(key) = CString::new(name) {
            let mut val = value;
            unsafe {
                let _ = (self.api.set_property)(
                    self.ctx,
                    key.as_ptr(),
                    MPV_FORMAT_INT64,
                    (&mut val as *mut i64).cast::<c_void>(),
                );
            }
        }
    }

    fn get_string(&self, name: &str) -> Option<String> {
        let key = CString::new(name).ok()?;
        unsafe {
            let ptr = (self.api.get_property_string)(self.ctx, key.as_ptr());
            if ptr.is_null() {
                return None;
            }
            let text = CStr::from_ptr(ptr).to_string_lossy().into_owned();
            (self.api.free)(ptr.cast::<c_void>());
            Some(text)
        }
    }

    fn set_string(&self, name: &str, value: &str) {
        if let (Ok(key), Ok(val)) = (CString::new(name), CString::new(value)) {
            unsafe {
                let _ = (self.api.set_property_string)(self.ctx, key.as_ptr(), val.as_ptr());
            }
        }
    }

    fn get_flag(&self, name: &str) -> Option<bool> {
        let key = CString::new(name).ok()?;
        let mut out: c_int = 0;
        let rc = unsafe {
            (self.api.get_property)(
                self.ctx,
                key.as_ptr(),
                MPV_FORMAT_FLAG,
                (&mut out as *mut c_int).cast::<c_void>(),
            )
        };
        if rc >= 0 {
            Some(out != 0)
        } else {
            None
        }
    }

    fn set_flag(&self, name: &str, value: bool) {
        if let Ok(key) = CString::new(name) {
            let mut flag: c_int = i32::from(value);
            unsafe {
                let _ = (self.api.set_property)(
                    self.ctx,
                    key.as_ptr(),
                    MPV_FORMAT_FLAG,
                    (&mut flag as *mut c_int).cast::<c_void>(),
                );
            }
        }
    }

    fn get_double(&self, name: &str) -> Option<f64> {
        let key = CString::new(name).ok()?;
        let mut out: c_double = 0.0;
        let rc = unsafe {
            (self.api.get_property)(
                self.ctx,
                key.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&mut out as *mut c_double).cast::<c_void>(),
            )
        };
        if rc >= 0 {
            Some(out)
        } else {
            None
        }
    }
}

impl Drop for MpvPlayer {
    fn drop(&mut self) {
        unsafe {
            if !self.ctx.is_null() {
                (self.api.terminate_destroy)(self.ctx);
                self.ctx = std::ptr::null_mut();
            }
            if self.host_hwnd.0 != 0 {
                let _ = DestroyWindow(self.host_hwnd);
                self.host_hwnd = HWND::default();
            }
        }
    }
}
