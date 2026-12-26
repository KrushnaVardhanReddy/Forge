use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use brick_core::loader::{BrickLoader, DiscoveryConfig};
use brick_core::BrickHost;
use brick_sdk::{BrickEvent, BufferId, TextEdit, UiSlot};
use forge_config::ForgeConfig;
use forge_core::ForgeApp;
use forge_mcp::ForgeMcpServer;
use serde::Deserialize;
use serde_json::{json, Value};

const MAX_RECENT_EVENTS: usize = 100;
const INITIAL_BUFFER_TEXT: &str =
    "Welcome to BrickIDE!\nType here to test live Buffer -> EventBus -> HTMX updates.\n";

const INDEX_HTML: &str = include_str!("../../../src-tauri/ui/index.html");
const SHELL_CSS: &str = include_str!("../../../src-tauri/ui/shell.css");
const SHELL_JS: &str = include_str!("../../../src-tauri/ui/shell.js");

#[derive(Clone)]
struct AppState {
    host: Arc<BrickHost>,
    discovery: DiscoveryConfig,
    events: Arc<Mutex<VecDeque<BrickEvent>>>,
    mcp: Arc<ForgeMcpServer>,
}

impl AppState {
    fn new(workspace_root: Option<PathBuf>) -> Self {
        let host = match &workspace_root {
            Some(root) => BrickHost::with_workspace(root),
            None => BrickHost::new(),
        };
        let discovery = DiscoveryConfig {
            workspace_root,
            user_plugins_dir: None,
            allow_workspace_override: true,
        };

        let events = Arc::new(Mutex::new(VecDeque::with_capacity(MAX_RECENT_EVENTS)));
        let events_ref = Arc::clone(&events);
        let _ = host.bus().subscribe(
            "forge-ui-bridge",
            "*",
            Arc::new(move |event| {
                if let Ok(mut log) = events_ref.lock() {
                    if log.len() >= MAX_RECENT_EVENTS {
                        log.pop_front();
                    }
                    log.push_back(event.clone());
                }
                Ok(())
            }),
        );

        let _ = host.buffers().create_untitled(INITIAL_BUFFER_TEXT);
        let mcp = Arc::new(ForgeMcpServer::new(None, false));

        Self {
            host,
            discovery,
            events,
            mcp,
        }
    }
}

fn detect_workspace_root() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    if cwd.join("bricks").is_dir() {
        return Some(cwd);
    }
    cwd.parent()
        .filter(|parent| parent.join("bricks").is_dir())
        .map(PathBuf::from)
}

fn load_config() -> ForgeConfig {
    let candidates = [
        PathBuf::from("forge.config.toml"),
        PathBuf::from("examples/brick-ide/forge.config.toml"),
    ];
    for path in candidates {
        if path.exists() {
            if let Ok(cfg) = ForgeConfig::from_file(&path) {
                return cfg;
            }
        }
    }
    ForgeConfig::from_str(
        r#"
[app]
name = "BrickIDE"
version = "0.1.0"

[window]
title = "BrickIDE"
width = 1280
height = 800

[web]
host = "127.0.0.1"
port = 31338
"#,
    )
    .expect("embedded default ForgeConfig must be valid")
}

fn build_router(state: AppState) -> Router {
    let api_routes = Router::new()
        .route("/api/buffers", get(list_buffers).post(create_buffer))
        .route("/api/buffers/active", get(active_buffer))
        .route("/api/buffers/content", post(set_buffer_content))
        .route("/api/buffers/undo", post(undo_buffer))
        .route("/api/buffers/redo", post(redo_buffer))
        .route("/api/slots/{slot}", get(render_slot))
        .route("/api/bricks", get(list_bricks))
        .route("/api/bricks/load", post(load_brick))
        .route("/api/bricks/unload", post(unload_brick))
        .route("/api/bricks/slot", post(set_brick_slot))
        .route("/api/command", post(dispatch_command))
        .route("/api/events", get(recent_events))
        .route("/api/explorer", get(list_explorer))
        .route("/api/explorer/open", post(open_explorer_file))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            log_api_errors,
        ));

    Router::new()
        .route("/", get(serve_index))
        .route("/shell.css", get(serve_css))
        .route("/shell.js", get(serve_js))
        .route("/vendor/htmx.min.js", get(serve_htmx_js))
        .route("/vendor/alpine.min.js", get(serve_alpine_js))
        .route("/palette", get(render_palette))
        .route("/favicon.ico", get(|| async { StatusCode::NO_CONTENT }))
        .merge(api_routes)
        .route("/__forge/mcp/logs", get(mcp_logs))
        .route("/__forge/mcp/console", get(mcp_console_get).post(mcp_console_post))
        .route("/__forge/dev.js", get(serve_dev_js))
        .with_state(state)
}

