//! In-memory workspace index cache, pre-rendered HTML cache, zero-buffer async file range
//! streaming, and lazy on-demand thumbnail/video-poster caching.

use crate::renderer::render_markdown_for_studio;
use crate::workspace::{
    compute_backlinks_from_entries, list_media, load_book, now_rfc3339, search_book, BacklinkRef,
    EntryDoc, EntryMessage, MediaItem, MessageAttachment, SearchHit, StudioBookDetail,
    StudioBookMeta, StudioError,
};
use bytes::Bytes;
use futures_core::Stream;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncSeekExt, ReadBuf};
use tokio::sync::{RwLock, Semaphore};

const STREAM_CHUNK_SIZE: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct TopicSummary {
    pub slug: String,
    pub title: String,
    pub locale: String,
    pub pinned: bool,
    pub icon: String,
    pub folder: Option<String>,
    pub parent_slug: Option<String>,
    pub color: Option<String>,
    pub archived: bool,
    pub order: Option<i64>,
    pub tags: Vec<String>,
    pub message_count: usize,
    pub upcoming_count: usize,
    pub last_preview: String,
    pub last_kind: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct BookSummary {
    pub meta: StudioBookMeta,
    pub has_built_oru: bool,
    pub has_astro_source: bool,
    pub editable: bool,
    pub media_count: usize,
    pub upcoming_total: usize,
    pub entries: Vec<TopicSummary>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RenderedMessage {
    pub id: String,
    pub kind: String,
    pub body: String,
    pub body_html: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_name: Option<String>,
    pub pinned: bool,
    pub starred: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<MessageAttachment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheduled_for: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PinnedMessagePreview {
    pub id: String,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EntryMessagesPage {
    pub entry: TopicSummary,
    pub total_count: usize,
    pub has_more_before: bool,
    pub upcoming_count: usize,
    pub pinned_messages: Vec<PinnedMessagePreview>,
    pub reply_previews: HashMap<String, String>,
    pub messages: Vec<RenderedMessage>,
}

#[derive(Debug, Clone, Serialize)]
pub struct JournalMessageItem {
    pub entry_slug: String,
    pub entry_title: String,
    pub entry_icon: String,
    pub id: String,
    pub kind: String,
    pub snippet: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_name: Option<String>,
    pub created_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheduled_for: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaPage {
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub items: Vec<MediaItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BookDiskStamp {
    meta_mtime: SystemTime,
    entries_mtime: SystemTime,
    media_mtime: SystemTime,
    oru_exists: bool,
    oru_mtime: SystemTime,
}

fn dir_mtime(path: &Path) -> SystemTime {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(UNIX_EPOCH)
}

fn stamp_book(workspace_dir: &Path, slug: &str) -> BookDiskStamp {
    let book_dir = workspace_dir.join(slug);
    let oru_path = book_dir.join("out").join(format!("{slug}.oru"));
    let oru_exists = oru_path.is_file();
    BookDiskStamp {
        meta_mtime: dir_mtime(&book_dir.join("book.studio.json")),
        entries_mtime: dir_mtime(&book_dir.join("src/content/entries")),
        media_mtime: dir_mtime(&book_dir.join("public/media")),
        oru_exists,
        oru_mtime: if oru_exists {
            dir_mtime(&oru_path)
        } else {
            UNIX_EPOCH
        },
    }
}

struct CachedBook {
    stamp: BookDiskStamp,
    path: PathBuf,
    meta: StudioBookMeta,
    entries: Vec<EntryDoc>,
    slug_map: HashMap<String, (String, String)>,
    backlinks: BTreeMap<String, Vec<BacklinkRef>>,
    media: Vec<MediaItem>,
    html_cache: HashMap<(String, u64), String>,
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn build_slug_map(entries: &[EntryDoc]) -> HashMap<String, (String, String)> {
    entries
        .iter()
        .map(|e| (e.slug.clone(), (e.locale.clone(), e.title.clone())))
        .collect()
}

impl CachedBook {
    fn from_disk(workspace_dir: &Path, slug: &str) -> Result<Self, StudioError> {
        let stamp = stamp_book(workspace_dir, slug);
        let detail = load_book(workspace_dir, slug)?;
        let slug_map = build_slug_map(&detail.entries);
        let backlinks = compute_backlinks_from_entries(&detail.entries);
        Ok(Self {
            stamp,
            path: detail.path,
            meta: detail.meta,
            entries: detail.entries,
            slug_map,
            backlinks,
            media: detail.media,
            html_cache: HashMap::new(),
        })
    }

    fn sort_entries(&mut self) {
        self.entries.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
                .then_with(|| a.slug.cmp(&b.slug))
        });
    }

    fn render_msg(&mut self, book_slug: &str, msg: &EntryMessage) -> RenderedMessage {
        let key = (msg.id.clone(), fnv1a_64(msg.body.as_bytes()));
        let body_html = if let Some(cached) = self.html_cache.get(&key) {
            cached.clone()
        } else {
            let html = if msg.body.trim().is_empty() {
                String::new()
            } else {
                render_markdown_for_studio(&msg.body, book_slug, &self.slug_map)
            };
            self.html_cache.insert(key, html.clone());
            html
        };
        RenderedMessage {
            id: msg.id.clone(),
            kind: msg.kind.clone(),
            body: msg.body.clone(),
            body_html,
            media_url: msg.media_url.clone(),
            media_name: msg.media_name.clone(),
            pinned: msg.pinned,
            starred: msg.starred,
            reply_to: msg.reply_to.clone(),
            audio_duration_ms: msg.audio_duration_ms,
            attachments: msg.attachments.clone(),
            scheduled_for: msg.scheduled_for.clone(),
            created_at: msg.created_at.clone(),
            updated_at: msg.updated_at.clone(),
        }
    }

    fn summarize_entry(entry: &EntryDoc, now_iso: &str) -> TopicSummary {
        let upcoming_count = entry
            .messages
            .iter()
            .filter(|m| m.is_upcoming(now_iso))
            .count();
        let last = entry.messages.last();
        let last_preview = match last {
            Some(m) if m.kind == "voice" => {
                if m.body.trim().is_empty() {
                    "🎙️ Voice".to_string()
                } else {
                    format!("🎙️ Voice: {}", truncate_chars(&m.body, 72))
                }
            }
            Some(m) if m.media_name.is_some() => {
                let name = m.media_name.as_deref().unwrap_or("");
                if m.body.trim().is_empty() {
                    format!("📎 {name}")
                } else {
                    format!("📎 {name} · {}", truncate_chars(&m.body, 56))
                }
            }
            Some(m) if !m.body.trim().is_empty() => truncate_chars(&m.body, 76),
            Some(_) => "Empty note".to_string(),
            None => "No notes yet".to_string(),
        };
        TopicSummary {
            slug: entry.slug.clone(),
            title: entry.title.clone(),
            locale: entry.locale.clone(),
            pinned: entry.pinned,
            icon: entry.icon.clone(),
            folder: entry.folder.clone(),
            parent_slug: entry.parent_slug.clone(),
            color: entry.color.clone(),
            archived: entry.archived,
            order: entry.order,
            tags: entry.tags.clone(),
            message_count: entry.messages.len(),
            upcoming_count,
            last_preview,
            last_kind: last.map(|m| m.kind.clone()),
            created_at: entry.created_at.clone(),
            updated_at: entry.updated_at.clone(),
        }
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let collapsed: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (idx, ch) in collapsed.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

#[derive(Default)]
pub struct WorkspaceCache {
    books: RwLock<HashMap<String, CachedBook>>,
}

impl WorkspaceCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn invalidate_book(&self, slug: &str) {
        self.books.write().await.remove(slug);
    }

    /// Updates a single entry in-memory after a write so the very next read hits cache in <1ms.
    pub async fn upsert_entry(&self, workspace_dir: &Path, slug: &str, doc: EntryDoc) {
        let stamp = stamp_book(workspace_dir, slug);
        let mut guard = self.books.write().await;
        if let Some(book) = guard.get_mut(slug) {
            if let Some(existing) = book.entries.iter_mut().find(|e| e.slug == doc.slug) {
                *existing = doc;
            } else {
                book.entries.push(doc);
            }
            book.sort_entries();
            let old_slug_map = std::mem::replace(&mut book.slug_map, build_slug_map(&book.entries));
            if old_slug_map != book.slug_map {
                // Topic title/slug changed — clear rendered HTML so [[wiki-links]] refresh.
                book.html_cache.clear();
            }
            book.backlinks = compute_backlinks_from_entries(&book.entries);
            book.stamp = stamp;
        }
    }

    pub async fn refresh_media(&self, workspace_dir: &Path, slug: &str) {
        let ws = workspace_dir.to_path_buf();
        let slug_owned = slug.to_string();
        if let Ok(Ok(items)) =
            tokio::task::spawn_blocking(move || list_media(&ws, &slug_owned)).await
        {
            let stamp = stamp_book(workspace_dir, slug);
            let mut guard = self.books.write().await;
            if let Some(book) = guard.get_mut(slug) {
                book.media = items;
                book.stamp = stamp;
            }
        }
    }

    async fn ensure_loaded(&self, workspace_dir: &Path, slug: &str) -> Result<(), StudioError> {
        let disk_stamp = stamp_book(workspace_dir, slug);
        {
            let guard = self.books.read().await;
            if let Some(book) = guard.get(slug) {
                if book.stamp == disk_stamp {
                    return Ok(());
                }
            }
        }
        let ws = workspace_dir.to_path_buf();
        let slug_owned = slug.to_string();
        let loaded =
            tokio::task::spawn_blocking(move || CachedBook::from_disk(&ws, &slug_owned))
                .await
                .map_err(|e| StudioError::Publish(format!("cache load task failed: {e}")))??;
        self.books
            .write()
            .await
            .insert(slug.to_string(), loaded);
        Ok(())
    }

    pub async fn book_summary(
        &self,
        workspace_dir: &Path,
        slug: &str,
    ) -> Result<BookSummary, StudioError> {
        self.ensure_loaded(workspace_dir, slug).await?;
        let now_iso = now_rfc3339();
        let guard = self.books.read().await;
        let book = guard
            .get(slug)
            .ok_or_else(|| StudioError::BookNotFound(slug.to_string()))?;
        let entries: Vec<TopicSummary> = book
            .entries
            .iter()
            .map(|e| CachedBook::summarize_entry(e, &now_iso))
            .collect();
        let upcoming_total = entries.iter().map(|e| e.upcoming_count).sum();
        let has_astro_source = crate::workspace::book_has_astro_source(&workspace_dir.join(slug));
        Ok(BookSummary {
            meta: book.meta.clone(),
            has_built_oru: book.stamp.oru_exists,
            has_astro_source,
            editable: has_astro_source,
            media_count: book.media.len(),
            upcoming_total,
            entries,
        })
    }

    pub async fn backlinks(
        &self,
        workspace_dir: &Path,
        slug: &str,
    ) -> Result<BTreeMap<String, Vec<BacklinkRef>>, StudioError> {
        self.ensure_loaded(workspace_dir, slug).await?;
        let guard = self.books.read().await;
        let book = guard
            .get(slug)
            .ok_or_else(|| StudioError::BookNotFound(slug.to_string()))?;
        Ok(book.backlinks.clone())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn entry_messages_page(
        &self,
        workspace_dir: &Path,
        slug: &str,
        entry_slug: &str,
        limit: usize,
        before: Option<&str>,
        around: Option<&str>,
        assets_only: bool,
    ) -> Result<EntryMessagesPage, StudioError> {
        self.ensure_loaded(workspace_dir, slug).await?;
        let now_iso = now_rfc3339();
        let mut guard = self.books.write().await;
        let book = guard
            .get_mut(slug)
            .ok_or_else(|| StudioError::BookNotFound(slug.to_string()))?;
        let entry = book
            .entries
            .iter()
            .find(|e| e.slug == entry_slug)
            .cloned()
            .ok_or_else(|| StudioError::EntryNotFound(entry_slug.to_string()))?;

        let summary = CachedBook::summarize_entry(&entry, &now_iso);
        let pinned_messages: Vec<PinnedMessagePreview> = entry
            .messages
            .iter()
            .filter(|m| m.pinned)
            .map(|m| PinnedMessagePreview {
                id: m.id.clone(),
                body: truncate_chars(&m.body, 110),
                media_name: m.media_name.clone(),
            })
            .collect();

        let source_msgs: Vec<&EntryMessage> = if assets_only {
            entry
                .messages
                .iter()
                .filter(|m| m.media_url.is_some() || !m.attachments.is_empty())
                .collect()
        } else {
            entry.messages.iter().collect()
        };

        let total_count = source_msgs.len();
        let effective_limit = limit.clamp(1, 500);

        let (start_idx, end_idx) = if let Some(target_id) = around {
            if let Some(pos) = source_msgs.iter().position(|m| m.id == target_id) {
                let start = pos.saturating_sub(effective_limit / 2);
                let end = (start + effective_limit).min(total_count);
                (start, end)
            } else {
                let start = total_count.saturating_sub(effective_limit);
                (start, total_count)
            }
        } else if let Some(before_id) = before {
            let end = source_msgs
                .iter()
                .position(|m| m.id == before_id)
                .unwrap_or(total_count);
            let start = end.saturating_sub(effective_limit);
            (start, end)
        } else {
            let start = total_count.saturating_sub(effective_limit);
            (start, total_count)
        };

        let slice = &source_msgs[start_idx..end_idx];

        // Collect reply target previews so quoted messages outside the current page still display text!
        let mut reply_previews = HashMap::new();
        for msg in slice {
            if let Some(ref rid) = msg.reply_to {
                if !reply_previews.contains_key(rid) {
                    if let Some(orig) = entry.messages.iter().find(|m| &m.id == rid) {
                        let text = if !orig.body.trim().is_empty() {
                            truncate_chars(&orig.body, 95)
                        } else if let Some(ref mn) = orig.media_name {
                            mn.clone()
                        } else {
                            "Quoted note".to_string()
                        };
                        reply_previews.insert(rid.clone(), text);
                    }
                }
            }
        }

        let mut rendered = Vec::with_capacity(slice.len());
        for msg in slice {
            rendered.push(book.render_msg(slug, msg));
        }

        Ok(EntryMessagesPage {
            entry: summary.clone(),
            total_count,
            has_more_before: start_idx > 0,
            upcoming_count: summary.upcoming_count,
            pinned_messages,
            reply_previews,
            messages: rendered,
        })
    }

    pub async fn journal_items(
        &self,
        workspace_dir: &Path,
        slug: &str,
    ) -> Result<Vec<JournalMessageItem>, StudioError> {
        self.ensure_loaded(workspace_dir, slug).await?;
        let guard = self.books.read().await;
        let book = guard
            .get(slug)
            .ok_or_else(|| StudioError::BookNotFound(slug.to_string()))?;
        let mut out = Vec::new();
        for entry in &book.entries {
            for msg in &entry.messages {
                out.push(JournalMessageItem {
                    entry_slug: entry.slug.clone(),
                    entry_title: entry.title.clone(),
                    entry_icon: entry.icon.clone(),
                    id: msg.id.clone(),
                    kind: msg.kind.clone(),
                    snippet: truncate_chars(&msg.body, 140),
                    media_name: msg.media_name.clone(),
                    created_at: msg.created_at.clone(),
                    scheduled_for: msg.scheduled_for.clone(),
                });
            }
        }
        Ok(out)
    }

    pub async fn media_page(
        &self,
        workspace_dir: &Path,
        slug: &str,
        kind: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Result<MediaPage, StudioError> {
        self.ensure_loaded(workspace_dir, slug).await?;
        let guard = self.books.read().await;
        let book = guard
            .get(slug)
            .ok_or_else(|| StudioError::BookNotFound(slug.to_string()))?;
        let filtered: Vec<&MediaItem> = book
            .media
            .iter()
            .filter(|m| match kind {
                None | Some("") | Some("all") => true,
                Some(k) => m.kind == k,
            })
            .collect();
        let total = filtered.len();
        let eff_limit = limit.clamp(1, 200);
        let items = filtered
            .into_iter()
            .skip(offset)
            .take(eff_limit)
            .cloned()
            .collect();
        Ok(MediaPage {
            total,
            offset,
            limit: eff_limit,
            items,
        })
    }

    pub async fn search(
        &self,
        workspace_dir: &Path,
        slug: &str,
        query: &str,
    ) -> Result<Vec<SearchHit>, StudioError> {
        self.ensure_loaded(workspace_dir, slug).await?;
        let guard = self.books.read().await;
        let book = guard
            .get(slug)
            .ok_or_else(|| StudioError::BookNotFound(slug.to_string()))?;
        let detail = StudioBookDetail {
            meta: book.meta.clone(),
            path: book.path.clone(),
            entries: book.entries.clone(),
            media: Vec::new(),
            has_built_oru: book.stamp.oru_exists,
        };
        Ok(search_book(&detail, query))
    }

    pub async fn render_preview_batch(
        &self,
        workspace_dir: &Path,
        slug: &str,
        single_body: Option<&str>,
        items: &[(String, String)],
    ) -> Result<(String, serde_json::Map<String, serde_json::Value>), StudioError> {
        self.ensure_loaded(workspace_dir, slug).await?;
        let guard = self.books.read().await;
        let book = guard
            .get(slug)
            .ok_or_else(|| StudioError::BookNotFound(slug.to_string()))?;
        let html = single_body
            .map(|b| render_markdown_for_studio(b, &book.meta.slug, &book.slug_map))
            .unwrap_or_default();
        let mut rendered_items = serde_json::Map::new();
        for (id, body) in items {
            let h = render_markdown_for_studio(body, &book.meta.slug, &book.slug_map);
            rendered_items.insert(id.clone(), serde_json::Value::String(h));
        }
        Ok((html, rendered_items))
    }
}

/// Zero-buffer async stream of a bounded byte slice from a `tokio::fs::File`.
/// Sends the first 64 KiB chunk immediately (<1ms TTFB) without buffering multi-megabyte chunks.
pub struct FileRangeStream {
    file: tokio::fs::File,
    remaining: u64,
    buf: Vec<u8>,
}

impl FileRangeStream {
    pub async fn open_slice(
        mut file: tokio::fs::File,
        start: u64,
        len: u64,
    ) -> std::io::Result<Self> {
        if start > 0 {
            file.seek(SeekFrom::Start(start)).await?;
        }
        Ok(Self {
            file,
            remaining: len,
            buf: vec![0u8; STREAM_CHUNK_SIZE],
        })
    }
}

impl Stream for FileRangeStream {
    type Item = std::io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.as_mut().get_mut();
        if this.remaining == 0 {
            return Poll::Ready(None);
        }
        let to_read = (this.remaining as usize).min(this.buf.len());
        let mut read_buf = ReadBuf::new(&mut this.buf[..to_read]);
        match Pin::new(&mut this.file).poll_read(cx, &mut read_buf) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(e)) => {
                this.remaining = 0;
                Poll::Ready(Some(Err(e)))
            }
            Poll::Ready(Ok(())) => {
                let n = read_buf.filled().len();
                if n == 0 {
                    this.remaining = 0;
                    Poll::Ready(None)
                } else {
                    this.remaining = this.remaining.saturating_sub(n as u64);
                    Poll::Ready(Some(Ok(Bytes::copy_from_slice(&this.buf[..n]))))
                }
            }
        }
    }
}

/// Lazily generates and caches a 480px JPEG thumbnail (for images) or first-frame poster (for videos)
/// under `<book_dir>/.oru-cache/thumbs/` using `ffmpeg` when available on the host.
pub async fn get_or_generate_thumb(
    book_dir: &Path,
    media_path: &Path,
    filename: &str,
    width: u32,
    is_video: bool,
    sem: &Arc<Semaphore>,
) -> Option<PathBuf> {
    let clamped_w = width.clamp(160, 960);
    let src_meta = tokio::fs::metadata(media_path).await.ok()?;
    let src_len = src_meta.len();
    let src_mtime = src_meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let mut hasher = Sha256::new();
    hasher.update(filename.as_bytes());
    hasher.update(src_len.to_le_bytes());
    hasher.update(src_mtime.to_le_bytes());
    hasher.update(clamped_w.to_le_bytes());
    let key = hex::encode(&hasher.finalize()[..12]);

    let thumb_dir = book_dir.join(".oru-cache").join("thumbs");
    let thumb_path = thumb_dir.join(format!("{key}.jpg"));
    if tokio::fs::metadata(&thumb_path).await.is_ok() {
        return Some(thumb_path);
    }

    let _permit = sem.acquire().await.ok()?;
    // Double-check after acquiring permit in case a concurrent request just created it.
    if tokio::fs::metadata(&thumb_path).await.is_ok() {
        return Some(thumb_path);
    }
    tokio::fs::create_dir_all(&thumb_dir).await.ok()?;

    let src_owned = media_path.to_path_buf();
    let out_owned = thumb_path.clone();
    let tmp_owned = thumb_dir.join(format!("{key}.tmp.jpg"));

    let ok = tokio::task::spawn_blocking(move || {
        let vf = format!("scale='min({clamped_w},iw)':-2");
        let run_ffmpeg = |seek: Option<&str>| -> bool {
            let mut cmd = std::process::Command::new("ffmpeg");
            cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
            if let Some(ss) = seek {
                cmd.args(["-ss", ss]);
            }
            cmd.arg("-i")
                .arg(&src_owned)
                .args(["-frames:v", "1", "-vf", &vf, "-q:v", "5"])
                .arg(&tmp_owned);
            cmd.status().map(|s| s.success()).unwrap_or(false)
                && std::fs::metadata(&tmp_owned)
                    .map(|m| m.len() > 0)
                    .unwrap_or(false)
        };
        let generated = if is_video {
            run_ffmpeg(Some("00:00:00.5")) || run_ffmpeg(Some("00:00:00"))
        } else {
            run_ffmpeg(None)
        };
        if generated {
            std::fs::rename(&tmp_owned, &out_owned).is_ok()
        } else {
            let _ = std::fs::remove_file(&tmp_owned);
            false
        }
    })
    .await
    .unwrap_or(false);

    if ok {
        Some(thumb_path)
    } else {
        None
    }
}
