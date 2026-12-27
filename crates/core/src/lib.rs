pub mod addon;
pub mod catalog;
pub mod library;
pub mod meta;
pub mod state;
pub mod storage;
pub mod stremio_api;
pub mod subtitle;

pub use addon::{AddonManifest, AddonTransport};
pub use catalog::{Catalog, CatalogItem, CatalogType};
pub use library::{format_date_short, now_iso8601_utc, LibraryItem, LibraryItemState};
pub use meta::{
    display_language_name, is_http_url, parse_stremio_protocol_uri, sanitize_external_uri,
    MetaDetail, MetaPreview, Stream, Subtitle, Video,
};
pub use state::{AppAction, AppEvent, AppState, AppStore, View};
pub use storage::{
    AppPreferences, BackdropPreference, PersistedState, ThemePreference,
    DEFAULT_STREAMING_SERVER_URL,
};
pub use stremio_api::{StremioApiClient, StremioCredentials, StremioUserProfile};
pub use subtitle::{active_cue_text, fetch_subtitle_cues, parse_srt_or_vtt, SubtitleCue};
