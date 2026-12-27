use crate::mpv::{MpvPlayer, MpvTrackInfo};
use std::cell::RefCell;
use std::sync::{Mutex, OnceLock};
use stremio_core_rs::display_language_name;
use windows::core::HSTRING;
use windows::Media::Core::{CodecCategory, CodecKind, CodecQuery, CodecSubtypes};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

const MF_VIDEO_FORMAT_AV1_GUID: &str = "{31305641-0000-0010-8000-00AA00389B71}";

pub const MS_STORE_HEVC_URL: &str = "ms-windows-store://pdp/?ProductId=9nmzlz57r3t7";
pub const MS_STORE_HEVC_OEM_URL: &str = "ms-windows-store://pdp/?ProductId=9n4wgh0z6vhq";
pub const MS_STORE_DOLBY_URL: &str = "ms-windows-store://pdp/?ProductId=9n0866fs04w8";
pub const MS_STORE_AV1_URL: &str = "ms-windows-store://pdp/?ProductId=9mvzqvxjbq9v";

#[derive(Debug, Clone)]
pub struct MediaTrack {
    pub id: i64,
    pub label: String,
    pub selected: bool,
}

/// Reports which optional Microsoft Store codec extensions are present on the system.
/// Playback itself uses libmpv's bundled ffmpeg decoders, so these are informational only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CodecSupport {
    pub checked: bool,
    pub hevc: bool,
    pub ac3: bool,
    pub eac3: bool,
    pub av1: bool,
}

impl CodecSupport {
    pub fn dolby_audio(&self) -> bool {
        self.ac3 || self.eac3
    }

    /// libmpv ships its own decoders for every format, so missing system codecs never
    /// block playback — warning banners stay hidden.
    pub fn missing_required_codecs(&self) -> bool {
        false
    }
}

#[derive(Default)]
struct ExternalSubtitleState {
    active_url: Option<String>,
}

static CODEC_SUPPORT: OnceLock<Mutex<CodecSupport>> = OnceLock::new();
static EXTERNAL_SUBS: OnceLock<Mutex<ExternalSubtitleState>> = OnceLock::new();

thread_local! {
    static NATIVE_PLAYER: RefCell<Option<MpvPlayer>> = RefCell::new(None);
    static CURRENT_URL: RefCell<String> = RefCell::new(String::new());
}

fn codec_cache() -> &'static Mutex<CodecSupport> {
    CODEC_SUPPORT.get_or_init(|| Mutex::new(CodecSupport::default()))
}

fn external_subs_cache() -> &'static Mutex<ExternalSubtitleState> {
    EXTERNAL_SUBS.get_or_init(|| Mutex::new(ExternalSubtitleState::default()))
}

/// Runs a non-blocking background Windows Media Foundation `CodecQuery` probe on an MTA thread
/// so WinUI 3 startup is never delayed or deadlocked. Informational only (libmpv backend).
pub fn probe_system_codecs() {
    std::thread::Builder::new()
        .name("stremio-codec-probe".to_string())
        .spawn(|| {
            let support = query_windows_codecs_on_mta();
            if let Ok(mut guard) = codec_cache().lock() {
                *guard = support;
            }
            tracing::info!(
                "System codec extensions (informational): HEVC={}, AC-3={}, E-AC-3={}, AV1={}",
                support.hevc,
                support.ac3,
                support.eac3,
                support.av1
            );
        })
        .ok();
}

/// Synchronously re-probes installed Windows 11 codecs on a short-lived MTA thread (safe from STA).
pub fn recheck_codecs() -> CodecSupport {
    let support = std::thread::Builder::new()
        .name("stremio-codec-recheck".to_string())
        .spawn(query_windows_codecs_on_mta)
        .ok()
        .and_then(|h| h.join().ok())
        .unwrap_or_else(codec_support);
    if let Ok(mut guard) = codec_cache().lock() {
        *guard = support;
    }
    support
}

pub fn codec_support() -> CodecSupport {
    let cached = codec_cache()
        .lock()
        .map(|g| *g)
        .unwrap_or_else(|_| CodecSupport::default());
    if cached.checked {
        cached
    } else {
        recheck_codecs()
    }
}

