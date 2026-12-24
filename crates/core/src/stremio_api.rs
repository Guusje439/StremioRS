use crate::addon::{AddonCatalog, AddonManifest, AddonResource, AddonTransport};
use crate::catalog::{Catalog, CatalogItem};
use crate::library::LibraryItem;
use crate::meta::{MetaDetail, Stream, Subtitle};
use anyhow::{anyhow, Context, Result};
use parking_lot::RwLock;
use reqwest::Client;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use url::Url;

const DEFAULT_ADDON: &str = "https://v3-cinemeta.strem.io/manifest.json";
const OPENSUBTITLES_ADDON: &str = "https://opensubtitles-v3.strem.io/";
const MAX_CACHE_ENTRIES: usize = 128;
const CATALOG_CACHE_TTL: Duration = Duration::from_secs(120);
const META_CACHE_TTL: Duration = Duration::from_secs(300);

#[derive(Debug, Clone)]
struct CacheEntry<T> {
    value: T,
    expires_at: Instant,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StremioUserProfile {
    #[serde(default, rename = "_id", alias = "id")]
    pub id: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub fullname: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub date_registered: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
    #[serde(default)]
    pub trakt_connected: bool,
}

impl StremioUserProfile {
    pub fn display_name(&self) -> &str {
        self.fullname
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.email
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("Stremio User")
    }

    pub fn initials(&self) -> String {
        let name = self.display_name();
        let mut chars = name
            .split(|c: char| c.is_whitespace() || c == '@' || c == '.' || c == '_' || c == '-')
            .filter_map(|part| part.chars().next())
            .take(2)
            .collect::<String>();
        if chars.is_empty() {
            chars.push('S');
        }
        chars.to_uppercase()
    }

    pub fn member_since_date(&self) -> Option<&str> {
        self.date_registered
            .as_deref()
            .map(str::trim)
            .filter(|s| s.len() >= 10)
            .map(|s| &s[..10])
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StremioCredentials {
    pub auth_key: Option<String>,
    pub email: Option<String>,
    #[serde(default)]
    pub profile: Option<StremioUserProfile>,
}

#[derive(Debug, Clone)]
pub struct StremioApiClient {
    http: Client,
    base_url: String,
    catalog_cache: Arc<RwLock<HashMap<String, CacheEntry<Catalog>>>>,
    meta_cache: Arc<RwLock<HashMap<String, CacheEntry<MetaDetail>>>>,
}

#[derive(Debug, Deserialize)]
struct CatalogResponse {
    #[serde(default)]
    metas: Vec<CatalogItem>,
}

#[derive(Debug, Deserialize)]
struct MetaResponse {
    meta: MetaDetail,
}

#[derive(Debug, Deserialize)]
struct StreamsResponse {
    #[serde(default)]
    streams: Vec<Stream>,
}

#[derive(Debug, Deserialize)]
struct SubtitlesResponse {
    #[serde(default)]
    subtitles: Vec<Subtitle>,
}

#[derive(Debug, Serialize)]
struct LoginRequest<'a> {
    email: &'a str,
    password: &'a str,
    #[serde(rename = "type")]
    typ: &'a str,
}

#[derive(Debug, Deserialize)]
struct LoginResponse {
    #[serde(default)]
    result: Option<LoginResult>,
    #[serde(default)]
    error: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct LoginResult {
    #[serde(rename = "authKey")]
    auth_key: String,
    #[serde(default)]
    user: Option<LoginUser>,
}

#[derive(Debug, Deserialize)]
struct LoginUser {
    #[serde(default, rename = "_id", alias = "id")]
    id: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    fullname: Option<String>,
    #[serde(default)]
    avatar: Option<String>,
    #[serde(default, rename = "dateRegistered")]
    date_registered: Option<String>,
    #[serde(default, rename = "lastModified")]
    last_modified: Option<String>,
    #[serde(default)]
    trakt: Option<Value>,
}

impl LoginUser {
    fn into_profile(self, fallback_email: Option<&str>) -> StremioUserProfile {
        let trakt_connected = self
            .trakt
            .as_ref()
            .map(|v| !v.is_null() && v.as_object().map(|o| !o.is_empty()).unwrap_or(true))
            .unwrap_or(false);
        StremioUserProfile {
            id: self.id,
            email: self.email.or_else(|| fallback_email.map(str::to_string)),
            fullname: self.fullname,
            avatar: self.avatar,
            date_registered: self.date_registered,
            last_modified: self.last_modified,
            trakt_connected,
        }
    }
}

#[derive(Debug, Serialize)]
struct AuthOnlyRequest<'a> {
    #[serde(rename = "type")]
    typ: &'a str,
    #[serde(rename = "authKey")]
    auth_key: &'a str,
}

#[derive(Debug, Deserialize)]
struct GetUserResponse {
    #[serde(default)]
    result: Option<LoginUser>,
    #[serde(default)]
    error: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct BasicApiResponse {
    #[serde(default)]
    error: Option<Value>,
}

#[derive(Debug, Serialize)]
struct AddonCollectionSetRequest<'a> {
    #[serde(rename = "type")]
    typ: &'a str,
    #[serde(rename = "authKey")]
    auth_key: &'a str,
    addons: Vec<AddonCollectionSetItem<'a>>,
}

#[derive(Debug, Serialize)]
struct AddonCollectionSetItem<'a> {
    #[serde(rename = "transportUrl")]
    transport_url: &'a str,
    manifest: &'a AddonManifest,
}

#[derive(Debug, Serialize)]
struct AddonCollectionRequest<'a> {
    #[serde(rename = "type")]
    typ: &'a str,
    #[serde(rename = "authKey")]
    auth_key: &'a str,
    #[serde(default)]
    update: bool,
}

