//! Content-Addressed Delta Sync (`oru-sync.json`), Selective Asset Filtering (`SyncPolicy`),
//! omitted-asset sidecar tracking for on-demand downloads, and host-agnostic URL normalization
//! (Dropbox, Google Drive, GitHub, R2/S3/WebDAV/static hosts).

use crate::{validate_archive_path, FormatError, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const ORU_SYNC_VERSION: &str = "1.0";

/// High-level asset category used by Oru Viewer's bandwidth & selective-sync filters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncAssetCategory {
    /// Book shell & essential structure (`manifest.json`, `cover.*`, HTML, CSS, JS, JSON, fonts).
    /// Always synced so the book stays readable offline.
    Core,
    /// Content images (`png`, `jpg`, `webp`, `avif`, `gif`, etc.).
    Image,
    /// Voice notes & audio files (`opus`, `ogg`, `mp3`, `m4a`, `wav`, `flac`).
    Audio,
    /// Video assets (`mp4`, `webm`, `mkv`, `mov`).
    Video,
    /// Downloadable attachments (`pdf`, `zip`, `docx`, `epub`, archives, binaries, etc.).
    Attachment,
}

impl SyncAssetCategory {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Image => "image",
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Attachment => "attachment",
        }
    }
}

/// Classifies an `.oru` archive entry into a `SyncAssetCategory` for selective download policies.
pub fn classify_sync_category(archive_path: &str, mime: &str) -> SyncAssetCategory {
    let lower_path = archive_path.to_ascii_lowercase();
    let file_name = Path::new(&lower_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");

    // Essential book structure & UI assets are always Core.
    if lower_path == "manifest.json"
        || lower_path.starts_with("cover.")
        || file_name == "favicon.ico"
        || file_name == "favicon.svg"
        || file_name == "favicon.png"
        || mime.starts_with("text/html")
        || mime.starts_with("text/css")
        || mime.starts_with("application/javascript")
        || mime.starts_with("text/javascript")
        || mime.starts_with("application/json")
        || mime.starts_with("application/wasm")
        || mime.starts_with("font/")
        || lower_path.ends_with(".woff2")
        || lower_path.ends_with(".woff")
        || lower_path.ends_with(".ttf")
        || lower_path.ends_with(".otf")
    {
        return SyncAssetCategory::Core;
    }

    if mime.starts_with("image/") {
        return SyncAssetCategory::Image;
    }
    if mime.starts_with("audio/") {
        return SyncAssetCategory::Audio;
    }
    if mime.starts_with("video/") {
        return SyncAssetCategory::Video;
    }

    // Fallback extension inspection for common media/attachments
    let ext = Path::new(&lower_path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    match ext {
        "png" | "jpg" | "jpeg" | "webp" | "avif" | "gif" | "bmp" | "heic" | "svg" => {
            SyncAssetCategory::Image
        }
        "opus" | "ogg" | "oga" | "mp3" | "m4a" | "wav" | "flac" | "aac" => SyncAssetCategory::Audio,
        "mp4" | "m4v" | "webm" | "mkv" | "mov" | "ogv" => SyncAssetCategory::Video,
        "html" | "htm" | "css" | "js" | "mjs" | "json" | "xml" | "txt" | "md" => {
            SyncAssetCategory::Core
        }
        _ => SyncAssetCategory::Attachment,
    }
}

fn default_true() -> bool {
    true
}

/// Per-category download filter rule.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AssetSyncRule {
    /// Whether files in this category are downloaded during sync.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optional maximum per-file byte size (`None` = unlimited).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
}

impl AssetSyncRule {
    pub fn unlimited() -> Self {
        Self {
            enabled: true,
            max_bytes: None,
        }
    }

    pub fn disabled() -> Self {
        Self {
            enabled: false,
            max_bytes: None,
        }
    }

    pub fn max_bytes(limit: u64) -> Self {
        Self {
            enabled: true,
            max_bytes: Some(limit),
        }
    }

    pub fn allows(&self, size_bytes: u64) -> bool {
        if !self.enabled {
            return false;
        }
        match self.max_bytes {
            Some(limit) => size_bytes <= limit,
            None => true,
        }
    }
}

impl Default for AssetSyncRule {
    fn default() -> Self {
        Self::unlimited()
    }
}

/// Reader-controlled selective sync & bandwidth policy.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncPolicy {
    #[serde(default)]
    pub images: AssetSyncRule,
    #[serde(default)]
    pub audio: AssetSyncRule,
    #[serde(default)]
    pub video: AssetSyncRule,
    #[serde(default)]
    pub attachments: AssetSyncRule,
}

