use crate::{FormatError, Result};
use serde::{Deserialize, Serialize};

pub const ORU_FEED_VERSION: &str = "1.0";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OruFeed {
    pub oru_feed_version: String,
    pub feed_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<FeedAuthor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    pub updated_at: String,
    #[serde(default)]
    pub items: Vec<FeedItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FeedAuthor {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FeedItem {
    pub id: String,
    pub title: String,
    pub edition: String,
    pub published_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changelog: Option<String>,
    pub download_url: String,
    pub size_bytes: u64,
    pub sha256: String,
    /// Optional content-addressed delta sync manifest (`oru-sync.json`) URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_manifest_url: Option<String>,
    /// Optional SHA-256 of `oru-sync.json` for strict integrity verification before delta download.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_manifest_sha256: Option<String>,
}

impl OruFeed {
    pub fn validate(&self) -> Result<()> {
        if !self.oru_feed_version.starts_with("1.") {
            return Err(FormatError::InvalidFeed(format!(
                "unsupported oru_feed_version '{}'; expected 1.x",
                self.oru_feed_version
            )));
        }
        if self.feed_id.trim().is_empty() || self.title.trim().is_empty() {
            return Err(FormatError::InvalidFeed(
                "feed_id and title must not be empty".to_string(),
            ));
        }
        if let Some(dir) = &self.dir {
            if !matches!(dir.as_str(), "rtl" | "ltr" | "auto") {
                return Err(FormatError::InvalidFeed(format!(
                    "invalid feed dir '{dir}'"
                )));
            }
        }
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

impl FeedItem {
    pub fn validate(&self) -> Result<()> {
        if self.id.trim().is_empty()
            || self.title.trim().is_empty()
            || self.edition.trim().is_empty()
        {
            return Err(FormatError::InvalidFeed(
                "feed item id, title, and edition must not be empty".to_string(),
            ));
        }
        if !(self.download_url.starts_with("https://") || self.download_url.starts_with("http://"))
        {
            return Err(FormatError::InvalidFeed(format!(
                "download_url '{}' must use https:// or http://",
                self.download_url
            )));
        }
        if self.size_bytes == 0 {
            return Err(FormatError::InvalidFeed(format!(
                "item '{}' size_bytes must be > 0",
                self.id
            )));
        }
        if self.sha256.len() != 64 || !self.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(FormatError::InvalidFeed(format!(
                "item '{}' sha256 must be a 64-character hex digest",
                self.id
            )));
        }
        Ok(())
    }
}
