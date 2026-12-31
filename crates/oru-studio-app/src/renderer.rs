//! Zero-Node Base Book Renderer for Messenger-style Personal Wiki Entries and Rich Publishing
//! Components (`:::callout`, `:::quote`, `:::quiz`, `:::spoiler`, `:::table`, `:::embed`,
//! `[[wiki-link]]`, copyable code blocks, and inline voice/image/video cards).

use crate::workspace::{
    compute_backlinks, now_rfc3339, EntryDoc, EntryMessage, Result, StudioBookDetail,
};
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Renders `book` into `<book_dir>/dist/` with relative asset paths, two-column Topic Sidebar,
/// client-side offline full-text `search-index.json`, Date dividers, Backlinks, Pinned/Reply
/// quotes, custom voice speed controls, image lightbox, dark/light themes, and copied `public/media/`.
/// Renders the zero-Node static site into `<book>/dist/`.
///
/// `include_upcoming` decides whether notes still waiting for their scheduled
/// moment ship in the compiled `.oru`: by default they are embargoed from the
/// site, the offline search index and therefore delta sync, so a queued future
/// chapter cannot leak early through subscription updates.
pub fn render_instant_dist(book: &StudioBookDetail, include_upcoming: bool) -> Result<PathBuf> {
    let now = now_rfc3339();

    let embargoed;
    let book = if include_upcoming {
        book
    } else {
        let mut trimmed = book.clone();
        for e in &mut trimmed.entries {
            e.messages.retain(|m| !m.is_upcoming(&now));
        }
        embargoed = trimmed;
        &embargoed
    };

    let dist = book.path.join("dist");
    if dist.exists() {
        std::fs::remove_dir_all(&dist)?;
    }
    std::fs::create_dir_all(&dist)?;

    // Copy Local Media Vault (public/media/* -> dist/media/*) so oru-maker-core packs them STORE.
    let src_media = book.path.join("public/media");
    if src_media.is_dir() {
        let dst_media = dist.join("media");
        std::fs::create_dir_all(&dst_media)?;
        for entry in std::fs::read_dir(&src_media)? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                std::fs::copy(entry.path(), dst_media.join(entry.file_name()))?;
            }
        }
    }

    // Build slug -> (locale, title) map for [[wiki-link]] resolution and backlinks graph.
    let mut slug_map: HashMap<String, (String, String)> = HashMap::new();
    let mut by_locale: BTreeMap<String, Vec<&EntryDoc>> = BTreeMap::new();
    let mut search_docs: Vec<serde_json::Value> = Vec::new();
    for e in &book.entries {
        if e.archived {
            continue;
        }
        slug_map.insert(e.slug.clone(), (e.locale.clone(), e.title.clone()));
        by_locale.entry(e.locale.clone()).or_default().push(e);
        search_docs.push(serde_json::json!({
            "kind": "topic",
            "slug": e.slug,
            "locale": e.locale,
            "title": e.title,
            "icon": e.icon,
            "folder": e.folder,
            "tags": e.tags,
            "path": format!("{}/{}/index.html", e.locale, e.slug),
            "text": e.title,
        }));
        for m in &e.messages {
            let text_val = if !m.body.trim().is_empty() {
                m.body.chars().take(280).collect::<String>()
            } else {
                m.media_name.clone().unwrap_or_default()
            };
            if !text_val.is_empty() {
                search_docs.push(serde_json::json!({
                    "kind": "message",
                    "slug": e.slug,
                    "locale": e.locale,
                    "title": e.title,
                    "icon": e.icon,
                    "folder": e.folder,
                    "tags": e.tags,
                    "path": format!("{}/{}/index.html#{}", e.locale, e.slug, m.id),
                    "message_id": m.id,
                    "text": text_val,
                }));
            }
        }
    }
    if by_locale.is_empty() {
        by_locale.insert(book.meta.default_locale.clone(), Vec::new());
    }

    // Write offline search index (`dist/search-index.json` -> `site/search-index.json`)
    std::fs::write(
        dist.join("search-index.json"),
        serde_json::to_vec(&search_docs)?,
    )?;

    let backlinks_map = compute_backlinks(book);
    let locales: Vec<String> = by_locale.keys().cloned().collect();
    let mut full_css = book_stylesheet(&book.meta.accent_color);
    let custom_css_path = book.path.join("custom.css");
    if custom_css_path.is_file() {
        if let Ok(extra) = std::fs::read_to_string(&custom_css_path) {
            if !extra.trim().is_empty() {
                full_css.push_str("\n/* Custom Book CSS (custom.css) */\n");
                full_css.push_str(&extra);
                full_css.push('\n');
            }
        }
    }
    std::fs::write(dist.join("style.css"), full_css)?;

    let def_loc = if by_locale.contains_key(&book.meta.default_locale) {
        book.meta.default_locale.as_str()
    } else {
        locales[0].as_str()
    };
    std::fs::write(
        dist.join("index.html"),
        format!(
            r#"<!doctype html><html lang="{def_loc}"><head><meta charset="utf-8"/><meta http-equiv="refresh" content="0; url=./{def_loc}/index.html"/><title>{}</title></head><body><a href="./{def_loc}/index.html">Open Book</a></body></html>"#,
            escape_html(&book.meta.title)
        ),
    )?;

    for (loc, entries) in &by_locale {
        let loc_dir = dist.join(loc);
        std::fs::create_dir_all(&loc_dir)?;
        let dir = locale_dir(loc);

        // Build reusable sidebar nav HTML for this locale
        let build_sidebar = |active_slug: Option<&str>, to_loc_root: &str| -> String {
            let mut sb = format!(
                "<aside class=\"book-sidebar\" id=\"bookSidebar\">\
                   <div class=\"sb-search\"><input type=\"search\" id=\"oruSearchInput\" placeholder=\"{}\" autocomplete=\"off\"/><div id=\"oruSearchResults\" class=\"sb-results\" hidden></div></div>\
                   <nav class=\"sb-topics\">",
                if loc == "fa" { "جستجو در کتاب..." } else { "Search book..." }
            );
            for e in entries {
                let is_active = active_slug == Some(e.slug.as_str());
                let active_cls = if is_active { " active" } else { "" };
                let pin = if e.pinned { "📌 " } else { "" };
                let folder_tag = e
                    .folder
                    .as_deref()
                    .map(|f| format!("<span class=\"sb-folder\">{}</span>", escape_html(f)))
                    .unwrap_or_default();
                sb.push_str(&format!(
                    "<a class=\"sb-topic{active_cls}\" href=\"{to_loc_root}/{}/index.html\">\
                       <span class=\"sb-topic-title\">{pin}{} {}</span>\
                       <span class=\"sb-topic-meta\">{folder_tag}<span class=\"muted\">{}</span></span>\
                     </a>",
                    e.slug,
                    escape_html(&e.icon),
                    escape_html(&e.title),
                    e.messages.len()
                ));
            }
            sb.push_str("</nav></aside>");
            sb
        };

        // Locale landing page (`dist/<loc>/index.html`) showing folder-grouped topic cards.
        let mut landing = format!(
            "<section class=\"hero\"><h1>{}</h1><p class=\"muted\">{}</p></section>",
            escape_html(&book.meta.title),
            escape_html(&book.meta.description)
        );
        landing.push_str("<div class=\"entry-cards\">");
        for e in entries {
            let pin = if e.pinned { "<span class=\"pin-badge\">📌</span> " } else { "" };
            let folder_pill = e
                .folder
                .as_deref()
                .map(|f| format!("<span class=\"folder-pill\">{}</span>", escape_html(f)))
                .unwrap_or_default();
            let preview_snippet = e
                .messages
                .last()
                .map(|m| m.body.chars().take(130).collect::<String>())
                .unwrap_or_default();
            let tags_html: String = e
                .tags
                .iter()
                .map(|t| format!("<span class=\"tag\">#{}</span>", escape_html(t)))
                .collect::<Vec<_>>()
                .join(" ");
            landing.push_str(&format!(
                "<a class=\"entry-card\" href=\"./{}/index.html\">\
                   <div class=\"entry-card-top\"><strong>{pin}{} {}</strong><span class=\"muted\">{folder_pill} {} {}</span></div>\
                   <p class=\"muted\" dir=\"auto\">{}</p>\
                   <div class=\"entry-card-foot\">{tags_html}</div>\
                 </a>",
                e.slug,
                escape_html(&e.icon),
                escape_html(&e.title),
                e.messages.len(),
                if loc == "fa" { "یادداشت" } else { "notes" },
                escape_html(&preview_snippet)
            ));
        }
        landing.push_str("</div>");

        let landing_html = render_page_shell(
            &book.meta.title,
            loc,
            dir,
            "../style.css",
            "..",
            &locale_switcher_links(&locales, loc, ".."),
            &build_sidebar(None, "."),
            &landing,
            None,
        );
        std::fs::write(loc_dir.join("index.html"), landing_html)?;

        // Individual Entry Timeline Pages (`dist/<loc>/<entry_slug>/index.html`)
        for e in entries {
            let e_dir = loc_dir.join(&e.slug);
            std::fs::create_dir_all(&e_dir)?;

            let folder_pill = e
                .folder
                .as_deref()
                .map(|f| format!("<span class=\"folder-pill\">{}</span> ", escape_html(f)))
                .unwrap_or_default();
            let mut timeline = format!(
                "<div class=\"entry-head\"><h1>{} {}</h1><div class=\"muted\">{folder_pill}{}</div></div>",
                escape_html(&e.icon),
                escape_html(&e.title),
                e.tags
                    .iter()
                    .map(|t| format!("<span class=\"tag\">#{}</span>", escape_html(t)))
                    .collect::<Vec<_>>()
                    .join(" ")
            );

            // Pinned messages summary banner
            let pinned_msgs: Vec<&EntryMessage> = e.messages.iter().filter(|m| m.pinned).collect();
            if !pinned_msgs.is_empty() {
                timeline.push_str("<div class=\"pinned-strip\"><strong>📌 Pinned:</strong> ");
                for pm in &pinned_msgs {
                    let snip: String = pm.body.chars().take(70).collect();
                    timeline.push_str(&format!(
                        "<a class=\"pin-link\" href=\"#{}\">{}</a> ",
                        escape_attr(&pm.id),
                        escape_html(if snip.is_empty() { "Pinned note" } else { &snip })
                    ));
                }
                timeline.push_str("</div>");
            }

            // Map message IDs -> snippets for reply quotes
            let msg_lookup: HashMap<&str, &EntryMessage> =
                e.messages.iter().map(|m| (m.id.as_str(), m)).collect();

            timeline.push_str("<div class=\"timeline\">");
            let mut last_date = String::new();
            for msg in &e.messages {
                let day_key: String = msg.created_at.chars().take(10).collect();
                if !day_key.is_empty() && day_key != last_date {
                    timeline.push_str(&format!(
                        "<div class=\"date-divider\"><span>{}</span></div>",
                        escape_html(&day_key)
                    ));
                    last_date = day_key;
                }
                timeline.push_str(&render_message_bubble(msg, "../..", &slug_map, &msg_lookup));
            }
            timeline.push_str("</div>");

            // Backlinks footer ("Referenced By")
            if let Some(bls) = backlinks_map.get(&e.slug) {
                if !bls.is_empty() {
                    timeline.push_str("<section class=\"backlinks-box\"><h3>🔗 Referenced By</h3><ul>");
                    for bl in bls {
                        let target_loc = slug_map
                            .get(&bl.source_slug)
                            .map(|(l, _)| l.as_str())
                            .unwrap_or(loc.as_str());
                        timeline.push_str(&format!(
                            "<li><a href=\"../../{target_loc}/{}/index.html#{}\">{} {}</a><span class=\"muted\"> — {}</span></li>",
                            bl.source_slug,
                            escape_attr(&bl.message_id),
                            escape_html(&bl.source_icon),
                            escape_html(&bl.source_title),
                            escape_html(&bl.snippet)
                        ));
                    }
                    timeline.push_str("</ul></section>");
                }
            }

            let back_nav = format!(
                "<a href=\"../index.html\">← {}</a>",
                if loc == "fa" {
                    "بازگشت به فهرست موضوعات"
                } else {
                    "Back to All Topics"
                }
            );
            let page_html = render_page_shell(
                &e.title,
                loc,
                dir,
                "../../style.css",
                "../..",
                &locale_switcher_links(&locales, loc, "../.."),
                &build_sidebar(Some(&e.slug), ".."),
                &timeline,
                Some(&back_nav),
            );
            std::fs::write(e_dir.join("index.html"), page_html)?;
        }
    }

    Ok(dist)
}

