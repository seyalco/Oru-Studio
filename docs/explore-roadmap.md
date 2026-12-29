# Calm Decentralized Discovery & Explore Roadmap

> **Vision:** Replace noisy, centralized algorithmic feeds with a **calm, independent-web sanctuary** where authors keep 100% creative ownership (`.oru`, Astro, `Varen-Astrocore`, static `.zip`, or RSS) and readers gain effortless discovery, transparent local ranking, and instant offline search — **with zero central monopoly, zero tracking, and zero crypto/token friction.**

---

## Design Principles

1. **Pull, Never Push (`w2 = 0`):** The reader chooses *how* to view their library through transparent, selectable **Lenses**. Money or paid promotion never buys visibility.
2. **Static-First Decentralized Discovery:** Just as `oru-feed.json` solved independent publishing without a central server, **`oru-catalog.json`** and author **`recommends` (Webring / Blogroll)** solve discovery using plain static JSON files hostable anywhere (GitHub Pages, Cloudflare Pages, personal websites, LAN, or local files).
3. **No Tokenomics, No Gamified Jury:** Spam is solved naturally through human-curated catalogs and Web-of-Trust recommendations — never by injecting suspect posts into a reader's sanctuary or turning reading into a financialized game.
4. **100% Local-First Privacy:** Personal relevance ranking (`🎯 For You (Local)`) and full-text search run strictly on-device over cached offline data and `🔖 Saved` tags. Zero telemetry leaves the user's machine.
5. **Respects Oru Ecosystem Boundaries:** Packaging and schema definitions live in `oru-format` and `oru-maker-core`; Oru Studio remains a calm authoring studio and read-only offline reader, never a generic CMS for external websites.

---

## Phased Rollout

### Phase 1 — Unified Calm Reading Stream & Transparent Local Lenses (`🏠 Unified Stream`)
- [x] Aggregate cached offline posts across all subscribed sites (`📰 Feed` caches + installed `.oru` / static `.zip` books) into a single calm reading stream.
- [x] Six transparent, user-selectable **Lenses**:
  - `🌊 Chronological` — pure newest-first across all followed sites.
  - `📖 Deep Reads` — long-form articles and full `.oru` / `.zip` books, filtering out short noise.
  - `🧵 Short Notes` — micro-posts and chronological threads.
  - `🎧 Media & Audio` — items containing images, audio, or video.
  - `✨ Quiet Gems` — anti-flood fairness lens that dampens high-frequency feeds so thoughtful slow writers are never drowned out.
  - `🎯 For You (Local)` — on-device relevance scoring derived transparently from the reader's `🔖 Saved` tags, displaying the exact match reason on every item (`w2 = 0`).
- [x] One-click jump into the offline article reader or `.oru` Book Viewer, plus direct `🔖 Save` bookmarking.

### Phase 2 — Unified Offline Search (`🔎 Global Search`)
- [x] Single fast offline search API (`GET /api/search/global`) and UI across:
  1. Authored personal notebooks (`💬 Notebooks`)
  2. Cached offline subscription articles & threads (`📰 Feeds`)
  3. Installed `.oru` books (`📖 .oru Books`, indexing `search-index.json` + manifest/TOC)
  4. Cache-immortal personal archive (`🔖 Saved`)
- [x] Integrated into both the `🧭 Explore → 🔎 Global Search` tab and the `Ctrl+K` Command Palette.

### Phase 3 — Decentralized Catalogs & Author Webring (`🧭 Explore`, `oru-catalog.json` & `recommends`)
- [x] Canonical `OruCatalog` (`oru-catalog.json` v1.0) and additive `OruFeed.tags` + `OruFeed.recommends` schemas in `oru-format`.
- [x] Subscribable static catalogs (`http(s)://` URLs or local files) with a built-in Open Starter Catalog so first-time users immediately see real Oru-compatible sites.
- [x] Automatic **Webring ("Recommended by Authors You Follow")** surfaced from `recommends` in followed sites' `oru-feed.json`.
- [x] One-click **Curator Export**: any reader can publish their own curated shelf as a valid `oru-catalog.json`.

### Phase 4 — Shareable Subscription Packs, OPML & Zero-Friction Author Discovery (`📦 Packs`)
- [x] Import/Export entire reading shelves as **`.oru-pack.json`** (`OruCatalog` v1.0) or standard **OPML** (`oru-subscriptions.opml`).
- [x] Author Discovery Profile in Book Settings (`tags` and `recommends` Webring) emitted automatically into `oru-feed.json` on publish, plus one-click **Copy Catalog Entry JSON** for listing a book in any open catalog.

### Phase 5 — Optional Cryptographic Trust & Open Community Indexers (`🔐 Future`)
- [ ] Optional `Ed25519` detached signatures on `oru-feed.json` and `oru-catalog.json` for zero-trust offline/USB/Bluetooth sharing.
- [ ] Optional opt-in **Open Search Indexer** contract so communities can host stateless search endpoints over public `oru-catalog.json` collections without creating a central monopoly.
