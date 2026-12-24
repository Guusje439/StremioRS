use serde::{Deserialize, Serialize};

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

    /// Returns a direct HTTP(S) media URL suitable for embedded Windows Media Foundation playback,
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
