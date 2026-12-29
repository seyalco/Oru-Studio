use crate::{FeedAuthor, FormatError, Result};
use serde::{Deserialize, Serialize};

pub const ORU_CATALOG_VERSION: &str = "1.0";

/// Static, decentralized Explore Catalog (`oru-catalog.json` v1.0) or shareable Subscription Pack
/// (`.oru-pack.json`). Can be hosted on any static host (GitHub Pages, Cloudflare Pages, personal
/// website, LAN, or local file) with zero central server requirement.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OruCatalog {
    pub oru_catalog_version: String,
    pub catalog_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curator: Option<FeedAuthor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub updated_at: String,
    #[serde(default)]
    pub entries: Vec<CatalogEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatalogEntry {
    pub title: String,
    /// Subscription target: website URL, `oru-feed.json`, `.oru`, `.zip`, or RSS/Atom feed URL.
    pub url: String,
    /// `"oru"` | `"rss_site"` | `"static_zip"` (advisory hint; Oru Studio still auto-discovers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favicon_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Primary content rhythm hint: `"article"` | `"book"` | `"thread"` | `"media"` | `"mixed"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Optional human curator note explaining *why* this site/book is worth reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub featured_note: Option<String>,
}

impl OruCatalog {
    pub fn validate(&self) -> Result<()> {
        if !self.oru_catalog_version.starts_with("1.") {
            return Err(FormatError::InvalidFeed(format!(
                "unsupported oru_catalog_version '{}'; expected 1.x",
                self.oru_catalog_version
            )));
        }
        if self.catalog_id.trim().is_empty() || self.title.trim().is_empty() {
            return Err(FormatError::InvalidFeed(
                "catalog_id and title must not be empty".to_string(),
            ));
        }
        for entry in &self.entries {
            entry.validate()?;
        }
        Ok(())
    }
}

impl CatalogEntry {
    pub fn validate(&self) -> Result<()> {
        if self.title.trim().is_empty() {
            return Err(FormatError::InvalidFeed(
                "catalog entry title must not be empty".to_string(),
            ));
        }
        let u = self.url.trim();
        if !(u.starts_with("https://") || u.starts_with("http://")) {
            return Err(FormatError::InvalidFeed(format!(
                "catalog entry url '{u}' must use https:// or http://"
            )));
        }
        if let Some(dir) = &self.dir {
            if !matches!(dir.as_str(), "rtl" | "ltr" | "auto") {
                return Err(FormatError::InvalidFeed(format!(
                    "invalid catalog entry dir '{dir}'"
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_validates_entries_and_rejects_non_http_urls() {
        let valid = OruCatalog {
            oru_catalog_version: ORU_CATALOG_VERSION.to_string(),
            catalog_id: "persian-indie-web".to_string(),
            title: "Persian Independent Web".to_string(),
            description: Some("Thoughtful independent blogs and .oru books.".to_string()),
            curator: Some(FeedAuthor {
                name: "Seyal".to_string(),
                url: Some("https://en.seyalcraft.net".to_string()),
            }),
            icon: Some("🧭".to_string()),
            language: Some("fa".to_string()),
            updated_at: "2026-12-29T00:00:00Z".to_string(),
            entries: vec![CatalogEntry {
                title: "Seyalcraft (FA)".to_string(),
                url: "https://fa.seyalcraft.net".to_string(),
                kind: Some("oru".to_string()),
                author: Some("Seyal".to_string()),
                description: Some("Essays and notes.".to_string()),
                language: Some("fa".to_string()),
                dir: Some("rtl".to_string()),
                favicon_url: None,
                tags: vec!["essays".to_string(), "tech".to_string()],
                format: Some("article".to_string()),
                featured_note: Some("Native Level-2 Oru Astro site.".to_string()),
            }],
        };
        valid.validate().unwrap();
        let json = serde_json::to_string(&valid).unwrap();
        let roundtrip: OruCatalog = serde_json::from_str(&json).unwrap();
        assert_eq!(roundtrip, valid);

        let mut bad = valid.clone();
        bad.entries[0].url = "javascript:alert(1)".to_string();
        assert!(bad.validate().is_err());
    }
}
