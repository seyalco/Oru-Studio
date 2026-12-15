# Oru-Compatible Static Websites & Scope Boundary

This document defines the open contract for subscribing to external static websites (Astro blogs, personal sites, documentation hubs, and `Varen-Astrocore` websites) inside **Oru Studio** — and states the intentional architectural boundary between **Oru Studio** and dedicated website admin panels.

---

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
2. Checks for updates by hashing feed metadata only (fast, tiny XML check; never auto-downloads unless opted in).
3. When the user clicks **Receive / Update**, fetches full static article HTML for summary-only feeds, groups `/threads.xml` into a chronological stream when present, respects RTL/LTR language direction (`fa`, `ar`, `en`, ...), and compiles a clean offline-readable `.oru` edition.
4. Displays the subscription strictly as a **Read-Only RSS Reader** item with a direct link back to the live site.
