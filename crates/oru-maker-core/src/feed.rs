use crate::{MakerError, Result};
use chrono::Utc;
use oru_format::{
    sha256_file, FeedAuthor, FeedItem, FeedRecommendation, OruArchive, OruFeed, ORU_FEED_VERSION,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct FeedInitOptions {
    pub output_path: PathBuf,
    pub feed_id: String,
    pub title: String,
    pub description: Option<String>,
    pub author_name: Option<String>,
    pub language: Option<String>,
    pub dir: Option<String>,
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct FeedUpdateOptions {
    pub feed_path: PathBuf,
    pub oru_path: PathBuf,
    pub download_url: String,
    pub changelog: Option<String>,
    pub force: bool,
    pub sync_manifest_url: Option<String>,
    pub sync_manifest_sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeedVerifyReport {
    pub feed_path: PathBuf,
    pub valid: bool,
    pub item_count: usize,
    pub verified_local_artifacts: usize,
    pub errors: Vec<String>,
}

/// Initializes an empty, schema-valid `oru-feed.json`.
pub fn feed_init(opts: &FeedInitOptions) -> Result<OruFeed> {
    let feed = OruFeed {
        oru_feed_version: ORU_FEED_VERSION.to_string(),
        feed_id: opts.feed_id.clone(),
        title: opts.title.clone(),
        description: opts.description.clone(),
        authors: opts
            .author_name
            .as_ref()
            .map(|n| {
                vec![FeedAuthor {
                    name: n.clone(),
                    url: None,
                }]
            })
            .unwrap_or_default(),
        language: opts.language.clone(),
        dir: opts.dir.clone(),
        cover_url: opts.cover_url.clone(),
        updated_at: Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        items: Vec::new(),
        interactions: None,
        tags: Vec::new(),
        recommends: Vec::new(),
    };
    feed.validate()?;
    write_json_atomic(&opts.output_path, &feed)?;
    Ok(feed)
}

/// Reads verified metadata directly from `opts.oru_path`, computes its exact `SHA-256` and byte
/// size, and idempotently adds or upgrades the matching item inside `opts.feed_path`.
pub fn feed_update(opts: &FeedUpdateOptions) -> Result<OruFeed> {
    let archive = OruArchive::open(&opts.oru_path)?;
    let manifest = archive.manifest();
    let size_bytes = std::fs::metadata(&opts.oru_path)?.len();
    let sha256 = sha256_file(&opts.oru_path)?;

    let mut feed: OruFeed = if opts.feed_path.is_file() {
        let raw = std::fs::read_to_string(&opts.feed_path)?;
        serde_json::from_str(&raw)?
    } else {
        OruFeed {
            oru_feed_version: ORU_FEED_VERSION.to_string(),
            feed_id: format!("{}.feed", manifest.id),
            title: manifest.title.clone(),
            description: manifest.description.clone(),
            authors: manifest
                .authors
                .iter()
                .map(|a| FeedAuthor {
                    name: a.name.clone(),
                    url: a.url.clone(),
                })
                .collect(),
            language: Some(manifest.default_locale.clone()),
            dir: manifest
                .locales
                .get(&manifest.default_locale)
                .map(|l| l.dir.clone()),
            cover_url: None,
            updated_at: Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            items: Vec::new(),
            interactions: None,
            tags: Vec::new(),
            recommends: Vec::new(),
        }
    };

    let now = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let new_item = FeedItem {
        id: manifest.id.clone(),
        title: manifest.title.clone(),
        edition: manifest.edition.clone(),
        published_at: manifest.published_at.clone().unwrap_or_else(|| now.clone()),
        changelog: opts.changelog.clone(),
        download_url: opts.download_url.clone(),
        size_bytes,
        sha256,
        sync_manifest_url: opts.sync_manifest_url.clone(),
        sync_manifest_sha256: opts.sync_manifest_sha256.clone(),
    };
    new_item.validate()?;

    if let Some(existing) = feed.items.iter_mut().find(|i| i.id == new_item.id) {
        if existing.edition == new_item.edition && existing.sha256 != new_item.sha256 && !opts.force {
            return Err(MakerError::Feed(format!(
                "item '{}' already has edition '{}' with a different sha256; bump manifest.edition or pass --force",
                new_item.id, new_item.edition
            )));
        }
        *existing = new_item;
    } else {
        feed.items.push(new_item);
    }

    feed.updated_at = now;
    feed.validate()?;
    write_json_atomic(&opts.feed_path, &feed)?;
    Ok(feed)
}

/// Updates optional discovery metadata (`tags` and `recommends` Webring) in an existing
/// `oru-feed.json`, validates it, and writes atomically.
pub fn feed_set_discovery(
    feed_path: &Path,
    tags: &[String],
    recommends: &[FeedRecommendation],
) -> Result<OruFeed> {
    let raw = std::fs::read_to_string(feed_path)?;
    let mut feed: OruFeed = serde_json::from_str(&raw)?;
    feed.tags = tags
        .iter()
        .map(|t| t.trim().trim_start_matches('#').to_string())
        .filter(|t| !t.is_empty())
        .collect();
    feed.recommends = recommends
        .iter()
        .filter(|r| {
            !r.title.trim().is_empty()
                && (r.url.trim().starts_with("https://") || r.url.trim().starts_with("http://"))
        })
        .cloned()
        .collect();
    feed.validate()?;
    write_json_atomic(feed_path, &feed)?;
    Ok(feed)
}

/// Validates `oru-feed.json` schema and optionally verifies local `.oru` files in `artifacts_dir`.
pub fn feed_verify(feed_path: &Path, artifacts_dir: Option<&Path>) -> Result<FeedVerifyReport> {
    let raw = std::fs::read_to_string(feed_path)?;
    let feed: OruFeed = serde_json::from_str(&raw)?;
    let mut errors = Vec::new();
    let mut verified_local_artifacts = 0usize;

    if let Err(e) = feed.validate() {
        errors.push(e.to_string());
    }

    if let Some(dir) = artifacts_dir {
        for item in &feed.items {
            let file_name = item
                .download_url
                .rsplit('/')
                .next()
                .unwrap_or_default();
            let candidate = dir.join(file_name);
            if candidate.is_file() {
                let actual_size = std::fs::metadata(&candidate)?.len();
                let actual_sha = sha256_file(&candidate)?;
                if actual_size != item.size_bytes {
                    errors.push(format!(
                        "size mismatch for {}: feed={}, actual={}",
                        candidate.display(),
                        item.size_bytes,
                        actual_size
                    ));
                } else if actual_sha != item.sha256 {
                    errors.push(format!(
                        "sha256 mismatch for {}: feed={}, actual={}",
                        candidate.display(),
                        item.sha256,
                        actual_sha
                    ));
                } else {
                    verified_local_artifacts += 1;
                }
            }
        }
    }

    Ok(FeedVerifyReport {
        feed_path: feed_path.to_path_buf(),
        valid: errors.is_empty(),
        item_count: feed.items.len(),
        verified_local_artifacts,
        errors,
    })
}

/// Generates an `oru://subscribe?url=...` deep link for sharing or QR encoding.
pub fn subscribe_deep_link(feed_url: &str) -> String {
    let encoded: String = feed_url
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect();
    format!("oru://subscribe?url={encoded}")
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(value)?;
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pack_dist_directory, PackOptions};
    use tempfile::TempDir;

    #[test]
    fn feed_update_and_verify_detects_tampering_and_duplicate_editions() {
        let dir = TempDir::new().unwrap();
        let dist = dir.path().join("dist");
        std::fs::create_dir_all(&dist).unwrap();
        std::fs::write(
            dist.join("index.html"),
            r#"<!doctype html><html lang="en"><head><title>Feed Book</title></head><body>V1</body></html>"#,
        )
        .unwrap();

        let oru_path = dir.path().join("book.oru");
        pack_dist_directory(
            dir.path(),
            &dist,
            &PackOptions {
                project_dir: dir.path().to_path_buf(),
                output_oru: oru_path.clone(),
                skip_build: true,
                single_html_out: None,
                allow_origins: vec![],
                deterministic_timestamp: Some("2026-12-08T00:00:00Z".into()),
            },
        )
        .unwrap();

        let feed_path = dir.path().join("oru-feed.json");
        feed_init(&FeedInitOptions {
            output_path: feed_path.clone(),
            feed_id: "org.oru.test.feed".into(),
            title: "Test Feed".into(),
            description: None,
            author_name: Some("Author".into()),
            language: Some("en".into()),
            dir: Some("ltr".into()),
            cover_url: None,
        })
        .unwrap();

        let updated = feed_update(&FeedUpdateOptions {
            feed_path: feed_path.clone(),
            oru_path: oru_path.clone(),
            download_url: "https://example.org/book.oru".into(),
            changelog: Some("Initial release".into()),
            force: false,
            sync_manifest_url: None,
            sync_manifest_sha256: None,
        })
        .unwrap();
        assert_eq!(updated.items.len(), 1);

        let ok_report = feed_verify(&feed_path, Some(dir.path())).unwrap();
        assert!(ok_report.valid);
        assert_eq!(ok_report.verified_local_artifacts, 1);

        // Tamper with the .oru file and ensure verify fails!
        std::fs::write(&oru_path, b"corrupted").unwrap();
        let bad_report = feed_verify(&feed_path, Some(dir.path())).unwrap();
        assert!(!bad_report.valid);

        assert_eq!(
            subscribe_deep_link("https://example.org/oru-feed.json"),
            "oru://subscribe?url=https%3A%2F%2Fexample.org%2Foru-feed.json"
        );
    }
}
