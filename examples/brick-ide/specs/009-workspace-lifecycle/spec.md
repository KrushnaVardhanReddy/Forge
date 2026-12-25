# Spec 009 — Workspace Lifecycle and File Watching

## Motivation

The workspace root is detected once at process start. Users must be able to open or
switch folders at runtime, and bricks (explorer, git, search) currently refresh only on
buffer events — polling-free `workspace:file_changed` notifications need a core watcher.

## Behavior

### 1. Core workspace commands (`brick-core`)

- `core.set_workspace` internal command: payload `{ "path": <absolute or cwd-relative> }`
  — canonicalizes the directory, rejects missing/non-directory targets
  (`InvalidInput`), swaps the host workspace root, clears nothing else (buffers stay
  open), and publishes `workspace:root_changed { "path": <canon> }`.
- `core.workspace_info` returns `{ "path": <canon|null> }` for palette/UI display.
- `core.open_workspace_folder` behaves like `core.set_workspace` but additionally
  closes buffers whose paths no longer live under the new root (emitting their
  `buffer:closed` events) and creates a fresh untitled buffer when the active buffer was
  among them.

### 2. File watching (`brick-core`)

- `BrickHost::watch_workspace()` starts a `notify`-based recursive watcher on the
  workspace root (debounced 150 ms, directory filters identical to
  `list_workspace_files` noise rules) publishing:
  - `workspace:file_changed { "path": <rel> }` on content writes;
  - `workspace:file_created` / `workspace:file_deleted { "path": <rel> }`.
- `core.set_workspace`/`open_workspace_folder` restart the watcher on the new root;
  watcher errors publish `brick:error` with source `core` and never abort the swap.
- Watcher lifetime is host-owned; `Drop` shuts it down without leaking threads.

### 3. Buffer staleness

- When a watched file backing an open, clean buffer changes on disk, the core publishes
  `buffer:stale { "buffer_id", "path" }`; the buffer itself is not auto-reloaded
  (revert stays explicit via spec 004). Dirty buffers never receive auto-reload.

### 4. Shell (`src-tauri`)

- File menu gains "Open Folder…" loading a `/workspace/open` modal (path input; save
  route pattern from spec 003) whose confirm posts `POST /workspace/open`
  `{ "path": ... }`; success clears the modal and triggers slot + brick-list refreshes
  (existing `workspace:root_changed` → refresh wiring), failure renders the error
  fragment.
- Status bar displays the active workspace path (from `core.workspace_info` on refresh).
- The explorer brick requires no changes: it already subscribes to `workspace:*`.

## Edge cases

- Setting the workspace to the same canonical path is a no-op (no events, no watcher restart).
- Watcher events for files under ignored noise directories are not published.
- Rapid consecutive root swaps coalesce (last wins; intermediate watchers are stopped).

## Non-goals

- Multi-root workspaces, `.gitignore`-aware filtering, and per-buffer auto-reload
  policies (settings surface lands in Phase 3).
