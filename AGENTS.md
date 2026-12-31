# Oru Studio Contributor & Agent Guidance

**Oru Studio** is the standalone, zero-friction **desktop & Android authoring studio** for creating `.oru` interactive books, voice/topic notebooks, and offline static sites — **with zero Node.js, npm, or Astro dependency**.

**Strict Ecosystem Boundaries:**
- **Packaging, offline auditing, deterministic `.oru` ZIP generation, `--single-html`, and `oru-feed.json` publishing** belong strictly to **`oru-maker-core`** (synced with **[Oru-Maker-Core](https://github.com/seyalco/Oru-Maker-Core)**). Never duplicate ZIP packing or format-validation logic inside Studio HTTP/UI handlers.
- **The reusable viewer engine, zero-extract protocol core, and BYOK AI translation core** live in **[Oru-Viewer-Core](https://github.com/seyalco/Oru-Viewer-Core)** (with **Oru Studio** as its flagship end-user application).
- **Zero cloud lock-in:** Never require Cloudflare R2, S3, D1, Workers, or remote accounts to create, store media in, preview, or export a book.

Before changing workspace layout, base template structure, media handling, or build pipelines, read **[docs/foundation/](docs/foundation/README.md)** and **[docs/architecture.md](docs/architecture.md)**.

## Non-Negotiable Architectural Invariants

1. **Zero-Friction, Astro-Free Native Source (Desktop & Android Identical):**
   - Launching `oru-studio` must work immediately on `127.0.0.1` (Desktop & Android JNI) with a managed multi-book workspace (`~/OruBooks` on Desktop, app files dir on Android) and **zero Node.js / npm / Astro prerequisites**.
   - Every book folder created by Oru Studio uses the pure, portable **Oru Native Source** layout (`book.studio.json`, `oru.manifest.json`, `cover.svg`, optional `custom.css`, `src/content/entries/*.json`, `public/media/`) — directly exportable/importable as `.oru-source.zip` across Android and Desktop, and compiled natively in Rust into static HTML/CSS/JS + `.oru` via `oru-maker-core`.
   - Authors who want a completely custom static site built with *any* external generator (Astro, Hugo, Vite, Eleventy, AI HTML) simply subscribe to or upload its `.zip` / `oru-feed.json`, or author individual files in **`📁 Build Site (Files / AI)`** — keeping Oru Studio's built-in notebook engine 100% self-contained and dependency-free. (Legacy books containing `astro.config.mjs` remain backward-compatible.)

2. **Local Media Inside `.oru` by Default, External Embeds by Choice:**
   - Uploaded voice memos, images, videos, and attachments are stored directly inside `<book>/public/media/` (with strict path-traversal rejection and safe filename sanitization) and packaged inside the `.oru` archive (`STORE` mode via `oru-maker-core`) so the resulting book works 100% offline.
   - External media embeds (such as YouTube iframes or external download links) are strictly opt-in; any approved external `https://` embed origin is declared cleanly in `oru.manifest.json` (`permissions.network`).

3. **English Reference UI Until Stable v1.0; Full RTL/LTR Book Content:**
   - **English (`en`, `ltr`) is the default and reference UI language** while the application is in active pre-stable development. Keep interface language switching inside Settings only, and do **not** spend development cycles maintaining multi-language UI translation catalogs until the product reaches v1.0 stability.
   - Book **content** authored and rendered by Oru Studio must still treat `fa`/`ar` (`rtl`, preserving `U+200C` ZWNJ and `<bdi>` isolation) and `en` (`ltr`) as equal first-class citizens using CSS logical properties.

4. **Permissive Apache-2.0 Licensing:**
   - Keep all code, templates, and linked dependencies strictly compatible with **Apache-2.0** (no linked GPL/AGPL crates) so anyone can fork Oru Studio to build specialized themes or commercial studios without friction.

5. **Core `.oru` Format Philosophy & Strict Read-Only Boundary for External Websites:**
   - **Purpose of `.oru`:** `.oru` exists so **any static Astro website** — keeping 100% of its own bespoke design, typography, components, and interactivity — can be experienced as an **offline interactive book** (with user-configurable media download & size filters in sync settings).
   - **Universal Starter Template, Never a Forced Prison:** Oru Studio's built-in Messenger-style personal wiki is a zero-friction **default authoring template** so users can write and see Oru's capabilities immediately. It must never force authors or external websites to abandon their own custom Astro templates.
   - **Dual Reading Modes (`📖 Book` / `📰 Feed`):** Subscribed websites and books support two complementary views inside the Viewer — **`📖 Book (.oru)`** for the authentic static offline book experience, and **`📰 Feed (RSS)`** for a clean chronological notification stream of recent updates (using the site's RSS/Atom feed).
   - **Never a Generic External Astro CMS:** Oru Studio is **NOT** a generic CMS or admin panel for arbitrary external Astro themes. Every Astro theme (such as `Varen-Astrocore`, Starlight, or custom blogs) keeps its own dedicated admin/publishing panel (e.g., **[Varen Astroid](https://github.com/seyalco/Varen-Astroid)**). For external websites, Oru Studio acts strictly as a **Read-Only Offline Reader** following **[docs/oru-compatible-sites.md](docs/oru-compatible-sites.md)**:
     1. **Level 2 (Preferred — Native Oru-Compatible Site):** Auto-discover `<link rel="alternate" type="application/oru+json" href="...">` in `<head>` and subscribe directly to its native `oru-feed.json`, preserving 100% of the site's authentic theme and components.
     2. **Level 1 (Fallback — Standard RSS / Atom Reader):** Auto-discover RSS 2.0 / Atom feeds (`/rss.xml`, `/threads.xml`, `/feed.xml`, `/atom.xml`, or `<link rel="alternate">`) and compile a clean, read-only offline `.oru` edition + chronological `📰 Feed` stream.
   - **Strict Navigation Isolation:** When the user switches to a Read-Only received book/website, authoring-only navigation tabs (`Topics`, `Journal`, `Media Vault`, `Publish`, `Settings`) must never silently display a different authored book; they stay hidden until the user selects an authored book in the Vault.

## Specialized Workspace Skills

Activate the matching skill in `skills/` (auto-discovered via `.agents/skills.json`) when working on its domain:

- `skills/oru-studio-authoring-and-templates/SKILL.md` — Managing workspace books, chapters/notes authoring blocks (`quiz`, `spoiler`, `code`, `wikilink`), RTL/LTR base template rendering, and hackable Astro project scaffolding.
- `skills/oru-studio-media-and-export/SKILL.md` — Local Media Vault uploads (`public/media/`), external embed origin declarations, and deterministic `.oru` / `--single-html` / `oru-feed.json` export via `oru-maker-core`.

## North-Star Vision (Permanent Product Direction)

> **Freedom, beauty, and visual identity of the independent web (Astro) + zero-friction, always-up-to-date, offline UX of messenger channels (Telegram) for the end reader.**

1. **Channel-style membership, not a manual feed reader:** Subscribing to a website or book behaves like joining a Telegram channel — automatic background updates, unread counters, and offline copies by default (with per-subscription manual/personalized sync controls).
2. **Two complementary views with smart defaults:**
   - **`📰 Feed` (default for website subscriptions):** RSS/Atom content becomes a native, consistent, fully offline stream inside Oru Studio. The full article text, images, audio, and video open **inside the app with no internet**, not as a 2-line summary linking out to a browser.
   - **`📖 Book (.oru)`:** For Level-2 Oru-compatible sites (`seyalcraft-fa`, `seyalcraft-en`, etc.) the reader opens the site as a true offline `.oru` book with 100% of its original design, typography, search, and components.
3. **Telegram-style Data & Storage control:** Text/structure/core is always synced lightweight; automatic download of photos, audio, video, and attachments (by type and max size), per-site cache quota, global cache quota, and auto-cleanup schedule (`3 days / 1 week / 1 month / 3 months / Forever`) are fully user-controlled.
4. **Reader interaction from inside the book/feed (comments & likes, never a CMS):** Oru Studio remains strictly a reader — never an admin panel for external sites — but readers can like/comment on supported Oru-compatible sites (with an offline outbox) and save private notes/quotes into their own notebook.
5. **Calm decentralized discovery without central lock-in or tokenomics ([docs/explore-roadmap.md](docs/explore-roadmap.md)):** Readers discover new independent websites and `.oru` books through static curated catalogs (`oru-catalog.json`), author Webrings (`recommends` in `oru-feed.json`), shareable `.oru-pack.json`/OPML shelves, instant global offline search, and transparent on-device Lenses (`w2 = 0` — zero paid ranking, zero telemetry).
