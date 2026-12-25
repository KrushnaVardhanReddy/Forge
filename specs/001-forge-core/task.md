# Phase 1 Tasks (`001-forge-core`)

- [ ] **Task 1: Workspace & `forge-config`**
  - [x] Author `specs/001-forge-core/spec.md` and `task.md`
  - [x] Create root `Cargo.toml` workspace with `crates/forge-config`
  - [x] Write unit tests in `crates/forge-config` (Red)
  - [x] Implement `ForgeConfig` types, parsing, defaults, and validation (Green)
  - [x] Verify `cargo test -j 4` and `cargo clippy -j 4 -- -D warnings`
  - [ ] Local AI Review & commit
- [ ] **Task 2: `forge-web` (axum router & static/HTMX serving)**
- [ ] **Task 3: `forge-core` (`tao` + `wry` WebView runtime, `forge://app/` protocol & Web target)**
  - [x] Update `specs/001-forge-core/spec.md` for `ForgeApp::run_web`, `bind_web_listener`, `serve_listener`, and `CoreError::Io`
  - [x] Write async TCP integration test `serves_web_requests_over_tcp` in `crates/forge-core/src/lib.rs` (Red)
  - [x] Implement `ForgeApp::run_web`, `bind_web_listener`, `serve_listener`, and `CoreError::Io` (Green)
  - [x] Verify `cargo test -j 4` and `cargo clippy -j 4 -- -D warnings`
  - [ ] Local AI Review & commit
- [ ] **Task 4: `forge-cli` (`forge create`, `forge dev`, `forge serve`)**
- [ ] **Task 5: Phase 1 E2E verification (Desktop & Web targets)**
