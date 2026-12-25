use std::sync::Arc;

use forge_db::ForgeDb;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;
use tokio::sync::Mutex;

/// Classification of an MCP tool's side-effect profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpToolKind {
    ReadOnly,
    Write,
}

/// Metadata describing an exposed MCP tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpToolInfo {
    pub name: String,
    pub description: String,
    pub kind: McpToolKind,
}

/// Errors returned by `ForgeMcpServer::call_tool`.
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

/// Forge MCP server exposing runtime, log, UI console, and database inspection tools.
pub struct ForgeMcpServer {
    db: Option<Arc<ForgeDb>>,
    allow_writes: bool,
    logs: Arc<Mutex<Vec<String>>>,
    console_events: Arc<Mutex<Vec<Value>>>,
}

impl ForgeMcpServer {
    /// Create a new `ForgeMcpServer` with an optional `ForgeDb` handle and write-permission flag.
    pub fn new(db: Option<Arc<ForgeDb>>, allow_writes: bool) -> Self {
        Self {
            db,
            allow_writes,
            logs: Arc::new(Mutex::new(Vec::new())),
            console_events: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Append a log line to the in-memory debug log buffer.
    pub async fn push_log(&self, line: impl Into<String>) {
        self.logs.lock().await.push(line.into());
    }

    /// Append a WebView console or error event to the in-memory UI console buffer.
    pub async fn push_console_event(&self, event: Value) {
        self.console_events.lock().await.push(event);
    }

    /// List all tools exposed by this MCP server.
    pub fn list_tools(&self) -> Vec<McpToolInfo> {
        vec![
            McpToolInfo {
                name: "forge.runtime.status".to_string(),
                description: "Return Forge runtime status and capabilities".to_string(),
                kind: McpToolKind::ReadOnly,
            },
            McpToolInfo {
                name: "forge.debug.logs".to_string(),
                description: "Return buffered debug log lines".to_string(),
                kind: McpToolKind::ReadOnly,
            },
            McpToolInfo {
                name: "forge.ui.console".to_string(),
                description: "Return buffered WebView console and error events".to_string(),
                kind: McpToolKind::ReadOnly,
            },
            McpToolInfo {
                name: "forge.database.schema".to_string(),
                description: "Inspect libSQL schema objects from sqlite_master".to_string(),
                kind: McpToolKind::ReadOnly,
            },
            McpToolInfo {
                name: "forge.database.query".to_string(),
                description: "Execute a SQL query against ForgeDb (ReadOnly for SELECT, Write for mutations)".to_string(),
                kind: McpToolKind::Write,
            },
        ]
    }

    /// Dispatch an MCP tool call by name with JSON parameters.
    pub async fn call_tool(&self, name: &str, params: Value) -> Result<Value, McpError> {
        match name {
            "forge.runtime.status" => Ok(json!({
                "status": "running",
                "mcp_version": "0.1.0",
                "db_connected": self.db.is_some(),
                "allow_writes": self.allow_writes,
            })),
            "forge.debug.logs" => {
                let limit = extract_limit(&params)?;
                let logs = self.logs.lock().await;
                let slice = tail_slice(&logs, limit);
                Ok(json!({ "logs": slice }))
            }
            "forge.ui.console" => {
                let limit = extract_limit(&params)?;
                let events = self.console_events.lock().await;
                let slice = tail_slice(&events, limit);
                Ok(json!({ "events": slice }))
            }
            "forge.database.schema" => self.database_schema().await,
            "forge.database.query" => self.database_query(&params).await,
            other => Err(McpError::UnknownTool(other.to_string())),
        }
    }

    async fn database_schema(&self) -> Result<Value, McpError> {
        let db = self
            .db
            .as_ref()
            .ok_or_else(|| McpError::ExecutionFailed("database not connected".to_string()))?;
        let conn = db
            .conn()
            .map_err(|e| McpError::ExecutionFailed(e.to_string()))?;
        let mut rows = conn
            .query(
                "SELECT type, name, sql FROM sqlite_master WHERE type IN ('table', 'index', 'view', 'trigger') ORDER BY name",
                (),
            )
            .await
            .map_err(|e| McpError::ExecutionFailed(e.to_string()))?;

        let mut objects = Vec::new();
        while let Some(row) = rows
            .next()
            .await
            .map_err(|e| McpError::ExecutionFailed(e.to_string()))?
        {
            let obj_type: String = row
                .get(0)
                .map_err(|e| McpError::ExecutionFailed(e.to_string()))?;
            let obj_name: String = row
                .get(1)
                .map_err(|e| McpError::ExecutionFailed(e.to_string()))?;
            let obj_sql: Option<String> = row
                .get(2)
                .map_err(|e| McpError::ExecutionFailed(e.to_string()))?;
            objects.push(json!({
                "type": obj_type,
                "name": obj_name,
                "sql": obj_sql,
            }));
        }

        Ok(json!({ "objects": objects }))
    }

    async fn database_query(&self, params: &Value) -> Result<Value, McpError> {
        let sql = params
            .get("sql")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| McpError::InvalidParams("missing non-empty 'sql' string".to_string()))?;

        let is_read = is_read_only_sql(sql);
        if !is_read && !self.allow_writes {
            return Err(McpError::PermissionDenied(
                "write queries are disabled".to_string(),
            ));
        }

        let db = self
            .db
            .as_ref()
            .ok_or_else(|| McpError::ExecutionFailed("database not connected".to_string()))?;
        let conn = db
            .conn()
            .map_err(|e| McpError::ExecutionFailed(e.to_string()))?;

        if is_read {
            let mut rows = conn
                .query(sql, ())
                .await
                .map_err(|e| McpError::ExecutionFailed(e.to_string()))?;
            let col_count = rows.column_count();
            let mut result_rows = Vec::new();
            while let Some(row) = rows
                .next()
                .await
                .map_err(|e| McpError::ExecutionFailed(e.to_string()))?
            {
                let mut obj = serde_json::Map::new();
                for idx in 0..col_count {
                    let col_name = rows
                        .column_name(idx)
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| format!("col_{idx}"));
                    let val = libsql_value_to_json(
                        row.get_value(idx)
                            .map_err(|e| McpError::ExecutionFailed(e.to_string()))?,
                    );
                    obj.insert(col_name, val);
                }
                result_rows.push(Value::Object(obj));
            }
            Ok(json!({ "rows": result_rows }))
        } else {
            let affected = conn
                .execute(sql, ())
                .await
                .map_err(|e| McpError::ExecutionFailed(e.to_string()))?;
            Ok(json!({ "rows_affected": affected }))
        }
    }
}

