//! Read-Only Web & RSS/Atom Reader ingestion + Native Oru Feed Auto-Discovery.
//!
//! Oru Studio strictly follows a two-level read-only contract for external websites
//! (see `docs/oru-compatible-sites.md`):
//!
//! - **Level 2 (Native Oru-Compatible Astro Site — Preferred):** If an HTML page advertises
//!   `<link rel="alternate" type="application/oru+json" href="...">`, Oru Studio follows that
//!   link directly to the site's native `oru-feed.json` so the reader receives the website's
//!   exact compiled `.oru` archive (preserving 100% of its authentic theme, fonts, and layout).
//! - **Level 1 (Standard RSS 2.0 / Atom Fallback — Read-Only Reader):** For any static site
//!   or blog exposing `/rss.xml`, `/threads.xml`, `/feed.xml`, `/atom.xml`, or `<link rel="alternate">`
//!   RSS/Atom feeds, Oru Studio compiles a clean, offline-readable `.oru` reader edition.
//!
//! By design, Oru Studio never acts as a generic CMS or admin panel for external Astro themes;
//! site authoring and deployment belong to dedicated site tools (such as Varen Astroid).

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
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use tokio::sync::Semaphore;

const MAX_FETCH_POST_PAGES: usize = 60;

#[derive(Debug, Clone)]
pub struct DiscoveredFeed {
    #[allow(dead_code)]
    pub url: String,
    /// `"posts"` | `"threads"` | `"feed"`
    pub kind: String,
    pub xml: String,
}

