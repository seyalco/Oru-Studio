# 001 — Zero-Friction Standalone Desktop Studio (`127.0.0.1` + Managed Workspace)

- **Status:** Accepted
- **Date:** 2026-12-08

## Decision

Oru Studio ships as a standalone desktop executable (`oru-studio`) managing isolated book folders inside a local workspace (`~/OruBooks/` by default) with an embedded bilingual visual UI served on `127.0.0.1`.

## Why

- Non-technical educators, novelists, and personal archive keepers need a double-click entry point to write rich `.oru` books without installing Node.js, configuring Git, or memorizing CLI flags.
- Serving the Studio UI locally from a single self-contained Rust binary ensures identical behavior across Linux, macOS, and Windows with near-instant launch speed and zero cloud dependency.

## Rejected Alternatives

- **Requiring CLI-only workflows for all authors:** Excludes everyday writers and non-technical educators.
- **Hosted SaaS web studio:** Introduces accounts, hosting costs, censorship risk, and loss of offline ownership.

## Consequences

- Default bind address is strictly loopback (`127.0.0.1`); books live as plain inspectable folders inside the user's managed workspace.
