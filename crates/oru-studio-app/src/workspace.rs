//! Managed multi-book workspace (`~/OruBooks/`), Messenger-style Entry/Message notebooks,
//! Local Media Vault (`public/media/`), and clean AI-ready Markdown export.

use chrono::{DateTime, SecondsFormat, Utc};
use oru_format::{
    validate_archive_path, Author, FeedRecommendation, LocaleEntry, Permissions, ReadingMode,
    SubscriptionHint, TocEntry,
};
use oru_maker_core::ManifestOverride;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

#[derive(Debug, Error)]
pub enum StudioError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("packaging error: {0}")]
    Maker(#[from] oru_maker_core::MakerError),

    #[error("format error: {0}")]
    Format(#[from] oru_format::FormatError),

    #[error("publish/sync error: {0}")]
    Publish(String),

    #[error("invalid identifier or filename: {0}")]
    InvalidName(String),

    #[error("invalid timestamp: {0}")]
    InvalidTimestamp(String),

    #[error("book not found: {0}")]
    BookNotFound(String),

    #[error("entry not found: {0}")]
    EntryNotFound(String),
}

pub type Result<T> = std::result::Result<T, StudioError>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishConfig {
    /// Public HTTPS base URL where `<slug>.oru`, `oru-sync.json`, `objects/`, and `oru-feed.json` are served.
    #[serde(default)]
    pub public_base_url: String,
    /// Sync backend: `"none"` | `"rclone"` | `"local_folder"`.
    #[serde(default = "default_transport")]
    pub transport: String,
    /// rclone destination remote (e.g. `dropbox:OruBooks/notebook`, `gdrive:OruBooks/notebook`, `r2:bucket/notebook`).
    #[serde(default)]
    pub rclone_remote: String,
    /// Local directory target (e.g. Dropbox folder, Google Drive folder, Syncthing, Nextcloud, GitHub Pages docs/).
    #[serde(default)]
    pub local_target_dir: String,
    /// Automatically increment the patch version (`0.1.0` -> `0.1.1`) on each publish.
    #[serde(default = "default_true")]
    pub auto_bump_edition: bool,
    /// Export content-addressed delta sync tree (`oru-sync.json` + `objects/<ab>/<sha256>`) so
    /// authors only upload changed blobs and Oru Viewer only downloads changed & filtered assets.
    #[serde(default = "default_true")]
    pub delta_sync: bool,
    /// Also upload the monolithic `<slug>.oru` alongside delta objects. Disable for huge books
    /// when you want purely incremental uploads to Dropbox / Google Drive / R2 / Syncthing.
    #[serde(default = "default_true")]
    pub upload_full_oru: bool,
    /// Expose compiled read-only release artifacts (`oru-feed.json`, `oru-sync.json`, `objects/`,
    /// `<slug>.oru`) over the LAN release link without ever exposing raw Astro/Studio source files.
    #[serde(default = "default_true")]
    pub lan_readonly_share: bool,
}

impl Default for PublishConfig {
    fn default() -> Self {
        Self {
            public_base_url: String::new(),
            transport: default_transport(),
            rclone_remote: String::new(),
            local_target_dir: String::new(),
            auto_bump_edition: true,
            delta_sync: true,
            upload_full_oru: true,
            lan_readonly_share: true,
        }
    }
}

fn default_transport() -> String {
    "none".to_string()
}

fn default_true() -> bool {
    true
}

impl PublishConfig {
    pub fn feed_url(&self) -> Option<String> {
        let base = self.public_base_url.trim().trim_end_matches('/');
        if base.starts_with("https://") || base.starts_with("http://") {
            Some(format!("{base}/oru-feed.json"))
        } else {
            None
        }
    }

    pub fn sync_manifest_url(&self) -> Option<String> {
        let base = self.public_base_url.trim().trim_end_matches('/');
        if base.starts_with("https://") || base.starts_with("http://") {
            Some(format!("{base}/oru-sync.json"))
        } else {
            None
        }
    }

    pub fn oru_download_url(&self, book_slug: &str) -> Option<String> {
        let base = self.public_base_url.trim().trim_end_matches('/');
        if base.starts_with("https://") || base.starts_with("http://") {
            Some(format!("{base}/{book_slug}.oru"))
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioBookMeta {
    pub slug: String,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub description: String,
    pub author: String,
    pub edition: String,
    pub default_locale: String,
    pub accent_color: String,
    pub reading_mode: ReadingMode,
    #[serde(default)]
    pub allowed_origins: Vec<String>,
    #[serde(default = "default_folders")]
    pub folders: Vec<String>,
    #[serde(default)]
    pub publish: PublishConfig,
    /// Optional author-declared discovery tags (emitted into `oru-feed.json`).
    #[serde(default)]
    pub tags: Vec<String>,
    /// Optional author Blogroll / Webring recommendations (emitted into `oru-feed.json`).
    #[serde(default)]
    pub recommends: Vec<FeedRecommendation>,
    pub updated_at: String,
}

fn default_folders() -> Vec<String> {
    vec![
        "Journal".to_string(),
        "Projects".to_string(),
        "Ideas".to_string(),
    ]
}

/// Additional attachment attached to an entry message (supports multi-file posts while keeping
/// `media_url` / `media_name` 100% backwards-compatible).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageAttachment {
    pub kind: String,
    pub media_url: String,
    pub media_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
}

/// One message / rich block inside a Messenger-style Topic timeline.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntryMessage {
    pub id: String,
    /// `"text"` | `"voice"` | `"image"` | `"video"` | `"file"` | `"component"`
    #[serde(default = "default_msg_kind")]
    pub kind: String,
    /// Markdown / MDX publishing content (or caption for voice/image/video/file).
    pub body: String,
    /// Optional relative media path inside `public/media/` (e.g. `media/voice-20261208.opus`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_name: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub starred: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<MessageAttachment>,
    pub created_at: String,
    pub updated_at: String,
    /// RFC 3339 UTC moment this note is queued to go live. `None` for ordinary
    /// notes and for notes already living in the past (backdated or delivered).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled_for: Option<String>,
}

impl EntryMessage {
    /// Where this note belongs on the timeline: its schedule while it is still
    /// queued, otherwise the moment it was actually written.
    pub fn effective_at(&self) -> &str {
        self.scheduled_for.as_deref().unwrap_or(&self.created_at)
    }

    /// `true` while the note is still waiting for its scheduled time to arrive.
    /// Both sides are normalised UTC RFC 3339 (`…Z`), so a plain lexicographic
    /// comparison is also a chronological one.
    pub fn is_upcoming(&self, now_iso: &str) -> bool {
        self.scheduled_for
            .as_deref()
            .is_some_and(|ts| ts > now_iso)
    }
}

fn default_msg_kind() -> String {
    "text".to_string()
}

/// A Messenger-like Topic / Personal Diary Thread containing chronological rich messages & voice/media notes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntryDoc {
    pub slug: String,
    pub title: String,
    pub locale: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default = "default_icon")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<i64>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub messages: Vec<EntryMessage>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct EntryMetaPatch {
    pub title: Option<String>,
    pub icon: Option<String>,
    pub locale: Option<String>,
    pub folder: Option<Option<String>>,
    pub parent_slug: Option<Option<String>>,
    pub color: Option<Option<String>>,
    pub archived: Option<bool>,
    pub pinned: Option<bool>,
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BacklinkRef {
    pub source_slug: String,
    pub source_title: String,
    pub source_icon: String,
    pub message_id: String,
    pub snippet: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub kind: String, // "topic" | "message"
    pub entry_slug: String,
    pub entry_title: String,
    pub entry_icon: String,
    pub folder: Option<String>,
    pub message_id: Option<String>,
    pub snippet: String,
    pub updated_at: String,
}

fn default_icon() -> String {
    "📓".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaItem {
    pub filename: String,
    pub relative_url: String,
    pub size_bytes: u64,
    pub mime_type: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioBookDetail {
    pub meta: StudioBookMeta,
    pub path: PathBuf,
    pub entries: Vec<EntryDoc>,
    pub media: Vec<MediaItem>,
    pub has_built_oru: bool,
}

pub fn sanitize_slug(raw: &str) -> Result<String> {
    let slug: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string();

    if slug.is_empty() || slug.len() > 80 || slug == "." || slug == ".." {
        return Err(StudioError::InvalidName(raw.to_string()));
    }
    Ok(slug)
}

pub fn sanitize_media_filename(raw: &str) -> Result<String> {
    let base = Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| StudioError::InvalidName(raw.to_string()))?;

    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();

    if cleaned.is_empty()
        || cleaned.starts_with('.')
        || cleaned.contains("..")
        || cleaned.len() > 140
    {
        return Err(StudioError::InvalidName(raw.to_string()));
    }
    Ok(cleaned)
}

pub fn bump_patch_edition(edition: &str) -> String {
    let parts: Vec<&str> = edition.trim().split('.').collect();
    if parts.len() == 3 {
        if let Ok(patch) = parts[2].parse::<u64>() {
            return format!("{}.{}.{}", parts[0], parts[1], patch + 1);
        }
    }
    format!("{}.1", edition.trim())
}

pub fn list_books(workspace_dir: &Path) -> Result<Vec<StudioBookMeta>> {
    std::fs::create_dir_all(workspace_dir)?;
    let mut books = Vec::new();
    for entry in std::fs::read_dir(workspace_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let meta_path = entry.path().join("book.studio.json");
        if meta_path.is_file() {
            if let Ok(raw) = std::fs::read_to_string(&meta_path) {
                if let Ok(meta) = serde_json::from_str::<StudioBookMeta>(&raw) {
                    books.push(meta);
                }
            }
        }
    }
    books.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(books)
}

/// Scaffolds a new personal notebook / interactive `.oru` book inside `workspace_dir` as a
/// pure, Astro-free Oru Native Source folder (compiles natively in Rust on Android & Desktop
/// with zero Node.js, npm, or external build tools).
pub fn create_book(
    workspace_dir: &Path,
    title: &str,
    slug_hint: Option<&str>,
    author: Option<&str>,
    default_locale: Option<&str>,
) -> Result<StudioBookDetail> {
    let raw_slug = slug_hint
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(title);
    let slug = sanitize_slug(raw_slug).unwrap_or_else(|_| format!("book-{}", Utc::now().timestamp()));

    let book_dir = workspace_dir.join(&slug);
    if book_dir.exists() {
        return Err(StudioError::InvalidName(format!(
            "book '{slug}' already exists in workspace"
        )));
    }

    std::fs::create_dir_all(book_dir.join("src/content/entries"))?;
    std::fs::create_dir_all(book_dir.join("public/media"))?;
    std::fs::create_dir_all(book_dir.join("out"))?;

    let now = now_rfc3339();
    let default_locale = default_locale
        .filter(|l| matches!(*l, "fa" | "en" | "ar"))
        .unwrap_or("en")
        .to_string();

    let meta = StudioBookMeta {
        slug: slug.clone(),
        id: format!("org.oru.studio.{slug}"),
        title: if title.trim().is_empty() {
            slug.clone()
        } else {
            title.trim().to_string()
        },
        subtitle: "Personal Interactive Wiki & Messenger Notebook".to_string(),
        description: "Authored progressively in Oru Studio and packaged into an offline .oru archive.".to_string(),
        author: author.unwrap_or("Author").trim().to_string(),
        edition: "0.1.0".to_string(),
        default_locale,
        accent_color: "#4f46e5".to_string(),
        reading_mode: ReadingMode::Continuous,
        allowed_origins: Vec::new(),
        folders: default_folders(),
        publish: PublishConfig::default(),
        tags: Vec::new(),
        recommends: Vec::new(),
        updated_at: now.clone(),
    };

    std::fs::write(
        book_dir.join("cover.svg"),
        default_cover_svg(&meta.title, &meta.accent_color),
    )?;

    save_book_meta(workspace_dir, &meta)?;

    // Starter pinned Persian entry (Messenger-style blocks + Rich publishing components!)
    save_entry(
        workspace_dir,
        &slug,
        &EntryDoc {
            slug: "journal-start".to_string(),
            title: "دفترچه شروع و راهنما".to_string(),
            locale: "fa".to_string(),
            pinned: true,
            icon: "📌".to_string(),
            folder: Some("Journal".to_string()),
            parent_slug: None,
            color: Some("#6366f1".to_string()),
            archived: false,
            order: Some(0),
            tags: vec!["شروع".into(), "راهنما".into()],
            messages: vec![
                EntryMessage {
                    id: "m-welcome-1".into(),
                    kind: "text".into(),
                    body: "به **Oru Studio** خوش آمدید! هر مدخل اینجا مثل یک مکالمه یا پروژه در پیام‌رسان است؛ با این تفاوت که به‌جای متن ساده، می‌توانید **ویس با کپشن**، **باکس‌های نکته**، **نقل‌قول**، **کوییز**، **اسپویلر** و **لینک ویکی داخلی** (`[[english-notes|یادداشت انگلیسی]]`) ثبت کنید.".into(),
                    media_url: None,
                    media_name: None,
                    pinned: true,
                    starred: false,
                    reply_to: None,
                    audio_duration_ms: None,
                    attachments: Vec::new(),
                    created_at: now.clone(),
                    updated_at: now.clone(),
                    scheduled_for: None,
                },
                EntryMessage {
                    id: "m-welcome-2".into(),
                    kind: "component".into(),
                    body: ":::callout tip | ضبط مستقیم ویس و کپشن\nروی دکمه میکروفون در نوار پایین کلیک کنید، ویس بگیرید، کپشن بنویسید و بفرستید؛ فایل صوتی خودکار در `public/media/` ذخیره و درون فایل `.oru` بسته‌بندی می‌شود.\n:::".into(),
                    media_url: None,
                    media_name: None,
                    pinned: false,
                    starred: true,
                    reply_to: None,
                    audio_duration_ms: None,
                    attachments: Vec::new(),
                    created_at: now.clone(),
                    updated_at: now.clone(),
                    scheduled_for: None,
                },
                EntryMessage {
                    id: "m-welcome-3".into(),
                    kind: "component".into(),
                    body: ":::quiz q-intro | چطور این دفترچه را در گوشی خود سینک و مطالعه کنیم؟ | 1\n- فایل را هر بار دستی با کابل کپی کنیم | این روش وقت‌گیر است.\n- لینک سابسکرایب تعریف کرده و با یک کلیک rclone/خروجی بگیریم | دقیقاً! در Oru Viewer با یک کلیک Update Subscription فایل .oru شما امن و خودکار آپدیت می‌شود.\n:::".into(),
                    media_url: None,
                    media_name: None,
                    pinned: false,
                    starred: false,
                    reply_to: None,
                    audio_duration_ms: None,
                    attachments: Vec::new(),
                    created_at: now.clone(),
                    updated_at: now.clone(),
                    scheduled_for: None,
                },
            ],
            created_at: now.clone(),
            updated_at: now.clone(),
        },
    )?;

    // Starter English entry
    save_entry(
        workspace_dir,
        &slug,
        &EntryDoc {
            slug: "english-notes".to_string(),
            title: "Project Notebook (English)".to_string(),
            locale: "en".to_string(),
            pinned: false,
            icon: "🧭".to_string(),
            folder: Some("Projects".to_string()),
            parent_slug: None,
            color: Some("#10b981".to_string()),
            archived: false,
            order: Some(1),
            tags: vec!["notes".into(), "wiki".into()],
            messages: vec![
                EntryMessage {
                    id: "m-en-1".into(),
                    kind: "text".into(),
                    body: "Capture voice memos with captions, images, callouts, quotes, tables, and quizzes in a chronological stream—just like a messenger, yet cleanly structured as a personal wiki and portable `.oru` book. Cross-link any topic with `[[journal-start|Welcome Guide]]`.".into(),
                    media_url: None,
                    media_name: None,
                    pinned: false,
                    starred: false,
                    reply_to: None,
                    audio_duration_ms: None,
                    attachments: Vec::new(),
                    created_at: now.clone(),
                    updated_at: now.clone(),
                    scheduled_for: None,
                },
                EntryMessage {
                    id: "m-en-2".into(),
                    kind: "component".into(),
                    body: ":::quote glow | Oru Studio Philosophy\nKeep your raw notebook private and hackable on your desktop; share or sync compiled `.oru` editions anywhere via a single subscription URL.\n:::".into(),
                    media_url: None,
                    media_name: None,
                    pinned: false,
                    starred: true,
                    reply_to: Some("m-en-1".into()),
                    audio_duration_ms: None,
                    attachments: Vec::new(),
                    created_at: now.clone(),
                    updated_at: now.clone(),
                    scheduled_for: None,
                },
            ],
            created_at: now.clone(),
            updated_at: now,
        },
    )?;

    load_book(workspace_dir, &slug)
}

pub fn load_book(workspace_dir: &Path, slug: &str) -> Result<StudioBookDetail> {
    let slug = sanitize_slug(slug)?;
    let book_dir = workspace_dir.join(&slug);
    let meta_path = book_dir.join("book.studio.json");
    if !meta_path.is_file() {
        return Err(StudioError::BookNotFound(slug));
    }
    let meta: StudioBookMeta = serde_json::from_str(&std::fs::read_to_string(&meta_path)?)?;

    let mut entries = Vec::new();
    let entries_dir = book_dir.join("src/content/entries");
    if entries_dir.is_dir() {
        for entry in std::fs::read_dir(&entries_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("json") {
                if let Ok(raw) = std::fs::read_to_string(&path) {
                    if let Ok(doc) = serde_json::from_str::<EntryDoc>(&raw) {
                        entries.push(doc);
                    }
                }
            }
        }
    }

    // Messenger-style sorting: Pinned first, then most recently updated!
    entries.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.slug.cmp(&b.slug))
    });

    let media = list_media(workspace_dir, &slug)?;
    let has_built_oru = book_dir.join("out").join(format!("{slug}.oru")).is_file();

    Ok(StudioBookDetail {
        meta,
        path: book_dir,
        entries,
        media,
        has_built_oru,
    })
}

