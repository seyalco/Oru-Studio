//! Astro Static Website & Local Astro Project ingestion + lightweight Admin Content Manager.
//!
//! Allows Oru Studio to:
//! 1. Subscribe to **any live Astro / static website** (e.g. `https://fa.seyalcraft.net`,
//!    `https://en.seyalcraft.net`, or any RSS 2.0 / Atom XML feed), auto-discovering site
//!    metadata, RTL/LTR direction, `/rss.xml`, `/threads.xml`, `/feed.xml`, `/atom.xml`,
//!    fetching clean article bodies, and compiling an offline-readable `.oru` archive.
//! 2. Subscribe directly to a **local Astro project directory** (e.g. `seyalcraft-fa` /
//!    `seyalcraft-en` with `astro.config.*` and `src/content/`), compiling `.md`/`.mdx` posts
//!    and threads into an offline `.oru` archive in milliseconds.
//! 3. Provide a **built-in lightweight Admin Content Manager** for linked local Astro projects:
//!    list posts/threads/drafts, create new posts or threads with schema-accurate YAML
//!    frontmatter (`pubDatetime` / `pubDate`, `createdAt`, `tags`, `category`, `draft`),
//!    edit existing items atomically, and refresh the compiled `.oru` archive on demand.

use crate::renderer::render_instant_dist;
use crate::workspace::{
    now_rfc3339, EntryDoc, EntryMessage, PublishConfig, Result, StudioBookDetail, StudioBookMeta,
    StudioError,
};
use chrono::{DateTime, SecondsFormat, Utc};
use oru_format::{sha256_hex, Author, LocaleEntry, Permissions, ReadingMode, TocEntry};
use oru_maker_core::{pack_dist_directory, ManifestOverride, PackOptions};
use regex::Regex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use tokio::sync::Semaphore;

const MAX_FETCH_POST_PAGES: usize = 60;
const ALLOWED_COLLECTIONS: &[&str] = &["posts", "blog", "articles", "threads", "notes", "docs"];

// ── PUBLIC DATA TYPES ────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct DiscoveredFeed {
    #[allow(dead_code)]
    pub url: String,
    /// `"posts"` | `"threads"` | `"feed"`
    pub kind: String,
    pub xml: String,
}

#[derive(Debug, Clone)]
pub struct AstroHttpProbe {
    pub site_url: String,
    pub title: String,
    pub author: String,
    pub description: String,
    pub lang: String,
    #[allow(dead_code)]
    pub dir: String,
    pub feeds: Vec<DiscoveredFeed>,
    pub item_count: usize,
    pub latest_published: Option<String>,
    pub edition: String,
    pub signature: String,
}

#[derive(Debug, Clone)]
pub struct AstroLocalProbe {
    pub project_dir: PathBuf,
    pub site_url: Option<String>,
    pub title: String,
    pub author: String,
    pub description: String,
    pub lang: String,
    #[allow(dead_code)]
    pub dir: String,
    pub media_origin: Option<String>,
    pub item_count: usize,
    pub latest_published: Option<String>,
    pub edition: String,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AstroContentItemSummary {
    pub path: String,
    pub collection: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub category: String,
    pub tags: Vec<String>,
    pub draft: bool,
    pub date: String,
    pub thread_id: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AstroContentItemDetail {
    pub summary: AstroContentItemSummary,
    pub body: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AstroProjectOverview {
    pub project_path: String,
    pub title: String,
    pub site_url: Option<String>,
    pub lang: String,
    pub dir: String,
    pub collections: Vec<String>,
    pub categories: Vec<String>,
    pub items: Vec<AstroContentItemSummary>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SaveAstroContentRequest {
    /// Existing relative path (`src/content/...`) when editing, or `None` when creating.
    #[serde(default)]
    pub path: Option<String>,
    /// Target collection: `"posts"`, `"threads"`, `"blog"`, etc.
    #[serde(default = "default_posts_collection")]
    pub collection: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub date: Option<String>,
    pub body: String,
    #[serde(default = "default_true")]
    pub refresh_oru: bool,
}

fn default_posts_collection() -> String {
    "posts".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone)]
struct FeedItem {
    title: String,
    link: String,
    description: String,
    content_html: String,
    pub_date: Option<String>,
    categories: Vec<String>,
    author: String,
}

#[derive(Debug, Clone)]
struct ParsedFeed {
    title: String,
    description: String,
    lang: Option<String>,
    items: Vec<FeedItem>,
}

// ── LOCAL ASTRO PROJECT DETECTION & PROBING ──────────────────────────────────

pub fn is_local_astro_project(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let has_content = dir.join("src").join("content").is_dir();
    let has_astro_cfg = ["astro.config.mjs", "astro.config.ts", "astro.config.js", "astro.config.cjs"]
        .iter()
        .any(|f| dir.join(f).is_file());
    let has_varen_cfg = dir.join("varen.config.json").is_file();
    has_content && (has_astro_cfg || has_varen_cfg)
}

#[derive(Debug, Clone, Default)]
struct LocalAstroMeta {
    title: String,
    author: String,
    description: String,
    lang: String,
    dir: String,
    site_url: Option<String>,
    media_origin: Option<String>,
}

fn read_local_astro_meta(dir: &Path) -> LocalAstroMeta {
    let mut meta = LocalAstroMeta {
        title: dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Astro Site")
            .to_string(),
        author: String::new(),
        description: String::new(),
        lang: "en".to_string(),
        dir: "ltr".to_string(),
        site_url: None,
        media_origin: None,
    };

    // Prefer `varen.config.json` when present (exact metadata for seyalcraft-fa / seyalcraft-en / Varen-Astrocore).
    let varen_json = dir.join("varen.config.json");
    if let Ok(raw) = std::fs::read_to_string(&varen_json) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(s) = v.get("siteTitle").and_then(|x| x.as_str()).filter(|s| !s.trim().is_empty()) {
                meta.title = s.trim().to_string();
            }
            if let Some(s) = v.get("siteAuthor").and_then(|x| x.as_str()).filter(|s| !s.trim().is_empty()) {
                meta.author = s.trim().to_string();
            }
            if let Some(s) = v.get("siteDescription").and_then(|x| x.as_str()).filter(|s| !s.trim().is_empty()) {
                meta.description = s.trim().to_string();
            }
            if let Some(s) = v.get("siteLanguage").and_then(|x| x.as_str()).filter(|s| !s.trim().is_empty()) {
                meta.lang = s.trim().to_string();
            }
            if let Some(s) = v.get("siteDirection").and_then(|x| x.as_str()).filter(|s| !s.trim().is_empty()) {
                meta.dir = s.trim().to_ascii_lowercase();
            } else if is_rtl_lang(&meta.lang) {
                meta.dir = "rtl".to_string();
            }
            if let Some(s) = v.get("siteUrl").and_then(|x| x.as_str()).filter(|s| s.starts_with("http")) {
                meta.site_url = Some(s.trim().to_string());
            }
            if let Some(s) = v
                .get("eventsPublicBaseUrl")
                .and_then(|x| x.as_str())
                .and_then(extract_origin)
            {
                meta.media_origin = Some(s);
            }
        }
    } else if let Ok(raw) = std::fs::read_to_string(dir.join("package.json")) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(s) = v.get("name").and_then(|x| x.as_str()).filter(|s| !s.trim().is_empty()) {
                meta.title = s.trim().to_string();
            }
            if let Some(s) = v.get("description").and_then(|x| x.as_str()).filter(|s| !s.trim().is_empty()) {
                meta.description = s.trim().to_string();
            }
        }
    }

    meta
}

pub fn probe_local_astro_project(dir: &Path) -> Result<AstroLocalProbe> {
    if !is_local_astro_project(dir) {
        return Err(StudioError::Publish(format!(
            "Directory '{}' is not an Astro project (expected astro.config.* or varen.config.json with src/content/)",
            dir.display()
        )));
    }
    let meta = read_local_astro_meta(dir);
    let items = scan_local_astro_items(dir, false)?;
    let mut sig_buf = String::new();
    sig_buf.push_str(&meta.title);
    sig_buf.push('|');
    sig_buf.push_str(&meta.description);
    sig_buf.push('\n');

    let mut latest: Option<String> = None;
    for (summary, body) in &items {
        sig_buf.push_str(&summary.path);
        sig_buf.push('|');
        sig_buf.push_str(&summary.title);
        sig_buf.push('|');
        sig_buf.push_str(&summary.date);
        sig_buf.push('|');
        sig_buf.push_str(&sha256_hex(body.as_bytes()));
        sig_buf.push('\n');
        if !summary.date.is_empty()
            && latest
                .as_deref()
                .map(|cur| summary.date.as_str() > cur)
                .unwrap_or(true)
        {
            latest = Some(summary.date.clone());
        }
    }

    let signature = sha256_hex(sig_buf.as_bytes());
    let edition = format_site_edition(latest.as_deref(), items.len(), &signature);
    Ok(AstroLocalProbe {
        project_dir: dir.to_path_buf(),
        site_url: meta.site_url,
        title: meta.title,
        author: meta.author,
        description: meta.description,
        lang: meta.lang,
        dir: meta.dir,
        media_origin: meta.media_origin,
        item_count: items.len(),
        latest_published: latest,
        edition,
        signature,
    })
}

