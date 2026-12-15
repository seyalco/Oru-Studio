# Oru Studio Contributor & Agent Guidance

**Oru Studio** is the standalone, zero-friction **desktop authoring studio** and **hackable base Astro book template** for creating `.oru` interactive books and personal archives.

**Strict Ecosystem Boundaries:**
- **Packaging, offline auditing, deterministic `.oru` ZIP generation, `--single-html`, and `oru-feed.json` publishing** belong strictly to **`oru-maker-core`** (synced with **[Oru-Maker-Core](https://github.com/seyalco/Oru-Maker-Core)**). Never duplicate ZIP packing or format-validation logic inside Studio HTTP/UI handlers.
- **Reading, library sync, and BYOK AI translation** belong exclusively to **[Oru-Viewer](https://github.com/seyalco/Oru-Viewer)**.
- **Zero cloud lock-in:** Never require Cloudflare R2, S3, D1, Workers, or remote accounts to create, store media in, preview, or export a book.

Before changing workspace layout, base template structure, media handling, or build pipelines, read **[docs/foundation/](docs/foundation/README.md)** and **[docs/architecture.md](docs/architecture.md)**.

## Non-Negotiable Architectural Invariants

1. **Zero-Friction Local-First Authoring:**
   - Launching `oru-studio` must work immediately on `127.0.0.1` with a managed multi-book workspace (`~/OruBooks` by default) and **zero Node.js prerequisite** for the built-in base template.
   - Every book folder created by Oru Studio must remain a clean, standard, inspectable **Astro project** (`package.json`, `astro.config.mjs`, `oru.manifest.json`, `book.studio.json`, `src/`, `public/media/`) so power users can customize or fork the template freely and run `astro build` whenever desired.

2. **Local Media Inside `.oru` by Default, External Embeds by Choice:**
   - Uploaded voice memos, images, videos, and attachments are stored directly inside `<book>/public/media/` (with strict path-traversal rejection and safe filename sanitization) and packaged inside the `.oru` archive (`STORE` mode via `oru-maker-core`) so the resulting book works 100% offline.
   - External media embeds (such as YouTube iframes or external download links) are strictly opt-in; any approved external `https://` embed origin is declared cleanly in `oru.manifest.json` (`permissions.network`).

3. **English Reference UI Until Stable v1.0; Full RTL/LTR Book Content:**
   - **English (`en`, `ltr`) is the default and reference UI language** while the application is in active pre-stable development. Keep interface language switching inside Settings only, and do **not** spend development cycles maintaining multi-language UI translation catalogs until the product reaches v1.0 stability.
   - Book **content** authored and rendered by Oru Studio must still treat `fa`/`ar` (`rtl`, preserving `U+200C` ZWNJ and `<bdi>` isolation) and `en` (`ltr`) as equal first-class citizens using CSS logical properties.

4. **Permissive Apache-2.0 Licensing:**
   - Keep all code, templates, and linked dependencies strictly compatible with **Apache-2.0** (no linked GPL/AGPL crates) so anyone can fork Oru Studio to build specialized themes or commercial studios without friction.

5. **Strict Read-Only Boundary for External Websites (Never a Generic Astro CMS):**
   - **Oru Studio is NOT a generic CMS or admin panel for arbitrary external Astro themes.** Every Astro site template (such as `Varen-Astrocore`, Starlight, or custom blogs) has its own content schemas, media pipelines (e.g., R2/S3), and deployment flows; managing and publishing those sites belongs strictly to their own dedicated admin panels (such as **[Varen Astroid](https://github.com/seyalco/Varen-Astroid)**).
   - For external websites, Oru Studio acts **strictly as an offline Read-Only Reader** following the two-level contract in **[docs/oru-compatible-sites.md](docs/oru-compatible-sites.md)**:
     1. **Level 2 (Preferred — Native Oru-Compatible Site):** Auto-discover `<link rel="alternate" type="application/oru+json" href="...">` in the site's HTML `<head>` and subscribe directly to its native `oru-feed.json`, preserving 100% of the site's authentic theme and components.
     2. **Level 1 (Fallback — Standard RSS / Atom Reader):** Auto-discover RSS 2.0 / Atom feeds (`/rss.xml`, `/threads.xml`, `/feed.xml`, `/atom.xml`, or `<link rel="alternate">`) and compile a clean, read-only offline `.oru` edition.
   - If a user wants to draft raw thoughts offline on mobile/desktop before publishing to an external site, they write them inside their own personal Oru Studio notebook and let their site's dedicated tool or agent transform and publish them separately. Do **not** add arbitrary external-site post editors, frontmatter writers, or cloud deployment panels to Oru Studio.

## Specialized Workspace Skills

Activate the matching skill in `skills/` (auto-discovered via `.agents/skills.json`) when working on its domain:

- `skills/oru-studio-authoring-and-templates/SKILL.md` — Managing workspace books, chapters/notes authoring blocks (`quiz`, `spoiler`, `code`, `wikilink`), RTL/LTR base template rendering, and hackable Astro project scaffolding.
- `skills/oru-studio-media-and-export/SKILL.md` — Local Media Vault uploads (`public/media/`), external embed origin declarations, and deterministic `.oru` / `--single-html` / `oru-feed.json` export via `oru-maker-core`.
