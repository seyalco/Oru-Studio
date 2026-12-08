# 004 — Hackable Base Astro Template & Dual Build Engine

- **Status:** Accepted
- **Date:** 2026-12-08

## Decision

Every book created in Oru Studio is scaffolded as a clean, standard **Astro project** backed by a hackable base template, paired with a dual build engine:
1. **Instant Zero-Node Base Renderer** for immediate preview & `.oru` export with zero Node.js installed.
2. **Full Custom Astro Build** via `oru-maker-core` whenever a creator customizes the Astro source or forks the base template.

## Why

- Gives non-technical users an effortless, sub-second writing-to-`.oru` experience on day one while guaranteeing zero vendor lock-in: any developer or community can fork `Oru-Studio` or edit a book's Astro template to craft bespoke interactive designs.

## Consequences

- All interactive authoring syntax supported by the visual composer (`Quiz`, `Spoiler`, `CodeBlock`, `WikiLink`, local audio/video/images, external embeds) renders cleanly in the instant renderer and stays idiomatic Markdown/MDX inside `src/content/`.
