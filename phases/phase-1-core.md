# Phase 1: Forge Core

**Goal:** Build the minimal Rust native runtime that opens an OS WebView, serves static HTML/CSS/HTMX assets, and supports both Desktop (custom protocol) and Web (`forge serve`) targets.

## Deliverables

1. **Workspace & CLI Skeleton (`forge-cli`, `forge-core`)**
   - `forge create <name>` — scaffolds a minimal project (`forge.config.toml`, `src/frontend/index.html`, `src/main.rs`).
   - `forge dev` — launches the application in development mode.
   - `forge serve` — runs the app as a standard HTTP web server.
2. **Cross-Platform WebView Runtime (`tao` + `wry`)**
   - Window creation, title, size, and lifecycle events (close, resize).
   - Custom protocol handler (`forge://app/...`) for serving embedded/local assets without binding a public TCP port.
3. **Configuration (`forge.config.toml`)**
   - App metadata, window defaults, and target settings.

## Exit Criteria

- `cargo test` and `cargo clippy` pass with zero warnings.
- A sample app launches on Desktop (OS WebView) and Web (`forge serve`) from the same HTML/CSS/HTMX source.
