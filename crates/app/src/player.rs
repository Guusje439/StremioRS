use crate::mpv::{MpvPlayer, MpvTrackInfo};
use std::cell::RefCell;
use std::sync::{Mutex, OnceLock};
use stremio_core_rs::{display_language_name, is_http_url};
use windows::Win32::Foundation::HWND;

#[derive(Debug, Clone)]
pub struct MediaTrack {
    pub id: i64,
    pub label: String,
    pub selected: bool,
}

#[derive(Default)]
struct ExternalSubtitleState {
    active_url: Option<String>,
}

static EXTERNAL_SUBS: OnceLock<Mutex<ExternalSubtitleState>> = OnceLock::new();

thread_local! {
    static NATIVE_PLAYER: RefCell<Option<MpvPlayer>> = RefCell::new(None);
    static CURRENT_URL: RefCell<String> = RefCell::new(String::new());
}

fn external_subs_cache() -> &'static Mutex<ExternalSubtitleState> {
    EXTERNAL_SUBS.get_or_init(|| Mutex::new(ExternalSubtitleState::default()))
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
    if !is_http_url(url) {
        tracing::warn!("Blocked non-HTTP subtitle link: {url}");
        return;
    }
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
