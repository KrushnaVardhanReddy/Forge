# Spec 004: `forge-mcp` — Forge MCP Server & Dev-Mode Inspection

## 1. Purpose

`crates/forge-mcp` implements the Model Context Protocol (MCP) server for Forge applications. It exposes read/write-separated tools for runtime lifecycle status, buffered debug logs, WebView console/error events, and `libSQL` database schema and query inspection.

## 2. Types & Contracts

### `McpToolKind`

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpToolKind {
    ReadOnly,
    Write,
}
```

### `McpToolInfo`

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpToolInfo {
    pub name: String,
    pub description: String,
    pub kind: McpToolKind,
}
```

### `McpError`

```rust
#[derive(Debug, Error)]
pub enum McpError {
    #[error("unknown tool: {0}")]
    UnknownTool(String),
    #[error("invalid params: {0}")]
    InvalidParams(String),
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("execution failed: {0}")]
    ExecutionFailed(String),
}
```

### `ForgeMcpServer`

- `ForgeMcpServer::new(db: Option<Arc<ForgeDb>>, allow_writes: bool) -> Self`
- `push_log(&self, line: impl Into<String>)`
- `push_console_event(&self, event: serde_json::Value)`
- `list_tools(&self) -> Vec<McpToolInfo>`
- `async fn call_tool(&self, name: &str, params: serde_json::Value) -> Result<serde_json::Value, McpError>`

## 3. Core Tools

1. **`forge.runtime.status`** (`ReadOnly`)
   - Returns runtime status JSON (`status`, `mcp_version`, `db_connected`, `allow_writes`).
2. **`forge.debug.logs`** (`ReadOnly`)
   - Returns buffered log lines (`{ "logs": [...] }`). Supports optional `limit: usize` parameter.
3. **`forge.ui.console`** (`ReadOnly`)
   - Returns buffered WebView console/error events (`{ "events": [...] }`). Supports optional `limit: usize` parameter.
4. **`forge.database.schema`** (`ReadOnly`)
   - Queries `sqlite_master` on `ForgeDb` for tables, indexes, views, and triggers.
   - Returns `ExecutionFailed` if no database is attached.
5. **`forge.database.query`** (`ReadOnly` for `SELECT`/`PRAGMA`/`EXPLAIN`, `Write` for mutations)
   - Expects `{ "sql": "..." }`. Returns `InvalidParams` if `sql` is missing or empty.
   - Returns `PermissionDenied` if `sql` is a mutation and `allow_writes == false`.
   - Executes read queries and returns `{ "rows": [...] }`, or executes write statements and returns `{ "rows_affected": u64 }`.
