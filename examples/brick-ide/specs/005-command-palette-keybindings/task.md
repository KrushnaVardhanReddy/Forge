# Tasks 005: Core Command Palette and Keybindings

**Spec:** [`specs/005-command-palette-keybindings/spec.md`](./spec.md)

## 1. Core bus introspection (TDD)
- [x] **Red**: `crates/brick-core/tests/bus_tests.rs` + `host_tests.rs` —
      `registered_commands()` returns core + brick commands with owners, sorted,
      no duplicates after load/unload cycles.
- [x] **Green**: implement `CommandInfo` + accessor on the bus.

## 2. Shell palette routes (TDD)
- [x] **Red**: `src-tauri/tests/bridge_tests.rs` — `/palette` fragment lists core and
      brick commands with `hx-post="/commands/<name>"`; `/palette/close` returns empty;
      dispatch failure renders the error fragment.
- [x] **Green**: implement routes + fragment rendering in `state.rs`.

## 3. Shell chrome (TDD)
- [x] **Red**: markup test requires palette host wiring, `/palette` + `/palette/close`
      routes, Ctrl+P/Ctrl+S/Ctrl+O/Ctrl+W/Ctrl+Z handlers, and Escape-close.
- [x] **Green**: implement keybindings + palette open/close + single-overlay rule in
      `ui/index.html`.

## 4. Real E2E, Review, Ship
- [x] `make check` green; IPC test loads a brick with a registered command and asserts
      it appears in `/palette` and dispatches successfully through the palette route.
- [x] Read-only AI review on the diff; fix critical/high findings.
- [x] Update this checklist, commit, and push.
