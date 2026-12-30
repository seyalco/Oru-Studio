//! Read-Only Received Books & Subscriptions for Oru Studio.
//!
//! Recipients subscribe to an author's published release link — whether a **local folder/file**,
//! a **LAN read-only release URL** (`http://<lan-ip>:<port>/published/<slug>/oru-feed.json`), or
//! a **network HTTPS subscription link** (Dropbox, Google Drive, GitHub, R2, S3, Nextcloud,
//! static web host, or `oru://subscribe?url=...`).
//!
//! Design guarantees:
//! 1. **Strict Read-Only Export Delivery:** Only compiled `.oru` archives (and immutable delta
//!    blobs) are ever fetched. Recipients never receive raw Astro or Studio source files, avoiding
//!    accidental edit conflicts and preventing casual source copying.
//! 2. **Auto-Update On by Default (`auto_update: true`, configurable):** Checking a subscription
//!    inspects metadata only (`oru-feed.json` / `oru-sync.json` / `HEAD`) and marks `has_update = true`.
//!    Background sync downloads updates for subscribed books according to the user's sync cadence;
//!    users can disable `auto_update` per book or set sync to **Manual only**.
//! 3. **Content-Addressed Delta Sync:** When `oru-sync.json` + `objects/<ab>/<sha256>` are
//!    available (over HTTP/LAN or local folder), unchanged files are reused directly from the
//!    previously received `.oru` archive with zero redundant transfer.

use crate::network;
use crate::storage;
use crate::astro_site::{
    build_http_rss_site_oru, discover_favicon_url, discover_native_oru_feed_url,
    discover_rss_feed_url, is_rtl_language, probe_http_rss_site, RssSiteProbe,
};
use crate::workspace::{now_rfc3339, Result, StudioError};
use oru_format::{
    mime_for_path, normalize_public_download_url, sha256_file, sha256_hex, validate_archive_path,
    Author, FeedInteractions, FeedRecommendation, LocaleEntry, OmittedAsset, OruArchive, OruFeed,
    SyncManifest, SyncPolicy,
};
use oru_maker_core::{import_archive_to_oru, pack_dist_directory, ManifestOverride, PackOptions};
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE, ETAG, LAST_MODIFIED};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const RECEIVED_DIR: &str = ".oru-received";
const BOOKS_SUBDIR: &str = "books";
const REGISTRY_FILE: &str = "subscriptions.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReceivedSubscription {
    pub id: String,
    /// Original normalized source (HTTP/HTTPS URL or local filesystem path).
    pub source: String,
    /// `"network"` | `"lan"` | `"local"` | `"upload"` | `"site_folder"`
    pub source_kind: String,
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub book_id: String,
    #[serde(default)]
    pub installed_edition: Option<String>,
    #[serde(default)]
    pub installed_sha256: Option<String>,
    #[serde(default)]
    pub installed_size_bytes: u64,
    #[serde(default)]
    pub installed_at: Option<String>,
    #[serde(default)]
    pub available_edition: Option<String>,
    #[serde(default)]
    pub available_sha256: Option<String>,
    #[serde(default)]
    pub available_changelog: Option<String>,
    #[serde(default)]
    pub available_size_bytes: Option<u64>,
    #[serde(default)]
    pub available_published_at: Option<String>,
    #[serde(default)]
    pub has_update: bool,
    /// Explicit manual update by default (`false`). Users opt-in per book to auto-update.
    #[serde(default)]
    pub auto_update: bool,
    #[serde(default)]
    pub last_checked_at: Option<String>,
    #[serde(default)]
    pub last_sync_strategy: Option<String>,
    #[serde(default)]
    pub last_sync_summary: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    pub oru_filename: String,
    pub added_at: String,
    /// `"oru"` (native `.oru` book / Oru-compatible site) | `"rss_site"` (read-only RSS/Atom reader) | `"static_zip"` (static website `.zip` archive).
    #[serde(default = "default_site_kind")]
    pub site_kind: String,
    /// Original website URL when subscribed to an external website / RSS feed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_url: Option<String>,
    /// Optional RSS/Atom feed URL discovered for the `📰 Feed` notification view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rss_feed_url: Option<String>,
    /// Optional ISO language code (e.g. `"en"`, `"fa"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Optional writing direction (`"ltr"` | `"rtl"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// Optional favicon or cover image URL for identity-rich subscription cards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favicon_url: Option<String>,
    /// Optional per-subscription media download override (global SyncPolicy otherwise).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_policy: Option<SyncPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cache_bytes: Option<u64>,
    /// Never auto-clean media/cache for this subscription.
    #[serde(default)]
    pub pinned_offline: bool,
    /// Number of feed items newer than the reader's last read marker.
    #[serde(default)]
    pub unread_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_read_item_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_read_at: Option<String>,
    /// Optional reader interaction contract advertised by a Level-2 Oru feed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interactions: Option<FeedInteractions>,
    /// Optional CAS sync manifest URL, used to reconstruct on-demand URLs for cleaned archive media.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_manifest_url: Option<String>,
    /// Optional `objects_base` from the sync manifest (defaults to `objects`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_objects_base: Option<String>,
    /// Optional author-declared discovery tags (from `oru-feed.json`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Optional author Blogroll / Webring recommendations (from `oru-feed.json`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recommends: Vec<FeedRecommendation>,
}