impl Default for SyncPolicy {
    fn default() -> Self {
        Self {
            images: AssetSyncRule::unlimited(),
            audio: AssetSyncRule::unlimited(),
            video: AssetSyncRule::unlimited(),
            attachments: AssetSyncRule::unlimited(),
        }
    }
}

impl SyncPolicy {
    /// Returns true if an entry of `category` and `size_bytes` should be downloaded automatically.
    /// `SyncAssetCategory::Core` is always allowed.
    pub fn allows(&self, category: SyncAssetCategory, size_bytes: u64) -> bool {
        match category {
            SyncAssetCategory::Core => true,
            SyncAssetCategory::Image => self.images.allows(size_bytes),
            SyncAssetCategory::Audio => self.audio.allows(size_bytes),
            SyncAssetCategory::Video => self.video.allows(size_bytes),
            SyncAssetCategory::Attachment => self.attachments.allows(size_bytes),
        }
    }

    /// Stable short fingerprint used to detect when the reader changed their SyncPolicy.
    pub fn fingerprint(&self) -> String {
        let json = serde_json::to_vec(self).unwrap_or_default();
        crate::sha256_hex(&json)[..16].to_string()
    }
}

fn default_objects_base() -> String {
    "objects/".to_string()
}

/// One file entry inside a content-addressed `oru-sync.json` manifest.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncFileEntry {
    pub path: String,
    pub sha256: String,
    pub size: u64,
    pub mime: String,
    pub category: SyncAssetCategory,
    /// True if this entry should be stored uncompressed (`STORE`) when repacking `.oru`.
    #[serde(default)]
    pub store: bool,
}

/// Static content-addressed delta sync manifest (`oru-sync.json`).
///
/// Mirrors OCI/OSTree/Restic immutable object layout: every file is stored at
/// `<objects_base>/<sha256[0..2]>/<sha256>` so authors only upload new/changed objects and
/// readers only download missing objects allowed by their `SyncPolicy`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncManifest {
    pub oru_sync_version: String,
    pub book_id: String,
    pub edition: String,
    pub published_at: String,
    #[serde(default = "default_objects_base")]
    pub objects_base: String,
    pub total_bytes: u64,
    #[serde(default)]
    pub files: Vec<SyncFileEntry>,
}

impl SyncManifest {
    pub fn validate(&self) -> Result<()> {
        if !self.oru_sync_version.starts_with("1.") {
            return Err(FormatError::InvalidFeed(format!(
                "unsupported oru_sync_version '{}'; expected 1.x",
                self.oru_sync_version
            )));
        }
        if self.book_id.trim().is_empty() || self.edition.trim().is_empty() {
            return Err(FormatError::InvalidFeed(
                "sync manifest book_id and edition must not be empty".into(),
            ));
        }
        for f in &self.files {
            validate_archive_path(&f.path)?;
            if f.sha256.len() != 64 || !f.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(FormatError::InvalidFeed(format!(
                    "invalid sha256 for sync entry '{}'",
                    f.path
                )));
            }
        }
        Ok(())
    }

    /// Relative object path `<ab>/<sha256>` under `objects_base`.
    pub fn object_rel_path(sha256: &str) -> String {
        let lower = sha256.to_ascii_lowercase();
        if lower.len() >= 2 {
            format!("{}/{lower}", &lower[..2])
        } else {
            lower
        }
    }

    /// Resolves the full HTTP(S) URL for a content-addressed object relative to `manifest_url`.
    pub fn resolve_object_url(&self, manifest_url: &str, sha256: &str) -> String {
        let rel = Self::object_rel_path(sha256);
        let base = self.objects_base.trim();
        if base.starts_with("https://") || base.starts_with("http://") {
            return format!("{}/{rel}", base.trim_end_matches('/'));
        }
        let dir = match manifest_url.rsplit_once('/') {
            Some((prefix, _)) => prefix,
            None => manifest_url.trim_end_matches('/'),
        };
        let sub = base.trim_matches('/');
        if sub.is_empty() {
            format!("{dir}/{rel}")
        } else {
            format!("{dir}/{sub}/{rel}")
        }
    }
}

/// Metadata recorded in Oru Viewer's sidecar state for an asset skipped by `SyncPolicy`,
/// enabling 1-click on-demand download later without re-syncing the whole book.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OmittedAsset {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub size: u64,
    pub mime: String,
    pub category: SyncAssetCategory,
    #[serde(default)]
    pub store: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zip_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zip_local_header_offset: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zip_compressed_size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zip_compression_method: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zip_crc32: Option<u32>,
}