#[derive(Debug, Clone)]
pub struct RssSiteProbe {
    pub site_url: String,
    pub primary_feed_url: Option<String>,
    pub title: String,
    pub author: String,
    pub description: String,
    pub lang: String,
    pub favicon_url: Option<String>,
    pub feeds: Vec<DiscoveredFeed>,
    pub item_count: usize,
    pub latest_published: Option<String>,
    pub edition: String,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RssFeedEntry {
    /// Stable item identifier (used for unread tracking, private notes, and cache).
    #[serde(default)]
    pub id: String,
    pub title: String,
    pub summary: String,
    pub link: String,
    pub published_at: String,
    pub kind: String,
    pub tags: Vec<String>,
    /// Full article content converted to sanitized Markdown for the offline Feed reader.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub content_markdown: String,
    /// True when full article content was extracted (from RSS `content:encoded` or the post page),
    /// false when only a short RSS summary/excerpt was available.
    #[serde(default)]
    pub content_is_full: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RssFeedSnapshot {
    pub title: String,
    pub site_url: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    pub lang: String,
    pub dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favicon_url: Option<String>,
    pub items: Vec<RssFeedEntry>,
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

/// Level 2 Discovery: inspects an HTML page for `<link rel="alternate" type="application/oru+json" href="...">`
/// (or `application/vnd.oru.feed+json`) so Oru-compatible Astro sites can serve their authentic native `.oru` feed.
pub fn discover_native_oru_feed_url(html: &str, base_url: &str) -> Option<String> {
    static LINK_TAG_RE: OnceLock<Regex> = OnceLock::new();
    let link_re = LINK_TAG_RE.get_or_init(|| Regex::new(r"(?is)<link\b([^>]+)>").unwrap());
    for cap in link_re.captures_iter(html) {
        let Some(attrs) = cap.get(1).map(|m| m.as_str()) else {
            continue;
        };
        let rel = extract_attr(attrs, "rel")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let typ = extract_attr(attrs, "type")
            .unwrap_or_default()
            .to_ascii_lowercase();
        if rel.contains("alternate")
            && (typ.contains("application/oru+json") || typ.contains("application/vnd.oru.feed+json"))
        {
            if let Some(href) = extract_attr(attrs, "href") {
                let resolved = resolve_url(base_url, &href);
                if resolved.starts_with("http://") || resolved.starts_with("https://") {
                    return Some(resolved);
                }
            }
        }
    }
    None
}

/// Finds the first `<link rel="alternate" type="application/rss+xml|atom+xml" href="...">` in HTML.
pub fn discover_rss_feed_url(html: &str, base_url: &str) -> Option<String> {
    extract_html_site_meta(html, base_url).feed_links.into_iter().next()
}

/// Finds a site favicon or touch icon URL advertised in HTML `<head>`.
pub fn discover_favicon_url(html: &str, base_url: &str) -> Option<String> {
    extract_html_site_meta(html, base_url).favicon_url
}

pub fn is_rtl_language(lang: &str) -> bool {
    is_rtl_lang(lang)
}

fn stable_feed_item_id(kind: &str, link: &str, published_at: &str) -> String {
    format!(
        "{}-{}",
        kind,
        &oru_format::sha256_hex(format!("{kind}::{link}::{published_at}").as_bytes())[..16]
    )
}

/// Fetches a chronological RSS/Atom notification snapshot for the Viewer's `Feed` tab,
/// skipping re-fetches for full articles already present in `cached_full_ids`.
pub async fn fetch_rss_feed_snapshot_with_cache(
    client: &Client,
    url: &str,
    cached_full_ids: &HashSet<String>,
) -> Result<RssFeedSnapshot> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| StudioError::Publish(format!("Failed to reach {url}: {e}")))?;
    if !resp.status().is_success() {
        return Err(StudioError::Publish(format!(
            "Remote server returned HTTP {} for {url}",
            resp.status()
        )));
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| StudioError::Publish(format!("Failed to read response from {url}: {e}")))?;

    let probe = probe_http_rss_site(client, url, &content_type, &bytes).await?;
    let mut raw_items: Vec<(String, FeedItem, String, String)> = Vec::new();
    let mut seen = HashSet::new();

    for feed in &probe.feeds {
        let Some(parsed) = parse_rss_or_atom_xml(&feed.xml) else {
            continue;
        };
        let kind = if feed.kind == "threads" { "thread" } else { "post" };
        for item in parsed.items {
            let link = resolve_url(&probe.site_url, &item.link);
            if !link.is_empty() && !seen.insert(format!("{kind}::{link}")) {
                continue;
            }
            let published_at = item
                .pub_date
                .as_deref()
                .and_then(parse_any_date_to_rfc3339)
                .unwrap_or_default();
            raw_items.push((
                kind.to_string(),
                item,
                link,
                published_at,
            ));
        }
    }

    // Fetch full static article pages only when the feed item carries a short summary/excerpt.
    // Limit concurrency so slow origins/CDNs are not overloaded and requests finish reliably.
    let page_sem = Arc::new(Semaphore::new(8));
    let mut handles = Vec::new();
    for (idx, (kind, item, link, published_at)) in raw_items.iter().enumerate() {
        let has_full_content = !item.content_html.trim().is_empty();
        let stable_id = stable_feed_item_id(kind, link, published_at);
        let already_cached = cached_full_ids.contains(&stable_id);
        if idx < MAX_FETCH_POST_PAGES
            && kind == "post"
            && !has_full_content
            && !already_cached
            && (link.starts_with("http://") || link.starts_with("https://"))
        {
            let c = client.clone();
            let url_c = link.clone();
            let sem = page_sem.clone();
            handles.push((
                idx,
                tokio::spawn(async move {
                    let _permit = sem.acquire_owned().await.ok()?;
                    let resp = c
                        .get(&url_c)
                        .timeout(std::time::Duration::from_secs(60))
                        .send()
                        .await
                        .ok()?;
                    if !resp.status().is_success() {
                        return None;
                    }
                    let html = resp.text().await.ok()?;
                    let md = extract_article_markdown_from_html(&html, &url_c);
                    if md.trim().is_empty() { None } else { Some(md) }
                }),
            ));
        }
    }
    let mut fetched: BTreeMap<usize, String> = BTreeMap::new();
    for (idx, h) in handles {
        if let Ok(Some(md)) = h.await {
            fetched.insert(idx, md);
        }
    }

    let mut items = Vec::new();
    for (idx, (kind, item, link, published_at)) in raw_items.into_iter().enumerate() {
        let raw_html = if !item.content_html.trim().is_empty() {
            &item.content_html
        } else {
            &item.description
        };
        let raw_summary = strip_html_tags(raw_html);
        let summary = unescape_xml_entities(&raw_summary)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(260)
            .collect::<String>();
        let fetched_md = fetched.remove(&idx);
        let has_rss_content = !item.content_html.trim().is_empty();
        let content_is_full = has_rss_content || fetched_md.is_some();
        let content_markdown = fetched_md
            .unwrap_or_else(|| html_fragment_to_markdown(raw_html, &link));
        let stable_id = stable_feed_item_id(&kind, &link, &published_at);
        items.push(RssFeedEntry {
            id: stable_id,
            title: item.title.trim().to_string(),
            summary,
            link,
            published_at,
            kind,
            tags: item.categories,
            content_markdown: content_markdown.trim().to_string(),
            content_is_full,
        });
    }

    items.sort_by(|a, b| b.published_at.cmp(&a.published_at));
    let dir = if is_rtl_lang(&probe.lang) { "rtl" } else { "ltr" };

    Ok(RssFeedSnapshot {
        title: probe.title,
        site_url: probe.site_url,
        author: probe.author,
        description: probe.description,
        lang: probe.lang,
        dir: dir.to_string(),
        updated_at: probe.latest_published,
        favicon_url: probe.favicon_url,
        items,
    })
}

/// Level 1 Discovery: probes an HTTP(S) URL as an RSS 2.0 / Atom feed or a static website with RSS/Atom feeds.
pub async fn probe_http_rss_site(
    client: &Client,
    url: &str,
    content_type: &str,
    initial_bytes: &[u8],
) -> Result<RssSiteProbe> {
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
    let mut favicon_url: Option<String> = None;

    if looks_xml {
        let parsed = parse_rss_or_atom_xml(&body_text).ok_or_else(|| {
            StudioError::Publish(format!(
                "URL '{url}' returned XML, but it is not a valid RSS 2.0 or Atom feed"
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
    } else if content_type.contains("text/html")
        || trimmed.to_ascii_lowercase().contains("<html")
        || trimmed.to_ascii_lowercase().starts_with("<!doctype")
    {
        let html_meta = extract_html_site_meta(&body_text, url);
        title = html_meta.title;
        description = html_meta.description;
        lang = html_meta.lang;
        favicon_url = html_meta.favicon_url;
        if let Some(origin) = extract_origin(url) {
            site_url = format!("{origin}/");
        }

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
            "URL '{url}' is neither a valid Oru feed (.oru / oru-feed.json) nor a website exposing an RSS/Atom feed"
        )));
    }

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
    if title.is_empty() {
        title = site_url
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_string();
    }

    let signature = sha256_hex(sig_buf.as_bytes());
    let edition = format_site_edition(latest.as_deref(), item_count, &signature);
    let primary_feed_url = feeds.first().map(|f| f.url.clone());

    Ok(RssSiteProbe {
        site_url,
        primary_feed_url,
        title,
        author,
        description,
        lang,
        favicon_url,
        feeds,
        item_count,
        latest_published: latest,
        edition,
        signature,
    })
}

/// Downloads article pages when needed and compiles a read-only offline `.oru` edition for an RSS/Atom site.
pub async fn build_http_rss_site_oru(
    client: &Client,
    probe: &RssSiteProbe,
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
            if !item.link.is_empty()
                && !seen_links.insert(format!("{}::{}", feed.kind, item.link))
            {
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

    // Fetch full static article HTML for summary-only RSS feeds with bounded concurrency.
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
        title: format!("🏠 {title}"),
        locale: lang.to_string(),
        pinned: true,
        icon: "📰".to_string(),
        folder: None,
        parent_slug: None,
        color: None,
        archived: false,
        order: Some(0),
        tags: vec!["rss".to_string(), "reader".to_string()],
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
        ".oru-rss-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let temp_root = dest_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .and_then(|parent| {
            std::fs::create_dir_all(parent).ok()?;
            let cand = parent.join(&unique);
            std::fs::create_dir_all(&cand).ok()?;
            Some(cand)
        })
        .unwrap_or_else(|| std::env::temp_dir().join(&unique));
    let _guard = TempDirGuard(temp_root.clone());
    let book_dir = temp_root.join("rss-book");
    std::fs::create_dir_all(book_dir.join("public"))?;

    let slug = slugify_ascii(title, "web-feed");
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
        id: Some(format!("rss.{slug}")),
        title: Some(title.to_string()),
        subtitle: Some("RSS / Web Reader Edition".to_string()),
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
            id: format!("rss.{slug}"),
            title: title.to_string(),
            subtitle: "RSS / Web Reader Edition".to_string(),
            description: description.to_string(),
            author: book_author,
            edition: edition.to_string(),
            default_locale,
            accent_color: "#6366f1".to_string(),
            reading_mode: ReadingMode::default(),
            allowed_origins: allowed_origins.clone(),
            folders,
            publish: PublishConfig::default(),
            tags: Vec::new(),
            recommends: Vec::new(),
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
    let tmp_oru = dest_path.with_extension("oru.rss.tmp");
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

// ── RSS 2.0 / ATOM XML & HTML EXTRACTION HELPERS ─────────────────────────────

struct HtmlSiteMeta {
    title: String,
    description: String,
    lang: String,
    favicon_url: Option<String>,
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
    if let Some(attrs) = html_tag_re.captures(html).and_then(|c| c.get(1)) {
        if let Some(v) = extract_attr(attrs.as_str(), "lang") {
            lang = v;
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
    let mut favicon_url: Option<String> = None;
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
            } else if favicon_url.is_none()
                && (rel == "icon"
                    || rel == "shortcut icon"
                    || rel == "apple-touch-icon"
                    || rel.split_whitespace().any(|tok| tok == "icon"))
            {
                if let Some(href) = extract_attr(a, "href") {
                    let resolved = resolve_url(base_url, &href);
                    if resolved.starts_with("http://") || resolved.starts_with("https://") {
                        favicon_url = Some(resolved);
                    }
                }
            }
        }
    }

    HtmlSiteMeta {
        title,
        description,
        lang,
        favicon_url,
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
    let strong_re = STRONG_RE
        .get_or_init(|| Regex::new(r"(?is)<(?:strong|b)\b[^>]*>(.*?)</(?:strong|b)>").unwrap());
    let em_re =
        EM_RE.get_or_init(|| Regex::new(r"(?is)<(?:em|i)\b[^>]*>(.*?)</(?:em|i)>").unwrap());
    let code_inline_re =
        CODE_INLINE_RE.get_or_init(|| Regex::new(r"(?is)<code\b[^>]*>(.*?)</code>").unwrap());
    let multi_nl = MULTI_NL.get_or_init(|| Regex::new(r"\n{3,}").unwrap());

    let mut s = fragment.to_string();
    for re in strip_tags {
        s = re.replace_all(&s, "").into_owned();
    }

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
    fn discovers_native_oru_alternate_link_from_html_head() {
        let html = r#"<!doctype html><html lang="fa"><head>
        <link rel="alternate" type="application/rss+xml" href="/rss.xml" />
        <link rel="alternate" type="application/oru+json" href="/oru/oru-feed.json" />
        </head><body></body></html>"#;
        assert_eq!(
            discover_native_oru_feed_url(html, "https://fa.seyalcraft.net/").as_deref(),
            Some("https://fa.seyalcraft.net/oru/oru-feed.json")
        );
    }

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
}
