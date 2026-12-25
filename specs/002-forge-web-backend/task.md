# Phase 2 Tasks: `002-forge-web-backend`

## Task 1: `crates/forge-db`
- [x] Author `specs/002-forge-web-backend/spec.md` and `task.md`
- [x] Add `crates/forge-db` to workspace `Cargo.toml`
- [x] Write failing unit tests for `open`, `migrate_dir` (idempotency & `_forge_migrations`), and queries
- [x] Implement `ForgeDb`, `DbError`, `open`, `migrate_dir`, `conn`
- [x] Verify `cargo test -j 4` and `cargo clippy -j 4 -- -D warnings`

## Task 2: `crates/forge-web` (Templates & HTMX)
- [x] Add `crates/forge-web` to workspace `Cargo.toml`
- [x] Implement `minijinja` template engine with auto-escaping and `HX-Request` partial rendering
- [x] Unit & integration tests

## Task 3: Hot Reload (`/__forge/dev.js` & `/__forge/events`)
- [x] Implement SSE reload broadcaster and dev-mode script injection in `forge-web`
- [x] Tests for SSE endpoint and script injection

## Task 4: Phase 2 E2E
- [x] End-to-end test of `forge-web` + `forge-db` serving HTML & HTMX partials
- [ ] Local AI Review & commit