/// Returns `true` when `book_dir` contains editable Oru Native Source files
/// (as opposed to a compiled, read-only `.oru` export). Works identically for
/// new Astro-free native books and legacy Astro-scaffolded books.
pub fn book_has_astro_source(book_dir: &Path) -> bool {
    book_dir.join("book.studio.json").is_file()
        || (book_dir.join("src").is_dir()
            && (book_dir.join("src").join("content").join("entries").is_dir()
                || book_dir.join("astro.config.mjs").is_file()))
}

pub fn save_book_meta(workspace_dir: &Path, meta: &StudioBookMeta) -> Result<()> {
    let slug = sanitize_slug(&meta.slug)?;
    let book_dir = workspace_dir.join(&slug);
    std::fs::create_dir_all(&book_dir)?;
    let mut updated = meta.clone();
    updated.updated_at = now_rfc3339();
    std::fs::write(
        book_dir.join("book.studio.json"),
        serde_json::to_vec_pretty(&updated)?,
    )?;
    sync_oru_manifest_override(workspace_dir, &slug)?;
    Ok(())
}

pub fn load_entry(workspace_dir: &Path, book_slug: &str, entry_slug: &str) -> Result<EntryDoc> {
    let book_slug = sanitize_slug(book_slug)?;
    let entry_slug = sanitize_slug(entry_slug)?;
    let path = workspace_dir
        .join(&book_slug)
        .join("src/content/entries")
        .join(format!("{entry_slug}.json"));
    if !path.is_file() {
        return Err(StudioError::EntryNotFound(entry_slug));
    }
    Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
}