/// Compiles a local Astro project's published content into a read-only `.oru` archive at `dest_path`.
pub fn build_local_astro_project_oru(probe: &AstroLocalProbe, dest_path: &Path) -> Result<usize> {
    let items = scan_local_astro_items(&probe.project_dir, false)?;
    let mut entries = Vec::new();
    let mut thread_messages = Vec::new();
    let mut folders = BTreeSet::new();
    let mut allowed_origins = BTreeSet::new();

    if let Some(ref origin) = probe.site_url.as_deref().and_then(extract_origin) {
        allowed_origins.insert(origin.clone());
    }
    if let Some(ref media_origin) = probe.media_origin {
        allowed_origins.insert(media_origin.clone());
    }

    let mut post_count = 0usize;
    let mut thread_count = 0usize;

    for (summary, body) in &items {
        collect_origins_from_text(body, &mut allowed_origins);
        if summary.collection == "threads" {
            thread_count += 1;
            let mut msg_body = body.trim().to_string();
            if !summary.tags.is_empty() {
                let tag_line = summary
                    .tags
                    .iter()
                    .map(|t| format!("#{t}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                if !msg_body.is_empty() {
                    msg_body.push_str("\n\n");
                }
                msg_body.push_str(&tag_line);
            }
            let ts = normalize_iso_or_now(&summary.date);
            thread_messages.push(EntryMessage {
                id: format!("thr-{}", summary.slug),
                kind: "text".to_string(),
                body: msg_body,
                media_url: None,
                media_name: None,
                pinned: false,
                starred: false,
                reply_to: None,
                audio_duration_ms: None,
                attachments: Vec::new(),
                created_at: ts.clone(),
                updated_at: ts,
                scheduled_for: None,
            });
            continue;
        }

        post_count += 1;
        let folder = if !summary.category.trim().is_empty() {
            summary.category.trim().to_string()
        } else {
            "Posts".to_string()
        };
        folders.insert(folder.clone());

        let ts = normalize_iso_or_now(&summary.date);
        let mut full_md = String::new();
        if !summary.description.trim().is_empty() {
            full_md.push_str(&format!("> {}\n\n", summary.description.trim()));
        }
        full_md.push_str(body.trim());
        if let Some(ref site_url) = probe.site_url {
            let clean_site = site_url.trim_end_matches('/');
            let live_link = format!("{clean_site}/{}/{}/", summary.collection, summary.slug);
            full_md.push_str(&format!("\n\n---\n🔗 [Open on live site]({live_link})"));
        }

        let slug = unique_topic_slug(&summary.collection, &summary.slug, entries.len());
        entries.push(EntryDoc {
            slug,
            title: if summary.title.is_empty() {
                summary.slug.clone()
            } else {
                summary.title.clone()
            },
            locale: probe.lang.clone(),
            pinned: false,
            icon: "📝".to_string(),
            folder: Some(folder),
            parent_slug: None,
            color: None,
            archived: false,
            order: None,
            tags: summary.tags.clone(),
            messages: vec![EntryMessage {
                id: format!("post-{}", summary.slug),
                kind: "text".to_string(),
                body: full_md,
                media_url: None,
                media_name: None,
                pinned: false,
                starred: false,
                reply_to: None,
                audio_duration_ms: None,
                attachments: Vec::new(),
                created_at: ts.clone(),
                updated_at: ts.clone(),
                scheduled_for: None,
            }],
            created_at: ts.clone(),
            updated_at: ts,
        });
    }

    // Sort posts newest-first by updated_at
    entries.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));

    // Add chronological Threads stream topic if threads exist.
    if !thread_messages.is_empty() {
        thread_messages.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        let last_ts = thread_messages
            .last()
            .map(|m| m.created_at.clone())
            .unwrap_or_else(now_rfc3339);
        folders.insert("Threads".to_string());
        entries.insert(
            0,
            EntryDoc {
                slug: "threads".to_string(),
                title: if probe.lang.starts_with("fa") {
                    "رشته‌ها".to_string()
                } else {
                    "Threads".to_string()
                },
                locale: probe.lang.clone(),
                pinned: true,
                icon: "🧵".to_string(),
                folder: Some("Threads".to_string()),
                parent_slug: None,
                color: None,
                archived: false,
                order: Some(1),
                tags: vec!["threads".to_string()],
                messages: thread_messages,
                created_at: last_ts.clone(),
                updated_at: last_ts,
            },
        );
    }

    // Add pinned Overview topic at the very top.
    entries.insert(
        0,
        build_overview_entry(
            &probe.title,
            &probe.description,
            probe.site_url.as_deref(),
            &probe.lang,
            post_count,
            thread_count,
            probe.latest_published.as_deref(),
        ),
    );

    compile_entries_to_oru(
        &probe.title,
        &probe.author,
        &probe.description,
        &probe.lang,
        &probe.edition,
        folders.into_iter().collect(),
        allowed_origins.into_iter().collect(),
        entries,
        dest_path,
    )
}

// ── LIVE HTTP ASTRO STATIC WEBSITE PROBING & INGESTION ───────────────────────

/// Probes an HTTP(S) URL as a static Astro / RSS / Atom website.
pub async fn probe_http_astro_site(
    client: &Client,
    url: &str,
    content_type: &str,
    initial_bytes: &[u8],
) -> Result<AstroHttpProbe> {
    let body_text = String::from_utf8_lossy(initial_bytes).to_string();
    let trimmed = body_text.trim_start();
    let looks_xml = content_type.contains("xml")
        || content_type.contains("rss")
        || content_type.contains("atom")
        || trimmed.starts_with("<?xml")
        || trimmed.starts_with("<rss")
        || trimmed.starts_with("<feed");

    let mut feeds: Vec<DiscoveredFeed> = Vec::new();
    let mut site_url = url.to_string();
    let mut title = String::new();
    let mut author = String::new();
    let mut description = String::new();
    let mut lang = String::new();
    let mut dir = String::new();

    if looks_xml {
        let parsed = parse_rss_or_atom_xml(&body_text).ok_or_else(|| {
            StudioError::Publish(format!(
                "URL '{url}' returned XML, but it is not a valid RSS or Atom feed"
            ))
        })?;
        title = parsed.title;
        description = parsed.description;
        if let Some(l) = parsed.lang {
            lang = l;
        }
        if let Some(origin) = extract_origin(url) {
            site_url = format!("{origin}/");
        }
        let kind = if url.to_ascii_lowercase().contains("thread") {
            "threads"
        } else {
            "posts"
        };
        feeds.push(DiscoveredFeed {
            url: url.to_string(),
            kind: kind.to_string(),
            xml: body_text,
        });
    } else if content_type.contains("text/html") || trimmed.to_ascii_lowercase().contains("<html") || trimmed.starts_with("<!doctype") {
        let html_meta = extract_html_site_meta(&body_text, url);
        title = html_meta.title;
        description = html_meta.description;
        lang = html_meta.lang;
        dir = html_meta.dir;
        if let Some(origin) = extract_origin(url) {
            site_url = format!("{origin}/");
        }

        // Collect candidate feed URLs: HTML `<link rel="alternate">` first, then standard Astro / Varen paths.
        let mut candidate_urls: Vec<(String, String)> = Vec::new();
        let mut seen = HashSet::new();
        for link_url in html_meta.feed_links {
            if seen.insert(link_url.clone()) {
                let kind = if link_url.to_ascii_lowercase().contains("thread") {
                    "threads"
                } else {
                    "posts"
                };
                candidate_urls.push((link_url, kind.to_string()));
            }
        }
        if let Some(origin) = extract_origin(url) {
            for (suffix, kind) in [
                ("/rss.xml", "posts"),
                ("/threads.xml", "threads"),
                ("/feed.xml", "feed"),
                ("/atom.xml", "feed"),
            ] {
                let full = format!("{origin}{suffix}");
                if seen.insert(full.clone()) {
                    candidate_urls.push((full, kind.to_string()));
                }
            }
        }

        let mut seen_xml_hashes = HashSet::new();
        for (feed_url, kind) in candidate_urls {
            // Skip redundant fallback feeds if we already found a posts feed and this is a generic `/feed.xml` or `/atom.xml`.
            if kind == "feed" && feeds.iter().any(|f| f.kind == "posts") {
                continue;
            }
            if let Ok(resp) = client.get(&feed_url).send().await {
                if !resp.status().is_success() {
                    continue;
                }
                if let Ok(xml) = resp.text().await {
                    if parse_rss_or_atom_xml(&xml).is_some() {
                        let h = sha256_hex(xml.as_bytes());
                        if seen_xml_hashes.insert(h) {
                            feeds.push(DiscoveredFeed {
                                url: feed_url,
                                kind,
                                xml,
                            });
                        }
                    }
                }
            }
        }
    }

    if feeds.is_empty() {
        return Err(StudioError::Publish(format!(
            "URL '{url}' is not a valid Oru feed, .oru archive, or Astro/RSS website (no RSS/Atom feed found at /rss.xml, /feed.xml, or <link rel=\"alternate\">)"
        )));
    }

    // Aggregate items across discovered feeds to build metadata + deterministic signature.
    let mut sig_buf = String::new();
    let mut item_count = 0usize;
    let mut latest: Option<String> = None;

    for f in &feeds {
        if let Some(parsed) = parse_rss_or_atom_xml(&f.xml) {
            if title.is_empty() && !parsed.title.is_empty() {
                title = parsed.title.clone();
            }
            if description.is_empty() && !parsed.description.is_empty() {
                description = parsed.description.clone();
            }
            if lang.is_empty() {
                if let Some(l) = parsed.lang {
                    lang = l;
                }
            }
            for item in &parsed.items {
                if author.is_empty() && !item.author.is_empty() {
                    author = item.author.clone();
                }
                item_count += 1;
                let norm_date = item
                    .pub_date
                    .as_deref()
                    .and_then(parse_any_date_to_rfc3339)
                    .unwrap_or_default();
                if !norm_date.is_empty()
                    && latest
                        .as_deref()
                        .map(|cur| norm_date.as_str() > cur)
                        .unwrap_or(true)
                {
                    latest = Some(norm_date.clone());
                }
                sig_buf.push_str(&f.kind);
                sig_buf.push('|');
                sig_buf.push_str(&item.link);
                sig_buf.push('|');
                sig_buf.push_str(&item.title);
                sig_buf.push('|');
                sig_buf.push_str(&norm_date);
                sig_buf.push('|');
                sig_buf.push_str(&sha256_hex(item.content_html.as_bytes()));
                sig_buf.push('\n');
            }
        }
    }

    if lang.is_empty() {
        lang = if contains_persian_or_arabic(&title) || contains_persian_or_arabic(&description) {
            "fa".to_string()
        } else {
            "en".to_string()
        };
    }
    if dir.is_empty() {
        dir = if is_rtl_lang(&lang) {
            "rtl".to_string()
        } else {
            "ltr".to_string()
        };
    }
    if title.is_empty() {
        title = site_url
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_string();
    }

    let signature = sha256_hex(sig_buf.as_bytes());
    let edition = format_site_edition(latest.as_deref(), item_count, &signature);

    Ok(AstroHttpProbe {
        site_url,
        title,
        author,
        description,
        lang,
        dir,
        feeds,
        item_count,
        latest_published: latest,
        edition,
        signature,
    })
}