fn default_site_kind() -> String {
    "oru".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SubscriptionRegistry {
    #[serde(default)]
    subscriptions: Vec<ReceivedSubscription>,
}

fn default_auto_update() -> bool { true }

#[derive(Debug, Clone, Deserialize)]
pub struct AddSubscriptionRequest {
    pub source: String,
    #[serde(default = "default_auto_update")]
    pub auto_update: bool,
    #[serde(default)]
    pub receive_now: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct UpdateSubscriptionStorageRequest {
    #[serde(default)]
    pub sync_policy: Option<SyncPolicy>,
    #[serde(default)]
    pub reset_sync_policy: bool,
    #[serde(default)]
    pub max_cache_bytes: Option<u64>,
    #[serde(default)]
    pub use_default_cache_limit: bool,
    #[serde(default)]
    pub max_cache_bytes_unlimited: bool,
    #[serde(default)]
    pub pinned_offline: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct MarkReadRequest {
    #[serde(default)]
    pub item_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateSubscriptionSettingsRequest {
    pub auto_update: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReceiveReport {
    pub subscription: ReceivedSubscription,
    pub updated: bool,
    pub strategy: String,
    pub downloaded_files: usize,
    pub downloaded_bytes: u64,
    pub reused_files: usize,
    pub reused_bytes: u64,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PreviewSubscriptionRequest {
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SubscriptionPreview {
    pub normalized_source: String,
    pub source_kind: String,
    /// `"oru"` | `"rss_site"` | `"source_import"`
    pub site_kind: String,
    pub title: String,
    pub author: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub favicon_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changelog: Option<String>,
    pub has_delta_sync: bool,
}

#[derive(Debug, Clone)]
enum ResolvedSource {
    HttpFeed {
        download_url: String,
        sync_manifest_url: Option<String>,
        sync_manifest_sha256: Option<String>,
        book_id: String,
        title: String,
        author: String,
        description: String,
        edition: String,
        sha256: String,
        size_bytes: u64,
        changelog: Option<String>,
        published_at: String,
        site_url: Option<String>,
        rss_feed_url: Option<String>,
        language: Option<String>,
        dir: Option<String>,
        favicon_url: Option<String>,
        interactions: Option<FeedInteractions>,
        tags: Vec<String>,
        recommends: Vec<FeedRecommendation>,
    },
    HttpSync {
        sync_url: String,
        manifest: SyncManifest,
        manifest_sha256: String,
    },
    HttpDirectOru {
        oru_url: String,
        etag_or_sig: Option<String>,
        size_bytes: Option<u64>,
        fallback_title: String,
        is_static_zip: bool,
    },
    LocalFeed {
        base_dir: PathBuf,
        oru_path: PathBuf,
        sync_manifest_path: Option<PathBuf>,
        sync_manifest_sha256: Option<String>,
        book_id: String,
        title: String,
        author: String,
        description: String,
        edition: String,
        sha256: String,
        size_bytes: u64,
        changelog: Option<String>,
        published_at: String,
        language: Option<String>,
        dir: Option<String>,
        favicon_url: Option<String>,
        tags: Vec<String>,
        recommends: Vec<FeedRecommendation>,
    },
    LocalSync {
        base_dir: PathBuf,
        manifest: SyncManifest,
        manifest_sha256: String,
    },
    LocalDirectOru {
        oru_path: PathBuf,
        book_id: String,
        title: String,
        author: String,
        description: String,
        edition: String,
        sha256: String,
        size_bytes: u64,
        published_at: Option<String>,
        language: Option<String>,
        dir: Option<String>,
        is_static_zip: bool,
    },
    HttpRssSite(RssSiteProbe),
}

fn received_root(workspace_dir: &Path) -> PathBuf {
    workspace_dir.join(RECEIVED_DIR)
}

fn registry_path(workspace_dir: &Path) -> PathBuf {
    received_root(workspace_dir).join(REGISTRY_FILE)
}

pub fn received_oru_path(workspace_dir: &Path, id: &str) -> Result<PathBuf> {
    let clean = sanitize_sub_id(id)?;
    Ok(received_root(workspace_dir)
        .join(BOOKS_SUBDIR)
        .join(format!("{clean}.oru")))
}

fn sanitize_sub_id(raw: &str) -> Result<String> {
    let s = raw.trim();
    if s.is_empty()
        || !s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(StudioError::InvalidName(format!(
            "invalid subscription id '{raw}'"
        )));
    }
    Ok(s.to_string())
}

fn load_registry(workspace_dir: &Path) -> SubscriptionRegistry {
    let path = registry_path(workspace_dir);
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_registry(workspace_dir: &Path, reg: &SubscriptionRegistry) -> Result<()> {
    let root = received_root(workspace_dir);
    std::fs::create_dir_all(root.join(BOOKS_SUBDIR))?;
    let path = registry_path(workspace_dir);
    let tmp = root.join("subscriptions.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(reg)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

fn build_http_client(workspace_dir: &Path) -> Result<Client> {
    network::build_http_client(workspace_dir, Duration::from_secs(60))
}

/// Unwraps `oru://subscribe?url=...` deep links and trims surrounding whitespace.
pub fn normalize_subscription_source(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("oru://subscribe") {
        if let Some(q) = rest.split_once('?').map(|(_, q)| q) {
            for pair in q.split('&') {
                if let Some(val) = pair.strip_prefix("url=") {
                    let decoded = percent_decode(val);
                    if !decoded.trim().is_empty() {
                        return decoded.trim().to_string();
                    }
                }
            }
        }
    }
    if let Some(path) = trimmed.strip_prefix("file://") {
        return percent_decode(path);
    }
    trimmed.to_string()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex_str, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn classify_source_kind(source: &str) -> &'static str {
    let lower = source.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return "local";
    }
    let after_scheme = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))
        .unwrap_or("");
    let host_port = after_scheme.split('/').next().unwrap_or("");
    let host = host_port.split(':').next().unwrap_or("");
    if host == "localhost"
        || host == "127.0.0.1"
        || host == "::1"
        || host.ends_with(".local")
        || host.starts_with("192.168.")
        || host.starts_with("10.")
        || is_rfc1918_172(host)
    {
        "lan"
    } else {
        "network"
    }
}

fn is_rfc1918_172(host: &str) -> bool {
    let Some(rest) = host.strip_prefix("172.") else {
        return false;
    };
    let Some(octet) = rest.split('.').next() else {
        return false;
    };
    octet
        .parse::<u8>()
        .map(|n| (16..=31).contains(&n))
        .unwrap_or(false)
}

fn make_subscription_id(source: &str) -> String {
    let h = sha256_hex(source.as_bytes());
    format!("sub-{}", &h[..12])
}

pub fn list_subscriptions(workspace_dir: &Path) -> Vec<ReceivedSubscription> {
    let mut subs = load_registry(workspace_dir).subscriptions;
    // Reflect on-disk presence accurately (if user deleted the .oru manually, mark not installed).
    for sub in &mut subs {
        if let Ok(p) = received_oru_path(workspace_dir, &sub.id) {
            if !p.is_file() {
                sub.installed_edition = None;
                sub.installed_sha256 = None;
                sub.installed_size_bytes = 0;
                if sub.available_edition.is_some() || sub.available_sha256.is_some() {
                    sub.has_update = true;
                }
            }
        }
    }
    subs.sort_by(|a, b| b.added_at.cmp(&a.added_at));
    subs
}

pub fn get_subscription(workspace_dir: &Path, id: &str) -> Result<ReceivedSubscription> {
    let clean = sanitize_sub_id(id)?;
    list_subscriptions(workspace_dir)
        .into_iter()
        .find(|s| s.id == clean)
        .ok_or_else(|| StudioError::BookNotFound(format!("subscription '{clean}'")))
}

pub fn update_subscription_settings(
    workspace_dir: &Path,
    id: &str,
    auto_update: bool,
) -> Result<ReceivedSubscription> {
    let clean = sanitize_sub_id(id)?;
    let mut reg = load_registry(workspace_dir);
    let sub = reg
        .subscriptions
        .iter_mut()
        .find(|s| s.id == clean)
        .ok_or_else(|| StudioError::BookNotFound(format!("subscription '{clean}'")))?;
    sub.auto_update = auto_update;
    let updated = sub.clone();
    save_registry(workspace_dir, &reg)?;
    Ok(updated)
}

pub fn update_subscription_storage(
    workspace_dir: &Path,
    id: &str,
    req: &UpdateSubscriptionStorageRequest,
) -> Result<ReceivedSubscription> {
    let clean = sanitize_sub_id(id)?;
    let mut reg = load_registry(workspace_dir);
    let sub = reg
        .subscriptions
        .iter_mut()
        .find(|s| s.id == clean)
        .ok_or_else(|| StudioError::BookNotFound(format!("subscription '{clean}'")))?;
    if req.reset_sync_policy {
        sub.sync_policy = None;
    } else if let Some(policy) = &req.sync_policy {
        sub.sync_policy = Some(policy.clone());
    }
    if req.use_default_cache_limit {
        sub.max_cache_bytes = None;
    } else if req.max_cache_bytes_unlimited {
        sub.max_cache_bytes = Some(u64::MAX);
    } else if let Some(limit) = req.max_cache_bytes {
        sub.max_cache_bytes = Some(limit);
    }
    if let Some(pin) = req.pinned_offline {
        sub.pinned_offline = pin;
    }
    let snap = sub.clone();
    save_registry(workspace_dir, &reg)?;
    Ok(snap)
}

pub fn mark_subscription_read(
    workspace_dir: &Path,
    id: &str,
    req: &MarkReadRequest,
) -> Result<ReceivedSubscription> {
    let clean = sanitize_sub_id(id)?;
    let mut reg = load_registry(workspace_dir);
    let sub = reg
        .subscriptions
        .iter_mut()
        .find(|s| s.id == clean)
        .ok_or_else(|| StudioError::BookNotFound(format!("subscription '{clean}'")))?;
    sub.last_read_at = Some(now_rfc3339());
    if let Some(item_id) = req.item_id.as_ref().filter(|s| !s.trim().is_empty()) {
        sub.last_read_item_id = Some(item_id.trim().to_string());
    }
    sub.unread_count = 0;
    let snap = sub.clone();
    save_registry(workspace_dir, &reg)?;
    Ok(snap)
}

pub fn compute_unread_count(sub: &ReceivedSubscription, cache: &storage::FeedCache) -> u64 {
    match sub.last_read_at.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(last) => cache.items.iter().filter(|i| i.published_at.as_str() > last).count() as u64,
        None => cache.items.len() as u64,
    }
}

pub fn remove_subscription(workspace_dir: &Path, id: &str) -> Result<()> {
    let clean = sanitize_sub_id(id)?;
    let mut reg = load_registry(workspace_dir);
    let before = reg.subscriptions.len();
    reg.subscriptions.retain(|s| s.id != clean);
    if reg.subscriptions.len() == before {
        return Err(StudioError::BookNotFound(format!("subscription '{clean}'")));
    }
    save_registry(workspace_dir, &reg)?;
    if let Ok(oru_path) = received_oru_path(workspace_dir, &clean) {
        let _ = std::fs::remove_file(oru_path);
    }
    let folder = static_site_folder_dir(workspace_dir, &clean);
    if folder.is_dir() {
        let _ = std::fs::remove_dir_all(folder);
    }
    Ok(())
}

/// Lightweight metadata-only preview of a subscription link before adding it.
/// Reuses `resolve_source_metadata` (HEAD / feed metadata only) and never downloads the `.oru` archive.
pub async fn preview_subscription(workspace_dir: &Path, raw_source: &str) -> Result<SubscriptionPreview> {
    let trimmed = raw_source.trim();
    if trimmed.is_empty() {
        return Err(StudioError::Publish(
            "Enter a website URL, Oru feed link, or local folder path.".into(),
        ));
    }

    if trimmed.starts_with("oru://import-source") {
        return Ok(SubscriptionPreview {
            normalized_source: trimmed.to_string(),
            source_kind: "lan".to_string(),
            site_kind: "source_import".to_string(),
            title: "Editable Astro Book Source".to_string(),
            author: String::new(),
            description: "Imports the full editable Astro source folder over Local Wi-Fi."
                .to_string(),
            edition: None,
            published_at: None,
            size_bytes: None,
            language: None,
            dir: None,
            favicon_url: None,
            site_url: None,
            changelog: None,
            has_delta_sync: false,
        });
    }

    let source = normalize_subscription_source(trimmed);
    if source.is_empty() {
        return Err(StudioError::Publish(
            "That link does not contain a valid subscription URL.".into(),
        ));
    }

    let source_kind = classify_source_kind(&source).to_string();
    let resolved = resolve_source_metadata(workspace_dir, &source).await?;

    let preview = match resolved {
        ResolvedSource::HttpFeed {
            sync_manifest_url,
            title,
            author,
            description,
            edition,
            size_bytes,
            changelog,
            published_at,
            site_url,
            language,
            dir,
            favicon_url,
            ..
        } => SubscriptionPreview {
            normalized_source: source,
            source_kind,
            site_kind: "oru".to_string(),
            title,
            author,
            description,
            edition: Some(edition),
            published_at: Some(published_at),
            size_bytes: Some(size_bytes),
            language,
            dir,
            favicon_url,
            site_url,
            changelog,
            has_delta_sync: sync_manifest_url.is_some(),
        },
        ResolvedSource::HttpSync { manifest, .. } | ResolvedSource::LocalSync { manifest, .. } => {
            SubscriptionPreview {
                normalized_source: source,
                source_kind,
                site_kind: "oru".to_string(),
                title: manifest.book_id,
                author: String::new(),
                description: String::new(),
                edition: Some(manifest.edition),
                published_at: Some(manifest.published_at),
                size_bytes: Some(manifest.total_bytes),
                language: None,
                dir: None,
                favicon_url: None,
                site_url: None,
                changelog: None,
                has_delta_sync: true,
            }
        }
        ResolvedSource::HttpDirectOru {
            size_bytes,
            fallback_title,
            is_static_zip,
            ..
        } => SubscriptionPreview {
            normalized_source: source,
            source_kind,
            site_kind: if is_static_zip {
                "static_zip".to_string()
            } else {
                "oru".to_string()
            },
            title: fallback_title,
            author: String::new(),
            description: if is_static_zip {
                "Static website .zip archive — converted automatically to an offline .oru book."
                    .to_string()
            } else {
                String::new()
            },
            edition: None,
            published_at: None,
            size_bytes,
            language: None,
            dir: None,
            favicon_url: None,
            site_url: None,
            changelog: None,
            has_delta_sync: false,
        },
        ResolvedSource::LocalFeed {
            sync_manifest_path,
            title,
            author,
            description,
            edition,
            size_bytes,
            changelog,
            published_at,
            language,
            dir,
            favicon_url,
            ..
        } => SubscriptionPreview {
            normalized_source: source,
            source_kind,
            site_kind: "oru".to_string(),
            title,
            author,
            description,
            edition: Some(edition),
            published_at: Some(published_at),
            size_bytes: Some(size_bytes),
            language,
            dir,
            favicon_url,
            site_url: None,
            changelog,
            has_delta_sync: sync_manifest_path.is_some(),
        },
        ResolvedSource::LocalDirectOru {
            title,
            author,
            description,
            edition,
            size_bytes,
            published_at,
            language,
            dir,
            is_static_zip,
            ..
        } => SubscriptionPreview {
            normalized_source: source,
            source_kind,
            site_kind: if is_static_zip {
                "static_zip".to_string()
            } else {
                "oru".to_string()
            },
            title,
            author,
            description: if is_static_zip && description.trim().is_empty() {
                "Local static website .zip archive — converted automatically to an offline .oru book."
                    .to_string()
            } else {
                description
            },
            edition: Some(edition),
            published_at,
            size_bytes: Some(size_bytes),
            language,
            dir,
            favicon_url: None,
            site_url: None,
            changelog: None,
            has_delta_sync: false,
        },
        ResolvedSource::HttpRssSite(p) => {
            let dir = if is_rtl_language(&p.lang) { "rtl" } else { "ltr" };
            SubscriptionPreview {
                normalized_source: source,
                source_kind,
                site_kind: "rss_site".to_string(),
                title: p.title,
                author: p.author,
                description: p.description,
                edition: Some(p.edition),
                published_at: p.latest_published,
                size_bytes: None,
                language: Some(p.lang),
                dir: Some(dir.to_string()),
                favicon_url: p.favicon_url,
                site_url: Some(p.site_url),
                changelog: Some(format!(
                    "{} recent item{} across {} feed{}",
                    p.item_count,
                    if p.item_count == 1 { "" } else { "s" },
                    p.feeds.len(),
                    if p.feeds.len() == 1 { "" } else { "s" }
                )),
                has_delta_sync: false,
            }
        }
    };

    Ok(preview)
}

/// Adds a new read-only subscription and checks its metadata.
/// Does NOT download immediately unless `req.receive_now == true`.
/// `auto_update` defaults to `true` (background sync opt-out available per book).
pub async fn add_subscription(
    workspace_dir: &Path,
    req: &AddSubscriptionRequest,
) -> Result<ReceivedSubscription> {
    let source = normalize_subscription_source(&req.source);
    if source.is_empty() {
        return Err(StudioError::Publish(
            "Subscription link or local folder path cannot be empty".into(),
        ));
    }

    let id = make_subscription_id(&source);
    let source_kind = classify_source_kind(&source).to_string();

    // Probe metadata before persisting so typos / broken paths give immediate feedback.
    let resolved = resolve_source_metadata(workspace_dir, &source).await?;

    let mut reg = load_registry(workspace_dir);
    if let Some(existing) = reg.subscriptions.iter_mut().find(|s| s.id == id) {
        existing.auto_update = req.auto_update;
        apply_resolved_metadata(existing, &resolved);
        let id_clone = existing.id.clone();
        let snap = existing.clone();
        save_registry(workspace_dir, &reg)?;
        if req.receive_now {
            return Ok(receive_subscription(workspace_dir, &id_clone)
                .await?
                .subscription);
        }
        return Ok(snap);
    }

    let mut sub = ReceivedSubscription {
        id: id.clone(),
        source: source.clone(),
        source_kind,
        title: fallback_title_from_source(&source),
        author: String::new(),
        description: String::new(),
        book_id: String::new(),
        installed_edition: None,
        installed_sha256: None,
        installed_size_bytes: 0,
        installed_at: None,
        available_edition: None,
        available_sha256: None,
        available_changelog: None,
        available_size_bytes: None,
        available_published_at: None,
        has_update: true,
        auto_update: req.auto_update,
        last_checked_at: Some(now_rfc3339()),
        last_sync_strategy: None,
        last_sync_summary: None,
        last_error: None,
        oru_filename: format!("{id}.oru"),
        added_at: now_rfc3339(),
        site_kind: default_site_kind(),
        site_url: None,
        rss_feed_url: None,
        language: None,
        dir: None,
        favicon_url: None,
        sync_policy: None,
        max_cache_bytes: None,
        pinned_offline: false,
        unread_count: 0,
        last_read_item_id: None,
        last_read_at: None,
        interactions: None,
        sync_manifest_url: None,
        sync_objects_base: None,
        tags: Vec::new(),
        recommends: Vec::new(),
    };
    apply_resolved_metadata(&mut sub, &resolved);
    reg.subscriptions.push(sub.clone());
    save_registry(workspace_dir, &reg)?;

    if req.receive_now {
        return Ok(receive_subscription(workspace_dir, &id).await?.subscription);
    }
    Ok(sub)
}

/// Checks a single subscription's metadata ONLY (never downloads `.oru`).
pub async fn check_subscription(workspace_dir: &Path, id: &str) -> Result<ReceivedSubscription> {
    let clean = sanitize_sub_id(id)?;
    let existing = get_subscription(workspace_dir, &clean)?;
    if existing.source_kind == "upload" || existing.source_kind == "site_folder" {
        return Ok(existing);
    }
    let source = existing.source;
    let probe = resolve_source_metadata(workspace_dir, &source).await;

    let mut reg = load_registry(workspace_dir);
    let sub = reg
        .subscriptions
        .iter_mut()
        .find(|s| s.id == clean)
        .ok_or_else(|| StudioError::BookNotFound(format!("subscription '{clean}'")))?;

    sub.last_checked_at = Some(now_rfc3339());
    match probe {
        Ok(resolved) => {
            sub.last_error = None;
            apply_resolved_metadata(sub, &resolved);
            let out = sub.clone();
            save_registry(workspace_dir, &reg)?;
            Ok(out)
        }
        Err(e) => {
            sub.last_error = Some(e.to_string());
            let _ = save_registry(workspace_dir, &reg);
            Err(e)
        }
    }
}

/// Checks all subscriptions' metadata ONLY (never auto-downloads any `.oru`).
pub async fn check_all_subscriptions(workspace_dir: &Path) -> Vec<ReceivedSubscription> {
    let ids: Vec<String> = list_subscriptions(workspace_dir)
        .into_iter()
        .map(|s| s.id)
        .collect();
    for id in ids {
        let _ = check_subscription(workspace_dir, &id).await;
    }
    list_subscriptions(workspace_dir)
}

/// Rebuilds the persistent offline Feed cache for a subscription without re-downloading the `.oru`
/// edition. Full cached articles are reused incrementally; only new/changed items are fetched.
pub async fn refresh_subscription_feed(
    workspace_dir: &Path,
    id: &str,
) -> Result<Option<storage::FeedCache>> {
    let clean = sanitize_sub_id(id)?;
    let sub = get_subscription(workspace_dir, &clean)?;
    let rss_url = sub.rss_feed_url.clone().or_else(|| {
        (sub.site_kind == "rss_site")
            .then(|| sub.site_url.clone().unwrap_or_else(|| sub.source.clone()))
    });
    // For native Oru sites, probe the site HTML first so multiple companion feeds
    // (e.g. articles `/rss.xml` + threads `/threads.xml`) are merged into one Feed.
    let site_probe_url = sub
        .site_url
        .clone()
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"));
    let primary_url = if sub.site_kind == "oru" {
        site_probe_url.clone().or_else(|| rss_url.clone())
    } else {
        rss_url.clone()
    };
    let Some(primary_url) = primary_url else {
        return Ok(None);
    };
    let cfg = storage::load_storage_config(workspace_dir);
    let policy = storage::effective_policy(sub.sync_policy.as_ref(), &cfg);
    let client = network::build_http_client(workspace_dir, Duration::from_secs(45))?;
    let existing = storage::load_feed_cache(workspace_dir, &clean);
    let cached_full_ids: HashSet<String> = existing
        .as_ref()
        .map(|c| {
            c.items
                .iter()
                .filter(|i| i.has_full_content && !i.content_html.trim().is_empty())
                .map(|i| i.id.clone())
                .collect()
        })
        .unwrap_or_default();
    let mut snapshot = match crate::astro_site::fetch_rss_feed_snapshot_with_cache(
        &client,
        &primary_url,
        &cached_full_ids,
    )
    .await
    {
        Ok(s) => s,
        Err(first_err) => {
            if sub.site_kind == "oru" {
                if let Some(fallback) = rss_url.as_deref().filter(|u| **u != primary_url) {
                    crate::astro_site::fetch_rss_feed_snapshot_with_cache(
                        &client,
                        fallback,
                        &cached_full_ids,
                    )
                    .await?
                } else {
                    return Err(first_err);
                }
            } else {
                return Err(first_err);
            }
        }
    };
    if snapshot.author.trim().is_empty() && !sub.author.trim().is_empty() {
        snapshot.author = sub.author.clone();
    }
    if snapshot.description.trim().is_empty() && !sub.description.trim().is_empty() {
        snapshot.description = sub.description.clone();
    }
    if snapshot.favicon_url.is_none() {
        snapshot.favicon_url = sub.favicon_url.clone();
    }
    if snapshot.title.trim().is_empty() && !sub.title.trim().is_empty() {
        snapshot.title = sub.title.clone();
    }
    if sub.site_kind == "oru" {
        if let Some(ref lang) = sub.language {
            if !lang.trim().is_empty() {
                snapshot.lang = lang.clone();
            }
        }
        if let Some(ref dir) = sub.dir {
            if dir == "ltr" || dir == "rtl" {
                snapshot.dir = dir.clone();
            }
        }
    }
    let cache = storage::build_feed_cache(
        &client,
        workspace_dir,
        &clean,
        &snapshot,
        &policy,
        sub.interactions.clone(),
    )
    .await?;
    let unread = compute_unread_count(&sub, &cache);
    let mut reg = load_registry(workspace_dir);
    if let Some(s) = reg.subscriptions.iter_mut().find(|s| s.id == clean) {
        s.unread_count = unread;
        save_registry(workspace_dir, &reg)?;
    }
    Ok(Some(cache))
}

/// Explicitly receives or updates a single subscribed book (delta sync when available, full `.oru`
/// fallback otherwise), verifying integrity and atomically swapping the compiled read-only `.oru`.
pub async fn receive_subscription(workspace_dir: &Path, id: &str) -> Result<ReceiveReport> {
    let clean = sanitize_sub_id(id)?;
    let existing_sub = get_subscription(workspace_dir, &clean)?;
    if existing_sub.source_kind == "upload" || existing_sub.source_kind == "site_folder" {
        return Err(StudioError::Publish(
            "Local static sites have no remote link — edit files or use Replace .zip / .oru to update."
                .into(),
        ));
    }
    let dest_path = received_oru_path(workspace_dir, &clean)?;
    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let storage_cfg = storage::load_storage_config(workspace_dir);
    let policy = storage::effective_policy(existing_sub.sync_policy.as_ref(), &storage_cfg);
    let mut omitted_assets: Vec<OmittedAsset> = Vec::new();
    let resolved = resolve_source_metadata(workspace_dir, &existing_sub.source).await?;
    let existing_oru = dest_path.is_file().then_some(dest_path.as_path());

    // Already up-to-date fast-path check.
    if existing_oru.is_some() {
        let up_to_date = match &resolved {
            ResolvedSource::HttpFeed { sha256, edition, .. }
            | ResolvedSource::LocalFeed { sha256, edition, .. }
            | ResolvedSource::LocalDirectOru { sha256, edition, .. } => {
                existing_sub.installed_sha256.as_deref() == Some(sha256.as_str())
                    && existing_sub.installed_edition.as_deref() == Some(edition.as_str())
            }
            ResolvedSource::HttpSync {
                manifest_sha256,
                manifest,
                ..
            }
            | ResolvedSource::LocalSync {
                manifest_sha256,
                manifest,
                ..
            } => {
                existing_sub.installed_sha256.as_deref() == Some(manifest_sha256.as_str())
                    && existing_sub.installed_edition.as_deref() == Some(manifest.edition.as_str())
            }
            ResolvedSource::HttpDirectOru {
                etag_or_sig: Some(sig),
                ..
            } => existing_sub.installed_sha256.as_deref() == Some(sig.as_str()),
            ResolvedSource::HttpDirectOru {
                etag_or_sig: None, ..
            } => false,
            ResolvedSource::HttpRssSite(p) => {
                existing_sub.installed_sha256.as_deref() == Some(p.signature.as_str())
            }
        };
        if up_to_date {
            let mut reg = load_registry(workspace_dir);
            if let Some(sub) = reg.subscriptions.iter_mut().find(|s| s.id == clean) {
                sub.last_checked_at = Some(now_rfc3339());
                sub.last_error = None;
                apply_resolved_metadata(sub, &resolved);
                sub.has_update = false;
                let mut snap = sub.clone();
                save_registry(workspace_dir, &reg)?;
                if let Ok(Some(cache)) = refresh_subscription_feed(workspace_dir, &clean).await {
                    snap.unread_count = compute_unread_count(&snap, &cache);
                }
                return Ok(ReceiveReport {
                    subscription: snap,
                    updated: false,
                    strategy: "up_to_date".to_string(),
                    downloaded_files: 0,
                    downloaded_bytes: 0,
                    reused_files: 0,
                    reused_bytes: 0,
                    message: "Already on the latest release.".to_string(),
                });
            }
        }
    }

    let transfer = match &resolved {
        ResolvedSource::HttpFeed {
            download_url,
            sync_manifest_url,
            sync_manifest_sha256,
            book_id,
            sha256,
            ..
        } => {
            let client = build_http_client(workspace_dir)?;
            if let Some(sync_url) = sync_manifest_url {
                match receive_http_cas_delta(
                    &client,
                    sync_url,
                    sync_manifest_sha256.as_deref(),
                    Some(book_id.as_str()),
                    &policy,
                    &mut omitted_assets,
                    existing_oru,
                    &dest_path,
                )
                .await
                {
                    Ok(stats) => stats,
                    Err(_) => {
                        receive_http_full_oru(
                            &client,
                            download_url,
                            Some(book_id.as_str()),
                            Some(sha256.as_str()),
                            None,
                            &dest_path,
                        )
                        .await?
                    }
                }
            } else {
                receive_http_full_oru(
                    &client,
                    download_url,
                    Some(book_id.as_str()),
                    Some(sha256.as_str()),
                    None,
                    &dest_path,
                )
                .await?
            }
        }
        ResolvedSource::HttpSync {
            sync_url,
            manifest,
            manifest_sha256,
        } => {
            let client = build_http_client(workspace_dir)?;
            receive_http_cas_delta(
                &client,
                sync_url,
                Some(manifest_sha256.as_str()),
                Some(manifest.book_id.as_str()),
                &policy,
                &mut omitted_assets,
                existing_oru,
                &dest_path,
            )
            .await?
        }
        ResolvedSource::HttpDirectOru {
            oru_url,
            fallback_title,
            ..
        } => {
            let client = build_http_client(workspace_dir)?;
            receive_http_full_oru(
                &client,
                oru_url,
                None,
                None,
                Some(fallback_title.as_str()),
                &dest_path,
            )
            .await?
        }
        ResolvedSource::LocalFeed {
            base_dir,
            oru_path,
            sync_manifest_path,
            sync_manifest_sha256,
            book_id,
            sha256,
            ..
        } => {
            if let Some(sync_path) = sync_manifest_path {
                match receive_local_cas_delta(
                    base_dir,
                    sync_path,
                    sync_manifest_sha256.as_deref(),
                    Some(book_id.as_str()),
                    existing_oru,
                    &dest_path,
                ) {
                    Ok(stats) => stats,
                    Err(_) => {
                        receive_local_full_oru(
                            oru_path,
                            Some(book_id.as_str()),
                            Some(sha256.as_str()),
                            None,
                            &dest_path,
                        )?
                    }
                }
            } else {
                receive_local_full_oru(
                    oru_path,
                    Some(book_id.as_str()),
                    Some(sha256.as_str()),
                    None,
                    &dest_path,
                )?
            }
        }
        ResolvedSource::LocalSync {
            base_dir,
            manifest,
            manifest_sha256,
        } => receive_local_cas_delta(
            base_dir,
            &base_dir.join("oru-sync.json"),
            Some(manifest_sha256.as_str()),
            Some(manifest.book_id.as_str()),
            existing_oru,
            &dest_path,
        )?,
        ResolvedSource::LocalDirectOru {
            oru_path,
            book_id,
            title,
            sha256,
            is_static_zip,
            ..
        } => receive_local_full_oru(
            oru_path,
            (!*is_static_zip).then_some(book_id.as_str()),
            Some(sha256.as_str()),
            Some(title.as_str()),
            &dest_path,
        )?,
        ResolvedSource::HttpRssSite(probe) => {
            let client = build_http_client(workspace_dir)?;
            let (files, bytes) = build_http_rss_site_oru(&client, probe, &dest_path).await?;
            TransferStats {
                strategy: "rss-reader-compile".to_string(),
                downloaded_files: files,
                downloaded_bytes: bytes,
                reused_files: 0,
                reused_bytes: 0,
                was_static_zip: false,
            }
        }
    };

    if !omitted_assets.is_empty() {
        let _ = storage::merge_omitted(workspace_dir, &clean, &omitted_assets)?;
    }

    // Inspect the verified installed read-only `.oru`.
    let arc = OruArchive::open(&dest_path)?;
    let manifest = arc.manifest().clone();
    let installed_size_bytes = std::fs::metadata(&dest_path)?.len();
    drop(arc);

    // Record the canonical release signature so subsequent checks know we are up to date.
    let installed_sig = match &resolved {
        ResolvedSource::HttpFeed { sha256, .. }
        | ResolvedSource::LocalFeed { sha256, .. }
        | ResolvedSource::LocalDirectOru { sha256, .. } => sha256.clone(),
        ResolvedSource::HttpSync {
            manifest_sha256, ..
        }
        | ResolvedSource::LocalSync {
            manifest_sha256, ..
        } => manifest_sha256.clone(),
        ResolvedSource::HttpDirectOru {
            etag_or_sig: Some(sig),
            ..
        } => sig.clone(),
        ResolvedSource::HttpDirectOru {
            etag_or_sig: None, ..
        } => sha256_file(&dest_path)?,
        ResolvedSource::HttpRssSite(p) => p.signature.clone(),
    };

    let summary = if transfer.reused_files > 0 {
        format!(
            "Updated to v{} ({} new · {} reused · {} transferred)",
            manifest.edition,
            transfer.downloaded_files,
            transfer.reused_files,
            human_bytes(transfer.downloaded_bytes)
        )
    } else {
        format!(
            "Synced offline edition v{} ({})",
            manifest.edition,
            human_bytes(installed_size_bytes)
        )
    };

    let mut reg = load_registry(workspace_dir);
    let sub = reg
        .subscriptions
        .iter_mut()
        .find(|s| s.id == clean)
        .ok_or_else(|| StudioError::BookNotFound(format!("subscription '{clean}'")))?;

    apply_resolved_metadata(sub, &resolved);
    if transfer.was_static_zip {
        sub.site_kind = "static_zip".to_string();
    }
    sub.title = manifest.title.clone();
    if let Some(a) = manifest.authors.first() {
        sub.author = a.name.clone();
    }
    if let Some(d) = manifest.description.clone() {
        sub.description = d;
    }
    if !manifest.default_locale.trim().is_empty() {
        sub.language = Some(manifest.default_locale.clone());
        let dir = manifest
            .locales
            .get(&manifest.default_locale)
            .map(|l| l.dir.clone())
            .unwrap_or_else(|| {
                if is_rtl_language(&manifest.default_locale) {
                    "rtl".to_string()
                } else {
                    "ltr".to_string()
                }
            });
        sub.dir = Some(dir);
    }
    sub.book_id = manifest.id.clone();
    sub.installed_edition = Some(manifest.edition.clone());
    sub.installed_sha256 = Some(installed_sig.clone());
    sub.installed_size_bytes = installed_size_bytes;
    sub.installed_at = Some(now_rfc3339());
    sub.available_edition = Some(manifest.edition.clone());
    sub.available_sha256 = Some(installed_sig);
    sub.has_update = false;
    sub.last_checked_at = Some(now_rfc3339());
    sub.last_sync_strategy = Some(transfer.strategy.clone());
    sub.last_sync_summary = Some(summary.clone());
    sub.last_error = None;

    let mut snap = sub.clone();
    save_registry(workspace_dir, &reg)?;

    if let Ok(Some(cache)) = refresh_subscription_feed(workspace_dir, &clean).await {
        snap.unread_count = compute_unread_count(&snap, &cache);
    }

    Ok(ReceiveReport {
        subscription: snap,
        updated: true,
        strategy: transfer.strategy,
        downloaded_files: transfer.downloaded_files,
        downloaded_bytes: transfer.downloaded_bytes,
        reused_files: transfer.reused_files,
        reused_bytes: transfer.reused_bytes,
        message: summary,
    })
}

/// Runs automatic checks & updates/feed refreshes only for subscriptions with `auto_update = true`.
/// Subscriptions with `auto_update = false` (or direct local uploads) are never auto-downloaded.
pub async fn run_auto_updates(workspace_dir: &Path) -> Vec<String> {
    let opted_in: Vec<String> = list_subscriptions(workspace_dir)
        .into_iter()
        .filter(|s| s.auto_update && s.source_kind != "upload" && s.source_kind != "site_folder")
        .map(|s| s.id)
        .collect();

    let mut updated_ids = Vec::new();
    for id in opted_in {
        if let Ok(checked) = check_subscription(workspace_dir, &id).await {
            if checked.has_update {
                if let Ok(rep) = receive_subscription(workspace_dir, &id).await {
                    if rep.updated {
                        updated_ids.push(id);
                    }
                }
            } else {
                // Even without a new `.oru` edition, keep the offline Feed cache fresh.
                let _ = refresh_subscription_feed(workspace_dir, &id).await;
            }
        }
    }
    updated_ids
}

/// Uploads a compiled static website `.zip` or native `.oru` archive directly into Oru Studio's
/// Offline Library (Netlify Drop / Tiiny.host style). Converts static `.zip` archives into offline
/// `.oru` books via `oru-maker-core`, or passes valid `.oru` archives straight through.
///
/// When `replace_id` is supplied, updates that existing entry in place while preserving its ID,
/// storage rules, and pinned state.
pub fn upload_static_site_archive(
    workspace_dir: &Path,
    filename: &str,
    bytes: &[u8],
    title_override: Option<&str>,
    author_override: Option<&str>,
    description_override: Option<&str>,
    replace_id: Option<&str>,
) -> Result<ReceivedSubscription> {
    if bytes.is_empty() {
        return Err(StudioError::Publish(
            "Uploaded archive is empty — select a compiled .zip static site or .oru file.".into(),
        ));
    }

    let raw_name = Path::new(filename.trim())
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("static-site.zip")
        .trim();
    let clean_filename = if raw_name.is_empty() {
        "static-site.zip".to_string()
    } else {
        raw_name
            .chars()
            .map(|c| {
                if c == '/' || c == '\\' || c == '\0' {
                    '-'
                } else {
                    c
                }
            })
            .collect::<String>()
    };

    let mut reg = load_registry(workspace_dir);
    let existing_idx = match replace_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(rid) => {
            let clean_rid = sanitize_sub_id(rid)?;
            let idx = reg
                .subscriptions
                .iter()
                .position(|s| s.id == clean_rid)
                .ok_or_else(|| StudioError::BookNotFound(format!("subscription '{clean_rid}'")))?;
            Some(idx)
        }
        None => None,
    };

    let id = if let Some(idx) = existing_idx {
        reg.subscriptions[idx].id.clone()
    } else {
        let seed = format!("{clean_filename}:{}:{}", now_rfc3339(), bytes.len());
        let mut candidate = format!("site-{}", &sha256_hex(seed.as_bytes())[..12]);
        let mut counter = 1u32;
        while reg.subscriptions.iter().any(|s| s.id == candidate) {
            let next_seed = format!("{seed}:{counter}");
            candidate = format!("site-{}", &sha256_hex(next_seed.as_bytes())[..12]);
            counter += 1;
        }
        candidate
    };

    let dest_path = received_oru_path(workspace_dir, &id)?;
    let books_dir = dest_path
        .parent()
        .ok_or_else(|| StudioError::Publish("invalid received books directory".into()))?;
    std::fs::create_dir_all(books_dir)?;

    let raw_tmp = books_dir.join(format!("{id}.upload.raw.tmp"));
    let part_oru = books_dir.join(format!("{id}.upload.oru.part"));
    std::fs::write(&raw_tmp, bytes)?;

    let clean_title = title_override.map(str::trim).filter(|s| !s.is_empty());
    let clean_author = author_override.map(str::trim).filter(|s| !s.is_empty());
    let clean_desc = description_override.map(str::trim).filter(|s| !s.is_empty());

    let overrides = if clean_title.is_some() || clean_author.is_some() || clean_desc.is_some() {
        Some(ManifestOverride {
            title: clean_title.map(ToString::to_string),
            authors: clean_author.map(|name| {
                vec![Author {
                    name: name.to_string(),
                    url: None,
                }]
            }),
            description: clean_desc.map(ToString::to_string),
            ..Default::default()
        })
    } else {
        None
    };

    let fallback_title = fallback_title_from_source(&clean_filename);
    let import_res = import_archive_to_oru(
        &raw_tmp,
        &part_oru,
        Some(&fallback_title),
        overrides.as_ref(),
    );
    let _ = std::fs::remove_file(&raw_tmp);
    let imported = match import_res {
        Ok(res) => res,
        Err(err) => {
            let _ = std::fs::remove_file(&part_oru);
            return Err(err.into());
        }
    };

    if let Err(err) = std::fs::rename(&part_oru, &dest_path) {
        let _ = std::fs::remove_file(&part_oru);
        return Err(err.into());
    }

    let arc = OruArchive::open(&dest_path)?;
    let manifest = arc.manifest().clone();
    drop(arc);

    let installed_size_bytes = std::fs::metadata(&dest_path)?.len();
    let installed_sha = sha256_file(&dest_path)?;
    let now = now_rfc3339();
    let language = (!manifest.default_locale.trim().is_empty())
        .then(|| manifest.default_locale.clone());
    let dir = language.as_deref().map(|l| {
        manifest
            .locales
            .get(l)
            .map(|loc| loc.dir.clone())
            .unwrap_or_else(|| if is_rtl_language(l) { "rtl" } else { "ltr" }.to_string())
    });

    let final_title = clean_title
        .map(ToString::to_string)
        .unwrap_or_else(|| manifest.title.clone());
    let final_author = clean_author
        .map(ToString::to_string)
        .or_else(|| manifest.authors.first().map(|a| a.name.clone()))
        .unwrap_or_default();
    let final_desc = clean_desc
        .map(ToString::to_string)
        .or_else(|| manifest.description.clone())
        .unwrap_or_default();
    let site_kind = if imported.was_native_oru {
        "oru".to_string()
    } else {
        "static_zip".to_string()
    };
    let strategy = if imported.was_native_oru {
        "direct_upload_oru".to_string()
    } else {
        "direct_upload_zip".to_string()
    };
    let summary = if imported.was_native_oru {
        format!(
            "Imported {clean_filename} v{} ({})",
            manifest.edition,
            human_bytes(installed_size_bytes)
        )
    } else {
        format!(
            "Imported static site {clean_filename} ({} files · {})",
            imported.file_count,
            human_bytes(installed_size_bytes)
        )
    };

    let snap = if let Some(idx) = existing_idx {
        let sub = &mut reg.subscriptions[idx];
        sub.source = format!("upload://{clean_filename}");
        sub.source_kind = "upload".to_string();
        sub.site_kind = site_kind;
        sub.title = final_title;
        if !final_author.is_empty() {
            sub.author = final_author;
        }
        if !final_desc.is_empty() {
            sub.description = final_desc;
        }
        sub.book_id = manifest.id.clone();
        sub.installed_edition = Some(manifest.edition.clone());
        sub.installed_sha256 = Some(installed_sha.clone());
        sub.installed_size_bytes = installed_size_bytes;
        sub.installed_at = Some(now.clone());
        sub.available_edition = Some(manifest.edition.clone());
        sub.available_sha256 = Some(installed_sha);
        sub.available_size_bytes = Some(installed_size_bytes);
        sub.available_published_at = manifest.published_at.clone().or_else(|| Some(now.clone()));
        sub.has_update = false;
        sub.auto_update = false;
        sub.last_checked_at = Some(now);
        sub.last_sync_strategy = Some(strategy);
        sub.last_sync_summary = Some(summary);
        sub.last_error = None;
        sub.language = language;
        sub.dir = dir;
        sub.clone()
    } else {
        let sub = ReceivedSubscription {
            id: id.clone(),
            source: format!("upload://{clean_filename}"),
            source_kind: "upload".to_string(),
            title: final_title,
            author: final_author,
            description: final_desc,
            book_id: manifest.id.clone(),
            installed_edition: Some(manifest.edition.clone()),
            installed_sha256: Some(installed_sha.clone()),
            installed_size_bytes,
            installed_at: Some(now.clone()),
            available_edition: Some(manifest.edition.clone()),
            available_sha256: Some(installed_sha),
            available_changelog: None,
            available_size_bytes: Some(installed_size_bytes),
            available_published_at: manifest.published_at.clone().or_else(|| Some(now.clone())),
            has_update: false,
            auto_update: false,
            last_checked_at: Some(now.clone()),
            last_sync_strategy: Some(strategy),
            last_sync_summary: Some(summary),
            last_error: None,
            oru_filename: format!("{id}.oru"),
            added_at: now,
            site_kind,
            site_url: None,
            rss_feed_url: None,
            language,
            dir,
            favicon_url: None,
            sync_policy: None,
            max_cache_bytes: None,
            pinned_offline: true,
            unread_count: 0,
            last_read_item_id: None,
            last_read_at: None,
            interactions: None,
            sync_manifest_url: None,
            sync_objects_base: None,
            tags: Vec::new(),
            recommends: Vec::new(),
        };
        reg.subscriptions.push(sub.clone());
        sub
    };

    save_registry(workspace_dir, &reg)?;
    Ok(snap)
}

// ── FOLDER-BASED STATIC SITE BUILDER (NO ZIP / NO PC / NO ASTRO REQUIRED) ───

const STATIC_SITES_SUBDIR: &str = "static-sites";

pub fn static_site_folder_dir(workspace_dir: &Path, id: &str) -> PathBuf {
    received_root(workspace_dir)
        .join(STATIC_SITES_SUBDIR)
        .join(id)
}

#[derive(Debug, Clone, Serialize)]
pub struct StaticSiteFileEntry {
    pub path: String,
    pub size_bytes: u64,
    pub mime: String,
    pub is_text: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct CreateStaticSiteFolderRequest {
    pub title: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub starter_html: Option<String>,
}

fn sanitize_site_rel_path(raw: &str) -> Result<String> {
    let cleaned = raw
        .trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .trim_start_matches('/')
        .to_string();
    validate_archive_path(&cleaned)?;
    if cleaned.eq_ignore_ascii_case("oru.manifest.json")
        || cleaned.starts_with(".oru-")
        || cleaned.len() > 240
    {
        return Err(StudioError::InvalidName(format!(
            "reserved or invalid site file path '{raw}'"
        )));
    }
    Ok(cleaned)
}

fn is_editable_text_path(rel_path: &str) -> bool {
    let low = rel_path.to_ascii_lowercase();
    [
        ".html", ".htm", ".css", ".js", ".mjs", ".json", ".svg", ".txt", ".md", ".xml", ".csv",
        ".webmanifest",
    ]
    .iter()
    .any(|ext| low.ends_with(ext))
}

fn default_starter_index_html(title: &str, description: &str, lang: &str, dir: &str) -> String {
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    };
    let t = esc(title);
    let d = esc(if description.trim().is_empty() {
        "Built directly inside Oru Studio — edit index.html or drop in AI-generated files anytime."
    } else {
        description.trim()
    });
    format!(
        r#"<!doctype html>
<html lang="{lang}" dir="{dir}">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>{t}</title>
  <meta name="description" content="{d}" />
  <style>
    :root {{ color-scheme: dark light; }}
    body {{
      margin: 0;
      min-height: 100vh;
      font-family: system-ui, -apple-system, 'Vazirmatn', sans-serif;
      background: #0b0f19;
      color: #edf2f7;
      display: grid;
      place-items: center;
      padding: 2rem;
    }}
    main {{
      max-width: 42rem;
      background: #131a2a;
      border: 1px solid #26314a;
      border-radius: 1rem;
      padding: 2rem;
      line-height: 1.8;
    }}
    h1 {{ margin-top: 0; color: #818cf8; }}
    code {{ background: #1e293b; padding: 0.15rem 0.4rem; border-radius: 0.35rem; }}
  </style>
</head>
<body>
  <main>
    <h1>{t}</h1>
    <p>{d}</p>
    <p>Upload or paste your own <code>index.html</code>, CSS, JS, and images right inside Oru Studio — on Android or Desktop — and Oru Studio automatically packs this folder into a standalone offline <code>.oru</code> book.</p>
  </main>
</body>
</html>
"#
    )
}

/// Creates a new editable folder-based static site (no ZIP, no Astro, no PC needed!) and packs
/// its initial `.oru` book immediately.
pub fn create_static_site_folder(
    workspace_dir: &Path,
    req: &CreateStaticSiteFolderRequest,
) -> Result<ReceivedSubscription> {
    let title = req.title.trim();
    if title.is_empty() {
        return Err(StudioError::InvalidName(
            "Site title cannot be empty".into(),
        ));
    }
    let author = req.author.as_deref().unwrap_or("").trim().to_string();
    let description = req.description.as_deref().unwrap_or("").trim().to_string();
    let lang = req
        .language
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("en")
        .to_ascii_lowercase();
    let dir = if is_rtl_language(&lang) { "rtl" } else { "ltr" }.to_string();

    let mut reg = load_registry(workspace_dir);
    let seed = format!("folder:{title}:{}", now_rfc3339());
    let mut id = format!("site-{}", &sha256_hex(seed.as_bytes())[..12]);
    let mut counter = 1u32;
    while reg.subscriptions.iter().any(|s| s.id == id) {
        id = format!(
            "site-{}",
            &sha256_hex(format!("{seed}:{counter}").as_bytes())[..12]
        );
        counter += 1;
    }

    let folder = static_site_folder_dir(workspace_dir, &id);
    std::fs::create_dir_all(&folder)?;
    let html = req
        .starter_html
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| default_starter_index_html(title, &description, &lang, &dir));
    std::fs::write(folder.join("index.html"), html.as_bytes())?;

    let now = now_rfc3339();
    let sub = ReceivedSubscription {
        id: id.clone(),
        source: format!("site-folder://{id}"),
        source_kind: "site_folder".to_string(),
        title: title.to_string(),
        author,
        description,
        book_id: id.clone(),
        installed_edition: None,
        installed_sha256: None,
        installed_size_bytes: 0,
        installed_at: None,
        available_edition: None,
        available_sha256: None,
        available_changelog: None,
        available_size_bytes: None,
        available_published_at: Some(now.clone()),
        has_update: false,
        auto_update: false,
        last_checked_at: Some(now.clone()),
        last_sync_strategy: Some("site_folder_pack".to_string()),
        last_sync_summary: None,
        last_error: None,
        oru_filename: format!("{id}.oru"),
        added_at: now,
        site_kind: "static_zip".to_string(),
        site_url: None,
        rss_feed_url: None,
        language: Some(lang),
        dir: Some(dir),
        favicon_url: None,
        sync_policy: None,
        max_cache_bytes: None,
        pinned_offline: true,
        unread_count: 0,
        last_read_item_id: None,
        last_read_at: None,
        interactions: None,
        sync_manifest_url: None,
        sync_objects_base: None,
        tags: Vec::new(),
        recommends: Vec::new(),
    };
    reg.subscriptions.push(sub);
    save_registry(workspace_dir, &reg)?;

    repack_static_site_folder(workspace_dir, &id)
}

/// Packs `<workspace>/.oru-received/static-sites/<id>/` via `oru-maker-core` into an offline `.oru`.
pub fn repack_static_site_folder(
    workspace_dir: &Path,
    id: &str,
) -> Result<ReceivedSubscription> {
    let clean = sanitize_sub_id(id)?;
    let folder = static_site_folder_dir(workspace_dir, &clean);
    if !folder.is_dir() {
        return Err(StudioError::BookNotFound(format!(
            "static site folder '{clean}'"
        )));
    }
    let mut reg = load_registry(workspace_dir);
    let idx = reg
        .subscriptions
        .iter()
        .position(|s| s.id == clean)
        .ok_or_else(|| StudioError::BookNotFound(format!("subscription '{clean}'")))?;

    let existing = reg.subscriptions[idx].clone();
    let lang = existing
        .language
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "en".to_string());
    let dir = existing
        .dir
        .clone()
        .filter(|s| s == "rtl" || s == "ltr")
        .unwrap_or_else(|| if is_rtl_language(&lang) { "rtl" } else { "ltr" }.to_string());

    let files = list_static_site_files(workspace_dir, &clean)?;
    let entry_rel = if files.iter().any(|f| f.path == "index.html") {
        "index.html".to_string()
    } else if let Some(first_html) = files
        .iter()
        .find(|f| f.path.to_ascii_lowercase().ends_with(".html"))
    {
        first_html.path.clone()
    } else {
        let starter =
            default_starter_index_html(&existing.title, &existing.description, &lang, &dir);
        std::fs::write(folder.join("index.html"), starter.as_bytes())?;
        "index.html".to_string()
    };

    let dest_path = received_oru_path(workspace_dir, &clean)?;
    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let stage_root = received_root(workspace_dir).join(format!(".pack-stage-{clean}"));
    if stage_root.exists() {
        let _ = std::fs::remove_dir_all(&stage_root);
    }
    std::fs::create_dir_all(&stage_root)?;

    let mut locales = std::collections::BTreeMap::new();
    locales.insert(
        lang.clone(),
        LocaleEntry {
            label: lang.to_uppercase(),
            dir: dir.clone(),
            entry: format!("site/{entry_rel}"),
        },
    );
    let next_edition = match existing.installed_edition.as_deref() {
        Some(prev) => {
            let parts: Vec<&str> = prev.split('.').collect();
            if parts.len() == 3 {
                if let Ok(p) = parts[2].parse::<u32>() {
                    format!("{}.{}.{}", parts[0], parts[1], p + 1)
                } else {
                    "0.1.1".to_string()
                }
            } else {
                "0.1.1".to_string()
            }
        }
        None => "0.1.0".to_string(),
    };
    let manifest_override = ManifestOverride {
        id: Some(format!("site.{clean}")),
        title: Some(existing.title.clone()),
        description: (!existing.description.trim().is_empty())
            .then(|| existing.description.clone()),
        authors: (!existing.author.trim().is_empty()).then(|| {
            vec![Author {
                name: existing.author.clone(),
                url: None,
            }]
        }),
        edition: Some(next_edition.clone()),
        default_locale: Some(lang.clone()),
        entry: Some(format!("site/{entry_rel}")),
        locales: Some(locales),
        ..Default::default()
    };
    std::fs::write(
        stage_root.join("oru.manifest.json"),
        serde_json::to_vec_pretty(&manifest_override)?,
    )?;

    let part_oru = dest_path.with_extension("oru.part");
    let pack_res = pack_dist_directory(
        &stage_root,
        &folder,
        &PackOptions {
            project_dir: stage_root.clone(),
            output_oru: part_oru.clone(),
            skip_build: true,
            single_html_out: None,
            allow_origins: Vec::new(),
            deterministic_timestamp: None,
        },
    );
    let _ = std::fs::remove_dir_all(&stage_root);
    let pack = match pack_res {
        Ok(p) => p,
        Err(err) => {
            let _ = std::fs::remove_file(&part_oru);
            return Err(err.into());
        }
    };
    std::fs::rename(&part_oru, &dest_path)?;

    let installed_size_bytes = std::fs::metadata(&dest_path)?.len();
    let installed_sha = sha256_file(&dest_path)?;
    let now = now_rfc3339();
    let sub = &mut reg.subscriptions[idx];
    sub.book_id = pack.audit.manifest.id;
    sub.installed_edition = Some(pack.audit.manifest.edition.clone());
    sub.installed_sha256 = Some(installed_sha.clone());
    sub.installed_size_bytes = installed_size_bytes;
    sub.installed_at = Some(now.clone());
    sub.available_edition = Some(pack.audit.manifest.edition);
    sub.available_sha256 = Some(installed_sha);
    sub.available_size_bytes = Some(installed_size_bytes);
    sub.available_published_at = Some(now.clone());
    sub.has_update = false;
    sub.last_checked_at = Some(now);
    sub.last_sync_strategy = Some("site_folder_pack".to_string());
    sub.last_sync_summary = Some(format!(
        "Packed folder site ({} file{} · {})",
        pack.audit.file_count,
        if pack.audit.file_count == 1 { "" } else { "s" },
        human_bytes(installed_size_bytes)
    ));
    sub.last_error = None;
    let snap = sub.clone();
    save_registry(workspace_dir, &reg)?;
    Ok(snap)
}

pub fn list_static_site_files(
    workspace_dir: &Path,
    id: &str,
) -> Result<Vec<StaticSiteFileEntry>> {
    let clean = sanitize_sub_id(id)?;
    let folder = static_site_folder_dir(workspace_dir, &clean);
    if !folder.is_dir() {
        return Err(StudioError::BookNotFound(format!(
            "static site folder '{clean}'"
        )));
    }
    let mut out = Vec::new();
    fn walk(root: &Path, cur: &Path, out: &mut Vec<StaticSiteFileEntry>) -> Result<()> {
        for entry in std::fs::read_dir(cur)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out)?;
            } else if path.is_file() {
                if let Ok(rel) = path.strip_prefix(root) {
                    let rel_posix = rel
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/");
                    let size_bytes = entry.metadata()?.len();
                    out.push(StaticSiteFileEntry {
                        mime: mime_for_path(&rel_posix).to_string(),
                        is_text: is_editable_text_path(&rel_posix),
                        path: rel_posix,
                        size_bytes,
                    });
                }
            }
        }
        Ok(())
    }
    walk(&folder, &folder, &mut out)?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

pub fn read_static_site_file(workspace_dir: &Path, id: &str, rel_path: &str) -> Result<String> {
    let clean_id = sanitize_sub_id(id)?;
    let rel = sanitize_site_rel_path(rel_path)?;
    let full = static_site_folder_dir(workspace_dir, &clean_id).join(&rel);
    if !full.is_file() {
        return Err(StudioError::EntryNotFound(format!("file '{rel}'")));
    }
    let bytes = std::fs::read(&full)?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(StudioError::Publish(
            "File is larger than 2 MB and cannot be edited inline as text.".into(),
        ));
    }
    String::from_utf8(bytes)
        .map_err(|_| StudioError::Publish("Binary file cannot be opened in the text editor.".into()))
}

pub fn put_static_site_file(
    workspace_dir: &Path,
    id: &str,
    rel_path: &str,
    bytes: &[u8],
) -> Result<ReceivedSubscription> {
    let clean_id = sanitize_sub_id(id)?;
    let rel = sanitize_site_rel_path(rel_path)?;
    let folder = static_site_folder_dir(workspace_dir, &clean_id);
    if !folder.is_dir() {
        return Err(StudioError::BookNotFound(format!(
            "static site folder '{clean_id}'"
        )));
    }
    let target = folder.join(&rel);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&target, bytes)?;
    repack_static_site_folder(workspace_dir, &clean_id)
}

pub fn delete_static_site_file(
    workspace_dir: &Path,
    id: &str,
    rel_path: &str,
) -> Result<ReceivedSubscription> {
    let clean_id = sanitize_sub_id(id)?;
    let rel = sanitize_site_rel_path(rel_path)?;
    let folder = static_site_folder_dir(workspace_dir, &clean_id);
    let target = folder.join(&rel);
    if target.is_file() {
        std::fs::remove_file(&target)?;
    }
    repack_static_site_folder(workspace_dir, &clean_id)
}

pub fn export_static_site_zip(workspace_dir: &Path, id: &str) -> Result<Vec<u8>> {
    let clean_id = sanitize_sub_id(id)?;
    let folder = static_site_folder_dir(workspace_dir, &clean_id);
    let files = list_static_site_files(workspace_dir, &clean_id)?;
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for f in files {
            let data = std::fs::read(folder.join(&f.path))?;
            zw.start_file(&f.path, opts)
                .map_err(|e| StudioError::Publish(format!("ZIP write error: {e}")))?;
            zw.write_all(&data)?;
        }
        zw.finish()
            .map_err(|e| StudioError::Publish(format!("ZIP finish error: {e}")))?;
    }
    Ok(cursor.into_inner())
}

struct TransferStats {
    strategy: String,
    downloaded_files: usize,
    downloaded_bytes: u64,
    reused_files: usize,
    reused_bytes: u64,
    was_static_zip: bool,
}

fn apply_resolved_metadata(sub: &mut ReceivedSubscription, resolved: &ResolvedSource) {
    match resolved {
        ResolvedSource::HttpFeed {
            book_id,
            title,
            author,
            description,
            edition,
            sha256,
            size_bytes,
            changelog,
            published_at,
            site_url,
            rss_feed_url,
            language,
            dir,
            favicon_url,
            interactions,
            sync_manifest_url,
            tags,
            recommends,
            ..
        } => {
            if interactions.is_some() {
                sub.interactions = interactions.clone();
            }
            if !tags.is_empty() {
                sub.tags = tags.clone();
            }
            if !recommends.is_empty() {
                sub.recommends = recommends.clone();
            }
            if sync_manifest_url.is_some() {
                sub.sync_manifest_url = sync_manifest_url.clone();
                sub.sync_objects_base = None;
            }
            sub.book_id = book_id.clone();
            sub.title = title.clone();
            if !author.is_empty() {
                sub.author = author.clone();
            }
            if !description.is_empty() {
                sub.description = description.clone();
            }
            if site_url.is_some() {
                sub.site_url = site_url.clone();
            }
            if rss_feed_url.is_some() {
                sub.rss_feed_url = rss_feed_url.clone();
            }
            if language.is_some() {
                sub.language = language.clone();
            }
            if dir.is_some() {
                sub.dir = dir.clone();
            }
            if favicon_url.is_some() {
                sub.favicon_url = favicon_url.clone();
            }
            sub.available_edition = Some(edition.clone());
            sub.available_sha256 = Some(sha256.clone());
            sub.available_size_bytes = Some(*size_bytes);
            sub.available_changelog = changelog.clone();
            sub.available_published_at = Some(published_at.clone());
            sub.has_update = sub.installed_sha256.as_deref() != Some(sha256.as_str())
                || sub.installed_edition.as_deref() != Some(edition.as_str());
        }
        ResolvedSource::LocalFeed {
            book_id,
            title,
            author,
            description,
            edition,
            sha256,
            size_bytes,
            changelog,
            published_at,
            language,
            dir,
            favicon_url,
            tags,
            recommends,
            ..
        } => {
            if !tags.is_empty() {
                sub.tags = tags.clone();
            }
            if !recommends.is_empty() {
                sub.recommends = recommends.clone();
            }
            sub.book_id = book_id.clone();
            sub.title = title.clone();
            if !author.is_empty() {
                sub.author = author.clone();
            }
            if !description.is_empty() {
                sub.description = description.clone();
            }
            if language.is_some() {
                sub.language = language.clone();
            }
            if dir.is_some() {
                sub.dir = dir.clone();
            }
            if favicon_url.is_some() {
                sub.favicon_url = favicon_url.clone();
            }
            sub.available_edition = Some(edition.clone());
            sub.available_sha256 = Some(sha256.clone());
            sub.available_size_bytes = Some(*size_bytes);
            sub.available_changelog = changelog.clone();
            sub.available_published_at = Some(published_at.clone());
            sub.has_update = sub.installed_sha256.as_deref() != Some(sha256.as_str())
                || sub.installed_edition.as_deref() != Some(edition.as_str());
        }
        ResolvedSource::HttpSync {
            sync_url,
            manifest,
            manifest_sha256,
        } => {
            sub.sync_manifest_url = Some(sync_url.clone());
            sub.sync_objects_base = Some(manifest.objects_base.clone());
            sub.book_id = manifest.book_id.clone();
            if sub.title.is_empty() || sub.title == fallback_title_from_source(&sub.source) {
                sub.title = manifest.book_id.clone();
            }
            sub.available_edition = Some(manifest.edition.clone());
            sub.available_sha256 = Some(manifest_sha256.clone());
            sub.available_size_bytes = Some(manifest.total_bytes);
            sub.available_published_at = Some(manifest.published_at.clone());
            sub.has_update = sub.installed_sha256.as_deref() != Some(manifest_sha256.as_str())
                || sub.installed_edition.as_deref() != Some(manifest.edition.as_str());
        }
        ResolvedSource::LocalSync {
            manifest,
            manifest_sha256,
            ..
        } => {
            sub.book_id = manifest.book_id.clone();
            if sub.title.is_empty() || sub.title == fallback_title_from_source(&sub.source) {
                sub.title = manifest.book_id.clone();
            }
            sub.available_edition = Some(manifest.edition.clone());
            sub.available_sha256 = Some(manifest_sha256.clone());
            sub.available_size_bytes = Some(manifest.total_bytes);
            sub.available_published_at = Some(manifest.published_at.clone());
            sub.has_update = sub.installed_sha256.as_deref() != Some(manifest_sha256.as_str())
                || sub.installed_edition.as_deref() != Some(manifest.edition.as_str());
        }
        ResolvedSource::HttpDirectOru {
            etag_or_sig,
            size_bytes,
            fallback_title,
            is_static_zip,
            ..
        } => {
            if *is_static_zip {
                sub.site_kind = "static_zip".to_string();
            }
            if sub.title.is_empty() {
                sub.title = fallback_title.clone();
            }
            sub.available_sha256 = etag_or_sig.clone();
            sub.available_size_bytes = *size_bytes;
            sub.has_update = match (sub.installed_sha256.as_deref(), etag_or_sig.as_deref()) {
                (None, _) => true,
                (Some(inst), Some(avail)) => inst != avail,
                (Some(_), None) => true,
            };
        }
        ResolvedSource::LocalDirectOru {
            book_id,
            title,
            author,
            description,
            edition,
            sha256,
            size_bytes,
            published_at,
            language,
            dir,
            is_static_zip,
            ..
        } => {
            if *is_static_zip {
                sub.site_kind = "static_zip".to_string();
            }
            if !*is_static_zip || sub.book_id.is_empty() {
                sub.book_id = book_id.clone();
            }
            if !*is_static_zip || sub.installed_edition.is_none() || sub.title.trim().is_empty() {
                sub.title = title.clone();
            }
            if !author.is_empty() {
                sub.author = author.clone();
            }
            if !description.is_empty() {
                sub.description = description.clone();
            }
            if language.is_some() {
                sub.language = language.clone();
            }
            if dir.is_some() {
                sub.dir = dir.clone();
            }
            sub.available_edition = Some(edition.clone());
            sub.available_sha256 = Some(sha256.clone());
            sub.available_size_bytes = Some(*size_bytes);
            sub.available_published_at = published_at.clone();
            sub.has_update = if *is_static_zip {
                sub.installed_sha256.as_deref() != Some(sha256.as_str())
            } else {
                sub.installed_sha256.as_deref() != Some(sha256.as_str())
                    || sub.installed_edition.as_deref() != Some(edition.as_str())
            };
        }
        ResolvedSource::HttpRssSite(p) => {
            sub.site_kind = "rss_site".to_string();
            sub.site_url = Some(p.site_url.clone());
            sub.rss_feed_url = p.primary_feed_url.clone().or_else(|| Some(p.site_url.clone()));
            sub.title = p.title.clone();
            if !p.author.is_empty() {
                sub.author = p.author.clone();
            }
            if !p.description.is_empty() {
                sub.description = p.description.clone();
            }
            sub.language = Some(p.lang.clone());
            sub.dir = Some(if is_rtl_language(&p.lang) { "rtl" } else { "ltr" }.to_string());
            if p.favicon_url.is_some() {
                sub.favicon_url = p.favicon_url.clone();
            }
            sub.available_edition = Some(p.edition.clone());
            sub.available_sha256 = Some(p.signature.clone());
            sub.available_published_at = p.latest_published.clone();
            sub.available_changelog = Some(format!(
                "{} item{} across {} feed{}",
                p.item_count,
                if p.item_count == 1 { "" } else { "s" },
                p.feeds.len(),
                if p.feeds.len() == 1 { "" } else { "s" }
            ));
            sub.has_update = sub.installed_sha256.as_deref() != Some(p.signature.as_str());
        }
    }
}

async fn resolve_source_metadata(workspace_dir: &Path, source: &str) -> Result<ResolvedSource> {
    let lower = source.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        resolve_http_source(workspace_dir, source).await
    } else {
        resolve_local_source(Path::new(source))
    }
}

