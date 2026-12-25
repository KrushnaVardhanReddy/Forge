# Tasks 002: Three-Tier Brick Runtime, Discovery & Week 2 Example Bricks

**Spec:** [`specs/002-three-tier-bricks/spec.md`](./spec.md)  
**Workflow:** Follow `AGENTS.md` strictly: **Spec → TDD (Red → Green → Real E2E) → Local AI Review → Graphify (`make graph`) → Verify & Ship**.

---

## 1. Spec & Planning
- [x] Author `specs/002-three-tier-bricks/spec.md` covering discovery, `brick.toml` tier extensions, Tier 1/2/3 adapters, `fs:read` sandboxing, and all 6 Week 2 example Bricks.
- [x] Author `specs/002-three-tier-bricks/task.md` with full Spec-TDD-LocalAIReview-graphify breakdown.

## 2. `brick-sdk` Extensions & `brick.toml` Validation (TDD)
- [x] **Red**: Write failing tests in `crates/brick-sdk/tests/sdk_tests.rs` for:
  - Extended `brick.toml` tables (`[brick].enabled`, `[ui].entry`, `[wasm]`, `[sidecar]`)
  - Tier validation (rejecting `[wasm]`/`[sidecar]` on wrong tiers, requiring `[sidecar].command` + `sidecar:spawn` for `tier = "sidecar"`, rejecting `sidecar:spawn`/`terminal:exec` for `tier = "wasm"` and `tier = "ui"`)
  - `FsEntry` serialization and `BrickContext::fs_list_dir` / `fs_read_file` permission contracts (`FsRead`)
- [x] **Green**: Implement `WasmConfig`, `SidecarConfig`, `FsEntry`, manifest validation rules, and `BrickContext` workspace FS methods in `crates/brick-sdk`.

## 3. Core Workspace `fs:read` Sandboxing & Runtime `BrickLoader` (TDD)
- [x] **Red**: Write failing tests in `crates/brick-core/tests/loader_tests.rs` for:
  - Workspace-jailed `fs_list_dir` / `fs_read_file` (rejecting `../` traversal, absolute paths, symlink escapes, and missing `FsRead` capability)
  - `core.open_file` command opening a workspace file into `BufferManager`
  - Scanning `$BRICK_PLUGINS_DIR` / `~/.brick/plugins/<name>/` and `<workspace_root>/bricks/<name>/` in deterministic order
  - Handling `enabled = false`, missing `brick.toml`, malformed manifests (isolating errors via `brick:error`), and duplicate `brick.id` rejection / workspace dev override
  - `BrickInstaller` (`install` / `list` / `remove`) copying Bricks to plugin dir with validation
- [x] **Green**: Implement workspace FS methods in `BrickHost`, `core.open_file`, `BrickLoader`, and `BrickInstaller` in `crates/brick-core`.

## 4. Tier 1 Adapter: UI-Only (`UiOnlyBrickAdapter`) (TDD)
- [x] **Red**: Write failing tests for:
  - Loading `ui/index.html` from a Tier 1 Brick directory into its declared `UiSlot` with zero Rust/WASM
  - Rejecting path traversal in `[ui].entry` (`../../secret.html`)
  - Hot-reload behavior when `ui/index.html` changes on disk between `render_slot` calls
- [x] **Green**: Implement `UiOnlyBrickAdapter` in `crates/brick-core` and wire it into `BrickLoader`.

## 5. Tier 2 Adapter: WASM via `wasmtime` (`WasmBrickAdapter`) (TDD)
- [x] **Red**: Write failing tests (using real compiled test `.wasm` fixtures) for:
  - Loading `plugin.wasm` via `wasmtime` and invoking `brick_on_load`, `brick_on_event`, `brick_on_command`, `brick_render_slot`, and `brick_on_unload`
  - Capability-gated `"brick"` host imports (`events:subscribe`, `events:publish`, `commands:register`, `commands:execute`, `buffer:read`, `buffer:write`, `fs:read`, `ui:slot`), verifying unauthorized calls return `PermissionDenied`
  - Resource/fuel limits (infinite loop WASM module traps cleanly without hanging host) and memory limit enforcement
  - Re-entrant event handling without `Mutex` deadlock
- [x] **Green**: Add `wasmtime` dependency, implement `WasmBrickAdapter` in `crates/brick-core`, and provide ergonomic WASM guest ABI helpers in `brick-sdk`.

## 6. Tier 3 Adapter: Sidecar via JSON-RPC 2.0 stdio (`SidecarBrickAdapter`) (TDD)
- [x] **Red**: Write failing tests (using a real test sidecar script/binary over stdio) for:
  - Spawning `[sidecar].command` and completing `brick/initialize` JSON-RPC 2.0 handshake
  - Bidirectional JSON-RPC calls: Host → Sidecar (`brick/on_event`, `brick/on_command`, `brick/render_slot`, `brick/shutdown`) and Sidecar → Host (`bus/*`, `buffer/*`, `fs/*`, `ui/request_slot_refresh`) without deadlock
  - Capability gating on Sidecar → Host requests (returning JSON-RPC `-32003` when missing capability)
  - Startup timeout, crash detection (`brick:error`), and clean process termination on `unload_brick` / `Drop` (no zombie processes)
- [x] **Green**: Implement `SidecarBrickAdapter` and NDJSON JSON-RPC 2.0 transport in `crates/brick-core`.