/// Downloads article pages when needed and compiles a live Astro/RSS website into a `.oru` archive.
pub async fn build_http_astro_site_oru(
    client: &Client,
    probe: &AstroHttpProbe,
    dest_path: &Path,
) -> Result<(usize, u64)> {
    let mut post_items: Vec<FeedItem> = Vec::new();
    let mut thread_items: Vec<FeedItem> = Vec::new();
    let mut seen_links = HashSet::new();

    for feed in &probe.feeds {
        let Some(parsed) = parse_rss_or_atom_xml(&feed.xml) else {
            continue;
        };
        for mut item in parsed.items {
            item.link = resolve_url(&probe.site_url, &item.link);
            if !item.link.is_empty() && !seen_links.insert(format!("{}::{}", feed.kind, item.link)) {
                continue;
            }
            if feed.kind == "threads" {
                thread_items.push(item);
            } else {
                post_items.push(item);
            }
        }
    }

    let mut allowed_origins = BTreeSet::new();
    if let Some(origin) = extract_origin(&probe.site_url) {
        allowed_origins.insert(origin);
    }

    // For posts that don't include full `<content:encoded>` in RSS (like Astro / Varen `rss.xml`),
    // fetch the rendered static HTML pages concurrently (bounded concurrency = 6) and extract clean article body.
    let sem = Arc::new(Semaphore::new(6));
    let mut handles = Vec::new();
    let total_downloaded_bytes = Arc::new(std::sync::atomic::AtomicU64::new(0));

    for (idx, item) in post_items.iter().enumerate() {
        let needs_fetch = idx < MAX_FETCH_POST_PAGES
            && item.content_html.trim().len() < 260
            && (item.link.starts_with("http://") || item.link.starts_with("https://"));
        if !needs_fetch {
            continue;
        }
        let c = client.clone();
        let sem_c = sem.clone();
        let bytes_c = total_downloaded_bytes.clone();
        let link = item.link.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sem_c.acquire().await.ok()?;
            let resp = c.get(&link).send().await.ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let html = resp.text().await.ok()?;
            bytes_c.fetch_add(html.len() as u64, std::sync::atomic::Ordering::Relaxed);
            let extracted = extract_article_markdown_from_html(&html, &link);
            if extracted.trim().is_empty() {
                None
            } else {
                Some((idx, extracted))
            }
        }));
    }

    let mut fetched_bodies: BTreeMap<usize, String> = BTreeMap::new();
    for h in handles {
        if let Ok(Some((idx, md))) = h.await {
            fetched_bodies.insert(idx, md);
        }
    }

    let mut entries: Vec<EntryDoc> = Vec::new();
    let mut folders = BTreeSet::new();

    for (idx, item) in post_items.iter().enumerate() {
        let ts = item
            .pub_date
            .as_deref()
            .and_then(parse_any_date_to_rfc3339)
            .unwrap_or_else(now_rfc3339);

        let body_md = if let Some(fetched) = fetched_bodies.get(&idx) {
            fetched.clone()
        } else if !item.content_html.trim().is_empty() {
            html_fragment_to_markdown(&item.content_html, &probe.site_url)
        } else {
            html_fragment_to_markdown(&item.description, &probe.site_url)
        };

        collect_origins_from_text(&body_md, &mut allowed_origins);

        let mut full_md = String::new();
        if !item.description.trim().is_empty() {
            let clean_desc = strip_html_tags(&item.description).trim().to_string();
            if !clean_desc.is_empty() && !body_md.starts_with(&clean_desc) {
                full_md.push_str(&format!("> {clean_desc}\n\n"));
            }
        }
        full_md.push_str(body_md.trim());
        if !item.link.is_empty() {
            full_md.push_str(&format!("\n\n---\n🔗 [Open original page]({})", item.link));
        }

        let folder = item
            .categories
            .first()
            .cloned()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Posts".to_string());
        folders.insert(folder.clone());

        let base_slug = slug_from_url_or_title(&item.link, &item.title, idx);
        let slug = unique_topic_slug("post", &base_slug, idx);

        entries.push(EntryDoc {
            slug,
            title: if item.title.trim().is_empty() {
                format!("Post {}", idx + 1)
            } else {
                item.title.trim().to_string()
            },
            locale: probe.lang.clone(),
            pinned: false,
            icon: "📝".to_string(),
            folder: Some(folder),
            parent_slug: None,
            color: None,
            archived: false,
            order: None,
            tags: item.categories.clone(),
            messages: vec![EntryMessage {
                id: format!("p-{idx}"),
                kind: "text".to_string(),
                body: full_md,
                media_url: None,
                media_name: None,
                pinned: false,
                starred: false,
                reply_to: None,
                audio_duration_ms: None,
                attachments: Vec::new(),
                created_at: ts.clone(),
                updated_at: ts.clone(),
                scheduled_for: None,
            }],
            created_at: ts.clone(),
            updated_at: ts,
        });
    }

    entries.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));

    // Threads stream topic (if `/threads.xml` was discovered)
    if !thread_items.is_empty() {
        let mut thread_msgs = Vec::new();
        for (idx, item) in thread_items.iter().enumerate() {
            let ts = item
                .pub_date
                .as_deref()
                .and_then(parse_any_date_to_rfc3339)
                .unwrap_or_else(now_rfc3339);
            let mut body_md = if !item.content_html.trim().is_empty() {
                html_fragment_to_markdown(&item.content_html, &probe.site_url)
            } else {
                html_fragment_to_markdown(&item.description, &probe.site_url)
            };
            collect_origins_from_text(&body_md, &mut allowed_origins);
            if !item.categories.is_empty() {
                let tags = item
                    .categories
                    .iter()
                    .map(|t| format!("#{t}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                body_md.push_str(&format!("\n\n{tags}"));
            }
            if !item.link.is_empty() {
                body_md.push_str(&format!("\n\n🔗 [Permalink]({})", item.link));
            }
            thread_msgs.push(EntryMessage {
                id: format!("t-{idx}"),
                kind: "text".to_string(),
                body: body_md,
                media_url: None,
                media_name: None,
                pinned: false,
                starred: false,
                reply_to: None,
                audio_duration_ms: None,
                attachments: Vec::new(),
                created_at: ts.clone(),
                updated_at: ts,
                scheduled_for: None,
            });
        }
        thread_msgs.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        let last_ts = thread_msgs
            .last()
            .map(|m| m.created_at.clone())
            .unwrap_or_else(now_rfc3339);
        folders.insert("Threads".to_string());
        entries.insert(
            0,
            EntryDoc {
                slug: "threads".to_string(),
                title: if probe.lang.starts_with("fa") {
                    "رشته‌ها".to_string()
                } else {
                    "Threads".to_string()
                },
                locale: probe.lang.clone(),
                pinned: true,
                icon: "🧵".to_string(),
                folder: Some("Threads".to_string()),
                parent_slug: None,
                color: None,
                archived: false,
                order: Some(1),
                tags: vec!["threads".to_string()],
                messages: thread_msgs,
                created_at: last_ts.clone(),
                updated_at: last_ts,
            },
        );
    }

    entries.insert(
        0,
        build_overview_entry(
            &probe.title,
            &probe.description,
            Some(&probe.site_url),
            &probe.lang,
            post_items.len(),
            thread_items.len(),
            probe.latest_published.as_deref(),
        ),
    );

    let files = compile_entries_to_oru(
        &probe.title,
        &probe.author,
        &probe.description,
        &probe.lang,
        &probe.edition,
        folders.into_iter().collect(),
        allowed_origins.into_iter().collect(),
        entries,
        dest_path,
    )?;

    let feed_bytes: u64 = probe.feeds.iter().map(|f| f.xml.len() as u64).sum();
    let total_bytes =
        feed_bytes + total_downloaded_bytes.load(std::sync::atomic::Ordering::Relaxed);
    Ok((files, total_bytes))
}

fn build_overview_entry(
    title: &str,
    description: &str,
    site_url: Option<&str>,
    lang: &str,
    post_count: usize,
    thread_count: usize,
    latest_published: Option<&str>,
) -> EntryDoc {
    let ts = latest_published
        .map(|s| s.to_string())
        .unwrap_or_else(now_rfc3339);
    let is_fa = lang.starts_with("fa");
    let mut body = format!("# {title}\n\n");
    if !description.trim().is_empty() {
        body.push_str(&format!("{}\n\n", description.trim()));
    }
    if let Some(url) = site_url {
        body.push_str(&format!(
            "🌐 **{}**: [{}]({})\n\n",
            if is_fa { "آدرس وب‌سایت" } else { "Website" },
            url,
            url
        ));
    }
    body.push_str(&format!(
        "- 📝 {}: **{}**\n",
        if is_fa { "تعداد نوشته‌ها" } else { "Posts" },
        post_count
    ));
    if thread_count > 0 {
        body.push_str(&format!(
            "- 🧵 {}: **{}**\n",
            if is_fa { "تعداد رشته‌ها" } else { "Threads" },
            thread_count
        ));
    }
    if let Some(latest) = latest_published {
        body.push_str(&format!(
            "- 🕒 {}: `{}`\n",
            if is_fa { "آخرین به‌روزرسانی" } else { "Latest update" },
            latest
        ));
    }

    EntryDoc {
        slug: "overview".to_string(),
        title: if is_fa {
            format!("🏠 {title}")
        } else {
            format!("🏠 {title}")
        },
        locale: lang.to_string(),
        pinned: true,
        icon: "🌐".to_string(),
        folder: None,
        parent_slug: None,
        color: None,
        archived: false,
        order: Some(0),
        tags: vec!["astro".to_string(), "site".to_string()],
        messages: vec![EntryMessage {
            id: "overview-1".to_string(),
            kind: "text".to_string(),
            body,
            media_url: None,
            media_name: None,
            pinned: true,
            starred: false,
            reply_to: None,
            audio_duration_ms: None,
            attachments: Vec::new(),
            created_at: ts.clone(),
            updated_at: ts.clone(),
            scheduled_for: None,
        }],
        created_at: ts.clone(),
        updated_at: ts,
    }
}

struct TempDirGuard(PathBuf);
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[allow(clippy::too_many_arguments)]
fn compile_entries_to_oru(
    title: &str,
    author: &str,
    description: &str,
    lang: &str,
    edition: &str,
    folders: Vec<String>,
    allowed_origins: Vec<String>,
    entries: Vec<EntryDoc>,
    dest_path: &Path,
) -> Result<usize> {
    let unique = format!(
        "oru-astro-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let temp_root = std::env::temp_dir().join(unique);
    let _guard = TempDirGuard(temp_root.clone());
    let book_dir = temp_root.join("astro-book");
    std::fs::create_dir_all(book_dir.join("public"))?;

    let slug = slugify_ascii(title, "astro-site");
    let default_locale = if lang.trim().is_empty() {
        "en".to_string()
    } else {
        lang.trim().to_string()
    };
    let book_author = if author.trim().is_empty() {
        title.to_string()
    } else {
        author.to_string()
    };

    let mut locales = BTreeMap::new();
    let dir_str = if is_rtl_lang(&default_locale) { "rtl" } else { "ltr" };
    let lang_label = match default_locale.as_str() {
        "fa" => "فارسی",
        "ar" => "العربية",
        "en" => "English",
        other => other,
    };
    locales.insert(
        default_locale.clone(),
        LocaleEntry {
            label: lang_label.to_string(),
            dir: dir_str.to_string(),
            entry: format!("site/{default_locale}/index.html"),
        },
    );
    let toc: Vec<TocEntry> = entries
        .iter()
        .map(|e| TocEntry {
            title: if e.pinned {
                format!("📌 {}", e.title)
            } else {
                e.title.clone()
            },
            locale: Some(e.locale.clone()),
            path: format!("site/{}/{}/index.html", e.locale, e.slug),
            children: Vec::new(),
        })
        .collect();

    let manifest_override = ManifestOverride {
        id: Some(format!("astro.{slug}")),
        title: Some(title.to_string()),
        subtitle: Some("Astro Static Website".to_string()),
        description: Some(description.to_string()),
        authors: Some(vec![Author {
            name: book_author.clone(),
            url: None,
        }]),
        license: Some("CC-BY-4.0".to_string()),
        edition: Some(edition.to_string()),
        default_locale: Some(default_locale.clone()),
        reading_mode: Some(ReadingMode::default()),
        entry: Some(format!("site/{default_locale}/index.html")),
        cover: None,
        locales: Some(locales),
        toc: Some(toc),
        subscription: None,
        permissions: Some(Permissions {
            network: allowed_origins.clone(),
        }),
    };
    std::fs::write(
        book_dir.join("oru.manifest.json"),
        serde_json::to_vec_pretty(&manifest_override)?,
    )?;

    let book = StudioBookDetail {
        meta: StudioBookMeta {
            slug: slug.clone(),
            id: format!("astro.{slug}"),
            title: title.to_string(),
            subtitle: "Astro Static Website".to_string(),
            description: description.to_string(),
            author: book_author,
            edition: edition.to_string(),
            default_locale,
            accent_color: "#6366f1".to_string(),
            reading_mode: ReadingMode::default(),
            allowed_origins: allowed_origins.clone(),
            folders,
            publish: PublishConfig::default(),
            updated_at: now_rfc3339(),
        },
        path: book_dir.clone(),
        entries,
        media: Vec::new(),
        has_built_oru: false,
    };

    let dist_dir = render_instant_dist(&book, false)?;
    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp_oru = dest_path.with_extension("oru.astro.tmp");
    let pack_opts = PackOptions {
        project_dir: book_dir.clone(),
        output_oru: tmp_oru.clone(),
        skip_build: true,
        single_html_out: None,
        allow_origins: allowed_origins,
        deterministic_timestamp: None,
    };
    let pack = pack_dist_directory(&book_dir, &dist_dir, &pack_opts)?;
    if dest_path.exists() {
        let _ = std::fs::remove_file(dest_path);
    }
    std::fs::rename(&tmp_oru, dest_path)?;
    Ok(pack.audit.file_count)
}

// ── LIGHTWEIGHT ASTRO ADMIN CONTENT MANAGER (LOCAL PROJECTS) ─────────────────

pub fn read_astro_project_overview(project_dir: &Path) -> Result<AstroProjectOverview> {
    if !is_local_astro_project(project_dir) {
        return Err(StudioError::Publish(format!(
            "Not a valid Astro project directory: {}",
            project_dir.display()
        )));
    }
    let meta = read_local_astro_meta(project_dir);
    let content_dir = project_dir.join("src").join("content");
    let mut collections = Vec::new();
    for col in ALLOWED_COLLECTIONS {
        if content_dir.join(col).is_dir() {
            collections.push((*col).to_string());
        }
    }
    if collections.is_empty() {
        collections.push("posts".to_string());
    }

    let raw_items = scan_local_astro_items(project_dir, true)?;
    let mut categories = BTreeSet::new();
    let mut items = Vec::with_capacity(raw_items.len());
    for (summary, _) in raw_items {
        if !summary.category.trim().is_empty() {
            categories.insert(summary.category.trim().to_string());
        }
        items.push(summary);
    }

    Ok(AstroProjectOverview {
        project_path: project_dir.display().to_string(),
        title: meta.title,
        site_url: meta.site_url,
        lang: meta.lang,
        dir: meta.dir,
        collections,
        categories: categories.into_iter().collect(),
        items,
    })
}

pub fn read_astro_content_item(
    project_dir: &Path,
    rel_path: &str,
) -> Result<AstroContentItemDetail> {
    let abs = resolve_safe_content_file(project_dir, rel_path)?;
    let raw = std::fs::read_to_string(&abs)?;
    let (summary, body) = parse_local_content_file(project_dir, &abs, &raw)?;
    Ok(AstroContentItemDetail { summary, body })
}

pub fn save_astro_content_item(
    project_dir: &Path,
    req: &SaveAstroContentRequest,
) -> Result<AstroContentItemSummary> {
    if !is_local_astro_project(project_dir) {
        return Err(StudioError::Publish(format!(
            "Not a valid Astro project directory: {}",
            project_dir.display()
        )));
    }
    let collection = req.collection.trim().to_ascii_lowercase();
    if !ALLOWED_COLLECTIONS.contains(&collection.as_str()) {
        return Err(StudioError::InvalidName(format!(
            "Unsupported Astro content collection '{collection}'"
        )));
    }

    let col_dir = project_dir.join("src").join("content").join(&collection);
    std::fs::create_dir_all(&col_dir)?;

    let (target_abs, existing_thread_id) = if let Some(ref rel) = req.path {
        if !rel.trim().is_empty() {
            let abs = resolve_safe_content_file(project_dir, rel)?;
            let old_tid = std::fs::read_to_string(&abs)
                .ok()
                .and_then(|r| {
                    let (fm, _) = split_frontmatter(&r);
                    fm_get_string(fm, "id").and_then(|v| v.parse::<u64>().ok())
                });
            (abs, old_tid)
        } else {
            create_new_content_target(&col_dir, &collection, req)?
        }
    } else {
        create_new_content_target(&col_dir, &collection, req)?
    };

    // Detect date key convention (`pubDatetime` vs `pubDate`) from existing collection files.
    let uses_pub_date = collection != "threads" && detect_uses_pub_date(&col_dir);
    let iso_date = req
        .date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(parse_any_date_to_rfc3339)
        .unwrap_or_else(now_rfc3339);

    let mut fm = String::from("---\n");
    if collection == "threads" {
        let tid = existing_thread_id.unwrap_or_else(|| next_thread_id(&col_dir));
        fm.push_str(&format!("id: {tid}\n"));
        fm.push_str(&format!("createdAt: {iso_date}\n"));
        if req.draft {
            fm.push_str("draft: true\n");
        }
        if !req.tags.is_empty() {
            fm.push_str("tags:\n");
            for t in &req.tags {
                let clean = t.trim();
                if !clean.is_empty() {
                    fm.push_str(&format!("  - {}\n", yaml_scalar(clean)));
                }
            }
        }
    } else {
        let title = req.title.trim();
        if title.is_empty() {
            return Err(StudioError::InvalidName("Post title cannot be empty".into()));
        }
        if !req.category.trim().is_empty() {
            fm.push_str(&format!("category: {}\n", yaml_quoted(req.category.trim())));
        }
        fm.push_str(&format!("title: {}\n", yaml_quoted(title)));
        let desc = if req.description.trim().is_empty() {
            title
        } else {
            req.description.trim()
        };
        fm.push_str(&format!("description: {}\n", yaml_quoted(desc)));
        if uses_pub_date {
            fm.push_str(&format!("pubDate: {iso_date}\n"));
        } else {
            fm.push_str(&format!("pubDatetime: {iso_date}\n"));
        }
        if req.draft {
            fm.push_str("draft: true\n");
        }
        if !req.tags.is_empty() {
            fm.push_str("tags:\n");
            for t in &req.tags {
                let clean = t.trim();
                if !clean.is_empty() {
                    fm.push_str(&format!("  - {}\n", yaml_scalar(clean)));
                }
            }
        }
    }
    fm.push_str("---\n\n");
    fm.push_str(req.body.trim_end());
    fm.push('\n');

    // Atomic write inside the collection directory.
    let tmp = target_abs.with_extension("oru-tmp");
    std::fs::write(&tmp, &fm)?;
    std::fs::rename(&tmp, &target_abs)?;

    let (summary, _) = parse_local_content_file(project_dir, &target_abs, &fm)?;
    Ok(summary)
}

pub fn delete_astro_content_item(project_dir: &Path, rel_path: &str) -> Result<()> {
    let abs = resolve_safe_content_file(project_dir, rel_path)?;
    if !abs.is_file() {
        return Err(StudioError::EntryNotFound(rel_path.to_string()));
    }
    std::fs::remove_file(abs)?;
    Ok(())
}

fn create_new_content_target(
    col_dir: &Path,
    collection: &str,
    req: &SaveAstroContentRequest,
) -> Result<(PathBuf, Option<u64>)> {
    if collection == "threads" {
        let tid = next_thread_id(col_dir);
        return Ok((col_dir.join(format!("{tid}.mdx")), Some(tid)));
    }
    let raw_slug = if !req.slug.trim().is_empty() {
        req.slug.trim().to_string()
    } else {
        slugify_unicode(req.title.trim())
    };
    if raw_slug.is_empty() {
        return Err(StudioError::InvalidName(
            "Could not derive a valid filename slug from the title".into(),
        ));
    }
    let ext = detect_default_extension(col_dir);
    let mut candidate = col_dir.join(format!("{raw_slug}.{ext}"));
    let mut suffix = 2usize;
    while candidate.exists() {
        candidate = col_dir.join(format!("{raw_slug}-{suffix}.{ext}"));
        suffix += 1;
    }
    Ok((candidate, None))
}

fn resolve_safe_content_file(project_dir: &Path, rel_path: &str) -> Result<PathBuf> {
    let norm = rel_path.trim().replace('\\', "/");
    if norm.is_empty() || norm.contains('\0') {
        return Err(StudioError::InvalidName("Invalid content path".into()));
    }
    let parts: Vec<&str> = norm.split('/').collect();
    if parts.len() < 4
        || parts[0] != "src"
        || parts[1] != "content"
        || !ALLOWED_COLLECTIONS.contains(&parts[2])
        || parts.iter().any(|p| p.is_empty() || *p == "." || *p == "..")
    {
        return Err(StudioError::InvalidName(format!(
            "Content path must be inside src/content/<collection>/: {rel_path}"
        )));
    }
    let lower = norm.to_ascii_lowercase();
    if !lower.ends_with(".md") && !lower.ends_with(".mdx") {
        return Err(StudioError::InvalidName(
            "Only .md and .mdx content files are editable".into(),
        ));
    }
    let content_root = project_dir.join("src").join("content");
    let mut abs = project_dir.to_path_buf();
    for p in parts {
        abs.push(p);
    }
    if abs.is_symlink() {
        return Err(StudioError::InvalidName("Symlinked content files are rejected".into()));
    }
    let canon_root = std::fs::canonicalize(&content_root)?;
    let canon_parent = std::fs::canonicalize(
        abs.parent()
            .ok_or_else(|| StudioError::InvalidName("Invalid parent directory".into()))?,
    )?;
    if !canon_parent.starts_with(&canon_root) {
        return Err(StudioError::InvalidName("Path escapes src/content".into()));
    }
    Ok(abs)
}

fn scan_local_astro_items(
    project_dir: &Path,
    include_drafts: bool,
) -> Result<Vec<(AstroContentItemSummary, String)>> {
    let content_root = project_dir.join("src").join("content");
    let mut out = Vec::new();
    for col in ALLOWED_COLLECTIONS {
        let dir = content_root.join(col);
        if !dir.is_dir() {
            continue;
        }
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                if !p.is_file() || p.is_symlink() {
                    return false;
                }
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if name.starts_with('_') {
                    return false;
                }
                let ext = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                ext == "md" || ext == "mdx"
            })
            .collect();
        files.sort();
        for file in files {
            if let Ok(raw) = std::fs::read_to_string(&file) {
                if let Ok((summary, body)) = parse_local_content_file(project_dir, &file, &raw) {
                    if include_drafts || !summary.draft {
                        out.push((summary, body));
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| b.0.date.cmp(&a.0.date).then_with(|| a.0.path.cmp(&b.0.path)));
    Ok(out)
}

fn parse_local_content_file(
    project_dir: &Path,
    abs: &Path,
    raw: &str,
) -> Result<(AstroContentItemSummary, String)> {
    let rel = abs
        .strip_prefix(project_dir)
        .unwrap_or(abs)
        .to_string_lossy()
        .replace('\\', "/");
    let parts: Vec<&str> = rel.split('/').collect();
    let collection = parts.get(2).copied().unwrap_or("posts").to_string();
    let slug = abs
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("note")
        .to_string();

    let (fm, body) = split_frontmatter(raw);
    let title = fm_get_string(fm, "title").unwrap_or_else(|| {
        if collection == "threads" {
            let preview: String = body.trim().chars().take(64).collect();
            if preview.is_empty() {
                format!("Thread #{slug}")
            } else {
                preview.replace('\n', " ")
            }
        } else {
            slug.clone()
        }
    });
    let description = fm_get_string(fm, "description").unwrap_or_default();
    let category = fm_get_string(fm, "category").unwrap_or_default();
    let tags = fm_get_list(fm, "tags");
    let draft = fm_get_string(fm, "draft")
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let thread_id = fm_get_string(fm, "id").and_then(|v| v.parse::<u64>().ok());
    let date_raw = fm_get_string(fm, "modDatetime")
        .or_else(|| fm_get_string(fm, "pubDatetime"))
        .or_else(|| fm_get_string(fm, "createdAt"))
        .or_else(|| fm_get_string(fm, "pubDate"))
        .or_else(|| fm_get_string(fm, "date"))
        .unwrap_or_default();
    let date = parse_any_date_to_rfc3339(&date_raw).unwrap_or(date_raw);

    Ok((
        AstroContentItemSummary {
            path: rel,
            collection,
            slug,
            title,
            description,
            category,
            tags,
            draft,
            date,
            thread_id,
        },
        body.trim().to_string(),
    ))
}

fn next_thread_id(col_dir: &Path) -> u64 {
    let mut max_id = 0u64;
    if let Ok(rd) = std::fs::read_dir(col_dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                if let Ok(n) = stem.parse::<u64>() {
                    max_id = max_id.max(n);
                }
            }
        }
    }
    max_id + 1
}

fn detect_default_extension(col_dir: &Path) -> &'static str {
    let mut mdx = 0usize;
    let mut md = 0usize;
    if let Ok(rd) = std::fs::read_dir(col_dir) {
        for entry in rd.flatten() {
            let ext = entry
                .path()
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext == "mdx" {
                mdx += 1;
            } else if ext == "md" {
                md += 1;
            }
        }
    }
    if mdx > md { "mdx" } else { "md" }
}

fn detect_uses_pub_date(col_dir: &Path) -> bool {
    if let Ok(rd) = std::fs::read_dir(col_dir) {
        for entry in rd.flatten().take(10) {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            if let Ok(raw) = std::fs::read_to_string(&p) {
                let (fm, _) = split_frontmatter(&raw);
                if fm_get_string(fm, "pubDatetime").is_some() {
                    return false;
                }
                if fm_get_string(fm, "pubDate").is_some() {
                    return true;
                }
            }
        }
    }
    false
}

// ── FRONTMATTER PARSING HELPERS ──────────────────────────────────────────────

fn split_frontmatter(raw: &str) -> (&str, &str) {
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    if let Some(rest) = trimmed.strip_prefix("---\n").or_else(|| trimmed.strip_prefix("---\r\n")) {
        if let Some(idx) = rest.find("\n---") {
            let fm = &rest[..idx];
            let after = &rest[idx + 4..];
            let body = after
                .strip_prefix("\r\n")
                .or_else(|| after.strip_prefix('\n'))
                .unwrap_or(after);
            return (fm, body);
        }
    }
    ("", trimmed)
}

fn fm_get_string(fm: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}:");
    for line in fm.lines() {
        if let Some(val) = line.strip_prefix(&prefix) {
            let v = val.trim();
            if v.is_empty() || v == "null" || v == "~" {
                return None;
            }
            if v.starts_with('"') && v.ends_with('"') && v.len() >= 2 {
                if let Ok(parsed) = serde_json::from_str::<String>(v) {
                    return Some(parsed);
                }
                return Some(v[1..v.len() - 1].to_string());
            }
            if v.starts_with('\'') && v.ends_with('\'') && v.len() >= 2 {
                return Some(v[1..v.len() - 1].replace("''", "'"));
            }
            return Some(v.to_string());
        }
    }
    None
}

