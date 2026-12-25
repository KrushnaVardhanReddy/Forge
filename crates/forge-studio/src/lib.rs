//! Forge Studio GUI/Web application dogfooded on Forge's HTML + HTMX + Axum stack.

use std::sync::Arc;

use axum::{
    extract::State,
    http::StatusCode,
    response::{Html, IntoResponse},
    routing::get,
    Router,
};
use forge_mcp::ForgeMcpServer;
use serde_json::json;

/// Shared state for the Forge Studio Axum router.
#[derive(Clone)]
pub struct StudioState {
    pub mcp: Arc<ForgeMcpServer>,
    pub project_name: String,
}

impl StudioState {
    /// Create a new `StudioState` with the given MCP server and project name.
    pub fn new(mcp: Arc<ForgeMcpServer>, project_name: impl Into<String>) -> Self {
        Self {
            mcp,
            project_name: project_name.into(),
        }
    }
}

/// Build the Axum router for Forge Studio.
pub fn studio_router(state: StudioState) -> Router {
    Router::new()
        .route("/", get(dashboard_handler))
        .route("/api/status", get(status_handler))
        .route("/api/logs", get(logs_handler))
        .with_state(state)
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

async fn dashboard_handler(State(state): State<StudioState>) -> Html<String> {
    let project = escape_html(&state.project_name);
    Html(format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Forge Studio</title>
  <script src="https://unpkg.com/htmx.org@2.0.4"></script>
</head>
<body>
  <header>
    <h1>Forge Studio</h1>
    <p>Project: <strong>{project}</strong></p>
  </header>
  <main>
    <section>
      <h2>Runtime Status</h2>
      <button hx-get="/api/status" hx-target="#status-panel" hx-swap="innerHTML">Refresh Status</button>
      <div id="status-panel" hx-get="/api/status" hx-trigger="load, every 5s" hx-swap="innerHTML">
        Loading status...
      </div>
    </section>
    <section>
      <h2>Debug Logs</h2>
      <button hx-get="/api/logs" hx-target="#logs-panel" hx-swap="innerHTML">Refresh Logs</button>
      <div id="logs-panel" hx-get="/api/logs" hx-trigger="load, every 5s" hx-swap="innerHTML">
        Loading logs...
      </div>
    </section>
  </main>
</body>
</html>"##
    ))
}

async fn status_handler(State(state): State<StudioState>) -> impl IntoResponse {
    match state.mcp.call_tool("forge.runtime.status", json!({})).await {
        Ok(val) => {
            let status = escape_html(val.get("status").and_then(|v| v.as_str()).unwrap_or("unknown"));
            let version = escape_html(
                val.get("mcp_version")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown"),
            );
            let db_connected = val
                .get("db_connected")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let allow_writes = val
                .get("allow_writes")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            (
                StatusCode::OK,
                Html(format!(
                    r#"<div class="status-fragment">
  <ul>
    <li>Status: <strong>{status}</strong></li>
    <li>MCP Version: <code>{version}</code></li>
    <li>DB Connected: <code>{db_connected}</code></li>
    <li>Allow Writes: <code>{allow_writes}</code></li>
  </ul>
</div>"#
                )),
            )
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Html(format!(
                r#"<div class="error">Failed to fetch status: {}</div>"#,
                escape_html(&err.to_string())
            )),
        ),
    }
}

async fn logs_handler(State(state): State<StudioState>) -> impl IntoResponse {
    match state
        .mcp
        .call_tool("forge.debug.logs", json!({ "limit": 20 }))
        .await
    {
        Ok(val) => {
            let entries = val
                .get("logs")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();

            let mut items = String::new();
            if entries.is_empty() {
                items.push_str("<li><em>No log entries</em></li>");
            } else {
                for entry in entries {
                    let line = escape_html(&entry.to_string());
                    items.push_str(&format!("<li><code>{line}</code></li>"));
                }
            }

            (
                StatusCode::OK,
                Html(format!(r#"<ul class="logs-fragment">{items}</ul>"#)),
            )
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Html(format!(
                r#"<div class="error">Failed to fetch logs: {}</div>"#,
                escape_html(&err.to_string())
            )),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use http::Request;
    use tower::ServiceExt;

    fn test_state() -> StudioState {
        let mcp = Arc::new(ForgeMcpServer::new(None, false));
        StudioState::new(mcp, "demo-app")
    }

    #[tokio::test]
    async fn dashboard_renders_title_project_and_htmx() {
        let app = studio_router(test_state());
        let res = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(body.contains("<title>Forge Studio</title>"));
        assert!(body.contains("demo-app"));
        assert!(body.contains("hx-get=\"/api/status\""));
        assert!(body.contains("hx-get=\"/api/logs\""));
    }

    #[tokio::test]
    async fn status_endpoint_returns_html_fragment() {
        let app = studio_router(test_state());
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/status")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(body.contains("status-fragment"));
        assert!(body.contains("running"));
    }

    #[tokio::test]
    async fn logs_endpoint_returns_html_fragment() {
        let app = studio_router(test_state());
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/logs")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(body.contains("logs-fragment"));
    }
}
