# Spec 005: Testing, Diagnostics & Packaging (`forge doctor`, `forge test`, `forge build`, `forge package`)

## Overview
Phase 5 adds developer ergonomics, diagnostics, testing, and packaging commands to `forge-cli`:
- `forge doctor` — Checks `forge.config.toml` validity, `rustc`/`cargo` availability, and host WebView/display environment on Linux, returning structured `[OK]` / `[WARN]` / `[ERR]` lines.
- `forge test` — Runs `cargo test -j 4` in the project directory.
- `forge build` — Validates `forge.config.toml`, copies `src/frontend/` assets into `dist/<target>/`, and reports the output path.
- `forge package` — Validates `forge.config.toml`, copies `src/frontend/` assets into `dist/<target>/`, and reports the output path.

## CLI Interface
In `Commands` (`crates/forge-cli/src/main.rs`):
- `Commands::Doctor`
- `Commands::Test`
- `Commands::Build { #[arg(long, default_value = "default")] target: String }`
- `Commands::Package { #[arg(long, default_value = "default")] target: String }`

## Behavior & Contracts

### `forge doctor`
Runs a set of diagnostic checks on a project directory (`cwd`):
1. **Config check**: Reads and parses `forge.config.toml` using `ForgeConfig::from_file`.
   - Valid -> `[OK] forge.config.toml is valid (<app.name> v<app.version>)`
   - Missing or invalid -> `[ERR] forge.config.toml: <error>`
2. **Rust toolchain check**: Checks `rustc --version` and `cargo --version`.
   - Available -> `[OK] rustc: <version>` / `[OK] cargo: <version>`
   - Unavailable -> `[ERR] rustc not found` / `[ERR] cargo not found`
3. **Display / WebView environment check (Linux)**:
   - Checks `DISPLAY` or `WAYLAND_DISPLAY` environment variables.
   - If set -> `[OK] Display server detected (<var>)`
   - If unset -> `[WARN] No DISPLAY or WAYLAND_DISPLAY set; desktop mode requires a display server`
- Exits with non-zero status if any `[ERR]` is reported.

### `forge test`
- Runs `cargo test -j 4` in `cwd` with inherited stdio.
- Exits with the child process exit code.

### `forge build` & `forge package`
- Validates `forge.config.toml` in `cwd` via `ForgeConfig::from_file`.
- Checks that `src/frontend/` exists.
- Recursively copies `src/frontend/` into `dist/<target>/frontend/` (creating `dist/<target>/` if needed).
- Reports the output path (`dist/<target>`).

## Edge Cases
- `forge.config.toml` missing or malformed -> returns error, does not create `dist/<target>/`.
- `src/frontend/` missing -> returns error.
- Empty `target` string -> defaults to `"default"` or returns error if explicitly empty.
