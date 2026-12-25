# BrickIDE Roadmap

## Status snapshot (post Phase 1)

Done and verified by `make check` (workspace tests + clippy, zero warnings):

- `brick-sdk` contracts, `brick.toml` manifest + tier/capability validation.
- `brick-core`: buffer engine (UTF-8-safe edits, undo/redo, dirty tracking),
  Event & Command Bus (wildcards, permission gating, re-entrancy guard),
  Slot Manager (priority ordering, per-brick wrappers, overrides), Brick Host.
- All three extension runtimes: Tier 1 UI-only adapter, Tier 2 `wasmi` adapter
  (fuel/memory limits, capability-gated host imports), Tier 3 JSON-RPC stdio sidecar adapter.
- Pure-core Tauri shell: zero bricks auto-loaded, Brick Manager UI (explicit load/unload,
  live slot override), theme brick swapping, HTMX↔IPC bridge, vendored HTMX/Alpine.
- Seven example bricks across all tiers incl. `@official/file-explorer`,
  `@official/todo-finder`, `@official/git-status-sidecar`, `@official/mini-terminal`,
  `@official/theme-nord`.

In flight: none — **spec 003 (File menu + workspace open/save) is complete**; specs 004–011
are queued below, one Spec-TDD-LocalAIReview loop each, in this order.

## Sequenced specs (each = one AGENTS.md workflow loop)

| Spec | Title | Phase | User-visible outcome |
| --- | --- | --- | --- |
| `003-file-menu-and-workspace-io` | Shell File menu + workspace open/save | 2A | File/Edit/View menu bar; explorer clicks open files; buffers persist to disk |
| `004-buffer-tabs-close` | Multi-buffer tabs, close, revert | 2A | Tab strip over the editor; open several files; close/revert buffers |
| `005-command-palette-keybindings` | Core command palette, quick file open, + keybindings | 2A | Ctrl+P palette listing bus commands & workspace files; Ctrl+S/O/B/` dispatch core commands |
| `006-streaming-sidecars-async-commands` | Sidecar notifications + async command completion | 2B | Sidecars can push events; long commands return progress/results without blocking the bus |
| `007-brick-contract-hardening` | Fragment sanitization, CSP, manifest versioning/themes | 2B | Brick HTML passes an allowlist; CSP drops unsafe-eval/inline; `brick.toml` carries `sdk` + `[theme]` contract |
| `008-editor-island-brick` | Official editor island brick (CodeMirror) | 2C | Real code editor in `MainEditor` as a swappable Tier 1 island brick |
| `009-workspace-lifecycle` | Workspace watcher + `core.set_workspace` | 2C | Open/change folder at runtime; `workspace:file_changed` refreshes explorer/git bricks |
| `010-search-and-replace` | Buffer + workspace search and replace | 2C | Ctrl+F buffer find/replace; find-in-files via the `@official/search` brick with click-through to matches |
| `011-polish-release-window` | Dirty-close guards, session/`settings.json` restore, `disabled_bricks` + `--safe-mode`, CI, polish, QA window | 2C | No silent data loss; workspace/buffers/settings/disabled-bricks restored on launch; `--safe-mode`/`--no-bricks` boots clean; green CI + release mechanics executed |

Rationale for the order: 003–005 complete the shell so the app feels like an editor
before anything else is built on top; 006 unblocks real terminal/LSP/AI bricks;
007 gates the community-brick story; 008–010 complete the essentials set (editor,
workspace lifecycle, search); 011 is the closing polish-and-QA window whose completion
is the v0.1.0 release itself.

## Housekeeping (resolved with the 003 ship)

- `.gitignore` now covers `**/target/`; no `target/` trees were actually tracked (the
  earlier concern came from filesystem listings, not the index).
- The three tracked `plugin.wasm` binaries (repo bricks + the `wasm-probe` test fixture)
  and their lock files stay intentionally tracked: the wasm/repo-brick tests read them,
  so fresh-clone `make check` depends on their presence. Replacement with in-test
  fixture rebuilds is queued as part of the Phase 3 CLI/template work.
- CI (GitHub Actions running `make check` plus `cargo build -p brick-ide`) remains the
  open item; tracked under Phase 3.

## Release gates for v0.1.0

v0.1.0 is the first "usable editor" release, not a community/ecosystem release
(that stays Phase 3–4 territory). It ships only when every gate below is green;
the workspace version already reads `0.1.0`, so the release act is tagging
`v0.1.0` + publishing artifacts, not a version bump.

**Scope gates**
1. Specs 003–011 complete: every `specs/0*/task.md` fully checked with no carry-overs
   (003 file menu/save, 004 tabs/close/revert, 005 palette/keybindings, 006 streaming +
   async commands, 007 sanitization/CSP/manifest contract/unsafe removal, 008 editor
   island brick, 009 workspace watcher/folder switching, 010 search and replace,
   011 polish + dirty-close guards + session restore + QA window).
2. Phase 2 deliverables per `phases/phase-2-essentials.md` all landed, incl. the
   essentials brick set loadable together without slot or bus conflicts.

**Quality gates**
3. `make check` green on a clean clone (fresh `target/`), zero clippy warnings.
4. CI runs on every commit and is green at the tag (housekeeping items above done).
5. Security posture per spec 007 verified: sanitized brick fragments, CSP without
   `unsafe-eval`, no unsafe context plumbing left in adapters (`grep -rn "unsafe impl"` in
   `crates/brick-core/src` returns nothing attributable to context plumbing).

**Usability gates**
6. Dogfood gate: one full working day editing BrickIDE inside BrickIDE (tabs, open/save,
   palette, explorer, search, watcher refresh) with failures logged as checkboxes inside
   the spec 011 task file (new numbered specs are only created when a fix outgrows
   polish scope).
7. Contributor gate: one person outside the author writes a Tier 1 brick from
   `docs/EXTENDING.md` alone; frictions recorded and either fixed or ticketed before tag.
8. Release artifact gate: Tauri bundling enabled (`bundle.active = true` in
   `tauri.conf.json`), installable binary produced for Linux, release notes drafted.

**Release mechanics**
9. `CHANGELOG.md` created with the v0.1.0 entry summarizing specs 001–011; ROADMAP
   status snapshot updated to "v0.1.0 shipped"; git tag `v0.1.0` cut from a green `main`.

Anything short of these lists stays pre-release (the repo is `0.1.0-dev` in spirit
until the tag exists). The v0.1.0 feature set is closed at specs 001–011: additions
beyond them (settings UI, LSP/AI bricks, CLI, registry) are Phase 2C+/3 by definition
and do not block the tag.

## Long-term open-source phases

- **Phase 3 — Contributor DX**: `brick` CLI crate (install/load/unload/slot/new over
  `brick-core`), cargo-generate brick template, SDK docs + capability reference,
  hot-reload of `ui/index.html` and rebuilt `plugin.wasm`, community onboarding.
- **Phase 4 — Community Registry & WASM Sandboxing**: Git-backed JSON brick/distro
  registry, `wasmtime` migration from `wasmi` (fuel-metered host imports bound to the
  same `brick-sdk` contracts), cross-platform `.wasm` distribution.
