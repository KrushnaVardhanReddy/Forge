# Spec 002: Three-Tier Brick Runtime, Discovery & Week 2 Example Bricks

- **Status:** Draft
- **Phase:** Week 2 — 3-Tier Extension Model Validation
- **Depends On:** [`specs/001-microkernel-core/spec.md`](../001-microkernel-core/spec.md)
- **Related Docs:** [`AGENTS.md`](../../AGENTS.md), [`ROADMAP.md`](../../ROADMAP.md), [`docs/EXTENDING.md`](../../docs/EXTENDING.md)

---

## 1. Purpose & Architectural Boundaries

Spec 001 established `brick-core` (Text Buffer Engine, UI Slot Manager, Event & Command Bus) and `brick-sdk` (`BrickExtension`, `BrickContext`, `BrickManifest`, `Capability`). Spec 002 turns those contracts into a **runtime-discoverable, three-tier plugin platform** where BrickIDE boots as a pure microkernel (zero Bricks auto-loaded by default), Bricks are discovered from disk and explicitly loaded/unloaded via UI or CLI, users control final `UiSlot` placement, Tier 1 Theme Bricks dynamically swap CSS custom properties, and all three tiers are proven end-to-end with Week 2 example Bricks.

### Non-Negotiable Constraints
- **Microkernel Purity**: `brick-core` MUST remain strictly generic. Tier adapters (`UiOnlyBrickAdapter`, `WasmBrickAdapter`, `SidecarBrickAdapter`) and `BrickLoader` execute generic Brick manifests without embedding any feature-specific logic (no hardcoded file explorer, git, terminal, todo, or word-counter code in `brick-core` or `src-tauri`).
- **Zero-Build UI**: All three tiers render **HTMX + Alpine.js** `HtmlFragment`s into `UiSlot`s without Node.js, Webpack, or Vite.
- **Decoupled Communication**: All Brick-to-core and Brick-to-Brick interaction flows exclusively through `BrickContext`, `EventCommandBus`, and `SlotManager`.
- **Capability Enforcement**: Every Tier 1, Tier 2, and Tier 3 capability check is enforced at the `brick-core` boundary according to `brick.toml`.

---

## 2. Runtime Brick Discovery, Pure Core Startup & Loading (`brick_core::loader`)

### 2.1 Discovery Search Paths, Pure Core Startup & Explicit Load/Unload
`BrickLoader` separates **discovery** (building a catalog of available Bricks) from **loading** (instantiating and activating a Brick into `BrickHost`):

- **Pure Core Startup**: By default, `brick-core` / `src-tauri` starts as a pure microkernel with **zero Bricks loaded** (only the Text Buffer Engine, `SlotManager`, and `EventCommandBus` are active). On startup (and on explicit rescan), `BrickLoader::discover()` scans configured plugin roots to populate an available-Brick catalog (`DiscoveredBrick` metadata + validation status) without automatically loading or spawning any Bricks.
- **Explicit UI & CLI Load/Unload**: Users explicitly load and unload Bricks on demand:
  - **UI**: The Brick Manager panel in `src-tauri` lists discovered vs. loaded Bricks with Load / Unload actions (`GET /bricks`, `POST /bricks/load`, `POST /bricks/unload`).
  - **CLI**: `brick load <brick_id|dir_name>` and `brick unload <brick_id>` (plus `brick list` showing discovered, loaded, and mounted-slot state).
  - *(Optional opt-in persistence)*: User configuration (`~/.brick/config.toml`) or explicit CLI flags (e.g. `--load-bricks`) may opt into restoring previously enabled Bricks on launch, while a clean core startup always begins empty.

`BrickLoader::discover()` scans configured plugin roots in deterministic order:
1. **Workspace-local dev/test Bricks**: `<workspace_root>/bricks/<name>/` (when a workspace root is configured)
2. **User-installed Bricks**:
   - `$BRICK_PLUGINS_DIR/<name>/` if `BRICK_PLUGINS_DIR` is set and non-empty
   - Otherwise `$HOME/.brick/plugins/<name>/`

Rules:
- Only immediate child directories containing a `brick.toml` file are treated as Brick packages; regular files or directories without `brick.toml` are skipped without error.
- Entries within each root are sorted lexicographically by directory name so discovery/load order is deterministic across platforms.
- If `[brick].enabled = false` in `brick.toml`, the Brick is marked disabled in the catalog and skipped during load unless explicitly enabled by user override.
- If two discovered directories declare the same `brick.id`:
  - By default, the second occurrence fails with `BrickError::AlreadyExists` (and emits `brick:error`) while keeping the first Brick intact.
  - When `DiscoveryConfig::allow_workspace_override` is enabled (dev mode), `<workspace_root>/bricks/<name>/` takes precedence over `~/.brick/plugins/<name>/` before loading.
