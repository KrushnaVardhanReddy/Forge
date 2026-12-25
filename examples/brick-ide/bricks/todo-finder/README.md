# `@official/todo-finder` (Tier 2 WASM Brick)

Sandboxed WASM TODO/FIXME Finder Brick compiled to `plugin.wasm` (`wasm32-unknown-unknown`).

## Capabilities
- `fs:read` — scans workspace text files (`TODO:` / `FIXME:`) up to bounded depth and file count
- `buffer:read` — inspects the active editor buffer for unsaved `TODO:` / `FIXME:` markers
- `events:subscribe` — listens for `buffer:saved` and `workspace:*`
- `commands:register` — registers `todo_finder.scan` and `todo_finder.open`
- `commands:execute` — dispatches `core.open_file` from clickable file links
- `ui:slot` — renders grouped matches into `RightSidebar` (or user-assigned slot)

## Build
```sh
cargo build --target wasm32-unknown-unknown --release
cp target/wasm32-unknown-unknown/release/brick_todo_finder.wasm plugin.wasm
```
