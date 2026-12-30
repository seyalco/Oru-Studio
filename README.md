<p align="center"><img src="branding/oru-studio.png" alt="Oru Studio logo" width="112" height="112" /></p>

# Oru Studio

[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg?style=flat-square)](LICENSE)
[![Website & Guides](https://img.shields.io/badge/Website-Docs_%26_Story-10b981?style=flat-square)](https://seyalco.github.io/Oru-Studio-Site/)
[![Engine: Oru-Maker-Core](https://img.shields.io/badge/Engine-Oru--Maker--Core-0ea5e9?style=flat-square)](https://github.com/seyalco/Oru-Maker-Core)
[![Viewer Core: Oru-Viewer-Core](https://img.shields.io/badge/Viewer_Core-Oru--Viewer--Core-6366f1?style=flat-square)](https://github.com/seyalco/Oru-Viewer-Core)

> **Zero-friction standalone desktop studio and hackable base Astro book template for creating rich offline `.oru` interactive books, courses, serialized novels, and personal knowledge archives.**

**Oru Studio** is a standalone, open-source (**Apache-2.0**) desktop authoring studio powered by **[Oru Maker Core](https://github.com/seyalco/Oru-Maker-Core)**. It is designed for creators, educators, writers, and personal archive keepers who want the full interactive power of `.oru` Astro books—without touching a terminal, learning Astro internals, or configuring cloud buckets like R2/S3.

---

## Why Oru Studio Exists

Most people who want to publish an interactive guide, compile a personal media-rich notebook, or serialize a novel do **not** want to configure Node toolchains, manage Cloudflare buckets, or hand-edit HTML layouts:

1. **Zero-friction entry point:** Launch one standalone desktop executable (`oru-studio`). Your books live cleanly inside a managed local workspace (`~/OruBooks/` by default). Create a new book, write chapters & short notes visually, drop in voice recordings/images/videos, preview live, and export a single `.oru` file in one click.
2. **Local-first media inside `.oru` (no cloud buckets required):** Uploading an image, voice memo, video, or attachment saves it inside the book's local `public/media/` folder and packs it directly into the `.oru` archive (`STORE` mode for instant zero-extract `HTTP 206` streaming in **[Oru Viewer](https://github.com/seyalco/Oru-Viewer)**). Prefer keeping book size small? You can just as easily embed a YouTube video or external file link—100% creator's choice.
3. **A hackable base template, not a closed prison:** Every book created by Oru Studio is a clean, standard Astro project (`astro.config.mjs`, `oru.manifest.json`, `src/content/`, `public/media/`). Non-technical users can export instantaneously via Studio's built-in zero-Node renderer, while designers and developers can fork `Oru-Studio` or customize any book's Astro template freely and build with full `astro build`.

Read the full background in **[The Story Behind Oru Studio](docs/story.md)**.

---

## Ecosystem Position

```mermaid
flowchart LR
    S["Oru Studio (Standalone Desktop App & Hackable Base Template)"] -->|Uses packaging engine| C["Oru Maker Core (Rust Library, CLI & TUI)"]
    C -->|Packs deterministic| O[".oru Archive (HTML + Local Voice/Image/Video Media)"]
    C -->|Optional handout| H["Standalone .html"]
    C -->|Optional feed| F["oru-feed.json (Static Host)"]
    O --> V["Oru Viewer Core (Built-in & Reusable Reader Engine)"]
    F -->|SHA-256 Verified Updates| V
```

---

## Key Capabilities (v0.1)

- **Managed Multi-Book Workspace (`~/OruBooks/`):** Keep multiple independent books side by side—personal archives, educational courses, bilingual wikis, or serialized novels—each in its own clean project folder.
- **Visual Chapters & Short Notes (Threads) Composer:** Write long-form chapters (`fa` Persian RTL & `en` English LTR) and quick notes/threads with one-click toolbar blocks for **Interactive Quizzes**, **Spoilers**, **Copyable Code Blocks**, **Wiki Hover Links**, **Local Media**, and **External Embeds (YouTube / Links)**.
- **Local Media Vault (No R2 / Cloud Required):** Upload voice recordings (`.opus`/`.mp3`/`.m4a`), images (`.webp`/`.png`/`.jpg`/`.svg`), videos (`.mp4`/`.webm`), or attachments straight into `public/media/` to bundle offline inside `.oru`—or attach external stream/download URLs transparently declared in `manifest.permissions.network`.
- **Dual Build Engine (Instant Zero-Node + Full Custom Astro):**
  - **Instant Studio Build:** Compiles the base book template (chapters, notes, interactive widgets, dark/light themes, bilingual switcher, local media) directly in Rust in milliseconds and packs it through **`oru-maker-core`**—even with zero Node.js installed.
  - **Custom Astro Build:** Run full `astro build` -> `oru-maker-core` whenever you customize the Astro template with bespoke components or Tailwind layouts.
- **One-Click Live Preview, `.oru` Export, `--single-html`, & `oru-feed.json`:** Preview your compiled interactive book live inside Studio, export a verified `.oru` archive, optionally emit a single-file `.html`, and update a static subscription feed for readers.

---

## Download & Install (Application Menu Shortcuts Included)

Pre-built native packages are published on **[GitHub Releases](https://github.com/seyalco/Oru-Studio/releases)** with `SHA256SUMS.txt` and automatically register **Oru Studio** in your OS application menu:

| Platform | Package | How to Install |
| :--- | :--- | :--- |
| **Linux (Debian / Ubuntu / Mint)** | `oru-studio_<ver>_linux_amd64.deb` | `sudo apt install ./oru-studio_*_linux_amd64.deb` *(adds **Oru Studio** to your Application Menu automatically)* |
| **Linux (Fedora / RHEL / openSUSE)** | `oru-studio-<ver>-1.x86_64.rpm` | `sudo dnf install ./oru-studio-*.x86_64.rpm` *(adds **Oru Studio** to your Application Menu automatically)* |
| **Linux (Portable Archive)** | `oru-studio-<ver>-linux-amd64.tar.gz` | Extract and run `./scripts/install-launcher.sh` to install the Application Menu shortcut (`--uninstall` to remove) |
| **macOS** | `oru-studio-<ver>-macos-arm64.zip` | Extract and drag **Oru Studio.app** to **Applications** |
| **Windows** | `oru-studio-<ver>-windows-amd64-setup.exe` | Run the installer *(adds Start Menu & optional Desktop shortcuts)* |

Launching **Oru Studio** from the Application Menu automatically starts the local studio server (`127.0.0.1:3350`) and opens it in your default browser; launching it again while already running re-opens the active Studio tab cleanly. Pass `--no-browser` for headless CLI launch.

### Build & Install Launcher From Source

```bash
cargo build --release --bin oru-studio
./scripts/install-launcher.sh ./target/release/oru-studio
```

---

## Repository Documentation Map

| Document | Purpose |
| :--- | :--- |
| **[docs/story.md](docs/story.md)** | Why Oru Studio exists as a zero-friction personal book & archive studio |
| **[docs/architecture.md](docs/architecture.md)** | Managed workspace layout, Local Media Vault vs External Embeds, Dual Build Engine, and `Oru-Maker-Core` integration |
| **[docs/oru-compatible-sites.md](docs/oru-compatible-sites.md)** | Open 2-level specification for making any Astro / static website subscribable in Oru Studio (Native `.oru` feed + RSS/Atom Read-Only Reader + static `.zip` hosting) |
| **[docs/explore-roadmap.md](docs/explore-roadmap.md)** | Phased roadmap for Calm Decentralized Discovery, Transparent Local Lenses, Unified Offline Search, Static Catalogs (`oru-catalog.json`), and Author Webrings |
| **[docs/roadmap.md](docs/roadmap.md)** | Phased implementation and standalone desktop packaging roadmap (`M0`–`M5`) |
| **[docs/foundation/](docs/foundation/README.md)** | Architectural Decision Records (`001`–`005`) |
| **[AGENTS.md](AGENTS.md)** | Contributor & AI agent rules and ecosystem boundaries |
| **[skills/](skills/)** | Workspace skills for base-template customization and local-media/export workflows |

---

## License

Oru Studio and its base book template are released under the permissive **[Apache License 2.0 (Apache-2.0)](LICENSE)**. Anyone may fork Oru Studio to build custom book themes or commercial studios, and authors retain 100% ownership over the `.oru` books they create, share, or sell.

## North-Star Vision (Permanent Product Direction)

> **Freedom, beauty, and visual identity of the independent web (Astro) + zero-friction, always-up-to-date, offline UX of messenger channels (Telegram) for the end reader.**

1. **Channel-style membership, not a manual feed reader:** Subscribing to a website or book behaves like joining a Telegram channel — automatic background updates, unread counters, and offline copies by default (with per-subscription manual/personalized sync controls).
2. **Two complementary views with smart defaults:**
   - **`📰 Feed` (default for website subscriptions):** RSS/Atom content becomes a native, consistent, fully offline stream inside Oru Studio. The full article text, images, audio, and video open **inside the app with no internet**, not as a 2-line summary linking out to a browser.
   - **`📖 Book (.oru)`:** For Level-2 Oru-compatible sites (`seyalcraft-fa`, `seyalcraft-en`, etc.) the reader opens the site as a true offline `.oru` book with 100% of its original design, typography, search, and components.
3. **Telegram-style Data & Storage control:** Text/structure/core is always synced lightweight; automatic download of photos, audio, video, and attachments (by type and max size), per-site cache quota, global cache quota, and auto-cleanup schedule (`3 days / 1 week / 1 month / 3 months / Forever`) are fully user-controlled.
4. **Reader interaction from inside the book/feed (comments & likes, never a CMS):** Oru Studio remains strictly a reader — never an admin panel for external sites — but readers can like/comment on supported Oru-compatible sites (with an offline outbox) and save private notes/quotes into their own notebook.

## 🔖 Saved — Cache-Immortal Personal Archive

Oru Studio includes a personal **Saved** space (inspired by Saved Messages) stored independently in `<workspace>/.oru-saved/` as one atomic JSON file per item plus content-addressed media copies. Saved articles, threads, quotes, book pages, and quick memos keep their full offline text and images even after site cache cleanup, media reset, or unsubscribing. Items support user tags, pins, private notes, full offline reading, copy-to-topic into authored books, and conflict-free Device Sync; starred authored notes are also gathered in one view.