- A failure to parse, validate, or load one Brick emits `brick:error` (`{ brick_id, path, error }`) and is recorded in `LoadReport` / discovery status without aborting remaining Bricks.

### 2.2 Extended `brick.toml` Schema & Validation
Extends `brick_sdk::BrickManifest` backward-compatibly:

```toml
[brick]
id = "@official/file-explorer"
name = "File Explorer"       # Optional display name
version = "0.1.0"
tier = "wasm"                # "ui" | "wasm" | "sidecar"
enabled = true               # Optional, defaults to true

[ui]                         # Optional (omit for headless Bricks)
slot = "LeftSidebar"         # Default/suggested UiSlot enum variant (user-overridable)
title = "Explorer"           # Optional display title
priority = 20                # Optional i32 sort order (default 0)
entry = "ui/index.html"      # Optional for tier="ui" (default "ui/index.html")

[permissions]
capabilities = ["fs:read", "events:subscribe", "commands:register", "ui:slot"]

[wasm]                       # Optional for tier="wasm", rejected for other tiers
entry = "plugin.wasm"        # Default "plugin.wasm"
memory_limit_bytes = 16777216 # Optional (default 16 MiB)
fuel_limit = 5000000         # Optional per-call instruction fuel (default 5_000_000)

[sidecar]                    # Required for tier="sidecar", rejected for other tiers
command = "./bin/server"     # Relative to brick dir or PATH executable
args = []                    # Optional CLI arguments
env = {}                     # Optional extra env vars
startup_timeout_ms = 5000    # Optional initialize handshake timeout (default 5000)
restart_policy = "never"     # "never" | "on_failure" (default "never")
```

#### Tier & Path Validation Rules
- **Path Confinement**: Relative entry paths (`[ui].entry`, `[wasm].entry`, and relative `[sidecar].command` containing path separators) MUST resolve canonically inside the Brick package directory (`brick_dir`). Any `..` traversal or symlink escape outside `brick_dir` returns `BrickError::InvalidManifest`.
- **Tier 1 (`tier = "ui"`)**:
  - MUST NOT include `[wasm]` or `[sidecar]` tables.
  - MUST NOT request `sidecar:spawn` or `terminal:exec`.
  - Requires `[ui]` (a Tier 1 UI-only Brick must declare a `UiSlot`) and the resolved entry file (`ui/index.html`) must exist.
- **Tier 2 (`tier = "wasm"`)**:
  - MUST NOT include `[sidecar]` table.
  - MUST NOT request `sidecar:spawn` or `terminal:exec` (WASM plugins cannot spawn native OS processes or PTYs).
  - Resolved WASM binary (`plugin.wasm` or `[wasm].entry`) must exist.
- **Tier 3 (`tier = "sidecar"`)**:
  - MUST NOT include `[wasm]` table.
  - MUST include `[sidecar]` with a non-empty `command`.
  - MUST declare `sidecar:spawn` in `[permissions].capabilities` (otherwise rejected with `BrickError::PermissionDenied` or `BrickError::InvalidManifest`—specifically `InvalidManifest` when manifest omits `sidecar:spawn` for `tier = "sidecar"`).