fn query_windows_codecs_on_mta() -> CodecSupport {
    let mut support = CodecSupport {
        checked: true,
        hevc: false,
        ac3: false,
        eac3: false,
        av1: false,
    };

    unsafe {
        let init_ok = RoInitialize(RO_INIT_MULTITHREADED).is_ok();
        if let Ok(query) = CodecQuery::new() {
            if let Ok(subtype) = CodecSubtypes::VideoFormatHevc() {
                support.hevc = has_decoder(&query, CodecKind::Video, &subtype);
            }
            if let Ok(subtype) = CodecSubtypes::AudioFormatDolbyAC3() {
                support.ac3 = has_decoder(&query, CodecKind::Audio, &subtype);
            }
            if let Ok(subtype) = CodecSubtypes::AudioFormatDolbyDDPlus() {
                support.eac3 = has_decoder(&query, CodecKind::Audio, &subtype);
            }
            let av1_subtype = HSTRING::from(MF_VIDEO_FORMAT_AV1_GUID);
            support.av1 = has_decoder(&query, CodecKind::Video, &av1_subtype);
        }
        if init_ok {
            RoUninitialize();
        }
    }
    support
}

fn has_decoder(query: &CodecQuery, kind: CodecKind, subtype: &HSTRING) -> bool {
    query
        .FindAllAsync(kind, CodecCategory::Decoder, subtype)
        .and_then(|op| op.get())
        .and_then(|list| list.Size())
        .map(|count| count > 0)
        .unwrap_or(false)
}

/// Starts playback through libmpv. The mpv context and its video host HWND survive page
/// re-renders (fullscreen toggles, state updates): same URL keeps playing untouched,
/// a different URL is loaded into the existing context without recreating the device.
pub fn attach_and_play(
    parent_hwnd: HWND,
    url: &str,
    title: &str,
    _stream_hint: &str,
    _poster_url: Option<&str>,
    resume_seconds: Option<f64>,
) -> windows::core::Result<()> {
    NATIVE_PLAYER.with(|slot| {
        let mut guard = slot.borrow_mut();
        let same_url = CURRENT_URL.with(|u| u.borrow().as_str() == url);

        if same_url {
            if guard.is_some() {
                // Page re-render (e.g. fullscreen toggle): keep playing, bounds are
                // re-synced by the new page's layout handlers.
                return Ok(());
            }
        }

        if let Some(existing) = guard.as_ref() {
            if !same_url {
                existing.load_url(url);
                CURRENT_URL.with(|u| *u.borrow_mut() = url.to_string());
                clear_external_subtitles();
                tracing::info!("Switched libmpv stream: {title}");
                return Ok(());
            }
        }

        *guard = None;
        match MpvPlayer::try_create(parent_hwnd, url, title, resume_seconds) {
            Ok(Some(player)) => {
                *guard = Some(player);
                CURRENT_URL.with(|u| *u.borrow_mut() = url.to_string());
                clear_external_subtitles();
                Ok(())
            }
            Ok(None) => Err(windows::core::Error::from(
                windows::Win32::Foundation::E_FAIL,
            )),
            Err(err) => Err(err),
        }
    })
}

/// Positions the libmpv video host HWND. Coordinates are DIPs relative to the main
/// window's client area; conversion to physical pixels happens inside mpv.rs.
pub fn set_video_bounds(x: f64, y: f64, w: f64, h: f64) {
    NATIVE_PLAYER.with(|slot| {
        if let Some(player) = slot.borrow().as_ref() {
            player.set_bounds_dips(x, y, w, h);
        }
    });
}

/// Pins the libmpv host HWND to the main window's full client area (physical
/// pixels); used for fullscreen playback with hidden chrome.
pub fn fill_client_area() {
    NATIVE_PLAYER.with(|slot| {
        if let Some(player) = slot.borrow().as_ref() {
            player.fill_client_area();
        }
    });
}

pub fn toggle_play_pause() -> bool {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        guard
            .as_ref()
            .map(|p| p.toggle_play_pause())
            .unwrap_or(false)
    })
}

pub fn seek_relative(delta_seconds: i64) {
    NATIVE_PLAYER.with(|slot| {
        if let Some(player) = slot.borrow().as_ref() {
            player.seek_relative(delta_seconds);
        }
    });
}

pub fn seek_to_seconds(seconds: f64) {
    NATIVE_PLAYER.with(|slot| {
        if let Some(player) = slot.borrow().as_ref() {
            player.seek_to_seconds(seconds);
        }
    });
}

pub fn set_volume(volume: f64) {
    NATIVE_PLAYER.with(|slot| {
        if let Some(player) = slot.borrow_mut().as_mut() {
            player.set_volume(volume);
        }
    });
}

pub fn volume() -> f64 {
    NATIVE_PLAYER.with(|slot| slot.borrow().as_ref().map(|p| p.volume()).unwrap_or(1.0))
}

pub fn is_paused() -> bool {
    NATIVE_PLAYER.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|p| p.is_paused())
            .unwrap_or(false)
    })
}

