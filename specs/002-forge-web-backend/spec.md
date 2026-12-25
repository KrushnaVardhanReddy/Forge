# Spec 002: Forge Web Backend (`forge-db` & `forge-web`)

## 1. Overview

Phase 2 implements the local-first database layer (`forge-db`) and the HTML-first web/template backend (`forge-web`) with HTMX partial rendering and dev-mode hot reload.

## 2. `forge-db` (`crates/forge-db`)

### Purpose
Provide a local-first `libSQL` / Turso client and idempotent SQL migration runner configured via `forge_config::DatabaseConfig`.

### Public API
- `DbError` (`thiserror::Error`):
  - `Libsql(#[from] libsql::Error)`
  - `Io(#[from] std::io::Error)`
  - `Migration { name: String, source: libsql::Error }`
- `ForgeDb`:
  - `pub async fn open(config: &DatabaseConfig) -> Result<Self, DbError>`
    - If `config.path == ":memory:"`, opens an in-memory `libsql::Builder::new_local(":memory:")` database.
    - Otherwise, ensures parent directory exists (if any) and opens a local `libsql::Builder::new_local(&config.path)` database.
    - (Future: `sync_url` remote replica support when configured.)
  - `pub fn conn(&self) -> Result<libsql::Connection, DbError>`
    - Returns a new `libsql::Connection` from the underlying `libsql::Database`.
  - `pub async fn migrate_dir(&self, dir: impl AsRef<Path>) -> Result<Vec<String>, DbError>`
    - Creates `_forge_migrations (name TEXT PRIMARY KEY, applied_at TEXT NOT NULL DEFAULT (datetime('now')))` if it does not exist.
    - If `dir` does not exist, returns `Ok(vec![])`.
    - Reads `*.sql` files in `dir`, sorted lexicographically by filename.
    - Skips migrations already recorded in `_forge_migrations`.
    - Executes each pending migration via `execute_batch` and records its filename in `_forge_migrations`.
    - Returns the list of newly applied migration filenames.

## 3. `forge-web` (`crates/forge-web`)

### Purpose
Provide an `axum` router, `minijinja` template engine with auto-escaping, HTMX `HX-Request` partial rendering, and dev-mode hot reload (`/ __forge/dev.js` and `/__forge/events` SSE).

### Contract
- Standard requests render full HTML pages; `HX-Request: true` requests render HTML fragment partials.
- `minijinja` auto-escaping is enabled by default for `.html` templates.
- `forge dev` injects `/__forge/dev.js` and streams reload events over `/__forge/events` (SSE) when templates/static assets change.

## 4. Phase 2 E2E
- Verify `forge-db` + `forge-web` integration with a real `axum::Router` serving full pages and HTMX partials backed by `libSQL`.