### 2.3 Workspace Filesystem Capability (`fs:read`) in `brick-sdk` & `brick-core`
To support Tier 2 and Tier 3 Bricks safely without duplicating path-jail logic:
- Add `FsEntry` type to `brick-sdk`:
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct FsEntry {
      pub name: String,
      pub path: String, // workspace-relative POSIX path, e.g. "src/main.rs"
      pub is_dir: bool,
      pub size_bytes: u64,
  }
  ```
- Extend `BrickContext` in `brick-sdk` with:
  - `workspace_root(&self) -> Option<PathBuf>`
  - `fs_list_dir(&self, rel_path: &str) -> Result<Vec<FsEntry>, BrickError>` *(requires `fs:read`)*
  - `fs_read_file(&self, rel_path: &str) -> Result<String, BrickError>` *(requires `fs:read`)*
- Core enforcement (`BrickHost`):
  1. Checks `require_capability(Capability::FsRead)`.
  2. Requires a configured `workspace_root` (returns `BrickError::NotFound("workspace root not configured")` if unset).
  3. Resolves `workspace_root.join(rel_path)`, rejects absolute paths or `..` escaping `workspace_root` after `canonicalize()`, returning `BrickError::InvalidInput`.
  4. Caps `fs_read_file` at a safe maximum size (e.g. `1 MiB`) and rejects non-UTF-8 binary files with `BrickError::InvalidInput`.
- Add a core command `"core.open_file"` (`{ "path": "<workspace-relative-path>" }`) handled by `BrickHost` / `BufferManager` (requires `commands:execute` + `fs:read` on the caller or opened via host) so Bricks like `@official/file-explorer` and `@official/todo-finder` can open a clicked file into the editor buffer via the Event & Command Bus without touching `BufferManager` directly.

### 2.4 `brick install` / CLI Package & Lifecycle Management
Provide a lightweight `BrickInstaller` helper (and `brick-cli` / `cargo run` binary subcommands `brick install <source_dir> [--name <dir_name>]`, `brick list`, `brick remove <name>`, `brick load <id|name>`, `brick unload <id>`, `brick slot <id> <slot>`):
- Validates `brick.toml` before installing.
- Copies the Brick package directory (`brick.toml`, `ui/`, `plugin.wasm`, sidecar binary/scripts) into `~/.brick/plugins/<name>/` (or `$BRICK_PLUGINS_DIR/<name>/`), preserving executable permissions on Unix for Tier 3 sidecar binaries.
- Supports inspecting discovered vs. loaded Bricks, explicitly loading/unloading Bricks, and setting user slot placement overrides from the CLI.

### 2.5 User-Controlled Slot Placement & Config Overrides
`[ui].slot` in `brick.toml` is strictly a **default/suggestion**, not a fixed lock. Users retain full control over where any Brick renders:
- **Any `UiSlot` Target**: A user can override a Brick's mounted slot to any `UiSlot` variant (`LeftSidebar`, `RightSidebar`, `BottomPanel`, `StatusBar`, `MainEditor`, `CommandPalette`, `Modal`) or reset it back to the manifest default.
- **Core API (`SlotManager` / `BrickHost`)**:
  - `set_brick_slot(brick_id, slot: UiSlot)` and `clear_brick_slot(brick_id)` store and resolve `effective_slot = user_overrides.get(brick_id).copied().unwrap_or(manifest.ui.slot)`.
  - Changing a loaded Brick's slot immediately unmounts it from the previous `UiSlot`, mounts it in the new `UiSlot`, emits `ui:slot_refresh` for both slots, and publishes `brick:slot_changed` (`{ brick_id, previous_slot, new_slot }`).
- **Adapter Compatibility**: All three tier adapters (`UiOnlyBrickAdapter`, `WasmBrickAdapter`, `SidecarBrickAdapter`) MUST respect host-assigned effective slots—when `SlotManager` calls `render_slot(effective_slot, ctx)` for a Brick mounted in an overridden slot, the adapter renders for that mounted slot rather than rejecting because `slot != manifest.ui.slot`.
- **Persistence & Controls**: User slot overrides (along with active theme selection) persist in user config (`$BRICK_CONFIG_DIR/config.toml` or `~/.brick/config.toml`) and are editable via the UI Brick Manager / slot dropdown (`POST /bricks/slot`) and CLI (`brick slot <brick_id> <slot>`).

---

## 3. Tier 1: UI-Only Bricks (`UiOnlyBrickAdapter`)

### 3.1 Loading & Rendering
- `UiOnlyBrickAdapter` reads `<brick_dir>/<ui.entry>` (default `ui/index.html`) as UTF-8.
- Implements `brick_sdk::BrickExtension`:
  - `id()` returns `manifest.brick.id`.
  - `on_load(ctx)`: validates `ui/index.html` exists and is readable; if `[ui].events` or optional subscriptions are declared, registers no Rust callbacks (or subscribes to `buffer:*` / `workspace:*` if configured to trigger `ui:slot_refresh`).
  - `render_slot(slot, _ctx)`: when `slot` matches the Brick's effective mounted slot (manifest `[ui].slot` by default, or the user-overridden `UiSlot` tracked by `SlotManager`), re-reads `ui/index.html` (supporting instant hot-reload on edit without restarting BrickIDE) and returns `Ok(Some(HtmlFragment::new(html)))`; otherwise `Ok(None)`.

### 3.2 Zero-Rust Interactivity (HTMX + Alpine.js + Core Bridge)
Tier 1 Bricks have zero Rust/WASM code and interact with the IDE through:
1. **HTMX Requests** routed via `htmx_request(method, path, params)` in `src-tauri`:
   - `GET /slots/<slot-slug>` — re-renders all mounted Bricks in `<slot-slug>`
   - `GET /buffers/active` — returns JSON snapshot (plus word/line/char metadata) of the active buffer for Alpine.js/HTMX consumers
   - `GET /events` — returns recent Event Bus feed HTML
   - `POST /commands/<command_name>` — dispatches a command onto `EventCommandBus` with optional form/JSON payload (`hx-vals`) and returns the refreshed HTML fragment for the requesting slot (or `HX-Trigger` / target swap)
2. **DOM CustomEvents from `brick-core`**:
   - Tauri emits `"brick:event"` (carrying `{ topic, source, payload, sequence }`) and `"ui:slot_refresh"` (`{ slot, brick_id }`) to the webview.
   - `src-tauri/ui/index.html` dispatches DOM events (`brick:slot-refresh`, `brick:event`, and topic-specific events like `brick:buffer-changed`, `brick:buffer-saved`) on `document.body` so Tier 1 Alpine.js components (`x-on:brick:buffer-changed.window="..."`) and HTMX (`hx-trigger="brick:buffer-changed from:body"`) react in real time with zero Rust code.

### 3.3 Tier 1 Theme Bricks (Dynamic CSS Custom Properties)
Tier 1 (`tier = "ui"`) supports **Theme Bricks** that dynamically re-skin the entire BrickIDE shell and all mounted Brick panels with zero build steps:
- **CSS Custom Property Contract**: `src-tauri/ui/index.html` defines baseline `:root` CSS custom properties (`--bg`, `--panel`, `--panel-alt`, `--border`, `--text`, `--muted`, `--accent`, `--accent-soft`, `--ok`, `--warn`). All core chrome and Brick UI fragments style against these variables rather than hardcoded hex colors.
- **Theme Brick Structure**: A Tier 1 Theme Brick declares `tier = "ui"`, `capabilities = ["ui:slot"]` (typically defaulting `[ui].slot = "StatusBar"` or `"CommandPalette"` for an optional badge/switcher), and provides CSS custom property overrides in `ui/index.html` (e.g. a `<style id="brick-theme-vars">` `:root { ... }` block and/or `data-brick-theme` token metadata).
- **Dynamic Swap & Revert**:
  - Loading a Theme Brick applies its `:root` CSS custom properties immediately in the webview (via mounted slot fragment / dedicated `#brick-theme-host` target and `brick:theme-changed` DOM event), updating `--bg`, `--panel`, `--text`, `--accent`, etc. live without reloading the page.
  - Loading or activating a different Theme Brick replaces the prior theme override (only one Theme Brick override is active at a time).
  - Unloading the active Theme Brick removes `#brick-theme-vars` / theme override styles so `:root` reverts cleanly to the core default palette.

