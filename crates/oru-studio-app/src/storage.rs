//! Telegram-style Data & Storage manager for subscriptions:
//! sync policy, cache quotas, auto-cleanup, offline Feed cache + omitted asset sidecars.

use crate::astro_site::{RssFeedSnapshot};
use crate::workspace::{now_rfc3339, Result, StudioError};
use chrono::{DateTime, Utc};
use oru_format::{
    classify_sync_category, sha256_hex, AssetSyncRule, FeedInteractions, OmittedAsset,
    SyncAssetCategory, SyncManifest, SyncPolicy,
};
use regex::Regex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, UNIX_EPOCH};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const RECEIVED_DIR: &str = ".oru-received";
const STORAGE_SETTINGS_FILE: &str = "storage-settings.json";
const FEED_CACHE_SUBDIR: &str = "feed-cache";
const OMITTED_SUBDIR: &str = "omitted";

pub const MB: u64 = 1024 * 1024;
pub const GB: u64 = 1024 * 1024 * 1024;

fn default_sync_policy() -> SyncPolicy {
    SyncPolicy {
        images: AssetSyncRule::max_bytes(5 * MB),
        audio: AssetSyncRule::max_bytes(15 * MB),
        video: AssetSyncRule::max_bytes(10 * MB),
        attachments: AssetSyncRule::disabled(),
    }
}
fn default_sync_interval() -> u32 { 30 }
fn default_max_total_cache() -> Option<u64> { Some(5 * GB) }
fn default_site_cache() -> Option<u64> { Some(1 * GB) }
fn default_keep_ttl() -> Option<u64> { Some(30 * 24 * 60 * 60) }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DataAndStorageConfig {
    #[serde(default = "default_sync_policy")]
    pub sync_policy: SyncPolicy,
    /// Background auto-sync cadence in minutes (`0` = manual only). Default 30.
    #[serde(default = "default_sync_interval")]
    pub sync_interval_minutes: u32,
    #[serde(default = "default_max_total_cache")]
    pub max_total_cache_bytes: Option<u64>,
    #[serde(default = "default_site_cache")]
    pub default_site_cache_bytes: Option<u64>,
    /// Keep media TTL in seconds (`None` = Forever).
    #[serde(default = "default_keep_ttl")]
    pub keep_media_ttl_secs: Option<u64>,
    #[serde(default)]
    pub last_cleanup_at: Option<String>,
}

