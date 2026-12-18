# The Story Behind Oru Studio

## 1. Where the Need Actually Started: Voice Memos, Personal Wikis & Messenger Ergonomics

Many people use **Saved Messages** or private groups in messenger apps as a daily notebook because messengers get one crucial thing right: **zero-friction capture**. You open a topic, record a voice note, attach a photo, scroll back chronologically, and pin active projects to the top.

Yet messengers fail the moment you want a **real personal knowledge archive or shareable book**:
- Recording a voice note outside a messenger forces a painful ritual: open a separate voice recorder app, record, rename the file, move it into a folder, and lose all surrounding context—leaving you with nothing more than a flat folder of audio clips.
- Inside messengers, you are stuck with plain text (no rich callouts, quotes, tables, spoilers, quizzes, or wiki cross-links), messy exports when sharing context with AI assistants, and platform lock-in.

**Oru Studio fuses the effortless rhythm of a messenger with the structure of a personal wiki (like Zim Desktop Wiki) and the rich publishing vocabulary of Astro:**

- **Pinned & Recently-Edited Entries** sit in the sidebar like conversations/projects.
- **Direct Voice Recording + Captions:** Record a voice memo straight inside an entry, attach a caption, and save it automatically into `public/media/` (bundled offline inside `.oru`—no separate recorder app, no manual renaming, no Cloudflare R2 bucket).
- **Rich Publishing Blocks:** Compose with callouts, quote frames, tables, quizzes, spoilers, copyable code, and `[[wiki-link]]` cross-references between entries, plus one-click **"Copy for AI"** clean Markdown export.
- **Built-in Oru Viewer:** Preview your compiled `.oru` archive directly inside Studio (zero-extract `HTTP 206` streaming + desktop/mobile viewport toggle) without switching apps.
- **V2Ray-Style One-Click Subscription Sync (`rclone` / Synced Folder):** Define a subscription URL for your `.oru` notebook; clicking **Export & Publish** compiles `.oru`, updates `oru-feed.json`, and uploads only the compiled artifacts via `rclone` (or a local Syncthing/Nextcloud folder). Your raw sources stay private on desktop while every phone or tablet updates in one click inside **Oru Viewer**.
- **Mobile Capture over Local Network (LAN):** Keep Astro and heavy builds on desktop while pairing your phone over Wi-Fi/hotspot with a cryptographic pairing link to record voice memos and edit entries on the go.

## 2. Distilling Local-First Desktop Publishing Without Cloud Complexity

Oru Studio draws inspiration from local-first personal publishing studios: a single self-contained desktop executable managing an organized folder of projects on your own machine, paired with a clean visual composer and a hackable Astro base template.

Unlike cloud-hosted website builders that require configuring Cloudflare Workers, D1 databases, and R2 media buckets just to upload a photo or voice note, **Oru Studio replaces cloud infrastructure with the `.oru` archive itself**:

- **Your voice notes, images, and videos live right inside your book's local folder** (`public/media/`) and are bundled directly into the final `.oru` file—zero cloud accounts, zero egress bills, and 100% offline longevity.
- **External embeds remain your choice:** If you prefer keeping a book tiny by embedding a YouTube walkthrough or linking an external file host, Oru Studio lets you insert external embeds transparently with one click.

## 3. A Hackable Base Template for Every Kind of Book

Oru Studio ships a clean, thoughtful **Base Book Template** supporting:
- **Long-form Chapters** (for courses, guides, serialized novels, and structured reference manuals)
- **Short Notes / Threads** (for personal logs, daily insights, and quick archive entries)
- **Interactive Learning Blocks** (Quizzes with saved progress, Spoilers, Copyable Code, Wiki Hover Links, Dark/Light Themes, and Persian RTL + English LTR editions)

Because every book folder is also a standard Astro project, Oru Studio grows with its users: beginners never have to touch a line of code, while template designers and communities can fork `Oru-Studio`, customize the base template, and publish specialized book studios for education, literature, or personal archiving under the permissive **Apache-2.0** license.

## North-Star Vision (Permanent Product Direction)

> **Freedom, beauty, and visual identity of the independent web (Astro) + zero-friction, always-up-to-date, offline UX of messenger channels (Telegram) for the end reader.**

1. **Channel-style membership, not a manual feed reader:** Subscribing to a website or book behaves like joining a Telegram channel — automatic background updates, unread counters, and offline copies by default (with per-subscription manual/personalized sync controls).
2. **Two complementary views with smart defaults:**
   - **`📰 Feed` (default for website subscriptions):** RSS/Atom content becomes a native, consistent, fully offline stream inside Oru Studio. The full article text, images, audio, and video open **inside the app with no internet**, not as a 2-line summary linking out to a browser.
   - **`📖 Book (.oru)`:** For Level-2 Oru-compatible sites (`seyalcraft-fa`, `seyalcraft-en`, etc.) the reader opens the site as a true offline `.oru` book with 100% of its original design, typography, search, and components.
3. **Telegram-style Data & Storage control:** Text/structure/core is always synced lightweight; automatic download of photos, audio, video, and attachments (by type and max size), per-site cache quota, global cache quota, and auto-cleanup schedule (`3 days / 1 week / 1 month / 3 months / Forever`) are fully user-controlled.
4. **Reader interaction from inside the book/feed (comments & likes, never a CMS):** Oru Studio remains strictly a reader — never an admin panel for external sites — but readers can like/comment on supported Oru-compatible sites (with an offline outbox) and save private notes/quotes into their own notebook.
