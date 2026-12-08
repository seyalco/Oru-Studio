# Oru Studio Roadmap

---

## M0 — Foundation & Standalone Studio Architecture (Completed)

- [x] Establish repository story (`docs/story.md`), architecture (`docs/architecture.md`), Foundation ADRs (`docs/foundation/001`–`005`), `AGENTS.md`, and Apache-2.0 licensing.
- [x] Define clear separation from **[Oru-Maker-Core](https://github.com/seyalco/Oru-Maker-Core)** (headless packaging engine) and **[Oru-Viewer](https://github.com/seyalco/Oru-Viewer)** (reader).

---

## M1 — Standalone Desktop Studio MVP (v0.1)

- [x] Implement `crates/oru-studio-app` (`oru-studio` single executable serving embedded Studio UI on `127.0.0.1:3350` with managed `~/OruBooks` workspace).
- [x] Implement Visual Composer for bilingual (`fa` RTL + `en` LTR) **Chapters** and **Short Notes / Threads** with 1-click interactive block insertion (`Quiz`, `Spoiler`, `Code`, `WikiLink`, `Local Media`, `External Embed`).
- [x] Implement **Local Media Vault** (`public/media/` upload/list/delete/insert) replacing cloud buckets, plus opt-in external embed origin approval.
- [x] Implement **Dual Build Engine**: Instant Zero-Node Base Renderer + Full Astro Build mode, both packaging deterministic `.oru` archives, optional `--single-html`, and `oru-feed.json` through `oru-maker-core`.
- [x] Built-in live HTML preview inside Studio and end-to-end automated integration tests.

---

## M2 — Richer Visual Editing, Cover Studio & Font Presets

- [ ] Visual drag-and-drop chapter reordering and hierarchical nested TOC editor.
- [ ] Built-in semantic font role selector (`body`, `heading`, `mono`) with local `.woff2` font bundling inside `public/fonts/`.
- [ ] In-browser microphone voice-note recorder saving `.opus`/`.webm` clips straight into the Local Media Vault.

---

## M3 — Hackable Template Gallery & Forkable Theme Packs

- [ ] One-click template importer/exporter (`Import Template ZIP` / `Export My Template`) so communities can share custom Astro book styles (Educational Course, Serialized Novel, Personal Zettelkasten Archive, Bilingual Research Wiki).
- [ ] Safe template updates preserving author chapters, notes, cover, and `public/media/`.

---

## M4 — Native Desktop Installers & One-Click Viewer Handoff

- [ ] Native `.deb`, `.rpm`, `.dmg`, and Windows `.exe` desktop installers with desktop/Start Menu launchers and automatic default-browser or Tauri window opening.
- [ ] "Open in Oru Viewer" direct handoff button after exporting `.oru`.
- [ ] Switch `Cargo.toml` to published `oru-maker-core` crate on crates.io.