impl Default for DataAndStorageConfig {
    fn default() -> Self {
        Self {
            sync_policy: default_sync_policy(),
            sync_interval_minutes: default_sync_interval(),
            max_total_cache_bytes: default_max_total_cache(),
            default_site_cache_bytes: default_site_cache(),
            keep_media_ttl_secs: default_keep_ttl(),
            last_cleanup_at: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageBreakdown {
    pub core_bytes: u64,
    pub image_bytes: u64,
    pub audio_bytes: u64,
    pub video_bytes: u64,
    pub attachment_bytes: u64,
    pub total_bytes: u64,
}

impl StorageBreakdown {
    fn add_category(&mut self, cat: SyncAssetCategory, size: u64) {
        match cat {
            SyncAssetCategory::Core => self.core_bytes += size,
            SyncAssetCategory::Image => self.image_bytes += size,
            SyncAssetCategory::Audio => self.audio_bytes += size,
            SyncAssetCategory::Video => self.video_bytes += size,
            SyncAssetCategory::Attachment => self.attachment_bytes += size,
        }
        self.total_bytes += size;
    }
    fn media_bytes(&self) -> u64 {
        self.image_bytes + self.audio_bytes + self.video_bytes + self.attachment_bytes
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SubscriptionStorageInfo {
    pub id: String,
    pub title: String,
    pub site_kind: String,
    pub pinned_offline: bool,
    pub breakdown: StorageBreakdown,
    pub effective_policy: SyncPolicy,
    pub policy_override: Option<SyncPolicy>,
    pub effective_quota_bytes: Option<u64>,
    pub max_cache_bytes: Option<u64>,
    pub feed_item_count: usize,
    pub media_file_count: usize,
    pub unread_count: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct StorageOverview {
    pub config: DataAndStorageConfig,
    pub totals: StorageBreakdown,
    pub subscriptions: Vec<SubscriptionStorageInfo>,
    pub next_cleanup_at: Option<String>,
    /// Read-only personal 🔖 Saved archive usage; never auto-cleaned.
    pub saved: crate::saved::SavedStorageSummary,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct CleanupReport {
    pub removed_files: usize,
    pub freed_bytes: u64,
    pub last_cleanup_at: Option<String>,
    pub total_media_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FetchedAsset {
    pub ok: bool,
    pub path: String,
    pub size_bytes: u64,
    pub media_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedFeedMedia {
    pub filename: String,
    pub path: String,
    pub object_url: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub mime: String,
    #[serde(default = "default_category")]
    pub category: SyncAssetCategory,
    #[serde(default)]
    pub sha256: Option<String>,
}
fn default_category() -> SyncAssetCategory { SyncAssetCategory::Attachment }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeedCacheItem {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub link: String,
    pub published_at: String,
    pub kind: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Full offline article rendered as safe HTML (media rewritten to local cache endpoints).
    #[serde(default)]
    pub content_html: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discussion_url: Option<String>,
    /// True when `content_html` holds full article body (not only a short RSS excerpt/summary).
    #[serde(default)]
    pub has_full_content: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeedCache {
    pub title: String,
    pub site_url: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    pub lang: String,
    pub dir: String,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub favicon_url: Option<String>,
    pub fetched_at: String,
    #[serde(default)]
    pub items: Vec<FeedCacheItem>,
    #[serde(default)]
    pub omitted: Vec<OmittedAsset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interactions: Option<FeedInteractions>,
    #[serde(default)]
    pub media: Vec<CachedFeedMedia>,
}

// ── paths ────────────────────────────────────────────────────────────────────
fn received_root(workspace_dir: &Path) -> PathBuf { workspace_dir.join(RECEIVED_DIR) }
fn storage_settings_path(workspace_dir: &Path) -> PathBuf { received_root(workspace_dir).join(STORAGE_SETTINGS_FILE) }
pub fn feed_cache_dir(workspace_dir: &Path, id: &str) -> PathBuf { received_root(workspace_dir).join(FEED_CACHE_SUBDIR).join(id) }
pub fn feed_cache_path(workspace_dir: &Path, id: &str) -> PathBuf { feed_cache_dir(workspace_dir, id).join("feed-cache.json") }
pub fn feed_media_dir(workspace_dir: &Path, id: &str) -> PathBuf { feed_cache_dir(workspace_dir, id).join("media") }
pub fn omitted_path(workspace_dir: &Path, id: &str) -> PathBuf { received_root(workspace_dir).join(OMITTED_SUBDIR).join(format!("{id}.json")) }

pub fn load_storage_config(workspace_dir: &Path) -> DataAndStorageConfig {
    std::fs::read_to_string(storage_settings_path(workspace_dir))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save_storage_config(workspace_dir: &Path, cfg: &DataAndStorageConfig) -> Result<DataAndStorageConfig> {
    let root = received_root(workspace_dir);
    std::fs::create_dir_all(&root)?;
    let mut normalized = cfg.clone();
    normalized.sync_interval_minutes = match normalized.sync_interval_minutes {
        0 | 15 | 30 | 60 | 360 => normalized.sync_interval_minutes,
        _ => 30,
    };
    let path = storage_settings_path(workspace_dir);
    let tmp = root.join(format!("{STORAGE_SETTINGS_FILE}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec_pretty(&normalized)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(normalized)
}

pub fn effective_policy(sub_policy: Option<&SyncPolicy>, cfg: &DataAndStorageConfig) -> SyncPolicy {
    sub_policy.cloned().unwrap_or_else(|| cfg.sync_policy.clone())
}
pub fn effective_quota(sub_quota: Option<u64>, cfg: &DataAndStorageConfig) -> Option<u64> {
    match sub_quota {
        Some(u64::MAX) => None,
        Some(v) => Some(v),
        None => cfg.default_site_cache_bytes,
    }
}

// ── omitted sidecar ──────────────────────────────────────────────────────────
pub fn load_omitted(workspace_dir: &Path, id: &str) -> Vec<OmittedAsset> {
    std::fs::read_to_string(omitted_path(workspace_dir, id))
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<OmittedAsset>>(&raw).ok())
        .unwrap_or_default()
}
pub fn save_omitted(workspace_dir: &Path, id: &str, assets: &[OmittedAsset]) -> Result<()> {
    let path = omitted_path(workspace_dir, id);
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(assets)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}
pub fn merge_omitted(workspace_dir: &Path, id: &str, additions: &[OmittedAsset]) -> Result<Vec<OmittedAsset>> {
    let mut list = load_omitted(workspace_dir, id);
    let mut seen: HashSet<String> = list.iter().map(|a| a.path.clone()).collect();
    for a in additions {
        if seen.insert(a.path.clone()) {
            list.push(a.clone());
        } else if let Some(existing) = list.iter_mut().find(|x| x.path == a.path) {
            if existing.size == 0 && a.size > 0 { existing.size = a.size; }
            if existing.object_url.is_none() { existing.object_url = a.object_url.clone(); }
        }
    }
    save_omitted(workspace_dir, id, &list)?;
    Ok(list)
}
pub fn remove_omitted(workspace_dir: &Path, id: &str, path: &str) -> Result<()> {
    let list: Vec<OmittedAsset> = load_omitted(workspace_dir, id).into_iter().filter(|a| a.path != path).collect();
    save_omitted(workspace_dir, id, &list)
}

// ── feed cache I/O ───────────────────────────────────────────────────────────
pub fn load_feed_cache(workspace_dir: &Path, id: &str) -> Option<FeedCache> {
    std::fs::read_to_string(feed_cache_path(workspace_dir, id))
        .ok()
        .and_then(|raw| serde_json::from_str::<FeedCache>(&raw).ok())
}
pub fn save_feed_cache(workspace_dir: &Path, id: &str, cache: &FeedCache) -> Result<()> {
    let dir = feed_cache_dir(workspace_dir, id);
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join("feed-cache.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(cache)?)?;
    std::fs::rename(&tmp, feed_cache_path(workspace_dir, id))?;
    Ok(())
}
pub fn load_feed_notes(workspace_dir: &Path, id: &str) -> BTreeMap<String, String> {
    std::fs::read_to_string(feed_cache_dir(workspace_dir, id).join("notes.json"))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}
pub fn set_feed_note(workspace_dir: &Path, id: &str, item_id: &str, body: &str) -> Result<BTreeMap<String, String>> {
    let dir = feed_cache_dir(workspace_dir, id);
    std::fs::create_dir_all(&dir)?;
    let mut notes = load_feed_notes(workspace_dir, id);
    let trimmed = body.trim();
    if trimmed.is_empty() {
        notes.remove(item_id);
    } else {
        notes.insert(item_id.to_string(), trimmed.to_string());
    }
    let tmp = dir.join("notes.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&notes)?)?;
    std::fs::rename(&tmp, dir.join("notes.json"))?;
    Ok(notes)
}

pub fn feed_media_path(workspace_dir: &Path, id: &str, filename: &str) -> PathBuf {
    feed_media_dir(workspace_dir, id).join(filename)
}

fn sanitize_file_component(raw: &str, fallback: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let trimmed = base.split(['?', '#']).next().unwrap_or(base);
    let mut out: String = trimmed
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '-' })
        .collect();
    while out.contains("--") { out = out.replace("--", "-"); }
    out = out.trim_matches(['-', '.']).chars().take(80).collect();
    if out.is_empty() { fallback.to_string() } else { out }
}

pub fn feed_media_filename(url: &str) -> String {
    let hash = sha256_hex(url.as_bytes());
    let base = url.split(['?', '#']).next().unwrap_or(url);
    let name = sanitize_file_component(base, "media.bin");
    format!("{}-{}", &hash[..8], name)
}

fn guess_category_from_url(url: &str) -> Option<SyncAssetCategory> {
    let lower = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or("");
    let cat = match ext {
        "png" | "jpg" | "jpeg" | "webp" | "avif" | "gif" | "bmp" | "svg" | "ico" => SyncAssetCategory::Image,
        "mp3" | "ogg" | "oga" | "opus" | "m4a" | "wav" | "flac" | "aac" => SyncAssetCategory::Audio,
        "mp4" | "m4v" | "webm" | "mkv" | "mov" | "ogv" => SyncAssetCategory::Video,
        "pdf" | "zip" | "tar" | "gz" | "7z" | "epub" | "docx" | "xlsx" | "pptx" => SyncAssetCategory::Attachment,
        _ => return None,
    };
    Some(cat)
}
fn guess_mime_from_category(cat: SyncAssetCategory, url_or_name: &str) -> String {
    let lower = url_or_name.to_ascii_lowercase();
    let ext = lower.rsplit(['.', '/', '?', '#']).next().unwrap_or("");
    match ext {
        "png" => "image/png", "jpg" | "jpeg" | "jfif" => "image/jpeg", "webp" => "image/webp",
        "avif" => "image/avif", "gif" => "image/gif", "svg" => "image/svg+xml", "ico" => "image/x-icon",
        "mp3" => "audio/mpeg", "ogg" | "oga" => "audio/ogg", "opus" => "audio/opus", "m4a" => "audio/mp4",
        "wav" => "audio/wav", "flac" => "audio/flac", "aac" => "audio/aac",
        "mp4" | "m4v" => "video/mp4", "webm" => "video/webm", "mkv" => "video/x-matroska", "mov" => "video/quicktime",
        "pdf" => "application/pdf", "zip" => "application/zip", "epub" => "application/epub+zip",
        _ => match cat {
            SyncAssetCategory::Image => "image/*", SyncAssetCategory::Audio => "audio/*",
            SyncAssetCategory::Video => "video/*", SyncAssetCategory::Attachment => "application/octet-stream",
            SyncAssetCategory::Core => "text/plain",
        },
    }.to_string()
}
fn rule_for(policy: &SyncPolicy, cat: SyncAssetCategory) -> Option<&AssetSyncRule> {
    match cat {
        SyncAssetCategory::Core => None,
        SyncAssetCategory::Image => Some(&policy.images),
        SyncAssetCategory::Audio => Some(&policy.audio),
        SyncAssetCategory::Video => Some(&policy.video),
        SyncAssetCategory::Attachment => Some(&policy.attachments),
    }
}
fn thread_id_from_link(link: &str) -> Option<u64> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)/threads/([1-9]\d{0,8})(?:/|\?|#|$)").unwrap());
    re.captures(link)?.get(1)?.as_str().parse().ok()
}

async fn probe_remote_size(client: &Client, url: &str) -> Option<u64> {
    if let Ok(resp) = client.head(url).timeout(Duration::from_secs(8)).send().await {
        if resp.status().is_success() {
            if let Some(len) = resp.content_length() {
                if len > 0 { return Some(len); }
            }
        }
    }
    if let Ok(resp) = client
        .get(url)
        .header(reqwest::header::RANGE, "bytes=0-0")
        .timeout(Duration::from_secs(10))
        .send()
        .await
    {
        if resp.status().is_success() || resp.status().as_u16() == 206 {
            if let Some(total) = resp
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.rsplit('/').next())
                .and_then(|v| v.trim().parse::<u64>().ok())
            {
                return Some(total);
            }
            return resp.content_length();
        }
    }
    None
}

/// Builds the full offline Feed cache from a live RSS/Atom snapshot, caching media according to
/// `policy` and recording omitted assets for one-click on-demand download.
pub async fn build_feed_cache(
    client: &Client,
    workspace_dir: &Path,
    sub_id: &str,
    snapshot: &RssFeedSnapshot,
    policy: &SyncPolicy,
    interactions: Option<FeedInteractions>,
) -> Result<FeedCache> {
    let media_dir = feed_media_dir(workspace_dir, sub_id);
    std::fs::create_dir_all(&media_dir)?;
    let existing_cache = load_feed_cache(workspace_dir, sub_id);
    let existing_items: HashMap<String, FeedCacheItem> = existing_cache
        .as_ref()
        .map(|c| c.items.iter().cloned().map(|i| (i.id.clone(), i)).collect())
        .unwrap_or_default();
    let mut media_entries: BTreeMap<String, CachedFeedMedia> = existing_cache
        .as_ref()
        .map(|c| c.media.iter().cloned().map(|m| (m.filename.clone(), m)).collect())
        .unwrap_or_default();
    let mut omitted_feed: Vec<OmittedAsset> = Vec::new();
    let url_re = OnceLock::<Regex>::new();
    let re = url_re.get_or_init(|| Regex::new(r#"https?://[^\s)"'<>]+"#).unwrap());

    let mut items = Vec::with_capacity(snapshot.items.len());
    for raw in &snapshot.items {
        let item_id = if raw.id.trim().is_empty() {
            format!("item-{}", &sha256_hex(format!("{}::{}", raw.link, raw.published_at).as_bytes())[..16])
        } else {
            raw.id.clone()
        };
        // Incremental refresh: when the live snapshot did not fetch full page content because the
        // item is already cached with full content, preserve the cached offline article as-is.
        if !raw.content_is_full {
            if let Some(prev) = existing_items.get(&item_id) {
                if prev.has_full_content && !prev.content_html.trim().is_empty() {
                    let thread_id = thread_id_from_link(&raw.link).or(prev.thread_id);
                    items.push(FeedCacheItem {
                        id: item_id,
                        title: raw.title.clone(),
                        summary: raw.summary.clone(),
                        link: raw.link.clone(),
                        published_at: raw.published_at.clone(),
                        kind: raw.kind.clone(),
                        tags: raw.tags.clone(),
                        content_html: prev.content_html.clone(),
                        thread_id,
                        discussion_url: if thread_id.is_none() && !raw.link.is_empty() {
                            Some(raw.link.clone())
                        } else {
                            prev.discussion_url.clone()
                        },
                        has_full_content: true,
                    });
                    continue;
                }
            }
        }
        let mut md = if raw.content_markdown.trim().is_empty() {
            raw.summary.clone()
        } else {
            raw.content_markdown.clone()
        };

        // Collect unique remote media URLs referenced in the article markdown.
        let mut urls: Vec<String> = Vec::new();
        let mut seen_urls = HashSet::new();
        for m in re.find_iter(&md) {
            let mut u = m.as_str().trim_end_matches([',', ';', ':', '.']).to_string();
            if u.ends_with("...") { u.truncate(u.len() - 3); }
            if guess_category_from_url(&u).is_some() && seen_urls.insert(u.clone()) {
                urls.push(u);
            }
        }

        for remote_url in urls {
            let cat = guess_category_from_url(&remote_url).unwrap_or(SyncAssetCategory::Attachment);
            let filename = feed_media_filename(&remote_url);
            let local_url = format!("/api/subscriptions/{}/feed-media/{}", sub_id, filename);
            let disk_path = media_dir.join(&filename);
            if disk_path.is_file() {
                // Already cached previously — reuse even if policy later changed.
                let size = std::fs::metadata(&disk_path).map(|m| m.len()).unwrap_or(0);
                if !media_entries.contains_key(&filename) {
                    media_entries.insert(filename.clone(), CachedFeedMedia {
                        filename: filename.clone(),
                        path: format!("feed-media/{filename}"),
                        object_url: remote_url.clone(),
                        size_bytes: size,
                        mime: guess_mime_from_category(cat, &filename),
                        category: cat,
                        sha256: None,
                    });
                }
                md = md.replace(&remote_url, &local_url);
                continue;
            }

            let known_size = probe_remote_size(client, &remote_url).await;
            let allow = match rule_for(policy, cat) {
                None => true,
                Some(rule) => {
                    if !rule.enabled { false }
                    else if let Some(limit) = rule.max_bytes { known_size.map(|s| s <= limit).unwrap_or(true) }
                    else { true }
                }
            };

            let mut saved = false;
            let mut final_size = known_size.unwrap_or(0);
            let mut final_mime = guess_mime_from_category(cat, &remote_url);
            let mut final_sha: Option<String> = None;
            if allow {
                if let Ok(resp) = client.get(&remote_url).timeout(Duration::from_secs(45)).send().await {
                    if resp.status().is_success() {
                        if let Some(ct) = resp.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()) {
                            final_mime = ct.split(';').next().unwrap_or(ct).trim().to_string();
                        }
                        if let Ok(bytes) = resp.bytes().await {
                            let size = bytes.len() as u64;
                            let limit_ok = rule_for(policy, cat).map(|r| {
                                r.enabled && r.max_bytes.map(|l| size <= l).unwrap_or(true)
                            }).unwrap_or(true);
                            if limit_ok {
                                if let Some(parent) = disk_path.parent() { std::fs::create_dir_all(parent)?; }
                                std::fs::write(&disk_path, &bytes)?;
                                final_size = size;
                                final_sha = Some(sha256_hex(&bytes));
                                saved = true;
                            } else {
                                final_size = size;
                            }
                        }
                    }
                }
            }

            if saved {
                media_entries.insert(filename.clone(), CachedFeedMedia {
                    filename: filename.clone(),
                    path: format!("feed-media/{filename}"),
                    object_url: remote_url.clone(),
                    size_bytes: final_size,
                    mime: final_mime,
                    category: cat,
                    sha256: final_sha,
                });
                md = md.replace(&remote_url, &local_url);
            } else {
                omitted_feed.push(OmittedAsset {
                    path: format!("feed-media/{filename}"),
                    sha256: None,
                    size: final_size,
                    mime: final_mime,
                    category: cat,
                    store: false,
                    object_url: Some(remote_url.clone()),
                    zip_url: None,
                    zip_local_header_offset: None,
                    zip_compressed_size: None,
                    zip_compression_method: None,
                    zip_crc32: None,
                });
                md = md.replace(&remote_url, &local_url);
            }
        }

        let slug_map = HashMap::new();
        let content_html = if md.trim().is_empty() {
            String::new()
        } else {
            crate::renderer::render_markdown_for_studio(&md, sub_id, &slug_map)
        };
        let thread_id = thread_id_from_link(&raw.link);
        items.push(FeedCacheItem {
            id: item_id,
            title: raw.title.clone(),
            summary: raw.summary.clone(),
            link: raw.link.clone(),
            published_at: raw.published_at.clone(),
            kind: raw.kind.clone(),
            tags: raw.tags.clone(),
            content_html,
            thread_id,
            discussion_url: if thread_id.is_none() && !raw.link.is_empty() { Some(raw.link.clone()) } else { None },
            has_full_content: raw.content_is_full && !md.trim().is_empty(),
        });
    }

    // Persist feed-media omitted assets into the shared sidecar (keep archive omitted entries).
    if !omitted_feed.is_empty() {
        merge_omitted(workspace_dir, sub_id, &omitted_feed)?;
    }
    // Keep omitted list limited to feed-media entries for the Feed API.
    let mut all_omitted = load_omitted(workspace_dir, sub_id);
    // Drop feed-media entries that are now present in cache media
    let cached_names: HashSet<String> = media_entries.keys().cloned().collect();
    all_omitted.retain(|a| {
        !(a.path.starts_with("feed-media/")
            && cached_names.contains(a.path.trim_start_matches("feed-media/")))
    });
    save_omitted(workspace_dir, sub_id, &all_omitted)?;
    let feed_omitted: Vec<OmittedAsset> = all_omitted
        .into_iter()
        .filter(|a| a.path.starts_with("feed-media/"))
        .collect();

    let cache = FeedCache {
        title: snapshot.title.clone(),
        site_url: snapshot.site_url.clone(),
        author: snapshot.author.clone(),
        description: snapshot.description.clone(),
        lang: snapshot.lang.clone(),
        dir: snapshot.dir.clone(),
        updated_at: snapshot.updated_at.clone(),
        favicon_url: snapshot.favicon_url.clone(),
        fetched_at: now_rfc3339(),
        items,
        omitted: feed_omitted,
        interactions,
        media: media_entries.into_values().collect(),
    };
    save_feed_cache(workspace_dir, sub_id, &cache)?;
    Ok(cache)
}

// ── storage overview / cleanup ───────────────────────────────────────────────
fn archive_breakdown(oru_path: &Path) -> StorageBreakdown {
    let mut b = StorageBreakdown { core_bytes: 0, image_bytes: 0, audio_bytes: 0, video_bytes: 0, attachment_bytes: 0, total_bytes: 0 };
    let Ok(file) = std::fs::File::open(oru_path) else { return b; };
    let Ok(mut zip) = ZipArchive::new(file) else { return b; };
    for i in 0..zip.len() {
        if let Ok(entry) = zip.by_index(i) {
            if entry.is_dir() { continue; }
            let name = entry.name().to_string();
            let cat = classify_sync_category(&name, "");
            b.add_category(cat, entry.size());
        }
    }
    b
}

fn feed_breakdown(workspace_dir: &Path, id: &str) -> (StorageBreakdown, usize) {
    let mut b = StorageBreakdown { core_bytes: 0, image_bytes: 0, audio_bytes: 0, video_bytes: 0, attachment_bytes: 0, total_bytes: 0 };
    let mut files = 0usize;
    let cache_path = feed_cache_path(workspace_dir, id);
    if let Ok(meta) = std::fs::metadata(&cache_path) { b.add_category(SyncAssetCategory::Core, meta.len()); }
    let media_dir = feed_media_dir(workspace_dir, id);
    if let Ok(rd) = std::fs::read_dir(&media_dir) {
        for ent in rd.flatten() {
            if !ent.path().is_file() { continue; }
            let name = ent.file_name().to_string_lossy().to_string();
            let cat = guess_category_from_url(&name).unwrap_or(SyncAssetCategory::Attachment);
            let size = ent.metadata().map(|m| m.len()).unwrap_or(0);
            b.add_category(cat, size);
            files += 1;
        }
    }
    (b, files)
}

pub fn storage_overview(workspace_dir: &Path) -> StorageOverview {
    let config = load_storage_config(workspace_dir);
    let subs = crate::subscriptions::list_subscriptions(workspace_dir);
    let mut totals = StorageBreakdown { core_bytes: 0, image_bytes: 0, audio_bytes: 0, video_bytes: 0, attachment_bytes: 0, total_bytes: 0 };
    let mut infos = Vec::new();
    for sub in subs {
        let mut b = StorageBreakdown { core_bytes: 0, image_bytes: 0, audio_bytes: 0, video_bytes: 0, attachment_bytes: 0, total_bytes: 0 };
        if let Ok(path) = crate::subscriptions::received_oru_path(workspace_dir, &sub.id) {
            if path.is_file() {
                let ab = archive_breakdown(&path);
                b.core_bytes += ab.core_bytes; b.image_bytes += ab.image_bytes; b.audio_bytes += ab.audio_bytes;
                b.video_bytes += ab.video_bytes; b.attachment_bytes += ab.attachment_bytes; b.total_bytes += ab.total_bytes;
            }
        }
        let (fb, media_files) = feed_breakdown(workspace_dir, &sub.id);
        b.core_bytes += fb.core_bytes; b.image_bytes += fb.image_bytes; b.audio_bytes += fb.audio_bytes;
        b.video_bytes += fb.video_bytes; b.attachment_bytes += fb.attachment_bytes; b.total_bytes += fb.total_bytes;
        totals.core_bytes += b.core_bytes; totals.image_bytes += b.image_bytes; totals.audio_bytes += b.audio_bytes;
        totals.video_bytes += b.video_bytes; totals.attachment_bytes += b.attachment_bytes; totals.total_bytes += b.total_bytes;
        let feed_items = load_feed_cache(workspace_dir, &sub.id).map(|c| c.items.len()).unwrap_or(0);
        infos.push(SubscriptionStorageInfo {
            id: sub.id.clone(),
            title: sub.title.clone(),
            site_kind: sub.site_kind.clone(),
            pinned_offline: sub.pinned_offline,
            breakdown: b,
            effective_policy: effective_policy(sub.sync_policy.as_ref(), &config),
            policy_override: sub.sync_policy.clone(),
            effective_quota_bytes: effective_quota(sub.max_cache_bytes, &config),
            max_cache_bytes: sub.max_cache_bytes,
            feed_item_count: feed_items,
            media_file_count: media_files,
            unread_count: sub.unread_count,
        });
    }
    let next_cleanup_at = config.keep_media_ttl_secs.and_then(|ttl| {
        let last = config.last_cleanup_at.as_deref().and_then(|s| DateTime::parse_from_rfc3339(s).ok());
        last.map(|d| (d.with_timezone(&Utc) + chrono::Duration::seconds(ttl as i64)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
    });
    let saved = crate::saved::saved_storage_summary(workspace_dir);
    StorageOverview { config, totals, subscriptions: infos, next_cleanup_at, saved }
}

fn file_mtime_secs(path: &Path) -> u64 {
    std::fs::metadata(path).ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn evict_feed_media(workspace_dir: &Path, id: &str, max_age_secs: Option<u64>, max_bytes: Option<u64>, now_secs: u64, force: bool) -> (usize, u64) {
    let mut removed = 0usize;
    let mut freed = 0u64;
    let Some(mut cache) = load_feed_cache(workspace_dir, id) else { return (0, 0); };
    let media_dir = feed_media_dir(workspace_dir, id);
    let mut kept: Vec<CachedFeedMedia> = Vec::new();
    let mut newly_omitted: Vec<OmittedAsset> = Vec::new();
    let mut files: Vec<(PathBuf, CachedFeedMedia, u64, u64)> = Vec::new();
    for m in cache.media.drain(..) {
        let path = media_dir.join(&m.filename);
        if !path.is_file() { continue; }
        let size = std::fs::metadata(&path).map(|x| x.len()).unwrap_or(0);
        let mtime = file_mtime_secs(&path);
        let stale = force || max_age_secs.map(|ttl| now_secs.saturating_sub(mtime) > ttl).unwrap_or(false);
        if stale {
            let _ = std::fs::remove_file(&path);
            removed += 1; freed += size;
            newly_omitted.push(OmittedAsset {
                path: format!("feed-media/{}", m.filename),
                sha256: m.sha256.clone(), size, mime: m.mime.clone(), category: m.category,
                store: false, object_url: Some(m.object_url.clone()), zip_url: None,
                zip_local_header_offset: None, zip_compressed_size: None, zip_compression_method: None, zip_crc32: None,
            });
        } else {
            files.push((path, m, size, mtime));
        }
    }
    // Quota enforcement: evict oldest media first until within site quota.
    if let Some(limit) = max_bytes {
        files.sort_by_key(|(_, _, _, mtime)| *mtime);
        let mut total: u64 = files.iter().map(|(_, _, s, _)| *s).sum();
        let mut evict_idx = 0usize;
        while total > limit && evict_idx < files.len() {
            let (path, m, size, _) = &files[evict_idx];
            let _ = std::fs::remove_file(path);
            removed += 1; freed += *size; total = total.saturating_sub(*size);
            newly_omitted.push(OmittedAsset {
                path: format!("feed-media/{}", m.filename),
                sha256: m.sha256.clone(), size: *size, mime: m.mime.clone(), category: m.category,
                store: false, object_url: Some(m.object_url.clone()), zip_url: None,
                zip_local_header_offset: None, zip_compressed_size: None, zip_compression_method: None, zip_crc32: None,
            });
            evict_idx += 1;
        }
        kept.extend(files.into_iter().skip(evict_idx).map(|(_, m, _, _)| m));
    } else {
        kept.extend(files.into_iter().map(|(_, m, _, _)| m));
    }
    cache.media = kept;
    cache.omitted.retain(|a| !newly_omitted.iter().any(|n| n.path == a.path));
    cache.omitted.extend(newly_omitted.iter().cloned());
    let _ = save_feed_cache(workspace_dir, id, &cache);
    if !newly_omitted.is_empty() { let _ = merge_omitted(workspace_dir, id, &newly_omitted); }
    (removed, freed)
}

fn resolve_sync_object_url(
    sub: &crate::subscriptions::ReceivedSubscription,
    sha: &str,
) -> Option<String> {
    let manifest_url = sub.sync_manifest_url.as_deref()?.trim();
    if !(manifest_url.starts_with("http://") || manifest_url.starts_with("https://")) {
        return None;
    }
    let rel = SyncManifest::object_rel_path(sha);
    let base = sub.sync_objects_base.as_deref().unwrap_or("objects").trim();
    if base.starts_with("http://") || base.starts_with("https://") {
        return Some(format!("{}/{rel}", base.trim_end_matches('/')));
    }
    let dir = manifest_url
        .rsplit_once('/')
        .map(|(p, _)| p)
        .unwrap_or_else(|| manifest_url.trim_end_matches('/'));
    let subpath = base.trim_matches('/');
    if subpath.is_empty() {
        Some(format!("{dir}/{rel}"))
    } else {
        Some(format!("{dir}/{subpath}/{rel}"))
    }
}

fn list_archive_media(oru_path: &Path) -> Vec<(String, u64)> {
    let Ok(file) = std::fs::File::open(oru_path) else {
        return Vec::new();
    };
    let Ok(mut zip) = ZipArchive::new(file) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index(i) else { continue };
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        if classify_sync_category(&name, "") == SyncAssetCategory::Core {
            continue;
        }
        out.push((name, entry.size()));
    }
    out
}

/// Removes selected non-core media entries from the received `.oru` archive, preserving all
/// core text/structure files. Evicted entries are recorded as `OmittedAsset` metadata so they
/// can be re-downloaded on demand with one click.
fn evict_archive_entries(
    workspace_dir: &Path,
    sub: &crate::subscriptions::ReceivedSubscription,
    names: &HashSet<String>,
) -> Result<(usize, u64)> {
    if names.is_empty() {
        return Ok((0, 0));
    }
    let Ok(oru_path) = crate::subscriptions::received_oru_path(workspace_dir, &sub.id) else {
        return Ok((0, 0));
    };
    if !oru_path.is_file() {
        return Ok((0, 0));
    }
    let tmp = oru_path.with_extension("oru.clean.tmp");
    let mut omitteds: Vec<OmittedAsset> = Vec::new();
    let mut removed = 0usize;
    let mut freed = 0u64;
    {
        let file = std::fs::File::open(&oru_path)
            .map_err(|e| StudioError::Publish(format!("failed to open archive: {e}")))?;
        let mut zip = ZipArchive::new(file)
            .map_err(|e| StudioError::Publish(format!("archive ZIP error: {e}")))?;
        let out = std::fs::File::create(&tmp)
            .map_err(|e| StudioError::Publish(format!("failed to create cleaned archive: {e}")))?;
        let mut zw = ZipWriter::new(out);
        for i in 0..zip.len() {
            let mut entry = zip
                .by_index(i)
                .map_err(|e| StudioError::Publish(format!("archive read error: {e}")))?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().to_string();
            let cat = classify_sync_category(&name, "");
            let mut data = Vec::new();
            entry
                .read_to_end(&mut data)
                .map_err(|e| StudioError::Publish(format!("archive entry read error: {e}")))?;
            if names.contains(&name) && cat != SyncAssetCategory::Core {
                let sha = sha256_hex(&data);
                let size = data.len() as u64;
                omitteds.push(OmittedAsset {
                    path: name.clone(),
                    sha256: Some(sha.clone()),
                    size,
                    mime: guess_mime_from_category(cat, &name),
                    category: cat,
                    store: false,
                    object_url: resolve_sync_object_url(sub, &sha),
                    zip_url: None,
                    zip_local_header_offset: None,
                    zip_compressed_size: None,
                    zip_compression_method: None,
                    zip_crc32: None,
                });
                removed += 1;
                freed += size;
                continue;
            }
            let opts = if cat == SyncAssetCategory::Core {
                SimpleFileOptions::default()
                    .compression_method(CompressionMethod::Deflated)
                    .large_file(true)
            } else {
                SimpleFileOptions::default()
                    .compression_method(CompressionMethod::Stored)
                    .large_file(true)
            };
            zw.start_file(&name, opts)
                .map_err(|e| StudioError::Publish(format!("archive write error: {e}")))?;
            zw.write_all(&data)
                .map_err(|e| StudioError::Publish(format!("archive entry write error: {e}")))?;
        }
        zw.finish()
            .map_err(|e| StudioError::Publish(format!("archive finalize error: {e}")))?;
    }
    std::fs::rename(&tmp, &oru_path)
        .map_err(|e| StudioError::Publish(format!("failed to replace archive: {e}")))?;
    if !omitteds.is_empty() {
        merge_omitted(workspace_dir, &sub.id, &omitteds)?;
    }
    Ok((removed, freed))
}

fn evict_archive_media(
    workspace_dir: &Path,
    sub: &crate::subscriptions::ReceivedSubscription,
    max_age_secs: Option<u64>,
    max_bytes: Option<u64>,
    now_secs: u64,
) -> Result<(usize, u64)> {
    let Ok(oru_path) = crate::subscriptions::received_oru_path(workspace_dir, &sub.id) else {
        return Ok((0, 0));
    };
    if !oru_path.is_file() {
        return Ok((0, 0));
    }
    let archive_mtime = file_mtime_secs(&oru_path);
    let media = list_archive_media(&oru_path);
    if media.is_empty() {
        return Ok((0, 0));
    }
    let mut evict: HashSet<String> = HashSet::new();
    let mut total: u64 = media.iter().map(|(_, size)| *size).sum();
    if let Some(ttl) = max_age_secs {
        if now_secs.saturating_sub(archive_mtime) > ttl {
            for (name, _) in &media {
                evict.insert(name.clone());
            }
            total = 0;
        }
    }
    if let Some(limit) = max_bytes {
        if total > limit {
            for (name, size) in &media {
                if total <= limit {
                    break;
                }
                if evict.insert(name.clone()) {
                    total = total.saturating_sub(*size);
                }
            }
        }
    }
    evict_archive_entries(workspace_dir, sub, &evict)
}

pub fn cleanup_storage(workspace_dir: &Path, now: DateTime<Utc>) -> Result<CleanupReport> {
    let mut cfg = load_storage_config(workspace_dir);
    let now_secs = now.timestamp().max(0) as u64;
    let subs = crate::subscriptions::list_subscriptions(workspace_dir);
    let mut total_removed = 0usize;
    let mut total_freed = 0u64;
    for sub in &subs {
        if sub.pinned_offline {
            continue;
        }
        let quota = effective_quota(sub.max_cache_bytes, &cfg);
        // 1) Feed media: TTL + per-site quota.
        let (r, f) = evict_feed_media(
            workspace_dir,
            &sub.id,
            cfg.keep_media_ttl_secs,
            quota,
            now_secs,
            false,
        );
        total_removed += r;
        total_freed += f;
        // 2) Archive media: TTL + remaining per-site quota after Feed media.
        let feed_remaining: u64 = load_feed_cache(workspace_dir, &sub.id)
            .map(|c| {
                c.media
                    .iter()
                    .filter_map(|m| {
                        let p = feed_media_path(workspace_dir, &sub.id, &m.filename);
                        p.is_file().then(|| std::fs::metadata(&p).map(|x| x.len()).unwrap_or(0))
                    })
                    .sum()
            })
            .unwrap_or(0);
        let archive_budget = quota.map(|q| q.saturating_sub(feed_remaining));
        if let Ok((r, f)) = evict_archive_media(
            workspace_dir,
            sub,
            cfg.keep_media_ttl_secs,
            archive_budget,
            now_secs,
        ) {
            total_removed += r;
            total_freed += f;
        }
    }
    // Global quota: evict oldest remaining Feed + archive media across unpinned subscriptions.
    if let Some(global_limit) = cfg.max_total_cache_bytes {
        struct Candidate {
            mtime: u64,
            sub_id: String,
            is_archive: bool,
            name: String,
            size: u64,
        }
        let mut candidates: Vec<Candidate> = Vec::new();
        for sub in &subs {
            if sub.pinned_offline {
                continue;
            }
            if let Some(cache) = load_feed_cache(workspace_dir, &sub.id) {
                for m in cache.media {
                    let p = feed_media_path(workspace_dir, &sub.id, &m.filename);
                    if p.is_file() {
                        let size = std::fs::metadata(&p).map(|x| x.len()).unwrap_or(0);
                        candidates.push(Candidate {
                            mtime: file_mtime_secs(&p),
                            sub_id: sub.id.clone(),
                            is_archive: false,
                            name: m.filename,
                            size,
                        });
                    }
                }
            }
            if let Ok(oru_path) = crate::subscriptions::received_oru_path(workspace_dir, &sub.id) {
                if oru_path.is_file() {
                    let mtime = file_mtime_secs(&oru_path);
                    for (name, size) in list_archive_media(&oru_path) {
                        candidates.push(Candidate {
                            mtime,
                            sub_id: sub.id.clone(),
                            is_archive: true,
                            name,
                            size,
                        });
                    }
                }
            }
        }
        let mut total_media: u64 = candidates.iter().map(|c| c.size).sum();
        if total_media > global_limit {
            candidates.sort_by_key(|c| c.mtime);
            let mut archive_batches: HashMap<String, HashSet<String>> = HashMap::new();
            for cand in candidates {
                if total_media <= global_limit {
                    break;
                }
                if cand.is_archive {
                    let batch = archive_batches.entry(cand.sub_id.clone()).or_default();
                    if batch.insert(cand.name.clone()) {
                        total_media = total_media.saturating_sub(cand.size);
                        total_removed += 1;
                        total_freed += cand.size;
                    }
                } else {
                    let p = feed_media_path(workspace_dir, &cand.sub_id, &cand.name);
                    if std::fs::remove_file(&p).is_ok() {
                        let mut cache = load_feed_cache(workspace_dir, &cand.sub_id).unwrap_or_else(|| {
                            FeedCache {
                                title: String::new(),
                                site_url: String::new(),
                                author: String::new(),
                                description: String::new(),
                                lang: "en".into(),
                                dir: "ltr".into(),
                                updated_at: None,
                                favicon_url: None,
                                fetched_at: now_rfc3339(),
                                items: vec![],
                                omitted: vec![],
                                interactions: None,
                                media: vec![],
                            }
                        });
                        if let Some(pos) = cache.media.iter().position(|x| x.filename == cand.name) {
                            let m = cache.media.remove(pos);
                            let om = OmittedAsset {
                                path: format!("feed-media/{}", m.filename),
                                sha256: m.sha256.clone(),
                                size: cand.size,
                                mime: m.mime.clone(),
                                category: m.category,
                                store: false,
                                object_url: Some(m.object_url.clone()),
                                zip_url: None,
                                zip_local_header_offset: None,
                                zip_compressed_size: None,
                                zip_compression_method: None,
                                zip_crc32: None,
                            };
                            cache.omitted.push(om.clone());
                            let _ = save_feed_cache(workspace_dir, &cand.sub_id, &cache);
                            let _ = merge_omitted(workspace_dir, &cand.sub_id, &[om]);
                        }
                        total_media = total_media.saturating_sub(cand.size);
                        total_removed += 1;
                        total_freed += cand.size;
                    }
                }
            }
            for (sid, names) in archive_batches {
                if let Some(sub) = subs.iter().find(|s| s.id == sid) {
                    let _ = evict_archive_entries(workspace_dir, sub, &names);
                }
            }
        }
    }
    cfg.last_cleanup_at = Some(now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    save_storage_config(workspace_dir, &cfg)?;
    Ok(CleanupReport {
        removed_files: total_removed,
        freed_bytes: total_freed,
        last_cleanup_at: cfg.last_cleanup_at,
        total_media_bytes: storage_overview(workspace_dir).totals.media_bytes(),
    })
}

pub fn reset_media_cache(workspace_dir: &Path, only_sub_id: Option<&str>) -> Result<CleanupReport> {
    let now = Utc::now();
    let subs = crate::subscriptions::list_subscriptions(workspace_dir);
    let mut removed = 0usize; let mut freed = 0u64;
    for sub in &subs {
        if let Some(target) = only_sub_id {
            if sub.id != target { continue; }
        }
        let (r, f) = evict_feed_media(workspace_dir, &sub.id, None, None, now.timestamp() as u64, true);
        removed += r; freed += f;
    }
    let mut cfg = load_storage_config(workspace_dir);
    cfg.last_cleanup_at = Some(now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    save_storage_config(workspace_dir, &cfg)?;
    Ok(CleanupReport { removed_files: removed, freed_bytes: freed, last_cleanup_at: cfg.last_cleanup_at, total_media_bytes: storage_overview(workspace_dir).totals.media_bytes() })
}

/// Downloads one previously omitted asset and stores it either in the Feed media cache or inside
/// the received `.oru` archive (on-demand media placeholder click).
pub async fn fetch_omitted_asset(client: &Client, workspace_dir: &Path, id: &str, asset_path: &str) -> Result<FetchedAsset> {
    let clean = asset_path.trim();
    if clean.is_empty() || clean.contains("..") || clean.starts_with('/') || clean.contains('\\') {
        return Err(StudioError::Publish("invalid omitted asset path".into()));
    }
    let omitted = load_omitted(workspace_dir, id);
    let entry = omitted.iter().find(|a| a.path == clean).cloned().ok_or_else(|| {
        StudioError::Publish(format!("asset '{clean}' is not listed as omitted"))
    })?;
    let object_url = entry.object_url.clone().ok_or_else(|| StudioError::Publish("omitted asset has no download URL".into()))?;
    if !(object_url.starts_with("http://") || object_url.starts_with("https://")) {
        return Err(StudioError::Publish("unsupported omitted asset URL".into()));
    }
    let resp = client.get(&object_url).timeout(Duration::from_secs(60)).send().await
        .map_err(|e| StudioError::Publish(format!("failed to download asset: {e}")))?;
    if !resp.status().is_success() {
        return Err(StudioError::Publish(format!("asset server returned HTTP {}", resp.status())));
    }
    let bytes = resp.bytes().await.map_err(|e| StudioError::Publish(format!("failed to read asset: {e}")))?.to_vec();
    if let Some(expected) = entry.sha256.as_deref().filter(|s| s.len() == 64) {
        let actual = sha256_hex(&bytes);
        if actual != expected.to_ascii_lowercase() {
            return Err(StudioError::Publish("downloaded asset SHA-256 mismatch".into()));
        }
    }
    let size = bytes.len() as u64;
    if let Some(filename) = clean.strip_prefix("feed-media/") {
        if filename.contains('/') || filename.is_empty() {
            return Err(StudioError::Publish("invalid feed media filename".into()));
        }
        let media_dir = feed_media_dir(workspace_dir, id);
        std::fs::create_dir_all(&media_dir)?;
        std::fs::write(media_dir.join(filename), &bytes)?;
        if let Some(mut cache) = load_feed_cache(workspace_dir, id) {
            cache.omitted.retain(|a| a.path != clean);
            if !cache.media.iter().any(|m| m.filename == filename) {
                cache.media.push(CachedFeedMedia {
                    filename: filename.to_string(), path: clean.to_string(), object_url,
                    size_bytes: size, mime: entry.mime.clone(), category: entry.category,
                    sha256: Some(sha256_hex(&bytes)),
                });
            }
            save_feed_cache(workspace_dir, id, &cache)?;
        }
        remove_omitted(workspace_dir, id, clean)?;
        return Ok(FetchedAsset {
            ok: true, path: clean.to_string(), size_bytes: size,
            media_url: Some(format!("/api/subscriptions/{}/feed-media/{}", id, filename)),
        });
    }
    // Archive asset: inject into received `.oru` zip.
    let oru_path = crate::subscriptions::received_oru_path(workspace_dir, id)?;
    if oru_path.is_file() {
        let tmp = oru_path.with_extension("oru.tmp");
        let file = std::fs::File::open(&oru_path)?;
        let mut zip = ZipArchive::new(file).map_err(|e| StudioError::Publish(format!("ZIP error: {e}")))?;
        let out = std::fs::File::create(&tmp)?;
        let mut zw = ZipWriter::new(out);
        let store = entry.store || entry.category != SyncAssetCategory::Core;
        let entry_method = if store { CompressionMethod::Stored } else { CompressionMethod::Deflated };
        let entry_opts = SimpleFileOptions::default().compression_method(entry_method).large_file(true);
        let core_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).large_file(true);
        let stored_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored).large_file(true);
        let mut replaced = false;
        for i in 0..zip.len() {
            let mut e = zip.by_index(i).map_err(|e| StudioError::Publish(format!("ZIP error: {e}")))?;
            if e.is_dir() { continue; }
            let name = e.name().to_string();
            let mut data = Vec::new();
            e.read_to_end(&mut data)?;
            if name == clean {
                data = bytes.clone();
                replaced = true;
            }
            let opts = if name == clean {
                entry_opts
            } else if classify_sync_category(&name, "") != SyncAssetCategory::Core {
                stored_opts
            } else {
                core_opts
            };
            zw.start_file(&name, opts).map_err(|e| StudioError::Publish(format!("ZIP error: {e}")))?;
            zw.write_all(&data)?;
        }
        if !replaced {
            zw.start_file(clean, entry_opts).map_err(|e| StudioError::Publish(format!("ZIP error: {e}")))?;
            zw.write_all(&bytes)?;
        }
        zw.finish().map_err(|e| StudioError::Publish(format!("ZIP error: {e}")))?;
        std::fs::rename(&tmp, &oru_path)?;
    }
    remove_omitted(workspace_dir, id, clean)?;
    Ok(FetchedAsset { ok: true, path: clean.to_string(), size_bytes: size, media_url: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;
    use crate::astro_site::RssFeedEntry;

    #[test]
    fn default_policy_and_effective_rules_are_sane() {
        let cfg = DataAndStorageConfig::default();
        assert!(cfg.sync_policy.images.allows(4 * MB));
        assert!(!cfg.sync_policy.images.allows(6 * MB));
        assert!(cfg.sync_policy.audio.allows(10 * MB));
        assert!(!cfg.sync_policy.audio.allows(20 * MB));
        assert!(cfg.sync_policy.video.allows(5 * MB));
        assert!(!cfg.sync_policy.video.allows(20 * MB));
        assert!(!cfg.sync_policy.attachments.allows(100));
        assert!(cfg.sync_policy.allows(SyncAssetCategory::Core, 100 * MB));
        let override_policy = SyncPolicy {
            images: AssetSyncRule::disabled(),
            ..Default::default()
        };
        assert!(!effective_policy(Some(&override_policy), &cfg).images.allows(1));
    }

    #[test]
    fn omitted_sidecar_merges_and_cleanup_keeps_core_oru_and_prunes_feed_media() {
        let dir = std::env::temp_dir().join(format!("oru-storage-test-{}-{}", std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join(RECEIVED_DIR).join("books")).unwrap();
        let ws = dir.as_path();
        let reg = serde_json::json!({"subscriptions":[{
            "id":"sub-test001","source":"https://test.example/oru-feed.json","source_kind":"network",
            "title":"Test","oru_filename":"sub-test001.oru","added_at":"2026-12-18T00:00:00Z"
        }]});
        std::fs::write(ws.join(RECEIVED_DIR).join("subscriptions.json"), serde_json::to_vec(&reg).unwrap()).unwrap();
        // Minimal received archive with manifest.json (core) + media/photo.jpg (media)
        let oru_path = ws.join(RECEIVED_DIR).join("books").join("sub-test001.oru");
        {
            let out = std::fs::File::create(&oru_path).unwrap();
            let mut zw = ZipWriter::new(out);
            let opt = SimpleFileOptions::default();
            zw.start_file("manifest.json", opt).unwrap();
            zw.write_all(b"{\"oru_version\":\"1.0\"}").unwrap();
            zw.start_file("site/index.html", SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
            zw.write_all(b"<html>core article text</html>").unwrap();
            zw.start_file("site/media/photo.jpg", SimpleFileOptions::default().compression_method(CompressionMethod::Stored)).unwrap();
            zw.write_all(&vec![1u8; 4096]).unwrap();
            zw.finish().unwrap();
        }
        // Create a feed cache with one media file
        let cache = FeedCache {
            title: "Test".into(), site_url: "https://test.example/".into(), author: "A".into(),
            description: "D".into(), lang: "en".into(), dir: "ltr".into(), updated_at: None,
            favicon_url: None, fetched_at: now_rfc3339(), items: vec![], omitted: vec![], interactions: None,
            media: vec![CachedFeedMedia {
                filename: "abc-photo.jpg".into(), path: "feed-media/abc-photo.jpg".into(),
                object_url: "https://test.example/photo.jpg".into(), size_bytes: 10,
                mime: "image/jpeg".into(), category: SyncAssetCategory::Image, sha256: None,
            }],
        };
        save_feed_cache(ws, "sub-test001", &cache).unwrap();
        let mdir = feed_media_dir(ws, "sub-test001");
        std::fs::create_dir_all(&mdir).unwrap();
        std::fs::write(mdir.join("abc-photo.jpg"), b"0123456789").unwrap();
        // Verify storage overview includes core and media
        let ov = storage_overview(ws);
        assert!(ov.totals.core_bytes > 0);
        assert!(ov.totals.image_bytes > 0);
        let rep = reset_media_cache(ws, None).unwrap();
        assert!(rep.removed_files >= 1);
        assert!(!mdir.join("abc-photo.jpg").exists());
        // Core archive entries must still exist after cleanup
        let f = std::fs::File::open(&oru_path).unwrap();
        let mut z = ZipArchive::new(f).unwrap();
        assert!(z.by_name("manifest.json").is_ok());
        assert!(z.by_name("site/index.html").is_ok());
        let cache2 = load_feed_cache(ws, "sub-test001").unwrap();
        assert!(cache2.media.is_empty());
        assert!(cache2.omitted.iter().any(|o| o.path == "feed-media/abc-photo.jpg"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn feed_cache_reuses_full_cached_article_on_incremental_refresh() {
        let dir = std::env::temp_dir().join(format!("oru-feed-reuse-test-{}-{}", std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join(RECEIVED_DIR)).unwrap();
        let ws = dir.as_path();
        let make_snap = |full: bool, md: &str| RssFeedSnapshot {
            title: "Site".into(), site_url: "https://site.example/".into(), author: "A".into(),
            description: "Desc".into(), lang: "en".into(), dir: "ltr".into(), updated_at: None, favicon_url: None,
            items: vec![RssFeedEntry {
                id: "post-1".into(), title: "Hello".into(), summary: "Short excerpt".into(),
                link: "https://site.example/posts/hello/".into(), published_at: "2026-12-18T00:00:00Z".into(),
                kind: "post".into(), tags: vec![], content_markdown: md.into(),
                content_is_full: full,
            }],
        };
        let client = Client::builder().timeout(Duration::from_secs(1)).build().unwrap();
        let policy = SyncPolicy::default();
        let first = build_feed_cache(&client, ws, "sub-reuse01", &make_snap(true, "# Full offline body"), &policy, None).await.unwrap();
        assert!(first.items[0].has_full_content);
        assert!(first.items[0].content_html.contains("Full offline body"));
        let second = build_feed_cache(&client, ws, "sub-reuse01", &make_snap(false, "Short excerpt"), &policy, None).await.unwrap();
        assert!(second.items[0].has_full_content);
        assert!(second.items[0].content_html.contains("Full offline body"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cleanup_prunes_archive_media_keeps_core_records_omitted_and_respects_pinned() {
        let dir = std::env::temp_dir().join(format!("oru-archive-clean-test-{}-{}", std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        let root = dir.join(RECEIVED_DIR);
        std::fs::create_dir_all(root.join("books")).unwrap();
        let ws = dir.as_path();
        let oru_path = root.join("books").join("sub-archive01.oru");
        {
            let file = std::fs::File::create(&oru_path).unwrap();
            let mut zw = ZipWriter::new(file);
            let opts_d = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).large_file(true);
            let opts_s = SimpleFileOptions::default().compression_method(CompressionMethod::Stored).large_file(true);
            zw.start_file("manifest.json", opts_d).unwrap();
            zw.write_all(br#"{"id":"archive-book"}"#).unwrap();
            zw.start_file("site/index.html", opts_d).unwrap();
            zw.write_all(b"<h1>Core text survives</h1>").unwrap();
            zw.start_file("site/media/photo.jpg", opts_s).unwrap();
            zw.write_all(&vec![1u8; 100]).unwrap();
            zw.start_file("site/media/voice.ogg", opts_s).unwrap();
            zw.write_all(&vec![2u8; 300]).unwrap();
            zw.finish().unwrap();
        }
        let make_sub = |id: &str, pinned: bool, quota: Option<u64>| serde_json::json!({
            "id": id, "source": "https://site.example", "source_kind": "network",
            "title": "Site", "oru_filename": format!("{id}.oru"), "added_at": "2026-12-18T00:00:00Z",
            "pinned_offline": pinned, "max_cache_bytes": quota,
            "sync_manifest_url": "https://site.example/oru/oru-sync.json"
        });
        let reg = serde_json::json!({ "subscriptions": [
            make_sub("sub-archive01", false, Some(350)),
            make_sub("sub-pinned01", true, Some(1)),
        ]});
        // Pinned subscription shares an archive with media that must never be cleaned.
        let pinned_root = root.join("books").join("sub-pinned01.oru");
        std::fs::copy(&oru_path, &pinned_root).unwrap();
        std::fs::write(root.join("subscriptions.json"), serde_json::to_vec(&reg).unwrap()).unwrap();
        let cfg = DataAndStorageConfig { keep_media_ttl_secs: Some(30 * 24 * 60 * 60), max_total_cache_bytes: Some(5 * GB), default_site_cache_bytes: Some(GB), ..Default::default() };
        save_storage_config(ws, &cfg).unwrap();

        let now = Utc::now();
        let rep = cleanup_storage(ws, now).unwrap();
        assert_eq!(rep.removed_files, 1);
        assert_eq!(rep.freed_bytes, 100);
        // Core entries and the newer/larger kept media remain in the archive.
        let file = std::fs::File::open(&oru_path).unwrap();
        let mut zip = ZipArchive::new(file).unwrap();
        assert!(zip.by_name("manifest.json").is_ok());
        assert!(zip.by_name("site/index.html").is_ok());
        assert!(zip.by_name("site/media/photo.jpg").is_err());
        assert!(zip.by_name("site/media/voice.ogg").is_ok());
        drop(zip);
        let omitted = load_omitted(ws, "sub-archive01");
        assert_eq!(omitted.len(), 1);
        assert_eq!(omitted[0].path, "site/media/photo.jpg");
        let url = omitted[0].object_url.as_deref().unwrap();
        assert!(url.starts_with("https://site.example/oru/objects/"));
        assert!(url.ends_with(&omitted[0].sha256.clone().unwrap()));
        // Pinned archive is untouched by cleanup.
        assert!(ZipArchive::new(std::fs::File::open(&pinned_root).unwrap()).unwrap().by_name("site/media/photo.jpg").is_ok());

        // TTL cleanup later removes the remaining archive media but still preserves core.
        let later = now + chrono::Duration::days(31);
        let rep2 = cleanup_storage(ws, later).unwrap();
        assert!(rep2.removed_files >= 1);
        let mut zip = ZipArchive::new(std::fs::File::open(&oru_path).unwrap()).unwrap();
        assert!(zip.by_name("manifest.json").is_ok());
        assert!(zip.by_name("site/index.html").is_ok());
        assert!(zip.by_name("site/media/voice.ogg").is_err());
        drop(zip);
        assert!(load_omitted(ws, "sub-archive01").iter().any(|o| o.path == "site/media/voice.ogg"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn feed_cache_builds_offline_article_and_handles_omitted_media_urls() {
        let dir = std::env::temp_dir().join(format!("oru-feedcache-test-{}-{}", std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(dir.join(RECEIVED_DIR)).unwrap();
        let ws = dir.as_path();
        let snap = RssFeedSnapshot {
            title: "Site".into(), site_url: "https://site.example/".into(), author: "A".into(),
            description: "Desc".into(), lang: "en".into(), dir: "ltr".into(), updated_at: None, favicon_url: None,
            items: vec![RssFeedEntry {
                id: "post-1".into(), title: "Hello".into(), summary: "Short".into(),
                link: "https://site.example/threads/12/".into(), published_at: "2026-12-18T00:00:00Z".into(),
                kind: "thread".into(), tags: vec![], content_markdown: "Body text\n\n![big](https://site.example/img/big.jpg)".into(),
                content_is_full: true,
            }],
        };
        let client = Client::builder().timeout(Duration::from_secs(1)).build().unwrap();
        // Disabled images rule -> omitted URL placeholder, no network needed because rule disabled.
        let policy = SyncPolicy { images: AssetSyncRule::disabled(), ..Default::default() };
        let cache = build_feed_cache(&client, ws, "sub-feed001", &snap, &policy, None).await.unwrap();
        assert_eq!(cache.items.len(), 1);
        assert!(cache.items[0].content_html.contains("Body text"));
        assert!(cache.items[0].content_html.contains("/api/subscriptions/sub-feed001/feed-media/"));
        assert_eq!(cache.items[0].thread_id, Some(12));
        assert!(cache.omitted.iter().any(|o| o.path.starts_with("feed-media/")));
        assert!(load_feed_cache(ws, "sub-feed001").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
