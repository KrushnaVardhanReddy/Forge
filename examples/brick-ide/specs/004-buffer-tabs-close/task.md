# Tasks 004: Multi-Buffer Tabs, Close, and Revert

**Spec:** [`specs/004-buffer-tabs-close/spec.md`](./spec.md)

## 1. Core (TDD)
- [x] **Red**: `crates/brick-core/tests/buffer_tests.rs` + `host_tests.rs` —
      `BufferManager::list` ordering/content, close fallback emitting
      `buffer:active_changed`, revert semantics (undoable replacement, dirty reset,
      `buffer:reverted`), and `core.list_buffers` / `core.close_buffer` /
      `core.revert_buffer` dispatch incl. error paths.
- [x] Include buffer-path dedupe: `core.open_file` / `core.reveal_buffer` on a path that
      already has an open buffer must activate the existing buffer instead of creating a
      duplicate (reviewer follow-up from spec 003).
- [x] Add oversize (>1 MiB) save-rejection tests for both write helpers, explicit
      `buffer_id` payload precedence in `core.save_file`, and field-level assertions for
      `workspace:file_saved` payloads (reviewer follow-ups from spec 003).
- [x] **Green**: implement manager methods + internal commands.

## 2. Shell state/IPC (TDD)
- [x] **Red**: `src-tauri/tests/bridge_tests.rs` — `/buffers` strip fragment (titles,
      dirty dot, active highlight, close buttons), activate/close/revert POST routes,
      unknown-id error fragments, last-buffer-close creating an untitled buffer.
- [x] **Green**: implement AppState methods, Tauri commands, and routes.

## 3. Shell chrome
- [x] **Red**: markup test requires tab strip host, `/buffers` refresh triggers
      (activation/close/revert/save topics, not `buffer:changed`), File menu
      Close/Revert entries.
- [x] **Green**: implement tab strip host + menu entries in `ui/index.html`.

## 4. Real E2E, Review, Ship
- [x] `make check` green; `cargo build -p brick-ide` clean.
- [x] Read-only AI review on the diff; fix critical/high findings.
- [x] Update this checklist, commit, and push.