fn fm_get_list(fm: &str, key: &str) -> Vec<String> {
    let prefix = format!("{key}:");
    let lines: Vec<&str> = fm.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if let Some(rest) = line.strip_prefix(&prefix) {
            let trimmed = rest.trim();
            // Inline YAML array: `tags: [a, b, "c"]`
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                return trimmed[1..trimmed.len() - 1]
                    .split(',')
                    .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            // Block YAML list: lines starting with `  - `
            let mut out = Vec::new();
            for next in lines.iter().skip(i + 1) {
                let t = next.trim_start();
                if let Some(item) = t.strip_prefix("- ") {
                    let clean = item.trim().trim_matches('"').trim_matches('\'').to_string();
                    if !clean.is_empty() {
                        out.push(clean);
                    }
                } else if !next.trim().is_empty() && !next.starts_with(' ') && !next.starts_with('\t') {
                    break;
                }
            }
            return out;
        }
    }
    Vec::new()
}

fn yaml_quoted(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| format!("\"{}\"", s.replace('"', "\\\"")))
}

fn yaml_scalar(s: &str) -> String {
    if s.contains(':') || s.contains('#') || s.contains('"') || s.contains('\'') || s.starts_with('-') {
        yaml_quoted(s)
    } else {
        s.to_string()
    }
}

