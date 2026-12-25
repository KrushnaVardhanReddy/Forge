# Forge Todo Example

A minimal **HTML + HTMX + Rust + libSQL** application built with Forge (**5.0 MB** stripped LTO release binary with `desktop`-only features).

## Running

```bash
# Desktop mode
cargo run --release -j 4
```

## Optional `forge-mcp` Feature

`forge-mcp` is enabled by default via the `mcp` Cargo feature (`default = ["mcp"]` in `Cargo.toml`), which exposes `GET /__forge/mcp/logs` and logs `404` fallback requests.

```bash
# With forge-mcp (default)
cargo run -j 4

# Without forge-mcp
cargo run -j 4 --no-default-features
```

## How AI Agents Code, Find Bugs, and Fix Them in Forge

1. **Code:** The AI generates standard HTML/HTMX (`src/frontend/index.html`) and Rust `axum` handlers (`src/main.rs`) backed by `libSQL` (`forge-db`) and `minijinja` (`forge-web`).
2. **Find Bugs:** Instead of guessing from compilation alone, the AI uses `forge-mcp`:
   - **UI / HTMX mistake** (e.g. `hx-post="/wrong-endpoint"`): `axum` returns `404`, HTMX fires `htmx:responseError`, and `forge.ui.console` + `forge.debug.logs` surface the exact mismatched route.
   - **Database mistake** (e.g. querying a missing table): `forge.database.schema` and `forge.database.query` surface the exact `libSQL` error.
3. **Fix & Verify:** The AI fixes the route or SQL, re-runs `cargo test -j 4`, and verifies the live response.
