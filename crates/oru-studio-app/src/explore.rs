//! Calm Decentralized Discovery, Unified Reading Stream, Transparent Local Lenses,
//! Unified Offline Search, Static Catalogs (`oru-catalog.json`), Author Webrings (`recommends`),
//! and Shareable Subscription Packs (`.oru-pack.json` & OPML).
//!
//! Design invariants:
//! - 100% local-first privacy: personal ranking (`for_you`) and search never phone home.
//! - Pull, never Push (`w2 = 0`): zero paid ranking, zero dark-pattern engagement hooks.
//! - Zero central server monopoly: catalogs & packs are plain static JSON/OPML files.

use crate::network;
use crate::saved::{self, SavedListQuery};
use crate::storage;
use crate::subscriptions::{self, ReceivedSubscription};
use crate::workspace::{self, now_rfc3339, Result, StudioError};
use chrono::{DateTime, Utc};
use oru_format::{
    sha256_hex, CatalogEntry, FeedAuthor, OruArchive, OruCatalog, ORU_CATALOG_VERSION,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

const RECEIVED_DIR: &str = ".oru-received";
const CATALOGS_FILE: &str = "catalogs.json";

// ── PHASE 1: UNIFIED CALM STREAM & TRANSPARENT LOCAL LENSES ──────────────────

#[derive(Debug, Clone, Default, Deserialize)]
pub struct StreamQuery {
    /// `"chronological"` | `"deep"` | `"threads"` | `"media"` | `"quiet"` | `"for_you"`
    #[serde(default)]
    pub lens: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub sub_id: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub unread_only: Option<bool>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnifiedStreamItem {
    pub uid: String,
    /// `"article"` | `"thread"` | `"book"`
    pub item_kind: String,
    pub sub_id: String,
    pub sub_title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub_favicon_url: Option<String>,
    pub sub_site_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub_site_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    pub title: String,
    pub summary: String,
    pub published_at: String,
    pub tags: Vec<String>,
    pub lang: String,
    pub dir: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_url: Option<String>,
    pub has_full_content: bool,
    pub has_media: bool,
    pub is_unread: bool,
    pub is_saved: bool,
    pub word_count: usize,
    pub reading_minutes: u32,
    pub score: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub match_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StreamSourceFacet {
    pub id: String,
    pub title: String,
    pub site_kind: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnifiedStreamResponse {
    pub lens: String,
    pub total: usize,
    pub unread_total: usize,
    pub items: Vec<UnifiedStreamItem>,
    pub tags: Vec<String>,
    pub sources: Vec<StreamSourceFacet>,
    pub languages: Vec<String>,
    /// Exact local interest tags derived from the user's `🔖 Saved` archive (shown transparently).
    pub interest_tags: Vec<String>,
}

fn html_tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<[^>]+>").unwrap())
}

fn strip_html_plain(html: &str) -> String {
    let stripped = html_tag_re().replace_all(html, " ");
    stripped
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn detect_has_media(content_html: &str) -> bool {
    let low = content_html.to_ascii_lowercase();
    low.contains("<img")
        || low.contains("<audio")
        || low.contains("<video")
        || low.contains("feed-media/")
        || low.contains("oru-omitted-placeholder")
}

fn parse_rfc3339_age_days(ts: &str, now: DateTime<Utc>) -> f64 {
    if let Ok(dt) = DateTime::parse_from_rfc3339(ts) {
        let secs = (now - dt.with_timezone(&Utc)).num_seconds().max(0) as f64;
        return secs / 86_400.0;
    }
    30.0
}

fn tokenize_keywords(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .map(|w| w.trim().to_lowercase())
        .filter(|w| w.chars().count() >= 4)
        .collect()
}

pub fn build_unified_stream(workspace_dir: &Path, query: &StreamQuery) -> UnifiedStreamResponse {
    let lens = match query
        .lens
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("deep") => "deep",
        Some("threads") => "threads",
        Some("media") => "media",
        Some("quiet") => "quiet",
        Some("for_you") => "for_you",
        _ => "chronological",
    }
    .to_string();

    let subs = subscriptions::list_subscriptions(workspace_dir);
    let saved_resp = saved::list_saved_response(workspace_dir, &SavedListQuery::default());
    let saved_keys: HashSet<String> = saved_resp.saved_keys.into_iter().collect();

    // Build transparent local interest profile from `🔖 Saved` items (100% on-device).
    let mut tag_weights: HashMap<String, f64> = HashMap::new();
    let mut kw_weights: HashMap<String, f64> = HashMap::new();
    for item in &saved_resp.items {
        let boost = if item.pinned { 1.5 } else { 1.0 };
        for t in &item.tags {
            let norm = t.trim().trim_start_matches('#').to_lowercase();
            if !norm.is_empty() {
                *tag_weights.entry(norm).or_insert(0.0) += 3.0 * boost;
            }
        }
        for tok in tokenize_keywords(&item.title) {
            *kw_weights.entry(tok).or_insert(0.0) += 1.0 * boost;
        }
    }
    let mut sorted_interest_tags: Vec<(String, f64)> =
        tag_weights.iter().map(|(k, v)| (k.clone(), *v)).collect();
    sorted_interest_tags.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    let interest_tags: Vec<String> = sorted_interest_tags
        .into_iter()
        .take(12)
        .map(|(k, _)| k)
        .collect();

    let mut raw_items: Vec<UnifiedStreamItem> = Vec::new();
    let mut source_counts: HashMap<String, usize> = HashMap::new();
    let mut source_meta: HashMap<String, (String, String)> = HashMap::new();
    let mut all_tags: BTreeMap<String, usize> = BTreeMap::new();
    let mut all_langs: HashSet<String> = HashSet::new();

    for sub in &subs {
        source_meta.insert(sub.id.clone(), (sub.title.clone(), sub.site_kind.clone()));
        let cache = storage::load_feed_cache(workspace_dir, &sub.id);
        let mut produced_for_sub = 0usize;

        if let Some(feed_cache) = cache {
            let last_read = sub.last_read_at.as_deref().unwrap_or("");
            for fi in &feed_cache.items {
                let plain = if !fi.content_html.trim().is_empty() {
                    strip_html_plain(&fi.content_html)
                } else {
                    fi.summary.clone()
                };
                let word_count = plain.split_whitespace().count();
                let reading_minutes = ((word_count as f64) / 210.0).ceil().max(1.0) as u32;
                let has_media = detect_has_media(&fi.content_html);
                let is_unread =
                    last_read.is_empty() || fi.published_at.as_str() > last_read;
                let uid = format!("feed:{}:{}", sub.id, fi.id);
                let is_saved = saved_keys.contains(&uid);
                let item_kind = if fi.kind == "thread" {
                    "thread".to_string()
                } else {
                    "article".to_string()
                };

                let mut tags = fi.tags.clone();
                for t in &sub.tags {
                    if !tags.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                        tags.push(t.clone());
                    }
                }
                for t in &tags {
                    let norm = t.trim().trim_start_matches('#').to_lowercase();
                    if !norm.is_empty() {
                        *all_tags.entry(norm).or_insert(0) += 1;
                    }
                }
                let lang = if !feed_cache.lang.trim().is_empty() {
                    feed_cache.lang.clone()
                } else {
                    sub.language.clone().unwrap_or_else(|| "en".to_string())
                };
                let dir = if !feed_cache.dir.trim().is_empty() {
                    feed_cache.dir.clone()
                } else {
                    sub.dir.clone().unwrap_or_else(|| "ltr".to_string())
                };
                all_langs.insert(lang.clone());

                let summary = if !fi.summary.trim().is_empty() {
                    fi.summary.clone()
                } else {
                    plain.chars().take(240).collect()
                };

                raw_items.push(UnifiedStreamItem {
                    uid,
                    item_kind,
                    sub_id: sub.id.clone(),
                    sub_title: sub.title.clone(),
                    sub_favicon_url: sub.favicon_url.clone().or_else(|| feed_cache.favicon_url.clone()),
                    sub_site_kind: sub.site_kind.clone(),
                    sub_site_url: sub.site_url.clone(),
                    item_id: Some(fi.id.clone()),
                    title: fi.title.clone(),
                    summary,
                    published_at: fi.published_at.clone(),
                    tags,
                    lang,
                    dir,
                    original_url: (!fi.link.trim().is_empty()).then(|| fi.link.clone()),
                    has_full_content: fi.has_full_content,
                    has_media,
                    is_unread,
                    is_saved,
                    word_count,
                    reading_minutes,
                    score: 0.0,
                    match_reason: None,
                });
                produced_for_sub += 1;
            }
        }

        // Pure `.oru` books & uploaded static `.zip` sites without an RSS feed still join the
        // calm reading stream as readable offline book editions!
        if produced_for_sub == 0 && sub.installed_edition.is_some() {
            let lang = sub.language.clone().unwrap_or_else(|| "en".to_string());
            let dir = sub.dir.clone().unwrap_or_else(|| "ltr".to_string());
            all_langs.insert(lang.clone());
            for t in &sub.tags {
                let norm = t.trim().trim_start_matches('#').to_lowercase();
                if !norm.is_empty() {
                    *all_tags.entry(norm).or_insert(0) += 1;
                }
            }
            let published_at = sub
                .available_published_at
                .clone()
                .or_else(|| sub.installed_at.clone())
                .unwrap_or_else(|| sub.added_at.clone());
            let uid = format!("book:{}", sub.id);
            let is_saved = saved_keys.iter().any(|k| k.starts_with(&format!("book:{}:", sub.id)));
            raw_items.push(UnifiedStreamItem {
                uid,
                item_kind: "book".to_string(),
                sub_id: sub.id.clone(),
                sub_title: sub.title.clone(),
                sub_favicon_url: sub.favicon_url.clone(),
                sub_site_kind: sub.site_kind.clone(),
                sub_site_url: sub.site_url.clone(),
                item_id: None,
                title: sub.title.clone(),
                summary: if !sub.description.trim().is_empty() {
                    sub.description.clone()
                } else if sub.site_kind == "static_zip" {
                    "Hosted offline static website archive — open in Book Viewer.".to_string()
                } else {
                    format!(
                        "Offline .oru edition v{}",
                        sub.installed_edition.as_deref().unwrap_or("1.0")
                    )
                },
                published_at,
                tags: sub.tags.clone(),
                lang,
                dir,
                original_url: sub.site_url.clone(),
                has_full_content: true,
                has_media: false,
                is_unread: sub.has_update,
                is_saved,
                word_count: 800,
                reading_minutes: 4,
                score: 0.0,
                match_reason: None,
            });
            produced_for_sub += 1;
        }

        if produced_for_sub > 0 {
            source_counts.insert(sub.id.clone(), produced_for_sub);
        }
    }

    // Apply user filters (source, tag, lang, unread_only, search query).
    let filter_sub = query.sub_id.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let filter_tag = query
        .tag
        .as_deref()
        .map(|s| s.trim().trim_start_matches('#').to_lowercase())
        .filter(|s| !s.is_empty());
    let filter_lang = query
        .lang
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let filter_q = query
        .q
        .as_deref()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());
    let unread_only = query.unread_only.unwrap_or(false);

    let mut filtered: Vec<UnifiedStreamItem> = raw_items
        .into_iter()
        .filter(|it| {
            if let Some(sid) = filter_sub {
                if it.sub_id != sid {
                    return false;
                }
            }
            if let Some(ref t) = filter_tag {
                if !it
                    .tags
                    .iter()
                    .any(|x| x.trim().trim_start_matches('#').to_lowercase() == *t)
                {
                    return false;
                }
            }
            if let Some(ref l) = filter_lang {
                if !it.lang.to_ascii_lowercase().starts_with(l) {
                    return false;
                }
            }
            if unread_only && !it.is_unread {
                return false;
            }
            if let Some(ref q) = filter_q {
                let hay = format!(
                    "{} {} {} {}",
                    it.title,
                    it.summary,
                    it.sub_title,
                    it.tags.join(" ")
                )
                .to_lowercase();
                if !hay.contains(q) {
                    return false;
                }
            }
            match lens.as_str() {
                "deep" => {
                    it.item_kind == "book"
                        || (it.item_kind == "article"
                            && (it.word_count >= 120 || it.has_full_content))
                }
                "threads" => it.item_kind == "thread",
                "media" => it.has_media,
                _ => true,
            }
        })
        .collect();

    // Transparent Lens Scoring (`w2 = 0` — strictly zero paid/sponsored signals!).
    let now = Utc::now();
    for it in &mut filtered {
        let age_days = parse_rfc3339_age_days(&it.published_at, now);
        let recency = 1.0 / (1.0 + age_days / 14.0);
        match lens.as_str() {
            "deep" => {
                it.score = recency + (it.reading_minutes.min(20) as f64) * 0.01;
                it.match_reason = Some(if it.item_kind == "book" {
                    "Offline .oru book".to_string()
                } else {
                    format!("~{} min deep read", it.reading_minutes)
                });
            }
            "quiet" => {
                let freq = *source_counts.get(&it.sub_id).unwrap_or(&1) as f64;
                // Anti-flood logarithmic dampening: frequent feeds never drown out quiet writers.
                let quiet_boost = 1.0 / (1.0 + freq.ln());
                it.score = recency * 0.55 + quiet_boost * 0.45;
                if freq <= 8.0 {
                    it.match_reason = Some(format!(
                        "Quiet voice · {} item{} in library",
                        freq as usize,
                        if freq as usize == 1 { "" } else { "s" }
                    ));
                }
            }
            "for_you" => {
                let mut matched_tags: Vec<String> = Vec::new();
                let mut tag_score = 0.0f64;
                for t in &it.tags {
                    let norm = t.trim().trim_start_matches('#').to_lowercase();
                    if let Some(w) = tag_weights.get(&norm) {
                        tag_score += *w;
                        if matched_tags.len() < 3 && !matched_tags.contains(&norm) {
                            matched_tags.push(norm);
                        }
                    }
                }
                let mut kw_score = 0.0f64;
                for tok in tokenize_keywords(&it.title) {
                    if let Some(w) = kw_weights.get(&tok) {
                        kw_score += (*w).min(3.0);
                    }
                }
                let affinity = (tag_score * 1.4 + kw_score * 0.5).min(20.0) / 20.0;
                it.score = affinity * 0.72 + recency * 0.28;
                if !matched_tags.is_empty() {
                    it.match_reason = Some(format!(
                        "Matches your Saved tags: {}",
                        matched_tags
                            .iter()
                            .map(|t| format!("#{t}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                } else if kw_score > 0.0 {
                    it.match_reason = Some("Related to topics in your Saved archive".to_string());
                } else {
                    it.match_reason = Some("Recent from your followed sites".to_string());
                }
            }
            _ => {
                it.score = recency;
            }
        }
    }

    // Sort according to chosen transparent Lens.
    match lens.as_str() {
        "quiet" | "for_you" => {
            filtered.sort_by(|a, b| {
                b.score
                    .partial_cmp(&a.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| b.published_at.cmp(&a.published_at))
            });
        }
        _ => {
            filtered.sort_by(|a, b| b.published_at.cmp(&a.published_at));
        }
    }

    let total = filtered.len();
    let unread_total = filtered.iter().filter(|i| i.is_unread).count();
    let offset = query.offset.unwrap_or(0).min(total);
    let limit = query.limit.unwrap_or(60).clamp(1, 200);
    let items: Vec<UnifiedStreamItem> = filtered.into_iter().skip(offset).take(limit).collect();

    let mut tag_vec: Vec<(String, usize)> = all_tags.into_iter().collect();
    tag_vec.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let tags: Vec<String> = tag_vec.into_iter().take(30).map(|(k, _)| k).collect();

    let mut sources: Vec<StreamSourceFacet> = source_counts
        .into_iter()
        .filter_map(|(id, count)| {
            source_meta.get(&id).map(|(title, site_kind)| StreamSourceFacet {
                id,
                title: title.clone(),
                site_kind: site_kind.clone(),
                count,
            })
        })
        .collect();
    sources.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.title.cmp(&b.title)));

    let mut languages: Vec<String> = all_langs.into_iter().collect();
    languages.sort();

    UnifiedStreamResponse {
        lens,
        total,
        unread_total,
        items,
        tags,
        sources,
        languages,
        interest_tags,
    }
}

// ── PHASE 2: UNIFIED OFFLINE SEARCH ──────────────────────────────────────────

#[derive(Debug, Clone, Default, Deserialize)]
pub struct GlobalSearchQuery {
    #[serde(default)]
    pub q: String,
    /// `"all"` | `"notebooks"` | `"feeds"` | `"books"` | `"saved"`
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub lang: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GlobalSearchHit {
    /// `"notebook"` | `"feed"` | `"book"` | `"saved"`
    pub scope: String,
    pub title: String,
    pub subtitle: String,
    pub snippet: String,
    pub icon: String,
    pub score: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub book_slug: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_slug: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archive_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct GlobalSearchCounts {
    pub notebooks: usize,
    pub feeds: usize,
    pub books: usize,
    pub saved: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct GlobalSearchResponse {
    pub query: String,
    pub scope: String,
    pub total: usize,
    pub counts: GlobalSearchCounts,
    pub results: Vec<GlobalSearchHit>,
}

fn make_snippet(text: &str, needle_lower: &str, max_chars: usize) -> String {
    let lower = text.to_lowercase();
    if let Some(byte_idx) = lower.find(needle_lower) {
        let prefix_chars = lower[..byte_idx].chars().count();
        let start = prefix_chars.saturating_sub(45);
        let slice: String = text.chars().skip(start).take(max_chars).collect();
        if start > 0 {
            format!("…{}", slice.trim())
        } else {
            slice.trim().to_string()
        }
    } else {
        text.chars().take(max_chars).collect::<String>().trim().to_string()
    }
}

#[derive(Deserialize)]
struct OruSearchDoc {
    #[serde(default)]
    title: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    excerpt: String,
}

pub fn unified_search(workspace_dir: &Path, query: &GlobalSearchQuery) -> GlobalSearchResponse {
    let raw_q = query.q.trim().to_string();
    let scope = match query
        .scope
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("notebooks") => "notebooks",
        Some("feeds") => "feeds",
        Some("books") => "books",
        Some("saved") => "saved",
        _ => "all",
    }
    .to_string();

    if raw_q.is_empty() {
        return GlobalSearchResponse {
            query: raw_q,
            scope,
            total: 0,
            counts: GlobalSearchCounts::default(),
            results: Vec::new(),
        };
    }

    let q_low = raw_q.to_lowercase();
    let filter_lang = query
        .lang
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let filter_tag = query
        .tag
        .as_deref()
        .map(|s| s.trim().trim_start_matches('#').to_lowercase())
        .filter(|s| !s.is_empty());
    let limit = query.limit.unwrap_or(50).clamp(1, 150);

    let mut hits: Vec<GlobalSearchHit> = Vec::new();
    let mut counts = GlobalSearchCounts::default();

    // 1. Authored personal notebooks (`~/OruBooks`)
    if scope == "all" || scope == "notebooks" {
        if let Ok(books) = workspace::list_books(workspace_dir) {
            for b in books {
                if let Some(ref fl) = filter_lang {
                    if !b.default_locale.to_ascii_lowercase().starts_with(fl) {
                        continue;
                    }
                }
                if let Ok(detail) = workspace::load_book(workspace_dir, &b.slug) {
                    let book_hits = workspace::search_book(&detail, &raw_q);
                    for h in book_hits.into_iter().take(25) {
                        counts.notebooks += 1;
                        let score = if h.kind == "topic" { 9.5 } else { 7.0 };
                        hits.push(GlobalSearchHit {
                            scope: "notebook".to_string(),
                            title: h.entry_title,
                            subtitle: format!(
                                "{}{}",
                                b.title,
                                h.folder
                                    .as_deref()
                                    .map(|f| format!(" · {f}"))
                                    .unwrap_or_default()
                            ),
                            snippet: h.snippet,
                            icon: h.entry_icon,
                            score,
                            book_slug: Some(b.slug.clone()),
                            entry_slug: Some(h.entry_slug),
                            message_id: h.message_id,
                            sub_id: None,
                            item_id: None,
                            archive_path: None,
                            saved_id: None,
                            lang: Some(b.default_locale.clone()),
                            dir: Some(
                                if b.default_locale == "fa" || b.default_locale == "ar" {
                                    "rtl"
                                } else {
                                    "ltr"
                                }
                                .to_string(),
                            ),
                        });
                    }
                }
            }
        }
    }

    let subs = subscriptions::list_subscriptions(workspace_dir);

    // 2. Cached offline subscription feeds (`📰 Feeds`)
    if scope == "all" || scope == "feeds" {
        for sub in &subs {
            if let Some(cache) = storage::load_feed_cache(workspace_dir, &sub.id) {
                if let Some(ref fl) = filter_lang {
                    if !cache.lang.to_ascii_lowercase().starts_with(fl) {
                        continue;
                    }
                }
                for fi in &cache.items {
                    if let Some(ref ft) = filter_tag {
                        if !fi
                            .tags
                            .iter()
                            .any(|t| t.trim().trim_start_matches('#').to_lowercase() == *ft)
                        {
                            continue;
                        }
                    }
                    let title_hit = fi.title.to_lowercase().contains(&q_low);
                    let tag_hit = fi.tags.iter().any(|t| t.to_lowercase().contains(&q_low));
                    let summary_hit = fi.summary.to_lowercase().contains(&q_low);
                    let plain_body = if !title_hit && !summary_hit && !fi.content_html.is_empty() {
                        strip_html_plain(&fi.content_html)
                    } else {
                        String::new()
                    };
                    let body_hit = !plain_body.is_empty() && plain_body.to_lowercase().contains(&q_low);
                    if !(title_hit || tag_hit || summary_hit || body_hit) {
                        continue;
                    }
                    counts.feeds += 1;
                    let score = if title_hit {
                        10.0
                    } else if tag_hit {
                        8.5
                    } else if summary_hit {
                        7.5
                    } else {
                        6.0
                    };
                    let snippet = if body_hit {
                        make_snippet(&plain_body, &q_low, 180)
                    } else if !fi.summary.trim().is_empty() {
                        make_snippet(&fi.summary, &q_low, 180)
                    } else {
                        sub.title.clone()
                    };
                    hits.push(GlobalSearchHit {
                        scope: "feed".to_string(),
                        title: fi.title.clone(),
                        subtitle: format!("{} · {}", sub.title, if fi.kind == "thread" { "Thread" } else { "Article" }),
                        snippet,
                        icon: if fi.kind == "thread" { "🧵" } else { "📰" }.to_string(),
                        score,
                        book_slug: None,
                        entry_slug: None,
                        message_id: None,
                        sub_id: Some(sub.id.clone()),
                        item_id: Some(fi.id.clone()),
                        archive_path: None,
                        saved_id: None,
                        lang: Some(cache.lang.clone()),
                        dir: Some(cache.dir.clone()),
                    });
                }
            }
        }
    }

    // 3. Installed `.oru` books & hosted static `.zip` sites (`📖 .oru Books`)
    if scope == "all" || scope == "books" {
        for sub in &subs {
            if sub.installed_edition.is_none() {
                continue;
            }
            if let Some(ref fl) = filter_lang {
                let sl = sub.language.as_deref().unwrap_or("en").to_ascii_lowercase();
                if !sl.starts_with(fl) {
                    continue;
                }
            }
            let Ok(oru_path) = subscriptions::received_oru_path(workspace_dir, &sub.id) else {
                continue;
            };
            let Ok(arc) = OruArchive::open(&oru_path) else {
                continue;
            };
            let manifest = arc.manifest().clone();
            let mut matched_in_book = 0usize;

            // Search inside embedded `search-index.json` when available!
            if let Ok(payload) = arc.read_entry("search-index.json") {
                if payload.bytes.len() <= 8 * 1024 * 1024 {
                    let raw = &payload.bytes;
                    let docs: Vec<OruSearchDoc> = serde_json::from_slice(raw)
                        .or_else(|_| {
                            serde_json::from_slice::<serde_json::Value>(raw).map(|v| {
                                v.get("documents")
                                    .or_else(|| v.get("docs"))
                                    .or_else(|| v.get("items"))
                                    .and_then(|arr| serde_json::from_value(arr.clone()).ok())
                                    .unwrap_or_default()
                            })
                        })
                        .unwrap_or_default();

                    for doc in docs {
                        if matched_in_book >= 6 {
                            break;
                        }
                        let t_hit = doc.title.to_lowercase().contains(&q_low);
                        let b_text = if !doc.body.is_empty() { &doc.body } else { &doc.excerpt };
                        let b_hit = b_text.to_lowercase().contains(&q_low);
                        if !(t_hit || b_hit) {
                            continue;
                        }
                        counts.books += 1;
                        matched_in_book += 1;
                        let arch_path = if doc.path.is_empty() {
                            manifest.entry.clone()
                        } else if doc.path.starts_with("site/") {
                            doc.path.clone()
                        } else {
                            format!("site/{}", doc.path.trim_start_matches('/'))
                        };
                        hits.push(GlobalSearchHit {
                            scope: "book".to_string(),
                            title: if doc.title.is_empty() { sub.title.clone() } else { doc.title },
                            subtitle: format!("{} · Offline .oru Book", sub.title),
                            snippet: make_snippet(b_text, &q_low, 170),
                            icon: if sub.site_kind == "static_zip" { "📦" } else { "📖" }.to_string(),
                            score: if t_hit { 9.2 } else { 6.8 },
                            book_slug: None,
                            entry_slug: None,
                            message_id: None,
                            sub_id: Some(sub.id.clone()),
                            item_id: None,
                            archive_path: Some(arch_path),
                            saved_id: None,
                            lang: sub.language.clone(),
                            dir: sub.dir.clone(),
                        });
                    }
                }
            }

            // Fallback: match manifest title / description / TOC entries.
            if matched_in_book == 0 {
                for toc in &manifest.toc {
                    if toc.title.to_lowercase().contains(&q_low) {
                        counts.books += 1;
                        matched_in_book += 1;
                        hits.push(GlobalSearchHit {
                            scope: "book".to_string(),
                            title: toc.title.clone(),
                            subtitle: format!("{} · Chapter / Page", sub.title),
                            snippet: sub.description.clone(),
                            icon: if sub.site_kind == "static_zip" { "📦" } else { "📖" }.to_string(),
                            score: 8.8,
                            book_slug: None,
                            entry_slug: None,
                            message_id: None,
                            sub_id: Some(sub.id.clone()),
                            item_id: None,
                            archive_path: Some(toc.path.clone()),
                            saved_id: None,
                            lang: sub.language.clone(),
                            dir: sub.dir.clone(),
                        });
                        if matched_in_book >= 4 {
                            break;
                        }
                    }
                }
            }
            if matched_in_book == 0 {
                let hay = format!(
                    "{} {} {} {}",
                    sub.title,
                    sub.author,
                    sub.description,
                    sub.tags.join(" ")
                )
                .to_lowercase();
                if hay.contains(&q_low) {
                    counts.books += 1;
                    hits.push(GlobalSearchHit {
                        scope: "book".to_string(),
                        title: sub.title.clone(),
                        subtitle: if sub.site_kind == "static_zip" {
                            "Hosted Static Site".to_string()
                        } else {
                            "Offline .oru Book".to_string()
                        },
                        snippet: sub.description.clone(),
                        icon: if sub.site_kind == "static_zip" { "📦" } else { "📖" }.to_string(),
                        score: 8.5,
                        book_slug: None,
                        entry_slug: None,
                        message_id: None,
                        sub_id: Some(sub.id.clone()),
                        item_id: None,
                        archive_path: Some(manifest.entry),
                        saved_id: None,
                        lang: sub.language.clone(),
                        dir: sub.dir.clone(),
                    });
                }
            }
        }
    }

    // 4. Personal `🔖 Saved` archive
    if scope == "all" || scope == "saved" {
        let saved_res = saved::list_saved_response(
            workspace_dir,
            &SavedListQuery {
                q: Some(raw_q.clone()),
                tag: query.tag.clone(),
                ..Default::default()
            },
        );
        for item in saved_res.items.into_iter().take(25) {
            if let Some(ref fl) = filter_lang {
                let il = item.lang.as_deref().unwrap_or("en").to_ascii_lowercase();
                if !il.starts_with(fl) {
                    continue;
                }
            }
            counts.saved += 1;
            let title_hit = item.title.to_lowercase().contains(&q_low);
            let snippet_src = if !item.note.trim().is_empty() && item.note.to_lowercase().contains(&q_low) {
                item.note.clone()
            } else if !item.summary.trim().is_empty() {
                item.summary.clone()
            } else {
                strip_html_plain(&item.content_html)
            };
            hits.push(GlobalSearchHit {
                scope: "saved".to_string(),
                title: item.title,
                subtitle: format!(
                    "Saved · {}",
                    item.source_site_title.as_deref().unwrap_or(&item.kind)
                ),
                snippet: make_snippet(&snippet_src, &q_low, 170),
                icon: "🔖".to_string(),
                score: if title_hit { 9.8 } else { 7.8 },
                book_slug: None,
                entry_slug: None,
                message_id: None,
                sub_id: None,
                item_id: None,
                archive_path: None,
                saved_id: Some(item.id),
                lang: item.lang,
                dir: item.dir,
            });
        }
    }

    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.title.cmp(&b.title))
    });
    let total = counts.notebooks + counts.feeds + counts.books + counts.saved;
    hits.truncate(limit);

    GlobalSearchResponse {
        query: raw_q,
        scope,
        total,
        counts,
        results: hits,
    }
}

// ── PHASE 3: DECENTRALIZED STATIC CATALOGS & AUTHOR WEBRING ──────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredCatalog {
    pub id: String,
    /// `"builtin"` | `"network"` | `"lan"` | `"local"`
    pub source_kind: String,
    pub source: String,
    pub catalog: OruCatalog,
    pub added_at: String,
    #[serde(default)]
    pub last_refreshed_at: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CatalogRegistry {
    #[serde(default)]
    catalogs: Vec<StoredCatalog>,
    #[serde(default)]
    starter_dismissed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CatalogEntryView {
    #[serde(flatten)]
    pub entry: CatalogEntry,
    pub already_subscribed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CatalogView {
    pub id: String,
    pub source_kind: String,
    pub source: String,
    pub title: String,
    pub description: Option<String>,
    pub curator: Option<FeedAuthor>,
    pub icon: String,
    pub language: Option<String>,
    pub updated_at: String,
    pub last_refreshed_at: Option<String>,
    pub last_error: Option<String>,
    pub entries: Vec<CatalogEntryView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WebringItem {
    pub title: String,
    pub url: String,
    pub description: Option<String>,
    pub language: Option<String>,
    pub tags: Vec<String>,
    pub recommended_by: Vec<String>,
    pub already_subscribed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExploreDirectoryResponse {
    pub catalogs: Vec<CatalogView>,
    pub webring: Vec<WebringItem>,
}

fn catalogs_path(workspace_dir: &Path) -> PathBuf {
    workspace_dir.join(RECEIVED_DIR).join(CATALOGS_FILE)
}

fn built_in_starter_catalog() -> StoredCatalog {
    StoredCatalog {
        id: "starter-oru-showcase".to_string(),
        source_kind: "builtin".to_string(),
        source: "builtin://oru-starter-catalog".to_string(),
        catalog: OruCatalog {
            oru_catalog_version: ORU_CATALOG_VERSION.to_string(),
            catalog_id: "org.oru.starter".to_string(),
            title: "Oru Open Starter Shelf".to_string(),
            description: Some(
                "A calm starting directory of native Level-2 Oru websites and independent web examples. Add any community oru-catalog.json URL to expand your Explore space."
                    .to_string(),
            ),
            curator: Some(FeedAuthor {
                name: "Oru Ecosystem".to_string(),
                url: Some("https://github.com/seyalco/Oru-Studio".to_string()),
            }),
            icon: Some("🧭".to_string()),
            language: Some("multi".to_string()),
            updated_at: "2026-12-29T00:00:00Z".to_string(),
            entries: vec![
                CatalogEntry {
                    title: "Seyalcraft (فارسی)".to_string(),
                    url: "https://fa.seyalcraft.net".to_string(),
                    kind: Some("oru".to_string()),
                    author: Some("Seyal".to_string()),
                    description: Some(
                        "نوشته‌ها، یادداشت‌ها و مقالات عمیق با پشتیبانی کامل از نسخه آفلاین .oru و تعامل خوانندگان."
                            .to_string(),
                    ),
                    language: Some("fa".to_string()),
                    dir: Some("rtl".to_string()),
                    favicon_url: Some("https://fa.seyalcraft.net/favicon.svg".to_string()),
                    tags: vec!["persian".to_string(), "essays".to_string(), "tech".to_string(), "oru".to_string()],
                    format: Some("article".to_string()),
                    featured_note: Some("Reference Level-2 Varen-Astrocore site with native .oru book + Feed + interactions.".to_string()),
                },
                CatalogEntry {
                    title: "Seyal Writes (English)".to_string(),
                    url: "https://en.seyalcraft.net".to_string(),
                    kind: Some("oru".to_string()),
                    author: Some("Seyal".to_string()),
                    description: Some(
                        "Independent writing, essays, and threads published with full offline .oru editions."
                            .to_string(),
                    ),
                    language: Some("en".to_string()),
                    dir: Some("ltr".to_string()),
                    favicon_url: Some("https://en.seyalcraft.net/favicon.svg".to_string()),
                    tags: vec!["english".to_string(), "essays".to_string(), "indieweb".to_string(), "oru".to_string()],
                    format: Some("article".to_string()),
                    featured_note: Some("Reference Level-2 Oru site — switch freely between 📰 Feed and 📖 Book.".to_string()),
                },
            ],
        },
        added_at: "2026-12-29T00:00:00Z".to_string(),
        last_refreshed_at: None,
        last_error: None,
    }
}

fn load_catalog_registry(workspace_dir: &Path) -> CatalogRegistry {
    let path = catalogs_path(workspace_dir);
    let mut reg: CatalogRegistry = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    if reg.catalogs.is_empty() && !reg.starter_dismissed {
        reg.catalogs.push(built_in_starter_catalog());
    }
    reg
}

fn save_catalog_registry(workspace_dir: &Path, reg: &CatalogRegistry) -> Result<()> {
    let root = workspace_dir.join(RECEIVED_DIR);
    std::fs::create_dir_all(&root)?;
    let path = catalogs_path(workspace_dir);
    let tmp = root.join(format!("{CATALOGS_FILE}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec_pretty(reg)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

fn normalize_url_key(raw: &str) -> String {
    raw.trim()
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

fn subscribed_url_set(subs: &[ReceivedSubscription]) -> HashSet<String> {
    let mut set = HashSet::new();
    for s in subs {
        set.insert(normalize_url_key(&s.source));
        if let Some(ref u) = s.site_url {
            set.insert(normalize_url_key(u));
        }
        if let Some(ref r) = s.rss_feed_url {
            set.insert(normalize_url_key(r));
        }
    }
    set
}

pub fn list_explore_directory(workspace_dir: &Path) -> ExploreDirectoryResponse {
    let subs = subscriptions::list_subscriptions(workspace_dir);
    let sub_urls = subscribed_url_set(&subs);
    let reg = load_catalog_registry(workspace_dir);

    let catalogs: Vec<CatalogView> = reg
        .catalogs
        .into_iter()
        .map(|sc| CatalogView {
            id: sc.id,
            source_kind: sc.source_kind,
            source: sc.source,
            title: sc.catalog.title,
            description: sc.catalog.description,
            curator: sc.catalog.curator,
            icon: sc.catalog.icon.unwrap_or_else(|| "🧭".to_string()),
            language: sc.catalog.language,
            updated_at: sc.catalog.updated_at,
            last_refreshed_at: sc.last_refreshed_at,
            last_error: sc.last_error,
            entries: sc
                .catalog
                .entries
                .into_iter()
                .map(|entry| {
                    let already_subscribed = sub_urls.contains(&normalize_url_key(&entry.url));
                    CatalogEntryView {
                        entry,
                        already_subscribed,
                    }
                })
                .collect(),
        })
        .collect();

    // Aggregate Author Webring (`recommends`) from all subscribed sites.
    let mut webring_map: BTreeMap<String, WebringItem> = BTreeMap::new();
    for sub in &subs {
        for rec in &sub.recommends {
            let key = normalize_url_key(&rec.url);
            if key.is_empty() {
                continue;
            }
            let already_subscribed = sub_urls.contains(&key);
            let entry = webring_map.entry(key).or_insert_with(|| WebringItem {
                title: rec.title.clone(),
                url: rec.url.clone(),
                description: rec.description.clone(),
                language: rec.language.clone(),
                tags: rec.tags.clone(),
                recommended_by: Vec::new(),
                already_subscribed,
            });
            if !entry.recommended_by.iter().any(|x| x == &sub.title) {
                entry.recommended_by.push(sub.title.clone());
            }
        }
    }
    let mut webring: Vec<WebringItem> = webring_map.into_values().collect();
    webring.sort_by(|a, b| {
        b.recommended_by
            .len()
            .cmp(&a.recommended_by.len())
            .then_with(|| a.title.cmp(&b.title))
    });

    ExploreDirectoryResponse { catalogs, webring }
}

async fn fetch_catalog_from_source(workspace_dir: &Path, raw_source: &str) -> Result<OruCatalog> {
    let source = raw_source.trim();
    if source.is_empty() {
        return Err(StudioError::Publish(
            "Catalog URL or local file path cannot be empty.".into(),
        ));
    }
    let lower = source.to_ascii_lowercase();
    let bytes = if lower.starts_with("http://") || lower.starts_with("https://") {
        let client = network::build_http_client(workspace_dir, Duration::from_secs(30))?;
        let resp = client
            .get(source)
            .send()
            .await
            .map_err(|e| StudioError::Publish(format!("Failed to fetch catalog {source}: {e}")))?;
        if !resp.status().is_success() {
            return Err(StudioError::Publish(format!(
                "Catalog server returned HTTP {} for {source}",
                resp.status()
            )));
        }
        resp.bytes()
            .await
            .map_err(|e| StudioError::Publish(format!("Failed to read catalog response: {e}")))?
            .to_vec()
    } else {
        let p = Path::new(source);
        if !p.is_file() {
            return Err(StudioError::Publish(format!(
                "Local catalog file not found: {}",
                p.display()
            )));
        }
        std::fs::read(p)?
    };
    let catalog: OruCatalog = serde_json::from_slice(&bytes).map_err(|e| {
        StudioError::Publish(format!("Not a valid oru-catalog.json v1.0 file: {e}"))
    })?;
    catalog.validate()?;
    Ok(catalog)
}

pub async fn add_catalog(workspace_dir: &Path, raw_source: &str) -> Result<StoredCatalog> {
    let source = raw_source.trim().to_string();
    let catalog = fetch_catalog_from_source(workspace_dir, &source).await?;
    let source_kind = subscriptions::classify_source_kind(&source).to_string();
    let id = format!("cat-{}", &sha256_hex(source.as_bytes())[..12]);
    let now = now_rfc3339();

    let mut reg = load_catalog_registry(workspace_dir);
    if let Some(existing) = reg.catalogs.iter_mut().find(|c| c.id == id) {
        existing.catalog = catalog;
        existing.last_refreshed_at = Some(now);
        existing.last_error = None;
        let snap = existing.clone();
        save_catalog_registry(workspace_dir, &reg)?;
        return Ok(snap);
    }

    let stored = StoredCatalog {
        id,
        source_kind,
        source,
        catalog,
        added_at: now.clone(),
        last_refreshed_at: Some(now),
        last_error: None,
    };
    reg.catalogs.push(stored.clone());
    save_catalog_registry(workspace_dir, &reg)?;
    Ok(stored)
}

pub async fn refresh_catalog(workspace_dir: &Path, id: &str) -> Result<StoredCatalog> {
    let mut reg = load_catalog_registry(workspace_dir);
    let idx = reg
        .catalogs
        .iter()
        .position(|c| c.id == id)
        .ok_or_else(|| StudioError::BookNotFound(format!("catalog '{id}'")))?;
    if reg.catalogs[idx].source_kind == "builtin" {
        return Ok(reg.catalogs[idx].clone());
    }
    let source = reg.catalogs[idx].source.clone();
    match fetch_catalog_from_source(workspace_dir, &source).await {
        Ok(cat) => {
            reg.catalogs[idx].catalog = cat;
            reg.catalogs[idx].last_refreshed_at = Some(now_rfc3339());
            reg.catalogs[idx].last_error = None;
            let snap = reg.catalogs[idx].clone();
            save_catalog_registry(workspace_dir, &reg)?;
            Ok(snap)
        }
        Err(e) => {
            reg.catalogs[idx].last_error = Some(e.to_string());
            let _ = save_catalog_registry(workspace_dir, &reg);
            Err(e)
        }
    }
}

pub fn remove_catalog(workspace_dir: &Path, id: &str) -> Result<()> {
    let mut reg = load_catalog_registry(workspace_dir);
    let before = reg.catalogs.len();
    reg.catalogs.retain(|c| c.id != id);
    if reg.catalogs.len() == before {
        return Err(StudioError::BookNotFound(format!("catalog '{id}'")));
    }
    if id == "starter-oru-showcase" {
        reg.starter_dismissed = true;
    }
    save_catalog_registry(workspace_dir, &reg)?;
    Ok(())
}

// ── PHASE 4: CURATOR EXPORT, SUBSCRIPTION PACKS & OPML IMPORT/EXPORT ─────────

pub fn export_personal_catalog(
    workspace_dir: &Path,
    title: Option<&str>,
    curator_name: Option<&str>,
    description: Option<&str>,
) -> OruCatalog {
    let subs = subscriptions::list_subscriptions(workspace_dir);
    let entries: Vec<CatalogEntry> = subs
        .into_iter()
        .filter(|s| s.source_kind == "network" || s.source_kind == "lan")
        .filter_map(|s| {
            let url = s
                .site_url
                .clone()
                .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
                .unwrap_or_else(|| s.source.clone());
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return None;
            }
            Some(CatalogEntry {
                title: s.title,
                url,
                kind: Some(s.site_kind),
                author: (!s.author.trim().is_empty()).then_some(s.author),
                description: (!s.description.trim().is_empty()).then_some(s.description),
                language: s.language,
                dir: s.dir,
                favicon_url: s.favicon_url,
                tags: s.tags,
                format: Some("mixed".to_string()),
                featured_note: None,
            })
        })
        .collect();

    let clean_title = title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("My Oru Reading Shelf")
        .to_string();
    let slug_seed = sha256_hex(clean_title.as_bytes());
    OruCatalog {
        oru_catalog_version: ORU_CATALOG_VERSION.to_string(),
        catalog_id: format!("pack-{}", &slug_seed[..10]),
        title: clean_title,
        description: description
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                Some("Exported from Oru Studio — import or host anywhere as an oru-catalog.json.".to_string())
            }),
        curator: curator_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|n| FeedAuthor {
                name: n.to_string(),
                url: None,
            }),
        icon: Some("📚".to_string()),
        language: None,
        updated_at: now_rfc3339(),
        entries,
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn xml_unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

pub fn export_opml(workspace_dir: &Path, title: Option<&str>) -> String {
    let cat = export_personal_catalog(workspace_dir, title, None, None);
    let mut out = String::new();
    out.push_str(r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    out.push('\n');
    out.push_str(r#"<opml version="2.0">"#);
    out.push('\n');
    out.push_str("  <head>\n");
    out.push_str(&format!("    <title>{}</title>\n", xml_escape(&cat.title)));
    out.push_str(&format!("    <dateCreated>{}</dateCreated>\n", xml_escape(&cat.updated_at)));
    out.push_str("  </head>\n  <body>\n");
    for e in &cat.entries {
        let t = xml_escape(&e.title);
        let u = xml_escape(&e.url);
        let desc = e
            .description
            .as_deref()
            .map(|d| format!(r#" description="{}""#, xml_escape(d)))
            .unwrap_or_default();
        out.push_str(&format!(
            "    <outline type=\"rss\" text=\"{t}\" title=\"{t}\" xmlUrl=\"{u}\" htmlUrl=\"{u}\"{desc} />\n"
        ));
    }
    out.push_str("  </body>\n</opml>\n");
    out
}

#[derive(Debug, Clone, Serialize)]
pub struct ParsedPackResponse {
    /// `"oru_catalog"` | `"opml"`
    pub format: String,
    pub title: String,
    pub description: Option<String>,
    pub entries: Vec<CatalogEntryView>,
}

fn outline_tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)<outline\b([^>]*)/?>").unwrap())
}

fn xml_attr_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?i)([a-zA-Z_:][a-zA-Z0-9_.:-]*)\s*=\s*(?:"([^"]*)"|'([^']*)')"#).unwrap())
}

fn opml_title_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)<head>.*?<title>(.*?)</title>.*?</head>").unwrap())
}

pub fn parse_import_pack(workspace_dir: &Path, raw: &str) -> Result<ParsedPackResponse> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(StudioError::Publish(
            "Paste or upload an oru-catalog.json / .oru-pack.json or OPML XML file.".into(),
        ));
    }

    let subs = subscriptions::list_subscriptions(workspace_dir);
    let sub_urls = subscribed_url_set(&subs);

    // 1. Try OruCatalog JSON first.
    if trimmed.starts_with('{') {
        let cat: OruCatalog = serde_json::from_str(trimmed).map_err(|e| {
            StudioError::Publish(format!("Invalid Oru catalog/pack JSON: {e}"))
        })?;
        cat.validate()?;
        let entries = cat
            .entries
            .into_iter()
            .map(|entry| {
                let already_subscribed = sub_urls.contains(&normalize_url_key(&entry.url));
                CatalogEntryView {
                    entry,
                    already_subscribed,
                }
            })
            .collect();
        return Ok(ParsedPackResponse {
            format: "oru_catalog".to_string(),
            title: cat.title,
            description: cat.description,
            entries,
        });
    }

    // 2. Try OPML XML.
    if trimmed.contains("<opml") || trimmed.contains("<outline") {
        let title = opml_title_re()
            .captures(trimmed)
            .and_then(|c| c.get(1))
            .map(|m| xml_unescape(m.as_str().trim()))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Imported OPML Shelf".to_string());

        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for cap in outline_tag_re().captures_iter(trimmed) {
            let attrs_str = &cap[1];
            let mut attrs: HashMap<String, String> = HashMap::new();
            for ac in xml_attr_re().captures_iter(attrs_str) {
                let k = ac[1].to_ascii_lowercase();
                let v = ac
                    .get(2)
                    .or_else(|| ac.get(3))
                    .map(|m| xml_unescape(m.as_str().trim()))
                    .unwrap_or_default();
                attrs.insert(k, v);
            }
            let url = attrs
                .get("xmlurl")
                .or_else(|| attrs.get("htmlurl"))
                .or_else(|| attrs.get("url"))
                .cloned()
                .unwrap_or_default();
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                continue;
            }
            let norm_key = normalize_url_key(&url);
            if !seen.insert(norm_key.clone()) {
                continue;
            }
            let entry_title = attrs
                .get("title")
                .or_else(|| attrs.get("text"))
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| url.clone());
            let description = attrs.get("description").filter(|s| !s.is_empty()).cloned();
            let already_subscribed = sub_urls.contains(&norm_key);
            entries.push(CatalogEntryView {
                entry: CatalogEntry {
                    title: entry_title,
                    url,
                    kind: Some("rss_site".to_string()),
                    author: None,
                    description,
                    language: None,
                    dir: None,
                    favicon_url: None,
                    tags: Vec::new(),
                    format: Some("article".to_string()),
                    featured_note: None,
                },
                already_subscribed,
            });
        }
        if entries.is_empty() {
            return Err(StudioError::Publish(
                "No valid http(s) feed URLs found in the OPML file.".into(),
            ));
        }
        return Ok(ParsedPackResponse {
            format: "opml".to_string(),
            title,
            description: Some(format!("{} feed(s) parsed from OPML", entries.len())),
            entries,
        });
    }

    Err(StudioError::Publish(
        "Unrecognized file format — expected oru-catalog.json (.oru-pack.json) or OPML XML."
            .into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::saved::SaveRequest;
    use crate::storage::{FeedCache, FeedCacheItem};
    use crate::subscriptions::ReceivedSubscription;
    use oru_format::FeedRecommendation;

    fn seed_sub(ws: &Path, id: &str, title: &str, url: &str, recs: Vec<FeedRecommendation>) {
        let dir = ws.join(".oru-received");
        std::fs::create_dir_all(dir.join("books")).unwrap();
        let reg_path = dir.join("subscriptions.json");
        let mut reg: serde_json::Value = std::fs::read_to_string(&reg_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(|| serde_json::json!({ "subscriptions": [] }));
        let sub = ReceivedSubscription {
            id: id.to_string(),
            source: url.to_string(),
            source_kind: "network".to_string(),
            title: title.to_string(),
            author: "Author".to_string(),
            description: "Independent site".to_string(),
            book_id: id.to_string(),
            installed_edition: Some("1.0.0".to_string()),
            installed_sha256: Some("abc".to_string()),
            installed_size_bytes: 1024,
            installed_at: Some("2026-12-28T00:00:00Z".to_string()),
            available_edition: Some("1.0.0".to_string()),
            available_sha256: Some("abc".to_string()),
            available_changelog: None,
            available_size_bytes: Some(1024),
            available_published_at: Some("2026-12-28T00:00:00Z".to_string()),
            has_update: false,
            auto_update: true,
            last_checked_at: None,
            last_sync_strategy: None,
            last_sync_summary: None,
            last_error: None,
            oru_filename: format!("{id}.oru"),
            added_at: "2026-12-28T00:00:00Z".to_string(),
            site_kind: "oru".to_string(),
            site_url: Some(url.to_string()),
            rss_feed_url: Some(format!("{url}/rss.xml")),
            language: Some("en".to_string()),
            dir: Some("ltr".to_string()),
            favicon_url: None,
            sync_policy: None,
            max_cache_bytes: None,
            pinned_offline: false,
            unread_count: 1,
            last_read_item_id: None,
            last_read_at: None,
            interactions: None,
            sync_manifest_url: None,
            sync_objects_base: None,
            tags: vec!["indieweb".to_string()],
            recommends: recs,
        };
        // Also touch a dummy .oru file so `list_subscriptions` sees it as installed.
        std::fs::write(dir.join("books").join(format!("{id}.oru")), b"dummy").unwrap();
        reg["subscriptions"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::to_value(sub).unwrap());
        std::fs::write(&reg_path, serde_json::to_vec_pretty(&reg).unwrap()).unwrap();
    }

    fn seed_feed_cache(ws: &Path, sub_id: &str, title: &str, items: Vec<FeedCacheItem>) {
        let p = storage::feed_cache_path(ws, sub_id);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let fc = FeedCache {
            title: title.to_string(),
            site_url: format!("https://{sub_id}.example.com"),
            author: "Writer".to_string(),
            description: "Desc".to_string(),
            lang: "en".to_string(),
            dir: "ltr".to_string(),
            updated_at: Some("2026-12-28T12:00:00Z".to_string()),
            favicon_url: None,
            fetched_at: "2026-12-28T12:00:00Z".to_string(),
            items,
            omitted: Vec::new(),
            interactions: None,
            media: Vec::new(),
        };
        std::fs::write(&p, serde_json::to_vec_pretty(&fc).unwrap()).unwrap();
    }

    #[test]
    fn unified_stream_lenses_global_search_webring_and_opml_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = tmp.path();

        seed_sub(
            ws,
            "sub-loud",
            "Daily Firehose",
            "https://firehose.example.com",
            vec![FeedRecommendation {
                title: "Quiet Philosophy".to_string(),
                url: "https://philo.example.com".to_string(),
                description: Some("Deep slow essays".to_string()),
                language: Some("en".to_string()),
                tags: vec!["philosophy".to_string()],
            }],
        );
        seed_sub(
            ws,
            "sub-quiet",
            "Rust Craft",
            "https://rustcraft.example.com",
            vec![],
        );

        // Loud source publishes 12 short threads; quiet source publishes 1 deep Rust article with media.
        let mut loud_items = Vec::new();
        for i in 0..12 {
            loud_items.push(FeedCacheItem {
                id: format!("t-{i}"),
                title: format!("Quick Update #{i}"),
                summary: "Short note".to_string(),
                link: format!("https://firehose.example.com/t/{i}"),
                published_at: format!("2026-12-28T10:{i:02}:00Z"),
                kind: "thread".to_string(),
                tags: vec!["news".to_string()],
                content_html: "<p>Quick thought.</p>".to_string(),
                thread_id: Some(i),
                discussion_url: None,
                has_full_content: false,
            });
        }
        seed_feed_cache(ws, "sub-loud", "Daily Firehose", loud_items);

        let long_body = format!(
            "<article><p>{}</p><img src=\"/api/subscriptions/sub-quiet/feed-media/fig.png\" /></article>",
            "Rust architecture systems design offline local first ".repeat(35)
        );
        seed_feed_cache(
            ws,
            "sub-quiet",
            "Rust Craft",
            vec![FeedCacheItem {
                id: "deep-1".to_string(),
                title: "Local-First Rust Architecture".to_string(),
                summary: "Deep guide to offline software.".to_string(),
                link: "https://rustcraft.example.com/deep-1".to_string(),
                published_at: "2026-12-28T09:00:00Z".to_string(),
                kind: "post".to_string(),
                tags: vec!["rust".to_string(), "local-first".to_string()],
                content_html: long_body,
                thread_id: None,
                discussion_url: None,
                has_full_content: true,
            }],
        );

        // Save a Rust memo so `for_you` local lens learns `#rust` transparently.
        saved::create_saved(
            ws,
            &SaveRequest {
                kind: Some("memo".to_string()),
                title: Some("Rust study note".to_string()),
                summary: Some("Local-first apps".to_string()),
                tags: Some(vec!["rust".to_string()]),
                ..Default::default()
            },
        )
        .unwrap();

        // Deep lens returns ONLY the deep article.
        let deep = build_unified_stream(
            ws,
            &StreamQuery {
                lens: Some("deep".to_string()),
                ..Default::default()
            },
        );
        assert_eq!(deep.total, 1);
        assert_eq!(deep.items[0].title, "Local-First Rust Architecture");

        // Threads lens returns the 12 short threads.
        let threads = build_unified_stream(
            ws,
            &StreamQuery {
                lens: Some("threads".to_string()),
                ..Default::default()
            },
        );
        assert_eq!(threads.total, 12);

        // Media lens returns the item containing <img>.
        let media = build_unified_stream(
            ws,
            &StreamQuery {
                lens: Some("media".to_string()),
                ..Default::default()
            },
        );
        assert_eq!(media.total, 1);

        // For You (Local) ranks the Rust article #1 and explains why transparently!
        let for_you = build_unified_stream(
            ws,
            &StreamQuery {
                lens: Some("for_you".to_string()),
                ..Default::default()
            },
        );
        assert_eq!(for_you.items[0].title, "Local-First Rust Architecture");
        assert!(for_you.items[0]
            .match_reason
            .as_deref()
            .unwrap_or("")
            .contains("#rust"));
        assert!(for_you.interest_tags.contains(&"rust".to_string()));

        // Quiet Gems lifts the 1-post quiet author above the 12-post firehose!
        let quiet = build_unified_stream(
            ws,
            &StreamQuery {
                lens: Some("quiet".to_string()),
                ..Default::default()
            },
        );
        assert_eq!(quiet.items[0].sub_id, "sub-quiet");

        // Global offline search finds across feeds + saved simultaneously.
        let search = unified_search(
            ws,
            &GlobalSearchQuery {
                q: "Rust".to_string(),
                ..Default::default()
            },
        );
        assert!(search.counts.feeds >= 1);
        assert!(search.counts.saved >= 1);

        // Webring aggregates recommendations from followed sites.
        let dir = list_explore_directory(ws);
        assert!(!dir.catalogs.is_empty());
        assert_eq!(dir.webring.len(), 1);
        assert_eq!(dir.webring[0].title, "Quiet Philosophy");
        assert_eq!(dir.webring[0].recommended_by, vec!["Daily Firehose"]);

        // Export & import OPML + Oru Catalog pack roundtrip cleanly.
        let opml = export_opml(ws, Some("Test Shelf"));
        let parsed_opml = parse_import_pack(ws, &opml).unwrap();
        assert_eq!(parsed_opml.format, "opml");
        assert_eq!(parsed_opml.entries.len(), 2);
        assert!(parsed_opml.entries.iter().all(|e| e.already_subscribed));

        let cat_json = serde_json::to_string(&export_personal_catalog(ws, Some("My Pack"), Some("Seyal"), None)).unwrap();
        let parsed_cat = parse_import_pack(ws, &cat_json).unwrap();
        assert_eq!(parsed_cat.format, "oru_catalog");
        assert_eq!(parsed_cat.entries.len(), 2);
    }
}