async fn log_api_errors(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let method = req.method().clone();
    let uri = req.uri().path().to_string();
    let res = next.run(req).await;
    let status = res.status();
    if cfg!(debug_assertions) {
        state
            .mcp
            .push_log(format!("[action] {method} {uri} -> {status}"))
            .await;
    } else if status.is_client_error() || status.is_server_error() {
        state
            .mcp
            .push_log(format!("API error: {method} {uri} -> {status}"))
            .await;
    }
    res
}

async fn serve_index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

async fn serve_css() -> Response {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        SHELL_CSS,
    )
        .into_response()
}

async fn serve_js() -> Response {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        SHELL_JS,
    )
        .into_response()
}

async fn serve_htmx_js() -> Response {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        include_str!("../../../src-tauri/ui/vendor/htmx.min.js"),
    )
        .into_response()
}

async fn serve_alpine_js() -> Response {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        include_str!("../../../src-tauri/ui/vendor/alpine.min.js"),
    )
        .into_response()
}

async fn render_palette(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> Html<String> {
    let query = params
        .get("q")
        .map(|s| s.trim().to_lowercase())
        .unwrap_or_default();

    let mut html = String::from(r#"<div class="palette-results">"#);
    let mut count = 0;

    for file in state
        .host
        .list_workspace_files()
        .into_iter()
        .filter(|f| query.is_empty() || f.to_lowercase().contains(&query))
        .take(15)
    {
        let escaped_file = escape_html(&file);
        let vals_json = json!({ "path": file }).to_string();
        let escaped_vals = escape_html(&vals_json);
        html.push_str(&format!(
            r#"<button class="palette-item" hx-post="/api/explorer/open" hx-vals="{escaped_vals}" hx-swap="none">{escaped_file}</button>"#,
        ));
        count += 1;
    }

    for cmd in state
        .host
        .bus()
        .registered_commands()
        .into_iter()
        .filter(|c| query.is_empty() || c.command.to_lowercase().contains(&query))
        .take(10)
    {
        let escaped_cmd = escape_html(&cmd.command);
        html.push_str(&format!(
            r#"<div class="palette-item palette-command">{escaped_cmd}</div>"#,
        ));
        count += 1;
    }

    if count == 0 {
        html.push_str(r#"<div class="palette-empty">No matching files or commands</div>"#);
    }

    html.push_str("</div>");
    Html(html)
}

async fn list_buffers(State(state): State<AppState>) -> Json<Value> {
    let buffers = state.host.buffers().list();
    Json(json!(buffers))
}

async fn active_buffer(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    match state.host.buffers().active_buffer() {
        Ok(buf) => (StatusCode::OK, Json(json!(buf))),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        ),
    }
}

#[derive(Deserialize)]
struct CreateBufferRequest {
    #[serde(default)]
    initial_content: String,
}

async fn create_buffer(
    State(state): State<AppState>,
    Json(req): Json<CreateBufferRequest>,
) -> (StatusCode, Json<Value>) {
    match state.host.buffers().create_untitled(&req.initial_content) {
        Ok(id) => {
            let _ = state.host.buffers().set_active_buffer(id);
            match state.host.buffers().get(id) {
                Ok(snap) => (StatusCode::CREATED, Json(json!(snap))),
                Err(err) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": err.to_string() })),
                ),
            }
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        ),
    }
}

async fn render_slot(
    State(state): State<AppState>,
    Path(slot_name): Path<String>,
) -> (StatusCode, Response) {
    let slot = match slot_name.as_str() {
        "left-sidebar" => UiSlot::LeftSidebar,
        "main-editor" => UiSlot::MainEditor,
        "bottom-panel" => UiSlot::BottomPanel,
        "right-sidebar" => UiSlot::RightSidebar,
        "status-bar" => UiSlot::StatusBar,
        "command-palette" => UiSlot::CommandPalette,
        "modal" => UiSlot::Modal,
        _ => match serde_json::from_value::<UiSlot>(json!(slot_name)) {
            Ok(slot) => slot,
            Err(_) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": format!("unknown slot: {slot_name}") })).into_response(),
                );
            }
        },
    };
    match state.host.slots().render_slot(slot) {
        Ok(fragment) => (StatusCode::OK, Html(fragment.into_inner()).into_response()),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })).into_response(),
        ),
    }
}