---

## 4. Tier 2: WASM Bricks (`WasmBrickAdapter` via `wasmtime`)

### 4.1 Runtime Architecture
- `WasmBrickAdapter` loads `<brick_dir>/<wasm.entry>` (default `plugin.wasm`) using `wasmtime::Engine`, `Module`, and `Linker`.
- Each WASM Brick instance owns an isolated `wasmtime::Store<WasmStoreState>` with:
  - `ResourceLimiter` enforcing `[wasm].memory_limit_bytes` (default `16 MiB`).
  - Fuel metering (`Config::consume_fuel(true)`), replenished before each lifecycle/event/command/render call using `[wasm].fuel_limit` (default `5_000_000`), preventing infinite loops from hanging `brick-core`.
  - Synchronization via `Mutex<WasmInstanceState>` so `WasmBrickAdapter: Send + Sync` integrates cleanly with `BrickExtension`.

### 4.2 WASM Guest ABI (Linear Memory + JSON Framing)
A minimal, language-agnostic C-ABI avoids heavy codegen dependencies and works directly with `wasm32-unknown-unknown` Rust crates (`#[no_mangle] extern "C"` helpers provided by `brick-sdk`'s optional `wasm` module):

- **Packed Pointer/Length Return (`i64`)**: `((ptr as u64) << 32) | (len as u64)` pointing to UTF-8 JSON inside guest linear memory. Host reads `(ptr, len)` and immediately calls `brick_dealloc(ptr, len)` (if exported).
- **Required Guest Exports**:
  - `memory`: linear memory export
  - `brick_alloc(len: i32) -> i32`
  - `brick_dealloc(ptr: i32, len: i32)`
  - `brick_on_load() -> i64` → JSON `{"ok": true}` or `{"error": "..."}`
  - `brick_render_slot(slot_ptr: i32, slot_len: i32) -> i64` → JSON `{"html": "<...>"}` or `{"html": null}` or `{"error": "..."}`
- **Optional Guest Exports**:
  - `brick_on_unload() -> i64`
  - `brick_on_event(event_ptr: i32, event_len: i32) -> i64` (receives serialized `BrickEvent`)
  - `brick_on_command(cmd_ptr: i32, cmd_len: i32, payload_ptr: i32, payload_len: i32) -> i64` → JSON `{"value": ...}` or `{"error": "..."}`

### 4.3 Host Imports (Module `"brick"`)
All host imports inspect `BrickContext` stored in `WasmStoreState` and enforce `brick.toml` permissions before touching `brick-core` or the filesystem. Host returns packed `i64` `(ptr << 32) | len` JSON responses allocated via guest `brick_alloc` (`{"ok": ...}` or `{"error": {"kind": "...", "message": "..."}}`):

| Host Import | Required Capability | Semantics |
|---|---|---|
| `host_subscribe(pat_ptr, pat_len) -> i64` | `events:subscribe` | Subscribes to topic pattern on `EventCommandBus` |
| `host_emit_event(topic_ptr, topic_len, payload_ptr, payload_len) -> i64` | `events:publish` | Emits `BrickEvent` onto `EventCommandBus` |
| `host_register_command(cmd_ptr, cmd_len) -> i64` | `commands:register` | Registers command routed back to `brick_on_command` |
| `host_dispatch_command(cmd_ptr, cmd_len, payload_ptr, payload_len) -> i64` | `commands:execute` | Dispatches command on `EventCommandBus` |
| `host_read_active_buffer() -> i64` | `buffer:read` | Returns active `Option<BufferSnapshot>` JSON |
| `host_read_buffer(buffer_id: u64) -> i64` | `buffer:read` | Returns `BufferSnapshot` JSON |
| `host_apply_buffer_edit(buffer_id: u64, edit_ptr, edit_len) -> i64` | `buffer:write` | Applies `TextEdit` JSON, returns new version |
| `host_fs_list_dir(path_ptr, path_len) -> i64` | `fs:read` | Lists workspace-jailed `Vec<FsEntry>` JSON |
| `host_fs_read_file(path_ptr, path_len) -> i64` | `fs:read` | Reads UTF-8 workspace file content |
| `host_request_slot_refresh(slot_ptr, slot_len) -> i64` | `ui:slot` | Requests UI slot refresh via `SlotManager` |

### 4.4 Re-entrancy & Trap Safety
- When a WASM host import triggers a synchronous Event Bus delivery back to the **same** WASM Brick, the adapter queues or defers re-entrant callbacks instead of deadlocking on the `Mutex<WasmInstanceState>`!
- Any WASM trap (out-of-fuel, out-of-bounds memory, `unreachable`) is converted to `BrickError::Internal`, logged via `brick:error`, and never panics `brick-core`.

---

## 5. Tier 3: Sidecar Bricks (`SidecarBrickAdapter` via JSON-RPC 2.0 over stdio)

### 5.1 Process Lifecycle
- `SidecarBrickAdapter` spawns `[sidecar].command` with `[sidecar].args` and `[sidecar].env`:
  - Working directory: `workspace_root` if configured, otherwise `brick_dir`.
  - `stdin` and `stdout` piped; `stderr` piped to a background reader that emits `brick:error` / diagnostic logs.
  - Requires `Capability::SidecarSpawn` in `brick.toml`.
- `on_load`: performs `brick/initialize` JSON-RPC handshake within `[sidecar].startup_timeout_ms` (default 5000 ms). If startup fails or times out, kills the child process and returns `BrickError::Internal`.
- `on_unload` & `Drop`: sends `brick/shutdown` request (up to 500 ms grace period), closes `stdin`, and calls `child.kill()` + `child.wait()` so no orphan processes remain.
- Unexpected child exit emits `brick:error`; if `restart_policy = "on_failure"`, restarts once (with backoff/max-restart guard) or stays unloaded otherwise.

### 5.2 JSON-RPC 2.0 Wire Protocol (NDJSON over `stdin`/`stdout`)
Each message is a single UTF-8 JSON-RPC 2.0 line terminated by `\n`:

#### Host → Sidecar Requests (`id: u64`)
1. `brick/initialize`:
   - Params: `{ "brick_id": String, "workspace_root": Option<String>, "capabilities": Vec<String> }`
   - Result: `{ "protocol_version": "2.0" }`
2. `brick/on_event`:
   - Params: `{ "event": BrickEvent }`
   - Result: `null`
3. `brick/on_command`:
   - Params: `{ "command": String, "payload": Value }`
   - Result: `Value`
4. `brick/render_slot`:
   - Params: `{ "slot": UiSlot }`
   - Result: `{ "html": Option<String> }`
5. `brick/shutdown`:
   - Params: `{}`
   - Result: `null`

#### Sidecar → Host Requests (`id: u64 | String`)
Sidecars can invoke `BrickContext` capabilities over the same stdio channel, gated strictly by `brick.toml` permissions:
- `bus/subscribe` (`events:subscribe`): `{ "topic_pattern": String }` → `{ "subscription_id": u64 }`
- `bus/emit_event` (`events:publish`): `{ "topic": String, "payload": Value }` → `null`
- `bus/register_command` (`commands:register`): `{ "command": String }` → `null`
- `bus/dispatch_command` (`commands:execute`): `{ "command": String, "payload": Value }` → `Value`
- `buffer/read_active` (`buffer:read`): `{}` → `Option<BufferSnapshot>`
- `buffer/read` (`buffer:read`): `{ "buffer_id": u64 }` → `BufferSnapshot`
- `fs/list_dir` (`fs:read`): `{ "path": String }` → `Vec<FsEntry>`
- `fs/read_file` (`fs:read`): `{ "path": String }` → `{ "content": String }`
- `ui/request_slot_refresh` (`ui:slot`): `{ "slot": UiSlot }` → `null`

Unauthorized calls return JSON-RPC error code `-32003` (`PermissionDenied`) without touching core state.

#### Bidirectional Concurrency (Deadlock Avoidance)
- A dedicated stdout reader thread parses each NDJSON line:
  - Responses (`result` or `error` with matching `id`) complete pending host→sidecar oneshot channels.
  - Requests (`method` field) are dispatched on a worker thread/pool against `BrickContext` and write the JSON-RPC response back via a synchronized `stdin` writer channel.
- Because the stdout reader never blocks waiting on host→sidecar calls, sidecars can freely invoke `bus/subscribe` or `bus/register_command` *inside* `brick/initialize`, and `ui/request_slot_refresh` *inside* `brick/on_command`, without deadlocking.

---

## 6. Minimal Week 2 Example Bricks (`bricks/`)

All Week 2 example Bricks live under `bricks/` in the repository so they are discovered in the Brick catalog (ready for explicit UI/CLI loading or installation via `brick install` into `~/.brick/plugins/<name>/`). Meanwhile, `src-tauri/src/word_counter.rs` is removed from hardcoded core startup in favor of pure core startup + explicit loading.

### 6.1 Tier 1 (UI-Only)
1. **`@official/welcome-panel`** (`bricks/welcome-panel/`)
   - **Manifest**: `tier = "ui"`, `slot = "RightSidebar"`, `priority = 10`, `capabilities = ["ui:slot"]`
   - **Files**: `brick.toml`, `ui/index.html`
   - **Behavior**: Static + Alpine.js interactive onboarding card showing loaded Brick architecture summary, quick keyboard/command hints, and dismiss/collapse toggle (`x-data`), requiring zero Rust/WASM.
2. **`@official/word-counter`** (`bricks/word-counter/`)
   - **Manifest**: `tier = "ui"`, `slot = "LeftSidebar"`, `priority = 10`, `capabilities = ["buffer:read", "events:subscribe", "ui:slot"]`
   - **Files**: `brick.toml`, `ui/index.html`
   - **Behavior**: Pure HTML + HTMX + Alpine.js panel (zero Rust code). Listens for `brick:buffer-changed` / `brick:buffer-opened` / `brick:buffer-saved` window events (or polls `GET /buffers/active` on load/event), computes live word, line, and character counts in Alpine.js, and displays version/dirty badge.
3. **`@official/theme-nord`** (`bricks/theme-nord/`) *(Tier 1 Theme Brick)*
   - **Manifest**: `tier = "ui"`, `slot = "StatusBar"`, `priority = 50`, `capabilities = ["ui:slot"]`
   - **Files**: `brick.toml`, `ui/index.html`
   - **Behavior**: Pure CSS + HTML Tier 1 Theme Brick that injects `:root` overrides for `--bg`, `--panel`, `--panel-alt`, `--border`, `--text`, `--muted`, `--accent`, `--accent-soft`, `--ok`, and `--warn`, dynamically re-theming the shell and all mounted slots when loaded and reverting to core defaults when unloaded.

### 6.2 Tier 2 (WASM)
3. **`@official/file-explorer`** (`bricks/file-explorer/`)
   - **Manifest**: `tier = "wasm"`, `slot = "LeftSidebar"`, `priority = 20`, `capabilities = ["fs:read", "events:subscribe", "events:publish", "commands:register", "commands:execute", "ui:slot"]`
   - **Files**: `brick.toml`, `Cargo.toml` + `src/lib.rs` (compiled to `plugin.wasm`)
   - **Behavior**:
     - On load: subscribes to `"workspace:*"` and `"buffer:saved"`, registers `"file_explorer.refresh"` and `"file_explorer.open"`.
     - `render_slot`: calls `fs_list_dir(".")`, sorts directories before files alphabetically, and renders an HTMX file tree where clicking a file triggers `hx-post="/commands/file_explorer.open"` with `path`.
     - `on_command("file_explorer.open")`: dispatches `"core.open_file"` and emits `"file_explorer:file_selected"`.
4. **`@official/todo-finder`** (`bricks/todo-finder/`)
   - **Manifest**: `tier = "wasm"`, `slot = "RightSidebar"`, `priority = 20`, `capabilities = ["fs:read", "buffer:read", "events:subscribe", "commands:register", "commands:execute", "ui:slot"]`
   - **Files**: `brick.toml`, `Cargo.toml` + `src/lib.rs` (compiled to `plugin.wasm`)
   - **Behavior**:
     - Subscribes to `"buffer:saved"` and `"workspace:*"`, registers `"todo_finder.scan"`.
     - Scans workspace text files (via `fs_list_dir` + `fs_read_file`, bounded depth/file count) and active buffer for `TODO:` / `FIXME:` markers.
     - Renders grouped matches into `RightSidebar` with an HTMX "Rescan" button (`hx-post="/commands/todo_finder.scan"`) and clickable file links (`core.open_file`).

### 6.3 Tier 3 (Sidecar)
5. **`@official/git-status-sidecar`** (`bricks/git-status-sidecar/`)
   - **Manifest**: `tier = "sidecar"`, `slot = "StatusBar"` (or `RightSidebar`, `priority = 30`), `capabilities = ["sidecar:spawn", "fs:read", "events:subscribe", "commands:register", "ui:slot"]`
   - **Slot**: `RightSidebar` (`priority = 30`) + compact summary badge; let's mount in `RightSidebar` (`priority = 30`) so modified file lists render cleanly alongside `@official/todo-finder` without crowding `StatusBar`!
   - **Behavior**:
     - Spawns sidecar binary/script communicating via JSON-RPC 2.0 over stdio.
     - Subscribes to `"buffer:saved"` and `"workspace:*"`; registers `"git_status.refresh"`.
     - Executes `git status --porcelain -b` inside `workspace_root` (gracefully renders `"Not a git repository"` if `.git` is absent) and returns an `HtmlFragment` listing current branch and changed/untracked files with an HTMX refresh button.
6. **`@official/mini-terminal`** (`bricks/mini-terminal/`)
   - **Manifest**: `tier = "sidecar"`, `slot = "BottomPanel"`, `priority = 10`, `capabilities = ["sidecar:spawn", "terminal:exec", "events:subscribe", "commands:register", "ui:slot"]`
   - **Behavior**:
     - Spawns sidecar process communicating via JSON-RPC 2.0 over stdio.
     - Registers `"mini_terminal.exec"` and `"mini_terminal.clear"`.
     - Maintains a bounded ring buffer of executed commands and their `stdout`/`stderr`/exit codes.
     - Renders terminal output and an HTMX command form (`hx-post="/commands/mini_terminal.exec"`, `hx-target="#slot-bottom-panel"`) into `BottomPanel`.

---

## 7. Tauri Shell Updates (`src-tauri`)

To support pure core startup, explicit Brick management, user-controlled slot placement, Tier 1 Theme Bricks, and all example Bricks cleanly without hardcoding Brick logic:
- Update `AppState` to start as a pure microkernel (zero Bricks loaded at startup) and run `BrickLoader::discover()` over `[workspace_root/bricks, ~/.brick/plugins]` (configurable via `AppState::with_workspace(path)` for tests and CLI `--workspace`) instead of loading `WordCounterBrick` in Rust.
- Expose Brick lifecycle & slot controls via Tauri commands and HTMX routes:
  - `GET /bricks` — returns discovered catalog, loaded status, default `[ui].slot`, and active slot override for each Brick
  - `POST /bricks/load` / `POST /bricks/unload` — explicitly loads or unloads a discovered Brick by ID/name
  - `POST /bricks/slot` — sets or clears a user's `UiSlot` override for a Brick and refreshes affected slots
- Extend `src-tauri/ui/index.html` layout to include `LeftSidebar`, `RightSidebar`, and `BottomPanel` slot containers (alongside existing `MainEditor` textarea and `StatusBar`), a lightweight Brick Manager / Slot Override control, and `:root` CSS custom properties (`--bg`, `--panel`, `--panel-alt`, `--border`, `--text`, `--muted`, `--accent`, `--accent-soft`, `--ok`, `--warn`) ready for Tier 1 Theme Brick overrides.
- Extend `htmx_request` in `commands.rs` / `state.rs` to accept optional `params` / `body` (`Option<serde_json::Value>`) so HTMX forms (`mini_terminal.exec`, `file_explorer.open`, `bricks/load`, `bricks/slot`) pass payloads cleanly, and add `GET /buffers/active` so Tier 1 Bricks can inspect active buffer metadata cleanly.
- Forward full `BrickEvent` payloads via Tauri's `"brick:event"` event so `ui/index.html` can re-dispatch `brick:<topic>` DOM events for Tier 1 Alpine/HTMX Bricks.

---

## 8. Edge Cases & Failure Modes

- **Missing or Corrupt `brick.toml` / Assets**: Emit `brick:error`, record failure in `LoadReport`, and continue loading remaining Bricks.
- **Duplicate `brick.id`**: Reject second load with `BrickError::AlreadyExists` unless workspace dev-override is explicitly enabled.
- **Tier 1 Path Traversal**: `[ui].entry = "../../etc/passwd"` MUST fail manifest validation before reading disk.
- **Tier 2 WASM Infinite Loop / OOM / Trap**: Fuel exhaustion or memory limit triggers a WASM trap caught by `WasmBrickAdapter`, returning `BrickError::Internal` and emitting `brick:error` without crashing `brick-core`.
- **Tier 2 `FsRead` Escape**: `fs_read_file("../Cargo.toml")` or symlink pointing outside `workspace_root` MUST return `BrickError::InvalidInput` / `PermissionDenied`.
- **Tier 3 Sidecar Crash / Hang / Zombie**: Unresponsive startup times out after `startup_timeout_ms`; sidecar stdout EOF emits `brick:error`; `unload_brick` and `Drop` terminate the child process cleanly.
- **Invalid Slot Override / Unload Cleanup**: Attempting to assign an invalid slot name returns `BrickError::InvalidInput`; unloading a Brick unmounts it from any overridden `UiSlot` and clears its rendered fragment; unloading an active Tier 1 Theme Brick removes its CSS custom-property override so `:root` returns to the core default palette.
- **HTMX / Command Payload Injection**: Brick HTML fragments run inside `brick-<id>` containers; core escapes any core-rendered metadata (`escape_html`) and WASM/Sidecar Bricks escape user filenames/command output before returning HTML.

---

## 9. Acceptance Criteria & Verification

1. **Pure Core Startup & Explicit Load/Unload**: BrickIDE boots with zero Bricks loaded by default, discovers available Bricks from `bricks/` and `$BRICK_PLUGINS_DIR` / `~/.brick/plugins/`, and loads/unloads them explicitly via UI (`POST /bricks/load`, `POST /bricks/unload`) and CLI (`brick load`, `brick unload`) while isolating malformed Bricks.
2. **User-Controlled Slot Placement**: Manifest `[ui].slot` acts as a default/suggestion; users can override any Brick to any `UiSlot` via config, UI, or CLI (`brick slot`) and observe live slot re-mounting across Tier 1, Tier 2, and Tier 3 Bricks.
3. **Tier 1 E2E & Theme Bricks**: `@official/welcome-panel`, `@official/word-counter`, and `@official/theme-nord` load from `ui/index.html` with zero Rust code; `@official/theme-nord` dynamically swaps `:root` CSS custom properties (`--bg`, `--panel`, `--text`, `--accent`, etc.) on load and reverts cleanly on unload.
4. **Tier 2 E2E**: `@official/file-explorer` and `@official/todo-finder` compile to `plugin.wasm`, run under `wasmtime` with `fs:read` / `buffer:read` / Event Bus gating verified by negative permission tests, and render valid HTMX fragments.
5. **Tier 3 E2E**: `@official/git-status-sidecar` and `@official/mini-terminal` communicate over JSON-RPC 2.0 stdio, enforce `sidecar:spawn` / capability checks, handle concurrent callbacks without deadlock, and clean up child processes on unload.
6. **Zero Hardcoding**: `src-tauri` contains zero Brick-specific Rust modules (`word_counter.rs` removed).
7. **Quality & Graph**: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, real E2E check, Local AI Review, and `make graph` (`graphify update .`) all succeed cleanly.
