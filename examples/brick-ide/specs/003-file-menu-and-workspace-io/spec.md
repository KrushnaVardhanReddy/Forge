# Spec 003 — Shell File Menu and Real Workspace Open/Save

## Motivation

The MVP shell exposes only Undo/Redo/Save toolbar buttons, `BufferManager::save` never
writes to disk, and although `@official/file-explorer` already dispatches
`file_explorer.open` → `core.open_file`, the webview never refreshes its editor when the
active buffer changes. Result: files can be listed but opening one has no visible effect,
and there is no way to open or persist files from the shell itself.

## Behavior

### 1. Core buffer events (`brick-core`)

- Activating a buffer different from the previously active one publishes
  `buffer:active_changed` with payload `{ "buffer_id": <u64>, "path": <string|null> }`
  on the Event Bus (source `core`). Re-activating the already-active buffer emits nothing.
- Buffer open/save/changed/closed events keep their existing topics and payloads.

### 2. Core command `core.save_file` (`brick-core`, internal command)

- Payload: optional `buffer_id` (u64; defaults to the active buffer) and optional `path`
  (workspace-relative string).
- Resolution order for the write target:
  1. `path` payload field, when a non-empty string;
  2. otherwise the target buffer's existing path.
- Writes the buffer's current content to disk:
  - creates missing parent directories only inside the workspace root;
  - truncates or creates the target file;
  - rejects absolute paths, `..` traversal, symlink escapes outside the workspace root,
    and payloads whose encoded content exceeds `MAX_FS_WRITE_BYTES` (1 MiB);
  - applies only to buffers; no brick capability is consulted (this is core chrome).
- After a successful write the buffer is marked saved with the target path (publishing
  `buffer:saved`, which already triggers per-brick `on_file_saved` hooks) and the core
  publishes `workspace:file_saved` with `{ "path": <workspace-relative>, "buffer_id": <u64> }`
  so Bricks subscribed to `workspace:*` refresh themselves.
- Returns `{ "buffer_id": <u64>, "path": <workspace-relative string> }`.
- Errors (typed `BrickError`): no active buffer, unknown `buffer_id`, untitled buffer with
  no `path` payload, invalid/escaping path, IO failure, oversized content.

### 3. Host workspace helpers (`brick-core`)

- `BrickHost::list_workspace_files() -> Vec<String>` returns workspace-relative,
  `/`-separated file paths (files only) discovered by a bounded recursive walk:
  - skips dot-directories plus `target`, `node_modules`, `dist`, `graphify-out`;
  - depth cap 8, result cap 500 entries, deterministic lexicographic order;
  - empty when no workspace root is configured.
- `BrickHost` gains a workspace-confined write path used by `core.save_file`
  (the read path stays as-is).

### 4. Shell HTMX routes (`src-tauri` AppState)

- `GET /files/open` → modal-body fragment listing workspace files as buttons
  `hx-post="/files/open"` with `hx-vals='{"path": "<rel>"}'`,
  `hx-target="#slot-modal-host"`, `hx-swap="innerHTML"`; a "No workspace configured"
  notice fragment when no root exists.
- `GET /files/save` → modal-body fragment with a text input and a form posting
  `hx-post="/files/save"` (path payload), pre-filled with the active buffer's
  workspace-relative path when available.
- `GET /files/close` → empty string (clears the modal host, closing any modal).
- `POST /files/open` with `{ "path": <rel> }` → dispatches `core.open_file`; success
  returns the empty string (modal clears), failure returns a modal fragment that renders
  the error message.
- `POST /files/save` with `{ "path": <rel> }` → dispatches `core.save_file`; success
  returns the empty string, failure returns the error fragment.
- Unknown `/files/*` routes keep returning the existing `unknown HTMX route` error.

### 5. Shell chrome (`src-tauri/ui/index.html`)

- The top toolbar buttons are replaced by a menu bar with three Alpine-driven menus:
  - **File**: New Buffer, Open File…, Save, Save As…;
  - **Edit**: Undo, Redo;
  - **View**: toggle Brick Manager panel, toggle Event Bus drawer.
- File menu behavior:
  - New Buffer creates an untitled buffer via the existing `create_buffer` IPC and
    refreshes the editor;
  - Open File… loads the `/files/open` fragment into the modal host;
  - Save dispatches `core.save_file` with no path when the active buffer already has a
    workspace path, otherwise loads the `/files/save` fragment (Save As flow);
  - Save As… always loads the `/files/save` fragment.
- Modal fragments include a Cancel control that issues `GET /files/close` against the
  modal host.
- The webview refreshes editor state (content, version, dirty flag, path) from
  `get_active_buffer` whenever a `buffer:opened`, `buffer:active_changed`,
  `buffer:closed`, or `workspace:file_saved` event arrives — and deliberately **not** on
  `buffer:changed`, so live typing in the textarea is never clobbered.
- The HTMX↔Tauri bridge allowlist additionally permits `/files/` request paths.

## Architecture rules honored

- `brick-core` still owns only Text Buffer Engine, Slot Manager, Bus, and host chrome;
  no feature-specific logic (explorer/git/terminal) is added to the core.
- The File menu is core chrome at the same trust level as the Command Palette and Brick
  Manager (per README onboarding model); bricks learn about saves exclusively through
  `buffer:saved` / `workspace:file_saved` events.
- Zero-build UI: menu bar, modals, and file list are plain HTML + Alpine/HTMX fragments
  rendered by Rust; no Node pipeline is introduced.

## Edge cases

- `POST /files/open` for a missing file returns the error fragment; the modal stays open.
- `core.save_file` on an untitled buffer without `path` errors with `InvalidInput`.
- Path payloads containing `..`, absolute paths, or symlink escapes are rejected.
- Menus work with no workspace configured (Open/Save fragments degrade to notices).
- Opening a file while another buffer is being typed switches the editor only through
  the activation event, never mid-keystroke via `buffer:changed`.
