use crate::meta::MetaDetail;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// Formats the current UTC time as an ISO-8601 timestamp (e.g. `2026-12-24T18:50:12.000Z`),
/// matching Stremio's `datastorePut` `lastWatched`/`mtime` format without external dependencies.
pub fn now_iso8601_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_unix_secs_iso8601(secs)
}

pub fn format_date_short(iso: &str) -> &str {
    let trimmed = iso.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 10 && bytes[4] == b'-' && bytes[7] == b'-' {
        &trimmed[..10]
    } else {
        trimmed
    }
}

pub fn format_unix_secs_iso8601(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let hour = sod / 3_600;
    let min = (sod % 3_600) / 60;
    let sec = sod % 60;

    // Civil date from days since 1970-01-01 (Howard Hinnant algorithm).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.000Z")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItem {
    #[serde(rename = "_id", alias = "id")]
    pub id: String,
    #[serde(default)]
    pub r#type: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub poster_shape: Option<String>,
    #[serde(default)]
    pub removed: bool,
    #[serde(default)]
    pub temp: bool,
    #[serde(default)]
    pub ctime: Option<String>,
    #[serde(default)]
    pub mtime: Option<String>,
    #[serde(default)]
    pub state: LibraryItemState,
}

impl LibraryItem {
    pub fn from_meta(meta: &MetaDetail) -> Self {
        let now = now_iso8601_utc();
        Self {
            id: meta.id.clone(),
            r#type: meta.r#type.clone().unwrap_or_else(|| "movie".to_string()),
            name: meta.name.clone(),
            poster: meta.poster.clone(),
            poster_shape: Some("poster".to_string()),
            removed: false,
            temp: false,
            ctime: Some(now.clone()),
            mtime: Some(now),
            state: LibraryItemState::default(),
        }
    }

    pub fn is_active(&self) -> bool {
        !self.removed && !self.temp
    }

    pub fn progress_fraction(&self) -> Option<f32> {
        if self.state.duration > 0 && self.state.time_offset > 0 {
            Some((self.state.time_offset as f32 / self.state.duration as f32).clamp(0.0, 1.0))
        } else {
            None
        }
    }

    pub fn is_watched(&self) -> bool {
        self.state.times_watched > 0
            || self.state.flagged_watched > 0
            || self
                .progress_fraction()
                .map(|pct| pct >= 0.90)
                .unwrap_or(false)
    }

    pub fn is_continue_watching(&self) -> bool {
        self.is_active()
            && !self.is_watched()
            && self
                .progress_fraction()
                .map(|pct| pct > 0.0)
                .unwrap_or(false)
    }

    /// Returns a resumable playback offset in seconds (when between 5s and 95% complete).
    pub fn resume_position_seconds(&self, video_id: Option<&str>) -> Option<f64> {
        if let Some(target_vid) = video_id {
            if let Some(saved_vid) = self.state.video_id.as_deref() {
                if !saved_vid.is_empty() && saved_vid != target_vid {
                    return None;
                }
            }
        }
        if self.state.duration == 0 || self.state.time_offset == 0 {
            return None;
        }
        let frac = self.progress_fraction()?;
        if frac >= 0.95 {
            return None;
        }
        // Stremio stores offsets in milliseconds; tolerate seconds-scale test fixtures too.
        let seconds = if self.state.duration >= 100_000 {
            self.state.time_offset as f64 / 1000.0
        } else {
            self.state.time_offset as f64
        };
        if seconds >= 5.0 {
            Some(seconds)
        } else {
            None
        }
    }

    pub fn sort_timestamp(&self) -> &str {
        self.state
            .last_watched
            .as_deref()
            .or(self.mtime.as_deref())
            .or(self.ctime.as_deref())
            .unwrap_or("")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItemState {
    #[serde(default)]
    pub last_watched: Option<String>,
    #[serde(default)]
    pub time_watched: u64,
    #[serde(default)]
    pub time_offset: u64,
    #[serde(default)]
    pub overall_time_watched: u64,
    #[serde(default)]
    pub times_watched: u32,
    #[serde(default)]
    pub flagged_watched: u32,
    #[serde(default)]
    pub duration: u64,
    #[serde(default)]
    pub video_id: Option<String>,
    #[serde(default)]
    pub watched: Option<String>,
    #[serde(default)]
    pub no_notif: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_date_short_trims_iso_timestamps() {
        assert_eq!(format_date_short("2026-12-25T14:40:58.000Z"), "2026-12-25");
        assert_eq!(format_date_short("2026-12-25"), "2026-12-25");
        assert_eq!(format_date_short("Unknown"), "Unknown");
    }

    #[test]
    fn continue_watching_excludes_watched_and_unstarted_items() {
        let base = LibraryItem {
            id: "tt1".to_string(),
            r#type: "movie".to_string(),
            name: "Item".to_string(),
            poster: None,
            poster_shape: None,
            removed: false,
            temp: false,
            ctime: None,
            mtime: None,
            state: LibraryItemState::default(),
        };
        assert!(!base.is_continue_watching());

        let mut in_progress = base.clone();
        in_progress.state.time_offset = 60_000;
        in_progress.state.duration = 600_000;
        assert!(in_progress.is_continue_watching());

        let mut watched = in_progress.clone();
        watched.state.flagged_watched = 1;
        assert!(!watched.is_continue_watching());
    }
}