// ── RSS 2.0 / ATOM XML & HTML EXTRACTION HELPERS ─────────────────────────────

struct HtmlSiteMeta {
    title: String,
    description: String,
    lang: String,
    dir: String,
    feed_links: Vec<String>,
}

fn extract_html_site_meta(html: &str, base_url: &str) -> HtmlSiteMeta {
    static TITLE_RE: OnceLock<Regex> = OnceLock::new();
    static HTML_TAG_RE: OnceLock<Regex> = OnceLock::new();
    static META_DESC_RE: OnceLock<Regex> = OnceLock::new();
    static LINK_TAG_RE: OnceLock<Regex> = OnceLock::new();

    let title_re = TITLE_RE.get_or_init(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap());
    let html_tag_re = HTML_TAG_RE.get_or_init(|| Regex::new(r"(?is)<html\b([^>]*)>").unwrap());
    let meta_desc_re = META_DESC_RE.get_or_init(|| Regex::new(r"(?is)<meta\b([^>]+)>").unwrap());
    let link_tag_re = LINK_TAG_RE.get_or_init(|| Regex::new(r"(?is)<link\b([^>]+)>").unwrap());

    let title = title_re
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| unescape_xml_entities(m.as_str()).trim().to_string())
        .unwrap_or_default();

    let mut lang = String::new();
    let mut dir = String::new();
    if let Some(attrs) = html_tag_re.captures(html).and_then(|c| c.get(1)) {
        let a = attrs.as_str();
        if let Some(v) = extract_attr(a, "lang") {
            lang = v;
        }
        if let Some(v) = extract_attr(a, "dir") {
            dir = v.to_ascii_lowercase();
        }
    }

    let mut description = String::new();
    for cap in meta_desc_re.captures_iter(html) {
        if let Some(attrs) = cap.get(1) {
            let a = attrs.as_str();
            let name = extract_attr(a, "name")
                .or_else(|| extract_attr(a, "property"))
                .unwrap_or_default()
                .to_ascii_lowercase();
            if name == "description" || name == "og:description" {
                if let Some(content) = extract_attr(a, "content") {
                    if !content.trim().is_empty() {
                        description = unescape_xml_entities(&content).trim().to_string();
                        if name == "description" {
                            break;
                        }
                    }
                }
            }
        }
    }

    let mut feed_links = Vec::new();
    for cap in link_tag_re.captures_iter(html) {
        if let Some(attrs) = cap.get(1) {
            let a = attrs.as_str();
            let rel = extract_attr(a, "rel").unwrap_or_default().to_ascii_lowercase();
            let typ = extract_attr(a, "type").unwrap_or_default().to_ascii_lowercase();
            if rel.contains("alternate")
                && (typ.contains("rss") || typ.contains("atom") || typ.contains("xml"))
            {
                if let Some(href) = extract_attr(a, "href") {
                    let resolved = resolve_url(base_url, &href);
                    if !resolved.is_empty() {
                        feed_links.push(resolved);
                    }
                }
            }
        }
    }

    HtmlSiteMeta {
        title,
        description,
        lang,
        dir,
        feed_links,
    }
}