#[derive(Deserialize)]
struct SetBufferContentRequest {
    buffer_id: BufferId,
    content: String,
}

async fn set_buffer_content(
    State(state): State<AppState>,
    Json(req): Json<SetBufferContentRequest>,
) -> (StatusCode, Json<Value>) {
    let current = match state.host.buffers().get(req.buffer_id) {
        Ok(snap) => snap,
        Err(err) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": err.to_string() })),
            );
        }
    };
    let edit = TextEdit::Replace {
        start: 0,
        end: current.content.len(),
        text: req.content,
    };
    if let Err(err) = state.host.buffers().apply_edit(req.buffer_id, edit) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        );
    }
    match state.host.buffers().get(req.buffer_id) {
        Ok(snap) => (StatusCode::OK, Json(json!(snap))),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        ),
    }
}

#[derive(Deserialize)]
struct BufferIdRequest {
    buffer_id: BufferId,
}

async fn undo_buffer(
    State(state): State<AppState>,
    Json(req): Json<BufferIdRequest>,
) -> (StatusCode, Json<Value>) {
    if let Err(err) = state.host.buffers().undo(req.buffer_id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        );
    }
    match state.host.buffers().get(req.buffer_id) {
        Ok(snap) => (StatusCode::OK, Json(json!(snap))),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        ),
    }
}

async fn redo_buffer(
    State(state): State<AppState>,
    Json(req): Json<BufferIdRequest>,
) -> (StatusCode, Json<Value>) {
    if let Err(err) = state.host.buffers().redo(req.buffer_id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        );
    }
    match state.host.buffers().get(req.buffer_id) {
        Ok(snap) => (StatusCode::OK, Json(json!(snap))),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        ),
    }
}

#[derive(Deserialize)]
struct SetBrickSlotRequest {
    brick_id: String,
    slot: Option<String>,
}

async fn set_brick_slot(
    State(state): State<AppState>,
    Json(req): Json<SetBrickSlotRequest>,
) -> (StatusCode, Json<Value>) {
    let Some(slot_name) = req.slot else {
        return match state.host.clear_brick_slot(&req.brick_id) {
            Ok(()) => (StatusCode::OK, Json(json!({ "cleared": req.brick_id }))),
            Err(err) => (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": err.to_string() })),
            ),
        };
    };
    let slot = match serde_json::from_value::<UiSlot>(json!(slot_name)) {
        Ok(slot) => slot,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("unknown slot: {slot_name}") })),
            );
        }
    };
    match state.host.set_brick_slot(&req.brick_id, slot) {
        Ok(()) => (StatusCode::OK, Json(json!({ "brick_id": req.brick_id, "slot": slot_name }))),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        ),
    }
}

async fn list_bricks(State(state): State<AppState>) -> Json<Value> {
    let discovered = BrickLoader::discover(&state.discovery);
    let loaded = state.host.loaded_bricks();
    Json(json!({
        "discovered": discovered.len(),
        "loaded": loaded,
    }))
}

#[derive(Deserialize)]
struct BrickIdRequest {
    brick_id: String,
}

async fn load_brick(
    State(state): State<AppState>,
    Json(req): Json<BrickIdRequest>,
) -> (StatusCode, Json<Value>) {
    let discovered = BrickLoader::discover(&state.discovery);
    let Some(entry) = discovered
        .into_iter()
        .find(|item| item.id.as_deref() == Some(req.brick_id.as_str()) || item.dir_name == req.brick_id)
    else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("brick '{}' not found", req.brick_id) })),
        );
    };

    match BrickLoader::load_from_dir(&state.host, &entry.path) {
        Ok(id) => {
            state.mcp.push_log(format!("loaded brick: {id}")).await;
            (StatusCode::OK, Json(json!({ "loaded": id })))
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        ),
    }
}

