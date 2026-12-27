use crate::addon::AddonTransport;
use crate::library::LibraryItem;
use crate::stremio_api::StremioCredentials;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tracing::warn;

pub const DEFAULT_STREAMING_SERVER_URL: &str = "http://127.0.0.1:11470";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum BackdropPreference {
    #[default]
    Acrylic,
    MicaAlt,
    MicaBase,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppPreferences {
    #[serde(default)]
    pub backdrop: BackdropPreference,
    #[serde(default = "default_mica_alt")]
    pub mica_alt: bool,
    #[serde(default)]
    pub theme: ThemePreference,
    #[serde(default = "default_streaming_server_url")]
    pub streaming_server_url: String,
    #[serde(default = "default_window_width")]
    pub window_width: i32,
    #[serde(default = "default_window_height")]
    pub window_height: i32,
}

fn default_mica_alt() -> bool {
    true
}

fn default_streaming_server_url() -> String {
    DEFAULT_STREAMING_SERVER_URL.to_string()
}

fn default_window_width() -> i32 {
    1360
}

fn default_window_height() -> i32 {
    860
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            backdrop: BackdropPreference::default(),
            mica_alt: default_mica_alt(),
            theme: ThemePreference::default(),
            streaming_server_url: default_streaming_server_url(),
            window_width: default_window_width(),
            window_height: default_window_height(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedState {
    #[serde(default)]
    pub credentials: StremioCredentials,
    #[serde(default)]
    pub addons: Vec<AddonTransport>,
    #[serde(default)]
    pub library: Vec<LibraryItem>,
    #[serde(default)]
    pub preferences: AppPreferences,
}

pub fn default_state_path() -> PathBuf {
    if let Ok(override_path) = std::env::var("STREMIO_RS_STATE_PATH") {
        let trimmed = override_path.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }

    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        if !local_app_data.trim().is_empty() {
            return PathBuf::from(local_app_data)
                .join("StremioRS")
                .join("state.json");
        }
    }

    if let Ok(xdg_data_home) = std::env::var("XDG_DATA_HOME") {
        if !xdg_data_home.trim().is_empty() {
            return PathBuf::from(xdg_data_home)
                .join("stremio-rs")
                .join("state.json");
        }
    }

    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("stremio-rs")
                .join("state.json");
        }
    }

    std::env::temp_dir().join("StremioRS").join("state.json")
}

pub fn load_state(path: &Path) -> Option<PersistedState> {
    let raw = match std::fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            warn!("failed to read persisted state {}: {err}", path.display());
            return None;
        }
    };

    match serde_json::from_str::<PersistedState>(&raw) {
        Ok(state) => Some(state),
        Err(err) => {
            warn!("failed to parse persisted state {}: {err}", path.display());
            None
        }
    }
}

pub fn save_state(path: &Path, state: &PersistedState) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create state directory {}", parent.display()))?;
    }

    let json =
        serde_json::to_string_pretty(state).context("failed to serialize persisted state")?;
    let tmp_path = path.with_extension("json.tmp");
    std::fs::write(&tmp_path, &json)
        .with_context(|| format!("failed to write temp state file {}", tmp_path.display()))?;
    if std::fs::rename(&tmp_path, path).is_err() {
        std::fs::write(path, &json)
            .with_context(|| format!("failed to write state file {}", path.display()))?;
        let _ = std::fs::remove_file(&tmp_path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::addon::AddonManifest;

    #[test]
    fn roundtrip_persisted_state() {
        let dir =
            std::env::temp_dir().join(format!("stremio-rs-storage-test-{}", std::process::id()));
        let path = dir.join("state.json");
        let _ = std::fs::remove_dir_all(&dir);

        assert!(load_state(&path).is_none());

        let state = PersistedState {
            credentials: StremioCredentials {
                auth_key: Some("secret-token".to_string()),
                email: Some("user@example.com".to_string()),
                profile: None,
            },
            addons: vec![AddonTransport::new(
                "https://v3-cinemeta.strem.io/manifest.json",
                AddonManifest {
                    id: "com.linvo.cinemeta".to_string(),
                    name: "Cinemeta".to_string(),
                    version: "3.0.0".to_string(),
                    description: None,
                    logo: None,
                    background: None,
                    types: vec!["movie".to_string()],
                    catalogs: vec![],
                    resources: vec![],
                    id_prefixes: None,
                },
            )],
            library: vec![LibraryItem {
                id: "tt0133093".to_string(),
                r#type: "movie".to_string(),
                name: "The Matrix".to_string(),
                poster: Some("https://example.com/matrix.jpg".to_string()),
                poster_shape: Some("poster".to_string()),
                removed: false,
                temp: false,
                ctime: None,
                mtime: None,
                state: Default::default(),
            }],
            preferences: AppPreferences {
                backdrop: BackdropPreference::MicaBase,
                mica_alt: false,
                theme: ThemePreference::Dark,
                streaming_server_url: "http://127.0.0.1:11470".to_string(),
                window_width: 1440,
                window_height: 900,
            },
        };

        save_state(&path, &state).expect("save should succeed");
        let loaded = load_state(&path).expect("saved state should load");
        assert_eq!(
            loaded.credentials.email.as_deref(),
            Some("user@example.com")
        );
        assert_eq!(loaded.addons.len(), 1);
        assert_eq!(loaded.library.len(), 1);
        assert_eq!(loaded.library[0].id, "tt0133093");
        assert_eq!(loaded.preferences.backdrop, BackdropPreference::MicaBase);
        assert!(!loaded.preferences.mica_alt);
        assert_eq!(loaded.preferences.window_width, 1440);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