fn parse_rss_or_atom_xml(xml: &str) -> Option<ParsedFeed> {
    static ITEM_RE: OnceLock<Regex> = OnceLock::new();
    static ENTRY_RE: OnceLock<Regex> = OnceLock::new();

    let is_rss = xml.contains("<rss") || xml.contains("<channel>");
    let is_atom = xml.contains("<feed");
    if !is_rss && !is_atom {
        return None;
    }

    let item_re = ITEM_RE.get_or_init(|| Regex::new(r"(?is)<item\b[^>]*>(.*?)</item>").unwrap());
    let entry_re = ENTRY_RE.get_or_init(|| Regex::new(r"(?is)<entry\b[^>]*>(.*?)</entry>").unwrap());

    if is_rss {
        // Channel header sits before the first `<item`.
        let head = xml.split("<item").next().unwrap_or(xml);
        let title = extract_xml_tag(head, "title").unwrap_or_default();
        let description = extract_xml_tag(head, "description").unwrap_or_default();
        let lang = extract_xml_tag(head, "language");
        let mut items = Vec::new();
        for cap in item_re.captures_iter(xml) {
            let block = cap.get(1).map(|m| m.as_str()).unwrap_or("");
            let item_title = extract_xml_tag(block, "title").unwrap_or_default();
            let link = extract_xml_tag(block, "link")
                .or_else(|| extract_xml_tag(block, "guid"))
                .unwrap_or_default();
            let desc = extract_xml_tag(block, "description").unwrap_or_default();
            let content = extract_xml_tag(block, "content:encoded").unwrap_or_default();
            let pub_date = extract_xml_tag(block, "pubDate")
                .or_else(|| extract_xml_tag(block, "dc:date"));
            let author = extract_xml_tag(block, "dc:creator")
                .or_else(|| extract_xml_tag(block, "author"))
                .unwrap_or_default();
            let categories = extract_all_xml_tags(block, "category");
            items.push(FeedItem {
                title: item_title,
                link,
                description: desc,
                content_html: content,
                pub_date,
                categories,
                author,
            });
        }
        return Some(ParsedFeed {
            title,
            description,
            lang,
            items,
        });
    }

    // Atom feed
    let head = xml.split("<entry").next().unwrap_or(xml);
    let title = extract_xml_tag(head, "title").unwrap_or_default();
    let description = extract_xml_tag(head, "subtitle").unwrap_or_default();
    let mut items = Vec::new();
    for cap in entry_re.captures_iter(xml) {
        let block = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let item_title = extract_xml_tag(block, "title").unwrap_or_default();
        let link = extract_atom_link(block)
            .or_else(|| extract_xml_tag(block, "id"))
            .unwrap_or_default();
        let desc = extract_xml_tag(block, "summary").unwrap_or_default();
        let content = extract_xml_tag(block, "content").unwrap_or_default();
        let pub_date = extract_xml_tag(block, "updated")
            .or_else(|| extract_xml_tag(block, "published"));
        let author = extract_xml_tag(block, "name").unwrap_or_default();
        let categories = extract_atom_categories(block);
        items.push(FeedItem {
            title: item_title,
            link,
            description: desc,
            content_html: content,
            pub_date,
            categories,
            author,
        });
    }
    Some(ParsedFeed {
        title,
        description,
        lang: None,
        items,
    })
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let escaped = regex::escape(tag);
    let pat = format!(r"(?is)<{escaped}(?:\s[^>]*)?>(.*?)</{escaped}>");
    let re = Regex::new(&pat).ok()?;
    let raw = re.captures(xml)?.get(1)?.as_str();
    Some(clean_xml_text(raw))
}

fn extract_all_xml_tags(xml: &str, tag: &str) -> Vec<String> {
    let escaped = regex::escape(tag);
    let pat = format!(r"(?is)<{escaped}(?:\s[^>]*)?>(.*?)</{escaped}>");
    let Ok(re) = Regex::new(&pat) else {
        return Vec::new();
    };
    re.captures_iter(xml)
        .filter_map(|c| c.get(1).map(|m| clean_xml_text(m.as_str())))
        .filter(|s| !s.is_empty())
        .collect()
}

fn extract_atom_link(block: &str) -> Option<String> {
    static LINK_RE: OnceLock<Regex> = OnceLock::new();
    let re = LINK_RE.get_or_init(|| Regex::new(r"(?is)<link\b([^>]+)>").unwrap());
    let mut fallback = None;
    for cap in re.captures_iter(block) {
        let a = cap.get(1)?.as_str();
        if let Some(href) = extract_attr(a, "href") {
            let rel = extract_attr(a, "rel").unwrap_or_else(|| "alternate".to_string());
            if rel.eq_ignore_ascii_case("alternate") {
                return Some(unescape_xml_entities(&href));
            }
            if fallback.is_none() {
                fallback = Some(unescape_xml_entities(&href));
            }
        }
    }
    fallback
}

