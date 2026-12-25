# Tasks 011: v0.1.0 Polish and Release Window

**Spec:** [`specs/011-polish-release-window/spec.md`](./spec.md)

## 1. Dirty-close guards (TDD)
- [x] **Red**: bridge tests — closing a dirty buffer returns the confirm fragment (Save /
      Save As / Discard / Cancel), `force: true` closes, saving then closes, clean buffers
      close immediately, quit-with-dirty triggers the confirm loop.
- [x] **Green**: implement confirm flow in `src-tauri` (routes + fragments + Tauri
      close-requested bridge).

## 2. Session continuity (TDD)
- [x] **Red**: core tests for config serialization round-trip of workspace/buffer paths;
      bridge tests for startup restore ordering (missing files skipped with `brick:error`,
      remembered buffer active, empty config unchanged startup).
- [x] **Green**: extend `BrickUserConfig` + shell startup restore.

## 3. Interaction polish (TDD)
- [x] **Red**: markup/bridge tests — status bar cursor/file/language segments, menu
      accelerator hints and disabled states, Escape single-overlay close, Ctrl+F island
      search hookup, middle-click tab close with guard, aria-selected active tab.
- [x] **Green**: implement across `ui/index.html`, status fragments, and the island's
      StatusBar extension (spec 008 follow-up).

## 4. Release QA window
- [ ] Dogfood day executed; friction checklist appended below and triaged (fix now vs
      spec 012+ backlog).
- [ ] Every bug fixed during the window landed test-first; zero regressions in `make check`.
- [ ] Performance smoke recorded: island open ~1 MB file < 2 s interactive; workspace
      search over this repo < 1 s (numbers: ___).
- [ ] (appended during dogfood)

## 5. Release mechanics
- [ ] Bundling enabled; installable Linux artifact built and smoke-launched.
- [ ] `CHANGELOG.md` v0.1.0 entry written (specs 001–011 summary).
- [ ] ROADMAP status flipped to "v0.1.0 shipped"; tag `v0.1.0` cut from green `main` with
      CI green; all eleven task files show zero unchecked boxes.
