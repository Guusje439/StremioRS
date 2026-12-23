use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItem {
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
