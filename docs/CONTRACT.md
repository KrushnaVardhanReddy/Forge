# Forge Architecture Contract

Canonical interface contract for all Forge crates, phases, and subagents.

---

## 1. Workspace Crate Layout

```text
crates/
├── forge-config/   # forge.config.toml parsing & validation
├── forge-core/     # tao + wry WebView runtime, forge://app/ custom protocol
├── forge-web/      # axum router, minijinja templates, HTMX helpers
├── forge-db/       # libSQL / Turso client & migrations
├── forge-bridge/   # capability-gated native OS APIs + Web fallbacks
├── forge-mcp/      # MCP server & dev-mode UI/log/DB inspection
└── forge-cli/      # forge create/dev/serve/test/doctor/package
```

---

## 2. Transport & Template Contract

- **Desktop (and future Mobile):** WebView loads `forge://app/` and routes requests **in-process** to the app's `axum::Router` via `tower::ServiceExt::oneshot`. No TCP port is required.
- **Web (`forge serve`):** Serves the exact same `axum::Router` over standard HTTP.
- **Templates (`minijinja` + HTMX):**
  - Standard request: render full HTML page (`index.html` / layout).
  - Request with `HX-Request: true` header: render HTML fragment partial only.
  - All HTML output must be auto-escaped by default.

---

## 3. `forge.config.toml` Schema

```toml
[app]
name = "my-forge-app"
version = "0.1.0"

[window]
title = "My Forge App"
width = 1024
height = 768

[web]
host = "127.0.0.1"
port = 3000

[database]
path = "data/app.db"
# Optional Turso remote sync:
# sync_url = "libsql://..."

[permissions]
dialogs = false
notifications = false
filesystem = []
```

---

## 4. `Forge Bridge` IPC Contract

- **Frontend call:** `window.__forge.invoke(capability, payload)` → `Promise<Result>`
- **Backend trait:** `ForgeBridge::invoke(capability: &str, payload: Value) -> Result<Value, BridgeError>`
- **Security:** Every capability must be explicitly enabled in `[permissions]` (`forge.config.toml`). Unauthorized calls return `BridgeError::PermissionDenied`.
- **Web fallback:** When running via `forge serve`, unsupported native capabilities fall back to browser APIs or return `BridgeError::UnsupportedOnWeb`.

---

## 5. Dev-Mode Inspection & MCP Contract

- In `forge dev`, `forge-web` injects `/__forge/dev.js` and exposes `/__forge/events` (SSE) for:
  - Hot reload on HTML/CSS/template changes.
  - Streaming `console.*`, `window.onerror`, `htmx:responseError`, and DOM snapshots to `forge-mcp`.
- `forge-mcp` exposes read/write-separated tools for runtime lifecycle, UI inspection, logs, and `libSQL` schema/queries.
