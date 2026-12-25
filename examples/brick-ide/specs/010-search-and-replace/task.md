# Tasks 010: Search and Replace

**Spec:** [`specs/010-search-and-replace/spec.md`](./spec.md)

## 1. Core search/replace/reveal commands (TDD)
- [x] **Red**: `crates/brick-core/tests/host_tests.rs` — workspace search (literal + regex
      + case toggles, glob filtering, caps/truncation, binary skip, invalid regex/blank
      query errors, no-workspace behavior); `core.buffer_replace_all` (count, single undo
      step restoring prior content, zero-match no-op, empty-find error);
      `core.reveal_buffer` (open-if-needed, activation event, cursor clamping).
- [x] **Green**: implement the three internal commands plus the bounded line-oriented
      matcher on `BrickHost`.

## 2. Search brick (TDD)
- [x] **Red**: bridge tests — `@official/search` brick loads into `Modal`, its fragment
      contains the query input, `/commands/core.reveal_buffer` result rows, the replace
      row, and the modal close control; dispatching `search.open` with a query against a
      temp workspace returns rendered matches in the slot fragment.
- [x] **Green**: implement `bricks/search/` (Tier 1 package + manifest).

## 3. Shell + palette wiring (TDD)
- [x] **Red**: markup/palette tests — palette lists "Search Workspace" only when the
      search brick command is registered; island bundle references the CodeMirror search
      keymap (spec 008 integration point).
- [x] **Green**: wire palette entry and extend the spec 008 island bundle plan with the
      search keymap calling `core.buffer_replace_all`.

## 4. Real E2E, Review, Ship
- [x] `make check` green; IPC-level loop: search → click result → active buffer switches
      to the matched file with cursor set; replace-all visibly edits the active buffer and
      is undone in one step.
- [ ] Read-only AI review on the diff; fix critical/high findings.
- [ ] Update this checklist, commit, and push.
