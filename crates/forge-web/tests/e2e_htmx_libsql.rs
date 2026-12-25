use std::sync::Arc;

use axum::extract::State;
use axum::response::Html;
use axum::routing::{get, post};
use axum::{Form, Router};
use forge_config::DatabaseConfig;
use forge_core::{dispatch_protocol_request, ForgeApp};
use forge_db::ForgeDb;
use forge_web::{dev_routes, is_htmx_request, render_html, DevReloadHub, TemplateEngine};
use http::{HeaderMap, Request, StatusCode};
use serde::{Deserialize, Serialize};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[derive(Clone)]
struct AppState {
    db: Arc<ForgeDb>,
    templates: TemplateEngine,
}

#[derive(Serialize)]
struct IndexContext {
    tasks: Vec<String>,
}

#[derive(Serialize)]
struct TaskItemContext {
    title: String,
}

#[derive(Deserialize)]
struct CreateTaskForm {
    title: String,
}

async fn index_handler(State(state): State<AppState>) -> Result<Html<String>, (StatusCode, String)> {
    let conn = state
        .db
        .conn()
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let mut rows = conn
        .query("SELECT title FROM tasks ORDER BY id ASC", ())
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut tasks = Vec::new();
    while let Some(row) = rows
        .next()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    {
        let title: String = row
            .get(0)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        tasks.push(title);
    }

    render_html(&state.templates, "index.html", &IndexContext { tasks })
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

async fn create_task_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<CreateTaskForm>,
) -> Result<Html<String>, (StatusCode, String)> {
    let conn = state
        .db
        .conn()
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    conn.execute(
        "INSERT INTO tasks (title) VALUES (?1)",
        [form.title.as_str()],
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if is_htmx_request(&headers) {
        render_html(
            &state.templates,
            "task_item.html",
            &TaskItemContext { title: form.title },
        )
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
    } else {
        index_handler(State(state)).await
    }
}

#[tokio::test]
async fn e2e_htmx_libsql_desktop_and_web() {
    let dir = tempdir().expect("create temp dir");
    let migrations_dir = dir.path().join("migrations");
    let templates_dir = dir.path().join("templates");
    std::fs::create_dir_all(&migrations_dir).expect("create migrations dir");
    std::fs::create_dir_all(&templates_dir).expect("create templates dir");

    std::fs::write(
        migrations_dir.join("001_create_tasks.sql"),
        "CREATE TABLE tasks (id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL);",
    )
    .expect("write migration");

    std::fs::write(
        templates_dir.join("index.html"),
        "<!doctype html><html><body><h1>Tasks</h1><div id=\"tasks\">{% for t in tasks %}<div class=\"task\">{{ t }}</div>{% endfor %}</div></body></html>",
    )
    .expect("write index.html");

    std::fs::write(
        templates_dir.join("task_item.html"),
        "<div class=\"task\">{{ title }}</div>",
    )
    .expect("write task_item.html");

    let db_config = DatabaseConfig {
        path: dir.path().join("forge.db").to_string_lossy().into_owned(),
        ..Default::default()
    };
    let db = Arc::new(ForgeDb::open(&db_config).await.expect("open in-memory db"));
    let applied = db
        .migrate_dir(&migrations_dir)
        .await
        .expect("run migrations");
    assert_eq!(applied, vec!["001_create_tasks.sql"]);

    let templates = TemplateEngine::from_dir(&templates_dir).expect("load templates");
    let hub = DevReloadHub::new();
    let state = AppState { db, templates };

    let router = Router::new()
        .route("/", get(index_handler))
        .route("/tasks", post(create_task_handler))
        .with_state(state)
        .merge(dev_routes(hub));

    // 1. Desktop (forge://app/) via dispatch_protocol_request
    let get_req = Request::builder()
        .method("GET")
        .uri("forge://app/")
        .body(Vec::new())
        .expect("build GET request");
    let get_res = dispatch_protocol_request(router.clone(), get_req)
        .await
        .expect("dispatch GET forge://app/");
    assert_eq!(
        get_res.status(),
        StatusCode::OK,
        "body: {}",
        String::from_utf8_lossy(get_res.body())
    );
    let get_body = String::from_utf8(get_res.into_body()).expect("utf8 GET body");
    assert!(get_body.contains("<!doctype html>"));
    assert!(get_body.contains("<h1>Tasks</h1>"));

    let post_req = Request::builder()
        .method("POST")
        .uri("forge://app/tasks")
        .header("HX-Request", "true")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(b"title=Ship+MVP".to_vec())
        .expect("build POST request");
    let post_res = dispatch_protocol_request(router.clone(), post_req)
        .await
        .expect("dispatch POST forge://app/tasks");
    assert_eq!(post_res.status(), StatusCode::OK);
    let post_body = String::from_utf8(post_res.into_body()).expect("utf8 POST body");
    assert_eq!(post_body, "<div class=\"task\">Ship MVP</div>");

    // 2. Web (forge serve) via ForgeApp::bind_web_listener + serve_listener over TCP
    let listener = ForgeApp::bind_web_listener("127.0.0.1:0")
        .await
        .expect("bind web listener");
    let addr = listener.local_addr().expect("get local addr");

    let server_handle = tokio::spawn(async move {
        ForgeApp::serve_listener(listener, router)
            .await
            .expect("serve listener");
    });

    let mut stream = TcpStream::connect(addr).await.expect("connect to web server");
    let http_req = format!(
        "GET / HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(http_req.as_bytes())
        .await
        .expect("write HTTP request");

    let mut raw_response = Vec::new();
    stream
        .read_to_end(&mut raw_response)
        .await
        .expect("read HTTP response");
    let response_str = String::from_utf8(raw_response).expect("utf8 HTTP response");

    assert!(
        response_str.starts_with("HTTP/1.1 200 OK"),
        "expected 200 OK, got: {response_str}"
    );
    assert!(
        response_str.contains("Ship MVP"),
        "expected persisted 'Ship MVP' in response, got: {response_str}"
    );

    server_handle.abort();
}
