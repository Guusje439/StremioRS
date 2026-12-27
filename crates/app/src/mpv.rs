use std::ffi::{c_char, c_double, c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::sync::Once;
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

const MPV_FORMAT_STRING: c_int = 1;
const MPV_FORMAT_FLAG: c_int = 3;
const MPV_FORMAT_INT64: c_int = 4;
const MPV_FORMAT_DOUBLE: c_int = 5;
const MPV_FORMAT_NODE: c_int = 6;
const MPV_FORMAT_NODE_ARRAY: c_int = 7;
const MPV_FORMAT_NODE_MAP: c_int = 8;

const HOST_CLASS_NAME: &str = "StremioRsVideoHost";
static REGISTER_CLASS: Once = Once::new();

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
type MpvFreeNodeContentsFn = unsafe extern "C" fn(*mut MpvNode);
type MpvTerminateDestroyFn = unsafe extern "C" fn(*mut c_void);

#[repr(C)]
union MpvNodeUnion {
    string: *mut c_char,
    flag: c_int,
    int64: i64,
    double_: c_double,
    list: *mut MpvNodeList,
    ba: *mut c_void,
}

#[repr(C)]
struct MpvNode {
    u: MpvNodeUnion,
    format: c_int,
}

#[repr(C)]
struct MpvNodeList {
    num: c_int,
    values: *mut MpvNode,
    keys: *mut *mut c_char,
}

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
    free_node_contents: MpvFreeNodeContentsFn,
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
                free_node_contents: load_sym!("mpv_free_node_contents", MpvFreeNodeContentsFn),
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

#[derive(Debug, Clone)]
pub struct MpvTrackInfo {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub lang: String,
    pub codec: String,
    pub selected: bool,
}

pub struct MpvPlayer {
    api: MpvApi,
    ctx: *mut c_void,
    parent_hwnd: HWND,
    host_hwnd: HWND,
    muted: bool,
    // Last physical-pixel rect applied to the host HWND; lets the 250 ms UI
    // tick re-sync bounds cheaply (SetWindowPos is skipped when unchanged).
    last_bounds: std::cell::Cell<(i32, i32, i32, i32)>,
}

// SAFETY: libmpv contexts are thread-safe for property/command calls from any thread.
// The host HWND is only touched from the UI thread via set_bounds_dips.
unsafe impl Send for MpvPlayer {}

impl MpvPlayer {
    pub fn try_create(
        parent_hwnd: HWND,
        url: &str,
        title: &str,
        resume_seconds: Option<f64>,
    ) -> windows::core::Result<Option<Self>> {
        let Some(api) = MpvApi::load() else {
            return Ok(None);
        };

        unsafe {
            let hinstance = GetModuleHandleW(PCWSTR::default()).unwrap_or_default();
            ensure_host_window_class(hinstance);

            let class_w = wide_null(HOST_CLASS_NAME);
            let host_hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_w.as_ptr()),
                PCWSTR::default(),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                0,
                0,
                640,
                360,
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

            // libmpv bundles ffmpeg: every codec (HEVC, AV1, TrueHD, DTS, AC-3/E-AC-3, Atmos,
            // AAC, Opus, FLAC) decodes without MS Store extensions. WASAPI audio output and
            // D3D11 gpu-next video with hardware decoding keep playback efficient on Windows 11.
            for (k, v) in [
                ("vo", "gpu-next"),
                ("gpu-api", "d3d11"),
                ("hwdec", "auto"),
                ("ao", "wasapi"),
                ("audio-channels", "auto-safe"),
                ("audio-fallback-to-null", "yes"),
                ("volume", "100"),
                ("volume-max", "150"),
                ("keep-open", "yes"),
                ("osd-level", "0"),
                ("osc", "no"),
                ("input-default-bindings", "no"),
                ("input-vo-keyboard", "no"),
                ("cursor-autohide", "no"),
                ("cache", "yes"),
                ("demuxer-max-bytes", "150MiB"),
                ("demuxer-readahead-secs", "20"),
                ("sub-ass", "yes"),
                ("blend-subtitles", "yes"),
                ("keepaspect", "yes"),
                ("video-align-x", "0"),
                ("video-align-y", "0"),
                ("background", "color"),
                ("background-color", "#000000"),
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
                tracing::warn!("libmpv initialization failed (code {init_rc})");
                (api.terminate_destroy)(ctx);
                let _ = DestroyWindow(host_hwnd);
                return Ok(None);
            }

            let player = Self {
                api,
                ctx,
                parent_hwnd,
                host_hwnd,
                muted: false,
                last_bounds: std::cell::Cell::new((-1, -1, -1, -1)),
            };
            player.load_url(url);
            tracing::info!("Started libmpv (WASAPI + GPU hardware) playback: {title}");
            Ok(Some(player))
        }
    }

    pub fn load_url(&self, url: &str) {
        if let (Ok(cmd), Ok(target)) = (CString::new("loadfile"), CString::new(url)) {
            let args = [cmd.as_ptr(), target.as_ptr(), std::ptr::null()];
            unsafe {
                let _ = (self.api.command)(self.ctx, args.as_ptr());
            }
        }
    }

    /// Positions the video host HWND over the given rectangle (DIPs, relative to the
    /// parent window's client area). Called on layout, resize, and fullscreen changes.
    pub fn set_bounds_dips(&self, x: f64, y: f64, w: f64, h: f64) {
        if w <= 1.0 || h <= 1.0 {
            return;
        }
        unsafe {
            let dpi = GetDpiForWindow(self.parent_hwnd);
            let scale = if dpi > 0 { dpi as f64 / 96.0 } else { 1.0 };
            let px = (x * scale).round() as i32;
            let py = (y * scale).round() as i32;
            let pw = (w * scale).round() as i32;
            let ph = (h * scale).round() as i32;
            self.apply_bounds(px, py, pw.max(1), ph.max(1));
        }
    }

    /// Pins the host HWND to the parent window's entire client area (physical
    /// pixels). Used in fullscreen with hidden chrome, where the result must not
    /// depend on XAML layout state after a presenter transition.
    pub fn fill_client_area(&self) {
        unsafe {
            let mut rect = RECT::default();
            if GetClientRect(self.parent_hwnd, &mut rect).as_bool() {
                let w = rect.right - rect.left;
                let h = rect.bottom - rect.top;
                if w > 1 && h > 1 {
                    self.apply_bounds(0, 0, w, h);
                }
            }
        }
    }

    fn apply_bounds(&self, px: i32, py: i32, pw: i32, ph: i32) {
        if self.last_bounds.get() == (px, py, pw, ph) {
            return;
        }
        self.last_bounds.set((px, py, pw, ph));
        unsafe {
            let _ = SetWindowPos(
                self.host_hwnd,
                HWND_TOP,
                px,
                py,
                pw,
                ph,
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

    pub fn volume(&self) -> f64 {
        (self.get_double("volume").unwrap_or(100.0) / 100.0).clamp(0.0, 1.0)
    }

    pub fn is_paused(&self) -> bool {
        self.get_flag("pause").unwrap_or(false)
    }

    pub fn speed(&self) -> f64 {
        self.get_double("speed").unwrap_or(1.0).clamp(0.25, 3.0)
    }

    pub fn set_speed(&self, speed: f64) {
        let mut val: c_double = speed.clamp(0.25, 3.0);
        if let Ok(key) = CString::new("speed") {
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

    pub fn is_muted(&self) -> bool {
        self.get_flag("mute").unwrap_or(false)
    }

    pub fn playback_progress(&self) -> Option<(f64, f64, bool)> {
        let pos = self.get_double("time-pos").unwrap_or(0.0).max(0.0);
        let dur = self.get_double("duration").unwrap_or(0.0).max(0.0);
        let is_playing = !self.get_flag("pause").unwrap_or(false) && dur > 0.0;
        Some((pos, dur, is_playing))
    }

    pub fn select_audio_track(&self, track_id: Option<i64>) {
        let value = track_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| "no".to_string());
        self.set_property_string("aid", &value);
    }

    pub fn select_subtitle_track(&self, track_id: Option<i64>) {
        let value = track_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| "no".to_string());
        self.set_property_string("sid", &value);
    }

    /// Loads an external subtitle (Stremio addon WebVTT/SRT) directly into libmpv,
    /// which fetches and renders it with libass — no WinUI overlay needed.
    pub fn add_external_subtitle(&self, url: &str, title: &str) {
        if let (Ok(cmd), Ok(u), Ok(select), Ok(t)) = (
            CString::new("sub-add"),
            CString::new(url),
            CString::new("select"),
            CString::new(title),
        ) {
            let args = [
                cmd.as_ptr(),
                u.as_ptr(),
                select.as_ptr(),
                t.as_ptr(),
                std::ptr::null(),
            ];
            unsafe {
                let _ = (self.api.command)(self.ctx, args.as_ptr());
            }
        }
    }

    /// Enumerates audio/video/subtitle tracks by parsing libmpv's `track-list` node array.
    pub fn track_list(&self) -> Vec<MpvTrackInfo> {
        let mut result = Vec::new();
        unsafe {
            let Ok(key) = CString::new("track-list") else {
                return result;
            };
            let mut node: MpvNode = std::mem::zeroed();
            let rc = (self.api.get_property)(
                self.ctx,
                key.as_ptr(),
                MPV_FORMAT_NODE,
                (&mut node as *mut MpvNode).cast::<c_void>(),
            );
            if rc < 0 {
                return result;
            }
            if node.format == MPV_FORMAT_NODE_ARRAY && !node.u.list.is_null() {
                let list = &*node.u.list;
                if !list.values.is_null() {
                    for i in 0..list.num.max(0) {
                        let item = &*list.values.offset(i as isize);
                        if item.format != MPV_FORMAT_NODE_MAP || item.u.list.is_null() {
                            continue;
                        }
                        let map = &*item.u.list;
                        let mut track = MpvTrackInfo {
                            id: 0,
                            kind: String::new(),
                            title: String::new(),
                            lang: String::new(),
                            codec: String::new(),
                            selected: false,
                        };
                        if !map.keys.is_null() && !map.values.is_null() {
                            for j in 0..map.num.max(0) {
                                let key_ptr = *map.keys.offset(j as isize);
                                if key_ptr.is_null() {
                                    continue;
                                }
                                let key_str = CStr::from_ptr(key_ptr).to_string_lossy();
                                let val = &*map.values.offset(j as isize);
                                match key_str.as_ref() {
                                    "id" if val.format == MPV_FORMAT_INT64 => {
                                        track.id = val.u.int64
                                    }
                                    "type" => {
                                        track.kind = node_string(val);
                                    }
                                    "title" => {
                                        track.title = node_string(val);
                                    }
                                    "lang" => {
                                        track.lang = node_string(val);
                                    }
                                    "codec" => {
                                        track.codec = node_string(val);
                                    }
                                    "selected" if val.format == MPV_FORMAT_FLAG => {
                                        track.selected = val.u.flag != 0
                                    }
                                    _ => {}
                                }
                            }
                        }
                        result.push(track);
                    }
                }
            }
            (self.api.free_node_contents)(&mut node);
        }
        result
    }

    fn set_property_string(&self, name: &str, value: &str) {
        if let (Ok(k), Ok(v)) = (CString::new(name), CString::new(value)) {
            unsafe {
                let _ = (self.api.set_property_string)(self.ctx, k.as_ptr(), v.as_ptr());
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

    fn get_int64(&self, name: &str) -> Option<i64> {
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

    /// Reads any property as a string via MPV_FORMAT_NODE so the returned memory is
    /// owned by the node and released with `mpv_free_node_contents`.
    fn get_string(&self, name: &str) -> Option<String> {
        let key = CString::new(name).ok()?;
        unsafe {
            let mut node: MpvNode = std::mem::zeroed();
            let rc = (self.api.get_property)(
                self.ctx,
                key.as_ptr(),
                MPV_FORMAT_NODE,
                (&mut node as *mut MpvNode).cast::<c_void>(),
            );
            if rc < 0 {
                return None;
            }
            let out = match node.format {
                MPV_FORMAT_STRING => {
                    if node.u.string.is_null() {
                        None
                    } else {
                        Some(CStr::from_ptr(node.u.string).to_string_lossy().to_string())
                    }
                }
                MPV_FORMAT_INT64 => Some(node.u.int64.to_string()),
                MPV_FORMAT_DOUBLE => Some(node.u.double_.to_string()),
                MPV_FORMAT_FLAG => Some(if node.u.flag != 0 { "yes" } else { "no" }.to_string()),
                _ => None,
            };
            (self.api.free_node_contents)(&mut node);
            out
        }
    }

    /// Snapshot of the active decode/render pipeline, used to verify hardware acceleration.
    pub fn diagnostics(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for key in [
            "current-vo",
            "current-ao",
            "hwdec-current",
            "hwdec-interop-current",
            "video-params/codec",
            "audio-params/codec",
        ] {
            if let Some(v) = self.get_string(key) {
                out.push((key.to_string(), v));
            }
        }
        for key in [
            "video-params/w",
            "video-params/h",
            "audio-params/channel-count",
            "audio-params/samplerate",
        ] {
            if let Some(v) = self.get_int64(key) {
                out.push((key.to_string(), v.to_string()));
            }
        }
        out
    }
}

unsafe fn node_string(node: &MpvNode) -> String {
    if node.format == MPV_FORMAT_STRING && !node.u.string.is_null() {
        CStr::from_ptr(node.u.string).to_string_lossy().to_string()
    } else {
        String::new()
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
