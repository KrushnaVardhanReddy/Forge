# Task 003: `forge-bridge`

- [x] Author `specs/003-forge-bridge/spec.md` and `specs/003-forge-bridge/task.md`
- [ ] Create `crates/forge-bridge/Cargo.toml`
- [ ] Implement `BridgeTarget`, `BridgeError`, `ForgeBridge` in `crates/forge-bridge/src/lib.rs`
- [ ] Add unit tests covering permission denied, web fallback, invalid payload, and valid desktop dispatch
- [ ] Run `cargo test -p forge-bridge -j 4` and `cargo clippy -p forge-bridge -j 4` (if standalone or via `--manifest-path`)
