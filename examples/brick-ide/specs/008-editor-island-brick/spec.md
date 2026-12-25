# Spec 008 — Official Editor Island Brick (CodeMirror)

## Motivation

The editor surface is the shell `<textarea>`. The project's own promise is that even
the editor is a swappable brick: a Tier 1 island brick rendering CodeMirror into
`MainEditor`, talking to buffers only through bus commands and events. The textarea
stays as the zero-dependency fallback.

## Behavior

### 1. Brick package (`bricks/editor-codemirror/`)

- Tier 1 brick `@official/editor-codemirror`, `[ui].slot = "MainEditor"`,
  `[ui].island = true` (trusted island per spec 007), `sdk` field set.
- Assets (all vendored, offline, no Node pipeline):
  - `ui/index.html` — fragment mounting the island container
    (`<div id="brick-official-editor-codemirror">` plus an island bootstrap that loads
    `./codemirror-bundle.js`);
  - `ui/codemirror-bundle.js` — UMD/ES build of CodeMirror with the core modes used by
    the repo itself (`rust`, `toml`, `html`, `json`).
- The fragment subscribes to shell DOM events (`brick:buffer-opened`,
  `brick:buffer-active-changed`, `brick:buffer-changed`) and syncs editor state from
  `get_active_buffer` snapshots:
  - activation/open: replace document content and mode (mode chosen by file extension);
  - external change (undo/redo/save/revert): refresh document only when the change was
    not produced by island typing (version bookkeeping mirrors the shell rule: local
    typing sets a `local_rev` guard; remote applies when incoming version differs).
- Typing in the island calls the existing `apply_buffer_edit` IPC with a
  whole-document `TextEdit::Replace` (coalesced on a 75 ms debounce), so undo/redo,
  dirty tracking, and all `buffer:*` events behave exactly as with the textarea.

### 2. Shell integration

- `MainEditor` slot host already refreshes on `brick:slot-refresh`; the shell hides its
  fallback textarea whenever any brick is mounted in `MainEditor` and shows it again
  when the slot empties (Alpine toggle driven by the slot refresh event payload).
- The shell keeps the textarea fallback fully functional (spec 003/004 flows unchanged).
- The island never calls core commands other than buffer IPC; theme bricks keep working
  because CodeMirror styling consumes the same `--bg/--panel/--text/--accent` variables
  the themes set.

### 3. Brick Manager / discovery

- The brick appears in the catalog like any other; loading it mounts the island into
  `MainEditor`; unloading it restores the textarea fallback with the current buffer
  content (no data loss, no reload).

## Edge cases

- Large documents (>1 MiB) refuse island mounting with an inline notice and keep the
  textarea fallback (matches `MAX_FS_READ_BYTES` behavior).
- Multiple buffers open at once: island follows `buffer:active_changed` and keeps its
  per-buffer scroll/cursor state in memory keyed by buffer id.
- Dirty-state indicator in the status bar continues to come from the core snapshot;
  the island never computes dirty state itself.

## Non-goals

- LSP integration, multi-cursor, collaborative editing; LSP is a Phase 2C sidecar brick
  and integrates later via `buffer:changed` + diagnostics events.
