//! Zero-Node Base Book Renderer for Messenger-style Personal Wiki Entries and Rich Publishing
//! Components (`:::callout`, `:::quote`, `:::quiz`, `:::spoiler`, `:::table`, `:::embed`,
//! `[[wiki-link]]`, copyable code blocks, and inline voice/image/video cards).

use crate::workspace::{EntryDoc, EntryMessage, Result, StudioBookDetail};
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Renders `book` into `<book_dir>/dist/` with relative asset paths, Messenger-style entry sidebar,
/// chronological voice/media/rich-component timelines, wiki cross-links, dark/light themes, and
/// copied `public/media/` ready for `oru_maker_core::pack_dist_directory`.
pub fn render_instant_dist(book: &StudioBookDetail) -> Result<PathBuf> {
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

    // Build slug -> (locale, title) map for [[wiki-link]] resolution across entries.
    let mut slug_map: HashMap<String, (String, String)> = HashMap::new();
    let mut by_locale: BTreeMap<String, Vec<&EntryDoc>> = BTreeMap::new();
    for e in &book.entries {
        slug_map.insert(e.slug.clone(), (e.locale.clone(), e.title.clone()));
        by_locale.entry(e.locale.clone()).or_default().push(e);
    }
    if by_locale.is_empty() {
        by_locale.insert(book.meta.default_locale.clone(), Vec::new());
    }

    let locales: Vec<String> = by_locale.keys().cloned().collect();
    std::fs::write(dist.join("style.css"), book_stylesheet(&book.meta.accent_color))?;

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

        // Locale landing page (`dist/<loc>/index.html`) showing messenger-style pinned & recent entries.
        let mut landing = format!(
            "<section class=\"hero\"><h1>{}</h1><p class=\"muted\">{}</p></section>",
            escape_html(&book.meta.title),
            escape_html(&book.meta.description)
        );
        landing.push_str("<div class=\"entry-cards\">");
        for e in entries {
            let pin = if e.pinned { "<span class=\"pin-badge\">📌</span> " } else { "" };
            let preview_snippet = e
                .messages
                .last()
                .map(|m| m.body.chars().take(120).collect::<String>())
                .unwrap_or_default();
            let tags_html: String = e
                .tags
                .iter()
                .map(|t| format!("<span class=\"tag\">#{}</span>", escape_html(t)))
                .collect::<Vec<_>>()
                .join(" ");
            landing.push_str(&format!(
                "<a class=\"entry-card\" href=\"./{}/index.html\">\
                   <div class=\"entry-card-top\"><strong>{pin}{} {}</strong><span class=\"muted\">{} {}</span></div>\
                   <p class=\"muted\">{}</p>\
                   <div class=\"entry-card-foot\">{tags_html}</div>\
                 </a>",
                e.slug,
                escape_html(&e.icon),
                escape_html(&e.title),
                e.messages.len(),
                if loc == "fa" { "پیام" } else { "blocks" },
                escape_html(&preview_snippet)
            ));
        }
        landing.push_str("</div>");

        let landing_html = render_page_shell(
            &book.meta.title,
            loc,
            dir,
            "../style.css",
            &locale_switcher_links(&locales, loc, ".."),
            &landing,
            None,
        );
        std::fs::write(loc_dir.join("index.html"), landing_html)?;

        // Individual Entry Timeline Pages (`dist/<loc>/<entry_slug>/index.html`)
        for e in entries {
            let e_dir = loc_dir.join(&e.slug);
            std::fs::create_dir_all(&e_dir)?;

            let mut timeline = format!(
                "<div class=\"entry-head\"><h1>{} {}</h1><div class=\"muted\">{}</div></div><div class=\"timeline\">",
                escape_html(&e.icon),
                escape_html(&e.title),
                e.tags
                    .iter()
                    .map(|t| format!("<span class=\"tag\">#{}</span>", escape_html(t)))
                    .collect::<Vec<_>>()
                    .join(" ")
            );

            for msg in &e.messages {
                timeline.push_str(&render_message_bubble(msg, "../..", &slug_map));
            }
            timeline.push_str("</div>");

            let back_nav = format!(
                "<a href=\"../index.html\">← {}</a>",
                if loc == "fa" {
                    "بازگشت به فهرست مدخل‌ها"
                } else {
                    "Back to All Entries"
                }
            );
            let page_html = render_page_shell(
                &e.title,
                loc,
                dir,
                "../../style.css",
                &locale_switcher_links(&locales, loc, "../.."),
                &timeline,
                Some(&back_nav),
            );
            std::fs::write(e_dir.join("index.html"), page_html)?;
        }
    }

    Ok(dist)
}