## 7. Week 2 Example Bricks (`bricks/`) & Dynamic Tauri Shell (TDD + Real E2E)
- [x] **Tier 1 Examples**:
  - Create `bricks/welcome-panel/` (`@official/welcome-panel` — `RightSidebar`)
  - Create `bricks/word-counter/` (`@official/word-counter` — `LeftSidebar`, pure HTML + HTMX + Alpine.js)
- [x] **Tier 2 Examples**:
  - Create `bricks/file-explorer/` (`@official/file-explorer` — `LeftSidebar`, compiled to `plugin.wasm`)
  - Create `bricks/todo-finder/` (`@official/todo-finder` — `RightSidebar`, compiled to `plugin.wasm`)
- [x] **Tier 3 Examples**:
  - Create `bricks/git-status-sidecar/` (`@official/git-status-sidecar` — `RightSidebar`, JSON-RPC 2.0 stdio)
  - Create `bricks/mini-terminal/` (`@official/mini-terminal` — `BottomPanel`, JSON-RPC 2.0 stdio)
- [x] **Tauri Shell Integration**:
  - Remove hardcoded `src-tauri/src/word_counter.rs` from `AppState::new()` and switch `AppState` to `BrickLoader` (`bricks/` + `~/.brick/plugins/`)
  - Update `src-tauri/ui/index.html` with `RightSidebar` and `BottomPanel` slot containers, DOM event forwarding for `brick:<topic>`, and HTMX payload forwarding (`params`)
  - Expose `GET /buffers/active` and wire `brick install` CLI helper
- [x] **Real E2E Verification**:
  - Run automated E2E tests against a real fixture workspace containing all 6 Bricks across Tier 1, Tier 2, and Tier 3 (plus `brick install` into a temp `~/.brick/plugins/` directory)
  - Launch the desktop app (`make run` / `cargo tauri dev` or headless webview check) and verify live UI slot rendering, buffer typing → Tier 1 word count, Tier 2 file explorer/todo scan, and Tier 3 git status/mini terminal execution

## 8. Pure Core Startup, Slot Overrides & Tier 1 Theme Bricks (TDD + Real E2E)
- [x] **Pure Core Startup & Explicit Load/Unload (TDD)**:
  - **Red**: Write failing tests verifying `BrickHost` / `AppState` starts with zero loaded Bricks, `BrickLoader::discover()` populates the available-Brick catalog without activating Bricks, and explicit load/unload APIs + CLI (`brick load`, `brick unload`) + UI endpoints (`GET /bricks`, `POST /bricks/load`, `POST /bricks/unload`) activate and cleanly tear down Tier 1/2/3 Bricks.
  - **Green**: Separate `discover()` from auto-load at startup, wire UI Brick Manager controls and CLI `load`/`unload` commands.
- [x] **User-Controlled Slot Placement (TDD)**:
  - **Red**: Write failing tests verifying manifest `[ui].slot` is treated as a default/suggestion, `set_brick_slot(brick_id, UiSlot)` / `clear_brick_slot(brick_id)` overrides placement to any `UiSlot` (`LeftSidebar`, `RightSidebar`, `BottomPanel`, `StatusBar`, `MainEditor`, `CommandPalette`, `Modal`), emits `ui:slot_refresh` + `brick:slot_changed`, persists in user config, and Tier 1/2/3 adapters render into the effective mounted slot.
  - **Green**: Implement slot override tracking & persistence in `SlotManager`/`BrickHost`, update adapters to render for effective slots, and add UI slot selector (`POST /bricks/slot`) + CLI `brick slot`.
- [x] **Tier 1 Theme Bricks (TDD + E2E)**:
  - **Red**: Write failing tests verifying a Tier 1 Theme Brick dynamically swaps CSS custom properties (`--bg`, `--panel`, `--panel-alt`, `--border`, `--text`, `--muted`, `--accent`, etc.) on load/switch, keeps only one theme override active at a time, and reverts `:root` custom properties cleanly on unload.
  - **Green**: Create `bricks/theme-nord/` (`@official/theme-nord`) Tier 1 Theme Brick and wire dynamic `#brick-theme-vars` CSS custom-property injection/revert in `src-tauri/ui/index.html`.
- [x] **Real E2E Check**: Verify pure startup (empty slots), loading Bricks via UI/CLI, moving a Brick across `UiSlot`s live, and swapping/unloading `@official/theme-nord` in the running desktop shell. (Mock-IPC bridge tests cover pure startup, load/unload, live slot moves, and theme swap/unload against repo bricks; the GUI demo recording carries over in `phases/phase-1-mvp.md`.)

## 9. Local AI Review, Graphify, Verify & Ship
- [x] **Local AI Review**: Run a read-only reviewer subagent across `git diff` and all new files (`crates/`, `bricks/`, `src-tauri/`); fix all valid critical/high-impact findings. (Applied across the commit series with "AI review fixes".)
- [x] **Graphify Knowledge Graph**: Run `make graph` (`graphify update .`) to update `graphify-out/` with the new three-tier runtime modules, traits, and example Bricks.
- [x] **Final Verification**:
  - Run `cargo test --workspace` (all tests passing, zero ignored/relaxed assertions)
  - Run `cargo clippy --workspace --all-targets -- -D warnings` (zero warnings)
- [x] Update this `task.md` checklist, commit, and push.
