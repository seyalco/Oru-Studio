//! Instant Zero-Node Base Book Renderer.
//!
//! Compiles Studio chapters, short notes/threads, interactive directives (`:::quiz`, `:::spoiler`,
//! copyable code blocks, local audio/video/image players, external embed cards), and `public/media/`
//! into a clean static `dist/` directory ready for `oru_maker_core::pack_dist_directory`.

use crate::workspace::{ChapterDoc, NoteDoc, Result, StudioBookDetail};
use regex::Regex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Renders `book` into `<book_dir>/dist/` with relative asset paths, native dark/light themes,
/// bilingual switcher, interactive `window.oru` quiz persistence, and copied `public/media/`.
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

    // Group chapters by locale.
    let mut by_locale: BTreeMap<String, Vec<&ChapterDoc>> = BTreeMap::new();
    for ch in &book.chapters {
        by_locale.entry(ch.locale.clone()).or_default().push(ch);
    }
    if by_locale.is_empty() {
        by_locale.insert(book.meta.default_locale.clone(), Vec::new());
    }

    let locales: Vec<String> = by_locale.keys().cloned().collect();

    // Write shared book stylesheet (`dist/style.css`).
    std::fs::write(dist.join("style.css"), book_stylesheet(&book.meta.accent_color))?;

    // Write root `index.html` redirecting cleanly to the default locale.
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

    for (loc, chapters) in &by_locale {
        let loc_dir = dist.join(loc);
        std::fs::create_dir_all(&loc_dir)?;
        let dir = locale_dir(loc);
        let loc_notes: Vec<&NoteDoc> = book
            .notes
            .iter()
            .filter(|n| n.locale == *loc || n.locale == "all")
            .collect();

        // Locale landing page (`dist/<loc>/index.html`) with chapter index + short notes feed.
        let mut landing_body = format!(
            "<section class=\"hero\"><h1>{}</h1><p class=\"muted\">{}</p></section>",
            escape_html(&book.meta.title),
            escape_html(&book.meta.description)
        );

        landing_body.push_str("<section class=\"card\"><h2>");
        landing_body.push_str(if loc == "fa" { "فصل‌های کتاب" } else { "Chapters" });
        landing_body.push_str("</h2><ol class=\"chapter-list\">");
        for ch in chapters {
            landing_body.push_str(&format!(
                "<li><a href=\"./{}/index.html\">{}</a></li>",
                ch.slug,
                escape_html(&ch.title)
            ));
        }
        landing_body.push_str("</ol></section>");

        if !loc_notes.is_empty() {
            landing_body.push_str("<section class=\"card\"><h2>");
            landing_body.push_str(if loc == "fa" {
                "یادداشت‌های کوتاه و آرشیو"
            } else {
                "Short Notes & Threads"
            });
            landing_body.push_str("</h2><div class=\"notes-feed\">");
            for note in &loc_notes {
                let tags_html: String = note
                    .tags
                    .iter()
                    .map(|t| format!("<span class=\"tag\">#{}</span>", escape_html(t)))
                    .collect::<Vec<_>>()
                    .join(" ");
                landing_body.push_str(&format!(
                    "<article class=\"note-item\"><h3>{}</h3><div>{}</div><footer>{} · {}</footer></article>",
                    escape_html(&note.title),
                    render_markdown(&note.body, ".."),
                    tags_html,
                    escape_html(&note.created_at)
                ));
            }
            landing_body.push_str("</div></section>");
        }

        let landing_html = render_page_shell(
            &book.meta.title,
            loc,
            dir,
            "../style.css",
            &locale_switcher_links(&locales, loc, ".."),
            &landing_body,
            None,
        );
        std::fs::write(loc_dir.join("index.html"), landing_html)?;

        // Individual chapter pages (`dist/<loc>/<ch_slug>/index.html`).
        for (idx, ch) in chapters.iter().enumerate() {
            let ch_dir = loc_dir.join(&ch.slug);
            std::fs::create_dir_all(&ch_dir)?;

            let rendered_body = format!(
                "<article class=\"prose\"><h1>{}</h1>{}</article>",
                escape_html(&ch.title),
                render_markdown(&ch.body, "../..")
            );

            let prev_next = {
                let prev = idx.checked_sub(1).and_then(|i| chapters.get(i));
                let next = chapters.get(idx + 1);
                let mut nav = format!(
                    "<a href=\"../index.html\">{}</a>",
                    if loc == "fa" { "فهرست" } else { "Contents" }
                );
                if let Some(p) = prev {
                    nav.push_str(&format!(
                        " · <a href=\"../{}/index.html\">← {}</a>",
                        p.slug,
                        escape_html(&p.title)
                    ));
                }
                if let Some(n) = next {
                    nav.push_str(&format!(
                        " · <a href=\"../{}/index.html\">{} →</a>",
                        n.slug,
                        escape_html(&n.title)
                    ));
                }
                Some(nav)
            };

            let ch_html = render_page_shell(
                &ch.title,
                loc,
                dir,
                "../../style.css",
                &locale_switcher_links(&locales, loc, "../.."),
                &rendered_body,
                prev_next.as_deref(),
            );
            std::fs::write(ch_dir.join("index.html"), ch_html)?;
        }
    }

    Ok(dist)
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

