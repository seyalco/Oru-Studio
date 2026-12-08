---
name: oru-studio-authoring-and-templates
description: >-
  Extend or customize Oru Studio's managed workspace books, chapters and short
  notes/threads composer, interactive Markdown directives (quiz, spoiler, code,
  wikilink), RTL/LTR base template rendering, and hackable Astro scaffolding.
  Use when modifying crates/oru-studio-app/src/workspace.rs, renderer.rs, or ui/.
---

# Oru Studio Authoring & Base Template Customization

Read [../../docs/architecture.md](../../docs/architecture.md) and [../../docs/foundation/004-hackable-base-astro-template.md](../../docs/foundation/004-hackable-base-astro-template.md) first.

## Implementation Procedure

1. **Keep Every Book Folder a Valid Astro Project:**
   - Creating or editing a book must maintain `book.studio.json`, `oru.manifest.json`, `package.json`, `astro.config.mjs`, `src/content/chapters/`, `src/content/notes/`, and `public/media/`.
   - Never hide user chapters inside an opaque binary database; store each chapter and note as a readable Markdown file with clean UTF-8 encoding preserving Persian `U+200C` ZWNJ.
2. **Maintain Interactive Directive Parity:**
   - Ensure visual composer blocks (`:::quiz`, `:::spoiler`, fenced copyable code, wiki hover links, local audio/video/image players, external embed cards) render with native `window.oru` state persistence (falling back to `localStorage` cleanly in standard browsers).
3. **Keep Persian RTL & English LTR First-Class:**
   - Use CSS logical properties (`inline-start`, `margin-inline`, `text-align: start`) in both the Studio UI and the generated base book HTML/CSS.

## Verification Checklist

- Create a bilingual book via API/tests, add Persian (`rtl`) and English (`ltr`) chapters containing a Quiz, Spoiler, and Code block, render the site, and verify generated HTML has valid `lang`, `dir`, interactive scripts, and dark/light theme support.