/// Verifies that setting `entry_slug`'s parent to `candidate_parent` does not create a
/// self-reference or multi-hop ancestor cycle (`A -> B -> C -> A`).
fn validate_parent_slug(
    entries_dir: &Path,
    entry_slug: &str,
    candidate_parent: Option<&str>,
) -> Result<Option<String>> {
    let Some(raw) = candidate_parent.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let parent_slug = sanitize_slug(raw)?;
    if parent_slug == entry_slug {
        return Err(StudioError::InvalidName(
            "a topic cannot be its own parent".to_string(),
        ));
    }

    // Walk up the ancestor chain from `parent_slug` and reject any cycle back to `entry_slug`.
    let mut visited = std::collections::HashSet::new();
    visited.insert(entry_slug.to_string());
    let mut cur = Some(parent_slug.clone());
    while let Some(slug) = cur {
        if !visited.insert(slug.clone()) {
            return Err(StudioError::InvalidName(format!(
                "circular parent topic reference involving '{slug}'"
            )));
        }
        let path = entries_dir.join(format!("{slug}.json"));
        cur = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<EntryDoc>(&s).ok())
            .and_then(|e| e.parent_slug)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }
    Ok(Some(parent_slug))
}

pub fn save_entry(workspace_dir: &Path, book_slug: &str, entry: &EntryDoc) -> Result<EntryDoc> {
    let book_slug = sanitize_slug(book_slug)?;
    let entry_slug = sanitize_slug(&entry.slug)?;
    let entries_dir = workspace_dir.join(&book_slug).join("src/content/entries");
    std::fs::create_dir_all(&entries_dir)?;

    let now = now_rfc3339();
    let mut doc = entry.clone();
    doc.slug = entry_slug.clone();
    doc.parent_slug = validate_parent_slug(&entries_dir, &entry_slug, doc.parent_slug.as_deref())?;
    if doc.created_at.trim().is_empty() {
        doc.created_at = now.clone();
    }
    doc.updated_at = now;

    // Chronological engine: backdated notes slot into their historical position
    // and queued notes sit at the forward end, regardless of insertion order.
    //
    // `sort_by` is stable, so notes sharing a timestamp keep the order they were
    // written in. `id` is deliberately NOT the tie-break: seeded notes carry
    // ids like `m-en-1`, which compare *after* `m-1797…` and would shove the
    // welcome notes in front of a note written a moment later in the same
    // second — the test suite catches exactly that.
    doc.messages.sort_by(|a, b| a.effective_at().cmp(b.effective_at()));

    // Persist structured JSON + clean AI-friendly Markdown file side-by-side!
    std::fs::write(
        entries_dir.join(format!("{entry_slug}.json")),
        serde_json::to_vec_pretty(&doc)?,
    )?;
    std::fs::write(
        entries_dir.join(format!("{entry_slug}.md")),
        entry_to_clean_markdown(&doc),
    )?;
    sync_oru_manifest_override(workspace_dir, &book_slug)?;
    Ok(doc)
}

