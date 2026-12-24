use crate::meta::MetaDetail;
use serde::{Deserialize, Serialize};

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
        Self {
            id: meta.id.clone(),
            r#type: meta.r#type.clone().unwrap_or_else(|| "movie".to_string()),
            name: meta.name.clone(),
            poster: meta.poster.clone(),
            poster_shape: Some("poster".to_string()),
            removed: false,
            temp: false,
            ctime: None,
            mtime: None,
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