#[derive(Debug, Deserialize)]
struct AddonCollectionResponse {
    #[serde(default)]
    result: Option<AddonCollectionResult>,
    #[serde(default)]
    error: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct AddonCollectionResult {
    #[serde(default)]
    addons: Vec<AddonCollectionItem>,
}

#[derive(Debug, Deserialize)]
struct AddonCollectionItem {
    #[serde(rename = "transportUrl", alias = "transport_url")]
    transport_url: String,
    manifest: AddonManifest,
}

#[derive(Debug, Serialize)]
struct DatastoreGetRequest<'a> {
    #[serde(rename = "authKey")]
    auth_key: &'a str,
    collection: &'a str,
    all: bool,
}

#[derive(Debug, Deserialize)]
struct DatastoreGetResponse {
    #[serde(default)]
    result: Option<Vec<LibraryItem>>,
    #[serde(default)]
    error: Option<Value>,
}

#[derive(Debug, Serialize)]
struct DatastorePutRequest<'a> {
    #[serde(rename = "authKey")]
    auth_key: &'a str,
    collection: &'a str,
    changes: Vec<&'a LibraryItem>,
}

#[derive(Debug, Deserialize)]
struct DatastorePutResponse {
    #[serde(default)]
    error: Option<Value>,
}

fn format_api_error(error: &Value) -> String {
    if let Some(msg) = error.as_str() {
        return msg.to_string();
    }
    if let Some(msg) = error.get("message").and_then(|m| m.as_str()) {
        return msg.to_string();
    }
    error.to_string()
}

