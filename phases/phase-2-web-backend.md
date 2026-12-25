# Phase 2: Forge Web & Backend

**Goal:** Enable full backend-driven HTML-over-the-wire applications with `axum`, `minijinja`, HTMX, `libSQL / Turso`, and hot reload.

## Deliverables

1. **HTTP Router & HTMX Integration (`forge-web`)**
   - `axum`-based router usable both in-process (Desktop custom protocol) and over HTTP (Web).
   - Form parsing, CSRF protection, and safe HTML output escaping.
2. **Templating (`minijinja`)**
   - Server-rendered HTML pages and HTMX fragment partials.
3. **Database Layer (`forge-db` with `libSQL / Turso`)**
   - Local-first embedded `libsql` connection, schema migrations, and query helpers.
   - Optional Turso remote sync / embedded replica configuration.
4. **Hot Reload (`forge dev`)**
   - File watcher for HTML/CSS/templates + dev-only SSE/WebSocket reload script.

## Exit Criteria

- `hx-post` / `hx-get` form submission updates the DOM from a `libSQL`-backed Rust handler with zero developer-written JS.
- Editing an HTML/CSS file triggers automatic WebView/browser reload.
