use crate::{FormatError, Result};
use serde::{Deserialize, Deserializer, Serialize};

pub const ORU_FEED_VERSION: &str = "1.0";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OruFeed {
    pub oru_feed_version: String,
    pub feed_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "deserialize_feed_authors", skip_serializing_if = "Vec::is_empty")]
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
    /// Optional reader interaction contract (likes/comments/auth) — additive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interactions: Option<FeedInteractions>,
    /// Optional author-declared discovery tags (e.g. `["rust", "philosophy", "persian"]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Optional author Blogroll / Webring — independent sites & `.oru` books recommended by this author.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recommends: Vec<FeedRecommendation>,
}

/// An independent website or `.oru` book recommended by an author inside `oru-feed.json` (Webring / Blogroll).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FeedRecommendation {
    pub title: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

/// Optional reader-interaction service metadata advertised in `oru-feed.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct FeedInteractions {
    #[serde(default)]
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub views_api_url: Option<String>,
    #[serde(default)]
    pub supports_likes: bool,
    #[serde(default)]
    pub supports_comments: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_comments_url: Option<String>,
}

/// Accepts both the canonical `[{ "name": "...", "url": "..." }]` author list and
/// the older/simpler `["Name"]` string list emitted by some static-site publishers.
#[derive(Deserialize)]
#[serde(untagged)]
enum FeedAuthorCompat {
    Object(FeedAuthor),
    Name(String),
}

fn deserialize_feed_authors<'de, D>(deserializer: D) -> std::result::Result<Vec<FeedAuthor>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<Vec<FeedAuthorCompat>>::deserialize(deserializer)?;
    Ok(raw
        .unwrap_or_default()
        .into_iter()
        .filter_map(|a| match a {
            FeedAuthorCompat::Object(author) => {
                let name = author.name.trim().to_string();
                if name.is_empty() {
                    None
                } else {
                    Some(FeedAuthor { name, url: author.url })
                }
            }
            FeedAuthorCompat::Name(name) => {
                let name = name.trim().to_string();
                if name.is_empty() {
                    None
                } else {
                    Some(FeedAuthor { name, url: None })
                }
            }
        })
        .collect())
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
        if let Some(inter) = &self.interactions {
            for (label, url) in [
                ("api_base_url", inter.api_base_url.as_deref()),
                ("views_api_url", inter.views_api_url.as_deref()),
                ("web_comments_url", inter.web_comments_url.as_deref()),
            ] {
                if let Some(u) = url {
                    if !(u.starts_with("https://") || u.starts_with("http://")) {
                        return Err(FormatError::InvalidFeed(format!(
                            "interactions.{label} must be an http(s) URL"
                        )));
                    }
                }
            }
        }
        for rec in &self.recommends {
            if rec.title.trim().is_empty() {
                return Err(FormatError::InvalidFeed(
                    "recommendation title must not be empty".to_string(),
                ));
            }
            let u = rec.url.trim();
            if !(u.starts_with("https://") || u.starts_with("http://")) {
                return Err(FormatError::InvalidFeed(format!(
                    "recommendation url '{u}' must use https:// or http://"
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


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feed_authors_accept_strings_and_objects() {
        let legacy = r#"{
            "oru_feed_version": "1.0",
            "feed_id": "en-seyalcraft-net",
            "title": "Seyal Writes",
            "authors": ["Seyal"],
            "updated_at": "2026-12-16T06:37:26.857Z",
            "items": [{
                "id": "en-seyalcraft-net-774d4429",
                "title": "Seyal Writes (2026-12-16)",
                "edition": "2026-12-16-774d4429",
                "published_at": "2026-12-16T06:37:26.857Z",
                "download_url": "https://en.seyalcraft.net/oru/site.oru",
                "size_bytes": 7416776,
                "sha256": "3cfdaa9a760ea916b358d113d7e59b49b494759cf5b5475f80243c141db63e37",
                "sync_manifest_url": "https://en.seyalcraft.net/oru/oru-sync.json",
                "sync_manifest_sha256": "4cfa7034bd08d7960e108e23f711cf2eb55d8d33fdac488410b0e0d55ce3c88b"
            }]
        }"#;
        let parsed: OruFeed = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.authors, vec![FeedAuthor { name: "Seyal".into(), url: None }]);
        parsed.validate().unwrap();

        let canonical = r#"{
            "oru_feed_version": "1.0",
            "feed_id": "demo",
            "title": "Demo",
            "authors": [{"name": "Seyal", "url": "https://en.seyalcraft.net/"}],
            "updated_at": "2026-12-16T00:00:00Z",
            "items": []
        }"#;
        let parsed: OruFeed = serde_json::from_str(canonical).unwrap();
        assert_eq!(parsed.authors[0].url.as_deref(), Some("https://en.seyalcraft.net/"));
        // Writers keep emitting the canonical object form.
        let serialized = serde_json::to_value(&parsed).unwrap();
        assert_eq!(serialized["authors"][0]["name"], "Seyal");
    }
}
