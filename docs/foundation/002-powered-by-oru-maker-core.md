# 002 — Powered by `Oru-Maker-Core` (Strict Packaging Separation)

- **Status:** Accepted
- **Date:** 2026-12-08

## Decision

Oru Studio delegates all `.oru` archive validation, relative-path normalization, external origin auditing, deterministic `Deflate`/`STORE` smart-ZIP creation, `--single-html` bundling, and `oru-feed.json` updates to **`oru-maker-core`**.

## Why

- Keeping packaging logic in one authoritative engine guarantees that `.oru` books exported visually from `Oru-Studio` and `.oru` books built in CI by `Oru-Maker-Core` conform to the exact same `.oru` v1 specification and stream identically in `Oru-Viewer`.

## Rejected Alternatives

- **Re-implementing ZIP packaging or manifest validation inside Studio UI handlers:** Causes silent spec divergence and subtle streaming/CSP bugs.

## Consequences

- All Studio export endpoints invoke `oru_maker_core::pack_dist_directory`, `pack_astro_project`, or `feed_update` directly.
