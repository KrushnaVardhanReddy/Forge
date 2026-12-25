# Spec 007: Forge Studio (`crates/forge-studio`)

## Overview
`forge-studio` is the Forge Studio GUI/Web application dogfooded on Forge's own HTML + HTMX + Axum architecture. It inspects a running Forge project via `ForgeMcpServer` and can be served over HTTP or in-process via `forge://app/` (`forge_core::dispatch_protocol_request`).

## State & Router
- `StudioState`:
  - `mcp: Arc<ForgeMcpServer>`
  - `project_name: String`
  - Derives `Clone`.
- `pub fn studio_router(state: StudioState) -> axum::Router`:
  - `GET /`: Returns HTML + HTMX dashboard (`text/html; charset=utf-8`) with title `Forge Studio`, displays `project_name`, and includes HTMX polling/buttons (`hx-get="/api/status"`, `hx-get="/api/logs"`).
  - `GET /api/status`: Calls `mcp.call_tool("forge.runtime.status", json!({}))` and renders an HTML fragment (`text/html; charset=utf-8`) showing runtime status, MCP version, `db_connected`, and `allow_writes`. Returns `500 Internal Server Error` if the MCP call fails.
  - `GET /api/logs`: Calls `mcp.call_tool("forge.debug.logs", json!({ "limit": 20 }))` and renders an HTML fragment (`text/html; charset=utf-8`) listing recent log entries (or a placeholder when empty). Returns `500 Internal Server Error` if the MCP call fails.

## Security & HTML Escaping
- Project name and dynamic log/status strings rendered into HTML must be escaped (`&`, `<`, `>`, `"`, `'`) to prevent XSS.

## Testing
- Unit tests in `crates/forge-studio/src/lib.rs` covering `GET /`, `GET /api/status`, and `GET /api/logs`.
- E2E test in `crates/forge-studio/tests/e2e_studio.rs` verifying `GET /` and `GET /api/logs` via `forge_core::dispatch_protocol_request` with `forge://app/` URIs.
