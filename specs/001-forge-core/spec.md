# Specification: 001-forge-core (`forge-config` & Phase 1 Core)

## 1. Overview

Phase 1 establishes the Forge workspace and core runtime:
- `forge-config`: Parsing, defaults, and validation for `forge.config.toml`.
- `forge-core`: Cross-platform Desktop WebView runtime (`tao` + `wry`) with `forge://app/` custom protocol.
- `forge-web`: `axum` HTTP server / router for Web (`forge serve`) and in-process Desktop routing.
- `forge-cli`: `forge create`, `forge dev`, and `forge serve` commands.

This spec details the `forge-config` crate (Task 1) and outlines the Phase 1 core contract.

---

## 2. `forge.config.toml` Schema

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

## 3. Data Types & Defaults

- **`ForgeConfig`**:
  - `app: AppConfig` (required `[app]` table)
  - `window: WindowConfig` (optional `[window]` table, defaults applied)
  - `web: WebConfig` (optional `[web]` table, defaults applied)
  - `database: DatabaseConfig` (optional `[database]` table, defaults applied)
  - `permissions: PermissionsConfig` (optional `[permissions]` table, defaults applied)

- **`AppConfig`**:
  - `name: String` (required, non-empty after trimming)
  - `version: String` (required, non-empty after trimming)

- **`WindowConfig`**:
  - `title: String` (default: `"Forge App"`)
  - `width: u32` (default: `1024`, must be `> 0`)
  - `height: u32` (default: `768`, must be `> 0`)

- **`WebConfig`**:
  - `host: String` (default: `"127.0.0.1"`, non-empty)
  - `port: u16` (default: `3000`, must be `> 0`)

- **`DatabaseConfig`**:
  - `path: String` (default: `"data/app.db"`, non-empty)
  - `sync_url: Option<String>` (default: `None`)

- **`PermissionsConfig`**:
  - `dialogs: bool` (default: `false`)
  - `notifications: bool` (default: `false`)
  - `filesystem: Vec<String>` (default: `[]`)

---

## 4. Public API (`forge-config`)

- `ForgeConfig::from_str(toml_str: &str) -> Result<ForgeConfig, ConfigError>`
- `ForgeConfig::from_file(path: impl AsRef<Path>) -> Result<ForgeConfig, ConfigError>`
- `ForgeConfig::validate(&self) -> Result<(), ConfigError>`

---

## 5. Validation Rules & Error Cases (`ConfigError`)

- `ConfigError::Io(std::io::Error)` — Failed to read config file.
- `ConfigError::Parse(toml::de::Error)` — Invalid TOML syntax or missing required `[app]` fields (`name`, `version`).
- `ConfigError::Validation(String)` — Semantic validation failure:
  - `app.name` is empty or whitespace-only.
  - `app.version` is empty or whitespace-only.
  - `window.width == 0` or `window.height == 0`.
  - `web.host` is empty or whitespace-only.
  - `web.port == 0`.
  - `database.path` is empty or whitespace-only.

---

## 6. Public API (`forge-core`)

- **`ForgeApp`**:
  - `ForgeApp::new(config: ForgeConfig, router: axum::Router) -> Self`
  - `config(&self) -> &ForgeConfig`
  - `router(&self) -> &axum::Router`
  - `pub async fn run_web(self) -> Result<(), CoreError>`: Binds a `tokio::net::TcpListener` to `format!("{}:{}", self.config.web.host, self.config.web.port)` and serves `self.router` via `axum::serve`.
  - `pub async fn bind_web_listener(addr: &str) -> Result<tokio::net::TcpListener, CoreError>`: Binds a TCP listener to the given address.
  - `pub async fn serve_listener(listener: tokio::net::TcpListener, router: axum::Router) -> Result<(), CoreError>`: Serves the `axum::Router` on the bound listener via `axum::serve`.
- **`CoreError`**:
  - `CoreError::InvalidUri(String)`
  - `CoreError::Dispatch(String)`
  - `CoreError::WebView(String)`
  - `CoreError::Io(#[from] std::io::Error)`
- **`dispatch_protocol_request`**:
  - `pub async fn dispatch_protocol_request(router: axum::Router, request: http::Request<Vec<u8>>) -> Result<http::Response<Vec<u8>>, CoreError>`
  - Maps `forge://app/...` URIs to relative paths (`/...`), preserving HTTP method, headers (e.g. `HX-Request`), query string, and body, and dispatches in-process via `tower::ServiceExt::oneshot`.
  - Returns `http::Response<Vec<u8>>` (including `404 Not Found` for unknown routes).
- **`DesktopOptions`**:
  - `pub struct DesktopOptions { pub devtools: bool, pub inspect: bool, pub verbose: bool }` (derives `Debug, Clone, Copy, Default, PartialEq, Eq`).
- **`run_desktop(app: ForgeApp) -> Result<(), CoreError>`**:
  - Calls `run_desktop_with_options(app, DesktopOptions::default())`.
- **`run_desktop_with_options(app: ForgeApp, options: DesktopOptions) -> Result<(), CoreError>`**:
  - Launches a `tao` event loop and `wry` WebView configured from `app.config().window`, registering the `forge` custom protocol (`forge://app/`) to dispatch requests in-process to `app.router()`.
  - Enables WebView devtools when `options.devtools` is `true` via `.with_devtools(options.devtools)`.
  - Opens the WebView devtools inspector on startup when `options.inspect` is `true` via `webview.open_devtools()`.
  - Logs `[forge-core]` protocol requests, responses, and errors to stderr when `options.verbose` is `true`.

---

## 7. CLI (`forge-cli`)

Binary name: `forge` (in `crates/forge-cli`).

### Commands
- **`forge create <name>`**:
  - Scaffolds a new Forge project in `./<name>/`.
  - Fails cleanly with an error if the target directory `./<name>` already exists.
  - Creates:
    - `forge.config.toml` (with `[app] name = "<name>"`, `version = "0.1.0"`, `[window]`, `[web]`, `[database]`, `[permissions]`)
    - `src/frontend/index.html` (starter HTML + HTMX page)
    - `src/frontend/style.css` (starter stylesheet)
- **`forge dev [--verbose | -v] [--inspect | -i]`**:
  - Loads `forge.config.toml` from the current working directory.
  - Builds the static asset `axum::Router` serving `src/frontend/` (`/` -> `index.html`, `/<path>` -> matching file in `src/frontend/`, `404 Not Found` for missing files).
  - Launches the desktop runtime via `forge_core::run_desktop_with_options(ForgeApp::new(config, router), DesktopOptions { devtools: true, inspect, verbose })`.
- **`forge serve`**:
  - Loads `forge.config.toml` from the current working directory.
  - Builds the same static asset `axum::Router` serving `src/frontend/`.
  - Starts the web server via `ForgeApp::new(config, router).run_web().await`.


---

## 7. Cargo Feature Flags (`forge-core`)

`forge-core` exposes `desktop` and `web` Cargo features, both enabled by default:
- `default = ["desktop", "web"]`
- `desktop = ["dep:tao", "dep:wry", "tokio/rt-multi-thread"]`
  - Gates `DesktopOptions`, `run_desktop`, `run_desktop_with_options`, `CoreError::WebView`, and desktop unit tests.
- `web = ["tokio/net"]`
  - Gates `ForgeApp::bind_web_listener`, `ForgeApp::serve_listener`, `ForgeApp::run_web`, `CoreError::Io`, and web unit tests.
