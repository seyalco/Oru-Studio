# 003 — Local Media Vault Inside `.oru` (Replaces Cloud R2/S3), External Embeds Optional

- **Status:** Accepted
- **Date:** 2026-12-08

## Decision

Uploaded voice recordings, images, videos, and downloadable attachments are stored directly inside each book's local `public/media/` folder and bundled offline inside the `.oru` archive (`STORE` mode for instant `HTTP 206` streaming). External embeds (e.g., YouTube or external file links) remain completely optional and creator-controlled.

## Why

- Personal book authors and archive keepers should never need to register a Cloudflare R2 bucket, S3 account, or CDN domain just to attach a voice note or photograph to their book.
- Packing binary media inside `.oru` guarantees true offline permanence while `oru-maker-core`'s `STORE` compression rule ensures zero-extract instant playback in `Oru-Viewer`.
- When creators intentionally want ultra-small `.oru` files by embedding YouTube videos or external download links, Studio records the approved HTTPS origin transparently in `manifest.permissions.network`.

## Rejected Alternatives

- **Mandating Cloudflare R2 / S3 object storage for uploads:** Creates high setup friction, recurring vendor dependencies, and broken offline archives.

## Consequences

- Studio validates uploaded filenames strictly (preventing path traversal), exposes instant media previews inside the composer, and automatically copies `public/media/` into `dist/media/` before packaging.
