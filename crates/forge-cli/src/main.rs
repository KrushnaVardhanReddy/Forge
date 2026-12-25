use std::path::{Path, PathBuf};

use axum::{
    extract::{Path as AxumPath, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use clap::{Parser, Subcommand};
use forge_config::ForgeConfig;
use forge_core::{DesktopOptions, ForgeApp};

#[derive(Parser)]
#[command(name = "forge", version, about = "Forge full-stack Rust & HTMX CLI")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Scaffold a new Forge project
    Create {
        /// Project name (and target directory)
        name: String,
    },
    /// Run the app in desktop mode (tao + wry)
    Dev {
        /// Enable verbose protocol request/response logging
        #[arg(short, long)]
        verbose: bool,
        /// Open WebView devtools inspector on startup
        #[arg(short, long)]
        inspect: bool,
    },
    /// Run the app as a web server (axum)
    Serve,
}

fn create_project(base_dir: &Path, name: &str) -> Result<PathBuf, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Project name cannot be empty".to_string());
    }

    let project_dir = base_dir.join(trimmed);
    if project_dir.exists() {
        return Err(format!(
            "Target directory '{}' already exists",
            project_dir.display()
        ));
    }

    let frontend_dir = project_dir.join("src/frontend");
    std::fs::create_dir_all(&frontend_dir)
        .map_err(|e| format!("Failed to create project directories: {e}"))?;

    let config_toml = format!(
        r#"[app]
name = "{trimmed}"
version = "0.1.0"

[window]
title = "{trimmed}"
width = 1024
height = 768

[web]
host = "127.0.0.1"
port = 3000

[database]
path = "data/app.db"

[permissions]
dialogs = false
notifications = false
filesystem = []
"#
    );

    let index_html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>{trimmed}</title>
  <link rel="stylesheet" href="/style.css" />
  <script src="https://unpkg.com/htmx.org@2.0.4"></script>
</head>
<body>
  <main class="container">
    <h1>Welcome to {trimmed}</h1>
    <p>Built with Forge (Rust + HTMX).</p>
  </main>
</body>
</html>
"#
    );

    let style_css = r#"* {
  box-sizing: border-box;
  margin: 0;
  padding: 0;
}

body {
  font-family: system-ui, -apple-system, sans-serif;
  background: #0f172a;
  color: #f8fafc;
  min-height: 100vh;
  display: flex;
  align-items: center;
  justify-content: center;
}

.container {
  text-align: center;
  padding: 2rem;
}

h1 {
  font-size: 2rem;
  margin-bottom: 0.75rem;
}
"#;

    std::fs::write(project_dir.join("forge.config.toml"), config_toml)
        .map_err(|e| format!("Failed to write forge.config.toml: {e}"))?;
    std::fs::write(frontend_dir.join("index.html"), index_html)
        .map_err(|e| format!("Failed to write src/frontend/index.html: {e}"))?;
    std::fs::write(frontend_dir.join("style.css"), style_css)
        .map_err(|e| format!("Failed to write src/frontend/style.css: {e}"))?;

    Ok(project_dir)
}

fn content_type_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "application/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        _ => "application/octet-stream",
    }
}