impl StremioApiClient {
    pub fn new() -> Result<Self> {
        let http = Client::builder()
            .user_agent("StremioRS/0.1 (Windows NT 10.0; Win64; x64)")
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(20))
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Duration::from_secs(60))
            .tcp_nodelay(true)
            .build()
            .context("failed to build HTTP client")?;
        Ok(Self {
            http,
            base_url: "https://api.strem.io".to_string(),
            catalog_cache: Arc::new(RwLock::new(HashMap::new())),
            meta_cache: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    pub fn clear_cache(&self) {
        self.catalog_cache.write().clear();
        self.meta_cache.write().clear();
    }

    pub fn default_addon_url() -> &'static str {
        DEFAULT_ADDON
    }

    pub async fn login(&self, email: &str, password: &str) -> Result<StremioCredentials> {
        let body = LoginRequest {
            email,
            password,
            typ: "Login",
        };
        let resp: LoginResponse = self
            .http
            .post(format!("{}/api/login", self.base_url))
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if let Some(err) = resp.error {
            return Err(anyhow!(format_api_error(&err)));
        }
        let result = resp.result.ok_or_else(|| anyhow!("missing login result"))?;
        let profile = result.user.map(|u| u.into_profile(Some(email)));
        let resolved_email = profile
            .as_ref()
            .and_then(|p| p.email.clone())
            .or_else(|| Some(email.to_string()));
        Ok(StremioCredentials {
            auth_key: Some(result.auth_key),
            email: resolved_email,
            profile,
        })
    }

    pub async fn register(&self, email: &str, password: &str) -> Result<StremioCredentials> {
        let body = LoginRequest {
            email,
            password,
            typ: "Register",
        };
        let resp: LoginResponse = self
            .http
            .post(format!("{}/api/register", self.base_url))
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if let Some(err) = resp.error {
            return Err(anyhow!(format_api_error(&err)));
        }
        let result = resp
            .result
            .ok_or_else(|| anyhow!("missing register result"))?;
        let profile = result.user.map(|u| u.into_profile(Some(email)));
        let resolved_email = profile
            .as_ref()
            .and_then(|p| p.email.clone())
            .or_else(|| Some(email.to_string()));
        Ok(StremioCredentials {
            auth_key: Some(result.auth_key),
            email: resolved_email,
            profile,
        })
    }

    pub async fn fetch_user_profile(
        &self,
        creds: &StremioCredentials,
    ) -> Result<Option<StremioUserProfile>> {
        let Some(auth_key) = creds.auth_key.as_deref() else {
            return Ok(None);
        };
        let body = AuthOnlyRequest {
            typ: "GetUser",
            auth_key,
        };
        let resp: GetUserResponse = self
            .http
            .post(format!("{}/api/getUser", self.base_url))
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if let Some(err) = resp.error {
            return Err(anyhow!(format_api_error(&err)));
        }
        Ok(resp.result.map(|u| u.into_profile(creds.email.as_deref())))
    }

    pub async fn logout(&self, creds: &StremioCredentials) -> Result<()> {
        let Some(auth_key) = creds.auth_key.as_deref() else {
            return Ok(());
        };
        let body = AuthOnlyRequest {
            typ: "Logout",
            auth_key,
        };
        let resp: BasicApiResponse = self
            .http
            .post(format!("{}/api/logout", self.base_url))
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if let Some(err) = resp.error {
            return Err(anyhow!(format_api_error(&err)));
        }
        Ok(())
    }

    pub async fn save_addon_collection(
        &self,
        creds: &StremioCredentials,
        addons: &[AddonTransport],
    ) -> Result<()> {
        let Some(auth_key) = creds.auth_key.as_deref() else {
            return Ok(());
        };
        let items = addons
            .iter()
            .map(|a| AddonCollectionSetItem {
                transport_url: &a.manifest_url,
                manifest: &a.manifest,
            })
            .collect();
        let body = AddonCollectionSetRequest {
            typ: "AddonCollectionSet",
            auth_key,
            addons: items,
        };
        let resp: BasicApiResponse = self
            .http
            .post(format!("{}/api/addonCollectionSet", self.base_url))
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if let Some(err) = resp.error {
            return Err(anyhow!(format_api_error(&err)));
        }
        Ok(())
    }

    pub async fn fetch_addon_collection(
        &self,
        creds: &StremioCredentials,
    ) -> Result<Vec<AddonTransport>> {
        let Some(auth_key) = creds.auth_key.as_deref() else {
            return Ok(vec![self.fetch_addon(DEFAULT_ADDON).await?]);
        };
        let body = AddonCollectionRequest {
            typ: "AddonCollectionGet",
            auth_key,
            update: true,
        };
        let resp: AddonCollectionResponse = self
            .http
            .post(format!("{}/api/addonCollectionGet", self.base_url))
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if let Some(err) = resp.error {
            return Err(anyhow!(format_api_error(&err)));
        }
        let addons = resp
            .result
            .map(|r| r.addons)
            .unwrap_or_default()
            .into_iter()
            .map(|a| AddonTransport::new(a.transport_url, a.manifest))
            .collect::<Vec<_>>();
        if addons.is_empty() {
            Ok(vec![self.fetch_addon(DEFAULT_ADDON).await?])
        } else {
            Ok(addons)
        }
    }

    pub async fn fetch_library(&self, creds: &StremioCredentials) -> Result<Vec<LibraryItem>> {
        let Some(auth_key) = creds.auth_key.as_deref() else {
            return Ok(Vec::new());
        };
        let body = DatastoreGetRequest {
            auth_key,
            collection: "libraryItem",
            all: true,
        };
        let resp: DatastoreGetResponse = self
            .http
            .post(format!("{}/api/datastoreGet", self.base_url))
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if let Some(err) = resp.error {
            return Err(anyhow!(format_api_error(&err)));
        }
        Ok(resp.result.unwrap_or_default())
    }

    pub async fn save_library_item(
        &self,
        creds: &StremioCredentials,
        item: &LibraryItem,
    ) -> Result<()> {
        let Some(auth_key) = creds.auth_key.as_deref() else {
            return Ok(());
        };
        let body = DatastorePutRequest {
            auth_key,
            collection: "libraryItem",
            changes: vec![item],
        };
        let resp: DatastorePutResponse = self
            .http
            .post(format!("{}/api/datastorePut", self.base_url))
            .json(&body)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        if let Some(err) = resp.error {
            return Err(anyhow!(format_api_error(&err)));
        }
        Ok(())
    }

    pub async fn fetch_addon(&self, manifest_url: &str) -> Result<AddonTransport> {
        let manifest: AddonManifest = self.get_json(manifest_url).await?;
        Ok(AddonTransport::new(manifest_url.to_string(), manifest))
    }

    pub async fn fetch_catalog(
        &self,
        addon: &AddonTransport,
        catalog: &AddonCatalog,
        extra: &[(&str, &str)],
    ) -> Result<Catalog> {
        let base = addon_base_url(&addon.manifest_url)?;
        let mut path = format!("catalog/{}/{}.json", catalog.r#type, catalog.id);
        if !extra.is_empty() {
            let mut encoded: Vec<String> = Vec::new();
            for (k, v) in extra {
                if !v.is_empty() {
                    encoded.push(format!("{}={}", k, urlencoding(v)));
                }
            }
            if !encoded.is_empty() {
                path = format!(
                    "catalog/{}/{}/{}.json",
                    catalog.r#type,
                    catalog.id,
                    encoded.join("&")
                );
            }
        }
        let url = join_base(&base, &path)?;
        if let Some(entry) = self.catalog_cache.read().get(&url) {
            if entry.expires_at > Instant::now() {
                return Ok(entry.value.clone());
            }
        }
        let resp: CatalogResponse = self.get_json(&url).await?;
        let result = Catalog {
            addon_name: addon.manifest.name.clone(),
            addon_id: addon.manifest.id.clone(),
            catalog_id: catalog.id.clone(),
            catalog_name: catalog.name.clone().unwrap_or_else(|| catalog.id.clone()),
            r#type: catalog.r#type.clone(),
            items: resp.metas,
        };
        {
            let mut cache = self.catalog_cache.write();
            if cache.len() >= MAX_CACHE_ENTRIES {
                let now = Instant::now();
                cache.retain(|_, v| v.expires_at > now);
                if cache.len() >= MAX_CACHE_ENTRIES {
                    cache.clear();
                }
            }
            cache.insert(
                url,
                CacheEntry {
                    value: result.clone(),
                    expires_at: Instant::now() + CATALOG_CACHE_TTL,
                },
            );
        }
        Ok(result)
    }

    pub async fn fetch_meta(
        &self,
        addon: &AddonTransport,
        r#type: &str,
        id: &str,
    ) -> Result<MetaDetail> {
        let base = addon_base_url(&addon.manifest_url)?;
        let url = join_base(&base, &format!("meta/{}/{}.json", r#type, urlencoding(id)))?;
        if let Some(entry) = self.meta_cache.read().get(&url) {
            if entry.expires_at > Instant::now() {
                return Ok(entry.value.clone());
            }
        }
        let resp: MetaResponse = self.get_json(&url).await?;
        {
            let mut cache = self.meta_cache.write();
            if cache.len() >= MAX_CACHE_ENTRIES {
                let now = Instant::now();
                cache.retain(|_, v| v.expires_at > now);
                if cache.len() >= MAX_CACHE_ENTRIES {
                    cache.clear();
                }
            }
            cache.insert(
                url,
                CacheEntry {
                    value: resp.meta.clone(),
                    expires_at: Instant::now() + META_CACHE_TTL,
                },
            );
        }
        Ok(resp.meta)
    }

    pub async fn fetch_streams(
        &self,
        addon: &AddonTransport,
        r#type: &str,
        id: &str,
    ) -> Result<Vec<Stream>> {
        let base = addon_base_url(&addon.manifest_url)?;
        let url = join_base(
            &base,
            &format!("stream/{}/{}.json", r#type, urlencoding(id)),
        )?;
        let resp: StreamsResponse = self.get_json(&url).await?;
        Ok(resp.streams)
    }

    pub async fn fetch_subtitles(
        &self,
        addon: &AddonTransport,
        r#type: &str,
        id: &str,
    ) -> Result<Vec<Subtitle>> {
        let base = addon_base_url(&addon.manifest_url)?;
        let url = join_base(
            &base,
            &format!("subtitles/{}/{}.json", r#type, urlencoding(id)),
        )?;
        let resp: SubtitlesResponse = self.get_json(&url).await?;
        Ok(resp.subtitles)
    }

    pub async fn fetch_opensubtitles_fallback(
        &self,
        r#type: &str,
        id: &str,
    ) -> Result<Vec<Subtitle>> {
        let base = Url::parse(OPENSUBTITLES_ADDON)?;
        let url = join_base(
            &base,
            &format!("subtitles/{}/{}.json", r#type, urlencoding(id)),
        )?;
        let resp: SubtitlesResponse = self.get_json(&url).await?;
        Ok(resp.subtitles)
    }

    pub fn addon_supports(
        &self,
        addon: &AddonTransport,
        resource: &str,
        r#type: Option<&str>,
        id: Option<&str>,
    ) -> bool {
        addon.manifest.resources.iter().any(|r| match r {
            AddonResource::Name(name) => name == resource,
            AddonResource::Full {
                name,
                types,
                id_prefixes,
            } => {
                if name != resource {
                    return false;
                }
                if let Some(t) = r#type {
                    if !types.is_empty() && !types.iter().any(|x| x == t) {
                        return false;
                    }
                }
                if let Some(id) = id {
                    if let Some(prefixes) = id_prefixes {
                        if !prefixes.iter().any(|p| id.starts_with(p)) {
                            return false;
                        }
                    }
                }
                true
            }
        }) && (r#type.is_none()
            || addon.manifest.types.is_empty()
            || addon
                .manifest
                .types
                .iter()
                .any(|t| Some(t.as_str()) == r#type))
    }

    async fn get_json<T: DeserializeOwned>(&self, url: &str) -> Result<T> {
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .with_context(|| format!("request failed: {url}"))?
            .error_for_status()
            .with_context(|| format!("bad status: {url}"))?;
        resp.json::<T>()
            .await
            .with_context(|| format!("invalid json: {url}"))
    }
}

fn addon_base_url(manifest_url: &str) -> Result<Url> {
    let mut url = Url::parse(manifest_url).context("invalid addon manifest url")?;
    // manifest URL ends with /manifest.json; base is its parent.
    let mut segments: Vec<String> = url
        .path_segments()
        .map(|s| s.map(|x| x.to_string()).collect())
        .unwrap_or_else(Vec::new);
    if segments.last().map(|s| s.as_str()) == Some("manifest.json") {
        segments.pop();
    }
    let base_path = if segments.is_empty() {
        "/".to_string()
    } else {
        format!("/{}/", segments.join("/"))
    };
    url.set_path(&base_path);
    url.set_query(None);
    url.set_fragment(None);
    Ok(url)
}

fn join_base(base: &Url, path: &str) -> Result<String> {
    Ok(base.join(path)?.to_string())
}

fn urlencoding(s: &str) -> String {
    // Minimal percent-encoding for path segments used by addon protocol.
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addon_base_url_strips_manifest_filename() {
        let base = addon_base_url("https://v3-cinemeta.strem.io/manifest.json").unwrap();
        assert_eq!(base.as_str(), "https://v3-cinemeta.strem.io/");

        let nested =
            addon_base_url("https://addon.example.com/custom/config/manifest.json?foo=1").unwrap();
        assert_eq!(nested.as_str(), "https://addon.example.com/custom/config/");
    }

    #[test]
    fn urlencoding_encodes_spaces_and_colons() {
        assert_eq!(urlencoding("tt0944947:1:1"), "tt0944947%3A1%3A1");
        assert_eq!(urlencoding("the matrix"), "the%20matrix");
    }

    #[test]
    fn addon_collection_deserializes_camel_case_transport_url() {
        let json = r#"{
            "result": {
                "addons": [{
                    "transportUrl": "https://v3-cinemeta.strem.io/manifest.json",
                    "manifest": {
                        "id": "com.linvo.cinemeta",
                        "name": "Cinemeta",
                        "version": "3.0.1"
                    }
                }]
            }
        }"#;
        let parsed: AddonCollectionResponse = serde_json::from_str(json).unwrap();
        let addons = parsed.result.unwrap().addons;
        assert_eq!(addons.len(), 1);
        assert_eq!(
            addons[0].transport_url,
            "https://v3-cinemeta.strem.io/manifest.json"
        );
    }

    #[test]
    fn api_error_handles_object_and_string() {
        let obj: LoginResponse =
            serde_json::from_str(r#"{"error":{"message":"Invalid credentials","code":1}}"#)
                .unwrap();
        assert_eq!(
            format_api_error(obj.error.as_ref().unwrap()),
            "Invalid credentials"
        );

        let text: LoginResponse = serde_json::from_str(r#"{"error":"Rate limited"}"#).unwrap();
        assert_eq!(
            format_api_error(text.error.as_ref().unwrap()),
            "Rate limited"
        );
    }

    #[test]
    fn datastore_get_deserializes_library_items_with_underscore_id() {
        let json = r#"{
            "result": [{
                "_id": "tt0133093",
                "type": "movie",
                "name": "The Matrix",
                "removed": false,
                "state": {
                    "timeOffset": 1800,
                    "duration": 7200
                }
            }]
        }"#;
        let parsed: DatastoreGetResponse = serde_json::from_str(json).unwrap();
        let items = parsed.result.unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "tt0133093");
        assert_eq!(items[0].progress_fraction(), Some(0.25));
    }

    #[test]
    fn addon_supports_respects_resource_type_and_prefix() {
        let client = StremioApiClient::new().unwrap();
        let addon = AddonTransport::new(
            "https://example.com/manifest.json",
            AddonManifest {
                id: "test.addon".to_string(),
                name: "Test".to_string(),
                version: "1.0.0".to_string(),
                description: None,
                logo: None,
                background: None,
                types: vec!["movie".to_string(), "series".to_string()],
                catalogs: vec![],
                resources: vec![
                    AddonResource::Name("meta".to_string()),
                    AddonResource::Full {
                        name: "stream".to_string(),
                        types: vec!["movie".to_string()],
                        id_prefixes: Some(vec!["tt".to_string()]),
                    },
                ],
                id_prefixes: None,
            },
        );

        assert!(client.addon_supports(&addon, "meta", Some("series"), Some("tt123")));
        assert!(client.addon_supports(&addon, "stream", Some("movie"), Some("tt123")));
        assert!(!client.addon_supports(&addon, "stream", Some("series"), Some("tt123")));
        assert!(!client.addon_supports(&addon, "stream", Some("movie"), Some("kitsu:1")));
    }

    #[test]
    fn get_user_response_parses_profile_and_trakt() {
        let json = r#"{
            "result": {
                "_id": "5f9a1234",
                "email": "neo@matrix.io",
                "fullname": "Thomas Anderson",
                "avatar": "https://example.com/neo.png",
                "dateRegistered": "2023-05-14T10:00:00.000Z",
                "trakt": { "access_token": "abc" }
            }
        }"#;
        let parsed: GetUserResponse = serde_json::from_str(json).unwrap();
        let profile = parsed.result.unwrap().into_profile(None);
        assert_eq!(profile.display_name(), "Thomas Anderson");
        assert_eq!(profile.initials(), "TA");
        assert_eq!(profile.member_since_date(), Some("2023-05-14"));
        assert!(profile.trakt_connected);
    }
}
