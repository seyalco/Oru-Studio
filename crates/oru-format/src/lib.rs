//! Canonical `.oru` v1 format definitions, validation, zero-extract archive streaming,
//! and Content Security Policy (CSP) generation shared between Oru Maker and Oru Viewer.

pub mod archive;
pub mod catalog;
pub mod csp;
pub mod feed;
pub mod manifest;
pub mod sync;

pub use archive::{
    mime_for_path, parse_http_range_header, sniff_media_mime, CompressionClass, EntryMeta,
    EntryPayload, OruArchive, RangeSlice, DEFAULT_MAX_DEFLATE_BYTES,
};
pub use catalog::{CatalogEntry, OruCatalog, ORU_CATALOG_VERSION};
pub use csp::{build_book_csp, inject_guest_bridge_html, is_valid_https_origin};
pub use feed::{
    FeedAuthor, FeedInteractions, FeedItem, FeedRecommendation, OruFeed, ORU_FEED_VERSION,
};
pub use manifest::{
    Author, GeneratorInfo, LocaleEntry, Manifest, Permissions, ReadingMode, SearchConfig,
    SubscriptionHint, TocEntry, ORU_FORMAT_VERSION,
};
pub use sync::{
    classify_sync_category, normalize_public_download_url, AssetSyncRule, OmittedAsset,
    SyncAssetCategory, SyncFileEntry, SyncManifest, SyncPolicy, ORU_SYNC_VERSION,
};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum FormatError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("ZIP archive error: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("unsafe archive entry path: {0}")]
    UnsafePath(String),

    #[error("missing required archive entry: {0}")]
    MissingEntry(String),

    #[error("invalid manifest: {0}")]
    InvalidManifest(String),

    #[error("invalid subscription feed: {0}")]
    InvalidFeed(String),

    #[error("decompression limit exceeded for {path}: limit {limit} bytes")]
    DecompressionLimitExceeded { path: String, limit: u64 },

    #[error("invalid byte range requested")]
    InvalidRange,
}

pub type Result<T> = std::result::Result<T, FormatError>;

/// Validates an archive-internal relative POSIX path according to `.oru` v1 path safety rules.
pub fn validate_archive_path(path: &str) -> Result<()> {
    if path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains('\0')
        || path.contains(':')
    {
        return Err(FormatError::UnsafePath(path.to_string()));
    }
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(FormatError::UnsafePath(path.to_string()));
        }
    }
    Ok(())
}

/// Normalizes a relative URL path inside `site/` (stripping leading `/`, resolving `.` and `..`
/// safely within `site/`). Returns `Err(FormatError::UnsafePath)` if traversal escapes `site/`.
pub fn resolve_site_path(request_path: &str) -> Result<String> {
    let trimmed = request_path
        .split('?')
        .next()
        .unwrap_or("")
        .split('#')
        .next()
        .unwrap_or("")
        .trim_start_matches('/');

    let mut stack: Vec<&str> = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            if stack.pop().is_none() {
                return Err(FormatError::UnsafePath(request_path.to_string()));
            }
            continue;
        }
        if seg.contains('\\') || seg.contains('\0') {
            return Err(FormatError::UnsafePath(request_path.to_string()));
        }
        stack.push(seg);
    }

    if stack.is_empty() {
        return Ok("site/index.html".to_string());
    }

    if stack[0] == "site" {
        Ok(stack.join("/"))
    } else {
        Ok(format!("site/{}", stack.join("/")))
    }
}

/// Computes lowercase hex SHA-256 of an arbitrary byte slice.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Computes lowercase hex SHA-256 of a file on disk using streaming I/O.
pub fn sha256_file(path: &std::path::Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_validation_rejects_traversal_and_absolute_paths() {
        assert!(validate_archive_path("manifest.json").is_ok());
        assert!(validate_archive_path("site/fa/chapter-1/index.html").is_ok());
        assert!(validate_archive_path("/etc/passwd").is_err());
        assert!(validate_archive_path("site/../manifest.json").is_err());
        assert!(validate_archive_path("site\\index.html").is_err());
        assert!(validate_archive_path("").is_err());
        assert!(validate_archive_path("site//index.html").is_err());
    }

    #[test]
    fn resolve_site_path_guards_against_escape() {
        assert_eq!(
            resolve_site_path("/fa/index.html?q=1#top").unwrap(),
            "site/fa/index.html"
        );
        assert_eq!(
            resolve_site_path("/site/en/intro/index.html").unwrap(),
            "site/en/intro/index.html"
        );
        assert!(resolve_site_path("/../../etc/passwd").is_err());
    }
}
