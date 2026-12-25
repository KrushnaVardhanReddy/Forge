use std::sync::Arc;

use forge_config::DatabaseConfig;
use forge_db::ForgeDb;
use forge_mcp::ForgeMcpServer;
use serde_json::json;

#[tokio::test]
async fn e2e_mcp_lifecycle_logs_and_libsql_inspection() {
    let db_path = std::env::temp_dir().join("forge_mcp_e2e_test.db");
    let _ = std::fs::remove_file(&db_path);
    let cfg = DatabaseConfig {
        path: db_path.to_string_lossy().into_owned(),
        sync_url: None,
    };
    let db = Arc::new(ForgeDb::open(&cfg).await.expect("open db"));

    let server = ForgeMcpServer::new(Some(db), true);
    server.push_log("Forge app started").await;
    server
        .push_console_event(json!({"level": "info", "message": "HTMX ready"}))
        .await;

    let status = server
        .call_tool("forge.runtime.status", json!({}))
        .await
        .expect("runtime.status");
    assert_eq!(status["status"], "running");

    let logs = server
        .call_tool("forge.debug.logs", json!({}))
        .await
        .expect("debug.logs");
    assert_eq!(logs["logs"][0], "Forge app started");

    server
        .call_tool(
            "forge.database.query",
            json!({"sql": "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT)"}),
        )
        .await
        .expect("create table");

    let schema = server
        .call_tool("forge.database.schema", json!({}))
        .await
        .expect("database.schema");
    let objects = schema["objects"].as_array().expect("objects");
    assert!(objects.iter().any(|o| o["name"] == "items"));

    // Intentional mistake: query a missing table and verify MCP surfaces the exact error
    let bad_query = server
        .call_tool(
            "forge.database.query",
            json!({"sql": "SELECT * FROM missing_table"}),
        )
        .await;
    assert!(bad_query.is_err(), "expected MCP to surface SQL error");

    let _ = std::fs::remove_file(&db_path);
}
