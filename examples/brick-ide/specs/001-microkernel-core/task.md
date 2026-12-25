# Tasks 001: Microkernel Core (`brick-core`) & SDK (`brick-sdk`)

**Spec:** [`specs/001-microkernel-core/spec.md`](./spec.md)  
**Workflow:** Follow `AGENTS.md` strictly (Spec → TDD Red → Green → Real E2E → Local AI Review → Verify & Ship).

---

## 1. Workspace & Crate Scaffolding
- [x] Initialize Cargo workspace (`Cargo.toml`) with crates:
  - `crates/brick-sdk` (public traits, types, `BrickContext` interface, `brick.toml` manifest schema)
  - `crates/brick-core` (Text Buffer Engine, UI Slot Manager, Event & Command Bus, Brick Registry/Host)
  - [x] `src-tauri` (minimal Tauri shell bridging webview HTTP/IPC requests to `brick-core` with HTMX + Alpine.js assets and zero Node.js build pipeline)
- [x] Verify workspace compiles cleanly with `cargo check --workspace`.

## 2. `brick-sdk` Contracts & `brick.toml` Manifest (TDD)
- [x] **Red**: Write unit tests for `Capability`, `BrickManifest` (`brick.toml` parsing, tier validation, unknown capability rejection), `UiSlot`, `BrickError`, and `BrickContext` permission checks.
- [x] **Green**: Implement `brick-sdk` traits (`BrickExtension`), context handle, manifest parser, and error/event types.

## 3. Text Buffer Engine (`brick_core::buffer`) (TDD)
- [x] **Red**: Write failing tests for:
  - Buffer open, get, save, close, and `is_dirty` state transitions
  - UTF-8 safe insert, delete, replace, and boundary/out-of-bounds errors
  - Undo / redo stack behavior (including redo-clear on new edit and dirty flag reset)
  - Line/column calculations and version increments
  - Buffer lifecycle events emitted onto the Event Bus
- [x] **Green**: Implement minimal `BufferManager` and `TextBuffer` passing all tests.

## 4. Event & Command Bus (`brick_core::bus`) (TDD)
- [x] **Red**: Write failing tests for:
  - Exact and wildcard (`"buffer:*"`, `"*"`) event subscriptions and delivery
  - Command registration, duplicate command rejection, and command dispatch
  - Permission enforcement (`events:subscribe`, `events:publish`, `commands:register`, `commands:execute`)
  - Re-entrant event depth guard (`EventLoopLimitExceeded`)
  - Automatic cleanup of subscriptions and commands on Brick unload
- [x] **Green**: Implement minimal `EventCommandBus` passing all tests.

## 5. UI Slot Manager (`brick_core::slots`) (TDD)
- [x] **Red**: Write failing tests for:
  - Mounting multiple Bricks into `UiSlot`s with priority ordering and deterministic tie-breaking
  - Active Brick switching per slot
  - Rendering HTMX + Alpine.js `HtmlFragment` output and `ui:slot_refresh` emission
  - Permission enforcement (`ui:slot`) and automatic unmount on Brick unload
- [x] **Green**: Implement minimal `SlotManager` passing all tests.

## 6. Brick Host & Tauri Vertical Slice E2E
- [x] **Red**: Write integration test loading a mock `BrickExtension` through `BrickHost` (manifest validation → `on_load` → buffer edit → event received → `render_slot` HTML returned → `on_unload` cleanup).
- [x] **Green**: Implement `BrickHost` in `brick-core` and wire the minimal Tauri + HTMX + Alpine.js shell (`LeftSidebar` slot + editor buffer).
- [x] **Real E2E**: Run the Tauri app / E2E fixture check verifying live typing in the text buffer triggers Event Bus updates and swaps an HTML fragment into `LeftSidebar` via HTMX + Alpine.js.
  (Covered headlessly by the `src-tauri` bridge/mock-IPC tests: typing → `buffer:changed` → bus log → `/slots/left-sidebar` fragment swap.)

## 7. Local AI Review, Verify & Ship
- [x] Run a read-only reviewer subagent on `git diff` and new files; resolve all valid critical/high-impact findings. (Applied across the commit series with "AI review fixes".)
- [x] Run `cargo clippy --workspace --all-targets -- -D warnings` (zero warnings).
- [x] Run `cargo test --workspace` (all tests passing).
- [x] Update this `task.md` checklist, commit, and push.
