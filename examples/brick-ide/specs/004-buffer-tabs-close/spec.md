# Spec 004 — Multi-Buffer Tabs, Close, and Revert

## Motivation

Spec 003 gives the shell one visible active buffer. An IDE needs many simultaneously
open buffers with a visible tab strip, close semantics, and a way to discard in-memory
edits in favor of the on-disk file.

## Behavior

### 1. Core buffer manager (`brick-core`)

- `BufferManager::list()` returns buffer snapshots ordered by `BufferId` (ascending),
  each carrying id, path, version, dirty flag, and content.
- `BufferManager::close(id)` keeps existing semantics (removal, active fallback to the
  lowest remaining id, `buffer:closed` emission) and additionally publishes
  `buffer:active_changed` when the active buffer had to move.
- New `BufferManager::revert(id)`: re-reads the buffer's path from disk (error when the
  buffer is untitled or the file is unreadable), replaces content as a single undoable
  edit (so undo restores the edited state), resets dirty tracking to the on-disk
  revision, bumps version, and emits `buffer:changed` + `buffer:reverted`
  (payload `{ "buffer_id", "path" }`).
- `core.close_buffer` and `core.revert_buffer` internal commands dispatch to the above
  (`buffer_id` required; unknown ids return `NotFound`). `core.list_buffers` returns the
  snapshot list for palette/UI consumers.

### 2. Shell state + IPC (`src-tauri`)

- `AppState::list_buffers`, `close_buffer(buffer_id)`, `revert_buffer(buffer_id)` exposed
  as Tauri commands returning snapshots / lists.
- HTMX routes:
  - `GET /buffers` → tab-strip fragment: one tab per buffer with title (file name or
    `Untitled <id>`), dirty dot, active highlight, `hx-post="/buffers/activate"` with the
    buffer id payload, and a per-tab close button posting `/buffers/close`;
  - `POST /buffers/activate` `{ "buffer_id": <u64> }` → activates the buffer (publishing
    `buffer:active_changed`) and returns the refreshed tab strip;
  - `POST /buffers/close` `{ "buffer_id": <u64> }` → closes it and returns the refreshed
    strip; closing the active buffer also refreshes the editor via events;
  - `POST /buffers/revert` `{ "buffer_id": <u64> }` → reverts and returns the refreshed strip.

### 3. Shell chrome (`src-tauri/ui/index.html`)

- A tab strip host renders above the editor, loading `/buffers` on start and refreshing on
  `buffer:opened`, `buffer:active_changed`, `buffer:closed`, `buffer:saved`,
  `workspace:file_saved` DOM events (never on `buffer:changed`).
- The existing editor refresh path (spec 003) keeps the textarea in sync on activation
  and close-fallback.
- File menu gains "Close Buffer" (dispatches `core.close_buffer` for the active buffer)
  and "Revert Buffer" (`core.revert_buffer`), disabled/no-op when the buffer is untitled.

### 4. Bricks

- No brick changes; bricks observe `buffer:closed` / `buffer:reverted` like any other bus
  event (`buffer:*` subscribers already receive them).

## Edge cases

- Closing the last buffer creates a fresh untitled buffer so the editor is never empty.
- Revert on an untitled buffer errors with `InvalidInput` and surfaces in the tab strip
  error toast, not a panic.
- Activating an unknown buffer id returns the existing `NotFound` error fragment path.
- Tab titles escape HTML (file names are untrusted strings).

## Non-goals

- Drag-to-reorder tabs, split editors, and per-buffer scroll/cursor restore; tracked for
  a later shell polish spec.