pub fn delete_entry(workspace_dir: &Path, book_slug: &str, entry_slug: &str) -> Result<()> {
    let book_slug = sanitize_slug(book_slug)?;
    let entry_slug = sanitize_slug(entry_slug)?;
    let dir = workspace_dir.join(&book_slug).join("src/content/entries");

    // Promote direct child topics to the deleted topic's parent so children are never orphaned.
    let deleted_parent = std::fs::read_to_string(dir.join(format!("{entry_slug}.json")))
        .ok()
        .and_then(|s| serde_json::from_str::<EntryDoc>(&s).ok())
        .and_then(|e| e.parent_slug);

    if let Ok(rd) = std::fs::read_dir(&dir) {
        for item in rd.flatten() {
            let p = item.path();
            if p.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Ok(raw) = std::fs::read_to_string(&p) {
                if let Ok(mut child) = serde_json::from_str::<EntryDoc>(&raw) {
                    if child.slug != entry_slug && child.parent_slug.as_deref() == Some(entry_slug.as_str()) {
                        child.parent_slug = deleted_parent
                            .clone()
                            .filter(|gp| gp != &child.slug);
                        let _ = std::fs::write(&p, serde_json::to_vec_pretty(&child).unwrap_or_default());
                    }
                }
            }
        }
    }

    let _ = std::fs::remove_file(dir.join(format!("{entry_slug}.json")));
    let _ = std::fs::remove_file(dir.join(format!("{entry_slug}.md")));
    sync_oru_manifest_override(workspace_dir, &book_slug)?;
    Ok(())
}

pub fn toggle_entry_pin(workspace_dir: &Path, book_slug: &str, entry_slug: &str) -> Result<EntryDoc> {
    let mut entry = load_entry(workspace_dir, book_slug, entry_slug)?;
    entry.pinned = !entry.pinned;
    save_entry(workspace_dir, book_slug, &entry)
}

pub fn update_entry_meta(
    workspace_dir: &Path,
    book_slug: &str,
    entry_slug: &str,
    patch: EntryMetaPatch,
) -> Result<EntryDoc> {
    let mut entry = load_entry(workspace_dir, book_slug, entry_slug)?;
    if let Some(t) = patch.title.filter(|s| !s.trim().is_empty()) {
        entry.title = t.trim().to_string();
    }
    if let Some(i) = patch.icon.filter(|s| !s.trim().is_empty()) {
        entry.icon = i.trim().to_string();
    }
    if let Some(l) = patch.locale.filter(|s| !s.trim().is_empty()) {
        entry.locale = l.trim().to_string();
    }
    if let Some(f) = patch.folder {
        entry.folder = f.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    }
    if let Some(p) = patch.parent_slug {
        entry.parent_slug = p
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != &entry.slug);
    }
    if let Some(c) = patch.color {
        entry.color = c.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    }
    if let Some(a) = patch.archived {
        entry.archived = a;
    }
    if let Some(pin) = patch.pinned {
        entry.pinned = pin;
    }
    if let Some(tags) = patch.tags {
        entry.tags = tags
            .into_iter()
            .map(|t| t.trim().trim_start_matches('#').to_string())
            .filter(|t| !t.is_empty())
            .collect();
    }
    save_entry(workspace_dir, book_slug, &entry)
}

#[allow(clippy::too_many_arguments)]
pub fn append_message_rich(
    workspace_dir: &Path,
    book_slug: &str,
    entry_slug: &str,
    kind: String,
    body: String,
    media_url: Option<String>,
    media_name: Option<String>,
    reply_to: Option<String>,
    audio_duration_ms: Option<u64>,
    attachments: Vec<MessageAttachment>,
    custom_timestamp: Option<String>,
) -> Result<EntryDoc> {
    let mut entry = load_entry(workspace_dir, book_slug, entry_slug)?;
    let now = now_rfc3339();

    // No custom stamp -> ordinary "send now". A stamp in the past backdates the
    // note straight into history; a stamp in the future queues it as upcoming.
    let (created_at, scheduled_for) = match custom_timestamp {
        Some(raw) if !raw.trim().is_empty() => {
            let ts = normalize_rfc3339(&raw)?;
            if ts > now {
                (ts.clone(), Some(ts))
            } else {
                (ts, None)
            }
        }
        _ => (now.clone(), None),
    };

    let msg = EntryMessage {
        id: format!("m-{}", Utc::now().timestamp_nanos_opt().unwrap_or(0)),
        kind,
        body,
        media_url,
        media_name,
        pinned: false,
        starred: false,
        reply_to: reply_to.filter(|s| !s.trim().is_empty()),
        audio_duration_ms,
        attachments,
        created_at,
        updated_at: now,
        scheduled_for,
    };
    entry.messages.push(msg);
    save_entry(workspace_dir, book_slug, &entry)
}

#[allow(dead_code)]
pub fn append_message(
    workspace_dir: &Path,
    book_slug: &str,
    entry_slug: &str,
    kind: String,
    body: String,
    media_url: Option<String>,
    media_name: Option<String>,
) -> Result<EntryDoc> {
    append_message_rich(
        workspace_dir,
        book_slug,
        entry_slug,
        kind,
        body,
        media_url,
        media_name,
        None,
        None,
        Vec::new(),
        None,
    )
}

pub fn toggle_message_pin(
    workspace_dir: &Path,
    book_slug: &str,
    entry_slug: &str,
    msg_id: &str,
) -> Result<EntryDoc> {
    let mut entry = load_entry(workspace_dir, book_slug, entry_slug)?;
    let found = entry
        .messages
        .iter_mut()
        .find(|m| m.id == msg_id)
        .ok_or_else(|| StudioError::InvalidName(format!("message '{msg_id}' not found")))?;
    found.pinned = !found.pinned;
    found.updated_at = now_rfc3339();
    save_entry(workspace_dir, book_slug, &entry)
}

pub fn toggle_message_star(
    workspace_dir: &Path,
    book_slug: &str,
    entry_slug: &str,
    msg_id: &str,
) -> Result<EntryDoc> {
    let mut entry = load_entry(workspace_dir, book_slug, entry_slug)?;
    let found = entry
        .messages
        .iter_mut()
        .find(|m| m.id == msg_id)
        .ok_or_else(|| StudioError::InvalidName(format!("message '{msg_id}' not found")))?;
    found.starred = !found.starred;
    found.updated_at = now_rfc3339();
    save_entry(workspace_dir, book_slug, &entry)
}

