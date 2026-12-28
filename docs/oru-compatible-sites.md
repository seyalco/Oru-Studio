# Oru-Compatible Static Websites & Scope Boundary

This document defines the open contract for subscribing to external static websites (Astro blogs, personal sites, documentation hubs, and `Varen-Astrocore` websites) inside **Oru Studio** — and states the intentional architectural boundary between **Oru Studio** and dedicated website admin panels.

---

## Core Philosophy: Authentic Offline Astro Sites + Dual Viewing Modes

The goal of the `.oru` format is **not** to turn every website into a Telegram clone or a generic RSS feed reader. Its core purpose is to let **any static Astro website** be distributed and read as an **offline interactive book** — preserving its own authentic design, typography, and custom components while giving readers control over which media types and file sizes are cached offline.

- **Oru Studio's Messenger Wiki = Universal Default Authoring Template:** It gives non-technical users a joyful, zero-friction writing experience from minute one, while never preventing creators from building custom `.oru` books with their own bespoke Astro templates.
- **Dual Reading Modes (`📖 Book` | `📰 Feed`):** Just like `🌳 Tree` and `☰ Flat` in the notebook sidebar, any subscribed website/book in the Viewer can switch between:
  - **`📖 Book (.oru)`** — the complete offline `.oru` book (your authentic bespoke Astro website when Level 2 is published).
  - **`📰 Feed (RSS)`** — a clean, chronological notification stream powered by the website's RSS/Atom feed so readers can catch the latest posts and threads at a glance.

## Architectural Boundary: Reader vs. Dedicated Admin Panel

**Oru Studio is a local-first personal notebook/wiki studio and an offline `.oru` / RSS reader — it is NOT a generic CMS or admin panel for arbitrary external Astro themes.**

Every Astro template is its own ecosystem with custom frontmatter schemas, media storage (e.g., Cloudflare R2 / S3), interactive widgets, and deployment pipelines. Trying to force Oru Studio to edit arbitrary external Astro repositories degrades both the notebook experience and the website's own authoring experience.

Therefore:
- **Reading external websites:** Oru Studio acts strictly as a **Read-Only Offline Reader** (manual Receive/Update by default, optional Auto-Update, plus a direct link to the live website).
- **Authoring & publishing external websites:** Belongs to that website's dedicated admin tool (for example, **[Varen Astroid](https://github.com/seyalco/Varen-Astroid)** for `Varen-Astrocore` sites), or to drafting raw personal notes inside your own Oru Studio notebook and transforming/publishing them with your site's own workflow.

---

## Two-Level Discovery Contract for Static Websites

When a user pastes any website URL (for example `https://fa.seyalcraft.net` or `https://en.seyalcraft.net`) into **Oru Studio → Subscriptions**, Oru Studio resolves it in strict priority order:

### Level 2 (Recommended): Native Oru-Compatible Website (`application/oru+json`)

To deliver **100% of your Astro website's authentic design, custom components, fonts, dark/light themes, and incremental delta sync** inside Oru Studio / Oru Viewer:

1. Build your Astro site normally (`astro build` → `dist/`).
2. Pack `dist/` into a deterministic `.oru` archive + content-addressed delta sync tree (`oru-sync.json`, `objects/`, and `oru-feed.json`) using **`oru-maker-core`**, and host those static files alongside your site (for example under `/oru/`):
   ```bash
   oru-maker-core pack ./dist --out ./dist/oru/site.oru
   oru-maker-core sync-export ./dist/oru/site.oru --out ./dist/oru/
   oru-maker-core feed-update ./dist/oru/oru-feed.json \
     --oru ./dist/oru/site.oru \
     --url https://example.com/oru/site.oru \
     --sync-url https://example.com/oru/oru-sync.json
   ```
3. Add **one `<link>` tag** inside your site's HTML `<head>`:
   ```html
   <link
     rel="alternate"
     type="application/oru+json"
     title="Oru Offline Edition"
     href="/oru/oru-feed.json"
   />
   ```

