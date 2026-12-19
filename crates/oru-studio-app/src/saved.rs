//! Personal 🔖 Saved archive — cache-immortal Saved Messages/clippings stored in
//! `<workspace>/.oru-saved/` (one atomic JSON file per item + copied media).
//! Independent from publishable books and untouched by subscription cache cleanup.

use crate::storage;
use crate::workspace::{self, now_rfc3339, Result, StudioError};
use oru_format::sha256_hex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

const SAVED_DIR: &str = ".oru-saved";
const ITEMS_SUBDIR: &str = "items";
const MEDIA_SUBDIR: &str = "media";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedItem {
    pub id: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_key: Option<String>,
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub content_html: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_text: Option<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_site_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_site_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_favicon_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_sub_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_item_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_archive_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_book_slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    #[serde(default)]
    pub media_files: Vec<String>,
    pub saved_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SaveRequest {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub source_key: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub content_html: Option<String>,
    #[serde(default)]
    pub quote_text: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub pinned: Option<bool>,
    #[serde(default)]
    pub source_site_title: Option<String>,
    #[serde(default)]
    pub source_site_url: Option<String>,
    #[serde(default)]
    pub source_favicon_url: Option<String>,
    #[serde(default)]
    pub source_sub_id: Option<String>,
    #[serde(default)]
    pub source_item_id: Option<String>,
    #[serde(default)]
    pub source_archive_path: Option<String>,
    #[serde(default)]
    pub source_book_slug: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub dir: Option<String>,
    #[serde(default)]
    pub original_url: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PatchSavedRequest {
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub pinned: Option<bool>,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SavedListQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SavedSourceInfo {
    pub key: String,
    pub label: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct SavedListResponse {
    pub items: Vec<SavedItem>,
    pub tags: Vec<String>,
    pub sources: Vec<SavedSourceInfo>,
    pub total: usize,
    pub saved_keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToggleResult {
    pub saved: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<SavedItem>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PromoteRequest {
    pub book_slug: String,
    pub entry_slug: String,
    #[serde(default)]
    pub include_full_text: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PromoteResult {
    pub ok: bool,
    pub book_slug: String,
    pub entry_slug: String,
    pub message_id: String,
    pub book_title: String,
    pub entry_title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SavedStarredNote {
    pub book_slug: String,
    pub book_title: String,
    pub entry_slug: String,
    pub entry_title: String,
    pub entry_icon: String,
    pub folder: Option<String>,
    pub message_id: String,
    pub kind: String,
    pub body: String,
    pub media_url: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SavedStorageSummary {
    pub item_count: usize,
    pub media_count: usize,
    pub bytes: u64,
}

fn saved_root(workspace_dir: &Path) -> PathBuf {
    workspace_dir.join(SAVED_DIR)
}
fn items_dir(workspace_dir: &Path) -> PathBuf {
    saved_root(workspace_dir).join(ITEMS_SUBDIR)
}
pub fn saved_media_dir(workspace_dir: &Path) -> PathBuf {
    saved_root(workspace_dir).join(MEDIA_SUBDIR)
}
fn item_path(workspace_dir: &Path, id: &str) -> Result<PathBuf> {
    let clean = sanitize_saved_id(id)?;
    Ok(items_dir(workspace_dir).join(format!("{clean}.json")))
}

fn sanitize_saved_id(raw: &str) -> Result<String> {
    let s = raw.trim();
    if s.is_empty()
        || s.len() > 96
        || !s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(StudioError::InvalidName(format!("invalid saved id '{raw}'")));
    }
    Ok(s.to_string())
}

fn sanitize_saved_media_filename(raw: &str) -> Result<String> {
    let s = raw.trim();
    if s.is_empty()
        || s.len() > 160
        || s.starts_with('.')
        || s.contains("..")
        || s.contains('/')
        || s.contains('\\')
        || !s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')
    {
        return Err(StudioError::InvalidName(format!(
            "invalid saved media filename '{raw}'"
        )));
    }
    Ok(s.to_string())
}

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);
fn make_saved_id(workspace_dir: &Path) -> String {
    loop {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let counter = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
        let hash = sha256_hex(
            format!("{nanos}:{counter}:{}", std::process::id()).as_bytes(),
        );
        let id = format!("sav-{}", &hash[..12]);
        if !items_dir(workspace_dir).join(format!("{id}.json")).exists() {
            return id;
        }
    }
}

fn normalize_tags(raw: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for tag in raw {
        let clean: String = tag
            .trim()
            .trim_start_matches('#')
            .trim()
            .chars()
            .take(40)
            .collect();
        if clean.is_empty() {
            continue;
        }
        let key = clean.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(clean);
        }
        if out.len() >= 40 {
            break;
        }
    }
    out
}

pub fn load_items(workspace_dir: &Path) -> Vec<SavedItem> {
    let dir = items_dir(workspace_dir);
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for ent in rd.flatten() {
        let path = ent.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(item) = serde_json::from_str::<SavedItem>(&raw) {
                items.push(item);
            }
        }
    }
    items
}

pub fn load_item(workspace_dir: &Path, id: &str) -> Result<SavedItem> {
    let path = item_path(workspace_dir, id)?;
    let raw = std::fs::read_to_string(&path).map_err(|_| {
        StudioError::InvalidName(format!("saved item '{id}' not found"))
    })?;
    Ok(serde_json::from_str(&raw)?)
}

pub fn save_item(workspace_dir: &Path, item: &SavedItem) -> Result<()> {
    let dir = items_dir(workspace_dir);
    std::fs::create_dir_all(&dir)?;
    let id = sanitize_saved_id(&item.id)?;
    let path = dir.join(format!("{id}.json"));
    let tmp = dir.join(format!("{id}.json.tmp"));
    std::fs::write(&tmp, serde_json::to_vec_pretty(item)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

fn source_key_for_item(item: &SavedItem) -> String {
    if let Some(sid) = item.source_sub_id.as_deref().filter(|s| !s.trim().is_empty()) {
        return format!("sub:{sid}");
    }
    if let Some(slug) = item.source_book_slug.as_deref().filter(|s| !s.trim().is_empty()) {
        return format!("book:{slug}");
    }
    if let Some(url) = item.source_site_url.as_deref().filter(|s| !s.trim().is_empty()) {
        return format!("url:{url}");
    }
    if let Some(site) = item.source_site_title.as_deref().filter(|s| !s.trim().is_empty()) {
        return format!("site:{site}");
    }
    "other".to_string()
}

fn source_label_for_item(item: &SavedItem) -> String {
    item.source_site_title
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| item.source_book_slug.clone().filter(|s| !s.trim().is_empty()))
        .or_else(|| item.source_site_url.clone().filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| "Saved".to_string())
}

fn collect_tags_and_sources(items: &[SavedItem]) -> (Vec<String>, Vec<SavedSourceInfo>) {
    let mut tag_map: BTreeMap<String, String> = BTreeMap::new();
    let mut source_map: BTreeMap<String, (String, usize)> = BTreeMap::new();
    let mut saved_keys: Vec<String> = Vec::new();
    let mut seen_keys = HashSet::new();
    for item in items {
        for tag in &item.tags {
            let key = tag.to_ascii_lowercase();
            tag_map.entry(key).or_insert_with(|| tag.clone());
        }
        let sk = source_key_for_item(item);
        let entry = source_map
            .entry(sk)
            .or_insert_with(|| (source_label_for_item(item), 0));
        entry.1 += 1;
        if let Some(key) = &item.source_key {
            if seen_keys.insert(key.clone()) {
                saved_keys.push(key.clone());
            }
        }
    }
    let sources = source_map
        .into_iter()
        .map(|(key, (label, count))| SavedSourceInfo { key, label, count })
        .collect();
    (tag_map.into_values().collect(), sources)
}

pub fn list_saved_response(workspace_dir: &Path, query: &SavedListQuery) -> SavedListResponse {
    let all = load_items(workspace_dir);
    let (tags, sources) = collect_tags_and_sources(&all);
    let mut saved_keys = Vec::new();
    let mut seen_keys = HashSet::new();
    for item in &all {
        if let Some(key) = &item.source_key {
            if seen_keys.insert(key.clone()) {
                saved_keys.push(key.clone());
            }
        }
    }
    let q = query.q.as_deref().map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
    let kind = query.kind.as_deref().map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
    let tag = query.tag.as_deref().map(|s| s.trim().trim_start_matches('#').to_ascii_lowercase()).unwrap_or_default();
    let source = query.source.as_deref().map(|s| s.trim()).unwrap_or("");
    let mut items: Vec<SavedItem> = all
        .into_iter()
        .filter(|item| {
            if !kind.is_empty() && item.kind.to_ascii_lowercase() != kind {
                return false;
            }
            if !tag.is_empty()
                && !item.tags.iter().any(|t| t.to_ascii_lowercase() == tag)
            {
                return false;
            }
            if !source.is_empty()
                && source_key_for_item(item) != source
                && item.source_sub_id.as_deref() != Some(source)
                && item.source_book_slug.as_deref() != Some(source)
            {
                return false;
            }
            if !q.is_empty() {
                let hay = format!(
                    "{} {} {} {} {}",
                    item.title,
                    item.summary,
                    item.note,
                    item.quote_text.as_deref().unwrap_or(""),
                    item.tags.join(" ")
                )
                .to_ascii_lowercase();
                if !hay.contains(&q) {
                    return false;
                }
            }
            true
        })
        .collect();
    items.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.saved_at.cmp(&a.saved_at))
            .then_with(|| b.id.cmp(&a.id))
    });
    let total = items.len();
    SavedListResponse {
        items,
        tags,
        sources,
        total,
        saved_keys,
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn sanitize_ext(filename: &str) -> String {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("bin")
        .to_ascii_lowercase();
    let clean: String = ext
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() && c.is_ascii())
        .take(8)
        .collect();
    if clean.is_empty() { "bin".to_string() } else { clean }
}

/// Copies local Feed media referenced by content_html into `.oru-saved/media/` with
/// content-addressed names and rewrites those URLs to `/api/saved/media/...`.
fn copy_feed_media_to_saved(
    workspace_dir: &Path,
    content_html: &str,
) -> Result<(String, Vec<String>)> {
    static MEDIA_URL_RE: OnceLock<Regex> = OnceLock::new();
    let re = MEDIA_URL_RE.get_or_init(|| {
        Regex::new(r#"(?i)/api/subscriptions/([a-z0-9_-]+)/feed-media/([^"'\s<>?#]+)"#)
            .unwrap()
    });
    let media_dir = saved_media_dir(workspace_dir);
    let mut replacements: Vec<(String, String, String)> = Vec::new();
    let mut media_files: Vec<String> = Vec::new();
    let mut seen_urls = HashSet::new();
    for cap in re.captures_iter(content_html) {
        let full = cap.get(0).unwrap().as_str().to_string();
        if !seen_urls.insert(full.clone()) {
            continue;
        }
        let sub_id = cap.get(1).unwrap().as_str();
        let filename = cap.get(2).unwrap().as_str();
        let src_path = storage::feed_media_path(workspace_dir, sub_id, filename);
        if !src_path.is_file() {
            continue;
        }
        let bytes = std::fs::read(&src_path)?;
        let sha = sha256_hex(&bytes);
        let ext = sanitize_ext(filename);
        let saved_name = format!("{sha}.{ext}");
        std::fs::create_dir_all(&media_dir)?;
        let dest = media_dir.join(&saved_name);
        if !dest.is_file() {
            let tmp = media_dir.join(format!("{saved_name}.tmp"));
            std::fs::write(&tmp, &bytes)?;
            std::fs::rename(&tmp, &dest)?;
        }
        let saved_url = format!("/api/saved/media/{saved_name}");
        if !replacements.iter().any(|(f, _, _)| f == &full) {
            replacements.push((full, saved_url, saved_name.clone()));
        }
        if !media_files.contains(&saved_name) {
            media_files.push(saved_name);
        }
    }
    let mut out = content_html.to_string();
    for (from, to, _) in &replacements {
        out = out.replace(from, to);
    }
    Ok((out, media_files))
}

fn gc_saved_media(workspace_dir: &Path) -> Vec<String> {
    let items = load_items(workspace_dir);
    let referenced: HashSet<String> = items
        .iter()
        .flat_map(|i| i.media_files.iter().cloned())
        .collect();
    let dir = saved_media_dir(workspace_dir);
    let mut removed = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for ent in rd.flatten() {
            let path = ent.path();
            if !path.is_file() {
                continue;
            }
            let name = ent.file_name().to_string_lossy().to_string();
            if name.ends_with(".tmp") || !referenced.contains(&name) {
                if std::fs::remove_file(&path).is_ok() {
                    removed.push(name);
                }
            }
        }
    }
    removed
}

fn effective_source_key(req: &SaveRequest, quote_suffix: bool) -> Option<String> {
    let base = req
        .source_key
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            match (
                req.source_sub_id.as_deref().filter(|s| !s.trim().is_empty()),
                req.source_item_id.as_deref().filter(|s| !s.trim().is_empty()),
            ) {
                (Some(sub), Some(item)) => Some(format!("feed:{sub}:{item}")),
                _ => None,
            }
        })
        .or_else(|| {
            let sub_or_slug = req
                .source_sub_id
                .clone()
                .or_else(|| req.source_book_slug.clone())?;
            let path = req
                .source_archive_path
                .clone()
                .filter(|s| !s.trim().is_empty())?;
            Some(format!("book:{sub_or_slug}:{path}"))
        });
    if !quote_suffix {
        return base.map(|s| s.trim().to_string());
    }
    let base = base?;
    if base.contains("::quote:") {
        return Some(base);
    }
    let quote = req.quote_text.as_deref().unwrap_or("");
    let hash = sha256_hex(quote.as_bytes());
    Some(format!("{base}::quote:{}", &hash[..10]))
}

fn build_saved_item(
    workspace_dir: &Path,
    req: &SaveRequest,
    existing: Option<&SavedItem>,
) -> Result<SavedItem> {
    let now = now_rfc3339();
    let id = existing
        .map(|e| e.id.clone())
        .unwrap_or_else(|| make_saved_id(workspace_dir));
    let mut item = existing.cloned().unwrap_or_else(|| SavedItem {
        id: id.clone(),
        kind: "article".into(),
        source_key: None,
        title: String::new(),
        summary: String::new(),
        content_html: String::new(),
        quote_text: None,
        note: String::new(),
        tags: Vec::new(),
        pinned: false,
        source_site_title: None,
        source_site_url: None,
        source_favicon_url: None,
        source_sub_id: None,
        source_item_id: None,
        source_archive_path: None,
        source_book_slug: None,
        author: None,
        lang: None,
        dir: None,
        original_url: None,
        published_at: None,
        media_files: Vec::new(),
        saved_at: now.clone(),
        updated_at: now.clone(),
    });
    item.id = id;
    item.updated_at = now;

    // Snapshot full episode from the offline Feed cache when saving a Feed item.
    let mut feed_snapshot: Option<(storage::FeedCache, storage::FeedCacheItem)> = None;
    if let (Some(sub_id), Some(item_id)) = (
        req.source_sub_id.as_deref().filter(|s| !s.trim().is_empty()),
        req.source_item_id.as_deref().filter(|s| !s.trim().is_empty()),
    ) {
        if let Some(cache) = storage::load_feed_cache(workspace_dir, sub_id) {
            if let Some(cached_item) = cache.items.iter().find(|i| i.id == item_id).cloned() {
                feed_snapshot = Some((cache, cached_item));
            }
        }
    }

    let kind_from_req = req
        .kind
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let quote_text = req
        .quote_text
        .clone()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(k) = kind_from_req {
        item.kind = k.to_string();
    } else if quote_text.is_some() {
        item.kind = "quote".into();
    } else if let Some((_, it)) = &feed_snapshot {
        item.kind = if it.kind == "thread" { "thread".into() } else { "article".into() };
    }
    if let Some(q) = quote_text.clone() {
        item.quote_text = Some(q);
    } else if existing.is_none() || req.kind.as_deref() == Some("quote") {
        // no change on normal update
    }
    if let Some(sk) = effective_source_key(req, quote_text.is_some()) {
        item.source_key = Some(sk);
    }
    if let Some(v) = req.pinned {
        item.pinned = v;
    }
    if let Some(t) = &req.title {
        if !t.trim().is_empty() {
            item.title = t.trim().to_string();
        }
    }
    if let Some(s) = &req.summary {
        item.summary = s.trim().to_string();
    }
    if let Some(html) = &req.content_html {
        item.content_html = html.clone();
    }
    if let Some(site) = &req.source_site_title {
        if !site.trim().is_empty() {
            item.source_site_title = Some(site.trim().to_string());
        }
    }
    if let Some(url) = &req.source_site_url {
        if !url.trim().is_empty() {
            item.source_site_url = Some(url.trim().to_string());
        }
    }
    if let Some(f) = &req.source_favicon_url {
        if !f.trim().is_empty() {
            item.source_favicon_url = Some(f.trim().to_string());
        }
    }
    if let Some(sid) = &req.source_sub_id {
        if !sid.trim().is_empty() {
            item.source_sub_id = Some(sid.trim().to_string());
        }
    }
    if let Some(iid) = &req.source_item_id {
        if !iid.trim().is_empty() {
            item.source_item_id = Some(iid.trim().to_string());
        }
    }
    if let Some(path) = &req.source_archive_path {
        if !path.trim().is_empty() {
            item.source_archive_path = Some(path.trim().to_string());
        }
    }
    if let Some(slug) = &req.source_book_slug {
        if !slug.trim().is_empty() {
            item.source_book_slug = Some(slug.trim().to_string());
        }
    }
    if let Some(a) = &req.author {
        if !a.trim().is_empty() {
            item.author = Some(a.trim().to_string());
        }
    }
    if let Some(l) = &req.lang {
        if !l.trim().is_empty() {
            item.lang = Some(l.trim().to_string());
        }
    }
    if let Some(d) = &req.dir {
        if !d.trim().is_empty() {
            item.dir = Some(d.trim().to_string());
        }
    }
    if let Some(u) = &req.original_url {
        if !u.trim().is_empty() {
            item.original_url = Some(u.trim().to_string());
        }
    }
    if let Some(p) = &req.published_at {
        if !p.trim().is_empty() {
            item.published_at = Some(p.trim().to_string());
        }
    }

    if let Some((cache, cached_item)) = &feed_snapshot {
        item.title = cached_item.title.clone();
        item.summary = cached_item.summary.clone();
        item.content_html = cached_item.content_html.clone();
        item.source_site_title = Some(cache.title.clone());
        item.source_site_url = Some(cache.site_url.clone());
        item.source_favicon_url = cache.favicon_url.clone();
        item.author = if cache.author.trim().is_empty() {
            item.author.clone()
        } else {
            Some(cache.author.clone())
        };
        item.lang = Some(cache.lang.clone());
        item.dir = Some(cache.dir.clone());
        item.original_url = Some(cached_item.link.clone());
        item.published_at = Some(cached_item.published_at.clone());
        item.source_sub_id = Some(req.source_sub_id.clone().unwrap_or_default());
        item.source_item_id = Some(cached_item.id.clone());
        if item.kind != "quote" {
            item.kind = if cached_item.kind == "thread" { "thread".into() } else { "article".into() };
        }
        // Auto-import an existing private Feed note when the user hasn't supplied one.
        let notes = storage::load_feed_notes(workspace_dir, req.source_sub_id.as_deref().unwrap_or(""));
        let existing_note = notes.get(&cached_item.id).cloned().unwrap_or_default();
        let explicit_note = req.note.as_deref().map(str::trim).unwrap_or("");
        if !explicit_note.is_empty() {
            item.note = explicit_note.to_string();
        } else if existing.is_none() || item.note.trim().is_empty() {
            if !existing_note.trim().is_empty() {
                item.note = existing_note.trim().to_string();
            }
        }
        // Initial tags from the post if user did not specify any and this is a new save.
        if req.tags.is_none() && existing.is_none() {
            item.tags = normalize_tags(&cached_item.tags);
        }
    } else if let Some(note) = &req.note {
        item.note = note.trim().to_string();
    }

    if let Some(tags) = &req.tags {
        item.tags = normalize_tags(tags);
    } else if existing.is_none() && item.tags.is_empty() {
        item.tags = Vec::new();
    }

    // Memo / quote without Feed snapshot: synthesize safe offline HTML.
    if item.kind == "memo" || (item.kind == "quote" && item.content_html.trim().is_empty()) {
        if item.content_html.trim().is_empty() {
            let text = if item.kind == "quote" {
                item.quote_text
                    .clone()
                    .or_else(|| req.summary.clone())
                    .unwrap_or_default()
            } else {
                req.summary
                    .clone()
                    .or_else(|| req.content_html.clone())
                    .or_else(|| req.quote_text.clone())
                    .or_else(|| req.note.clone())
                    .unwrap_or_default()
            };
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                if item.kind == "quote" {
                    item.content_html = format!(
                        "<blockquote><p>{}</p></blockquote>",
                        html_escape(trimmed)
                    );
                } else {
                    let slug_map = HashMap::new();
                    item.content_html =
                        crate::renderer::render_markdown_for_studio(trimmed, "saved", &slug_map);
                }
                if item.summary.trim().is_empty() {
                    item.summary = trimmed.chars().take(280).collect();
                }
            }
        }
    }
    if item.title.trim().is_empty() {
        let source = if !item.summary.trim().is_empty() {
            item.summary.trim().to_string()
        } else if let Some(q) = &item.quote_text {
            q.trim().to_string()
        } else {
            item.note.trim().to_string()
        };
        let oneline = source.lines().next().unwrap_or("").trim();
        item.title = if oneline.is_empty() {
            "Saved note".to_string()
        } else {
            oneline.chars().take(80).collect()
        };
    }

    // Cache-immortal media copying + URL rewrite for Feed snapshots (or any local feed refs).
    if !item.content_html.trim().is_empty() {
        let (rewritten, copied) = copy_feed_media_to_saved(workspace_dir, &item.content_html)?;
        item.content_html = rewritten;
        let mut merged: Vec<String> = item.media_files.clone();
        for f in copied {
            if !merged.contains(&f) {
                merged.push(f);
            }
        }
        // Drop references that no longer exist on disk.
        merged.retain(|f| saved_media_dir(workspace_dir).join(f).is_file());
        item.media_files = merged;
    }

    Ok(item)
}

pub fn create_saved(workspace_dir: &Path, req: &SaveRequest) -> Result<SavedItem> {
    let quote = req
        .quote_text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let effective_key = effective_source_key(req, quote.is_some());
    let existing = effective_key.as_ref().and_then(|key| {
        load_items(workspace_dir)
            .into_iter()
            .find(|i| i.source_key.as_deref() == Some(key.as_str()))
    });
    let mut item = build_saved_item(workspace_dir, req, existing.as_ref())?;
    if let Some(key) = effective_key {
        item.source_key = Some(key);
    }
    save_item(workspace_dir, &item)?;
    let _ = gc_saved_media(workspace_dir);
    Ok(item)
}

pub fn toggle_saved(workspace_dir: &Path, req: &SaveRequest) -> Result<ToggleResult> {
    let quote = req
        .quote_text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let key = effective_source_key(req, quote.is_some()).ok_or_else(|| {
        StudioError::Publish("source_key or source identifiers are required".into())
    })?;
    if let Some(existing) = load_items(workspace_dir)
        .into_iter()
        .find(|i| i.source_key.as_deref() == Some(key.as_str()))
    {
        delete_saved(workspace_dir, &existing.id)?;
        return Ok(ToggleResult { saved: false, item: None });
    }
    let mut req2 = req.clone();
    req2.source_key = Some(key);
    let item = create_saved(workspace_dir, &req2)?;
    Ok(ToggleResult { saved: true, item: Some(item) })
}

pub fn patch_saved(
    workspace_dir: &Path,
    id: &str,
    req: &PatchSavedRequest,
) -> Result<SavedItem> {
    let mut item = load_item(workspace_dir, id)?;
    if let Some(title) = &req.title {
        if !title.trim().is_empty() {
            item.title = title.trim().to_string();
        }
    }
    if let Some(note) = &req.note {
        item.note = note.trim().to_string();
    }
    if let Some(tags) = &req.tags {
        item.tags = normalize_tags(tags);
    }
    if let Some(pinned) = req.pinned {
        item.pinned = pinned;
    }
    item.updated_at = now_rfc3339();
    save_item(workspace_dir, &item)?;
    Ok(item)
}

pub fn delete_saved(workspace_dir: &Path, id: &str) -> Result<SavedItem> {
    let item = load_item(workspace_dir, id)?;
    let path = item_path(workspace_dir, id)?;
    std::fs::remove_file(&path)?;
    let _ = gc_saved_media(workspace_dir);
    Ok(item)
}

pub fn saved_media_path(workspace_dir: &Path, filename: &str) -> Result<PathBuf> {
    let clean = sanitize_saved_media_filename(filename)?;
    Ok(saved_media_dir(workspace_dir).join(clean))
}

pub fn saved_storage_summary(workspace_dir: &Path) -> SavedStorageSummary {
    let mut bytes = 0u64;
    let mut item_count = 0usize;
    if let Ok(rd) = std::fs::read_dir(items_dir(workspace_dir)) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.extension().and_then(|s| s.to_str()) == Some("json") && p.is_file() {
                item_count += 1;
                bytes += std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    let mut media_count = 0usize;
    if let Ok(rd) = std::fs::read_dir(saved_media_dir(workspace_dir)) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_file() && p.extension().and_then(|s| s.to_str()) != Some("tmp") {
                media_count += 1;
                bytes += std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    SavedStorageSummary { item_count, media_count, bytes }
}

fn html_to_clean_markdown(html: &str) -> String {
    static STRIP: OnceLock<Vec<Regex>> = OnceLock::new();
    static REPL: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let strip = STRIP.get_or_init(|| {
        ["script", "style", "noscript", "svg"]
            .iter()
            .map(|t| Regex::new(&format!(r"(?is)<{t}\b[^>]*>.*?</{t}>")).unwrap())
            .collect()
    });
    let repl = REPL.get_or_init(|| {
        vec![
            (Regex::new(r"(?is)<\s*br\s*/?>").unwrap(), "\n"),
            (Regex::new(r"(?is)</(p|div|section|article|li|h[1-6]|blockquote|tr)>").unwrap(), "\n"),
            (Regex::new(r"(?is)<li\b[^>]*>").unwrap(), "- "),
            (Regex::new(r"(?is)<h[1-6]\b[^>]*>").unwrap(), "\n## "),
            (Regex::new(r"(?is)<blockquote\b[^>]*>").unwrap(), "\n> "),
        ]
    });
    let mut s = html.to_string();
    for re in strip {
        s = re.replace_all(&s, "").into_owned();
    }
    for (re, to) in repl {
        s = re.replace_all(&s, *to).into_owned();
    }
    let tag_re = Regex::new(r"(?is)<[^>]+>").unwrap();
    s = tag_re.replace_all(&s, "").into_owned();
    s = s
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    let joined = s
        .lines()
        .map(|l| l.trim_end())
        .collect::<Vec<_>>()
        .join("\n");
    let multi = Regex::new(r"\n{3,}").unwrap();
    multi.replace_all(joined.trim(), "\n\n").into_owned()
}

fn first_image_src(html: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r#"(?is)<img\b[^>]*\bsrc\s*=\s*["']([^"']+)["']"#).unwrap());
    re.captures(html).and_then(|c| c.get(1).map(|m| m.as_str().to_string()))
}

pub fn promote_saved(
    workspace_dir: &Path,
    id: &str,
    req: &PromoteRequest,
) -> Result<PromoteResult> {
    let item = load_item(workspace_dir, id)?;
    let book_slug = workspace::sanitize_slug(&req.book_slug)?;
    let entry_slug = workspace::sanitize_slug(&req.entry_slug)?;
    if !workspace_dir
        .join(&book_slug)
        .join("book.studio.json")
        .is_file()
    {
        return Err(StudioError::BookNotFound(book_slug));
    }
    let entry = workspace::load_entry(workspace_dir, &book_slug, &entry_slug)?;
    let book = workspace::load_book(workspace_dir, &book_slug)?;

    let mut copied_media_url: Option<String> = None;
    if let Some(src) = first_image_src(&item.content_html) {
        if let Some(saved_name) = src.strip_prefix("/api/saved/media/") {
            if let Ok(path) = saved_media_path(workspace_dir, saved_name) {
                if path.is_file() {
                    let bytes = std::fs::read(&path)?;
                    let media = workspace::save_media(workspace_dir, &book_slug, saved_name, &bytes)?;
                    copied_media_url = Some(media.relative_url);
                }
            }
        }
    }

    let include_full = req.include_full_text.unwrap_or(true);
    let mut md = String::new();
    md.push_str(&format!("## {}\n\n", item.title.trim()));
    if let Some(q) = &item.quote_text {
        for line in q.lines() {
            md.push_str(&format!("> {}\n", line.trim_end()));
        }
        md.push('\n');
    }
    if let Some(media_url) = &copied_media_url {
        md.push_str(&format!("![{}]({})\n\n", item.title.trim().replace(']', "\\]"), media_url));
    }
    if include_full {
        if !item.content_html.trim().is_empty() {
            let body = html_to_clean_markdown(&item.content_html);
            if !body.trim().is_empty() {
                md.push_str(body.trim());
                md.push_str("\n\n");
            }
        }
    } else if !item.summary.trim().is_empty() {
        md.push_str(item.summary.trim());
        md.push_str("\n\n");
    }
    if !item.note.trim().is_empty() {
        md.push_str(&format!("**📝 My note:** {}\n\n", item.note.trim()));
    }
    if !item.tags.is_empty() {
        md.push_str(&format!(
            "{}\n\n",
            item.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" ")
        ));
    }
    if let Some(orig) = item.original_url.as_deref().filter(|s| !s.trim().is_empty()) {
        let label = item
            .source_site_title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Source");
        md.push_str(&format!("🔗 Source: [{label}]({orig})\n"));
    } else if let Some(site) = item.source_site_url.as_deref().filter(|s| !s.trim().is_empty()) {
        md.push_str(&format!("🔗 Source: {site}\n"));
    }

    let saved_body = md.trim().to_string();
    let updated_entry = workspace::append_message_rich(
        workspace_dir,
        &book_slug,
        &entry_slug,
        "text".to_string(),
        saved_body,
        None,
        None,
        None,
        None,
        Vec::new(),
        None,
    )?;
    let message_id = updated_entry
        .messages
        .last()
        .map(|m| m.id.clone())
        .unwrap_or_default();
    Ok(PromoteResult {
        ok: true,
        book_slug,
        entry_slug,
        message_id,
        book_title: book.meta.title,
        entry_title: entry.title,
        media_url: copied_media_url,
    })
}

pub fn starred_notes(workspace_dir: &Path) -> Result<Vec<SavedStarredNote>> {
    let books = workspace::list_books(workspace_dir)?;
    let mut out = Vec::new();
    for meta in books {
        let Ok(book) = workspace::load_book(workspace_dir, &meta.slug) else {
            continue;
        };
        for entry in book.entries {
            for msg in entry.messages.iter().filter(|m| m.starred) {
                out.push(SavedStarredNote {
                    book_slug: meta.slug.clone(),
                    book_title: meta.title.clone(),
                    entry_slug: entry.slug.clone(),
                    entry_title: entry.title.clone(),
                    entry_icon: entry.icon.clone(),
                    folder: entry.folder.clone(),
                    message_id: msg.id.clone(),
                    kind: msg.kind.clone(),
                    body: msg.body.clone(),
                    media_url: msg.media_url.clone(),
                    created_at: msg.created_at.clone(),
                    updated_at: msg.updated_at.clone(),
                });
            }
        }
    }
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{create_book, load_entry, save_entry, EntryDoc};
    use tempfile::TempDir;

    fn seed_feed(ws: &Path) -> (String, String) {
        let sub_id = "sub-savedtest";
        let item_id = "post-saved1";
        std::fs::create_dir_all(ws.join(".oru-received/books")).unwrap();
        let reg = serde_json::json!({"subscriptions":[{
            "id": sub_id,
            "source": "https://site.example",
            "source_kind": "network",
            "title": "Example Site",
            "author": "Author",
            "oru_filename": format!("{sub_id}.oru"),
            "added_at": "2026-12-18T00:00:00Z",
            "site_kind": "oru",
            "site_url": "https://site.example",
            "language": "en",
            "dir": "ltr",
            "favicon_url": "https://site.example/favicon.png"
        }]});
        std::fs::write(
            ws.join(".oru-received/subscriptions.json"),
            serde_json::to_vec_pretty(&reg).unwrap(),
        )
        .unwrap();
        let cache = serde_json::json!({
            "title": "Example Site",
            "site_url": "https://site.example",
            "author": "Author",
            "description": "Site description",
            "lang": "en",
            "dir": "ltr",
            "favicon_url": "https://site.example/favicon.png",
            "fetched_at": "2026-12-18T00:00:00Z",
            "items": [{
                "id": item_id,
                "title": "Offline Article",
                "summary": "Short summary",
                "link": "https://site.example/posts/offline/",
                "published_at": "2026-12-18T00:00:00Z",
                "kind": "article",
                "tags": ["offline", "guide"],
                "content_html": "<p>Full body text</p><p><img src=\"/api/subscriptions/sub-savedtest/feed-media/pic.png\" alt=\"pic\"></p>",
                "has_full_content": true
            }],
            "omitted": [],
            "media": [{
                "filename": "pic.png",
                "path": "feed-media/pic.png",
                "object_url": "https://site.example/media/pic.png",
                "size_bytes": 4,
                "mime": "image/png",
                "category": "image",
                "sha256": null
            }]
        });
        let cache_path = storage::feed_cache_path(ws, sub_id);
        std::fs::create_dir_all(cache_path.parent().unwrap()).unwrap();
        std::fs::write(&cache_path, serde_json::to_vec_pretty(&cache).unwrap()).unwrap();
        let media_path = storage::feed_media_path(ws, sub_id, "pic.png");
        std::fs::create_dir_all(media_path.parent().unwrap()).unwrap();
        std::fs::write(&media_path, b"PNG1").unwrap();
        storage::set_feed_note(ws, sub_id, item_id, "My feed private note").unwrap();
        (sub_id.to_string(), item_id.to_string())
    }

    #[test]
    fn save_dedupe_toggle_and_filters_work() {
        let dir = TempDir::new().unwrap();
        let ws = dir.path();
        let (sub_id, item_id) = seed_feed(ws);
        let req = SaveRequest {
            kind: Some("article".into()),
            source_key: Some(format!("feed:{sub_id}:{item_id}")),
            source_sub_id: Some(sub_id.clone()),
            source_item_id: Some(item_id.clone()),
            ..Default::default()
        };
        let a = create_saved(ws, &req).unwrap();
        assert_eq!(a.kind, "article");
        assert_eq!(a.title, "Offline Article");
        assert_eq!(a.note, "My feed private note");
        assert_eq!(a.tags, vec!["offline".to_string(), "guide".to_string()]);
        assert!(a.content_html.contains("/api/saved/media/"));
        assert_eq!(a.media_files.len(), 1);
        let saved_media = saved_media_path(ws, &a.media_files[0]).unwrap();
        assert!(saved_media.is_file());
        assert_eq!(std::fs::read(&saved_media).unwrap(), b"PNG1");
        assert_eq!(load_items(ws).len(), 1);

        // Second normal save with same source_key updates instead of duplicating.
        let mut req2 = req.clone();
        req2.note = Some("Updated note".into());
        let b = create_saved(ws, &req2).unwrap();
        assert_eq!(a.id, b.id);
        assert_eq!(load_items(ws).len(), 1);
        assert_eq!(b.note, "Updated note");

        // Patch note/tags/pinned/title.
        let patched = patch_saved(
            ws,
            &a.id,
            &PatchSavedRequest {
                note: Some("Edited note".into()),
                tags: Some(vec!["#new".into(), "second".into(), "NEW".into()]),
                pinned: Some(true),
                title: Some("Renamed".into()),
            },
        )
        .unwrap();
        assert_eq!(patched.note, "Edited note");
        assert_eq!(patched.tags, vec!["new".to_string(), "second".to_string()]);
        assert!(patched.pinned);
        assert_eq!(patched.title, "Renamed");

        // Filtering by q/kind/tag/source.
        let list = list_saved_response(
            ws,
            &SavedListQuery {
                q: Some("edited".into()),
                kind: Some("article".into()),
                tag: Some("new".into()),
                source: Some(format!("sub:{sub_id}")),
            },
        );
        assert_eq!(list.total, 1);
        assert_eq!(list.tags, vec!["new".to_string(), "second".to_string()]);
        assert!(list.saved_keys.iter().any(|k| k == &format!("feed:{sub_id}:{item_id}")));

        // Toggle removes then re-saves with full snapshot + copied media again.
        let toggled_off = toggle_saved(ws, &req).unwrap();
        assert!(!toggled_off.saved);
        assert!(toggled_off.item.is_none());
        assert!(load_items(ws).is_empty());
        let toggled_on = toggle_saved(ws, &req).unwrap();
        assert!(toggled_on.saved);
        assert_eq!(toggled_on.item.as_ref().unwrap().title, "Offline Article");
    }

    #[test]
    fn saved_item_and_media_survive_cache_reset_cleanup_and_unsubscribe() {
        let dir = TempDir::new().unwrap();
        let ws = dir.path();
        let (sub_id, item_id) = seed_feed(ws);
        let req = SaveRequest {
            kind: Some("article".into()),
            source_sub_id: Some(sub_id.clone()),
            source_item_id: Some(item_id.clone()),
            ..Default::default()
        };
        let item = create_saved(ws, &req).unwrap();
        let media_name = item.media_files[0].clone();
        let saved_path = saved_media_path(ws, &media_name).unwrap();
        assert!(saved_path.is_file());
        // Rewritten HTML has no feed-cache URL left.
        assert!(!item.content_html.contains("/feed-media/"));
        assert!(item.content_html.contains(&format!("/api/saved/media/{media_name}")));

        // Reset/cleanup Feed media cache and remove the source subscription entirely.
        let rep = storage::reset_media_cache(ws, None).unwrap();
        assert!(rep.removed_files >= 1);
        let _ = storage::cleanup_storage(ws, chrono::Utc::now() + chrono::Duration::days(365));
        crate::subscriptions::remove_subscription(ws, &sub_id).unwrap();
        // Simulate wiping any remaining cache files for the removed subscription.
        let _ = std::fs::remove_dir_all(storage::feed_cache_dir(ws, &sub_id));
        assert!(storage::load_feed_cache(ws, &sub_id).is_none());

        let after = load_item(ws, &item.id).unwrap();
        assert_eq!(after.content_html, item.content_html);
        assert!(saved_path.is_file());
        assert_eq!(std::fs::read(&saved_path).unwrap(), b"PNG1");
        let overview = storage::storage_overview(ws);
        assert!(overview.saved.item_count >= 1);
        assert!(overview.saved.media_count >= 1);
        assert!(overview.saved.bytes >= 4);
    }

    #[test]
    fn delete_gc_only_removes_unreferenced_saved_media() {
        let dir = TempDir::new().unwrap();
        let ws = dir.path();
        let (sub_id, item_id) = seed_feed(ws);
        let base_req = SaveRequest {
            kind: Some("article".into()),
            source_sub_id: Some(sub_id.clone()),
            source_item_id: Some(item_id.clone()),
            ..Default::default()
        };
        let item1 = create_saved(ws, &base_req).unwrap();
        let mut quote_req = base_req.clone();
        quote_req.kind = Some("quote".into());
        quote_req.quote_text = Some("Full body".into());
        let item2 = create_saved(ws, &quote_req).unwrap();
        assert_ne!(item1.id, item2.id);
        assert_eq!(item1.media_files, item2.media_files);
        let media_name = item1.media_files[0].clone();
        let media_path = saved_media_path(ws, &media_name).unwrap();
        assert!(media_path.is_file());

        delete_saved(ws, &item1.id).unwrap();
        assert!(media_path.is_file(), "shared media must remain while referenced");
        delete_saved(ws, &item2.id).unwrap();
        assert!(!media_path.exists(), "unreferenced media must be garbage collected");
    }

    #[test]
    fn promote_copies_to_topic_and_starred_notes_and_sync_manifest() {
        let dir = TempDir::new().unwrap();
        let ws = dir.path();
        let (sub_id, item_id) = seed_feed(ws);
        let req = SaveRequest {
            kind: Some("article".into()),
            source_sub_id: Some(sub_id.clone()),
            source_item_id: Some(item_id.clone()),
            ..Default::default()
        };
        let item = create_saved(ws, &req).unwrap();
        let patched = patch_saved(
            ws,
            &item.id,
            &PatchSavedRequest {
                note: Some("Promoted note".into()),
                ..Default::default()
            },
        )
        .unwrap();

        let book = create_book(ws, "Personal", Some("personal"), Some("Author"), Some("en")).unwrap();
        let book_slug = book.meta.slug.clone();
        let entry_slug = "inbox".to_string();
        save_entry(
            ws,
            &book_slug,
            &EntryDoc {
                slug: entry_slug.clone(),
                title: "Inbox".into(),
                locale: "en".into(),
                pinned: false,
                icon: "📥".into(),
                folder: None,
                parent_slug: None,
                color: None,
                archived: false,
                order: None,
                tags: vec![],
                messages: vec![],
                created_at: String::new(),
                updated_at: String::new(),
            },
        )
        .unwrap();
        let res = promote_saved(
            ws,
            &patched.id,
            &PromoteRequest {
                book_slug: book_slug.clone(),
                entry_slug: entry_slug.clone(),
                include_full_text: Some(true),
            },
        )
        .unwrap();
        assert!(res.ok);
        assert!(res.media_url.is_some());
        let entry = load_entry(ws, &book_slug, &entry_slug).unwrap();
        let msg = entry.messages.iter().find(|m| m.id == res.message_id).unwrap();
        assert!(msg.body.contains("Offline Article"));
        assert!(msg.body.contains("Promoted note"));
        assert!(msg.body.contains("Full body text"));
        assert!(msg.body.contains("https://site.example/posts/offline/"));
        let copied_media = ws
            .join(&book_slug)
            .join("public/media")
            .join(item.media_files[0].clone());
        assert!(copied_media.is_file(), "first saved image copied into book public/media");

        // Starring a note exposes it through starred_notes.
        let starred_doc = crate::workspace::toggle_message_star(ws, &book_slug, &entry_slug, &res.message_id).unwrap();
        assert!(starred_doc.messages.iter().any(|m| m.starred && m.id == res.message_id));
        let starred = starred_notes(ws).unwrap();
        assert!(starred.iter().any(|n| n.book_slug == book_slug && n.entry_slug == entry_slug && n.message_id == res.message_id));

        // Device Sync manifest includes .oru-saved/items/*.json (and media), but not .oru-received.
        let manifest = crate::sync::build_manifest(ws).unwrap();
        let paths: Vec<&str> = manifest.files.iter().map(|f| f.path.as_str()).collect();
        assert!(paths.iter().any(|p| p.starts_with(".oru-saved/items/") && p.ends_with(".json")));
        assert!(paths.iter().any(|p| p.starts_with(".oru-saved/media/")));
        assert!(!paths.iter().any(|p| p.starts_with(".oru-received/")));
    }
}
