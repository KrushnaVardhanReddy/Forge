# Task 004: `forge-mcp`

- [x] Author `specs/004-forge-mcp/spec.md` and `task.md`
- [x] Create `crates/forge-mcp/Cargo.toml`
- [x] Implement `McpToolKind`, `McpToolInfo`, `McpError`, and `ForgeMcpServer` in `crates/forge-mcp/src/lib.rs`
- [x] Add unit tests (`list_tools`, `runtime.status`, `debug.logs`, `ui.console`, `database.schema`, `unknown_tool`)
- [ ] Run `cargo test -p forge-mcp -j 4` and `cargo clippy -p forge-mcp -j 4` (once added to workspace `Cargo.toml` by coordinator)