/// Renders Markdown + Oru Studio interactive directives (`:::quiz`, `:::spoiler`, `:::embed`,
/// fenced code blocks, local media `![alt](media/file.ext)`) into semantic HTML.
pub fn render_markdown(md: &str, to_root: &str) -> String {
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
            let label = if prompt.is_empty() {
                "Spoiler"
            } else {
                prompt
            };
            out.push_str(&format!(
                "<div class=\"card\"><strong>{}</strong><p class=\"oru-spoiler\">{inner}</p></div>",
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
                "<section class=\"oru-quiz card\" data-quiz-id=\"{}\" data-correct=\"{correct_idx}\"><h3>{}</h3><div class=\"oru-quiz-opts\">{opts_html}</div><p class=\"oru-quiz-fb\"></p></section>",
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
                    "<figure class=\"card\"><iframe class=\"oru-embed-frame\" src=\"{}\" loading=\"lazy\" allowfullscreen></iframe><figcaption class=\"muted\">{}</figcaption></figure>",
                    escape_attr(url),
                    escape_html(caption)
                ));
            } else {
                out.push_str(&format!(
                    "<div class=\"card\"><strong>{}</strong> · <a href=\"{}\">{}</a></div>",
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
            out.push_str(&format!("<h3>{}</h3>", render_inline(h3, to_root)));
            i += 1;
            continue;
        }
        if let Some(h2) = line.strip_prefix("## ") {
            out.push_str(&format!("<h2>{}</h2>", render_inline(h2, to_root)));
            i += 1;
            continue;
        }
        if let Some(h1) = line.strip_prefix("# ") {
            out.push_str(&format!("<h1>{}</h1>", render_inline(h1, to_root)));
            i += 1;
            continue;
        }

        // Unordered list
        if line.trim_start().starts_with("- ") {
            out.push_str("<ul>");
            while i < lines.len() && lines[i].trim_start().starts_with("- ") {
                let item = lines[i].trim_start().strip_prefix("- ").unwrap_or("");
                out.push_str(&format!("<li>{}</li>", render_inline(item, to_root)));
                i += 1;
            }
            out.push_str("</ul>");
            continue;
        }

        // Blockquote
        if line.trim_start().starts_with("> ") {
            let mut q = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with("> ") {
                q.push(lines[i].trim_start().strip_prefix("> ").unwrap_or(""));
                i += 1;
            }
            out.push_str(&format!(
                "<blockquote>{}</blockquote>",
                render_inline(&q.join(" "), to_root)
            ));
            continue;
        }

        // Paragraph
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
        out.push_str(&format!("<p>{}</p>", render_inline(&p_lines.join(" "), to_root)));
    }

    out
}