fn render_single_media(kind: &str, url: &str, name: Option<&str>, to_root: &str) -> String {
    let resolved = if url.starts_with("media/") {
        format!("{to_root}/{url}")
    } else {
        url.to_string()
    };
    let label = escape_html(name.unwrap_or(url));
    let ext = Path::new(url)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "opus" | "mp3" | "m4a" | "ogg" | "oga" | "wav" | "flac" | "aac" | "webm"
            if kind == "voice" =>
        {
            format!(
                "<div class=\"voice-bubble\"><div class=\"voice-top\"><span class=\"voice-label\">🎙️ {label}</span><button type=\"button\" class=\"voice-speed-btn\">1x</button></div><audio controls preload=\"none\" src=\"{resolved}\"></audio></div>"
            )
        }
        "opus" | "mp3" | "m4a" | "ogg" | "oga" | "wav" | "flac" | "aac" => format!(
            "<div class=\"voice-bubble\"><div class=\"voice-top\"><span class=\"voice-label\">🎙️ {label}</span><button type=\"button\" class=\"voice-speed-btn\">1x</button></div><audio controls preload=\"none\" src=\"{resolved}\"></audio></div>"
        ),
        "mp4" | "mov" | "webm" | "mkv" => format!(
            "<figure class=\"media-box\"><video controls preload=\"none\" src=\"{resolved}\"></video><figcaption>{label}</figcaption></figure>"
        ),
        "png" | "jpg" | "jpeg" | "webp" | "avif" | "gif" | "svg" => format!(
            "<figure class=\"media-box\"><img class=\"oru-zoomable\" src=\"{resolved}\" alt=\"{label}\" loading=\"lazy\"/><figcaption>{label}</figcaption></figure>"
        ),
        _ if kind == "voice" => format!(
            "<div class=\"voice-bubble\"><div class=\"voice-top\"><span class=\"voice-label\">🎙️ {label}</span><button type=\"button\" class=\"voice-speed-btn\">1x</button></div><audio controls preload=\"none\" src=\"{resolved}\"></audio></div>"
        ),
        _ if kind == "video" => format!(
            "<figure class=\"media-box\"><video controls preload=\"none\" src=\"{resolved}\"></video><figcaption>{label}</figcaption></figure>"
        ),
        _ if kind == "image" => format!(
            "<figure class=\"media-box\"><img class=\"oru-zoomable\" src=\"{resolved}\" alt=\"{label}\" loading=\"lazy\"/><figcaption>{label}</figcaption></figure>"
        ),
        _ => format!(
            "<div class=\"file-pill\"><a href=\"{resolved}\" download>📎 {label}</a></div>"
        ),
    }
}

fn render_message_bubble(
    msg: &EntryMessage,
    to_root: &str,
    slug_map: &HashMap<String, (String, String)>,
    msg_lookup: &HashMap<&str, &EntryMessage>,
) -> String {
    let mut reply_html = String::new();
    if let Some(ref rid) = msg.reply_to {
        let quote_snip: String = msg_lookup
            .get(rid.as_str())
            .map(|m| m.body.chars().take(100).collect())
            .unwrap_or_else(|| "Original note".into());
        reply_html = format!(
            "<a class=\"reply-quote\" href=\"#{}\">↩ {}</a>",
            escape_attr(rid),
            escape_html(&quote_snip)
        );
    }

    let mut media_html = String::new();
    if let Some(url) = &msg.media_url {
        media_html.push_str(&render_single_media(
            &msg.kind,
            url,
            msg.media_name.as_deref(),
            to_root,
        ));
    }
    for att in &msg.attachments {
        media_html.push_str(&render_single_media(
            &att.kind,
            &att.media_url,
            Some(&att.media_name),
            to_root,
        ));
    }

    let body_html = if msg.body.trim().is_empty() {
        String::new()
    } else {
        render_markdown(&msg.body, to_root, slug_map)
    };

    let now = now_rfc3339();
    let is_upcoming = msg.is_upcoming(&now);
    let badges = format!(
        "{}{}{}",
        if msg.pinned { "📌 " } else { "" },
        if msg.starred { "⭐ " } else { "" },
        if is_upcoming { "⏳ Scheduled " } else { "" }
    );
    let star_cls = if msg.starred { " starred" } else { "" };
    let sched_cls = if is_upcoming { " upcoming" } else { "" };

    format!(
        "<article class=\"msg-bubble{star_cls}{sched_cls}\" id=\"{}\">{reply_html}{media_html}<div class=\"msg-body\" dir=\"auto\">{body_html}</div><footer class=\"msg-meta\">{badges}{}</footer></article>",
        escape_attr(&msg.id),
        escape_html(msg.effective_at())
    )
}

fn locale_dir(loc: &str) -> &'static str {
    if matches!(loc, "fa" | "ar" | "he" | "ur") {
        "rtl"
    } else {
        "ltr"
    }
}

