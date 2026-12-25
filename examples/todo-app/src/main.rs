use std::sync::Arc;

use axum::{
    extract::State,
    http::StatusCode,
    response::Html,
    routing::{get, post},
    Form, Router,
};
use forge_config::ForgeConfig;
use forge_core::ForgeApp;
use forge_db::ForgeDb;
use forge_web::{render_html, TemplateEngine};
use serde::{Deserialize, Serialize};

#[derive(Clone)]
struct AppState {
    db: Arc<ForgeDb>,
    templates: TemplateEngine,
}

#[derive(Serialize)]
struct Task {
    id: i64,
    title: String,
}

#[derive(Serialize)]
struct IndexContext {
    tasks: Vec<Task>,
}

#[derive(Serialize)]
struct TaskItemContext {
    task: Task,
}

#[derive(Deserialize)]
struct CreateTaskForm {
    title: String,
}

async fn index(State(state): State<AppState>) -> Result<Html<String>, (StatusCode, String)> {
    let conn = state
        .db
        .conn()
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let mut rows = conn
        .query("SELECT id, title FROM tasks ORDER BY id ASC", ())
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut tasks = Vec::new();
    while let Some(row) = rows
        .next()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    {
        let id: i64 = row
            .get(0)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let title: String = row
            .get(1)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        tasks.push(Task { id, title });
    }

    render_html(&state.templates, "index.html", &IndexContext { tasks })
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

async fn create_task(
    State(state): State<AppState>,
    Form(form): Form<CreateTaskForm>,
) -> Result<Html<String>, (StatusCode, String)> {
    let title = form.title.trim().to_string();
    if title.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "title cannot be empty".to_string()));
    }

    let conn = state
        .db
        .conn()
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    conn.execute("INSERT INTO tasks (title) VALUES (?1)", [title.as_str()])
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let id = conn.last_insert_rowid();
    let task = Task { id, title };

    render_html(&state.templates, "task_item.html", &TaskItemContext { task })
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let web_mode = std::env::args().any(|arg| arg == "--web");
    let config = ForgeConfig::from_file("forge.config.toml")?;

    let runtime = tokio::runtime::Runtime::new()?;
    let db = runtime.block_on(async {
        let db = ForgeDb::open(&config.database).await?;
        let conn = db.conn()?;
        conn.execute(
            "CREATE TABLE IF NOT EXISTS tasks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL
            )",
            (),
        )
        .await?;
        Ok::<_, forge_db::DbError>(Arc::new(db))
    })?;

    let templates = TemplateEngine::from_dir("src/frontend")?;
    let state = AppState { db, templates };

    let router = Router::new()
        .route("/", get(index))
        .route("/tasks", post(create_task))
        .with_state(state);

    let app = ForgeApp::new(config, router);

    if web_mode {
        println!(
            "Serving Forge Todo at http://{}:{}",
            app.config().web.host,
            app.config().web.port
        );
        runtime.block_on(app.run_web())?;
    } else {
        drop(runtime);
        forge_core::run_desktop(app)?;
    }

    Ok(())
}