fn render_message_bubble(
    msg: &EntryMessage,
    to_root: &str,
    slug_map: &HashMap<String, (String, String)>,
) -> String {
    let mut media_html = String::new();
    if let Some(url) = &msg.media_url {
        let resolved = if url.starts_with("media/") {
            format!("{to_root}/{url}")
        } else {
            url.clone()
        };
        let label = escape_html(msg.media_name.as_deref().unwrap_or(url.as_str()));
        let ext = Path::new(url)
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        media_html = match ext.as_str() {
            "opus" | "mp3" | "m4a" | "ogg" | "wav" | "webm" if msg.kind == "voice" => format!(
                "<div class=\"voice-bubble\"><div class=\"voice-label\">🎙️ {label}</div><audio controls preload=\"metadata\" src=\"{resolved}\"></audio></div>"
            ),
            "opus" | "mp3" | "m4a" | "ogg" | "wav" => format!(
                "<div class=\"voice-bubble\"><div class=\"voice-label\">🎙️ {label}</div><audio controls preload=\"metadata\" src=\"{resolved}\"></audio></div>"
            ),
            "mp4" | "webm" | "mkv" => format!(
                "<figure class=\"media-box\"><video controls preload=\"metadata\" src=\"{resolved}\"></video><figcaption>{label}</figcaption></figure>"
            ),
            "png" | "jpg" | "jpeg" | "webp" | "avif" | "gif" | "svg" => format!(
                "<figure class=\"media-box\"><img src=\"{resolved}\" alt=\"{label}\" loading=\"lazy\"/><figcaption>{label}</figcaption></figure>"
            ),
            _ => format!(
                "<div class=\"file-pill\"><a href=\"{resolved}\" download>📎 {label}</a></div>"
            ),
        };
    }

    let body_html = if msg.body.trim().is_empty() {
        String::new()
    } else {
        render_markdown(&msg.body, to_root, slug_map)
    };

    format!(
        "<article class=\"msg-bubble\" id=\"{}\">{media_html}<div class=\"msg-body\">{body_html}</div><footer class=\"msg-meta\">{}</footer></article>",
        escape_attr(&msg.id),
        escape_html(&msg.created_at)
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

fn render_page_shell(
    title: &str,
    lang: &str,
    dir: &str,
    css_href: &str,
    locale_links: &str,
    body_html: &str,
    footer_nav: Option<&str>,
) -> String {
    let theme_label = if lang == "fa" { "تغییر تم" } else { "Theme" };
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
    <main class="book-main">
      <header class="book-header">
        <strong>{}</strong>
        <nav class="book-actions">
          {locale_links}
          <button type="button" class="oru-theme-btn" id="oruThemeBtn">{theme_label}</button>
        </nav>
      </header>
      {body_html}
      {footer_block}
    </main>
    <script>
      (() => {{
        const applyTheme = (t) => document.documentElement.setAttribute('data-theme', t);
        if (window.oru?.getTheme) {{
          window.oru.getTheme().then(applyTheme);
          window.oru.onThemeChange(applyTheme);
        }}
        document.getElementById('oruThemeBtn')?.addEventListener('click', () => {{
          const cur = document.documentElement.getAttribute('data-theme');
          const dark = cur ? cur === 'dark' : matchMedia('(prefers-color-scheme: dark)').matches;
          applyTheme(dark ? 'light' : 'dark');
        }});
        document.querySelectorAll('.oru-spoiler').forEach((el) => {{
          el.addEventListener('click', () => el.classList.toggle('revealed'));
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
/// `:::spoiler`, `:::table`, `:::embed`, `[[slug|Label]]` wiki links, fenced code, inline media).
pub fn render_markdown(
    md: &str,
    to_root: &str,
    slug_map: &HashMap<String, (String, String)>,
) -> String {
    let lines: Vec<&str> = md.lines().collect();
    let mut out = String::new();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i].trim_end();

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
                render_inline(&body_lines.join(" "), to_root, slug_map)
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
                render_inline(&body_lines.join(" "), to_root, slug_map)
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
                            .map(|c| render_inline(c.trim(), to_root, slug_map))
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
            if url.contains("youtube.com/embed/") || url.contains("youtube-nocookie.com/embed/") {
                out.push_str(&format!(
                    "<figure class=\"media-box\"><iframe class=\"oru-embed-frame\" src=\"{}\" loading=\"lazy\" allowfullscreen></iframe><figcaption class=\"muted\">{}</figcaption></figure>",
                    escape_attr(url),
                    escape_html(caption)
                ));
            } else {
                out.push_str(&format!(
                    "<div class=\"file-pill\"><strong>{}</strong> · <a href=\"{}\">{}</a></div>",
                    escape_html(caption),
                    escape_attr(url),
                    escape_html(url)
                ));
            }
            continue;
        }

        if line.trim().is_empty() {
            i += 1;
            continue;
        }

        if let Some(h3) = line.strip_prefix("### ") {
            out.push_str(&format!("<h3>{}</h3>", render_inline(h3, to_root, slug_map)));
            i += 1;
            continue;
        }
        if let Some(h2) = line.strip_prefix("## ") {
            out.push_str(&format!("<h2>{}</h2>", render_inline(h2, to_root, slug_map)));
            i += 1;
            continue;
        }
        if let Some(h1) = line.strip_prefix("# ") {
            out.push_str(&format!("<h1>{}</h1>", render_inline(h1, to_root, slug_map)));
            i += 1;
            continue;
        }

        if line.trim_start().starts_with("- ") {
            out.push_str("<ul>");
            while i < lines.len() && lines[i].trim_start().starts_with("- ") {
                let item = lines[i].trim_start().strip_prefix("- ").unwrap_or("");
                out.push_str(&format!("<li>{}</li>", render_inline(item, to_root, slug_map)));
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
                render_inline(&q.join(" "), to_root, slug_map)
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
            {
                break;
            }
            p_lines.push(l);
            i += 1;
        }
        out.push_str(&format!(
            "<p>{}</p>",
            render_inline(&p_lines.join(" "), to_root, slug_map)
        ));
    }

    out
}

fn render_inline(
    text: &str,
    to_root: &str,
    slug_map: &HashMap<String, (String, String)>,
) -> String {
    let mut s = escape_html(text);

    // Wiki internal cross-links: [[slug|Optional Label]]
    let wiki_re = Regex::new(r"\[\[([^\]|]+)(?:\|([^\]]+))?\]\]").unwrap();
    s = wiki_re
        .replace_all(&s, |caps: &regex::Captures| {
            let target_slug = caps[1].trim();
            let custom_label = caps.get(2).map(|m| m.as_str().trim());
            if let Some((target_loc, target_title)) = slug_map.get(target_slug) {
                let label = custom_label.unwrap_or(target_title.as_str());
                format!(
                    "<a class=\"wiki-link\" href=\"{to_root}/{target_loc}/{target_slug}/index.html\" title=\"{}\">{}</a>",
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
            let src = if raw_src.starts_with("media/") {
                format!("{to_root}/{raw_src}")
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
  --bg: #f8fafc;
  --surface: #ffffff;
  --surface-2: #f1f5f9;
  --fg: #0f172a;
  --muted: #475569;
  --accent: {accent};
  --border: #e2e8f0;
}}
@media (prefers-color-scheme: dark) {{
  :root:not([data-theme="light"]) {{
    --bg: #0b1120;
    --surface: #111827;
    --surface-2: #1e293b;
    --fg: #e2e8f0;
    --muted: #94a3b8;
    --border: #1e293b;
  }}
}}
:root[data-theme="dark"] {{
  --bg: #0b1120;
  --surface: #111827;
  --surface-2: #1e293b;
  --fg: #e2e8f0;
  --muted: #94a3b8;
  --border: #1e293b;
}}
body {{
  margin: 0;
  background: var(--bg);
  color: var(--fg);
  font-family: var(--oru-font-sans, "Vazirmatn", "Inter", system-ui, sans-serif);
  line-height: 1.85;
}}
.book-main {{
  max-inline-size: 50rem;
  margin-inline: auto;
  padding: 1.4rem 1.15rem 4rem;
}}
.book-header {{
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  align-items: center;
  gap: 0.75rem;
  padding-block-end: 0.85rem;
  margin-block-end: 1.5rem;
  border-block-end: 1px solid var(--border);
}}
.book-actions {{ display: flex; gap: 0.75rem; align-items: center; }}
.oru-theme-btn {{
  background: transparent;
  color: inherit;
  border: 1px solid var(--border);
  border-radius: 0.5rem;
  padding: 0.3rem 0.75rem;
  font: inherit;
  cursor: pointer;
}}
a {{ color: var(--accent); }}
.muted {{ color: var(--muted); font-size: 0.88rem; }}
.entry-cards {{ display: grid; gap: 0.8rem; }}
.entry-card {{
  display: block;
  text-decoration: none;
  color: inherit;
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: 0.9rem;
  padding: 1rem 1.2rem;
}}
.entry-card:hover {{ border-color: var(--accent); }}
.entry-card-top {{ display: flex; justify-content: space-between; gap: 0.5rem; align-items: center; }}
.timeline {{ display: flex; flex-direction: column; gap: 0.95rem; margin-block-start: 1.25rem; }}
.msg-bubble {{
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: 1rem;
  padding: 1rem 1.2rem;
}}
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
.book-footer {{ margin-block-start: 2.2rem; padding-block-start: 1rem; border-block-start: 1px solid var(--border); }}
"#
    )
}