fn render_inline(text: &str, to_root: &str) -> String {
    let mut s = escape_html(text);

    // Local or remote media syntax: ![alt](media/file.ext)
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
                    "<figure class=\"media-box\"><figcaption>{alt}</figcaption><audio controls preload=\"metadata\" src=\"{src}\"></audio></figure>"
                ),
                "mp4" | "webm" | "mkv" => format!(
                    "<figure class=\"media-box\"><video controls preload=\"metadata\" src=\"{src}\"></video><figcaption>{alt}</figcaption></figure>"
                ),
                "png" | "jpg" | "jpeg" | "webp" | "avif" | "gif" | "svg" => format!(
                    "<figure class=\"media-box\"><img src=\"{src}\" alt=\"{alt}\" loading=\"lazy\"/><figcaption>{alt}</figcaption></figure>"
                ),
                _ => format!(
                    "<a class=\"attachment-pill\" href=\"{src}\" download>📎 {alt}</a>"
                ),
            }
        })
        .into_owned();

    // Links: [label](href)
    let link_re = Regex::new(r"\[([^\]]+)\]\(([^)]+)\)").unwrap();
    s = link_re
        .replace_all(&s, |caps: &regex::Captures| {
            format!("<a href=\"{}\">{}</a>", &caps[2], &caps[1])
        })
        .into_owned();

    // Inline code `...`
    let code_re = Regex::new(r"`([^`]+)`").unwrap();
    s = code_re
        .replace_all(&s, |caps: &regex::Captures| {
            format!("<code dir=\"ltr\">{}</code>", &caps[1])
        })
        .into_owned();

    // Bold **...**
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
  --fg: #0f172a;
  --muted: #475569;
  --accent: {accent};
  --border: #e2e8f0;
}}
@media (prefers-color-scheme: dark) {{
  :root:not([data-theme="light"]) {{
    --bg: #0b1120;
    --surface: #111827;
    --fg: #e2e8f0;
    --muted: #94a3b8;
    --border: #1e293b;
  }}
}}
:root[data-theme="dark"] {{
  --bg: #0b1120;
  --surface: #111827;
  --fg: #e2e8f0;
  --muted: #94a3b8;
  --border: #1e293b;
}}
body {{
  margin: 0;
  background: var(--bg);
  color: var(--fg);
  font-family: var(--oru-font-sans, "Vazirmatn", "Inter", system-ui, sans-serif);
  line-height: 1.9;
}}
.book-main {{
  max-inline-size: 48rem;
  margin-inline: auto;
  padding: 1.5rem 1.25rem 4rem;
}}
.book-header {{
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  align-items: center;
  gap: 0.75rem;
  padding-block-end: 0.9rem;
  margin-block-end: 1.8rem;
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
.muted {{ color: var(--muted); }}
.card {{
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: 0.9rem;
  padding: 1.2rem 1.35rem;
  margin-block: 1.25rem;
}}
.chapter-list {{ padding-inline-start: 1.25rem; display: grid; gap: 0.45rem; }}
.notes-feed {{ display: grid; gap: 0.85rem; }}
.note-item {{
  border-inline-start: 3px solid var(--accent);
  padding-inline-start: 0.9rem;
}}
.tag {{
  display: inline-block;
  font-size: 0.78rem;
  padding: 0.1rem 0.45rem;
  border-radius: 0.35rem;
  background: rgba(99, 102, 241, 0.14);
}}
.oru-spoiler {{
  filter: blur(6px);
  cursor: pointer;
  user-select: none;
  transition: filter 0.2s ease;
}}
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
.oru-codeblock {{
  border-radius: 0.75rem;
  overflow: hidden;
  background: #0f172a;
  color: #e2e8f0;
  margin-block: 1rem;
}}
.oru-codebar {{
  display: flex;
  justify-content: space-between;
  padding: 0.4rem 0.8rem;
  background: #1e293b;
  font-size: 0.8rem;
}}
.oru-copy-btn {{
  background: #334155;
  color: #fff;
  border: none;
  border-radius: 0.35rem;
  padding: 0.2rem 0.6rem;
  cursor: pointer;
}}
.oru-codeblock pre {{ margin: 0; padding: 0.9rem; overflow-x: auto; }}
.media-box {{ margin: 1.25rem 0; }}
.media-box img, .media-box video {{ max-inline-size: 100%; border-radius: 0.75rem; }}
.media-box audio {{ inline-size: 100%; }}
.oru-embed-frame {{ inline-size: 100%; aspect-ratio: 16 / 9; border: none; border-radius: 0.65rem; }}
blockquote {{
  border-inline-start: 3px solid var(--accent);
  margin-inline: 0;
  padding-inline-start: 1rem;
  color: var(--muted);
}}
.book-footer {{
  margin-block-start: 2.5rem;
  padding-block-start: 1rem;
  border-block-start: 1px solid var(--border);
}}
"#
    )
}