pub fn move_message_to_entry(
    workspace_dir: &Path,
    book_slug: &str,
    from_slug: &str,
    msg_id: &str,
    to_slug: &str,
) -> Result<(EntryDoc, EntryDoc)> {
    if from_slug == to_slug {
        let doc = load_entry(workspace_dir, book_slug, from_slug)?;
        return Ok((doc.clone(), doc));
    }
    let mut from_entry = load_entry(workspace_dir, book_slug, from_slug)?;
    let pos = from_entry
        .messages
        .iter()
        .position(|m| m.id == msg_id)
        .ok_or_else(|| StudioError::InvalidName(format!("message '{msg_id}' not found")))?;
    let mut msg = from_entry.messages.remove(pos);
    msg.reply_to = None;
    msg.updated_at = now_rfc3339();

    let mut to_entry = load_entry(workspace_dir, book_slug, to_slug)?;
    to_entry.messages.push(msg);

    let saved_from = save_entry(workspace_dir, book_slug, &from_entry)?;
    let saved_to = save_entry(workspace_dir, book_slug, &to_entry)?;
    Ok((saved_from, saved_to))
}

/// Scans `[[target-slug|Optional Label]]` references across all topics to build a Zim/Obsidian
/// backlinks graph (`target_slug -> Vec<BacklinkRef>`).
pub fn compute_backlinks(book: &StudioBookDetail) -> BTreeMap<String, Vec<BacklinkRef>> {
    compute_backlinks_from_entries(&book.entries)
}

pub fn compute_backlinks_from_entries(entries: &[EntryDoc]) -> BTreeMap<String, Vec<BacklinkRef>> {
    let re = regex::Regex::new(r"\[\[([^\]|]+)(?:\|[^\]]+)?\]\]").unwrap();
    let mut map: BTreeMap<String, Vec<BacklinkRef>> = BTreeMap::new();
    for entry in entries {
        for msg in &entry.messages {
            let mut seen_targets = std::collections::BTreeSet::new();
            for cap in re.captures_iter(&msg.body) {
                let target = cap[1].trim().to_string();
                if target.is_empty() || target == entry.slug || !seen_targets.insert(target.clone())
                {
                    continue;
                }
                let snippet: String = msg
                    .body
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("")
                    .chars()
                    .take(140)
                    .collect();
                map.entry(target).or_default().push(BacklinkRef {
                    source_slug: entry.slug.clone(),
                    source_title: entry.title.clone(),
                    source_icon: entry.icon.clone(),
                    message_id: msg.id.clone(),
                    snippet,
                    created_at: msg.created_at.clone(),
                });
            }
        }
    }
    map
}

/// Fast case-insensitive search across topics, tags, message bodies, voice captions, and attachment names.
pub fn search_book(book: &StudioBookDetail, query: &str) -> Vec<SearchHit> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for entry in &book.entries {
        let title_match = entry.title.to_lowercase().contains(&q)
            || entry.tags.iter().any(|t| t.to_lowercase().contains(&q))
            || entry
                .folder
                .as_deref()
                .map(|f| f.to_lowercase().contains(&q))
                .unwrap_or(false);
        if title_match {
            hits.push(SearchHit {
                kind: "topic".into(),
                entry_slug: entry.slug.clone(),
                entry_title: entry.title.clone(),
                entry_icon: entry.icon.clone(),
                folder: entry.folder.clone(),
                message_id: None,
                snippet: entry
                    .tags
                    .iter()
                    .map(|t| format!("#{t}"))
                    .collect::<Vec<_>>()
                    .join(" "),
                updated_at: entry.updated_at.clone(),
            });
        }
        for msg in &entry.messages {
            let body_match = msg.body.to_lowercase().contains(&q);
            let media_match = msg
                .media_name
                .as_deref()
                .map(|m| m.to_lowercase().contains(&q))
                .unwrap_or(false)
                || msg
                    .attachments
                    .iter()
                    .any(|a| a.media_name.to_lowercase().contains(&q));
            if body_match || media_match {
                let snippet: String = if !msg.body.trim().is_empty() {
                    msg.body.chars().take(160).collect()
                } else {
                    msg.media_name.clone().unwrap_or_else(|| "Media attachment".into())
                };
                hits.push(SearchHit {
                    kind: "message".into(),
                    entry_slug: entry.slug.clone(),
                    entry_title: entry.title.clone(),
                    entry_icon: entry.icon.clone(),
                    folder: entry.folder.clone(),
                    message_id: Some(msg.id.clone()),
                    snippet,
                    updated_at: msg.updated_at.clone(),
                });
            }
        }
    }
    hits.truncate(60);
    hits
}

pub fn has_rich_components(body: &str) -> bool {
    const MARKERS: &[&str] = &[
        ":::",
        "<Callout",
        "<QuoteFrame",
        "<Takeaway",
        "<KeyPoints",
        "<Steps",
        "<Timeline",
        "<ProsCons",
        "<Accordion",
        "<Tabs",
        "<Checklist",
        "<Terminal",
        "<Definition",
        "<Spoiler",
        "<Quiz",
        "<Stat",
        "<Progress",
        "<Embed",
        "<Highlight",
        "<Badge",
        "<Kbd>",
    ];
    MARKERS.iter().any(|m| body.contains(m))
}

pub fn update_message(
    workspace_dir: &Path,
    book_slug: &str,
    entry_slug: &str,
    msg_id: &str,
    new_body: String,
) -> Result<EntryDoc> {
    let mut entry = load_entry(workspace_dir, book_slug, entry_slug)?;
    let now = now_rfc3339();
    let found = entry
        .messages
        .iter_mut()
        .find(|m| m.id == msg_id)
        .ok_or_else(|| StudioError::InvalidName(format!("message '{msg_id}' not found")))?;
    if found.media_url.is_none() {
        found.kind = if has_rich_components(&new_body) {
            "component".to_string()
        } else {
            "text".to_string()
        };
    }
    found.body = new_body;
    found.updated_at = now;
    save_entry(workspace_dir, book_slug, &entry)
}

pub fn delete_message(
    workspace_dir: &Path,
    book_slug: &str,
    entry_slug: &str,
    msg_id: &str,
) -> Result<EntryDoc> {
    let mut entry = load_entry(workspace_dir, book_slug, entry_slug)?;
    entry.messages.retain(|m| m.id != msg_id);
    save_entry(workspace_dir, book_slug, &entry)
}

/// Moves one note to an arbitrary moment: backwards into history (backdating)
/// or forwards into the queue (rescheduling). `send_now` instead delivers an
/// already-queued note immediately.
pub fn set_message_timestamp(
    workspace_dir: &Path,
    book_slug: &str,
    entry_slug: &str,
    msg_id: &str,
    timestamp: Option<String>,
    send_now: bool,
) -> Result<EntryDoc> {
    let mut entry = load_entry(workspace_dir, book_slug, entry_slug)?;
    let now = now_rfc3339();
    let found = entry
        .messages
        .iter_mut()
        .find(|m| m.id == msg_id)
        .ok_or_else(|| StudioError::InvalidName(format!("message '{msg_id}' not found")))?;

    if send_now {
        found.created_at = now.clone();
        found.scheduled_for = None;
    } else {
        let raw = timestamp
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| StudioError::InvalidTimestamp("missing timestamp".into()))?;
        let ts = normalize_rfc3339(&raw)?;
        found.created_at = ts.clone();
        found.scheduled_for = (ts > now).then_some(ts);
    }
    found.updated_at = now;
    save_entry(workspace_dir, book_slug, &entry)
}

