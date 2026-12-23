use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CatalogType {
    Movie,
    Series,
    Channel,
    Tv,
    Other(String),
}

impl CatalogType {
    pub fn as_str(&self) -> &str {
        match self {
            CatalogType::Movie => "movie",
            CatalogType::Series => "series",
            CatalogType::Channel => "channel",
            CatalogType::Tv => "tv",
            CatalogType::Other(s) => s.as_str(),
        }
    }
}

impl From<&str> for CatalogType {
    fn from(value: &str) -> Self {
        match value {
            "movie" => CatalogType::Movie,
            "series" => CatalogType::Series,
            "channel" => CatalogType::Channel,
            "tv" => CatalogType::Tv,
            other => CatalogType::Other(other.to_string()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CatalogItem {
    pub id: String,
    #[serde(default)]
    pub r#type: Option<String>,
    pub name: String,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub poster_shape: Option<String>,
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
pub struct Catalog {
    pub addon_name: String,
    pub addon_id: String,
    pub catalog_id: String,
    pub catalog_name: String,
    pub r#type: String,
    #[serde(default)]
    pub items: Vec<CatalogItem>,
}
