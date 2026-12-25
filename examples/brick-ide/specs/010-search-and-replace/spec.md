# Spec 010 — Search and Replace (Buffer + Workspace)

## Motivation

Find/replace inside the open buffer and find-in-files across the workspace are baseline
IDE features missing from specs 001–009. Workspace search runs as core plumbing (bounded,
capability-free chrome like `core.open_file`) with the interactive surface delivered by an
official Tier 1 brick, keeping the microkernel pure.

## Behavior

### 1. Core workspace search (`brick-core`)

- Internal command `core.search_workspace` with payload:
  `{ "query": <string>, "regex": <bool, default false>, "case_sensitive": <bool, default false>,
  "file_glob": <optional string like "*.rs"> }`.
- Execution reuses the bounded walker rules from `BrickHost::list_workspace_files`
  (noise-directory skips, depth cap, 500-file cap) plus the existing read caps
  (`MAX_FS_READ_BYTES`, UTF-8-only). Matching is line-oriented: literal substring search
  by default, regex via a bounded engine when `"regex": true` (invalid patterns return
  `InvalidInput` naming the pattern).
- Returns `{ "matches": [ { "path": <rel>, "line": <1-based>, "column": <1-based>,
  "preview": <≤200-char line excerpt with the match region highlighted by `>> <<` markers> } ],
  "truncated": <bool> }` — capped at 500 matches (`truncated: true` beyond that), results
  ordered by path then line. A blank query returns `InvalidInput`.

### 2. Core buffer replace (`brick-core`)

- Internal command `core.buffer_replace_all` with payload
  `{ "buffer_id": <optional, defaults to active>, "find": <string>, "replace": <string>,
  "regex": <bool, default false>, "case_sensitive": <bool, default false> }`.
- Rebuilds the document content with all occurrences replaced and applies it as one
  whole-document `TextEdit::Replace`, so the entire operation is a single undo step and
  the existing `buffer:changed` event fires once. Returns `{ "replacements": <count> }`;
  zero occurrences change nothing and report `0`. Empty `find` returns `InvalidInput`.

### 3. Core reveal/cursor (`brick-core`)

- Internal command `core.reveal_buffer` with payload
  `{ "path": <rel>, "line": <optional>, "column": <optional> }` — opens the file if no
  buffer exists (reusing `core.open_file` semantics), activates it, sets the buffer cursor
  to the given 1-based position (clamped to document bounds), and returns
  `{ "buffer_id": <u64> }`. The activation publishes `buffer:active_changed` (spec 003),
  which the editor island consumes to scroll to the cursor.

### 4. Search brick (`bricks/search/`, Tier 1)

- `@official/search`, `[ui].slot = "Modal"`, capabilities `ui:slot`,
  `commands:register`, `commands:execute`, `events:subscribe`.
- Registers command `search.open` (renders its Modal fragment via slot refresh) and
  `search.replace_all` (dispatches `core.buffer_replace_all`).
- Modal fragment: query input (literal/regex/case toggles), results list where each row
  posts `hx-post="/commands/core.reveal_buffer"` with `{ "path", "line", "column" }` vals;
  a replace-in-buffer row posts `/commands/search.replace_all`; Escape and a Close button
  clear the modal (`/files/close` route from spec 003).
- Results render server-side by the brick: it dispatches `core.search_workspace` on
  submit (posting `/commands/search.open` with the query payload) and re-renders its slot
  fragment with matches; zero matches and truncated results have explicit UI states.

### 5. Shell

- Palette (spec 005) gains a "Search Workspace" core entry that dispatches
  `search.open` when the search brick is loaded; with the brick unloaded the entry is
  absent (bricks are optional, so search is too).
- Buffer-local find/replace UI lives inside the editor island (CodeMirror search keymap
  vendored with the spec 008 bundle); the island applies replacements exclusively through
  `core.buffer_replace_all` so undo/dirty/events stay core-owned.

## Edge cases

- Regex mode with an invalid pattern → typed error surfaced in the results fragment.
- Binary/non-UTF-8 files are skipped by the workspace search, not fatal.
- `core.reveal_buffer` with a missing path returns the same error fragment path as
  `core.open_file`; line/column out of range clamps instead of erroring.
- Search while no workspace is configured returns an empty-result fragment with the
  spec 003 "No workspace configured" notice.

## Non-goals

- Search/replace across multiple buffers in one pass, project-wide replace, symbolic
  search (symbols/LSP), and result persistence; all Phase 2C+ territory.
