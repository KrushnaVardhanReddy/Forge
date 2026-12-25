# BrickIDE Local Wiki
Welcome to the BrickIDE architecture & developer wiki.
## Core Architecture
- **Microkernel (`crates/brick-core`)**:
  - **Text Buffer Engine (`buffer.rs`)**: UTF-8 safe text editing, undo/redo, dirty tracking, and buffer lifecycle events (`buffer:opened|changed|saved|active_changed|closed`).
  - **Event & Command Bus (`bus.rs`)**: Pub/sub messaging (`"prefix:*"`, `"*"`), command dispatch, capability enforcement, and re-entrant depth guard. Core-owned commands include `core.open_file`, `core.save_file`, `core.list_buffers`, `core.close_buffer`, `core.revert_buffer`.
  - **UI Slot Manager (`slots.rs`)**: Priority-ordered slot mounting, active Brick switching, user slot overrides, and HTMX + Alpine.js `HtmlFragment` rendering.
  - **Brick Host (`host.rs`)**: Manifest validation, `on_load` / `on_unload` lifecycle with rollback, workspace-confined FS reads/writes, bounded workspace file listing.
  - **Runtimes (`loader.rs`, `wasm.rs`, `sidecar.rs`)**: Tier 1 UI-only adapter, Tier 2 `wasmi` sandbox (fuel + memory limits, capability-gated host imports), Tier 3 JSON-RPC 2.0 stdio sidecar adapter with lifecycle and restart handling.
- **SDK (`crates/brick-sdk`)**:
  - `BrickExtension` & `BrickContext` traits, `BrickManifest` (`brick.toml`), `Capability`, `UiSlot`, `BrickError`, and the WASM guest ABI helpers.
- **Shell (`src-tauri`)**: Pure-core startup (zero bricks auto-loaded), Brick Manager UI with explicit load/unload and live slot moves, theme swapping, HTMX↔Tauri IPC bridge (`/slots/*`, `/commands/*`, `/bricks*`, `/events`, `/buffers/active`, `/files/*`).
## Extension tiers
- **Tier 1 — UI-only**: HTML fragments (+ theme bricks and JS islands) mounted straight into slots.
- **Tier 2 — WASM**: Rust bricks compiled to `plugin.wasm`, sandboxed by `wasmi` with capability-gated host imports.
- **Tier 3 — Sidecar**: native processes speaking JSON-RPC 2.0 over stdio (trusted code; streaming notifications are specified in `specs/006`).
See [docs/EXTENDING.md](../docs/EXTENDING.md) for the full model.
## Documentation & Specs
- [README.md](../README.md) — Vision, philosophy, and onboarding
- [ROADMAP.md](../ROADMAP.md) — Status snapshot and the sequenced spec plan (003–011)
- [docs/EXTENDING.md](../docs/EXTENDING.md) — 3-tier extension model (UI-only, WASM, Sidecar)
- [AGENTS.md](../AGENTS.md) — Spec-TDD-LocalAIReview workflow
- Spec index (each folder holds `spec.md` + `task.md`):
  - [`001`](../specs/001-microkernel-core/spec.md) — Microkernel core & SDK
  - [`002`](../specs/002-three-tier-bricks/spec.md) — Three-tier brick runtime & example bricks
  - [`003`](../specs/003-file-menu-and-workspace-io/spec.md) — File menu + workspace open/save (in flight)
  - [`004`](../specs/004-buffer-tabs-close/spec.md) — Buffer tabs, close, revert
  - [`005`](../specs/005-command-palette-keybindings/spec.md) — Command palette + keybindings
  - [`006`](../specs/006-streaming-sidecars-async-commands/spec.md) — Sidecar notifications + async commands
  - [`007`](../specs/007-brick-contract-hardening/spec.md) — Sanitization, CSP, manifest versioning/themes
  - [`008`](../specs/008-editor-island-brick/spec.md) — CodeMirror editor island brick
  - [`009`](../specs/009-workspace-lifecycle/spec.md) — Workspace watcher + runtime folder switching
  - [`010`](../specs/010-search-and-replace/spec.md) — Search and replace (buffer + workspace)
  - [`011`](../specs/011-polish-release-window/spec.md) — v0.1.0 polish + release window
- Phase plans live in [`phases/`](../phases/) (Phase 1 complete; Phase 2 executes specs 003–011 and ends at the v0.1.0 tag).