fn extract_atom_categories(block: &str) -> Vec<String> {
    static CAT_RE: OnceLock<Regex> = OnceLock::new();
    let re = CAT_RE.get_or_init(|| Regex::new(r"(?is)<category\b([^>]+)>").unwrap());
    re.captures_iter(block)
        .filter_map(|c| {
            let a = c.get(1)?.as_str();
            extract_attr(a, "label").or_else(|| extract_attr(a, "term"))
        })
        .map(|s| unescape_xml_entities(&s).trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn clean_xml_text(raw: &str) -> String {
    let t = raw.trim();
    if let Some(inner) = t.strip_prefix("<![CDATA[").and_then(|s| s.strip_suffix("]]>")) {
        return inner.trim().to_string();
    }
    unescape_xml_entities(t).trim().to_string()
}

fn extract_attr(attrs: &str, name: &str) -> Option<String> {
    let escaped = regex::escape(name);
    let pat = format!(r#"(?is)\b{escaped}\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#);
    let re = Regex::new(&pat).ok()?;
    let cap = re.captures(attrs)?;
    cap.get(1)
        .or_else(|| cap.get(2))
        .or_else(|| cap.get(3))
        .map(|m| m.as_str().trim().to_string())
}

fn unescape_xml_entities(input: &str) -> String {
    let mut s = input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
        .replace("&hellip;", "…")
        .replace("&laquo;", "«")
        .replace("&raquo;", "»")
        .replace("&zwnj;", "\u{200c}");
    static NUM_ENT: OnceLock<Regex> = OnceLock::new();
    let re = NUM_ENT.get_or_init(|| Regex::new(r"&#(x[0-9a-fA-F]+|\d+);").unwrap());
    s = re
        .replace_all(&s, |caps: &regex::Captures| {
            let val = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let code = if let Some(hex) = val.strip_prefix('x').or_else(|| val.strip_prefix('X')) {
                u32::from_str_radix(hex, 16).ok()
            } else {
                val.parse::<u32>().ok()
            };
            code.and_then(char::from_u32)
                .map(|c| c.to_string())
                .unwrap_or_else(|| caps[0].to_string())
        })
        .into_owned();
    s.replace("&amp;", "&")
}

/// Extracts clean article Markdown from a rendered Astro static HTML page.
fn extract_article_markdown_from_html(html: &str, page_url: &str) -> String {
    static ARTICLE_RE: OnceLock<Regex> = OnceLock::new();
    static MAIN_RE: OnceLock<Regex> = OnceLock::new();
    static BODY_RE: OnceLock<Regex> = OnceLock::new();

    let article_re =
        ARTICLE_RE.get_or_init(|| Regex::new(r"(?is)<article\b[^>]*>(.*?)</article>").unwrap());
    let main_re = MAIN_RE.get_or_init(|| Regex::new(r"(?is)<main\b[^>]*>(.*?)</main>").unwrap());
    let body_re = BODY_RE.get_or_init(|| Regex::new(r"(?is)<body\b[^>]*>(.*?)</body>").unwrap());

    let fragment = article_re
        .captures(html)
        .or_else(|| main_re.captures(html))
        .or_else(|| body_re.captures(html))
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())
        .unwrap_or(html);

    html_fragment_to_markdown(fragment, page_url)
}

fn html_fragment_to_markdown(fragment: &str, base_url: &str) -> String {
    static STRIP_TAGS: OnceLock<Vec<Regex>> = OnceLock::new();
    static PRE_CODE: OnceLock<Regex> = OnceLock::new();
    static IMG_RE: OnceLock<Regex> = OnceLock::new();
    static LINK_RE: OnceLock<Regex> = OnceLock::new();
    static HEADING_RE: OnceLock<Regex> = OnceLock::new();
    static LI_RE: OnceLock<Regex> = OnceLock::new();
    static BLOCKQUOTE_RE: OnceLock<Regex> = OnceLock::new();
    static BR_RE: OnceLock<Regex> = OnceLock::new();
    static BLOCK_END_RE: OnceLock<Regex> = OnceLock::new();
    static STRONG_RE: OnceLock<Regex> = OnceLock::new();
    static EM_RE: OnceLock<Regex> = OnceLock::new();
    static CODE_INLINE_RE: OnceLock<Regex> = OnceLock::new();
    static MULTI_NL: OnceLock<Regex> = OnceLock::new();

    let strip_tags = STRIP_TAGS.get_or_init(|| {
        [
            "script", "style", "noscript", "svg", "nav", "header", "footer", "aside", "form",
            "button",
        ]
        .iter()
        .map(|tag| Regex::new(&format!(r"(?is)<{tag}\b[^>]*>.*?</{tag}>")).unwrap())
        .collect()
    });
    let pre_code = PRE_CODE.get_or_init(|| Regex::new(r"(?is)<pre\b[^>]*>(.*?)</pre>").unwrap());
    let img_re = IMG_RE.get_or_init(|| Regex::new(r"(?is)<img\b([^>]+)>").unwrap());
    let link_re = LINK_RE.get_or_init(|| Regex::new(r"(?is)<a\b([^>]*)>(.*?)</a>").unwrap());
    let heading_re =
        HEADING_RE.get_or_init(|| Regex::new(r"(?is)<h([1-6])\b[^>]*>(.*?)</h[1-6]>").unwrap());
    let li_re = LI_RE.get_or_init(|| Regex::new(r"(?is)<li\b[^>]*>(.*?)</li>").unwrap());
    let bq_re = BLOCKQUOTE_RE
        .get_or_init(|| Regex::new(r"(?is)<blockquote\b[^>]*>(.*?)</blockquote>").unwrap());
    let br_re = BR_RE.get_or_init(|| Regex::new(r"(?is)<br\s*/?>").unwrap());
    let block_end_re = BLOCK_END_RE
        .get_or_init(|| Regex::new(r"(?is)</(p|div|section|figure|figcaption|ul|ol|tr|table)>").unwrap());
    let strong_re =
        STRONG_RE.get_or_init(|| Regex::new(r"(?is)<(?:strong|b)\b[^>]*>(.*?)</(?:strong|b)>").unwrap());
    let em_re =
        EM_RE.get_or_init(|| Regex::new(r"(?is)<(?:em|i)\b[^>]*>(.*?)</(?:em|i)>").unwrap());
    let code_inline_re =
        CODE_INLINE_RE.get_or_init(|| Regex::new(r"(?is)<code\b[^>]*>(.*?)</code>").unwrap());
    let multi_nl = MULTI_NL.get_or_init(|| Regex::new(r"\n{3,}").unwrap());

    let mut s = fragment.to_string();
    for re in strip_tags {
        s = re.replace_all(&s, "").into_owned();
    }

    // Preserve `<pre>` code blocks before inline tag cleanup.
    s = pre_code
        .replace_all(&s, |caps: &regex::Captures| {
            let inner = strip_html_tags(&caps[1]);
            let clean = unescape_xml_entities(&inner);
            format!("\n\n```\n{}\n```\n\n", clean.trim_matches('\n'))
        })
        .into_owned();

    s = img_re
        .replace_all(&s, |caps: &regex::Captures| {
            let attrs = &caps[1];
            let Some(src) = extract_attr(attrs, "src") else {
                return String::new();
            };
            if src.starts_with("data:") {
                return String::new();
            }
            let abs = resolve_url(base_url, &src);
            let alt = extract_attr(attrs, "alt")
                .map(|a| unescape_xml_entities(&a))
                .unwrap_or_default();
            format!("\n\n![{alt}]({abs})\n\n")
        })
        .into_owned();

    s = heading_re
        .replace_all(&s, |caps: &regex::Captures| {
            let lvl: usize = caps[1].parse().unwrap_or(2).clamp(1, 6);
            let txt = unescape_xml_entities(&strip_html_tags(&caps[2]));
            let t = txt.trim();
            if t.is_empty() {
                String::new()
            } else {
                format!("\n\n{} {}\n\n", "#".repeat(lvl), t)
            }
        })
        .into_owned();

    s = bq_re
        .replace_all(&s, |caps: &regex::Captures| {
            let txt = unescape_xml_entities(&strip_html_tags(&caps[1]));
            let lines: Vec<String> = txt
                .lines()
                .map(|l| l.trim())
                .filter(|l| !l.is_empty())
                .map(|l| format!("> {l}"))
                .collect();
            if lines.is_empty() {
                String::new()
            } else {
                format!("\n\n{}\n\n", lines.join("\n"))
            }
        })
        .into_owned();

    s = link_re
        .replace_all(&s, |caps: &regex::Captures| {
            let attrs = &caps[1];
            let label = unescape_xml_entities(&strip_html_tags(&caps[2]));
            let label_t = label.trim();
            if label_t.is_empty() {
                return String::new();
            }
            if let Some(href) = extract_attr(attrs, "href") {
                if href.starts_with('#') || href.starts_with("javascript:") {
                    return label_t.to_string();
                }
                let abs = resolve_url(base_url, &href);
                format!("[{label_t}]({abs})")
            } else {
                label_t.to_string()
            }
        })
        .into_owned();

    s = li_re
        .replace_all(&s, |caps: &regex::Captures| {
            let txt = unescape_xml_entities(&strip_html_tags(&caps[1]));
            let clean = txt.split_whitespace().collect::<Vec<_>>().join(" ");
            if clean.is_empty() {
                String::new()
            } else {
                format!("\n- {clean}")
            }
        })
        .into_owned();

    s = strong_re
        .replace_all(&s, |caps: &regex::Captures| {
            let inner = strip_html_tags(&caps[1]);
            let t = inner.trim();
            if t.is_empty() { String::new() } else { format!("**{t}**") }
        })
        .into_owned();
    s = em_re
        .replace_all(&s, |caps: &regex::Captures| {
            let inner = strip_html_tags(&caps[1]);
            let t = inner.trim();
            if t.is_empty() { String::new() } else { format!("*{t}*") }
        })
        .into_owned();
    s = code_inline_re
        .replace_all(&s, |caps: &regex::Captures| {
            let inner = unescape_xml_entities(&strip_html_tags(&caps[1]));
            let t = inner.trim();
            if t.is_empty() { String::new() } else { format!("`{t}`") }
        })
        .into_owned();

    s = br_re.replace_all(&s, "\n").into_owned();
    s = block_end_re.replace_all(&s, "\n\n").into_owned();
    s = strip_html_tags(&s);
    s = unescape_xml_entities(&s);

    let cleaned_lines: Vec<&str> = s.lines().map(|l| l.trim_end()).collect();
    let joined = cleaned_lines.join("\n");
    multi_nl.replace_all(joined.trim(), "\n\n").into_owned()
}

fn strip_html_tags(input: &str) -> String {
    static TAG_RE: OnceLock<Regex> = OnceLock::new();
    let re = TAG_RE.get_or_init(|| Regex::new(r"(?is)<[^>]+>").unwrap());
    re.replace_all(input, "").into_owned()
}

// ── SMALL UTILITY HELPERS ────────────────────────────────────────────────────

fn extract_origin(url: &str) -> Option<String> {
    let scheme_end = url.find("://")?;
    let scheme = &url[..scheme_end];
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let rest = &url[scheme_end + 3..];
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..host_end];
    if host.is_empty() {
        return None;
    }
    Some(format!("{}://{}", scheme.to_ascii_lowercase(), host))
}

fn resolve_url(base: &str, href: &str) -> String {
    let h = href.trim();
    if h.is_empty() {
        return String::new();
    }
    if h.starts_with("http://") || h.starts_with("https://") {
        return h.to_string();
    }
    if h.starts_with("//") {
        let scheme = if base.starts_with("http://") { "http:" } else { "https:" };
        return format!("{scheme}{h}");
    }
    if let Some(origin) = extract_origin(base) {
        if h.starts_with('/') {
            return format!("{origin}{h}");
        }
        let dir = match base.rfind('/') {
            Some(pos) if pos >= origin.len() => &base[..=pos],
            _ => return format!("{origin}/{h}"),
        };
        return format!("{dir}{h}");
    }
    h.to_string()
}

fn collect_origins_from_text(text: &str, out: &mut BTreeSet<String>) {
    static URL_RE: OnceLock<Regex> = OnceLock::new();
    let re = URL_RE.get_or_init(|| Regex::new(r#"https?://[^\s)"'<>]+"#).unwrap());
    for m in re.find_iter(text) {
        if let Some(origin) = extract_origin(m.as_str()) {
            out.insert(origin);
        }
    }
}

fn parse_any_date_to_rfc3339(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Secs, true));
    }
    if let Ok(dt) = DateTime::parse_from_rfc2822(s) {
        return Some(dt.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Secs, true));
    }
    if let Ok(nd) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        if let Some(ndt) = nd.and_hms_opt(0, 0, 0) {
            return Some(
                DateTime::<Utc>::from_naive_utc_and_offset(ndt, Utc)
                    .to_rfc3339_opts(SecondsFormat::Secs, true),
            );
        }
    }
    None
}

