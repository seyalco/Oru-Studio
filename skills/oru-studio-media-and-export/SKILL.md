---
name: oru-studio-media-and-export
description: >-
  Maintain Oru Studio's Local Media Vault (voice notes, images, videos,
  attachments stored in public/media/ and packed into .oru), optional external
  embed origin approval, and .oru / --single-html / oru-feed.json export via
  oru-maker-core. Use when working on media upload APIs or export endpoints.
---

# Local Media Vault & `oru-maker-core` Export Pipeline

Read [../../docs/foundation/002-powered-by-oru-maker-core.md](../../docs/foundation/002-powered-by-oru-maker-core.md) and [../../docs/foundation/003-local-media-in-oru-not-cloud-r2.md](../../docs/foundation/003-local-media-in-oru-not-cloud-r2.md) first.

## Implementation Procedure

1. **Sanitize Every Uploaded Filename:**
   - Strip directory components, reject `..`, null bytes, or hidden dotfiles, and write uploads strictly inside `<book>/public/media/<safe-filename>`.
2. **Preserve `STORE` Compression for Media via `oru-maker-core`:**
   - Copy `public/media/*` into staged `dist/media/` and delegate packaging exclusively to `oru_maker_core::pack_dist_directory` (or `pack_astro_project` when full Astro build mode is requested). Never roll a custom ZIP writer inside Studio.
3. **Handle External Embeds Transparently:**
   - When an author adds a YouTube embed or external download URL, record any approved `https://` origin in `oru.manifest.json` (`permissions.network`) so `Oru-Viewer` can authorize it cleanly under CSP.

## Verification Checklist

- Upload a binary media fixture (e.g., `.opus` or `.webp`), embed it in a chapter, run export, and open the resulting `.oru` with `oru_format::OruArchive::open` to assert:
  - `manifest.json` is valid,
  - the media file exists under `site/media/` with `is_stored == true` (`STORE` mode for `HTTP 206` streaming),
  - and HTML chapters use `Deflate` (`is_stored == false`).