When Oru Studio sees `type="application/oru+json"` (or `application/vnd.oru.feed+json`), it subscribes directly to your native `oru-feed.json` with SHA-256 verification and CAS delta sync — never altering your layout or design.

---

### Level 1 (Zero-Config Fallback): Standard RSS 2.0 / Atom Read-Only Reader

If a website does not yet publish a native `application/oru+json` feed, Oru Studio automatically falls back to **Read-Only RSS/Atom Reader mode**:

1. Discovers feeds from `<link rel="alternate" type="application/rss+xml|application/atom+xml">` in `<head>`, plus common static-site paths (`/rss.xml`, `/threads.xml`, `/feed.xml`, `/atom.xml`).
2. Checks for updates by hashing feed metadata only (fast, tiny XML check); background sync keeps subscribed books and Feed caches fresh on the user's chosen cadence (on by default, or switchable to manual only).
3. When the user clicks **Receive / Update**, fetches full static article HTML for summary-only feeds, groups `/threads.xml` into a chronological stream when present, respects RTL/LTR language direction (`fa`, `ar`, `en`, ...), and compiles a clean offline-readable `.oru` edition.
4. Displays the subscription strictly as a **Read-Only RSS Reader** item with a direct link back to the live site.

---

## Reader Interactions Contract (`Oru Interaction Contract`) — Additive, Backward-Compatible

Level-2 publishers may include an optional `interactions` block inside `oru-feed.json`:

```json
"interactions": {
  "provider": "varen-interactions-v1",
  "api_base_url": "https://account.fa.seyalcraft.net",
  "views_api_url": "https://interaction.fa.seyalcraft.net",
  "supports_likes": true,
  "supports_comments": true,
  "auth": "email-otp"
}
```

- `api_base_url` is the reader' interaction/auth service origin; `views_api_url` is the optional view-count origin.
- `permissions.network` in the `.oru` manifest must include these origins so online interactive widgets are allowed inside `📖 Book`; offline reading still works without them.
- Oru Studio acts as a same-origin local proxy for these endpoints (avoiding CORS and keeping the session cookie/token private on the local disk), caches approved comments for offline reading, and queues comments in an offline outbox to flush when connectivity returns.
- When a site has no interactions API (plain RSS), Oru Studio still offers private offline notes and an optional "Discuss on website" link. The reader is never turned into an admin/CMS panel.

## Full Offline `📰 Feed` + Telegram-Style Storage

- Sync caches `feed-cache.json` with the full article content and media selected under the user's `SyncPolicy` (images/audio/video/attachments with per-file size limits). Core text/structure is always cached; rejected media is recorded as `OmittedAsset` metadata and shown as a one-click placeholder.
- Storage settings (`.oru-received/storage-settings.json`) include per-type download rules, per-site and total cache quotas, `keep_media_ttl` auto-cleanup, and background sync cadence. Pinned subscriptions are never auto-cleaned; core text is always preserved.

## Direct Static Website Hosting & `.zip` Archive Subscriptions

Users who already built a static website (Astro, Vite, Hugo, Next static export, or plain HTML/CSS/JS) can also bring it straight into Oru Studio without configuring a feed:

- **Direct Upload (`📦 Upload Static Site (.zip / .oru)`):** Drag-and-drop any compiled static website `.zip` or native `.oru` archive directly inside **Offline Library**. `oru-maker-core` automatically unwraps redundant top-level folders (such as `dist/`), rewrites root-absolute HTML and CSS asset URLs to offline-safe relative paths, infers `<title>` / `<meta>` / `lang` / `dir`, and installs it as a first-class offline `.oru` book with full Viewer, Saved Messages (`🔖 Save page`), QR Wi-Fi sharing, Storage Rules, in-place **Replace `.zip` / `.oru`**, and **Export `.oru`**.
- **Remote or Local `.zip` Subscription Link:** Paste any HTTPS, LAN, or local `.zip` archive link into **Subscribe by Link**. Oru Studio checks `HEAD` (`ETag` / `Last-Modified` / `Content-Length`) or local SHA-256 to detect new builds, and converts updated `.zip` releases into offline `.oru` books automatically on sync.