fn normalize_iso_or_now(raw: &str) -> String {
    parse_any_date_to_rfc3339(raw).unwrap_or_else(now_rfc3339)
}

fn format_site_edition(latest: Option<&str>, count: usize, sig: &str) -> String {
    let date_part = latest
        .and_then(|s| s.get(..10))
        .unwrap_or("live")
        .replace('-', ".");
    format!("{date_part}.{count}-{}", &sig[..6])
}

fn is_rtl_lang(lang: &str) -> bool {
    let l = lang.trim().to_ascii_lowercase();
    l.starts_with("fa") || l.starts_with("ar") || l.starts_with("he") || l.starts_with("ur")
}

fn contains_persian_or_arabic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c))
}

fn slugify_ascii(input: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.chars().take(48).collect()
    }
}

fn slugify_unicode(input: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').chars().take(80).collect()
}

fn slug_from_url_or_title(url: &str, title: &str, idx: usize) -> String {
    if let Some(last) = url
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_end_matches('/')
        .rsplit('/')
        .next()
    {
        let s = slugify_ascii(last, "");
        if !s.is_empty() {
            return s;
        }
    }
    slugify_ascii(title, &format!("item-{}", idx + 1))
}

fn unique_topic_slug(prefix: &str, raw: &str, idx: usize) -> String {
    let base = slugify_ascii(raw, &format!("{prefix}-{idx}"));
    format!("{base}-{idx}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rss2_and_atom_feeds_with_cdata_and_persian() {
        let rss = r#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/">
          <channel>
            <title>سی‌نوشت</title>
            <description>یادداشت‌ها و ایده‌ها</description>
            <language>fa</language>
            <item>
              <title><![CDATA[چرا آسترو عالی است؟]]></title>
              <link>https://fa.seyalcraft.net/posts/why-astro/</link>
              <description>یک بررسی کوتاه</description>
              <pubDate>Tue, 15 Dec 2026 10:00:00 GMT</pubDate>
              <category>فنی</category>
            </item>
          </channel>
        </rss>"#;
        let parsed = parse_rss_or_atom_xml(rss).unwrap();
        assert_eq!(parsed.title, "سی‌نوشت");
        assert_eq!(parsed.lang.as_deref(), Some("fa"));
        assert_eq!(parsed.items.len(), 1);
        assert_eq!(parsed.items[0].title, "چرا آسترو عالی است؟");
        assert_eq!(parsed.items[0].categories, vec!["فنی"]);
    }

    #[test]
    fn extracts_clean_markdown_from_astro_html_page() {
        let html = r#"<!doctype html><html lang="fa" dir="rtl"><head><title>سی‌نوشت</title></head>
        <body><header><nav>Menu</nav></header>
        <main><article><h1>عنوان نوشته</h1><p>متن <strong>مهم</strong> با <a href="/about">لینک</a>.</p>
        <img src="/assets/pic.webp" alt="عکس" /></article></main>
        <footer>Copyright</footer></body></html>"#;
        let md = extract_article_markdown_from_html(html, "https://fa.seyalcraft.net/posts/test/");
        assert!(md.contains("# عنوان نوشته"));
        assert!(md.contains("**مهم**"));
        assert!(md.contains("[لینک](https://fa.seyalcraft.net/about)"));
        assert!(md.contains("![عکس](https://fa.seyalcraft.net/assets/pic.webp)"));
        assert!(!md.contains("Menu"));
        assert!(!md.contains("Copyright"));
    }

    #[test]
    fn local_astro_project_probe_save_and_oru_compile_work() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("my-astro");
        std::fs::create_dir_all(proj.join("src/content/posts")).unwrap();
        std::fs::create_dir_all(proj.join("src/content/threads")).unwrap();
        std::fs::write(
            proj.join("varen.config.json"),
            r#"{"siteTitle":"سی‌نوشت","siteAuthor":"Seyal","siteLanguage":"fa","siteDirection":"rtl","siteUrl":"https://fa.seyalcraft.net/"}"#,
        )
        .unwrap();

        // Save a new post & a new thread using the lightweight Admin Content Manager
        let saved_post = save_astro_content_item(
            &proj,
            &SaveAstroContentRequest {
                path: None,
                collection: "posts".into(),
                title: "اولین نوشته آزمایشی".into(),
                slug: "first-test-post".into(),
                description: "توضیح کوتاه".into(),
                category: "فنی".into(),
                tags: vec!["آسترو".into(), "اورو".into()],
                draft: false,
                date: Some("2026-12-15T12:00:00Z".into()),
                body: "این متن اصلی نوشته است.".into(),
                refresh_oru: false,
            },
        )
        .unwrap();
        assert_eq!(saved_post.path, "src/content/posts/first-test-post.md");
        assert_eq!(saved_post.category, "فنی");

        let saved_thread = save_astro_content_item(
            &proj,
            &SaveAstroContentRequest {
                path: None,
                collection: "threads".into(),
                title: String::new(),
                slug: String::new(),
                description: String::new(),
                category: String::new(),
                tags: vec!["یادداشت".into()],
                draft: false,
                date: Some("2026-12-15T12:10:00Z".into()),
                body: "سلام از رشته‌ها!".into(),
                refresh_oru: false,
            },
        )
        .unwrap();
        assert_eq!(saved_thread.path, "src/content/threads/1.mdx");

        let probe = probe_local_astro_project(&proj).unwrap();
        assert_eq!(probe.title, "سی‌نوشت");
        assert_eq!(probe.item_count, 2);

        let oru_out = tmp.path().join("site.oru");
        let files = build_local_astro_project_oru(&probe, &oru_out).unwrap();
        assert!(files > 0);
        let arc = oru_format::OruArchive::open(&oru_out).unwrap();
        assert_eq!(arc.manifest().title, "سی‌نوشت");
        assert_eq!(arc.manifest().default_locale, "fa");
    }
}