/// Delivers every queued note whose moment has arrived, turning it into an
/// ordinary timeline entry. `created_at` already holds the scheduled moment, so
/// promotion never changes a note's chronological position.
///
/// Runs on a 30-second timer in `main.rs`; returns how many notes went live.
pub fn promote_due_messages(workspace_dir: &Path) -> Result<usize> {
    let now = now_rfc3339();
    let mut promoted = 0usize;

    for book in list_books(workspace_dir)? {
        let entries_dir = workspace_dir.join(&book.slug).join("src/content/entries");
        if !entries_dir.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(&entries_dir)? {
            let path = file?.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let raw = match std::fs::read_to_string(&path) {
                Ok(r) => r,
                Err(_) => continue,
            };
            let mut doc = match serde_json::from_str::<EntryDoc>(&raw) {
                Ok(d) => d,
                Err(_) => continue,
            };

            let mut due_here = false;
            for msg in &mut doc.messages {
                if msg.scheduled_for.as_deref().is_some_and(|ts| ts <= now.as_str()) {
                    msg.scheduled_for = None;
                    due_here = true;
                    promoted += 1;
                }
            }
            if due_here {
                save_entry(workspace_dir, &book.slug, &doc)?;
            }
        }
    }
    Ok(promoted)
}

pub fn list_media(workspace_dir: &Path, book_slug: &str) -> Result<Vec<MediaItem>> {
    let book_slug = sanitize_slug(book_slug)?;
    let media_dir = workspace_dir.join(&book_slug).join("public/media");
    if !media_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    for entry in std::fs::read_dir(&media_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let filename = entry.file_name().to_string_lossy().to_string();
        let size_bytes = entry.metadata()?.len();
        let mime = oru_format::mime_for_path(&filename);
        items.push(MediaItem {
            relative_url: format!("media/{filename}"),
            filename,
            size_bytes,
            mime_type: mime.to_string(),
            kind: classify_media_kind(mime).to_string(),
        });
    }
    items.sort_by(|a, b| b.filename.cmp(&a.filename));
    Ok(items)
}

pub fn save_media(
    workspace_dir: &Path,
    book_slug: &str,
    raw_filename: &str,
    bytes: &[u8],
) -> Result<MediaItem> {
    let book_slug = sanitize_slug(book_slug)?;
    let filename = sanitize_media_filename(raw_filename)?;
    let media_dir = workspace_dir.join(&book_slug).join("public/media");
    std::fs::create_dir_all(&media_dir)?;
    let dest = media_dir.join(&filename);
    std::fs::write(&dest, bytes)?;
    let mime = oru_format::mime_for_path(&filename);
    Ok(MediaItem {
        relative_url: format!("media/{filename}"),
        filename,
        size_bytes: bytes.len() as u64,
        mime_type: mime.to_string(),
        kind: classify_media_kind(mime).to_string(),
    })
}

pub fn delete_media(workspace_dir: &Path, book_slug: &str, raw_filename: &str) -> Result<()> {
    let book_slug = sanitize_slug(book_slug)?;
    let filename = sanitize_media_filename(raw_filename)?;
    let path = workspace_dir.join(&book_slug).join("public/media").join(filename);
    let _ = std::fs::remove_file(path);
    Ok(())
}

/// Generates clean, structured Markdown for an entry (or the entire book) ready to share with AI
/// assistants without broken messenger export dumps.
pub fn entry_to_clean_markdown(entry: &EntryDoc) -> String {
    let mut md = format!(
        "---\ntitle: \"{}\"\nslug: \"{}\"\nlocale: \"{}\"\npinned: {}\ntags: [{}]\nupdated_at: \"{}\"\n---\n\n# {}\n\n",
        entry.title.replace('"', "\\\""),
        entry.slug,
        entry.locale,
        entry.pinned,
        entry.tags.iter().map(|t| format!("\"{t}\"")).collect::<Vec<_>>().join(", "),
        entry.updated_at,
        entry.title
    );

    for msg in &entry.messages {
        md.push_str(&format!("<!-- {} · {} -->\n", msg.effective_at(), msg.kind));
        if let Some(ts) = &msg.scheduled_for {
            md.push_str(&format!("[Scheduled: {ts}]\n\n"));
        }
        if let Some(url) = &msg.media_url {
            let label = msg.media_name.as_deref().unwrap_or(url.as_str());
            md.push_str(&format!("![{label}]({url})\n\n"));
        }
        if !msg.body.trim().is_empty() {
            md.push_str(msg.body.trim());
            md.push_str("\n\n");
        }
        md.push_str("---\n\n");
    }
    md
}

pub fn export_ai_context(book: &StudioBookDetail, entry_slug: Option<&str>) -> String {
    if let Some(slug) = entry_slug {
        if let Some(e) = book.entries.iter().find(|e| e.slug == slug) {
            return entry_to_clean_markdown(e);
        }
    }
    let mut out = format!(
        "# {} (v{})\n\n> {}\n\n",
        book.meta.title, book.meta.edition, book.meta.description
    );
    for entry in &book.entries {
        out.push_str(&entry_to_clean_markdown(entry));
        out.push('\n');
    }
    out
}

