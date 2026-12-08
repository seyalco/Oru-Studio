//! Managed multi-book workspace (`~/OruBooks/`) and Local Media Vault (`public/media/`).

use chrono::Utc;
use oru_format::{Author, LocaleEntry, Permissions, ReadingMode, TocEntry};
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

    #[error("invalid identifier or filename: {0}")]
    InvalidName(String),

    #[error("book not found: {0}")]
    BookNotFound(String),
}

pub type Result<T> = std::result::Result<T, StudioError>;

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
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChapterDoc {
    pub slug: String,
    pub title: String,
    pub locale: String,
    pub order: u32,
    pub body: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteDoc {
    pub id: String,
    pub title: String,
    pub locale: String,
    pub tags: Vec<String>,
    pub body: String,
    pub created_at: String,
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
    pub chapters: Vec<ChapterDoc>,
    pub notes: Vec<NoteDoc>,
    pub media: Vec<MediaItem>,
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

/// Creates a new book folder inside `workspace_dir` as a clean, hackable Astro project pre-loaded
/// with Persian RTL and English LTR starter chapters, a starter note, and a local Media Vault.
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
    let slug = sanitize_slug(raw_slug).unwrap_or_else(|_| {
        format!("book-{}", Utc::now().timestamp())
    });

    let book_dir = workspace_dir.join(&slug);
    if book_dir.exists() {
        return Err(StudioError::InvalidName(format!(
            "book '{slug}' already exists in workspace"
        )));
    }

    std::fs::create_dir_all(book_dir.join("src/content/chapters"))?;
    std::fs::create_dir_all(book_dir.join("src/content/notes"))?;
    std::fs::create_dir_all(book_dir.join("src/layouts"))?;
    std::fs::create_dir_all(book_dir.join("public/media"))?;
    std::fs::create_dir_all(book_dir.join("out"))?;

    let now = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let default_locale = default_locale
        .filter(|l| matches!(*l, "fa" | "en" | "ar"))
        .unwrap_or("fa")
        .to_string();

    let meta = StudioBookMeta {
        slug: slug.clone(),
        id: format!("org.oru.studio.{slug}"),
        title: if title.trim().is_empty() {
            slug.clone()
        } else {
            title.trim().to_string()
        },
        subtitle: "Interactive Personal Book & Archive".to_string(),
        description: "Authored in Oru Studio and packaged into an offline .oru archive.".to_string(),
        author: author.unwrap_or("Author").trim().to_string(),
        edition: "0.1.0".to_string(),
        default_locale,
        accent_color: "#4f46e5".to_string(),
        reading_mode: ReadingMode::Continuous,
        allowed_origins: Vec::new(),
        updated_at: now.clone(),
    };

    // Standard hackable Astro project files so power users can customize/fork the template.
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

    // Starter chapters (Persian RTL + English LTR) so the book is immediately previewable.
    save_chapter(
        workspace_dir,
        &slug,
        &ChapterDoc {
            slug: "intro-fa".to_string(),
            title: "فصل ۱: شروع کتابچه تعاملی".to_string(),
            locale: "fa".to_string(),
            order: 1,
            body: r#"به کتابچه جدید خود در **Oru Studio** خوش آمدید!

شما می‌توانید هر صدا، تصویر یا ویدیویی را مستقیم در **خزانه مدیا** آپلود کنید تا بدون نیاز به سرور ابری درون فایل `.oru` ذخیره شود، یا در صورت تمایل لینک امبد یوتیوب قرار دهید.

:::spoiler روی این متن کلیک کنید تا نکته مخفی نمایش داده شود!
تمام فصل‌ها، مدیاها و آزمون‌ها در یک فایل واحد `.oru` کاملاً آفلاین بسته‌بندی می‌شوند.
:::

:::quiz q1 | چرا Oru Studio رسانه‌ها را مستقیم داخل .oru ذخیره می‌کند؟ | 1
- برای نیاز به اینترنت دائمی | هدف Oru دسترسی آفلاین و مالکیت کامل کاربر است.
- برای ماندگاری کامل آفلاین و استریم آنی در Oru Viewer | دقیقاً! رسانه‌ها با حالت STORE ذخیره می‌شوند تا فوری پخش شوند.
:::
"#
            .to_string(),
            updated_at: now.clone(),
        },
    )?;

    save_chapter(
        workspace_dir,
        &slug,
        &ChapterDoc {
            slug: "intro-en".to_string(),
            title: "Chapter 1: Getting Started".to_string(),
            locale: "en".to_string(),
            order: 1,
            body: r#"Welcome to your new interactive book in **Oru Studio**!

Upload voice notes, images, or videos straight into the **Local Media Vault** to bundle them offline inside your `.oru` archive—or embed external YouTube/file links whenever you prefer.

:::spoiler Click to reveal the hidden note!
Every chapter, voice recording, image, and quiz ships inside one portable `.oru` file.
:::
"#
            .to_string(),
            updated_at: now.clone(),
        },
    )?;

    save_note(
        workspace_dir,
        &slug,
        &NoteDoc {
            id: "welcome-note".to_string(),
            title: "یادداشت کوتاه اولیه / First Quick Note".to_string(),
            locale: meta.default_locale.clone(),
            tags: vec!["archive".to_string(), "oru".to_string()],
            body: "از بخش یادداشت‌های کوتاه (Threads) می‌توانید برای ثبت نکات روزانه، ارجاعات سریع یا آرشیو شخصی خود استفاده کنید.".to_string(),
            created_at: now,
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

    let mut chapters = Vec::new();
    let ch_dir = book_dir.join("src/content/chapters");
    if ch_dir.is_dir() {
        for entry in std::fs::read_dir(&ch_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("json") {
                if let Ok(raw) = std::fs::read_to_string(&path) {
                    if let Ok(ch) = serde_json::from_str::<ChapterDoc>(&raw) {
                        chapters.push(ch);
                    }
                }
            }
        }
    }
    chapters.sort_by(|a, b| a.locale.cmp(&b.locale).then(a.order.cmp(&b.order)).then(a.slug.cmp(&b.slug)));

    let mut notes = Vec::new();
    let notes_dir = book_dir.join("src/content/notes");
    if notes_dir.is_dir() {
        for entry in std::fs::read_dir(&notes_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("json") {
                if let Ok(raw) = std::fs::read_to_string(&path) {
                    if let Ok(note) = serde_json::from_str::<NoteDoc>(&raw) {
                        notes.push(note);
                    }
                }
            }
        }
    }
    notes.sort_by(|a, b| b.created_at.cmp(&a.created_at));

    let media = list_media(workspace_dir, &slug)?;

    Ok(StudioBookDetail {
        meta,
        path: book_dir,
        chapters,
        notes,
        media,
    })
}

pub fn save_book_meta(workspace_dir: &Path, meta: &StudioBookMeta) -> Result<()> {
    let slug = sanitize_slug(&meta.slug)?;
    let book_dir = workspace_dir.join(&slug);
    std::fs::create_dir_all(&book_dir)?;
    let mut updated = meta.clone();
    updated.updated_at = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    std::fs::write(
        book_dir.join("book.studio.json"),
        serde_json::to_vec_pretty(&updated)?,
    )?;
    sync_oru_manifest_override(workspace_dir, &slug)?;
    Ok(())
}

pub fn save_chapter(workspace_dir: &Path, book_slug: &str, chapter: &ChapterDoc) -> Result<ChapterDoc> {
    let book_slug = sanitize_slug(book_slug)?;
    let ch_slug = sanitize_slug(&chapter.slug)?;
    let book_dir = workspace_dir.join(&book_slug);
    let ch_dir = book_dir.join("src/content/chapters");
    std::fs::create_dir_all(&ch_dir)?;

    let mut doc = chapter.clone();
    doc.slug = ch_slug.clone();
    doc.updated_at = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();

    // Persist both structured JSON metadata and human-readable Markdown source for Astro/Git hacking.
    std::fs::write(
        ch_dir.join(format!("{ch_slug}.json")),
        serde_json::to_vec_pretty(&doc)?,
    )?;
    std::fs::write(
        ch_dir.join(format!("{ch_slug}.md")),
        format!(
            "---\ntitle: \"{}\"\nlocale: \"{}\"\norder: {}\n---\n\n{}\n",
            doc.title.replace('"', "\\\""),
            doc.locale,
            doc.order,
            doc.body
        ),
    )?;
    sync_oru_manifest_override(workspace_dir, &book_slug)?;
    Ok(doc)
}

pub fn delete_chapter(workspace_dir: &Path, book_slug: &str, ch_slug: &str) -> Result<()> {
    let book_slug = sanitize_slug(book_slug)?;
    let ch_slug = sanitize_slug(ch_slug)?;
    let ch_dir = workspace_dir.join(&book_slug).join("src/content/chapters");
    let _ = std::fs::remove_file(ch_dir.join(format!("{ch_slug}.json")));
    let _ = std::fs::remove_file(ch_dir.join(format!("{ch_slug}.md")));
    sync_oru_manifest_override(workspace_dir, &book_slug)?;
    Ok(())
}

pub fn save_note(workspace_dir: &Path, book_slug: &str, note: &NoteDoc) -> Result<NoteDoc> {
    let book_slug = sanitize_slug(book_slug)?;
    let note_id = sanitize_slug(&note.id).unwrap_or_else(|_| format!("note-{}", Utc::now().timestamp()));
    let notes_dir = workspace_dir.join(&book_slug).join("src/content/notes");
    std::fs::create_dir_all(&notes_dir)?;

    let mut doc = note.clone();
    doc.id = note_id.clone();
    if doc.created_at.trim().is_empty() {
        doc.created_at = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    }
    std::fs::write(
        notes_dir.join(format!("{note_id}.json")),
        serde_json::to_vec_pretty(&doc)?,
    )?;
    std::fs::write(
        notes_dir.join(format!("{note_id}.md")),
        format!("# {}\n\n{}\n", doc.title, doc.body),
    )?;
    Ok(doc)
}

pub fn delete_note(workspace_dir: &Path, book_slug: &str, note_id: &str) -> Result<()> {
    let book_slug = sanitize_slug(book_slug)?;
    let note_id = sanitize_slug(note_id)?;
    let notes_dir = workspace_dir.join(&book_slug).join("src/content/notes");
    let _ = std::fs::remove_file(notes_dir.join(format!("{note_id}.json")));
    let _ = std::fs::remove_file(notes_dir.join(format!("{note_id}.md")));
    Ok(())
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
        let kind = classify_media_kind(mime);
        items.push(MediaItem {
            relative_url: format!("media/{filename}"),
            filename,
            size_bytes,
            mime_type: mime.to_string(),
            kind: kind.to_string(),
        });
    }
    items.sort_by(|a, b| a.filename.cmp(&b.filename));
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

/// Synchronizes `oru.manifest.json` from `book.studio.json` + discovered chapters so `oru-maker-core`
/// always receives an up-to-date, valid manifest override.
pub fn sync_oru_manifest_override(workspace_dir: &Path, book_slug: &str) -> Result<()> {
    let book_dir = workspace_dir.join(book_slug);
    let meta_path = book_dir.join("book.studio.json");
    if !meta_path.is_file() {
        return Ok(());
    }
    let meta: StudioBookMeta = serde_json::from_str(&std::fs::read_to_string(&meta_path)?)?;

    let mut locales = BTreeMap::new();
    let mut toc = Vec::new();
    let ch_dir = book_dir.join("src/content/chapters");
    let mut chapters = Vec::new();
    if ch_dir.is_dir() {
        for entry in std::fs::read_dir(&ch_dir)? {
            let entry = entry?;
            if entry.path().extension().and_then(|s| s.to_str()) == Some("json") {
                if let Ok(ch) = serde_json::from_str::<ChapterDoc>(&std::fs::read_to_string(entry.path())?) {
                    chapters.push(ch);
                }
            }
        }
    }
    chapters.sort_by(|a, b| a.locale.cmp(&b.locale).then(a.order.cmp(&b.order)));

    for ch in &chapters {
        let dir = if matches!(ch.locale.as_str(), "fa" | "ar" | "he" | "ur") {
            "rtl"
        } else {
            "ltr"
        };
        let label = match ch.locale.as_str() {
            "fa" => "فارسی",
            "ar" => "العربية",
            "en" => "English",
            other => other,
        };
        locales.entry(ch.locale.clone()).or_insert_with(|| LocaleEntry {
            label: label.to_string(),
            dir: dir.to_string(),
            entry: format!("site/{}/index.html", ch.locale),
        });
        toc.push(TocEntry {
            title: ch.title.clone(),
            locale: Some(ch.locale.clone()),
            path: format!("site/{}/{}/index.html", ch.locale, ch.slug),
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

    let entry = locales
        .get(&meta.default_locale)
        .map(|l| l.entry.clone())
        .or_else(|| locales.values().next().map(|l| l.entry.clone()))
        .unwrap_or_else(|| "site/index.html".to_string());

    let cover = ["cover.webp", "cover.png", "cover.jpg", "cover.svg"]
        .into_iter()
        .find(|c| book_dir.join(c).is_file())
        .map(String::from);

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
        entry: Some(entry),
        cover,
        locales: Some(locales),
        toc: Some(toc),
        subscription: None,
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