/// Normalizes popular cloud-storage sharing links (Dropbox, Google Drive, GitHub blob)
/// into direct HTTP(S) download URLs so authors are never locked into a single hosting platform.
pub fn normalize_public_download_url(raw: &str) -> String {
    let trimmed = raw.trim();

    // 1. Dropbox shared links: force dl=1 for direct raw download (supports HTTP Range!)
    if trimmed.contains("dropbox.com/") {
        if trimmed.contains("dl=0") {
            return trimmed.replacen("dl=0", "dl=1", 1);
        }
        if !trimmed.contains("dl=1") && !trimmed.contains("raw=1") {
            return if trimmed.contains('?') {
                format!("{trimmed}&dl=1")
            } else {
                format!("{trimmed}?dl=1")
            };
        }
        return trimmed.to_string();
    }

    // 2. Google Drive share links:
    //    https://drive.google.com/file/d/<ID>/view?... -> https://drive.google.com/uc?export=download&id=<ID>
    //    https://drive.google.com/open?id=<ID>         -> https://drive.google.com/uc?export=download&id=<ID>
    if trimmed.contains("drive.google.com/") {
        if let Some(after) = trimmed.split("/file/d/").nth(1) {
            if let Some(id) = after.split(['/', '?', '#']).next() {
                if !id.is_empty() {
                    return format!("https://drive.google.com/uc?export=download&id={id}");
                }
            }
        }
        if let Some(after) = trimmed.split("open?id=").nth(1) {
            if let Some(id) = after.split(['&', '#']).next() {
                if !id.is_empty() {
                    return format!("https://drive.google.com/uc?export=download&id={id}");
                }
            }
        }
    }

    // 3. GitHub blob links -> raw.githubusercontent.com
    if let Some(rest) = trimmed.strip_prefix("https://github.com/") {
        if let Some((repo_part, file_part)) = rest.split_once("/blob/") {
            return format!("https://raw.githubusercontent.com/{repo_part}/{file_part}");
        }
    }

    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_categories_and_enforces_policy() {
        assert_eq!(
            classify_sync_category("manifest.json", "application/json"),
            SyncAssetCategory::Core
        );
        assert_eq!(
            classify_sync_category("site/en/index.html", "text/html; charset=utf-8"),
            SyncAssetCategory::Core
        );
        assert_eq!(
            classify_sync_category("cover.webp", "image/webp"),
            SyncAssetCategory::Core
        );
        assert_eq!(
            classify_sync_category("site/media/photo.webp", "image/webp"),
            SyncAssetCategory::Image
        );
        assert_eq!(
            classify_sync_category("site/media/memo.opus", "audio/ogg"),
            SyncAssetCategory::Audio
        );
        assert_eq!(
            classify_sync_category("site/media/clip.mp4", "video/mp4"),
            SyncAssetCategory::Video
        );
        assert_eq!(
            classify_sync_category("site/media/report.pdf", "application/pdf"),
            SyncAssetCategory::Attachment
        );

        let policy = SyncPolicy {
            images: AssetSyncRule::max_bytes(1_000_000),
            audio: AssetSyncRule::unlimited(),
            video: AssetSyncRule::disabled(),
            attachments: AssetSyncRule::disabled(),
        };
        assert!(policy.allows(SyncAssetCategory::Core, 50_000_000));
        assert!(policy.allows(SyncAssetCategory::Image, 500_000));
        assert!(!policy.allows(SyncAssetCategory::Image, 1_500_000));
        assert!(policy.allows(SyncAssetCategory::Audio, 8_000_000));
        assert!(!policy.allows(SyncAssetCategory::Video, 100));
        assert!(!policy.allows(SyncAssetCategory::Attachment, 100));
    }

    #[test]
    fn normalizes_dropbox_google_drive_and_github_links() {
        assert_eq!(
            normalize_public_download_url("https://www.dropbox.com/scl/fi/abc/book.oru?rlkey=xyz&dl=0"),
            "https://www.dropbox.com/scl/fi/abc/book.oru?rlkey=xyz&dl=1"
        );
        assert_eq!(
            normalize_public_download_url("https://drive.google.com/file/d/1AbCdEfGhIjK/view?usp=sharing"),
            "https://drive.google.com/uc?export=download&id=1AbCdEfGhIjK"
        );
        assert_eq!(
            normalize_public_download_url("https://github.com/seyalco/books/blob/main/oru-feed.json"),
            "https://raw.githubusercontent.com/seyalco/books/main/oru-feed.json"
        );
    }
}