pub fn speed() -> f64 {
    NATIVE_PLAYER.with(|slot| slot.borrow().as_ref().map(|p| p.speed()).unwrap_or(1.0))
}

pub fn set_speed(speed: f64) {
    NATIVE_PLAYER.with(|slot| {
        if let Some(player) = slot.borrow().as_ref() {
            player.set_speed(speed);
        }
    });
}

/// Returns `(position_seconds, duration_seconds, is_playing)` for live player UI updates.
pub fn playback_progress() -> Option<(f64, f64, bool)> {
    NATIVE_PLAYER.with(|slot| slot.borrow().as_ref().and_then(|p| p.playback_progress()))
}

/// One-shot diagnostic snapshot of the active libmpv decode/render pipeline
/// (vo/ao, active hardware decoder, codecs, resolution, audio format).
pub fn playback_diagnostics() -> Option<String> {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        let player = guard.as_ref()?;
        let pairs = player.diagnostics();
        if pairs.is_empty() {
            return None;
        }
        Some(
            pairs
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(" "),
        )
    })
}

pub fn toggle_mute() -> bool {
    NATIVE_PLAYER.with(|slot| {
        slot.borrow_mut()
            .as_mut()
            .map(|p| p.toggle_mute())
            .unwrap_or(false)
    })
}

pub fn is_muted() -> bool {
    NATIVE_PLAYER.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|p| p.is_muted())
            .unwrap_or(false)
    })
}

fn map_tracks(tracks: &[MpvTrackInfo], kind: &str) -> Vec<MediaTrack> {
    tracks
        .iter()
        .filter(|t| t.kind == kind)
        .map(|t| {
            let lang_name = if t.lang.trim().is_empty() {
                String::new()
            } else {
                display_language_name(&t.lang)
            };
            let mut title = match (lang_name.is_empty(), t.title.trim().is_empty()) {
                (false, false) if !t.title.trim().eq_ignore_ascii_case(&lang_name) => {
                    format!("{lang_name} — {}", t.title.trim())
                }
                (false, _) => lang_name,
                (true, false) => t.title.trim().to_string(),
                (true, true) => format!("{} Track {}", kind, t.id),
            };
            if !t.codec.is_empty() {
                title.push_str(&format!(" ({})", t.codec));
            }
            MediaTrack {
                id: t.id,
                label: title,
                selected: t.selected,
            }
        })
        .collect()
}

pub fn audio_tracks() -> Vec<MediaTrack> {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        guard
            .as_ref()
            .map(|p| map_tracks(&p.track_list(), "audio"))
            .unwrap_or_default()
    })
}

pub fn select_audio_track(track_id: i64) {
    NATIVE_PLAYER.with(|slot| {
        if let Some(player) = slot.borrow().as_ref() {
            player.select_audio_track(Some(track_id));
        }
    });
}

pub fn subtitle_tracks() -> Vec<MediaTrack> {
    NATIVE_PLAYER.with(|slot| {
        let guard = slot.borrow();
        guard
            .as_ref()
            .map(|p| map_tracks(&p.track_list(), "sub"))
            .unwrap_or_default()
    })
}

pub fn select_subtitle_track(track_id: Option<i64>) {
    if track_id.is_none() {
        clear_external_subtitles();
    }
    NATIVE_PLAYER.with(|slot| {
        if let Some(player) = slot.borrow().as_ref() {
            player.select_subtitle_track(track_id);
        }
    });
}

pub fn active_external_subtitle_url() -> Option<String> {
    external_subs_cache()
        .lock()
        .ok()
        .and_then(|s| s.active_url.clone())
}

/// External Stremio addon subtitles are loaded straight into libmpv (`sub-add`), which
/// fetches and renders them with libass — crisp native subtitle rendering, no overlay.
pub fn add_external_subtitle(url: &str, title: &str, _lang: &str) {
    select_subtitle_track(None);
    if let Ok(mut state) = external_subs_cache().lock() {
        state.active_url = Some(url.to_string());
    }
    NATIVE_PLAYER.with(|slot| {
        if let Some(player) = slot.borrow().as_ref() {
            player.add_external_subtitle(url, title);
        }
    });
}

fn clear_external_subtitles() {
    if let Ok(mut state) = external_subs_cache().lock() {
        state.active_url = None;
    }
}

pub fn shutdown() {
    clear_external_subtitles();
    CURRENT_URL.with(|u| u.borrow_mut().clear());
    NATIVE_PLAYER.with(|slot| {
        let _ = slot.borrow_mut().take();
    });
}
