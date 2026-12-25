# `@official/file-explorer` (Tier 2 WASM Brick)

Sandboxed WASM File Explorer Brick compiled to `plugin.wasm` (`wasm32-unknown-unknown`).

## Capabilities
- `fs:read` — lists workspace-jailed directory entries via `fs_list_dir(".")`
- `events:subscribe` — listens for `workspace:*` and `buffer:saved`
- `events:publish` — emits `file_explorer:file_selected` when opening a file
- `commands:register` — registers `file_explorer.refresh` and `file_explorer.open`
- `commands:execute` — dispatches `core.open_file` to load selected files into the editor buffer
- `ui:slot` — renders the HTMX file tree into `LeftSidebar` (or user-assigned slot)

## Build
```sh
cargo build --target wasm32-unknown-unknown --release
cp target/wasm32-unknown-unknown/release/brick_file_explorer.wasm plugin.wasm
```