/// Synchronizes `oru.manifest.json` from `book.studio.json` + entries so `oru-maker-core` always
/// produces an accurate manifest (including `subscription.feed_url`, `locales`, and `toc`).
pub fn sync_oru_manifest_override(workspace_dir: &Path, book_slug: &str) -> Result<()> {
    let book_dir = workspace_dir.join(book_slug);
    let meta_path = book_dir.join("book.studio.json");
    if !meta_path.is_file() {
        return Ok(());
    }
    let meta: StudioBookMeta = serde_json::from_str(&std::fs::read_to_string(&meta_path)?)?;

    let mut entries = Vec::new();
    let entries_dir = book_dir.join("src/content/entries");
    if entries_dir.is_dir() {
        for entry in std::fs::read_dir(&entries_dir)? {
            let entry = entry?;
            if entry.path().extension().and_then(|s| s.to_str()) == Some("json") {
                if let Ok(doc) =
                    serde_json::from_str::<EntryDoc>(&std::fs::read_to_string(entry.path())?)
                {
                    entries.push(doc);
                }
            }
        }
    }
    entries.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.updated_at.cmp(&a.updated_at)));

    let mut locales = BTreeMap::new();
    let mut toc = Vec::new();

    for e in &entries {
        let dir = if matches!(e.locale.as_str(), "fa" | "ar" | "he" | "ur") {
            "rtl"
        } else {
            "ltr"
        };
        let label = match e.locale.as_str() {
            "fa" => "فارسی",
            "ar" => "العربية",
            "en" => "English",
            other => other,
        };
        locales.entry(e.locale.clone()).or_insert_with(|| LocaleEntry {
            label: label.to_string(),
            dir: dir.to_string(),
            entry: format!("site/{}/index.html", e.locale),
        });
        toc.push(TocEntry {
            title: if e.pinned {
                format!("📌 {}", e.title)
            } else {
                e.title.clone()
            },
            locale: Some(e.locale.clone()),
            path: format!("site/{}/{}/index.html", e.locale, e.slug),
            children: Vec::new(),
        });
    }

    if locales.is_empty() {
        let dir = if meta.default_locale == "fa" { "rtl" } else { "ltr" };
        locales.insert(
            meta.default_locale.clone(),
            LocaleEntry {
                label: if meta.default_locale == "fa" { "فارسی" } else { "English" }.to_string(),
                dir: dir.to_string(),
                entry: format!("site/{}/index.html", meta.default_locale),
            },
        );
    }

    let entry_path = locales
        .get(&meta.default_locale)
        .map(|l| l.entry.clone())
        .or_else(|| locales.values().next().map(|l| l.entry.clone()))
        .unwrap_or_else(|| "site/index.html".to_string());

    let cover = ["cover.webp", "cover.png", "cover.jpg", "cover.svg"]
        .into_iter()
        .find(|c| book_dir.join(c).is_file())
        .map(String::from);

    let subscription = meta
        .publish
        .feed_url()
        .map(|feed_url| SubscriptionHint { feed_url });

    let override_doc = ManifestOverride {
        id: Some(meta.id),
        title: Some(meta.title),
        subtitle: Some(meta.subtitle),
        description: Some(meta.description),
        authors: Some(vec![Author {
            name: meta.author,
            url: None,
        }]),
        license: Some("CC-BY-4.0".to_string()),
        edition: Some(meta.edition),
        default_locale: Some(meta.default_locale),
        reading_mode: Some(meta.reading_mode),
        entry: Some(entry_path),
        cover,
        locales: Some(locales),
        toc: Some(toc),
        subscription,
        permissions: Some(Permissions {
            network: meta.allowed_origins,
        }),
    };

    std::fs::write(
        book_dir.join("oru.manifest.json"),
        serde_json::to_vec_pretty(&override_doc)?,
    )?;
    Ok(())
}

fn classify_media_kind(mime: &str) -> &'static str {
    if mime.starts_with("image/") {
        "image"
    } else if mime.starts_with("audio/") {
        "audio"
    } else if mime.starts_with("video/") {
        "video"
    } else {
        "file"
    }
}

/// Canonical workspace timestamp: UTC, second precision, `Z` suffix — which is
/// what makes `scheduled_for > now` a valid chronological string comparison.
pub fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// Accepts any RFC 3339 timestamp (any offset, with or without fractional
/// seconds) and rewrites it in the canonical UTC form used everywhere else.
pub fn normalize_rfc3339(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let parsed = DateTime::parse_from_rfc3339(trimmed)
        .map_err(|_| StudioError::InvalidTimestamp(trimmed.to_string()))?;
    Ok(parsed.to_rfc3339_opts(SecondsFormat::Secs, true))
}

fn default_cover_svg(title: &str, accent: &str) -> String {
    let escaped = title
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 600 800" width="600" height="800">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#0f172a"/>
      <stop offset="100%" stop-color="{accent}"/>
    </linearGradient>
  </defs>
  <rect width="600" height="800" rx="36" fill="url(#bg)"/>
  <circle cx="480" cy="150" r="130" fill="#ffffff" opacity="0.1"/>
  <text x="56" y="180" fill="#f8fafc" font-family="system-ui, sans-serif" font-size="44" font-weight="800">{escaped}</text>
  <text x="56" y="720" fill="#e2e8f0" font-family="ui-monospace, monospace" font-size="20">Built with Oru Studio · .oru v1</text>
</svg>
"##
    )
}

/// Reads optional custom CSS (`<book>/custom.css`) appended to compiled `.oru` books.
pub fn read_book_custom_css(workspace_dir: &Path, slug: &str) -> Result<String> {
    let slug = sanitize_slug(slug)?;
    let book_dir = workspace_dir.join(&slug);
    if !book_dir.is_dir() {
        return Err(StudioError::BookNotFound(slug));
    }
    let path = book_dir.join("custom.css");
    if !path.is_file() {
        return Ok(String::new());
    }
    Ok(std::fs::read_to_string(path)?)
}

/// Saves or removes optional custom CSS (`<book>/custom.css`) for a book.
pub fn save_book_custom_css(workspace_dir: &Path, slug: &str, css: &str) -> Result<String> {
    let slug = sanitize_slug(slug)?;
    let book_dir = workspace_dir.join(&slug);
    if !book_dir.is_dir() {
        return Err(StudioError::BookNotFound(slug));
    }
    let path = book_dir.join("custom.css");
    let trimmed = css.trim();
    if trimmed.is_empty() {
        if path.is_file() {
            let _ = std::fs::remove_file(&path);
        }
        return Ok(String::new());
    }
    std::fs::write(&path, format!("{trimmed}\n"))?;
    Ok(trimmed.to_string())
}

fn is_source_zip_excluded(rel_posix: &str) -> bool {
    let lower = rel_posix.to_ascii_lowercase();
    lower.starts_with("out/")
        || lower == "out"
        || lower.starts_with("dist/")
        || lower == "dist"
        || lower.starts_with("node_modules/")
        || lower == "node_modules"
        || lower.starts_with(".git/")
        || lower == ".git"
        || lower.starts_with(".astro/")
        || lower == ".astro"
        || lower == "package.json"
        || lower == "package-lock.json"
        || lower == "pnpm-lock.yaml"
        || lower == "astro.config.mjs"
        || lower == "astro.config.ts"
        || lower.ends_with(".ds_store")
}

fn collect_source_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        let path = entry.path();
        let Ok(rel) = path.strip_prefix(root) else { continue };
        let rel_posix = rel.to_string_lossy().replace('\\', "/");
        if rel_posix.is_empty() || is_source_zip_excluded(&rel_posix) {
            continue;
        }
        if ft.is_dir() {
            collect_source_files(root, &path, out);
        } else if ft.is_file() && validate_archive_path(&rel_posix).is_ok() {
            out.push((rel_posix, path));
        }
    }
}

/// Exports a book's pure, Astro-free editable Oru Native Source (`book.studio.json`,
/// `oru.manifest.json`, `cover.svg`, optional `custom.css`, `src/content/entries/**`,
/// and `public/media/**`) into a portable `.oru-source.zip` that can be imported and
/// edited identically on Android or Desktop with zero Node/npm dependencies.
pub fn export_book_source_zip(workspace_dir: &Path, slug: &str) -> Result<Vec<u8>> {
    let slug = sanitize_slug(slug)?;
    let book_dir = workspace_dir.join(&slug);
    if !book_dir.is_dir() || !book_has_astro_source(&book_dir) {
        return Err(StudioError::BookNotFound(slug));
    }

    let mut files: Vec<(String, PathBuf)> = Vec::new();
    collect_source_files(&book_dir, &book_dir, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut buf);
        for (rel_posix, disk_path) in files {
            let ext = disk_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let precompressed = matches!(
                ext.as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif" | "avif" | "mp3" | "ogg" | "opus" | "m4a"
                    | "mp4" | "webm" | "woff2" | "zip" | "oru"
            );
            let opts = SimpleFileOptions::default().compression_method(if precompressed {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            });
            zw.start_file(&rel_posix, opts)
                .map_err(|e| StudioError::Publish(format!("zip write error: {e}")))?;
            let bytes = std::fs::read(&disk_path)?;
            zw.write_all(&bytes)?;
        }
        zw.finish()
            .map_err(|e| StudioError::Publish(format!("zip finish error: {e}")))?;
    }
    Ok(buf.into_inner())
}

