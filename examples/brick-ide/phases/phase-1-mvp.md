# Phase 1 — Microkernel & SDK Proof-of-Concept (2-Week MVP)
**Goal:** Validate the BrickIDE microkernel architecture (`brick-core` + `brick-sdk`) with a fast, working vertical slice before building out full IDE features.
**Status: COMPLETE** — all deliverables below are done and covered by workspace tests
(`make check` green, clippy clean). Spec references: `specs/001-microkernel-core`,
`specs/002-three-tier-bricks`.

## What shipped

- **Tauri shell, zero Node pipeline**: minimal native shell with vendored HTMX +
  Alpine.js, HTMX↔Tauri IPC bridge for `/slots/*`, `/commands/*`, `/bricks*`,
  `/events`, `/buffers/active`.
- **Pure core startup**: boots with zero bricks loaded; bricks are discovered as a
  catalog and explicitly loaded/unloaded from the Brick Manager UI or IPC.
- **Text Buffer Engine**: UTF-8-boundary-safe edits, revision-based undo/redo,
  dirty tracking, buffer lifecycle events on the bus.
- **Event & Command Bus**: wildcard subscriptions, capability-gated command
  registration/dispatch, re-entrancy depth guard, cleanup on brick unload.
- **All UI slots live** (`LeftSidebar`, `RightSidebar`, `BottomPanel`, `StatusBar`,
  `MainEditor`, `CommandPalette`, `Modal`) with user-controlled slot placement
  (manifest default + persisted override + live move).
- **All three extension tiers proven**:
  - Tier 1 UI-only: `@official/welcome-panel`, `@official/word-counter`,
    plus theme bricks (`@official/theme-nord` CSS custom-property swapping).
  - Tier 2 WASM (`wasmi`, fuel + memory limits): `@official/file-explorer`,
    `@official/todo-finder`.
  - Tier 3 sidecar (JSON-RPC 2.0 stdio): `@official/git-status-sidecar`,
    `@official/mini-terminal`.
- **E2E verification**: mock-IPC bridge tests load real repo bricks (all tiers),
  move slots, dispatch explorer → `core.open_file`, swap themes, and unload cleanly;
  loader tests exercise discovery + `BrickInstaller` against temp plugin dirs.

## Key Deliverables
- [x] `brick-core` (Text Buffer Engine, UI Slot Manager, Event & Command Bus, BrickHost)
- [x] `brick-sdk` trait contracts and `brick.toml` manifest/permission validation
- [x] `src-tauri` minimal desktop shell + HTMX/Alpine.js vertical slice
- [x] Minimal example Bricks across Tiers 1, 2, and 3 (+ theme brick)

Carry-over (tracked in ROADMAP, not Phase 1 blockers): record the 30-second demo video;
housekeeping items (untracked artifacts, CI) listed under ROADMAP "Housekeeping".

Reference specifications: [`specs/001-microkernel-core/spec.md`](../specs/001-microkernel-core/spec.md),
[`specs/002-three-tier-bricks/spec.md`](../specs/002-three-tier-bricks/spec.md).
