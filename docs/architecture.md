# Oru Studio Architecture

Oru Studio is a standalone desktop authoring application written in **Rust** (`crates/oru-studio-app`) with an embedded, responsive **Studio UI** (`ui/`) served locally on `127.0.0.1` and powered directly by **`oru-maker-core`** and **`oru-format`**.

---

## 1. High-Level Architecture

```mermaid
flowchart TB
    subgraph Desktop["Standalone Desktop App (oru-studio · 127.0.0.1)"]
        UI["Embedded Studio Web UI (Bilingual RTL/LTR · Composer · Media Vault · Preview)"]
        API["Axum Local Studio API (/api/books, /api/media, /api/export)"]
        RENDER["Dual Renderer (Instant Zero-Node Base Renderer OR Full Astro Build)"]
        CORE["oru-maker-core + oru-format (Audit · Smart-ZIP .oru · --single-html · oru-feed.json)"]
    end

    subgraph Workspace["Managed Local Workspace (~/OruBooks/)"]
        B1["my-course/ (book.studio.json · oru.manifest.json · src/ · public/media/)"]
        B2["personal-archive/ (Standard hackable Astro book folder)"]
    end

    UI <--> API
    API <--> Workspace
    API --> RENDER --> CORE
    CORE -->|Outputs| OUT["out/<book>.oru + optional .html + oru-feed.json"]
```

---

## 2. Managed Book Folder Layout

Every book created inside the workspace (default `~/OruBooks/<slug>/`) is simultaneously:
1. Directly editable by **Oru Studio's visual composer** (`book.studio.json` + Markdown files in `src/content/` + media in `public/media/`), AND
2. A **standard, hackable Astro project** (`package.json`, `astro.config.mjs`, `oru.manifest.json`, `src/layouts/BaseBookLayout.astro`) that developers can open in any editor or fork into a custom template.

```text
~/OruBooks/my-personal-handbook/
├── book.studio.json          # Visual studio metadata (accent theme, chapters/notes index, embeds)
├── oru.manifest.json         # Canonical .oru v1 manifest overrides (locales, TOC, permissions.network)
├── astro.config.mjs          # Standard static Astro config for power-user customization
├── package.json              # Standard Astro package manifest
├── cover.svg                 # Optional book cover (customizable via upload)
├── public/
│   └── media/                # Local Media Vault (voice notes, images, videos, attachments packed into .oru)
├── src/
│   ├── content/
│   │   ├── chapters/         # Long-form Markdown/MDX chapters
│   │   └── notes/            # Short personal notes / threads
│   └── layouts/
│       └── BaseBookLayout.astro
└── out/
    ├── my-personal-handbook.oru
    ├── my-personal-handbook.html   # Optional --single-html export
    └── oru-feed.json               # Optional serverless subscription feed
```

---

## 3. Dual Build Engine: Instant Zero-Node vs. Full Custom Astro

To guarantee **zero setup friction** for non-technical users without sacrificing **full Astro extensibility**:

1. **Instant Zero-Node Base Renderer (`mode: "instant"`, default):**
   - Compiles the book's Markdown chapters, short notes/threads, interactive directives (`:::quiz`, `:::spoiler`, fenced copyable code, `[text](chapter){preview="..."}` wiki hover links, local audio/video/image players, and approved YouTube/external embed cards) directly in Rust into `dist/` (supporting bilingual `fa` RTL + `en` LTR and native dark/light themes), copies `public/media/` into `dist/media/`, and passes `dist/` to **`oru_maker_core::pack_dist_directory`**.
   - Runs in **< 100 ms** with **zero Node.js dependency**, producing a 100% compliant `.oru` archive (`Deflate` markup + `STORE` media).
2. **Full Custom Astro Build (`mode: "astro"`):**
   - For creators who have customized `src/` with custom Astro components, Tailwind, or MDX plugins, Studio delegates directly to **`oru_maker_core::pack_astro_project`**, running `<pm> run build` -> offline path normalization -> `permissions.network` audit -> deterministic `.oru` packaging.