/// Imports a portable `.oru-source.zip` into `workspace_dir` as a fully editable native Oru book
/// (works identically on Android & Desktop). Automatically picks a unique slug if one collides
/// and never overwrites an existing book.
pub fn import_book_source_zip(
    workspace_dir: &Path,
    zip_bytes: &[u8],
    slug_hint: Option<&str>,
) -> Result<StudioBookDetail> {
    const MAX_SOURCE_BYTES: u64 = 512 * 1024 * 1024;
    std::fs::create_dir_all(workspace_dir)?;

    let cursor = Cursor::new(zip_bytes);
    let mut za = ZipArchive::new(cursor)
        .map_err(|e| StudioError::InvalidName(format!("invalid .zip archive: {e}")))?;

    let mut raw_paths: Vec<(usize, String)> = Vec::new();
    for i in 0..za.len() {
        let entry = za
            .by_index(i)
            .map_err(|e| StudioError::InvalidName(format!("zip entry error: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/");
        let clean = name.trim_start_matches("./").trim_start_matches('/').to_string();
        if clean.is_empty() || clean.starts_with("__MACOSX/") {
            continue;
        }
        validate_archive_path(&clean)?;
        raw_paths.push((i, clean));
    }
    if raw_paths.is_empty() {
        return Err(StudioError::InvalidName(
            "source zip archive is empty".to_string(),
        ));
    }

    // Unwrap a single top-level wrapper folder if `book.studio.json` lives inside `<folder>/book.studio.json`.
    let wrapper_prefix: Option<String> = {
        let has_root_meta = raw_paths
            .iter()
            .any(|(_, p)| p == "book.studio.json" || p.starts_with("src/content/entries/"));
        if has_root_meta {
            None
        } else {
            let mut tops = std::collections::BTreeSet::new();
            let mut all_nested = true;
            for (_, p) in &raw_paths {
                if let Some((top, _)) = p.split_once('/') {
                    tops.insert(top.to_string());
                } else {
                    all_nested = false;
                    break;
                }
            }
            if all_nested && tops.len() == 1 {
                tops.into_iter().next().map(|t| format!("{t}/"))
            } else {
                None
            }
        }
    };

    // Peek `book.studio.json` (if present) to verify it's a valid Oru Studio source bundle and get preferred slug.
    let mut parsed_meta: Option<StudioBookMeta> = None;
    let mut has_entries = false;
    for (idx, orig) in &raw_paths {
        let rel = match &wrapper_prefix {
            Some(pref) => orig.strip_prefix(pref).unwrap_or(orig.as_str()),
            None => orig.as_str(),
        };
        if rel == "book.studio.json" {
            let mut entry = za
                .by_index(*idx)
                .map_err(|e| StudioError::InvalidName(format!("zip read error: {e}")))?;
            let mut s = String::new();
            entry.read_to_string(&mut s)?;
            if let Ok(m) = serde_json::from_str::<StudioBookMeta>(&s) {
                parsed_meta = Some(m);
            }
        } else if rel.starts_with("src/content/entries/") && rel.ends_with(".json") {
            has_entries = true;
        }
    }
    if parsed_meta.is_none() && !has_entries {
        return Err(StudioError::InvalidName(
            "this ZIP does not look like an Oru Studio source archive (missing book.studio.json or src/content/entries/). For static websites, use 'Upload .zip / .oru' in Offline Library instead.".to_string(),
        ));
    }

    let base_slug = slug_hint
        .and_then(|s| sanitize_slug(s).ok())
        .or_else(|| parsed_meta.as_ref().and_then(|m| sanitize_slug(&m.slug).ok()))
        .or_else(|| {
            parsed_meta
                .as_ref()
                .and_then(|m| sanitize_slug(&m.title).ok())
        })
        .unwrap_or_else(|| format!("imported-book-{}", Utc::now().timestamp()));

    let mut target_slug = base_slug.clone();
    let mut n = 2u32;
    while workspace_dir.join(&target_slug).exists() {
        target_slug = format!("{base_slug}-{n}");
        n += 1;
    }

    let target_dir = workspace_dir.join(&target_slug);
    std::fs::create_dir_all(target_dir.join("src/content/entries"))?;
    std::fs::create_dir_all(target_dir.join("public/media"))?;
    std::fs::create_dir_all(target_dir.join("out"))?;

    let extract_res = (|| -> Result<()> {
        let mut total_bytes: u64 = 0;
        for (idx, orig) in &raw_paths {
            let rel = match &wrapper_prefix {
                Some(pref) => orig.strip_prefix(pref).unwrap_or(orig.as_str()),
                None => orig.as_str(),
            };
            if rel.is_empty() || is_source_zip_excluded(rel) {
                continue;
            }
            validate_archive_path(rel)?;
            let dest = target_dir.join(rel);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut entry = za
                .by_index(*idx)
                .map_err(|e| StudioError::InvalidName(format!("zip extract error: {e}")))?;
            let mut data = Vec::new();
            let cap = MAX_SOURCE_BYTES.saturating_sub(total_bytes).saturating_add(1);
            entry.by_ref().take(cap).read_to_end(&mut data)?;
            total_bytes = total_bytes.saturating_add(data.len() as u64);
            if total_bytes > MAX_SOURCE_BYTES {
                return Err(StudioError::InvalidName(
                    "source archive exceeds 512 MiB extraction limit".to_string(),
                ));
            }
            std::fs::write(&dest, &data)?;
        }

        // Normalize book.studio.json to the chosen slug & regenerate oru.manifest.json cleanly.
        let mut meta = parsed_meta.unwrap_or_else(|| StudioBookMeta {
            slug: target_slug.clone(),
            id: format!("org.oru.studio.{target_slug}"),
            title: target_slug.clone(),
            subtitle: "Personal Interactive Wiki & Messenger Notebook".to_string(),
            description: "Imported Oru Studio native source.".to_string(),
            author: "Author".to_string(),
            edition: "0.1.0".to_string(),
            default_locale: "en".to_string(),
            accent_color: "#4f46e5".to_string(),
            reading_mode: ReadingMode::Continuous,
            allowed_origins: Vec::new(),
            folders: default_folders(),
            publish: PublishConfig::default(),
            tags: Vec::new(),
            recommends: Vec::new(),
            updated_at: now_rfc3339(),
        });
        meta.slug = target_slug.clone();
        if meta.id.trim().is_empty() {
            meta.id = format!("org.oru.studio.{target_slug}");
        }
        if !target_dir.join("cover.svg").is_file() {
            std::fs::write(
                target_dir.join("cover.svg"),
                default_cover_svg(&meta.title, &meta.accent_color),
            )?;
        }
        save_book_meta(workspace_dir, &meta)?;
        Ok(())
    })();

    if let Err(e) = extract_res {
        let _ = std::fs::remove_dir_all(&target_dir);
        return Err(e);
    }

    load_book(workspace_dir, &target_slug)
}
