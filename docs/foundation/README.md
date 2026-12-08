# Foundation Decisions (`Oru-Studio`)

This folder records **why** Oru Studio is designed the way it is—not merely what exists in code today.

## Index

| File | Topic | Key Decision |
| :--- | :--- | :--- |
| [001-zero-friction-standalone-desktop.md](001-zero-friction-standalone-desktop.md) | Product Shape | Standalone local desktop studio (`127.0.0.1` embedded UI + `~/OruBooks` managed workspace); zero Node/CLI prerequisite to start writing |
| [002-powered-by-oru-maker-core.md](002-powered-by-oru-maker-core.md) | Engine Separation | Delegate all `.oru` auditing, smart-ZIP packaging, `--single-html`, and `oru-feed.json` publishing to `oru-maker-core` |
| [003-local-media-in-oru-not-cloud-r2.md](003-local-media-in-oru-not-cloud-r2.md) | Media Storage | Store uploaded voice, images, videos, and attachments locally inside `public/media/` (packed into `.oru`); external embeds are strictly opt-in |
| [004-hackable-base-astro-template.md](004-hackable-base-astro-template.md) | Extensibility | Every book folder is a standard Astro project backed by a dual build engine (instant zero-Node renderer + full custom `astro build`) |
| [005-permissive-apache-2.0.md](005-permissive-apache-2.0.md) | Licensing | Permissive **Apache-2.0** license so communities and creators can fork custom book studios and sell/share books freely |
