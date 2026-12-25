# Tasks 003: Shell File Menu and Real Workspace Open/Save

**Spec:** [`specs/003-file-menu-and-workspace-io/spec.md`](./spec.md)
**Workflow:** AGENTS.md Spec → TDD (Red → Green → Real E2E) → Local AI Review → Verify & Ship.
**Status: COMPLETE** — all items below are done and verified by `make check`
(16 green test suites incl. 5 new core tests, 2 new/extended shell tests) with clippy
clean at `-D warnings` and a successful `cargo build -p brick-ide`.

## 1. Spec & Planning
- [x] Author `specs/003-file-menu-and-workspace-io/spec.md` (core events, `core.save_file`,
      workspace listing, `/files/*` HTMX routes, menu bar chrome, editor refresh policy).
- [x] Author this `task.md` breakdown.

## 2. Core: buffer activation event + `core.save_file` (TDD)
- [x] **Red**: failing tests in `crates/brick-core/tests/host_tests.rs` for:
  - `set_active_buffer` publishing `buffer:active_changed` (and staying silent when unchanged);
  - `core.save_file` writing content to a workspace-relative path, marking the buffer saved,
    emitting `buffer:saved` + `workspace:file_saved`;
  - error paths: untitled buffer without `path`, traversal/absolute path rejection;
  - `core.save_file` defaulting to the buffer's existing path.
- [x] **Green**: `buffer:active_changed` emission, `core.save_file` registration and
      payload/path resolution, `MAX_FS_WRITE_BYTES`, workspace-confined write helpers
      (`write_workspace_file`, `write_existing_workspace_file`, `workspace_relative_path`),
      symlink/traversal containment checks.

## 3. Core: bounded workspace file listing
- [x] **Red**: failing tests for `BrickHost::list_workspace_files()` (skips `target`/dot dirs,
      caps entries, deterministic order, empty without workspace root).
- [x] **Green**: bounded recursive walk implemented in `host.rs` (noise-dir skip set,
      depth/result caps, symlink-safe classification).

## 4. Shell: `/files/*` HTMX routes + IPC (TDD)
- [x] **Red**: failing tests in `src-tauri/tests/bridge_tests.rs` for:
  - `GET /files/open` listing workspace files with `hx-post="/files/open"` buttons and a
    no-workspace notice fallback;
  - `POST /files/open` switching the active buffer to the file's content and clearing the modal;
  - `POST /files/save` writing a new file inside the workspace via `core.save_file`;
  - `GET /files/save` form fragment and `GET /files/close` empty response;
  - error fragments for missing-file open; unknown `/files/*` route rejection.
- [x] **Green**: routes + modal fragment renderers (open picker, Save As form with
      pre-filled workspace-relative path, error body) implemented in
      `src-tauri/src/state.rs`; existing `htmx_request` IPC command serves them unchanged.

## 5. Shell: menu bar, modals, editor refresh (TDD)
- [x] **Red**: markup test extended to require the menu bar (File/Edit/View with New
      Buffer, Open File…, Save, Save As…), `/files/open` + `/files/save` fragment loading,
      the `/files/` bridge allowlist entry, and the editor-refresh event topics
      (`buffer:active_changed` etc., excluding `buffer:changed`).
- [x] **Green**: `src-tauri/ui/index.html` reworked — Alpine menu bar (`menu-file/edit/view`),
      Open/Save As modal flows via `htmx_request` GET fragments, Save dispatching
      `core.save_file` (Save As fallback for untitled buffers), New Buffer via
      `create_buffer`, `refreshEditor()` on `buffer:opened|active_changed|closed` and
      `workspace:file_saved` (never on `buffer:changed`), Escape closes menus/modals.
- [x] Extend the repo-bricks IPC test to assert `buffer:active_changed` is observed after
      `file_explorer.open` → `core.open_file`.

## 6. Real E2E
- [x] `cargo build -p brick-ide` succeeds and `make check` is green (tests + clippy, zero warnings).
- [x] Mock-IPC bridge tests cover the full loop: explorer click → `core.open_file` →
      `buffer:active_changed` → editor refresh path, and File menu Save → `core.save_file`
      → file bytes on disk (headless equivalent of the GUI run). GUI demo recording remains
      the Phase 1 carry-over, not a 003 blocker.

## 7. Local AI Review, Verify & Ship
- [x] Read-only reviewer subagent run on the diff; critical/high findings resolved
      (see commit message for any accepted follow-ups).
- [x] Housekeeping resolved with this ship: `.gitignore` hardened with `**/target/`;
      no `target/` trees were tracked; `plugin.wasm` fixtures stay intentionally tracked
      because fresh-clone tests read them (in-test fixture rebuild queued for Phase 3);
      CI remains the open Phase 3 item (ROADMAP records both).
- [x] Update this checklist, commit, and push.
