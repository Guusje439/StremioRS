use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MetaPreview {
    pub id: String,
    #[serde(default)]
    pub r#type: Option<String>,
    pub name: String,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub logo: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub release_info: Option<String>,
    #[serde(default)]
    pub imdb_rating: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MetaDetail {
    pub id: String,
    #[serde(default)]
    pub r#type: Option<String>,
    pub name: String,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub logo: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub release_info: Option<String>,
    #[serde(default)]
    pub imdb_rating: Option<String>,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub director: Vec<String>,
    #[serde(default)]
    pub cast: Vec<String>,
    #[serde(default)]
    pub trailers: Vec<Trailer>,
    #[serde(default)]
    pub videos: Vec<Video>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Trailer {
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub r#type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Video {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub released: Option<String>,
    #[serde(default)]
    pub season: Option<i32>,
    #[serde(default)]
    pub episode: Option<i32>,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub overview: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Stream {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub yt_id: Option<String>,
    #[serde(default)]
    pub info_hash: Option<String>,
    #[serde(default)]
    pub file_idx: Option<u32>,
    #[serde(default)]
    pub external_url: Option<String>,
    #[serde(default)]
    pub behavior_hints: Option<StreamBehaviorHints>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Subtitle {
    #[serde(default)]
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub lang: String,
    #[serde(default)]
    pub addon_name: Option<String>,
}

impl Subtitle {
    pub fn display_label(&self) -> String {
        let lang_name = display_language_name(&self.lang);
        match self.addon_name.as_deref() {
            Some(addon) if !addon.trim().is_empty() => format!("{lang_name} ({addon})"),
            _ => lang_name,
        }
    }
}

/// Converts ISO-639-1 / ISO-639-2 / ISO-639-3 subtitle or audio codes into readable Windows 11 names.
pub fn display_language_name(code: &str) -> String {
    let norm = code.trim().to_ascii_lowercase();
    let base = norm.split(['-', '_']).next().unwrap_or(norm.as_str());
    match base {
        "" | "und" => "Unknown".to_string(),
        "en" | "eng" => "English".to_string(),
        "nl" | "nld" | "dut" => "Dutch".to_string(),
        "es" | "spa" => "Spanish".to_string(),
        "fr" | "fra" | "fre" => "French".to_string(),
        "de" | "deu" | "ger" => "German".to_string(),
        "it" | "ita" => "Italian".to_string(),
        "pt" | "por" => "Portuguese".to_string(),
        "pob" | "pt-br" => "Portuguese (Brazil)".to_string(),
        "ru" | "rus" => "Russian".to_string(),
        "uk" | "ukr" => "Ukrainian".to_string(),
        "pl" | "pol" => "Polish".to_string(),
        "tr" | "tur" => "Turkish".to_string(),
        "ar" | "ara" => "Arabic".to_string(),
        "ja" | "jpn" => "Japanese".to_string(),
        "ko" | "kor" => "Korean".to_string(),
        "zh" | "zho" | "chi" => "Chinese".to_string(),
        "hi" | "hin" => "Hindi".to_string(),
        "sv" | "swe" => "Swedish".to_string(),
        "no" | "nor" | "nob" => "Norwegian".to_string(),
        "da" | "dan" => "Danish".to_string(),
        "fi" | "fin" => "Finnish".to_string(),
        "cs" | "ces" | "cze" => "Czech".to_string(),
        "el" | "ell" | "gre" => "Greek".to_string(),
        "he" | "heb" => "Hebrew".to_string(),
        "hu" | "hun" => "Hungarian".to_string(),
        "ro" | "ron" | "rum" => "Romanian".to_string(),
        "bg" | "bul" => "Bulgarian".to_string(),
        "hr" | "hrv" => "Croatian".to_string(),
        "sr" | "srp" => "Serbian".to_string(),
        "sk" | "slk" | "slo" => "Slovak".to_string(),
        "sl" | "slv" => "Slovenian".to_string(),
        "id" | "ind" => "Indonesian".to_string(),
        "vi" | "vie" => "Vietnamese".to_string(),
        "th" | "tha" => "Thai".to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => "Unknown".to_string(),
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StreamBehaviorHints {
    #[serde(default)]
    pub not_web_ready: Option<bool>,
    #[serde(default)]
    pub binge_group: Option<String>,
    #[serde(default)]
    pub country_whitelist: Option<Vec<String>>,
}

impl MetaDetail {
    pub fn seasons(&self) -> Vec<i32> {
        let mut seasons: Vec<i32> = self
            .videos
            .iter()
            .filter_map(|video| video.season)
            .collect();
        seasons.sort_unstable();
        seasons.dedup();
        // Place regular seasons (1, 2, ...) before specials (0) when both exist.
        seasons.sort_by_key(|&s| if s == 0 { i32::MAX } else { s });
        seasons
    }

    pub fn episodes_for_season(&self, season: i32) -> Vec<&Video> {
        let mut episodes: Vec<&Video> = self
            .videos
            .iter()
            .filter(|video| video.season == Some(season))
            .collect();
        episodes.sort_by_key(|video| video.episode.unwrap_or(i32::MAX));
        episodes
    }

    pub fn find_video(&self, video_id: &str) -> Option<&Video> {
        self.videos.iter().find(|video| video.id == video_id)
    }

    /// Returns the next episode following `current_video_id` in season/episode order,
    /// rolling across regular seasons without jumping from regular seasons into Specials (0).
    pub fn next_episode(&self, current_video_id: &str) -> Option<&Video> {
        let current = self.find_video(current_video_id)?;
        let current_season = current.season?;
        let seasons = self.seasons();
        let season_idx = seasons.iter().position(|&s| s == current_season)?;
        let season_eps = self.episodes_for_season(current_season);
        let ep_idx = season_eps.iter().position(|v| v.id == current_video_id)?;
        if let Some(next) = season_eps.get(ep_idx + 1) {
            return Some(*next);
        }
        let next_season = *seasons.get(season_idx + 1)?;
        if current_season != 0 && next_season == 0 {
            return None;
        }
        self.episodes_for_season(next_season).into_iter().next()
    }
}

impl Stream {
    pub fn display_title(&self) -> String {
        self.name
            .clone()
            .or_else(|| self.title.clone())
            .unwrap_or_else(|| "Stream".to_string())
    }

    pub fn display_subtitle(&self) -> String {
        if let Some(description) = &self.description {
            if !description.trim().is_empty() {
                return description.clone();
            }
        }
        if let Some(title) = &self.title {
            if !title.trim().is_empty() {
                return title.clone();
            }
        }
        if let Some(url) = &self.url {
            return url.clone();
        }
        if let Some(external) = &self.external_url {
            return external.clone();
        }
        if let Some(yt_id) = &self.yt_id {
            return format!("YouTube: {yt_id}");
        }
        if let Some(info_hash) = &self.info_hash {
            return format!("Torrent: {info_hash}");
        }
        "External stream".to_string()
    }

    pub fn launch_uri(&self) -> Option<String> {
        if let Some(url) = &self.url {
            if !url.trim().is_empty() {
                return Some(url.clone());
            }
        }
        if let Some(external_url) = &self.external_url {
            if !external_url.trim().is_empty() {
                return Some(external_url.clone());
            }
        }
        if let Some(yt_id) = &self.yt_id {
            if !yt_id.trim().is_empty() {
                return Some(format!("https://www.youtube.com/watch?v={}", yt_id.trim()));
            }
        }
        if let Some(info_hash) = &self.info_hash {
            let hash = info_hash.trim();
            if !hash.is_empty() {
                return Some(format!("magnet:?xt=urn:btih:{hash}"));
            }
        }
        None
    }

    /// Returns a direct HTTP(S) media URL suitable for embedded libmpv playback,
    /// including routing `infoHash` torrent streams through a local Stremio streaming server when configured.
    pub fn embedded_playback_url(&self, streaming_server_url: Option<&str>) -> Option<String> {
        if let Some(url) = &self.url {
            let trimmed = url.trim();
            if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                return Some(trimmed.to_string());
            }
        }
        if let (Some(info_hash), Some(server)) = (&self.info_hash, streaming_server_url) {
            let hash = info_hash.trim();
            let server = server.trim().trim_end_matches('/');
            if !hash.is_empty() && !server.is_empty() {
                let idx = self.file_idx.unwrap_or(0);
                return Some(format!("{server}/{hash}/{idx}"));
            }
        }
        None
    }
}

/// Converts a `stremio://` protocol activation link into a standard HTTPS addon manifest URL.
pub fn parse_stremio_protocol_uri(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    let rest = trimmed
        .strip_prefix("stremio://")
        .or_else(|| trimmed.strip_prefix("STREMIO://"))?;
    let rest = rest.trim_start_matches('/');
    if rest.is_empty() {
        return None;
    }
    if rest.starts_with("http://") || rest.starts_with("https://") {
        Some(rest.to_string())
    } else {
        Some(format!("https://{rest}"))
    }
}

/// Returns true for `http(s)` URLs, the only kind addon-supplied media, image, and subtitle
/// links may use. Rejects `file://`, UNC, and local paths, which could leak NTLM credentials.
pub fn is_http_url(value: &str) -> bool {
    Url::parse(value.trim()).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

/// Validates a link before it is handed to the Windows shell, returning its normalized form.
/// Stream links come from untrusted addons, and `ShellExecuteW` would run local or UNC
/// executables and arbitrary protocol handlers, so only known-safe schemes are allowed.
pub fn sanitize_external_uri(uri: &str) -> Option<String> {
    let url = Url::parse(uri.trim()).ok()?;
    matches!(url.scheme(), "http" | "https" | "magnet").then(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_uris_are_limited_to_safe_schemes() {
        for ok in [
            "https://example.com/watch?v=1",
            "http://127.0.0.1:11470/abc/0",
            "magnet:?xt=urn:btih:0123456789abcdef",
        ] {
            assert_eq!(sanitize_external_uri(ok).as_deref(), Some(ok));
        }
        for bad in [
            r"C:\Windows\System32\calc.exe",
            r"\\evil.example\share\payload.exe",
            "//evil.example/share/payload.exe",
            "file:///C:/Windows/System32/calc.exe",
            "file://evil.example/share/payload.exe",
            "FILE://evil.example/share/payload.exe",
            "calc.exe",
            "search-ms:query=x",
            "javascript:alert(1)",
            "",
        ] {
            assert_eq!(sanitize_external_uri(bad), None, "{bad}");
            assert!(!is_http_url(bad), "{bad}");
        }
        assert!(is_http_url("HTTPS://example.com/poster.jpg"));
        assert!(!is_http_url("magnet:?xt=urn:btih:0123456789abcdef"));
    }

    #[test]
    fn seasons_put_regular_before_specials() {
        let meta = MetaDetail {
            id: "tt0944947".to_string(),
            r#type: Some("series".to_string()),
            name: "Series".to_string(),
            poster: None,
            background: None,
            logo: None,
            description: None,
            release_info: None,
            imdb_rating: None,
            runtime: None,
            genres: vec![],
            director: vec![],
            cast: vec![],
            trailers: vec![],
            videos: vec![
                Video {
                    id: "tt:0:1".to_string(),
                    title: Some("Special".to_string()),
                    released: None,
                    season: Some(0),
                    episode: Some(1),
                    thumbnail: None,
                    overview: None,
                },
                Video {
                    id: "tt:2:1".to_string(),
                    title: Some("S2E1".to_string()),
                    released: None,
                    season: Some(2),
                    episode: Some(1),
                    thumbnail: None,
                    overview: None,
                },
                Video {
                    id: "tt:1:2".to_string(),
                    title: Some("S1E2".to_string()),
                    released: None,
                    season: Some(1),
                    episode: Some(2),
                    thumbnail: None,
                    overview: None,
                },
                Video {
                    id: "tt:1:1".to_string(),
                    title: Some("S1E1".to_string()),
                    released: None,
                    season: Some(1),
                    episode: Some(1),
                    thumbnail: None,
                    overview: None,
                },
            ],
        };

        assert_eq!(meta.seasons(), vec![1, 2, 0]);
        let s1 = meta.episodes_for_season(1);
        assert_eq!(s1.len(), 2);
        assert_eq!(s1[0].id, "tt:1:1");
        assert_eq!(s1[1].id, "tt:1:2");
        assert_eq!(meta.find_video("tt:1:2").and_then(|v| v.episode), Some(2));
        assert_eq!(
            meta.next_episode("tt:1:1").map(|v| v.id.as_str()),
            Some("tt:1:2")
        );
        assert_eq!(
            meta.next_episode("tt:1:2").map(|v| v.id.as_str()),
            Some("tt:2:1")
        );
        assert_eq!(meta.next_episode("tt:2:1"), None);
    }

    #[test]
    fn stream_launch_uri_prefers_direct_url_and_builds_magnet() {
        let direct = Stream {
            name: Some("HTTP".to_string()),
            title: None,
            description: None,
            url: Some("https://cdn.example.com/movie.mp4".to_string()),
            yt_id: None,
            info_hash: Some("deadbeef".to_string()),
            file_idx: None,
            external_url: None,
            behavior_hints: None,
        };
        assert_eq!(
            direct.launch_uri().as_deref(),
            Some("https://cdn.example.com/movie.mp4")
        );

        let torrent = Stream {
            name: None,
            title: None,
            description: None,
            url: None,
            yt_id: None,
            info_hash: Some("0123456789abcdef".to_string()),
            file_idx: Some(0),
            external_url: None,
            behavior_hints: None,
        };
        assert_eq!(
            torrent.launch_uri().as_deref(),
            Some("magnet:?xt=urn:btih:0123456789abcdef")
        );

        let yt = Stream {
            name: None,
            title: None,
            description: None,
            url: None,
            yt_id: Some("dQw4w9WgXcQ".to_string()),
            info_hash: None,
            file_idx: None,
            external_url: None,
            behavior_hints: None,
        };
        assert_eq!(
            yt.launch_uri().as_deref(),
            Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ")
        );

        assert_eq!(
            torrent
                .embedded_playback_url(Some("http://127.0.0.1:11470/"))
                .as_deref(),
            Some("http://127.0.0.1:11470/0123456789abcdef/0")
        );
        assert_eq!(torrent.embedded_playback_url(None), None);
    }

    #[test]
    fn stremio_protocol_uri_parses_addon_manifest_links() {
        assert_eq!(
            parse_stremio_protocol_uri("stremio://v3-cinemeta.strem.io/manifest.json").as_deref(),
            Some("https://v3-cinemeta.strem.io/manifest.json")
        );
        assert_eq!(
            parse_stremio_protocol_uri("stremio://https://addon.example.com/manifest.json")
                .as_deref(),
            Some("https://addon.example.com/manifest.json")
        );
        assert_eq!(parse_stremio_protocol_uri("https://example.com"), None);
    }

    #[test]
    fn language_codes_format_to_readable_names() {
        assert_eq!(display_language_name("eng"), "English");
        assert_eq!(display_language_name("nld"), "Dutch");
        assert_eq!(display_language_name("dut"), "Dutch");
        assert_eq!(display_language_name("fr-FR"), "French");
        assert_eq!(display_language_name("und"), "Unknown");
    }
}