async fn serve_static_file(frontend_dir: PathBuf, rel_path: &str) -> Response {
    let clean_rel = rel_path.trim_start_matches('/');
    if clean_rel.contains("..") {
        return StatusCode::BAD_REQUEST.into_response();
    }

    let file_path = frontend_dir.join(clean_rel);
    match tokio::fs::read(&file_path).await {
        Ok(bytes) => {
            let mime = content_type_for(&file_path);
            ([(header::CONTENT_TYPE, mime)], bytes).into_response()
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn serve_index(State(frontend_dir): State<PathBuf>) -> Response {
    serve_static_file(frontend_dir, "index.html").await
}

async fn serve_asset(
    State(frontend_dir): State<PathBuf>,
    AxumPath(path): AxumPath<String>,
) -> Response {
    serve_static_file(frontend_dir, &path).await
}

fn build_frontend_router(frontend_dir: PathBuf) -> Router {
    Router::new()
        .route("/", get(serve_index))
        .route("/{*path}", get(serve_asset))
        .with_state(frontend_dir)
}

fn main() {
    let cli = Cli::parse();
    let cwd = std::env::current_dir().unwrap_or_else(|e| {
        eprintln!("Failed to determine current directory: {e}");
        std::process::exit(1);
    });

    match cli.command {
        Commands::Create { name } => match create_project(&cwd, &name) {
            Ok(path) => println!("Created Forge project at {}", path.display()),
            Err(err) => {
                eprintln!("Error: {err}");
                std::process::exit(1);
            }
        },
        Commands::Dev { verbose, inspect } => {
            let config = ForgeConfig::from_file(cwd.join("forge.config.toml")).unwrap_or_else(|e| {
                eprintln!("Failed to load forge.config.toml: {e}");
                std::process::exit(1);
            });
            let router = build_frontend_router(cwd.join("src/frontend"));
            let app = ForgeApp::new(config, router);
            if let Err(err) = forge_core::run_desktop_with_options(
                app,
                DesktopOptions {
                    devtools: true,
                    inspect,
                    verbose,
                },
            ) {
                eprintln!("Desktop runtime error: {err}");
                std::process::exit(1);
            }
        }
        Commands::Serve => {
            let config = ForgeConfig::from_file(cwd.join("forge.config.toml")).unwrap_or_else(|e| {
                eprintln!("Failed to load forge.config.toml: {e}");
                std::process::exit(1);
            });
            let addr = format!("{}:{}", config.web.host, config.web.port);
            println!("Serving Forge app at http://{addr}");
            let router = build_frontend_router(cwd.join("src/frontend"));
            let app = ForgeApp::new(config, router);
            let rt = tokio::runtime::Runtime::new().unwrap_or_else(|e| {
                eprintln!("Failed to initialize async runtime: {e}");
                std::process::exit(1);
            });
            if let Err(err) = rt.block_on(app.run_web()) {
                eprintln!("Web server error: {err}");
                std::process::exit(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn temp_test_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "forge_cli_test_{label}_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn create_scaffolds_project_and_fails_if_exists() {
        let base = temp_test_dir("create");
        let project_dir = create_project(&base, "my-app").expect("create_project should succeed");

        assert!(project_dir.join("forge.config.toml").is_file());
        assert!(project_dir.join("src/frontend/index.html").is_file());
        assert!(project_dir.join("src/frontend/style.css").is_file());

        let config_str =
            std::fs::read_to_string(project_dir.join("forge.config.toml")).expect("read config");
        let parsed = ForgeConfig::from_str(&config_str).expect("scaffolded config should be valid");
        assert_eq!(parsed.app.name, "my-app");

        let err = create_project(&base, "my-app").expect_err("second create should fail");
        assert!(err.contains("already exists"), "unexpected error: {err}");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn static_router_serves_index_css_and_404() {
        let base = temp_test_dir("router");
        let project_dir = create_project(&base, "web-app").expect("create_project");
        let router = build_frontend_router(project_dir.join("src/frontend"));

        let res_index = router
            .clone()
            .oneshot(Request::builder().uri("/").body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res_index.status(), StatusCode::OK);
        let index_body = res_index.into_body().collect().await.unwrap().to_bytes();
        assert!(String::from_utf8_lossy(&index_body).contains("<html"));

        let res_css = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/style.css")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_css.status(), StatusCode::OK);

        let res_missing = router
            .oneshot(
                Request::builder()
                    .uri("/missing.js")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_missing.status(), StatusCode::NOT_FOUND);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn parses_dev_verbose_and_inspect_flags() {
        let cli_default = Cli::try_parse_from(["forge", "dev"]).expect("parse forge dev");
        assert!(matches!(
            cli_default.command,
            Commands::Dev {
                verbose: false,
                inspect: false
            }
        ));

        let cli_long =
            Cli::try_parse_from(["forge", "dev", "--verbose"]).expect("parse forge dev --verbose");
        assert!(matches!(
            cli_long.command,
            Commands::Dev {
                verbose: true,
                inspect: false
            }
        ));

        let cli_short = Cli::try_parse_from(["forge", "dev", "-v"]).expect("parse forge dev -v");
        assert!(matches!(
            cli_short.command,
            Commands::Dev {
                verbose: true,
                inspect: false
            }
        ));

        let cli_inspect_long =
            Cli::try_parse_from(["forge", "dev", "--inspect"]).expect("parse forge dev --inspect");
        assert!(matches!(
            cli_inspect_long.command,
            Commands::Dev {
                verbose: false,
                inspect: true
            }
        ));

        let cli_inspect_short =
            Cli::try_parse_from(["forge", "dev", "-i"]).expect("parse forge dev -i");
        assert!(matches!(
            cli_inspect_short.command,
            Commands::Dev {
                verbose: false,
                inspect: true
            }
        ));
    }
}
