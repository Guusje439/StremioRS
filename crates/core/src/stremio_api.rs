use crate::addon::{AddonCatalog, AddonManifest, AddonResource, AddonTransport};
use crate::catalog::{Catalog, CatalogItem};
use crate::meta::{MetaDetail, Stream};
use anyhow::{anyhow, Context, Result};
use reqwest::Client;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use url::Url;

const DEFAULT_ADDON: &str = "https://v3-cinemeta.strem.io/manifest.json";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StremioCredentials {
    pub auth_key: Option<String>,
    pub email: Option<String>,
}

#[derive(Debug, Clone)]
pub struct StremioApiClient {
    http: Client,
    base_url: String,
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
    error: Option<String>,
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
    #[serde(default)]
    email: Option<String>,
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
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AddonCollectionResult {
    #[serde(default)]
    addons: Vec<AddonCollectionItem>,
}

#[derive(Debug, Deserialize)]
struct AddonCollectionItem {
    transport_url: String,
    manifest: AddonManifest,
}

impl StremioApiClient {
    pub fn new() -> Result<Self> {
        let http = Client::builder()
            .user_agent("StremioRS/0.1")
            .timeout(Duration::from_secs(20))
            .build()
            .context("failed to build HTTP client")?;
        Ok(Self {
            http,
            base_url: "https://api.strem.io".to_string(),
        })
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
            return Err(anyhow!(err));
        }
        let result = resp.result.ok_or_else(|| anyhow!("missing login result"))?;
        Ok(StremioCredentials {
            auth_key: Some(result.auth_key),
            email: result
                .user
                .and_then(|u| u.email)
                .or_else(|| Some(email.to_string())),
        })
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
            return Err(anyhow!(err));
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
        let resp: CatalogResponse = self.get_json(&url).await?;
        Ok(Catalog {
            addon_name: addon.manifest.name.clone(),
            addon_id: addon.manifest.id.clone(),
            catalog_id: catalog.id.clone(),
            catalog_name: catalog.name.clone().unwrap_or_else(|| catalog.id.clone()),
            r#type: catalog.r#type.clone(),
            items: resp.metas,
        })
    }

    pub async fn fetch_meta(
        &self,
        addon: &AddonTransport,
        r#type: &str,
        id: &str,
    ) -> Result<MetaDetail> {
        let base = addon_base_url(&addon.manifest_url)?;
        let url = join_base(&base, &format!("meta/{}/{}.json", r#type, urlencoding(id)))?;
        let resp: MetaResponse = self.get_json(&url).await?;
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