fn locale_switcher_links(locales: &[String], current: &str, to_root: &str) -> String {
    locales
        .iter()
        .filter(|l| l.as_str() != current)
        .map(|l| {
            let label = match l.as_str() {
                "fa" => "فارسی",
                "en" => "English",
                "ar" => "العربية",
                other => other,
            };
            format!("<a href=\"{to_root}/{l}/index.html\">{label}</a>")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[allow(clippy::too_many_arguments)]
fn render_page_shell(
    title: &str,
    lang: &str,
    dir: &str,
    css_href: &str,
    to_root: &str,
    locale_links: &str,
    sidebar_html: &str,
    body_html: &str,
    footer_nav: Option<&str>,
) -> String {
    let theme_label = if lang == "fa" { "تم" } else { "Theme" };
    let menu_label = if lang == "fa" { "☰ موضوعات" } else { "☰ Topics" };
    let footer_block = footer_nav
        .map(|n| format!("<footer class=\"book-footer\">{n}</footer>"))
        .unwrap_or_default();

    format!(
        r#"<!doctype html>
<html lang="{lang}" dir="{dir}">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <title>{}</title>
    <link rel="stylesheet" href="{css_href}" />
  </head>
  <body>
    <div class="book-shell">
      {sidebar_html}
      <main class="book-main">
        <header class="book-header">
          <div class="book-header-left">
            <button type="button" class="oru-theme-btn sb-toggle" id="sbToggleBtn">{menu_label}</button>
            <strong>{}</strong>
          </div>
          <nav class="book-actions">
            {locale_links}
            <button type="button" class="oru-theme-btn" id="oruThemeBtn">{theme_label}</button>
          </nav>
        </header>
        {body_html}
        {footer_block}
      </main>
    </div>
    <div id="oruLightbox" class="oru-lightbox" hidden><img id="oruLightboxImg" alt=""/></div>
    <script>
      (() => {{
        const TO_ROOT = "{to_root}";
        const applyTheme = (t) => {{
          if (t === 'dark' || t === 'light') document.documentElement.setAttribute('data-theme', t);
        }};
        try {{
          if (window.self !== window.top) document.documentElement.classList.add('oru-embedded');
          const parentTheme = window.parent?.document?.documentElement?.getAttribute('data-theme');
          if (parentTheme) applyTheme(parentTheme);
          else {{
            const savedTheme = localStorage.getItem('oru-studio-theme');
            if (savedTheme) applyTheme(savedTheme);
          }}
        }} catch {{}}
        window.addEventListener('message', (ev) => {{
          if (ev.data && ev.data.type === 'oru:theme') applyTheme(ev.data.theme);
        }});
        if (window.oru?.getTheme) {{
          window.oru.getTheme().then(applyTheme);
          window.oru.onThemeChange(applyTheme);
        }}
        document.getElementById('oruThemeBtn')?.addEventListener('click', () => {{
          const cur = document.documentElement.getAttribute('data-theme');
          const dark = cur ? cur === 'dark' : matchMedia('(prefers-color-scheme: dark)').matches;
          applyTheme(dark ? 'light' : 'dark');
        }});
        document.getElementById('sbToggleBtn')?.addEventListener('click', () => {{
          document.getElementById('bookSidebar')?.classList.toggle('open');
        }});
        // Offline search powered by site/search-index.json
        let searchIndex = null;
        const sInput = document.getElementById('oruSearchInput');
        const sRes = document.getElementById('oruSearchResults');
        sInput?.addEventListener('input', async () => {{
          const q = (sInput.value || '').trim().toLowerCase();
          if (!q) {{ sRes.hidden = true; sRes.innerHTML = ''; return; }}
          if (!searchIndex) {{
            try {{ searchIndex = await (await fetch(TO_ROOT + '/search-index.json')).json(); }} catch {{ searchIndex = []; }}
          }}
          const hits = searchIndex.filter((d) =>
            (d.title || '').toLowerCase().includes(q) ||
            (d.text || '').toLowerCase().includes(q) ||
            (d.tags || []).some((t) => t.toLowerCase().includes(q))
          ).slice(0, 12);
          sRes.hidden = false;
          sRes.innerHTML = hits.length
            ? hits.map((h) => `<a href="${{TO_ROOT}}/${{h.path}}"><strong>${{h.icon || '📓'}} ${{h.title}}</strong><span>${{(h.text || '').slice(0, 75)}}</span></a>`).join('')
            : '<div class="muted" style="padding:0.4rem;">No matches</div>';
        }});
        // Voice speed control (1x / 1.25x / 1.5x / 2x)
        const speeds = [1, 1.25, 1.5, 2];
        document.querySelectorAll('.voice-speed-btn').forEach((btn) => {{
          let idx = 0;
          btn.addEventListener('click', () => {{
            idx = (idx + 1) % speeds.length;
            const audio = btn.closest('.voice-bubble')?.querySelector('audio');
            if (audio) audio.playbackRate = speeds[idx];
            btn.textContent = speeds[idx] + 'x';
          }});
        }});
        // Image lightbox
        const lb = document.getElementById('oruLightbox');
        const lbImg = document.getElementById('oruLightboxImg');
        document.querySelectorAll('img.oru-zoomable').forEach((img) => {{
          img.addEventListener('click', () => {{ lbImg.src = img.src; lb.hidden = false; }});
        }});
        lb?.addEventListener('click', () => {{ lb.hidden = true; }});
        document.querySelectorAll('.oru-spoiler').forEach((el) => {{
          el.addEventListener('click', () => el.classList.toggle('revealed'));
        }});
        document.querySelectorAll('.oru-tabs').forEach((tabs) => {{
          const btns = Array.from(tabs.querySelectorAll(':scope > .oru-tab-bar > .oru-tab-btn'));
          const panels = Array.from(tabs.querySelectorAll(':scope > .oru-tab-panels > .oru-tab-panel'));
          btns.forEach((btn, idx) => btn.addEventListener('click', () => {{
            btns.forEach((b, j) => b.classList.toggle('active', j === idx));
            panels.forEach((p, j) => p.hidden = j !== idx);
          }}));
        }});
        document.querySelectorAll('.oru-copy-btn').forEach((btn) => {{
          btn.addEventListener('click', async () => {{
            try {{
              await navigator.clipboard.writeText(btn.dataset.code || '');
              const t = btn.textContent; btn.textContent = '✓';
              setTimeout(() => btn.textContent = t, 1200);
            }} catch {{}}
          }});
        }});
        const storeGet = async (k) => window.oru?.getState ? window.oru.getState(k) : JSON.parse(localStorage.getItem('oru:' + k) || 'null');
        const storeSet = async (k, v) => window.oru?.setState ? window.oru.setState(k, v) : localStorage.setItem('oru:' + k, JSON.stringify(v));
        document.querySelectorAll('.oru-quiz').forEach(async (root) => {{
          const id = root.dataset.quizId;
          const correct = Number(root.dataset.correct);
          const fb = root.querySelector('.oru-quiz-fb');
          const btns = Array.from(root.querySelectorAll('.oru-quiz-opt'));
          const apply = (i) => {{
            btns.forEach((b, j) => {{
              b.classList.remove('correct', 'wrong');
              if (j === i) b.classList.add(j === correct ? 'correct' : 'wrong');
            }});
            if (fb) fb.textContent = (i === correct ? '✓ ' : '✗ ') + (btns[i]?.dataset.exp || '');
          }};
          const saved = await storeGet('quiz:' + id);
          if (saved && typeof saved.selected === 'number') apply(saved.selected);
          btns.forEach((b, idx) => b.addEventListener('click', async () => {{
            apply(idx);
            await storeSet('quiz:' + id, {{ selected: idx, solved: idx === correct }});
          }}));
        }});
      }})();
    </script>
  </body>
</html>
"#,
        escape_html(title),
        escape_html(title)
    )
}

/// Renders Markdown + Oru Studio rich publishing components (`:::callout`, `:::quote`, `:::quiz`,
/// `:::spoiler`, `:::table`, `:::embed`, MDX components `<Callout>`, `<QuoteFrame>`, `<Takeaway>`,
/// `<KeyPoints>`, `<Steps>`, `<Timeline>`, `<ProsCons>`, `<Accordion>`, `<Tabs>`, `<Checklist>`,
/// `<Terminal>`, `<Definition>`, `<Stat />`, `<Progress />`, `<Quiz>`, `<Embed />`, inline
/// `<Highlight>`, `<Badge>`, `<Kbd>`, `<Spoiler>`, `[[slug|Label]]` wiki links, fenced code, media).
pub fn render_markdown(
    md: &str,
    to_root: &str,
    slug_map: &HashMap<String, (String, String)>,
) -> String {
    let media_prefix = format!("{to_root}/media/");
    render_markdown_impl(md, to_root, &media_prefix, slug_map)
}

/// Renders Markdown + MDX components for live Studio preview (resolving `media/*` to `/media/<book>/*`).
pub fn render_markdown_for_studio(
    md: &str,
    book_slug: &str,
    slug_map: &HashMap<String, (String, String)>,
) -> String {
    let media_prefix = format!("/media/{book_slug}/");
    render_markdown_impl(md, "", &media_prefix, slug_map)
}

fn render_markdown_impl(
    md: &str,
    to_root: &str,
    media_prefix: &str,
    slug_map: &HashMap<String, (String, String)>,
) -> String {
    let lines: Vec<&str> = md.lines().collect();
    let mut out = String::new();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i].trim_end();
        let trimmed = line.trim();

        // Consecutive self-closing <Stat ... /> cards grouped in a responsive grid
        if trimmed.starts_with("<Stat") && trimmed.ends_with("/>") {
            out.push_str("<div class=\"oru-stat-grid\">");
            while i < lines.len() {
                let l = lines[i].trim();
                if l.starts_with("<Stat") && l.ends_with("/>") {
                    let attrs = parse_mdx_attrs(l);
                    let value = attrs.get("value").map(String::as_str).unwrap_or("—");
                    let label = attrs.get("label").map(String::as_str).unwrap_or("");
                    let note = attrs.get("note").map(String::as_str).unwrap_or("");
                    let note_html = if note.is_empty() {
                        String::new()
                    } else {
                        format!("<div class=\"oru-stat-note\">{}</div>", escape_html(note))
                    };
                    out.push_str(&format!(
                        "<div class=\"oru-stat\"><div class=\"oru-stat-val\">{}</div><div class=\"oru-stat-lbl\">{}</div>{note_html}</div>",
                        escape_html(value),
                        escape_html(label)
                    ));
                    i += 1;
                } else {
                    break;
                }
            }
            out.push_str("</div>");
            continue;
        }

        // Self-closing <Progress label="..." value="75" max="100" />
        if trimmed.starts_with("<Progress") && trimmed.ends_with("/>") {
            let attrs = parse_mdx_attrs(trimmed);
            let label = attrs.get("label").map(String::as_str).unwrap_or("Progress");
            let val: f64 = attrs
                .get("value")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0.0);
            let max: f64 = attrs
                .get("max")
                .and_then(|s| s.parse().ok())
                .filter(|m: &f64| *m > 0.0)
                .unwrap_or(100.0);
            let pct = ((val / max) * 100.0).clamp(0.0, 100.0).round() as u32;
            out.push_str(&format!(
                "<div class=\"oru-progress\"><div class=\"oru-progress-head\"><span>{}</span><strong>{pct}%</strong></div><div class=\"oru-progress-track\"><div class=\"oru-progress-fill\" style=\"width:{pct}%\"></div></div></div>",
                escape_html(label)
            ));
            i += 1;
            continue;
        }

        // Self-closing <Embed src="..." title="..." />
        if trimmed.starts_with("<Embed") && trimmed.ends_with("/>") {
            let attrs = parse_mdx_attrs(trimmed);
            let url = attrs.get("src").map(String::as_str).unwrap_or("");
            let caption = attrs
                .get("title")
                .map(String::as_str)
                .unwrap_or("External Embed");
            out.push_str(&render_embed_html(url, caption));
            i += 1;
            continue;
        }

        // Block MDX components: <Callout>, <QuoteFrame>, <Takeaway>, <KeyPoints>, <Steps>,
        // <Timeline>, <ProsCons>, <Accordion>, <Tabs>, <Checklist>, <Terminal>, <Definition>,
        // <Spoiler>, <Quiz>
        if let Some((tag, attrs, body_raw, next_i)) = try_parse_mdx_block(&lines, i) {
            i = next_i;
            match tag {
                "Callout" => {
                    let kind = attrs
                        .get("type")
                        .map(|s| s.to_ascii_lowercase())
                        .unwrap_or_else(|| "note".to_string());
                    let safe_kind = match kind.as_str() {
                        "tip" | "warning" | "important" | "success" => kind.as_str(),
                        _ => "note",
                    };
                    let icon = match safe_kind {
                        "tip" => "💡",
                        "warning" => "⚠️",
                        "important" => "❗",
                        "success" => "✅",
                        _ => "ℹ️",
                    };
                    let title = attrs
                        .get("title")
                        .map(String::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(safe_kind);
                    let inner = render_markdown_impl(&body_raw, to_root, media_prefix, slug_map);
                    out.push_str(&format!(
                        "<aside class=\"oru-callout callout-{safe_kind}\"><div class=\"callout-title\">{icon} {}</div><div class=\"callout-body\">{inner}</div></aside>",
                        escape_html(title)
                    ));
                }
                "QuoteFrame" => {
                    let variant = attrs
                        .get("variant")
                        .map(|s| s.to_ascii_lowercase())
                        .unwrap_or_else(|| "glow".to_string());
                    let safe_var = if variant == "minimal" { "minimal" } else { "glow" };
                    let author = attrs.get("author").map(String::as_str).unwrap_or("");
                    let cite = if author.is_empty() {
                        String::new()
                    } else {
                        format!("<cite>— {}</cite>", escape_html(author))
                    };
                    let inner = render_markdown_impl(&body_raw, to_root, media_prefix, slug_map);
                    out.push_str(&format!(
                        "<blockquote class=\"oru-quote quote-{safe_var}\"><div class=\"quote-body\">{inner}</div>{cite}</blockquote>"
                    ));
                }
                "Takeaway" => {
                    let title = attrs
                        .get("title")
                        .map(String::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Key Takeaway");
                    let inner = render_markdown_impl(&body_raw, to_root, media_prefix, slug_map);
                    out.push_str(&format!(
                        "<aside class=\"oru-takeaway\"><div class=\"takeaway-title\">🎯 {}</div><div class=\"takeaway-body\">{inner}</div></aside>",
                        escape_html(title)
                    ));
                }
                "KeyPoints" => {
                    let title = attrs
                        .get("title")
                        .map(String::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Key Points");
                    let mut items = String::new();
                    for raw_l in body_raw.lines() {
                        let l = raw_l.trim();
                        if l.is_empty() {
                            continue;
                        }
                        let text = l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")).unwrap_or(l);
                        items.push_str(&format!(
                            "<li>{}</li>",
                            render_inline(text, to_root, media_prefix, slug_map)
                        ));
                    }
                    out.push_str(&format!(
                        "<section class=\"oru-keypoints\"><h4>📌 {}</h4><ul>{items}</ul></section>",
                        escape_html(title)
                    ));
                }
                "Steps" => {
                    let title = attrs.get("title").map(String::as_str).unwrap_or("");
                    let head = if title.is_empty() {
                        String::new()
                    } else {
                        format!("<h4>🔢 {}</h4>", escape_html(title))
                    };
                    let mut items = String::new();
                    let mut step_num = 0usize;
                    for raw_l in body_raw.lines() {
                        let l = raw_l.trim();
                        if l.is_empty() {
                            continue;
                        }
                        step_num += 1;
                        let cleaned = strip_list_prefix(l);
                        let (st_title, st_desc) = cleaned
                            .split_once('|')
                            .map(|(a, b)| (a.trim(), b.trim()))
                            .unwrap_or((cleaned, ""));
                        let desc_html = if st_desc.is_empty() {
                            String::new()
                        } else {
                            format!(
                                "<div class=\"oru-step-desc\">{}</div>",
                                render_inline(st_desc, to_root, media_prefix, slug_map)
                            )
                        };
                        items.push_str(&format!(
                            "<li><span class=\"oru-step-num\">{step_num}</span><div class=\"oru-step-body\"><strong>{}</strong>{desc_html}</div></li>",
                            render_inline(st_title, to_root, media_prefix, slug_map)
                        ));
                    }
                    out.push_str(&format!(
                        "<section class=\"oru-steps\">{head}<ol class=\"oru-steps-list\">{items}</ol></section>"
                    ));
                }
                "Timeline" => {
                    let title = attrs.get("title").map(String::as_str).unwrap_or("");
                    let head = if title.is_empty() {
                        String::new()
                    } else {
                        format!("<h4>⏳ {}</h4>", escape_html(title))
                    };
                    let mut items = String::new();
                    for raw_l in body_raw.lines() {
                        let l = raw_l.trim();
                        if l.is_empty() {
                            continue;
                        }
                        let cleaned = l.strip_prefix("- ").unwrap_or(l);
                        let parts: Vec<&str> = cleaned.split('|').map(str::trim).collect();
                        let date = parts.first().copied().unwrap_or("");
                        let heading = parts.get(1).copied().unwrap_or("");
                        let detail = parts.get(2).copied().unwrap_or("");
                        items.push_str(&format!(
                            "<div class=\"oru-tl-item\"><div class=\"oru-tl-date\">{}</div><div class=\"oru-tl-content\"><strong>{}</strong>{}</div></div>",
                            escape_html(date),
                            render_inline(heading, to_root, media_prefix, slug_map),
                            if detail.is_empty() {
                                String::new()
                            } else {
                                format!(
                                    "<p>{}</p>",
                                    render_inline(detail, to_root, media_prefix, slug_map)
                                )
                            }
                        ));
                    }
                    out.push_str(&format!(
                        "<section class=\"oru-timeline\">{head}<div class=\"oru-timeline-items\">{items}</div></section>"
                    ));
                }
                "ProsCons" => {
                    let title = attrs.get("title").map(String::as_str).unwrap_or("");
                    let head = if title.is_empty() {
                        String::new()
                    } else {
                        format!("<h4>⚖️ {}</h4>", escape_html(title))
                    };
                    let mut pros = String::new();
                    let mut cons = String::new();
                    for raw_l in body_raw.lines() {
                        let l = raw_l.trim();
                        if let Some(p) = l.strip_prefix("+ ") {
                            pros.push_str(&format!(
                                "<li>{}</li>",
                                render_inline(p.trim(), to_root, media_prefix, slug_map)
                            ));
                        } else if let Some(c) = l.strip_prefix("- ") {
                            cons.push_str(&format!(
                                "<li>{}</li>",
                                render_inline(c.trim(), to_root, media_prefix, slug_map)
                            ));
                        }
                    }
                    out.push_str(&format!(
                        "<section class=\"oru-proscons\">{head}<div class=\"oru-proscons-grid\"><div class=\"oru-pros\"><strong>✓ Pros</strong><ul>{pros}</ul></div><div class=\"oru-cons\"><strong>✗ Cons</strong><ul>{cons}</ul></div></div></section>"
                    ));
                }
                "Accordion" => {
                    let title = attrs
                        .get("title")
                        .map(String::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Details");
                    let open_attr = if attrs.get("open").map(String::as_str) == Some("true") {
                        " open"
                    } else {
                        ""
                    };
                    let inner = render_markdown_impl(&body_raw, to_root, media_prefix, slug_map);
                    out.push_str(&format!(
                        "<details class=\"oru-accordion\"{open_attr}><summary>{}</summary><div class=\"oru-accordion-body\">{inner}</div></details>",
                        escape_html(title)
                    ));
                }
                "Tabs" => {
                    let tabs = parse_tabs_children(&body_raw);
                    if !tabs.is_empty() {
                        let mut bar = String::new();
                        let mut panels = String::new();
                        for (idx, (lbl, content)) in tabs.iter().enumerate() {
                            let active = if idx == 0 { " active" } else { "" };
                            let hidden = if idx == 0 { "" } else { " hidden" };
                            bar.push_str(&format!(
                                "<button type=\"button\" class=\"oru-tab-btn{active}\" role=\"tab\">{}</button>",
                                escape_html(lbl)
                            ));
                            let inner = render_markdown_impl(content, to_root, media_prefix, slug_map);
                            panels.push_str(&format!(
                                "<div class=\"oru-tab-panel\"{hidden}>{inner}</div>"
                            ));
                        }
                        out.push_str(&format!(
                            "<div class=\"oru-tabs\"><div class=\"oru-tab-bar\" role=\"tablist\">{bar}</div><div class=\"oru-tab-panels\">{panels}</div></div>"
                        ));
                    }
                }
                "Checklist" => {
                    let title = attrs.get("title").map(String::as_str).unwrap_or("");
                    let head = if title.is_empty() {
                        String::new()
                    } else {
                        format!("<h4>☑️ {}</h4>", escape_html(title))
                    };
                    let mut items = String::new();
                    for raw_l in body_raw.lines() {
                        let l = raw_l.trim();
                        if l.is_empty() {
                            continue;
                        }
                        let l = l.strip_prefix("- ").unwrap_or(l);
                        let (checked, text) = if let Some(rest) = l
                            .strip_prefix("[x] ")
                            .or_else(|| l.strip_prefix("[X] "))
                        {
                            (true, rest)
                        } else if let Some(rest) = l.strip_prefix("[ ] ") {
                            (false, rest)
                        } else {
                            (false, l)
                        };
                        let chk = if checked { " checked" } else { "" };
                        items.push_str(&format!(
                            "<label class=\"oru-check-item\"><input type=\"checkbox\"{chk}/><span>{}</span></label>",
                            render_inline(text, to_root, media_prefix, slug_map)
                        ));
                    }
                    out.push_str(&format!(
                        "<section class=\"oru-checklist\">{head}<div class=\"oru-check-list\">{items}</div></section>"
                    ));
                }
                "Terminal" => {
                    let title = attrs
                        .get("title")
                        .map(String::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("terminal");
                    let raw_code = body_raw.trim();
                    out.push_str(&format!(
                        "<div class=\"oru-terminal\" dir=\"ltr\"><div class=\"oru-term-bar\"><span class=\"term-dots\"><i></i><i></i><i></i></span><span class=\"term-title\">{}</span><button type=\"button\" class=\"oru-copy-btn\" data-code=\"{}\">Copy</button></div><pre><code>{}</code></pre></div>",
                        escape_html(title),
                        escape_attr(raw_code),
                        escape_html(raw_code)
                    ));
                }
                "Definition" => {
                    let term = attrs
                        .get("term")
                        .map(String::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Term");
                    let inner = render_markdown_impl(&body_raw, to_root, media_prefix, slug_map);
                    out.push_str(&format!(
                        "<dl class=\"oru-definition\"><dt>📖 {}</dt><dd>{inner}</dd></dl>",
                        escape_html(term)
                    ));
                }
                "Spoiler" => {
                    let label = attrs
                        .get("label")
                        .map(String::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Click to reveal");
                    let inner = render_markdown_impl(&body_raw, to_root, media_prefix, slug_map);
                    out.push_str(&format!(
                        "<div class=\"oru-spoiler-box\"><strong>{}</strong><div class=\"oru-spoiler\">{inner}</div></div>",
                        escape_html(label)
                    ));
                }
                "Quiz" => {
                    let qid = attrs
                        .get("id")
                        .map(String::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("q");
                    let question = attrs
                        .get("question")
                        .map(String::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Quiz");
                    let correct_idx: usize = attrs
                        .get("correct")
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0);
                    let mut opts_html = String::new();
                    for raw_l in body_raw.lines() {
                        let opt_line = raw_l.trim();
                        if let Some(opt_rest) = opt_line.strip_prefix("- ") {
                            let (label, exp) = opt_rest
                                .split_once('|')
                                .map(|(l, e)| (l.trim(), e.trim()))
                                .unwrap_or((opt_rest.trim(), ""));
                            opts_html.push_str(&format!(
                                "<button type=\"button\" class=\"oru-quiz-opt\" data-exp=\"{}\">{}</button>",
                                escape_attr(exp),
                                escape_html(label)
                            ));
                        }
                    }
                    out.push_str(&format!(
                        "<section class=\"oru-quiz\" data-quiz-id=\"{}\" data-correct=\"{correct_idx}\"><h3>{}</h3><div class=\"oru-quiz-opts\">{opts_html}</div><p class=\"oru-quiz-fb\"></p></section>",
                        escape_attr(qid),
                        escape_html(question)
                    ));
                }
                _ => {}
            }
            continue;
        }

        // Fenced code block
        if let Some(lang) = line.strip_prefix("```") {
            let lang_label = lang.trim();
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                code_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            let raw_code = code_lines.join("\n");
            out.push_str(&format!(
                "<div class=\"oru-codeblock\" dir=\"ltr\"><div class=\"oru-codebar\"><span>{}</span><button type=\"button\" class=\"oru-copy-btn\" data-code=\"{}\">Copy</button></div><pre><code>{}</code></pre></div>",
                escape_html(if lang_label.is_empty() { "code" } else { lang_label }),
                escape_attr(&raw_code),
                escape_html(&raw_code)
            ));
            continue;
        }

        // :::callout note|tip|warning|important | Title
        if let Some(rest) = line.strip_prefix(":::callout") {
            let (kind, title) = rest
                .split_once('|')
                .map(|(k, t)| (k.trim().to_ascii_lowercase(), t.trim()))
                .unwrap_or(("note".to_string(), rest.trim()));
            let safe_kind = match kind.as_str() {
                "tip" | "warning" | "important" | "success" => kind.as_str(),
                _ => "note",
            };
            i += 1;
            let mut body_lines = Vec::new();
            while i < lines.len() && lines[i].trim() != ":::" {
                body_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            out.push_str(&format!(
                "<aside class=\"oru-callout callout-{safe_kind}\"><div class=\"callout-title\">{}</div><div>{}</div></aside>",
                escape_html(if title.is_empty() { safe_kind } else { title }),
                render_inline(&body_lines.join(" "), to_root, media_prefix, slug_map)
            ));
            continue;
        }

        // :::quote glow|minimal | Attribution
        if let Some(rest) = line.strip_prefix(":::quote") {
            let (variant, author) = rest
                .split_once('|')
                .map(|(v, a)| (v.trim().to_ascii_lowercase(), a.trim()))
                .unwrap_or(("glow".to_string(), rest.trim()));
            let safe_var = if variant == "minimal" { "minimal" } else { "glow" };
            i += 1;
            let mut body_lines = Vec::new();
            while i < lines.len() && lines[i].trim() != ":::" {
                body_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            let cite = if author.is_empty() {
                String::new()
            } else {
                format!("<cite>— {}</cite>", escape_html(author))
            };
            out.push_str(&format!(
                "<blockquote class=\"oru-quote quote-{safe_var}\"><p>{}</p>{cite}</blockquote>",
                render_inline(&body_lines.join(" "), to_root, media_prefix, slug_map)
            ));
            continue;
        }

        // :::table (pipe-delimited rows, first row header)
        if line.starts_with(":::table") {
            i += 1;
            let mut rows: Vec<Vec<String>> = Vec::new();
            while i < lines.len() && lines[i].trim() != ":::" {
                let r = lines[i].trim();
                if !r.is_empty() {
                    rows.push(
                        r.split('|')
                            .map(|c| render_inline(c.trim(), to_root, media_prefix, slug_map))
                            .collect(),
                    );
                }
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            if !rows.is_empty() {
                out.push_str("<div class=\"table-wrap\"><table class=\"oru-table\"><thead><tr>");
                for h in &rows[0] {
                    out.push_str(&format!("<th>{h}</th>"));
                }
                out.push_str("</tr></thead><tbody>");
                for r in rows.iter().skip(1) {
                    out.push_str("<tr>");
                    for c in r {
                        out.push_str(&format!("<td>{c}</td>"));
                    }
                    out.push_str("</tr>");
                }
                out.push_str("</tbody></table></div>");
            }
            continue;
        }

        // :::spoiler [prompt]
        if let Some(rest) = line.strip_prefix(":::spoiler") {
            let prompt = rest.trim();
            i += 1;
            let mut body_lines = Vec::new();
            while i < lines.len() && lines[i].trim() != ":::" {
                body_lines.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            let inner = escape_html(&body_lines.join("\n"));
            let label = if prompt.is_empty() { "Spoiler" } else { prompt };
            out.push_str(&format!(
                "<div class=\"oru-spoiler-box\"><strong>{}</strong><p class=\"oru-spoiler\">{inner}</p></div>",
                escape_html(label)
            ));
            continue;
        }

        // :::quiz id | question | correct_index
        if let Some(rest) = line.strip_prefix(":::quiz") {
            let parts: Vec<&str> = rest.split('|').map(str::trim).collect();
            let qid = parts.first().copied().filter(|s| !s.is_empty()).unwrap_or("q");
            let question = parts.get(1).copied().unwrap_or("Quiz");
            let correct_idx: usize = parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
            i += 1;
            let mut opts_html = String::new();
            while i < lines.len() && lines[i].trim() != ":::" {
                let opt_line = lines[i].trim();
                if let Some(opt_rest) = opt_line.strip_prefix("- ") {
                    let (label, exp) = opt_rest
                        .split_once('|')
                        .map(|(l, e)| (l.trim(), e.trim()))
                        .unwrap_or((opt_rest.trim(), ""));
                    opts_html.push_str(&format!(
                        "<button type=\"button\" class=\"oru-quiz-opt\" data-exp=\"{}\">{}</button>",
                        escape_attr(exp),
                        escape_html(label)
                    ));
                }
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            out.push_str(&format!(
                "<section class=\"oru-quiz\" data-quiz-id=\"{}\" data-correct=\"{correct_idx}\"><h3>{}</h3><div class=\"oru-quiz-opts\">{opts_html}</div><p class=\"oru-quiz-fb\"></p></section>",
                escape_attr(qid),
                escape_html(question)
            ));
            continue;
        }

        // :::embed https://... | Optional caption
        if let Some(rest) = line.strip_prefix(":::embed") {
            let (url, caption) = rest
                .split_once('|')
                .map(|(u, c)| (u.trim(), c.trim()))
                .unwrap_or((rest.trim(), "External Embed"));
            i += 1;
            out.push_str(&render_embed_html(url, caption));
            continue;
        }

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        if let Some(h3) = line.strip_prefix("### ") {
            out.push_str(&format!("<h3>{}</h3>", render_inline(h3, to_root, media_prefix, slug_map)));
            i += 1;
            continue;
        }
        if let Some(h2) = line.strip_prefix("## ") {
            out.push_str(&format!("<h2>{}</h2>", render_inline(h2, to_root, media_prefix, slug_map)));
            i += 1;
            continue;
        }
        if let Some(h1) = line.strip_prefix("# ") {
            out.push_str(&format!("<h1>{}</h1>", render_inline(h1, to_root, media_prefix, slug_map)));
            i += 1;
            continue;
        }

        if line.trim_start().starts_with("- ") {
            out.push_str("<ul>");
            while i < lines.len() && lines[i].trim_start().starts_with("- ") {
                let item = lines[i].trim_start().strip_prefix("- ").unwrap_or("");
                out.push_str(&format!("<li>{}</li>", render_inline(item, to_root, media_prefix, slug_map)));
                i += 1;
            }
            out.push_str("</ul>");
            continue;
        }

        if line.trim_start().starts_with("> ") {
            let mut q = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with("> ") {
                q.push(lines[i].trim_start().strip_prefix("> ").unwrap_or(""));
                i += 1;
            }
            out.push_str(&format!(
                "<blockquote>{}</blockquote>",
                render_inline(&q.join(" "), to_root, media_prefix, slug_map)
            ));
            continue;
        }

        let mut p_lines = Vec::new();
        while i < lines.len() {
            let l = lines[i].trim();
            if l.is_empty()
                || l.starts_with('#')
                || l.starts_with("```")
                || l.starts_with(":::")
                || l.starts_with("- ")
                || l.starts_with("> ")
                || is_mdx_block_start(l)
            {
                break;
            }
            p_lines.push(l);
            i += 1;
        }
        if !p_lines.is_empty() {
            out.push_str(&format!(
                "<p>{}</p>",
                render_inline(&p_lines.join(" "), to_root, media_prefix, slug_map)
            ));
        } else {
            // Unrecognized line fallback to prevent infinite loop
            out.push_str(&format!(
                "<p>{}</p>",
                render_inline(trimmed, to_root, media_prefix, slug_map)
            ));
            i += 1;
        }
    }

    out
}

const MDX_BLOCK_TAGS: &[&str] = &[
    "Callout",
    "QuoteFrame",
    "Takeaway",
    "KeyPoints",
    "Steps",
    "Timeline",
    "ProsCons",
    "Accordion",
    "Tabs",
    "Checklist",
    "Terminal",
    "Definition",
    "Spoiler",
    "Quiz",
];

fn is_mdx_block_start(trimmed: &str) -> bool {
    if (trimmed.starts_with("<Stat")
        || trimmed.starts_with("<Progress")
        || trimmed.starts_with("<Embed"))
        && trimmed.ends_with("/>")
    {
        return true;
    }
    for &tag in MDX_BLOCK_TAGS {
        if let Some(rest) = trimmed.strip_prefix(&format!("<{tag}")) {
            if rest.is_empty()
                || rest.starts_with(' ')
                || rest.starts_with('>')
                || rest.starts_with('\t')
            {
                // Keep inline <Spoiler> inside paragraphs if no closing tag or if followed by prose on same line
                if tag == "Spoiler" {
                    let close = "</Spoiler>";
                    if let Some(end_pos) = trimmed.find(close) {
                        if end_pos + close.len() < trimmed.len() {
                            return false;
                        }
                    }
                }
                return true;
            }
        }
    }
    false
}

fn try_parse_mdx_block(
    lines: &[&str],
    start: usize,
) -> Option<(&'static str, HashMap<String, String>, String, usize)> {
    let first = lines[start].trim();
    let matched_tag = MDX_BLOCK_TAGS.iter().copied().find(|&tag| {
        first
            .strip_prefix(&format!("<{tag}"))
            .map(|r| r.starts_with(' ') || r.starts_with('>') || r.starts_with('\t'))
            .unwrap_or(false)
    })?;

    // If inline <Spoiler>...</Spoiler> has trailing prose on the same line, let inline renderer handle it
    let close_tag = format!("</{matched_tag}>");
    if matched_tag == "Spoiler" {
        if let Some(pos) = first.find(&close_tag) {
            if pos + close_tag.len() < first.len() {
                return None;
            }
        }
    }

    let gt_pos = first.find('>')?;
    let open_header = &first[..=gt_pos];
    if open_header.ends_with("/>") {
        return None;
    }
    let attrs = parse_mdx_attrs(open_header);
    let after_open = &first[gt_pos + 1..];

    // Single-line <Tag ...>body</Tag>
    if let Some(close_idx) = after_open.find(&close_tag) {
        let body = after_open[..close_idx].trim().to_string();
        return Some((matched_tag, attrs, body, start + 1));
    }

    // Multi-line block
    let mut body_lines: Vec<&str> = Vec::new();
    if !after_open.trim().is_empty() {
        body_lines.push(after_open);
    }
    let mut idx = start + 1;
    let mut found_close = false;
    while idx < lines.len() {
        let l = lines[idx];
        if let Some(pos) = l.find(&close_tag) {
            let before = &l[..pos];
            if !before.trim().is_empty() {
                body_lines.push(before);
            }
            idx += 1;
            found_close = true;
            break;
        }
        body_lines.push(l);
        idx += 1;
    }

    if !found_close {
        // Still render gracefully up to EOF so partial edits never crash preview
        return Some((matched_tag, attrs, body_lines.join("\n"), idx));
    }

    Some((matched_tag, attrs, body_lines.join("\n"), idx))
}

fn parse_mdx_attrs(header: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let re = Regex::new(r#"([A-Za-z_][A-Za-z0-9_-]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|\{([^}]*)\})"#)
        .unwrap();
    for cap in re.captures_iter(header) {
        let key = cap[1].to_string();
        let val = cap
            .get(2)
            .or_else(|| cap.get(3))
            .or_else(|| cap.get(4))
            .map(|m| m.as_str().trim().to_string())
            .unwrap_or_default();
        map.insert(key, val);
    }
    map
}

fn parse_tabs_children(body: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = body.lines().collect();
    let mut tabs = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i].trim();
        if l.starts_with("<Tab") && (l.contains('>') || l.contains("label=")) {
            if let Some(gt) = l.find('>') {
                let attrs = parse_mdx_attrs(&l[..=gt]);
                let label = attrs
                    .get("label")
                    .cloned()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("Tab {}", tabs.len() + 1));
                let after = &l[gt + 1..];
                if let Some(end_pos) = after.find("</Tab>") {
                    tabs.push((label, after[..end_pos].trim().to_string()));
                    i += 1;
                    continue;
                }
                let mut inner = Vec::new();
                if !after.trim().is_empty() {
                    inner.push(after);
                }
                i += 1;
                while i < lines.len() {
                    if let Some(pos) = lines[i].find("</Tab>") {
                        if !lines[i][..pos].trim().is_empty() {
                            inner.push(&lines[i][..pos]);
                        }
                        i += 1;
                        break;
                    }
                    inner.push(lines[i]);
                    i += 1;
                }
                tabs.push((label, inner.join("\n")));
                continue;
            }
        }
        i += 1;
    }
    tabs
}

fn strip_list_prefix(s: &str) -> &str {
    if let Some(rest) = s.strip_prefix("- ").or_else(|| s.strip_prefix("* ")) {
        return rest.trim();
    }
    if let Some(dot) = s.find(". ") {
        if dot > 0 && s[..dot].chars().all(|c| c.is_ascii_digit()) {
            return s[dot + 2..].trim();
        }
    }
    s
}

fn render_embed_html(url: &str, caption: &str) -> String {
    if url.contains("youtube.com/embed/") || url.contains("youtube-nocookie.com/embed/") {
        format!(
            "<figure class=\"media-box\"><iframe class=\"oru-embed-frame\" src=\"{}\" loading=\"lazy\" allowfullscreen></iframe><figcaption class=\"muted\">{}</figcaption></figure>",
            escape_attr(url),
            escape_html(caption)
        )
    } else {
        format!(
            "<div class=\"file-pill\"><strong>{}</strong> · <a href=\"{}\" target=\"_blank\" rel=\"noopener\">{}</a></div>",
            escape_html(caption),
            escape_attr(url),
            escape_html(url)
        )
    }
}

fn render_inline(
    text: &str,
    to_root: &str,
    media_prefix: &str,
    slug_map: &HashMap<String, (String, String)>,
) -> String {
    let mut s = escape_html(text);

    // Safe allowlisted inline MDX components (matched on escaped HTML so raw HTML/scripts remain inert)
    // <Highlight color="yellow|green|blue|pink">...</Highlight>
    let hl_re = Regex::new(r#"(?s)&lt;Highlight(?:\s+color=(?:&quot;|")?([a-zA-Z]+)(?:&quot;|")?)?\s*&gt;(.*?)&lt;/Highlight&gt;"#).unwrap();
    s = hl_re
        .replace_all(&s, |caps: &regex::Captures| {
            let color = caps.get(1).map(|m| m.as_str().to_ascii_lowercase()).unwrap_or_else(|| "yellow".into());
            let safe_color = match color.as_str() {
                "green" | "blue" | "pink" | "purple" => color.as_str(),
                _ => "yellow",
            };
            format!("<mark class=\"oru-hl hl-{safe_color}\">{}</mark>", &caps[2])
        })
        .into_owned();

    // <Badge tone="accent|success|warning|danger|muted">...</Badge>
    let badge_re = Regex::new(r#"(?s)&lt;Badge(?:\s+tone=(?:&quot;|")?([a-zA-Z]+)(?:&quot;|")?)?\s*&gt;(.*?)&lt;/Badge&gt;"#).unwrap();
    s = badge_re
        .replace_all(&s, |caps: &regex::Captures| {
            let tone = caps.get(1).map(|m| m.as_str().to_ascii_lowercase()).unwrap_or_else(|| "accent".into());
            let safe_tone = match tone.as_str() {
                "success" | "warning" | "danger" | "muted" => tone.as_str(),
                _ => "accent",
            };
            format!("<span class=\"oru-badge badge-{safe_tone}\">{}</span>", &caps[2])
        })
        .into_owned();

    // <Kbd>Ctrl+S</Kbd>
    let kbd_re = Regex::new(r"(?s)&lt;Kbd\s*&gt;(.*?)&lt;/Kbd&gt;").unwrap();
    s = kbd_re
        .replace_all(&s, |caps: &regex::Captures| {
            format!("<kbd class=\"oru-kbd\" dir=\"ltr\">{}</kbd>", &caps[1])
        })
        .into_owned();

    // Inline <Spoiler>hidden text</Spoiler>
    let sp_re = Regex::new(r"(?s)&lt;Spoiler\s*&gt;(.*?)&lt;/Spoiler&gt;").unwrap();
    s = sp_re
        .replace_all(&s, |caps: &regex::Captures| {
            format!("<span class=\"oru-spoiler oru-spoiler-inline\" title=\"Click to reveal\">{}</span>", &caps[1])
        })
        .into_owned();

    // Wiki internal cross-links: [[slug|Optional Label]]
    let wiki_re = Regex::new(r"\[\[([^\]|]+)(?:\|([^\]]+))?\]\]").unwrap();
    s = wiki_re
        .replace_all(&s, |caps: &regex::Captures| {
            let target_slug = caps[1].trim();
            let custom_label = caps.get(2).map(|m| m.as_str().trim());
            if let Some((target_loc, target_title)) = slug_map.get(target_slug) {
                let label = custom_label.unwrap_or(target_title.as_str());
                let href = if to_root.is_empty() {
                    format!("#entry-{target_slug}")
                } else {
                    format!("{to_root}/{target_loc}/{target_slug}/index.html")
                };
                format!(
                    "<a class=\"wiki-link\" data-wiki-slug=\"{}\" href=\"{href}\" title=\"{}\">{}</a>",
                    escape_attr(target_slug),
                    escape_attr(target_title),
                    escape_html(label)
                )
            } else {
                let label = custom_label.unwrap_or(target_slug);
                format!("<span class=\"wiki-missing\">{label}</span>")
            }
        })
        .into_owned();

    // Media ![alt](media/file.ext)
    let media_re = Regex::new(r"!\[([^\]]*)\]\(([^)]+)\)").unwrap();
    s = media_re
        .replace_all(&s, |caps: &regex::Captures| {
            let alt = &caps[1];
            let raw_src = &caps[2];
            let src = if let Some(rest) = raw_src.strip_prefix("media/") {
                format!("{media_prefix}{rest}")
            } else {
                raw_src.to_string()
            };
            let ext = Path::new(raw_src)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            match ext.as_str() {
                "opus" | "mp3" | "m4a" | "ogg" | "wav" => format!(
                    "<div class=\"voice-bubble\"><div class=\"voice-label\">🎙️ {alt}</div><audio controls preload=\"metadata\" src=\"{src}\"></audio></div>"
                ),
                "mp4" | "webm" | "mkv" => format!(
                    "<figure class=\"media-box\"><video controls preload=\"metadata\" src=\"{src}\"></video><figcaption>{alt}</figcaption></figure>"
                ),
                "png" | "jpg" | "jpeg" | "webp" | "avif" | "gif" | "svg" => format!(
                    "<figure class=\"media-box\"><img src=\"{src}\" alt=\"{alt}\" loading=\"lazy\"/><figcaption>{alt}</figcaption></figure>"
                ),
                _ => format!("<a class=\"file-pill\" href=\"{src}\" download>📎 {alt}</a>"),
            }
        })
        .into_owned();

    let link_re = Regex::new(r"\[([^\]]+)\]\(([^)]+)\)").unwrap();
    s = link_re
        .replace_all(&s, |caps: &regex::Captures| {
            format!("<a href=\"{}\">{}</a>", &caps[2], &caps[1])
        })
        .into_owned();

    let code_re = Regex::new(r"`([^`]+)`").unwrap();
    s = code_re
        .replace_all(&s, |caps: &regex::Captures| {
            format!("<code dir=\"ltr\">{}</code>", &caps[1])
        })
        .into_owned();

    let bold_re = Regex::new(r"\*\*([^*]+)\*\*").unwrap();
    s = bold_re
        .replace_all(&s, |caps: &regex::Captures| format!("<strong>{}</strong>", &caps[1]))
        .into_owned();

    let strike_re = Regex::new(r"~~([^~]+)~~").unwrap();
    s = strike_re
        .replace_all(&s, |caps: &regex::Captures| format!("<del>{}</del>", &caps[1]))
        .into_owned();

    let italic_re = Regex::new(r"\*([^*]+)\*").unwrap();
    s = italic_re
        .replace_all(&s, |caps: &regex::Captures| format!("<em>{}</em>", &caps[1]))
        .into_owned();

    s
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_attr(s: &str) -> String {
    escape_html(s).replace('"', "&quot;")
}

fn book_stylesheet(accent: &str) -> String {
    format!(
        r#":root {{
  --bg: #f8f6f1;
  --surface: #ffffff;
  --surface-2: #efece4;
  --fg: #1b1f2a;
  --muted: #5d6473;
  --accent: {accent};
  --border: #e5e0d5;
  color-scheme: light;
}}
@media (prefers-color-scheme: dark) {{
  :root:not([data-theme="light"]) {{
    --bg: #0b0f19;
    --surface: #131a2a;
    --surface-2: #1b2438;
    --fg: #eef2ff;
    --muted: #94a3b8;
    --border: #24304a;
    color-scheme: dark;
  }}
}}
:root[data-theme="dark"] {{
  --bg: #0b0f19;
  --surface: #131a2a;
  --surface-2: #1b2438;
  --fg: #eef2ff;
  --muted: #94a3b8;
  --border: #24304a;
  color-scheme: dark;
}}
:root[data-theme="light"] {{
  --bg: #f8f6f1;
  --surface: #ffffff;
  --surface-2: #efece4;
  --fg: #1b1f2a;
  --muted: #5d6473;
  --border: #e5e0d5;
  color-scheme: light;
}}
:root.oru-embedded #oruThemeBtn {{ display: none; }}
* {{ box-sizing: border-box; }}
body {{
  margin: 0;
  background: var(--bg);
  color: var(--fg);
  font-family: var(--oru-font-sans, "Vazirmatn", "Inter", system-ui, -apple-system, sans-serif);
  font-size: 0.98rem;
  line-height: 1.9;
  -webkit-font-smoothing: antialiased;
}}
.book-main {{
  max-inline-size: 48rem;
  margin-inline: auto;
  padding: 1.5rem 1.35rem 4rem;
}}
.book-header {{
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  align-items: center;
  gap: 0.75rem;
  padding-block-end: 0.85rem;
  margin-block-end: 1.45rem;
  border-block-end: 1px solid var(--border);
}}
.book-header strong {{ font-size: 1.05rem; letter-spacing: -0.01em; }}
.book-actions {{ display: flex; gap: 0.65rem; align-items: center; }}
.oru-theme-btn {{
  background: var(--surface-2);
  color: var(--fg);
  border: 1px solid var(--border);
  border-radius: 0.55rem;
  padding: 0.28rem 0.7rem;
  font: inherit;
  font-size: 0.82rem;
  cursor: pointer;
  transition: border-color 0.14s ease, color 0.14s ease;
}}
.oru-theme-btn:hover {{ border-color: var(--accent); color: var(--accent); }}
a {{ color: var(--accent); text-underline-offset: 0.2em; }}
h1, h2, h3 {{ line-height: 1.4; letter-spacing: -0.01em; }}
hr {{ border: none; border-block-start: 1px solid var(--border); margin-block: 1.25rem; }}
.muted {{ color: var(--muted); font-size: 0.86rem; }}
.entry-cards {{ display: grid; gap: 0.72rem; }}
.entry-card {{
  display: block;
  text-decoration: none;
  color: inherit;
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: 0.9rem;
  padding: 0.95rem 1.15rem;
  transition: border-color 0.14s ease, transform 0.12s ease;
}}
.entry-card:hover {{ border-color: var(--accent); transform: translateY(-1px); }}
.entry-card-top {{ display: flex; justify-content: space-between; gap: 0.5rem; align-items: center; }}
.timeline {{ display: flex; flex-direction: column; gap: 0.95rem; margin-block-start: 1.1rem; }}
.msg-bubble {{
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: 1rem;
  padding: 1.15rem 1.35rem;
}}
.msg-bubble > :first-child {{ margin-block-start: 0; }}
.msg-bubble > :last-child {{ margin-block-end: 0; }}
.msg-meta {{ font-size: 0.75rem; color: var(--muted); margin-block-start: 0.5rem; text-align: end; }}
.voice-bubble {{
  background: var(--surface-2);
  border-radius: 0.75rem;
  padding: 0.75rem 0.95rem;
  margin-block-end: 0.65rem;
}}
.voice-label {{ font-size: 0.85rem; font-weight: 600; margin-block-end: 0.45rem; }}
.voice-bubble audio {{ inline-size: 100%; }}
.oru-callout {{
  border-inline-start: 4px solid var(--accent);
  background: var(--surface-2);
  border-radius: 0.65rem;
  padding: 0.85rem 1rem;
  margin-block: 0.65rem;
}}
.callout-tip {{ border-inline-start-color: #10b981; }}
.callout-warning {{ border-inline-start-color: #f59e0b; }}
.callout-important {{ border-inline-start-color: #ef4444; }}
.callout-title {{ font-weight: 700; margin-block-end: 0.3rem; }}
.oru-quote {{
  margin: 0.8rem 0;
  padding: 0.95rem 1.2rem;
  border-radius: 0.85rem;
  border-inline-start: 4px solid var(--accent);
  background: rgba(99, 102, 241, 0.08);
}}
.oru-quote cite {{ display: block; margin-block-start: 0.4rem; color: var(--muted); font-size: 0.85rem; }}
.table-wrap {{ overflow-x: auto; margin-block: 0.8rem; }}
.oru-table {{ inline-size: 100%; border-collapse: collapse; }}
.oru-table th, .oru-table td {{ border: 1px solid var(--border); padding: 0.5rem 0.75rem; text-align: start; }}
.oru-table th {{ background: var(--surface-2); }}
.wiki-link {{ text-decoration: underline dotted; text-underline-offset: 0.2em; font-weight: 600; }}
.tag {{
  display: inline-block;
  font-size: 0.78rem;
  padding: 0.1rem 0.45rem;
  border-radius: 0.35rem;
  background: rgba(99, 102, 241, 0.14);
  margin-inline-end: 0.3rem;
}}
.oru-spoiler {{ filter: blur(6px); cursor: pointer; user-select: none; transition: filter 0.2s ease; }}
.oru-spoiler.revealed {{ filter: none; user-select: auto; }}
.oru-quiz-opts {{ display: grid; gap: 0.5rem; margin-block-start: 0.75rem; }}
.oru-quiz-opt {{
  text-align: start;
  padding: 0.6rem 0.9rem;
  border-radius: 0.6rem;
  border: 1px solid var(--border);
  background: transparent;
  color: inherit;
  font: inherit;
  cursor: pointer;
}}
.oru-quiz-opt.correct {{ border-color: #16a34a; background: rgba(22, 163, 74, 0.14); }}
.oru-quiz-opt.wrong {{ border-color: #dc2626; background: rgba(220, 38, 38, 0.14); }}
.oru-codeblock {{ border-radius: 0.75rem; overflow: hidden; background: #0f172a; color: #e2e8f0; margin-block: 0.85rem; }}
.oru-codebar {{ display: flex; justify-content: space-between; padding: 0.4rem 0.8rem; background: #1e293b; font-size: 0.8rem; }}
.oru-copy-btn {{ background: #334155; color: #fff; border: none; border-radius: 0.35rem; padding: 0.2rem 0.6rem; cursor: pointer; }}
.oru-codeblock pre {{ margin: 0; padding: 0.9rem; overflow-x: auto; }}
.media-box {{ margin: 0.9rem 0; }}
.media-box img, .media-box video {{ max-inline-size: 100%; border-radius: 0.75rem; }}
.oru-embed-frame {{ inline-size: 100%; aspect-ratio: 16 / 9; border: none; border-radius: 0.65rem; }}
.oru-callout .callout-body > :first-child, .oru-quote .quote-body > :first-child, .oru-takeaway .takeaway-body > :first-child {{ margin-block-start: 0; }}
.oru-callout .callout-body > :last-child, .oru-quote .quote-body > :last-child, .oru-takeaway .takeaway-body > :last-child {{ margin-block-end: 0; }}
.callout-success {{ border-inline-start-color: #16a34a; }}
.oru-quote.quote-minimal {{ background: transparent; border-inline-start-width: 3px; padding-block: 0.4rem; }}
.oru-takeaway {{
  background: linear-gradient(135deg, rgba(99, 102, 241, 0.14), rgba(16, 185, 129, 0.09));
  border: 1px solid var(--border);
  border-inline-start: 4px solid var(--accent);
  border-radius: 0.85rem;
  padding: 0.9rem 1.1rem;
  margin-block: 0.75rem;
}}
.takeaway-title {{ font-weight: 700; margin-block-end: 0.35rem; }}
.oru-keypoints, .oru-steps, .oru-timeline, .oru-proscons, .oru-checklist {{
  background: var(--surface-2);
  border: 1px solid var(--border);
  border-radius: 0.85rem;
  padding: 0.9rem 1.05rem;
  margin-block: 0.75rem;
}}
.oru-keypoints h4, .oru-steps h4, .oru-timeline h4, .oru-proscons h4, .oru-checklist h4 {{ margin: 0 0 0.55rem; font-size: 0.95rem; }}
.oru-keypoints ul {{ margin: 0; padding-inline-start: 1.25rem; }}
.oru-steps-list {{ list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 0.65rem; }}
.oru-steps-list li {{ display: flex; gap: 0.7rem; align-items: flex-start; }}
.oru-step-num {{
  flex: 0 0 auto;
  inline-size: 1.65rem;
  block-size: 1.65rem;
  border-radius: 999px;
  background: var(--accent);
  color: #fff;
  font-weight: 700;
  font-size: 0.82rem;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  margin-block-start: 0.1rem;
}}
.oru-step-desc {{ color: var(--muted); font-size: 0.88rem; margin-block-start: 0.15rem; }}
.oru-timeline-items {{ display: flex; flex-direction: column; gap: 0.75rem; border-inline-start: 2px solid var(--accent); padding-inline-start: 0.95rem; }}
.oru-tl-date {{ font-size: 0.78rem; font-weight: 700; color: var(--accent); }}
.oru-tl-content p {{ margin: 0.15rem 0 0; color: var(--muted); font-size: 0.88rem; }}
.oru-proscons-grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(12rem, 1fr)); gap: 0.75rem; }}
.oru-pros, .oru-cons {{ background: var(--surface); border-radius: 0.65rem; padding: 0.7rem 0.85rem; border: 1px solid var(--border); }}
.oru-pros {{ border-block-start: 3px solid #16a34a; }}
.oru-cons {{ border-block-start: 3px solid #dc2626; }}
.oru-pros ul, .oru-cons ul {{ margin: 0.4rem 0 0; padding-inline-start: 1.15rem; }}
.oru-accordion {{
  background: var(--surface-2);
  border: 1px solid var(--border);
  border-radius: 0.75rem;
  padding: 0.65rem 0.95rem;
  margin-block: 0.7rem;
}}
.oru-accordion summary {{ cursor: pointer; font-weight: 600; }}
.oru-accordion-body {{ margin-block-start: 0.55rem; padding-block-start: 0.5rem; border-block-start: 1px solid var(--border); }}
.oru-tabs {{ border: 1px solid var(--border); border-radius: 0.75rem; overflow: hidden; margin-block: 0.75rem; background: var(--surface); }}
.oru-tab-bar {{ display: flex; flex-wrap: wrap; gap: 0.25rem; padding: 0.35rem; background: var(--surface-2); border-block-end: 1px solid var(--border); }}
.oru-tab-btn {{ background: transparent; border: none; color: var(--muted); font: inherit; font-size: 0.85rem; padding: 0.35rem 0.75rem; border-radius: 0.5rem; cursor: pointer; }}
.oru-tab-btn.active {{ background: var(--surface); color: var(--fg); font-weight: 600; box-shadow: 0 1px 2px rgba(0,0,0,0.08); }}
.oru-tab-panel {{ padding: 0.85rem 1rem; }}
.oru-check-list {{ display: flex; flex-direction: column; gap: 0.4rem; }}
.oru-check-item {{ display: flex; align-items: center; gap: 0.55rem; cursor: pointer; }}
.oru-check-item input:checked + span {{ text-decoration: line-through; opacity: 0.65; }}
.oru-terminal {{ border-radius: 0.8rem; overflow: hidden; background: #090d16; color: #e2e8f0; margin-block: 0.8rem; border: 1px solid #1e293b; }}
.oru-term-bar {{ display: flex; align-items: center; justify-content: space-between; gap: 0.5rem; padding: 0.45rem 0.8rem; background: #111827; font-size: 0.78rem; color: #94a3b8; }}
.term-dots {{ display: inline-flex; gap: 0.32rem; }}
.term-dots i {{ display: inline-block; inline-size: 0.6rem; block-size: 0.6rem; border-radius: 999px; background: #475569; }}
.term-dots i:nth-child(1) {{ background: #ef4444; }}
.term-dots i:nth-child(2) {{ background: #f59e0b; }}
.term-dots i:nth-child(3) {{ background: #22c55e; }}
.oru-terminal pre {{ margin: 0; padding: 0.85rem 1rem; overflow-x: auto; font-family: ui-monospace, monospace; font-size: 0.86rem; }}
.oru-definition {{ background: var(--surface-2); border: 1px solid var(--border); border-radius: 0.75rem; padding: 0.8rem 1rem; margin-block: 0.75rem; }}
.oru-definition dt {{ font-weight: 700; margin-block-end: 0.3rem; }}
.oru-definition dd {{ margin: 0; color: var(--muted); }}
.oru-stat-grid {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(9rem, 1fr)); gap: 0.65rem; margin-block: 0.75rem; }}
.oru-stat {{ background: var(--surface-2); border: 1px solid var(--border); border-radius: 0.75rem; padding: 0.8rem 0.9rem; text-align: center; }}
.oru-stat-val {{ font-size: 1.45rem; font-weight: 800; color: var(--accent); line-height: 1.2; }}
.oru-stat-lbl {{ font-size: 0.82rem; font-weight: 600; margin-block-start: 0.2rem; }}
.oru-stat-note {{ font-size: 0.74rem; color: var(--muted); margin-block-start: 0.15rem; }}
.oru-progress {{ margin-block: 0.75rem; }}
.oru-progress-head {{ display: flex; justify-content: space-between; font-size: 0.85rem; margin-block-end: 0.3rem; }}
.oru-progress-track {{ block-size: 0.6rem; background: var(--surface-2); border-radius: 999px; overflow: hidden; border: 1px solid var(--border); }}
.oru-progress-fill {{ block-size: 100%; background: var(--accent); border-radius: 999px; }}
.oru-hl {{ padding: 0.05rem 0.32rem; border-radius: 0.3rem; color: inherit; }}
.oru-hl.hl-yellow {{ background: rgba(250, 204, 21, 0.32); }}
.oru-hl.hl-green {{ background: rgba(34, 197, 94, 0.25); }}
.oru-hl.hl-blue {{ background: rgba(59, 130, 246, 0.25); }}
.oru-hl.hl-pink {{ background: rgba(236, 72, 153, 0.25); }}
.oru-hl.hl-purple {{ background: rgba(168, 85, 247, 0.25); }}
.oru-badge {{ display: inline-block; font-size: 0.76rem; font-weight: 700; padding: 0.1rem 0.5rem; border-radius: 999px; vertical-align: middle; }}
.oru-badge.badge-accent {{ background: rgba(99, 102, 241, 0.18); color: var(--accent); }}
.oru-badge.badge-success {{ background: rgba(22, 163, 74, 0.18); color: #16a34a; }}
.oru-badge.badge-warning {{ background: rgba(245, 158, 11, 0.2); color: #d97706; }}
.oru-badge.badge-danger {{ background: rgba(220, 38, 38, 0.18); color: #dc2626; }}
.oru-badge.badge-muted {{ background: var(--surface-2); color: var(--muted); border: 1px solid var(--border); }}
.oru-kbd {{ display: inline-block; font-family: ui-monospace, monospace; font-size: 0.78rem; padding: 0.08rem 0.42rem; border-radius: 0.35rem; background: var(--surface-2); border: 1px solid var(--border); box-shadow: inset 0 -1px 0 var(--border); }}
.oru-spoiler-inline {{ display: inline-block; padding: 0 0.3rem; border-radius: 0.3rem; background: var(--surface-2); }}
.book-shell {{ display: grid; grid-template-columns: 17.5rem 1fr; min-block-size: 100vh; }}
.book-sidebar {{ background: var(--surface); border-inline-end: 1px solid var(--border); padding: 0.9rem; position: sticky; top: 0; block-size: 100vh; overflow-y: auto; display: flex; flex-direction: column; gap: 0.7rem; }}
.sb-search {{ position: relative; }}
.sb-search input {{ inline-size: 100%; font: inherit; font-size: 0.86rem; background: var(--surface-2); color: var(--fg); border: 1px solid var(--border); border-radius: 0.55rem; padding: 0.45rem 0.7rem; box-sizing: border-box; }}
.sb-results {{ margin-block-start: 0.35rem; background: var(--bg); border: 1px solid var(--border); border-radius: 0.55rem; max-block-size: 16rem; overflow: auto; display: flex; flex-direction: column; }}
.sb-results[hidden] {{ display: none; }}
.sb-results a {{ display: flex; flex-direction: column; padding: 0.45rem 0.65rem; text-decoration: none; border-block-end: 1px solid var(--border); font-size: 0.82rem; color: var(--fg); }}
.sb-results a span {{ color: var(--muted); font-size: 0.76rem; }}
.sb-topics {{ display: flex; flex-direction: column; gap: 0.25rem; }}
.sb-topic {{ display: flex; flex-direction: column; gap: 0.15rem; text-decoration: none; color: var(--fg); padding: 0.5rem 0.65rem; border-radius: 0.6rem; font-size: 0.88rem; border: 1px solid transparent; }}
.sb-topic:hover {{ background: var(--surface-2); }}
.sb-topic.active {{ background: var(--surface-2); border-color: var(--accent); font-weight: 600; }}
.sb-topic-meta {{ display: flex; justify-content: space-between; align-items: center; font-size: 0.74rem; color: var(--muted); }}
.sb-folder, .folder-pill {{ display: inline-block; font-size: 0.72rem; padding: 0.08rem 0.45rem; border-radius: 999px; background: var(--surface-2); border: 1px solid var(--border); color: var(--muted); }}
.book-header-left {{ display: flex; align-items: center; gap: 0.6rem; }}
.sb-toggle {{ display: none; }}
.pinned-strip {{ background: rgba(99, 102, 241, 0.1); border: 1px solid var(--border); border-inline-start: 3px solid var(--accent); border-radius: 0.65rem; padding: 0.55rem 0.85rem; margin-block: 0.8rem; font-size: 0.86rem; display: flex; flex-wrap: wrap; gap: 0.5rem; align-items: center; }}
.pin-link {{ text-decoration: none; background: var(--surface); border: 1px solid var(--border); border-radius: 0.4rem; padding: 0.12rem 0.5rem; font-size: 0.8rem; }}
.date-divider {{ display: flex; align-items: center; gap: 0.75rem; margin-block: 0.6rem; color: var(--muted); font-size: 0.78rem; font-weight: 600; }}
.date-divider::before, .date-divider::after {{ content: ""; flex: 1; block-size: 1px; background: var(--border); }}
.reply-quote {{ display: block; text-decoration: none; color: var(--muted); background: var(--surface-2); border-inline-start: 3px solid var(--accent); border-radius: 0.45rem; padding: 0.3rem 0.65rem; margin-block-end: 0.55rem; font-size: 0.82rem; }}
.msg-bubble.starred {{ border-color: rgba(245, 158, 11, 0.55); }}
.msg-bubble.upcoming {{ border-style: dashed; border-color: var(--accent); }}
.voice-top {{ display: flex; justify-content: space-between; align-items: center; margin-block-end: 0.4rem; }}
.voice-speed-btn {{ background: var(--surface); color: var(--fg); border: 1px solid var(--border); border-radius: 999px; padding: 0.1rem 0.5rem; font-size: 0.75rem; cursor: pointer; font-weight: 600; }}
.oru-zoomable {{ cursor: zoom-in; }}
.oru-lightbox {{ position: fixed; inset: 0; background: rgba(0,0,0,0.86); display: flex; align-items: center; justify-content: center; padding: 1.5rem; z-index: 999; cursor: zoom-out; }}
.oru-lightbox[hidden] {{ display: none; }}
.oru-lightbox img {{ max-inline-size: 95vw; max-block-size: 92vh; border-radius: 0.65rem; }}
.backlinks-box {{ margin-block-start: 1.6rem; background: var(--surface); border: 1px solid var(--border); border-radius: 0.85rem; padding: 0.9rem 1.15rem; }}
.backlinks-box h3 {{ margin: 0 0 0.5rem; font-size: 0.95rem; }}
.backlinks-box ul {{ margin: 0; padding-inline-start: 1.2rem; display: flex; flex-direction: column; gap: 0.35rem; font-size: 0.88rem; }}
@media (max-width: 860px) {{
  .book-shell {{ grid-template-columns: 1fr; }}
  .sb-toggle {{ display: inline-flex; }}
  .book-sidebar {{ display: none; position: fixed; inset-block: 0; inset-inline-start: 0; inline-size: min(18rem, 85vw); z-index: 50; box-shadow: 0 12px 30px rgba(0,0,0,0.35); }}
  .book-sidebar.open {{ display: flex; }}
}}
.book-footer {{ margin-block-start: 2.2rem; padding-block-start: 1rem; border-block-start: 1px solid var(--border); }}
"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_mdx_block_and_inline_components_safely() {
        let mut slug_map = HashMap::new();
        slug_map.insert("notes".into(), ("en".into(), "Notes".into()));

        let md = r#"Intro with <Highlight color="green">key insight</Highlight>, <Badge tone="success">NEW</Badge>, and <Kbd>Ctrl+S</Kbd>.

<Callout type="tip" title="Fast Flow">
Use **Instant Editing** for speed and switch to **Text-Maker** for polish.
</Callout>

<ProsCons title="Comparison">
+ Zero-friction capture
- Requires discipline
</ProsCons>

<Tabs>
<Tab label="CLI">
Run `oru-studio`
</Tab>
<Tab label="Shortcut">
Press <Kbd>Enter</Kbd>
</Tab>
</Tabs>

<Stat value="2x" label="Faster" note="Instant + Text-Maker" />
<Progress label="Draft" value="80" max="100" />

Unsafe raw <script>alert(1)</script> must stay escaped.
"#;

        let html = render_markdown_for_studio(md, "demo-book", &slug_map);
        assert!(html.contains("class=\"oru-hl hl-green\""));
        assert!(html.contains("class=\"oru-badge badge-success\""));
        assert!(html.contains("<kbd class=\"oru-kbd\""));
        assert!(html.contains("class=\"oru-callout callout-tip\""));
        assert!(html.contains("class=\"oru-proscons\""));
        assert!(html.contains("class=\"oru-tabs\""));
        assert!(html.contains("class=\"oru-stat-grid\""));
        assert!(html.contains("width:80%"));
        assert!(!html.contains("<script>alert(1)</script>"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    }
}
