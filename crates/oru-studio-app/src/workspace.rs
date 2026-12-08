//! Managed multi-book workspace (`~/OruBooks/`), Messenger-style Entry/Message notebooks,
//! Local Media Vault (`public/media/`), and clean AI-ready Markdown export.

use chrono::Utc;
use oru_format::{Author, LocaleEntry, Permissions, ReadingMode, SubscriptionHint, TocEntry};
use oru_maker_core::ManifestOverride;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use thiserror::Error;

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
    #[serde(default)]
    pub publish: PublishConfig,
    pub updated_at: String,
}

/// One message / rich block inside a Messenger-style Entry timeline.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntryMessage {
    pub id: String,
    /// `"text"` | `"voice"` | `"image"` | `"video"` | `"file"` | `"component"`
    #[serde(default = "default_msg_kind")]
    pub kind: String,
    /// Markdown / Oru publishing directive content (or caption for voice/image/video/file).
    pub body: String,
    /// Optional relative media path inside `public/media/` (e.g. `media/voice-20261208.opus`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_name: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

fn default_msg_kind() -> String {
    "text".to_string()
}

/// A Messenger-like Entry / Wiki Topic containing chronological rich messages & voice/media notes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntryDoc {
    pub slug: String,
    pub title: String,
    pub locale: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default = "default_icon")]
    pub icon: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub messages: Vec<EntryMessage>,
    pub created_at: String,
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

/// Scaffolds a new personal notebook / interactive `.oru` book inside `workspace_dir` as a clean,
/// hackable Astro project pre-loaded with Messenger-style starter entries.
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
        publish: PublishConfig::default(),
        updated_at: now.clone(),
    };

    std::fs::write(
        book_dir.join("package.json"),
        format!(
            r#"{{
  "name": "{slug}",
  "type": "module",
  "version": "0.1.0",
  "scripts": {{
    "dev": "astro dev",
    "build": "astro build"
  }},
  "dependencies": {{
    "astro": "^5.7.0"
  }}
}}
"#
        ),
    )?;

    std::fs::write(
        book_dir.join("astro.config.mjs"),
        r#"import { defineConfig } from 'astro/config';

export default defineConfig({
  output: 'static',
  build: { format: 'directory' },
});
"#,
    )?;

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
            tags: vec!["شروع".into(), "راهنما".into()],
            messages: vec![
                EntryMessage {
                    id: "m-welcome-1".into(),
                    kind: "text".into(),
                    body: "به **Oru Studio** خوش آمدید! هر مدخل اینجا مثل یک مکالمه یا پروژه در پیام‌رسان است؛ با این تفاوت که به‌جای متن ساده، می‌توانید **ویس با کپشن**، **باکس‌های نکته**، **نقل‌قول**، **کوییز**، **اسپویلر** و **لینک ویکی داخلی** (`[[english-notes|یادداشت انگلیسی]]`) ثبت کنید.".into(),
                    media_url: None,
                    media_name: None,
                    created_at: now.clone(),
                    updated_at: now.clone(),
                },
                EntryMessage {
                    id: "m-welcome-2".into(),
                    kind: "component".into(),
                    body: ":::callout tip | ضبط مستقیم ویس و کپشن\nروی دکمه میکروفون در نوار پایین کلیک کنید، ویس بگیرید، کپشن بنویسید و بفرستید؛ فایل صوتی خودکار در `public/media/` ذخیره و درون فایل `.oru` بسته‌بندی می‌شود.\n:::".into(),
                    media_url: None,
                    media_name: None,
                    created_at: now.clone(),
                    updated_at: now.clone(),
                },
                EntryMessage {
                    id: "m-welcome-3".into(),
                    kind: "component".into(),
                    body: ":::quiz q-intro | چطور این دفترچه را در گوشی خود سینک و مطالعه کنیم؟ | 1\n- فایل را هر بار دستی با کابل کپی کنیم | این روش وقت‌گیر است.\n- لینک سابسکرایب تعریف کرده و با یک کلیک rclone/خروجی بگیریم | دقیقاً! در Oru Viewer با یک کلیک Update Subscription فایل .oru شما امن و خودکار آپدیت می‌شود.\n:::".into(),
                    media_url: None,
                    media_name: None,
                    created_at: now.clone(),
                    updated_at: now.clone(),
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
            tags: vec!["notes".into(), "wiki".into()],
            messages: vec![
                EntryMessage {
                    id: "m-en-1".into(),
                    kind: "text".into(),
                    body: "Capture voice memos with captions, images, callouts, quotes, tables, and quizzes in a chronological stream—just like a messenger, yet cleanly structured as a personal wiki and portable `.oru` book.".into(),
                    media_url: None,
                    media_name: None,
                    created_at: now.clone(),
                    updated_at: now.clone(),
                },
                EntryMessage {
                    id: "m-en-2".into(),
                    kind: "component".into(),
                    body: ":::quote glow | Oru Studio Philosophy\nKeep your raw notebook private and hackable on your desktop; share or sync compiled `.oru` editions anywhere via a single subscription URL.\n:::".into(),
                    media_url: None,
                    media_name: None,
                    created_at: now.clone(),
                    updated_at: now.clone(),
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

pub fn save_entry(workspace_dir: &Path, book_slug: &str, entry: &EntryDoc) -> Result<EntryDoc> {
    let book_slug = sanitize_slug(book_slug)?;
    let entry_slug = sanitize_slug(&entry.slug)?;
    let entries_dir = workspace_dir.join(&book_slug).join("src/content/entries");
    std::fs::create_dir_all(&entries_dir)?;

    let now = now_rfc3339();
    let mut doc = entry.clone();
    doc.slug = entry_slug.clone();
    if doc.created_at.trim().is_empty() {
        doc.created_at = now.clone();
    }
    doc.updated_at = now;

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

pub fn append_message(
    workspace_dir: &Path,
    book_slug: &str,
    entry_slug: &str,
    kind: String,
    body: String,
    media_url: Option<String>,
    media_name: Option<String>,
) -> Result<EntryDoc> {
    let mut entry = load_entry(workspace_dir, book_slug, entry_slug)?;
    let now = now_rfc3339();
    let msg = EntryMessage {
        id: format!("m-{}", Utc::now().timestamp_nanos_opt().unwrap_or(0)),
        kind,
        body,
        media_url,
        media_name,
        created_at: now.clone(),
        updated_at: now,
    };
    entry.messages.push(msg);
    save_entry(workspace_dir, book_slug, &entry)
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
        md.push_str(&format!("<!-- {} · {} -->\n", msg.created_at, msg.kind));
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

fn now_rfc3339() -> String {
    Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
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
