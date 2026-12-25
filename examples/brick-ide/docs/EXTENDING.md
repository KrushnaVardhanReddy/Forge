# Extending BrickIDE

BrickIDE is designed so anyone can build a **Brick**—whether they only know HTML/JS or want full Rust/WASM/native power. Every Brick plugs into the same **UI Slot Manager** and **Event & Command Bus**, governed by a `brick.toml` permission manifest.

---

## The 3-Tier Extension Model

### 1. UI-Only Bricks (HTML + HTMX + Alpine.js)
- **Best for**: Custom panels, dashboards, themes, checklists, or lightweight tools.
- **How it works**: Ship plain HTML/CSS/JS—zero compilation, no Rust or Node.js build step required.
- **Trade-off**: Runs in the UI layer; interacts with the workspace through core commands and the Event Bus.

### 2. WASM Bricks (`brick-sdk` → `.wasm`)
- **Best for**: 90% of plugins—File Explorer, Git status, AI chat, linters, formatters.
- **How it works**: Write logic in Rust (or any language targeting WASM) using `brick-sdk`, compile to a single `.wasm` binary, and render UI by returning HTML fragments for HTMX.
- **Why WASM**: Sandboxed by default, fast, and cross-platform (one binary runs on Linux, macOS, and Windows).

### 3. Sidecar / Native Process Bricks (JSON-RPC over stdio)
- **Best for**: Capabilities WASM cannot do directly—Terminal PTYs, Language Servers (LSP), or local LLM runners.
- **How it works**: BrickIDE spawns a local binary/process and communicates over `stdin`/`stdout` using JSON-RPC, bridging it to the Event Bus and UI slots.

---

## Anatomy of a Brick

A minimal Brick lives in `~/.brick/plugins/<name>/` and contains:

```text
my-brick/
├── brick.toml      # Metadata, UI slots, and requested permissions
├── plugin.wasm     # (Optional) Compiled WASM logic
└── ui/
    └── index.html  # (Optional) HTMX + Alpine.js UI fragment
```

### Example `brick.toml`

```toml
[brick]
id = "@community/my-brick"
version = "0.1.0"
tier = "wasm" # "ui" | "wasm" | "sidecar"

[ui]
slot = "LeftSidebar"

[permissions]
capabilities = ["fs:read", "events:subscribe"]
```

---

## Communicating via the Event Bus

Bricks never import or call each other directly. Instead, they publish and subscribe to events on the core Event Bus:

- **Emit**: An AI Agent Brick creates a file and emits `"workspace:file_created"`.
- **React**: The File Explorer and Git Bricks listen for `"workspace:file_created"` and refresh their slots independently.

---

## Contributor DX Goals

To keep building Bricks effortless:
- **`brick new <name>`**: Scaffold a working `brick.toml` + starter template in seconds.
- **Hot-Reload**: Editing `ui/index.html` or rebuilding `plugin.wasm` refreshes the target UI slot without restarting BrickIDE.

## 5. Trusted JS Islands (`[ui].island = true`)

A Tier 1 Brick can opt into `[ui].island = true` in `brick.toml` to mount a trusted, self-contained JavaScript island (e.g. `@official/editor-codemirror`):

- **Sanitization Exemption**: `SlotManager::mount_trusted` skips HTML sanitization for island fragments so `<script>` tags and custom DOM containers are preserved.
- **Offline Assets**: Island scripts (such as `ui/codemirror-bundle.js`) must be vendored locally with zero Node/bundler build steps.
- **Buffer Sync**: Editor islands communicate with core exclusively via `get_active_buffer` / `apply_buffer_edit` IPC and `brick:buffer-*` DOM events, using a `local_rev` guard to avoid echoing their own edits.