async fn resolve_http_source(workspace_dir: &Path, raw_url: &str) -> Result<ResolvedSource> {
    let url = normalize_public_download_url(raw_url);
    let client = build_http_client(workspace_dir)?;

    // Direct `.oru` or `.zip` static site URL: use HEAD so checking metadata never downloads a large archive!
    let base_no_qs = url.split(['?', '#']).next().unwrap_or(&url).to_ascii_lowercase();
    if base_no_qs.ends_with(".oru") || base_no_qs.ends_with(".zip") {
        let is_static_zip = base_no_qs.ends_with(".zip");
        let head = client
            .head(&url)
            .send()
            .await
            .map_err(|e| StudioError::Publish(format!("Failed to reach {url}: {e}")))?;
        if head.status().is_success() {
            let etag = head
                .headers()
                .get(ETAG)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let last_modified = head
                .headers()
                .get(LAST_MODIFIED)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let size_bytes = head
                .headers()
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok());
            let etag_or_sig = etag.or_else(|| match (last_modified, size_bytes) {
                (Some(lm), Some(sz)) => Some(format!("lm:{lm}|len:{sz}")),
                (Some(lm), None) => Some(format!("lm:{lm}")),
                (None, Some(sz)) => Some(format!("len:{sz}")),
                (None, None) => None,
            });
            return Ok(ResolvedSource::HttpDirectOru {
                oru_url: url.clone(),
                etag_or_sig,
                size_bytes,
                fallback_title: fallback_title_from_source(&url),
                is_static_zip,
            });
        } else if head.status() != reqwest::StatusCode::METHOD_NOT_ALLOWED {
            return Err(StudioError::Publish(format!(
                "Remote server returned HTTP {} for {url}",
                head.status()
            )));
        }
    }

    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| StudioError::Publish(format!("Failed to fetch {url}: {e}")))?;
    if !resp.status().is_success() {
        return Err(StudioError::Publish(format!(
            "Remote server returned HTTP {} for {url}",
            resp.status()
        )));
    }
    let content_type = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let etag = resp
        .headers()
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let last_modified = resp
        .headers()
        .get(LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let content_len = resp
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());
    let header_sig = etag.or_else(|| match (last_modified, content_len) {
        (Some(lm), Some(sz)) => Some(format!("lm:{lm}|len:{sz}")),
        (Some(lm), None) => Some(format!("lm:{lm}")),
        (None, Some(sz)) => Some(format!("len:{sz}")),
        (None, None) => None,
    });

    if content_type.contains("application/zip")
        || content_type.contains("application/x-zip")
        || content_type.contains("application/octet-stream")
    {
        let is_static_zip = base_no_qs.ends_with(".zip")
            || content_type.contains("application/zip")
            || content_type.contains("application/x-zip");
        return Ok(ResolvedSource::HttpDirectOru {
            oru_url: url.clone(),
            etag_or_sig: header_sig,
            size_bytes: content_len,
            fallback_title: fallback_title_from_source(&url),
            is_static_zip,
        });
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| StudioError::Publish(format!("Failed to read response from {url}: {e}")))?;

    if bytes.starts_with(b"PK\x03\x04") {
        let sig = sha256_hex(&bytes);
        let is_static_zip = base_no_qs.ends_with(".zip")
            || content_type.contains("application/zip")
            || content_type.contains("application/x-zip");
        return Ok(ResolvedSource::HttpDirectOru {
            oru_url: url.clone(),
            etag_or_sig: Some(sig),
            size_bytes: Some(bytes.len() as u64),
            fallback_title: fallback_title_from_source(&url),
            is_static_zip,
        });
    }

    // Try `OruFeed` (`oru-feed.json`) first.
    if let Ok(feed) = serde_json::from_slice::<OruFeed>(&bytes) {
        feed.validate()?;
        let item = feed.items.first().ok_or_else(|| {
            StudioError::Publish("Subscription feed contains no published releases yet".into())
        })?;
        let author = feed
            .authors
            .first()
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let title = if !feed.title.trim().is_empty() {
            feed.title.clone()
        } else {
            item.title.clone()
        };
        let language = feed.language.clone();
        let dir = feed.dir.clone().or_else(|| {
            language
                .as_deref()
                .map(|l| if is_rtl_language(l) { "rtl" } else { "ltr" }.to_string())
        });
        return Ok(ResolvedSource::HttpFeed {
            download_url: normalize_public_download_url(&item.download_url),
            sync_manifest_url: item
                .sync_manifest_url
                .as_deref()
                .map(normalize_public_download_url),
            sync_manifest_sha256: item.sync_manifest_sha256.clone(),
            book_id: item.id.clone(),
            title,
            author,
            description: feed.description.clone().unwrap_or_default(),
            edition: item.edition.clone(),
            sha256: item.sha256.clone(),
            size_bytes: item.size_bytes,
            changelog: item.changelog.clone(),
            published_at: item.published_at.clone(),
            site_url: None,
            rss_feed_url: None,
            language,
            dir,
            favicon_url: feed.cover_url.clone(),
            interactions: feed.interactions.clone(),
            tags: feed.tags.clone(),
            recommends: feed.recommends.clone(),
        });
    }

    // Try `SyncManifest` (`oru-sync.json`).
    if let Ok(manifest) = serde_json::from_slice::<SyncManifest>(&bytes) {
        manifest.validate()?;
        let manifest_sha256 = sha256_hex(&bytes);
        return Ok(ResolvedSource::HttpSync {
            sync_url: url,
            manifest,
            manifest_sha256,
        });
    }

    // Level 2 Discovery: If an HTML page advertises `<link rel="alternate" type="application/oru+json" href="...">`,
    // follow it directly so Oru-compatible Astro sites deliver their authentic native `.oru` edition!
    if content_type.contains("text/html") || bytes.starts_with(b"<!") || bytes.starts_with(b"<html") {
        let html = String::from_utf8_lossy(&bytes);
        let companion_rss = discover_rss_feed_url(&html, &url);
        let html_favicon = discover_favicon_url(&html, &url);
        if let Some(native_feed_url) = discover_native_oru_feed_url(&html, &url) {
            if let Ok(feed_resp) = client.get(&native_feed_url).send().await {
                if feed_resp.status().is_success() {
                    if let Ok(feed_bytes) = feed_resp.bytes().await {
                        if let Ok(feed) = serde_json::from_slice::<OruFeed>(&feed_bytes) {
                            if feed.validate().is_ok() {
                                if let Some(item) = feed.items.first() {
                                    let author = feed
                                        .authors
                                        .first()
                                        .map(|a| a.name.clone())
                                        .unwrap_or_default();
                                    let title = if !feed.title.trim().is_empty() {
                                        feed.title.clone()
                                    } else {
                                        item.title.clone()
                                    };
                                    let language = feed.language.clone();
                                    let dir = feed.dir.clone().or_else(|| {
                                        language.as_deref().map(|l| {
                                            if is_rtl_language(l) { "rtl" } else { "ltr" }
                                                .to_string()
                                        })
                                    });
                                    return Ok(ResolvedSource::HttpFeed {
                                        download_url: normalize_public_download_url(&item.download_url),
                                        sync_manifest_url: item
                                            .sync_manifest_url
                                            .as_deref()
                                            .map(normalize_public_download_url),
                                        sync_manifest_sha256: item.sync_manifest_sha256.clone(),
                                        book_id: item.id.clone(),
                                        title,
                                        author,
                                        description: feed.description.clone().unwrap_or_default(),
                                        edition: item.edition.clone(),
                                        sha256: item.sha256.clone(),
                                        size_bytes: item.size_bytes,
                                        changelog: item.changelog.clone(),
                                        published_at: item.published_at.clone(),
                                        site_url: Some(url.clone()),
                                        rss_feed_url: companion_rss,
                                        language,
                                        dir,
                                        favicon_url: html_favicon.or_else(|| feed.cover_url.clone()),
                                        interactions: feed.interactions.clone(),
                                        tags: feed.tags.clone(),
                                        recommends: feed.recommends.clone(),
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Level 1 Fallback: Read-Only RSS 2.0 / Atom Reader for standard websites & feeds.
    let rss = probe_http_rss_site(&client, &url, &content_type, &bytes).await?;
    Ok(ResolvedSource::HttpRssSite(rss))
}

fn resolve_local_source(path: &Path) -> Result<ResolvedSource> {
    if !path.exists() {
        return Err(StudioError::Publish(format!(
            "Local release path does not exist: {}",
            path.display()
        )));
    }

    if path.is_dir() {
        let feed_path = path.join("oru-feed.json");
        if feed_path.is_file() {
            return resolve_local_feed(&feed_path);
        }
        let sync_path = path.join("oru-sync.json");
        if sync_path.is_file() {
            return resolve_local_sync(&sync_path);
        }
        // Fallback: first `.oru` file inside the folder, then `.zip` static site archive.
        let mut oru_candidates: Vec<PathBuf> = std::fs::read_dir(path)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("oru"))
            })
            .collect();
        oru_candidates.sort();
        if let Some(first) = oru_candidates.into_iter().next() {
            return resolve_local_oru(&first);
        }
        let mut zip_candidates: Vec<PathBuf> = std::fs::read_dir(path)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
            })
            .collect();
        zip_candidates.sort();
        if let Some(first) = zip_candidates.into_iter().next() {
            return resolve_local_zip(&first);
        }
        return Err(StudioError::Publish(format!(
            "No oru-feed.json, oru-sync.json, .oru, or static site .zip archive found in {}",
            path.display()
        )));
    }

    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.ends_with(".oru") {
        return resolve_local_oru(path);
    }
    if name.ends_with(".zip") {
        return resolve_local_zip(path);
    }
    if name == "oru-sync.json" {
        return resolve_local_sync(path);
    }
    resolve_local_feed(path)
}

fn resolve_local_feed(feed_path: &Path) -> Result<ResolvedSource> {
    let base_dir = feed_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let bytes = std::fs::read(feed_path)?;
    let feed: OruFeed = serde_json::from_slice(&bytes).map_err(|e| {
        StudioError::Publish(format!(
            "Invalid oru-feed.json at {}: {e}",
            feed_path.display()
        ))
    })?;
    feed.validate()?;
    let item = feed.items.first().ok_or_else(|| {
        StudioError::Publish("Local oru-feed.json contains no published releases yet".into())
    })?;

    let oru_filename = item
        .download_url
        .rsplit('/')
        .next()
        .unwrap_or("book.oru")
        .split(['?', '#'])
        .next()
        .unwrap_or("book.oru");
    let oru_path = base_dir.join(oru_filename);
    let sync_candidate = base_dir.join("oru-sync.json");
    let sync_manifest_path = sync_candidate.is_file().then_some(sync_candidate);
    let author = feed
        .authors
        .first()
        .map(|a| a.name.clone())
        .unwrap_or_default();

    let title = if !feed.title.trim().is_empty() {
        feed.title.clone()
    } else {
        item.title.clone()
    };
    let language = feed.language.clone();
    let dir = feed.dir.clone().or_else(|| {
        language
            .as_deref()
            .map(|l| if is_rtl_language(l) { "rtl" } else { "ltr" }.to_string())
    });

    Ok(ResolvedSource::LocalFeed {
        base_dir,
        oru_path,
        sync_manifest_path,
        sync_manifest_sha256: item.sync_manifest_sha256.clone(),
        book_id: item.id.clone(),
        title,
        author,
        description: feed.description.clone().unwrap_or_default(),
        edition: item.edition.clone(),
        sha256: item.sha256.clone(),
        size_bytes: item.size_bytes,
        changelog: item.changelog.clone(),
        published_at: item.published_at.clone(),
        language,
        dir,
        favicon_url: feed.cover_url.clone(),
        tags: feed.tags.clone(),
        recommends: feed.recommends.clone(),
    })
}

fn resolve_local_sync(sync_path: &Path) -> Result<ResolvedSource> {
    let base_dir = sync_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let bytes = std::fs::read(sync_path)?;
    let manifest: SyncManifest = serde_json::from_slice(&bytes)?;
    manifest.validate()?;
    let manifest_sha256 = sha256_hex(&bytes);
    Ok(ResolvedSource::LocalSync {
        base_dir,
        manifest,
        manifest_sha256,
    })
}

fn resolve_local_oru(oru_path: &Path) -> Result<ResolvedSource> {
    let arc = OruArchive::open(oru_path)?;
    let m = arc.manifest().clone();
    drop(arc);
    let size_bytes = std::fs::metadata(oru_path)?.len();
    let sha256 = sha256_file(oru_path)?;
    let language = (!m.default_locale.trim().is_empty()).then(|| m.default_locale.clone());
    let dir = language.as_deref().map(|l| {
        m.locales
            .get(l)
            .map(|loc| loc.dir.clone())
            .unwrap_or_else(|| if is_rtl_language(l) { "rtl" } else { "ltr" }.to_string())
    });
    Ok(ResolvedSource::LocalDirectOru {
        oru_path: oru_path.to_path_buf(),
        book_id: m.id,
        title: m.title,
        author: m.authors.first().map(|a| a.name.clone()).unwrap_or_default(),
        description: m.description.unwrap_or_default(),
        edition: m.edition,
        sha256,
        size_bytes,
        published_at: m.published_at,
        language,
        dir,
        is_static_zip: false,
    })
}

fn resolve_local_zip(zip_path: &Path) -> Result<ResolvedSource> {
    if OruArchive::open(zip_path).is_ok() {
        return resolve_local_oru(zip_path);
    }
    let file = std::fs::File::open(zip_path)?;
    ZipArchive::new(file).map_err(|e| {
        StudioError::Publish(format!(
            "Not a valid .zip static site archive at {}: {e}",
            zip_path.display()
        ))
    })?;
    let size_bytes = std::fs::metadata(zip_path)?.len();
    let sha256 = sha256_file(zip_path)?;
    let title = fallback_title_from_source(&zip_path.to_string_lossy());
    let edition = format!("zip-{}", &sha256[..8]);
    Ok(ResolvedSource::LocalDirectOru {
        oru_path: zip_path.to_path_buf(),
        book_id: format!("site-{}", &sha256[..8]),
        title,
        author: String::new(),
        description: String::new(),
        edition,
        sha256,
        size_bytes,
        published_at: None,
        language: None,
        dir: None,
        is_static_zip: true,
    })
}

#[allow(clippy::too_many_arguments)]
async fn receive_http_cas_delta(
    client: &Client,
    sync_manifest_url: &str,
    expected_manifest_sha256: Option<&str>,
    expected_book_id: Option<&str>,
    policy: &SyncPolicy,
    omitted_out: &mut Vec<OmittedAsset>,
    existing_oru: Option<&Path>,
    dest_path: &Path,
) -> Result<TransferStats> {
    let resp = client
        .get(sync_manifest_url)
        .send()
        .await
        .map_err(|e| StudioError::Publish(format!("Failed to fetch sync manifest: {e}")))?;
    if !resp.status().is_success() {
        return Err(StudioError::Publish(format!(
            "Sync manifest HTTP {}",
            resp.status()
        )));
    }
    let manifest_bytes = resp
        .bytes()
        .await
        .map_err(|e| StudioError::Publish(format!("Failed to read sync manifest: {e}")))?;
    if let Some(expected) = expected_manifest_sha256 {
        let actual = sha256_hex(&manifest_bytes);
        if actual != expected.to_ascii_lowercase() {
            return Err(StudioError::Publish(format!(
                "oru-sync.json SHA-256 mismatch (expected {expected}, got {actual})"
            )));
        }
    }

    let sync_manifest: SyncManifest = serde_json::from_slice(&manifest_bytes)?;
    sync_manifest.validate()?;
    if let Some(exp_id) = expected_book_id {
        if !book_ids_compatible(&sync_manifest.book_id, exp_id) {
            return Err(StudioError::Publish(format!(
                "book_id mismatch: expected '{exp_id}', got '{}'",
                sync_manifest.book_id
            )));
        }
    }

    let local_by_sha = index_local_oru_by_sha256(existing_oru);
    let part_path = dest_path.with_extension("oru.part");
    let mut downloaded_files = 0usize;
    let mut downloaded_bytes = 0u64;
    let mut reused_files = 0usize;
    let mut reused_bytes = 0u64;

    let res: Result<()> = async {
        let out_file = std::fs::File::create(&part_path)?;
        let mut zw = ZipWriter::new(out_file);

        for entry in &sync_manifest.files {
            validate_archive_path(&entry.path)?;
            let cached_local = local_by_sha.get(&entry.sha256);
            if cached_local.is_none() && !policy.allows(entry.category, entry.size) {
                omitted_out.push(OmittedAsset {
                    path: entry.path.clone(),
                    sha256: Some(entry.sha256.clone()),
                    size: entry.size,
                    mime: entry.mime.clone(),
                    category: entry.category,
                    store: entry.store,
                    object_url: Some(sync_manifest.resolve_object_url(sync_manifest_url, &entry.sha256)),
                    zip_url: None,
                    zip_local_header_offset: None,
                    zip_compressed_size: None,
                    zip_compression_method: None,
                    zip_crc32: None,
                });
                continue;
            }
            let bytes = if let Some(cached) = cached_local {
                reused_files += 1;
                reused_bytes += cached.len() as u64;
                cached.clone()
            } else {
                let obj_url = sync_manifest.resolve_object_url(sync_manifest_url, &entry.sha256);
                let obj_resp = client.get(&obj_url).send().await.map_err(|e| {
                    StudioError::Publish(format!("Failed to download delta object {}: {e}", entry.path))
                })?;
                if !obj_resp.status().is_success() {
                    return Err(StudioError::Publish(format!(
                        "Delta object HTTP {} for {}",
                        obj_resp.status(),
                        entry.path
                    )));
                }
                let data = obj_resp
                    .bytes()
                    .await
                    .map_err(|e| StudioError::Publish(format!("Failed to read delta object: {e}")))?
                    .to_vec();
                let actual_sha = sha256_hex(&data);
                if actual_sha != entry.sha256.to_ascii_lowercase() {
                    return Err(StudioError::Publish(format!(
                        "SHA-256 mismatch for '{}': expected {}, got {}",
                        entry.path, entry.sha256, actual_sha
                    )));
                }
                downloaded_files += 1;
                downloaded_bytes += data.len() as u64;
                data
            };

            let method = if entry.store {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            };
            zw.start_file(&entry.path, SimpleFileOptions::default().compression_method(method))
                .map_err(|e| StudioError::Publish(format!("ZIP write error: {e}")))?;
            zw.write_all(&bytes)?;
        }

        zw.finish()
            .map_err(|e| StudioError::Publish(format!("ZIP finish error: {e}")))?;

        verify_part_and_swap(&part_path, dest_path, expected_book_id, None)?;
        Ok(())
    }
    .await;

    if res.is_err() {
        let _ = std::fs::remove_file(&part_path);
    }
    res?;

    Ok(TransferStats {
        strategy: "cas_delta".to_string(),
        downloaded_files,
        downloaded_bytes,
        reused_files,
        reused_bytes,
        was_static_zip: false,
    })
}

async fn receive_http_full_oru(
    client: &Client,
    download_url: &str,
    expected_book_id: Option<&str>,
    expected_sha256: Option<&str>,
    fallback_title: Option<&str>,
    dest_path: &Path,
) -> Result<TransferStats> {
    let resp = client
        .get(download_url)
        .send()
        .await
        .map_err(|e| StudioError::Publish(format!("Failed to download archive: {e}")))?;
    if !resp.status().is_success() {
        return Err(StudioError::Publish(format!(
            "Remote archive returned HTTP {}",
            resp.status()
        )));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| StudioError::Publish(format!("Failed to read archive body: {e}")))?;

    if let Some(expected) = expected_sha256 {
        let actual = sha256_hex(&bytes);
        if actual != expected.to_ascii_lowercase() {
            return Err(StudioError::Publish(format!(
                ".oru SHA-256 mismatch: expected {expected}, got {actual}"
            )));
        }
    }

    let part_path = dest_path.with_extension("oru.part");
    std::fs::write(&part_path, &bytes)?;
    let was_static_zip =
        match verify_part_and_swap(&part_path, dest_path, expected_book_id, fallback_title) {
            Ok(flag) => flag,
            Err(e) => {
                let _ = std::fs::remove_file(&part_path);
                return Err(e);
            }
        };

    Ok(TransferStats {
        strategy: if was_static_zip {
            "static_zip_import".to_string()
        } else {
            "full_download".to_string()
        },
        downloaded_files: 1,
        downloaded_bytes: bytes.len() as u64,
        reused_files: 0,
        reused_bytes: 0,
        was_static_zip,
    })
}

fn receive_local_cas_delta(
    base_dir: &Path,
    sync_manifest_path: &Path,
    expected_manifest_sha256: Option<&str>,
    expected_book_id: Option<&str>,
    existing_oru: Option<&Path>,
    dest_path: &Path,
) -> Result<TransferStats> {
    let manifest_bytes = std::fs::read(sync_manifest_path)?;
    if let Some(expected) = expected_manifest_sha256 {
        let actual = sha256_hex(&manifest_bytes);
        if actual != expected.to_ascii_lowercase() {
            return Err(StudioError::Publish(format!(
                "local oru-sync.json SHA-256 mismatch (expected {expected}, got {actual})"
            )));
        }
    }
    let sync_manifest: SyncManifest = serde_json::from_slice(&manifest_bytes)?;
    sync_manifest.validate()?;
    if let Some(exp_id) = expected_book_id {
        if !book_ids_compatible(&sync_manifest.book_id, exp_id) {
            return Err(StudioError::Publish(format!(
                "book_id mismatch: expected '{exp_id}', got '{}'",
                sync_manifest.book_id
            )));
        }
    }

    let objects_dir = base_dir.join(sync_manifest.objects_base.trim().trim_matches('/'));
    let local_by_sha = index_local_oru_by_sha256(existing_oru);
    let part_path = dest_path.with_extension("oru.part");
    let mut downloaded_files = 0usize;
    let mut downloaded_bytes = 0u64;
    let mut reused_files = 0usize;
    let mut reused_bytes = 0u64;

    let res: Result<()> = (|| {
        let out_file = std::fs::File::create(&part_path)?;
        let mut zw = ZipWriter::new(out_file);

        for entry in &sync_manifest.files {
            validate_archive_path(&entry.path)?;
            let bytes = if let Some(cached) = local_by_sha.get(&entry.sha256) {
                reused_files += 1;
                reused_bytes += cached.len() as u64;
                cached.clone()
            } else {
                let obj_path = objects_dir.join(SyncManifest::object_rel_path(&entry.sha256));
                let data = std::fs::read(&obj_path).map_err(|e| {
                    StudioError::Publish(format!(
                        "Missing local delta object {} ({}): {e}",
                        entry.path,
                        obj_path.display()
                    ))
                })?;
                let actual_sha = sha256_hex(&data);
                if actual_sha != entry.sha256.to_ascii_lowercase() {
                    return Err(StudioError::Publish(format!(
                        "SHA-256 mismatch for local object '{}'",
                        entry.path
                    )));
                }
                downloaded_files += 1;
                downloaded_bytes += data.len() as u64;
                data
            };

            let method = if entry.store {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            };
            zw.start_file(&entry.path, SimpleFileOptions::default().compression_method(method))
                .map_err(|e| StudioError::Publish(format!("ZIP write error: {e}")))?;
            zw.write_all(&bytes)?;
        }

        zw.finish()
            .map_err(|e| StudioError::Publish(format!("ZIP finish error: {e}")))?;

        verify_part_and_swap(&part_path, dest_path, expected_book_id, None)?;
        Ok(())
    })();

    if res.is_err() {
        let _ = std::fs::remove_file(&part_path);
    }
    res?;

    Ok(TransferStats {
        strategy: "local_cas_delta".to_string(),
        downloaded_files,
        downloaded_bytes,
        reused_files,
        reused_bytes,
        was_static_zip: false,
    })
}

fn receive_local_full_oru(
    src_oru: &Path,
    expected_book_id: Option<&str>,
    expected_sha256: Option<&str>,
    fallback_title: Option<&str>,
    dest_path: &Path,
) -> Result<TransferStats> {
    if !src_oru.is_file() {
        return Err(StudioError::Publish(format!(
            "Local archive not found: {}",
            src_oru.display()
        )));
    }
    if let Some(expected) = expected_sha256 {
        let actual = sha256_file(src_oru)?;
        if actual != expected.to_ascii_lowercase() {
            return Err(StudioError::Publish(format!(
                "Local archive SHA-256 mismatch: expected {expected}, got {actual}"
            )));
        }
    }
    let part_path = dest_path.with_extension("oru.part");
    let size = std::fs::copy(src_oru, &part_path)?;
    let was_static_zip =
        match verify_part_and_swap(&part_path, dest_path, expected_book_id, fallback_title) {
            Ok(flag) => flag,
            Err(e) => {
                let _ = std::fs::remove_file(&part_path);
                return Err(e);
            }
        };
    Ok(TransferStats {
        strategy: if was_static_zip {
            "local_static_zip_import".to_string()
        } else {
            "local_copy".to_string()
        },
        downloaded_files: 1,
        downloaded_bytes: size,
        reused_files: 0,
        reused_bytes: 0,
        was_static_zip,
    })
}

/// Feed item IDs sometimes carry a release suffix (e.g. `book-id-774d4429`) while
/// the archive/sync manifest keeps the stable `book-id`. Treat a `-`/`.`/`_`
/// separated suffix as the same book identity; exact IDs still match first.
fn book_ids_compatible(actual: &str, expected: &str) -> bool {
    let a = actual.trim();
    let e = expected.trim();
    if a == e {
        return true;
    }
    if a.is_empty() || e.is_empty() {
        return false;
    }
    let suffix_of = |long: &str, short: &str| {
        long.strip_prefix(short).is_some_and(|rest| {
            rest.starts_with('-') || rest.starts_with('.') || rest.starts_with('_')
        })
    };
    suffix_of(e, a) || suffix_of(a, e)
}

fn verify_part_and_swap(
    part_path: &Path,
    dest_path: &Path,
    expected_book_id: Option<&str>,
    fallback_title: Option<&str>,
) -> Result<bool> {
    match OruArchive::open(part_path) {
        Ok(arc) => {
            if let Some(exp_id) = expected_book_id {
                if !book_ids_compatible(&arc.manifest().id, exp_id) {
                    return Err(StudioError::Publish(format!(
                        "Archive manifest.id '{}' does not match feed item '{exp_id}'",
                        arc.manifest().id
                    )));
                }
            }
            drop(arc);
            std::fs::rename(part_path, dest_path)?;
            Ok(false)
        }
        Err(open_err) => {
            if expected_book_id.is_some() {
                return Err(open_err.into());
            }
            let converted_part = dest_path.with_extension("oru.converted.part");
            let conv_res = import_archive_to_oru(part_path, &converted_part, fallback_title, None);
            let _ = std::fs::remove_file(part_path);
            conv_res.map_err(|conv_err| {
                let _ = std::fs::remove_file(&converted_part);
                StudioError::Publish(format!(
                    "Archive is neither a valid .oru book nor a static website .zip: {conv_err}"
                ))
            })?;
            let _ = OruArchive::open(&converted_part).inspect_err(|_| {
                let _ = std::fs::remove_file(&converted_part);
            })?;
            std::fs::rename(&converted_part, dest_path)?;
            Ok(true)
        }
    }
}

fn index_local_oru_by_sha256(existing_oru: Option<&Path>) -> HashMap<String, Vec<u8>> {
    let mut map = HashMap::new();
    let Some(path) = existing_oru else {
        return map;
    };
    let Ok(file) = std::fs::File::open(path) else {
        return map;
    };
    let Ok(mut zip) = ZipArchive::new(file) else {
        return map;
    };
    for idx in 0..zip.len() {
        if let Ok(mut entry) = zip.by_index(idx) {
            if entry.is_dir() {
                continue;
            }
            let mut buf = Vec::with_capacity(entry.size() as usize);
            if entry.read_to_end(&mut buf).is_ok() {
                let sha = sha256_hex(&buf);
                map.entry(sha).or_insert(buf);
            }
        }
    }
    map
}

fn fallback_title_from_source(source: &str) -> String {
    let clean = source.split(['?', '#']).next().unwrap_or(source);
    let last = clean
        .trim_end_matches('/')
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty() && *s != "oru-feed.json" && *s != "oru-sync.json")
        .unwrap_or("Subscribed Book");
    last.strip_suffix(".oru")
        .or_else(|| last.strip_suffix(".ORU"))
        .or_else(|| last.strip_suffix(".zip"))
        .or_else(|| last.strip_suffix(".ZIP"))
        .unwrap_or(last)
        .to_string()
}

fn human_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