---

## 4. Local Media Vault vs. Optional External Embeds

- **Local Media (Offline-First Default):** Uploading a voice memo (`.opus`, `.mp3`, `.m4a`, `.ogg`), image (`.webp`, `.png`, `.jpg`, `.svg`, `.gif`), video (`.mp4`, `.webm`), or file stores it inside `public/media/` with a sanitized filename. When packaged through `oru-maker-core`, binary media entries are automatically packed with `STORE` (`method = 0`) so **Oru Viewer** streams them with `HTTP 206` byte ranges and zero disk extraction.
- **External Embeds (Creator's Choice):** Creators can insert a YouTube embed or external download URL at any time. Studio automatically extracts the HTTPS origin (e.g., `https://www.youtube-nocookie.com`) and records it in `oru.manifest.json` (`permissions.network`) so **Oru Viewer** surfaces and permits it cleanly.

---

## 5. Dependency Note (`oru-maker-core`)

During v0.1 bootstrap (prior to publishing `oru-maker-core` to crates.io), `Oru-Studio` vendors synchronized copies of `crates/oru-format` and `crates/oru-maker-core` from **[Oru-Maker-Core](https://github.com/seyalco/Oru-Maker-Core)** so the repository builds cleanly both offline and in standalone CI. Once `oru-maker-core` is published on crates.io, `Cargo.toml` will depend on it directly by semver version.

## North-Star Vision (Permanent Product Direction)

> **Freedom, beauty, and visual identity of the independent web (Astro) + zero-friction, always-up-to-date, offline UX of messenger channels (Telegram) for the end reader.**

1. **Channel-style membership, not a manual feed reader:** Subscribing to a website or book behaves like joining a Telegram channel — automatic background updates, unread counters, and offline copies by default (with per-subscription manual/personalized sync controls).
2. **Two complementary views with smart defaults:**
   - **`📰 Feed` (default for website subscriptions):** RSS/Atom content becomes a native, consistent, fully offline stream inside Oru Studio. The full article text, images, audio, and video open **inside the app with no internet**, not as a 2-line summary linking out to a browser.
   - **`📖 Book (.oru)`:** For Level-2 Oru-compatible sites (`seyalcraft-fa`, `seyalcraft-en`, etc.) the reader opens the site as a true offline `.oru` book with 100% of its original design, typography, search, and components.
3. **Telegram-style Data & Storage control:** Text/structure/core is always synced lightweight; automatic download of photos, audio, video, and attachments (by type and max size), per-site cache quota, global cache quota, and auto-cleanup schedule (`3 days / 1 week / 1 month / 3 months / Forever`) are fully user-controlled.
4. **Reader interaction from inside the book/feed (comments & likes, never a CMS):** Oru Studio remains strictly a reader — never an admin panel for external sites — but readers can like/comment on supported Oru-compatible sites (with an offline outbox) and save private notes/quotes into their own notebook.

## 🔖 Personal Saved Archive (`.oru-saved/`)

The **Saved** workspace layer is intentionally separate from both publishable book projects and `.oru-received/` subscription caches:

```
<workspace>/.oru-saved/
  items/<saved-id>.json     # one atomic file per saved item (articles, threads, quotes, book pages, memos)
  media/<sha256>.<ext>      # copied media referenced by saved HTML (URLs rewritten to /api/saved/media/...)
```

- **Cache-immortal:** `storage.rs` cleanup/reset never touches `.oru-saved/`; deleting a subscription leaves saved snapshots and copied media intact. Deleting a saved item performs garbage collection for media that no other saved item references.
- **Conflict-free Device Sync:** `sync.rs` includes `.oru-saved/items/*.json` and `.oru-saved/media/*` in the manifest so saving item A on one device and item B on another merges cleanly without file conflicts.
- **Not auto-published:** saved items stay in the personal layer and only enter an authored `.oru` book when the user explicitly chooses **Copy to Topic** (`POST /api/saved/{id}/promote`), which writes a clean Markdown note and copies the first image into that book's `public/media/`.
