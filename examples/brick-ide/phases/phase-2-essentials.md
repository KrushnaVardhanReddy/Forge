# Phase 2 — Shell Completeness & `@official/essentials`
**Goal:** Make the pure core usable as a daily editor, then ship the standard suite of
core IDE features as completely optional, removable, and swappable Bricks built
exclusively against the public `brick-sdk`.

Phase 2 is executed as sequenced Spec-TDD loops (`003`–`011`, see ROADMAP), grouped
into three sub-phases.

## Phase 2A — Shell completeness (`003`, `004`, `005`)

- **003 File menu + workspace open/save**: File/Edit/View menu bar; `/files/*`
  HTMX modal flows; `core.save_file` writing buffers to disk (workspace-confined,
  capped); `buffer:active_changed` so explorer clicks visibly swap the editor content.
- **004 Multi-buffer tabs**: buffer list/close/set-active IPC, tab strip chrome,
  revert-to-disk, per-buffer dirty indicators.
- **005 Command palette + keybindings**: core-rendered palette listing every command
  registered on the bus (core + bricks) plus quick file open (fuzzy workspace file
  paths), fuzzy filter, dispatch on Enter; core keybindings (Ctrl+S save, Ctrl+O open,
  Ctrl+P quick open / palette, Ctrl+B toggle left sidebar, Ctrl+` toggle bottom panel)
  dispatching bus commands.

## Phase 2B — Streaming & trust hardening (`006`, `007`)

- **006 Sidecar notifications + async commands**: sidecar → host JSON-RPC
  notifications mapped to bus publishes under the brick ID (unblocks streaming
  terminal output, LSP diagnostics); correlation-ID async command completion
  (`command:progress` / `command:completed`) so long-running brick commands never
  block the synchronous bus.
- **007 Brick contract hardening**: fragment sanitization allowlist for brick HTML
  (HTMX/Alpine attributes + safe tags) before webview swap; CSP tightened
  (drop `unsafe-eval`/`unsafe-inline`, nonce inline scripts); `brick.toml` gains
  `sdk = "^0.1"` compatibility + WASM ABI version (load refusal on mismatch) and a
  declared `[theme]` table replacing the current HTML-content theme sniffing.
  Replaces the unsafe `ScopedCtxPtr` context plumbing in the WASM/sidecar adapters
  with `Arc<dyn BrickContext>` frames.

## Phase 2C — Essentials bricks (`008`–`011`)

- **008 Editor island brick**: official Tier 1 brick rendering a vendored CodeMirror
  ES module island into `MainEditor`, bound to buffers exclusively through bus
  commands and `buffer:*` events; the shell textarea remains the zero-dependency
  fallback.
- **009 Workspace lifecycle**: runtime folder open/change (`core.set_workspace`,
  `workspace:root_changed`) and a `notify`-based watcher publishing
  `workspace:file_changed` so explorer/git bricks refresh without polling.
- **010 Search and replace**: bounded core commands (`core.search_workspace`,
  `core.buffer_replace_all`, `core.reveal_buffer`) plus the `@official/search` Tier 1
  brick rendering find-in-files results in the Modal slot with click-through reveal;
  buffer-local find/replace ships inside the editor island via the same core command.
- **011 Polish + release window**: dirty-close confirm guards (tab/menu/quit paths),
  session continuity (workspace + open buffers + `disabled_bricks` + minimal
  `settings.json` for theme/tab size/font size restored on launch, plus `--safe-mode` /
  `--no-bricks` clean startup to temporarily stop bricks without uninstalling), status
  bar cursor / file / language segments, menu and Escape/overlay polish, dogfood-driven
  QA with test-first bug fixes, minimal GitHub Actions CI (`make check` + `cargo build
  -p brick-ide` on PRs/`main`), and the release mechanics (bundling on, `CHANGELOG.md`,
  tag `v0.1.0`). Completing 011 completes Phase 2 and triggers the release gates in
  ROADMAP.
- **Essentials pack**: promote `@official/file-explorer`, editor island, search,
  terminal (streaming sidecar over PTY), git status, and starter AI chat into the
  installable `@official/essentials` pack consumed by the Phase 3 `brick` CLI
  (pack wiring is Phase 3; only the bricks above are v0.1.0 scope — terminal/LSP/AI
  bricks beyond the mini-terminal demo are explicitly post-release).

## Key Goals & Constraints
- **One-Command Onboarding**: `brick install @official/essentials` (Phase 3 CLI) installs
  the starter pack into `~/.brick/plugins/`.
- **Total Swap Freedom**: any official brick removable/replaceable with zero leftover
  core special-casing; the editor surface itself is a brick.
- **Strict Decoupling**: essentials bricks communicate only via the Event & Command Bus
  and declare explicit capabilities in `brick.toml`.