async fn unload_brick(
    State(state): State<AppState>,
    Json(req): Json<BrickIdRequest>,
) -> (StatusCode, Json<Value>) {
    match state.host.unload_brick(&req.brick_id) {
        Ok(()) => {
            state
                .mcp
                .push_log(format!("unloaded brick: {}", req.brick_id))
                .await;
            (StatusCode::OK, Json(json!({ "unloaded": req.brick_id })))
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        ),
    }
}

#[derive(Deserialize)]
struct DispatchCommandRequest {
    command: String,
    #[serde(default)]
    payload: Value,
}

async fn dispatch_command(
    State(state): State<AppState>,
    Json(req): Json<DispatchCommandRequest>,
) -> (StatusCode, Json<Value>) {
    match state.host.bus().dispatch_command(&req.command, req.payload) {
        Ok(res) => (StatusCode::OK, Json(res)),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        ),
    }
}

async fn recent_events(State(state): State<AppState>) -> Json<Value> {
    let events: Vec<BrickEvent> = state
        .events
        .lock()
        .map(|guard| guard.iter().cloned().collect())
        .unwrap_or_default();
    Json(json!(events))
}

fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

#[derive(Default)]
struct ExplorerTreeNode {
    dirs: std::collections::BTreeMap<String, ExplorerTreeNode>,
    files: Vec<(String, String)>,
}

impl ExplorerTreeNode {
    fn insert(&mut self, full_path: &str) {
        let mut parts = full_path.split('/').filter(|s| !s.is_empty()).peekable();
        let mut current = self;
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                current
                    .files
                    .push((part.to_string(), full_path.to_string()));
            } else {
                current = current.dirs.entry(part.to_string()).or_default();
            }
        }
    }

    fn render(&self, out: &mut String) {
        for (dir_name, child) in &self.dirs {
            let escaped_dir = escape_html(dir_name);
            out.push_str(&format!(
                "<details class=\"tree-dir\"><summary class=\"tree-summary\">📁 {escaped_dir}</summary><div class=\"tree-children\">"
            ));
            child.render(out);
            out.push_str("</div></details>");
        }
        let mut files = self.files.clone();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        for (file_name, full_path) in files {
            let escaped_name = escape_html(&file_name);
            let vals_json = serde_json::json!({ "path": full_path }).to_string();
            let escaped_vals = escape_html(&vals_json);
            out.push_str(&format!(
                "<button type=\"button\" class=\"tree-file\" hx-post=\"/api/explorer/open\" hx-vals='{escaped_vals}' hx-swap=\"none\">📄 {escaped_name}</button>"
            ));
        }
    }
}

async fn list_explorer(State(state): State<AppState>) -> Html<String> {
    let files = state.host.list_workspace_files();
    if files.is_empty() {
        return Html(
            "<div class=\"explorer-tree\"><div class=\"explorer-empty\">No workspace files found.</div></div>"
                .to_string(),
        );
    }

    let mut root = ExplorerTreeNode::default();
    for file in files {
        root.insert(&file);
    }

    let mut html = String::from("<div class=\"explorer-tree\">");
    root.render(&mut html);
    html.push_str("</div>");
    Html(html)
}

#[derive(Deserialize)]
struct OpenExplorerFileRequest {
    path: String,
}

async fn open_explorer_file(
    State(state): State<AppState>,
    req: Request,
) -> (StatusCode, Json<Value>) {
    use axum::extract::FromRequest;

    let is_json = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.contains("application/json"));

    let parsed: Result<OpenExplorerFileRequest, String> = if is_json {
        Json::<OpenExplorerFileRequest>::from_request(req, &state)
            .await
            .map(|Json(v)| v)
            .map_err(|e| e.to_string())
    } else {
        axum::Form::<OpenExplorerFileRequest>::from_request(req, &state)
            .await
            .map(|axum::Form(v)| v)
            .map_err(|e| e.to_string())
    };

    let payload = match parsed {
        Ok(p) => p,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("invalid explorer open request: {err}") })),
            );
        }
    };

    match state
        .host
        .bus()
        .dispatch_command("core.open_file", json!({ "path": payload.path }))
    {
        Ok(res) => {
            state
                .mcp
                .push_log(format!("[action] core.open_file: {}", payload.path))
                .await;
            (StatusCode::OK, Json(res))
        }
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": err.to_string() })),
        ),
    }
}

