use crate::{MakerError, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TemplateKind {
    Course,
    Novel,
    Wiki,
}

/// Scaffolds a ready-to-build bilingual (Persian RTL + English LTR) Astro project with
/// `oru.manifest.json`, native dark/light theme, and interactive components.
pub fn scaffold_template(target_dir: &Path, kind: TemplateKind) -> Result<()> {
    if target_dir.exists() && std::fs::read_dir(target_dir)?.next().is_some() {
        return Err(MakerError::Astro(format!(
            "target directory '{}' already exists and is not empty",
            target_dir.display()
        )));
    }

    let slug = target_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("my-oru-book")
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>();

    let (title_fa, title_en, mode) = match kind {
        TemplateKind::Course => (
            "دوره تعاملی نمونه",
            "Interactive Course Starter",
            "continuous",
        ),
        TemplateKind::Novel => (
            "رمان دنباله‌دار نمونه",
            "Serialized Novel Starter",
            "continuous",
        ),
        TemplateKind::Wiki => ("دانشنامه تعاملی نمونه", "Interactive Wiki Starter", "continuous"),
    };

    std::fs::create_dir_all(target_dir.join("src/layouts"))?;
    std::fs::create_dir_all(target_dir.join("src/pages/fa"))?;
    std::fs::create_dir_all(target_dir.join("src/pages/en"))?;
    std::fs::create_dir_all(target_dir.join("src/styles"))?;

    std::fs::write(
        target_dir.join("package.json"),
        format!(
            r#"{{
  "name": "{slug}",
  "type": "module",
  "version": "0.1.0",
  "scripts": {{
    "dev": "astro dev",
    "build": "astro build",
    "preview": "astro preview"
  }},
  "dependencies": {{
    "astro": "^5.0.0"
  }}
}}
"#
        ),
    )?;

    std::fs::write(
        target_dir.join("astro.config.mjs"),
        r#"import { defineConfig } from 'astro/config';

export default defineConfig({
  output: 'static',
  build: {
    format: 'directory',
  },
});
"#,
    )?;

    std::fs::write(
        target_dir.join("oru.manifest.json"),
        format!(
            r#"{{
  "id": "org.oru.books.{slug}",
  "title": "{title_fa} — {title_en}",
  "description": "Bilingual interactive Astro book scaffolded by Oru Maker.",
  "edition": "0.1.0",
  "default_locale": "fa",
  "reading_mode": "{mode}",
  "entry": "site/fa/index.html",
  "locales": {{
    "fa": {{ "label": "فارسی", "dir": "rtl", "entry": "site/fa/index.html" }},
    "en": {{ "label": "English", "dir": "ltr", "entry": "site/en/index.html" }}
  }},
  "permissions": {{
    "network": []
  }}
}}
"#
        ),
    )?;

    std::fs::write(
        target_dir.join("src/styles/oru-base.css"),
        r#":root {
  --bg: #f8fafc;
  --surface: #ffffff;
  --fg: #0f172a;
  --muted: #475569;
  --accent: #4f46e5;
  --border: #e2e8f0;
  --font-body: var(--oru-font-sans, "Vazirmatn", "Inter", system-ui, -apple-system, sans-serif);
  --font-mono: var(--oru-font-mono, "JetBrains Mono", ui-monospace, monospace);
}
@media (prefers-color-scheme: dark) {
  :root:not([data-theme="light"]) {
    --bg: #0b1120;
    --surface: #111827;
    --fg: #e2e8f0;
    --muted: #94a3b8;
    --accent: #818cf8;
    --border: #1e293b;
  }
}
:root[data-theme="dark"] {
  --bg: #0b1120;
  --surface: #111827;
  --fg: #e2e8f0;
  --muted: #94a3b8;
  --accent: #818cf8;
  --border: #1e293b;
}
body {
  margin: 0;
  background: var(--bg);
  color: var(--fg);
  font-family: var(--font-body);
  line-height: 1.85;
}
main {
  max-inline-size: 46rem;
  margin-inline: auto;
  padding: 2rem 1.25rem 4rem;
}
header.topbar {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 1rem;
  padding-block-end: 1rem;
  margin-block-end: 2rem;
  border-block-end: 1px solid var(--border);
}
.card {
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: 0.9rem;
  padding: 1.25rem;
  margin-block: 1.25rem;
}
button.oru-btn {
  background: var(--accent);
  color: #fff;
  border: none;
  border-radius: 0.5rem;
  padding: 0.45rem 0.9rem;
  font: inherit;
  cursor: pointer;
}
.spoiler {
  filter: blur(6px);
  transition: filter 0.2s ease;
  cursor: pointer;
  user-select: none;
}
.spoiler.revealed {
  filter: none;
  user-select: auto;
}
pre {
  direction: ltr;
  text-align: left;
  background: #0f172a;
  color: #e2e8f0;
  padding: 1rem;
  border-radius: 0.65rem;
  overflow-x: auto;
  font-family: var(--font-mono);
}
"#,
    )?;

    std::fs::write(
        target_dir.join("src/layouts/BookLayout.astro"),
        r#"---
import '../styles/oru-base.css';
interface Props {
  title: string;
  lang: string;
  dir: 'rtl' | 'ltr';
  switchHref: string;
  switchLabel: string;
}
const { title, lang, dir, switchHref, switchLabel } = Astro.props;
---
<!doctype html>
<html lang={lang} dir={dir}>
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <title>{title}</title>
  </head>
  <body>
    <main>
      <header class="topbar">
        <strong>{title}</strong>
        <div style="display:flex;gap:0.6rem;align-items:center;">
          <a href={switchHref}>{switchLabel}</a>
          <button class="oru-btn" id="theme-toggle" type="button">Theme</button>
        </div>
      </header>
      <slot />
    </main>
    <script is:inline>
      const btn = document.getElementById('theme-toggle');
      const applyTheme = (t) => document.documentElement.setAttribute('data-theme', t);
      if (window.oru && typeof window.oru.getTheme === 'function') {
        window.oru.getTheme().then(applyTheme);
        window.oru.onThemeChange(applyTheme);
      }
      btn?.addEventListener('click', () => {
        const cur = document.documentElement.getAttribute('data-theme');
        applyTheme(cur === 'dark' ? 'light' : 'dark');
      });
      document.querySelectorAll('.spoiler').forEach((el) => {
        el.addEventListener('click', () => el.classList.toggle('revealed'));
      });
    </script>
  </body>
</html>
"#,
    )?;

    std::fs::write(
        target_dir.join("src/pages/fa/index.astro"),
        format!(
            r#"---
import BookLayout from '../../layouts/BookLayout.astro';
---
<BookLayout title="{title_fa}" lang="fa" dir="rtl" switchHref="../en/index.html" switchLabel="English">
  <h1>{title_fa}</h1>
  <p>این کتاب تعاملی با <strong>Astro</strong> ساخته شده و توسط <strong>Oru Maker</strong> به فرمت تک‌فایلی <code>.oru</code> بسته‌بندی می‌شود.</p>
  <section class="card">
    <h2>بخش اسپویلر تعاملی</h2>
    <p>روی متن محوشده کلیک کنید: <span class="spoiler">پاسخ مخفی با موفقیت آشکار شد!</span></p>
  </section>
</BookLayout>
"#
        ),
    )?;

    std::fs::write(
        target_dir.join("src/pages/en/index.astro"),
        format!(
            r#"---
import BookLayout from '../../layouts/BookLayout.astro';
---
<BookLayout title="{title_en}" lang="en" dir="ltr" switchHref="../fa/index.html" switchLabel="فارسی">
  <h1>{title_en}</h1>
  <p>This interactive book is authored in standard <strong>Astro</strong> and packaged into a single portable <code>.oru</code> file by <strong>Oru Maker</strong>.</p>
  <section class="card">
    <h2>Interactive Spoiler</h2>
    <p>Click the blurred text: <span class="spoiler">Hidden answer revealed cleanly!</span></p>
  </section>
</BookLayout>
"#
        ),
    )?;

    Ok(())
}