fn extract_limit(params: &Value) -> Result<Option<usize>, McpError> {
    match params.get("limit") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .map(|n| Some(n as usize))
            .ok_or_else(|| McpError::InvalidParams("'limit' must be a non-negative integer".to_string())),
    }
}

fn tail_slice<T: Clone>(items: &[T], limit: Option<usize>) -> Vec<T> {
    match limit {
        Some(n) if n < items.len() => items[items.len() - n..].to_vec(),
        _ => items.to_vec(),
    }
}

fn is_read_only_sql(sql: &str) -> bool {
    let upper = sql.trim_start().to_ascii_uppercase();
    upper.starts_with("SELECT") || upper.starts_with("PRAGMA") || upper.starts_with("EXPLAIN")
}

fn libsql_value_to_json(val: libsql::Value) -> Value {
    match val {
        libsql::Value::Null => Value::Null,
        libsql::Value::Integer(i) => json!(i),
        libsql::Value::Real(f) => json!(f),
        libsql::Value::Text(s) => Value::String(s),
        libsql::Value::Blob(b) => json!(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forge_config::DatabaseConfig;

    #[test]
    fn list_tools_returns_core_tools() {
        let server = ForgeMcpServer::new(None, false);
        let tools = server.list_tools();
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"forge.runtime.status"));
        assert!(names.contains(&"forge.debug.logs"));
        assert!(names.contains(&"forge.ui.console"));
        assert!(names.contains(&"forge.database.schema"));
        assert!(names.contains(&"forge.database.query"));
    }

    #[tokio::test]
    async fn runtime_status_reports_running() {
        let server = ForgeMcpServer::new(None, false);
        let res = server
            .call_tool("forge.runtime.status", json!({}))
            .await
            .expect("runtime.status");
        assert_eq!(res["status"], "running");
        assert_eq!(res["db_connected"], false);
    }

    #[tokio::test]
    async fn debug_logs_returns_buffered_lines() {
        let server = ForgeMcpServer::new(None, false);
        server.push_log("line 1").await;
        server.push_log("line 2").await;
        let res = server
            .call_tool("forge.debug.logs", json!({ "limit": 1 }))
            .await
            .expect("debug.logs");
        assert_eq!(res["logs"], json!(["line 2"]));
    }

    #[tokio::test]
    async fn ui_console_returns_buffered_events() {
        let server = ForgeMcpServer::new(None, false);
        server
            .push_console_event(json!({ "level": "error", "message": "boom" }))
            .await;
        let res = server
            .call_tool("forge.ui.console", json!({}))
            .await
            .expect("ui.console");
        assert_eq!(
            res["events"],
            json!([{ "level": "error", "message": "boom" }])
        );
    }

    #[tokio::test]
    async fn database_schema_queries_sqlite_master() {
        let db_path = std::env::temp_dir().join("forge_mcp_test_schema.db");
        let _ = std::fs::remove_file(&db_path);
        let cfg = DatabaseConfig {
            path: db_path.to_string_lossy().into_owned(),
            sync_url: None,
        };
        let db = Arc::new(ForgeDb::open(&cfg).await.expect("open db"));
        db.conn()
            .unwrap()
            .execute("CREATE TABLE todos (id INTEGER PRIMARY KEY, title TEXT)", ())
            .await
            .expect("create table");

        let server = ForgeMcpServer::new(Some(db), false);
        let res = server
            .call_tool("forge.database.schema", json!({}))
            .await
            .expect("database.schema");
        let objects = res["objects"].as_array().expect("objects array");
        assert!(objects.iter().any(|o| o["name"] == "todos" && o["type"] == "table"));
    }

    #[tokio::test]
    async fn unknown_tool_returns_error() {
        let server = ForgeMcpServer::new(None, false);
        let err = server
            .call_tool("forge.nonexistent", json!({}))
            .await
            .expect_err("should fail");
        assert!(matches!(err, McpError::UnknownTool(_)));
    }
}