async fn mcp_logs(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    match state.mcp.call_tool("forge.debug.logs", json!({})).await {
        Ok(val) => (StatusCode::OK, Json(val)),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        ),
    }
}

async fn mcp_console_post(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> StatusCode {
    state.mcp.push_console_event(payload).await;
    StatusCode::NO_CONTENT
}

async fn mcp_console_get(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    match state.mcp.call_tool("forge.ui.console", json!({})).await {
        Ok(val) => (StatusCode::OK, Json(val)),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err.to_string() })),
        ),
    }
}

async fn serve_dev_js() -> Response {
    let body = if cfg!(debug_assertions) {
        r#"(function () {
  if (window.__forgeDevHooked) return;
  window.__forgeDevHooked = true;
  function send(level, message, source) {
    try {
      fetch("/__forge/mcp/console", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ level: level, message: String(message), source: source || "browser" })
      }).catch(function () {});
    } catch (_) {}
  }
  var origError = console.error;
  console.error = function () {
    var msg = Array.prototype.slice.call(arguments).map(function (a) {
      return typeof a === "string" ? a : JSON.stringify(a);
    }).join(" ");
    send("error", msg, "console.error");
    return origError.apply(console, arguments);
  };
  window.addEventListener("error", function (e) {
    send("error", e.message || "Uncaught error", e.filename || "window.onerror");
  });
  document.addEventListener("htmx:targetError", function (e) {
    send("error", "htmx:targetError: " + (e.detail && e.detail.target ? e.detail.target : "unknown"), "htmx:targetError");
  });
  document.addEventListener("htmx:responseError", function (e) {
    var status = e.detail && e.detail.xhr ? e.detail.xhr.status : "unknown";
    send("error", "htmx:responseError: status " + status, "htmx:responseError");
  });
})();
"#
    } else {
        ""
    };
    (
        [(header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        body,
    )
        .into_response()
}

fn main() {
    let web_mode = std::env::args().any(|arg| arg == "--web");
    let config = load_config();
    let state = AppState::new(detect_workspace_root());
    let router = build_router(state);
    let app = ForgeApp::new(config, router);

    if web_mode {
        let rt = tokio::runtime::Runtime::new().expect("failed to create tokio runtime");
        if let Err(err) = rt.block_on(app.run_web()) {
            eprintln!("BrickIDE web error: {err}");
            std::process::exit(1);
        }
    } else if let Err(err) = forge_core::run_desktop(app) {
        eprintln!("BrickIDE desktop error: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;

    #[tokio::test]
    async fn mcp_logs_and_buffers_routes_respond() {
        let state = AppState::new(None);
        state.mcp.push_log("test log entry").await;
        let app = build_router(state);

        let logs_res = forge_core::dispatch_protocol_request(
            app.clone(),
            Request::builder()
                .uri("/__forge/mcp/logs")
                .body(Vec::new())
                .expect("request"),
        )
        .await
        .expect("response");
        assert_eq!(logs_res.status(), StatusCode::OK);

        let buffers_res = forge_core::dispatch_protocol_request(
            app,
            Request::builder()
                .uri("/api/buffers")
                .body(Vec::new())
                .expect("request"),
        )
        .await
        .expect("response");
        assert_eq!(buffers_res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn mcp_console_post_and_get_roundtrip() {
        let state = AppState::new(None);
        let app = build_router(state);

        let payload = serde_json::to_vec(&json!({
            "level": "error",
            "message": "test console error",
            "source": "console.error"
        }))
        .expect("serialize");

        let post_res = forge_core::dispatch_protocol_request(
            app.clone(),
            Request::builder()
                .method("POST")
                .uri("/__forge/mcp/console")
                .header("content-type", "application/json")
                .body(payload)
                .expect("request"),
        )
        .await
        .expect("response");
        assert_eq!(post_res.status(), StatusCode::NO_CONTENT);

        let get_res = forge_core::dispatch_protocol_request(
            app,
            Request::builder()
                .uri("/__forge/mcp/console")
                .body(Vec::new())
                .expect("request"),
        )
        .await
        .expect("response");
        assert_eq!(get_res.status(), StatusCode::OK);
        let body: Value = serde_json::from_slice(get_res.body()).expect("json");
        let events = body["events"].as_array().expect("events array");
        assert!(!events.is_empty());
        assert_eq!(events[0]["message"], "test console error");
    }

    #[tokio::test]
    async fn all_ui_and_api_endpoints_respond() {
        let state = AppState::new(None);
        state.mcp.push_log("endpoint test log").await;
        let app = build_router(state);

        let get_routes = [
            "/",
            "/shell.css",
            "/shell.js",
            "/vendor/htmx.min.js",
            "/vendor/alpine.min.js",
            "/api/buffers",
            "/api/buffers/active",
            "/api/slots/left-sidebar",
            "/api/bricks",
            "/api/events",
            "/__forge/mcp/logs",
        ];

        for uri in get_routes {
            let res = forge_core::dispatch_protocol_request(
                app.clone(),
                Request::builder()
                    .uri(uri)
                    .body(Vec::new())
                    .expect("request"),
            )
            .await
            .expect("response");
            assert_eq!(res.status(), StatusCode::OK, "GET {uri} should return 200 OK");
        }

        let cmd_res = forge_core::dispatch_protocol_request(
            app,
            Request::builder()
                .method("POST")
                .uri("/api/command")
                .header(header::CONTENT_TYPE, "application/json")
                .body(
                    serde_json::to_vec(&json!({
                        "command": "core.list_buffers",
                        "payload": {}
                    }))
                    .expect("json body"),
                )
                .expect("request"),
        )
        .await
        .expect("response");
        assert_eq!(cmd_res.status(), StatusCode::OK, "POST /api/command should return 200 OK");
    }

    #[tokio::test]
    async fn explorer_lists_workspace_files_and_opens_file() {
        let dir = std::env::temp_dir().join(format!(
            "brick-forge-explorer-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bricks")).expect("create tempdir");
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"demo\"\n").expect("write Cargo.toml");
        std::fs::write(dir.join("bricks/hello.txt"), "hello world\n").expect("write file");

        let state = AppState::new(Some(dir.clone()));
        let app = build_router(state);

        let list_res = forge_core::dispatch_protocol_request(
            app.clone(),
            Request::builder()
                .uri("/api/explorer")
                .body(Vec::new())
                .expect("request"),
        )
        .await
        .expect("response");
        assert_eq!(list_res.status(), StatusCode::OK);
        let html = String::from_utf8_lossy(list_res.body());
        assert!(html.contains("<div class=\"explorer-tree\">"));
        assert!(html.contains("<details class=\"tree-dir\"><summary class=\"tree-summary\">📁 bricks</summary>"));
        assert!(html.contains("Cargo.toml"));
        assert!(html.contains("hello.txt"));
        assert!(html.contains("hx-post=\"/api/explorer/open\""));

        let open_res = forge_core::dispatch_protocol_request(
            app.clone(),
            Request::builder()
                .method("POST")
                .uri("/api/explorer/open")
                .header(header::CONTENT_TYPE, "application/json")
                .body(
                    serde_json::to_vec(&json!({ "path": "bricks/hello.txt" }))
                        .expect("json body"),
                )
                .expect("request"),
        )
        .await
        .expect("response");
        assert_eq!(open_res.status(), StatusCode::OK);

        let active_res = forge_core::dispatch_protocol_request(
            app,
            Request::builder()
                .uri("/api/buffers/active")
                .body(Vec::new())
                .expect("request"),
        )
        .await
        .expect("response");
        assert_eq!(active_res.status(), StatusCode::OK);
        let active: Value = serde_json::from_slice(active_res.body()).expect("json");
        assert_eq!(active["content"], "hello world\n");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn palette_filters_files_by_query() {
        let dir = std::env::temp_dir().join(format!("brick_palette_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"demo\"\n").expect("write Cargo.toml");
        std::fs::write(dir.join("README.md"), "# Demo\n").expect("write README.md");

        let state = AppState::new(Some(dir.clone()));
        let app = build_router(state);

        let res = forge_core::dispatch_protocol_request(
            app,
            Request::builder()
                .uri("/palette?q=Cargo")
                .body(Vec::new())
                .expect("request"),
        )
        .await
        .expect("response");
        assert_eq!(res.status(), StatusCode::OK);
        let body = String::from_utf8_lossy(res.body());
        assert!(body.contains("Cargo.toml"));
        assert!(!body.contains("README.md"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
