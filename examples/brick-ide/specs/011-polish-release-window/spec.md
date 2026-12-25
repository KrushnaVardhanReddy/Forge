# Spec 011 — v0.1.0 Polish and Release Window

## Motivation

Specs 001–010 deliver the feature scope. v0.1.0 additionally needs the interaction polish
users expect from any editor, the safety guards that prevent data loss, session
continuity, and a dedicated bug-fix window driven by real usage. This spec collects those
items so the release gate list maps 1:1 onto checked boxes.

## Behavior

### 1. Data-loss guards

- Closing a dirty buffer — tab close button, File > Close Buffer, or Ctrl+W — must not
  discard edits silently. `POST /buffers/close` (and `core.close_buffer` dispatches from
  the shell path only) returns a confirm fragment naming the buffer and offering
  Save / Save As / Discard / Cancel actions instead of closing. The confirm fragment posts
  the same route with `{ "buffer_id": <id>, "force": true }` to discard; Save routes
  through the spec 003 save flow and then closes; Cancel clears the modal.
- The pure core command `core.close_buffer` keeps closing immediately (bricks and the
  palette are trusted call sites); the guard is shell chrome.
- Quitting the window with any dirty buffer triggers the same confirm loop for each dirty
  buffer (Tauri close-requested handler bridges to the modal flow; no native dialogs).

### 2. Session continuity (`brick-core` + shell)

- `BrickUserConfig` additionally persists `{ "workspace_root": <path|null>,
  "open_buffers": [ <rel paths> ], "active_buffer_path": <rel|null> }`, saved on
  buffer/workspace lifecycle events alongside the existing theme/slot persistence.
- On startup the shell restores the workspace root and re-opens persisted buffer paths
  from disk (clean state; unsaved content is intentionally not persisted), activating the
  remembered buffer. Missing files are skipped with a `brick:error` entry, never a startup
  failure. Empty config behaves exactly like today (fresh untitled buffer).

### 3. Interaction polish

- Status bar shows cursor `Ln <n>, Col <m>` from the active buffer snapshot (updates on
  activation/change), the active file name (or `Untitled`), and the editor language label
  supplied by the island brick's rendered StatusBar fragment (spec 008 extension, not new
  core surface).
- Menu nits: accelerator hints rendered next to menu entries (Ctrl+S/O/P/W, Ctrl+Z),
  disabled states for Close/Revert/Save when untitled or clean, View menu toggles reflect
  current panel visibility in their labels.
- Escape closes any open modal or the palette (single overlay); Ctrl+F focuses the
  island's buffer-local search (spec 010 integration); F5 style full refresh is not added.
- Tab strip: middle-click closes a tab with the same dirty guard; the active tab gets an
  aria-selected state.

### 4. Release QA window

- Dogfood gate executed formally: one full working day editing BrickIDE inside BrickIDE
  using specs 003–010 flows; every friction is appended to this task file as a checkbox
  and triaged (fix now / spec 012+ backlog).
- Regression policy during the window: every fixed bug lands with a failing test first
  (host/bridge level wherever reproducible); no fix without its test.
- Performance smoke: opening a ~1 MB source file in the island stays under 2 s to
  interactive typing, and workspace search over the BrickIDE repo returns in under 1 s;
  both measured once and recorded here (numbers in the task file, not a benchmark suite).

### 5. Release mechanics

- `tauri.conf.json` bundling enabled (`bundle.active = true`) with the existing icons;
  installable Linux artifact produced and smoke-launched locally.
- `CHANGELOG.md` created with the v0.1.0 entry summarizing specs 001–011; ROADMAP status
  snapshot flipped to "v0.1.0 shipped"; git tag `v0.1.0` cut from green `main` with CI green.

## Edge cases

- Confirm-close modal interplay: opening Save As from the confirm modal replaces the
  fragment in the same modal host; completing save closes the original buffer as promised.
- Session restore races: watcher startup (spec 009) and buffer restore are ordered so
  restored buffers never emit stale `buffer:stale` noise for the initial read.
- Status bar cursor position renders `Ln 1, Col 1` for empty buffers and never shows
  stale positions after activation switches buffers.

## Non-goals

- Settings UI, per-user keybinding remapping, telemetry, auto-update channels, and
  crash reporting — all post-v0.1.0 (Phase 3 DX).
