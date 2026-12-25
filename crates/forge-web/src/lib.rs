use std::convert::Infallible;
use std::path::Path;

use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use http::{header, HeaderMap, StatusCode};
use minijinja::{path_loader, Environment};
use serde::Serialize;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

/// Errors returned by `forge-web` template rendering and response helpers.
#[derive(Debug, thiserror::Error)]
pub enum WebError {
    /// Template loading or rendering error.
    #[error("template error: {0}")]
    Template(#[from] minijinja::Error),
}

impl IntoResponse for WebError {
    fn into_response(self) -> Response {
        (StatusCode::INTERNAL_SERVER_ERROR, self.to_string()).into_response()
    }
}

/// Wrapper around `minijinja::Environment` for loading and rendering HTML templates.
#[derive(Clone)]
pub struct TemplateEngine {
    env: Environment<'static>,
}

impl TemplateEngine {
    /// Loads templates from `dir` with HTML auto-escaping enabled for `.html` files.
    pub fn from_dir(dir: impl AsRef<Path>) -> Result<Self, WebError> {
        let mut env = Environment::new();
        env.set_loader(path_loader(dir));
        Ok(Self { env })
    }

    /// Renders the named template with the provided serializable context.
    pub fn render<S: Serialize>(&self, name: &str, ctx: &S) -> Result<String, WebError> {
        let tmpl = self.env.get_template(name)?;
        Ok(tmpl.render(ctx)?)
    }
}

/// Returns `true` when the request includes `HX-Request: true`.
pub fn is_htmx_request(headers: &HeaderMap) -> bool {
    headers
        .get("HX-Request")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("true"))
}

/// Renders a template into an `axum::response::Html<String>` response.
pub fn render_html<S: Serialize>(
    engine: &TemplateEngine,
    name: &str,
    ctx: &S,
) -> Result<Html<String>, WebError> {
    Ok(Html(engine.render(name, ctx)?))
}

/// Renders `fragment_template` when `is_htmx_request(headers)` is true,
/// otherwise renders `page_template`.
pub fn render_page_or_fragment<S: Serialize>(
    engine: &TemplateEngine,
    headers: &HeaderMap,
    page_template: &str,
    fragment_template: &str,
    ctx: &S,
) -> Result<Html<String>, WebError> {
    let template = if is_htmx_request(headers) {
        fragment_template
    } else {
        page_template
    };
    render_html(engine, template, ctx)
}

const DEV_JS: &str = r#"(() => {
  const es = new EventSource('/__forge/events');
  es.addEventListener('reload', () => location.reload());
})();
"#;

/// Broadcast hub for dev-mode hot-reload events over SSE.
#[derive(Clone)]
pub struct DevReloadHub {
    tx: broadcast::Sender<()>,
}

impl DevReloadHub {
    /// Creates a new `DevReloadHub` with a bounded broadcast channel.
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(32);
        Self { tx }
    }

    /// Subscribes to reload notifications.
    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        self.tx.subscribe()
    }

    /// Broadcasts a reload event to all active subscribers.
    pub fn notify_reload(&self) {
        let _ = self.tx.send(());
    }
}

impl Default for DevReloadHub {
    fn default() -> Self {
        Self::new()
    }
}

async fn dev_js_handler() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        DEV_JS,
    )
}

async fn dev_events_handler(
    State(hub): State<DevReloadHub>,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let stream = BroadcastStream::new(hub.subscribe()).filter_map(|res| match res {
        Ok(()) => Some(Ok(Event::default().event("reload").data("reload"))),
        Err(_) => None,
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

/// Returns an `axum::Router` serving `/__forge/dev.js` and `/__forge/events` (SSE).
pub fn dev_routes(hub: DevReloadHub) -> Router {
    Router::new()
        .route("/__forge/dev.js", get(dev_js_handler))
        .route("/__forge/events", get(dev_events_handler))
        .with_state(hub)
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderValue;
    use serde::Serialize;
    use std::fs;
    use tempfile::TempDir;

    #[derive(Serialize)]
    struct TestCtx<'a> {
        content: &'a str,
    }

    #[test]
    fn from_dir_loads_html_templates_with_auto_escaping() {
        let dir = TempDir::new().expect("tempdir");
        fs::write(
            dir.path().join("index.html"),
            "<div>{{ content }}</div>",
        )
        .expect("write template");

        let engine = TemplateEngine::from_dir(dir.path()).expect("load templates");
        let rendered = engine
            .render(
                "index.html",
                &TestCtx {
                    content: "<script>alert(1)</script>",
                },
            )
            .expect("render");

        assert_eq!(
            rendered,
            "<div>&lt;script&gt;alert(1)&lt;&#x2f;script&gt;</div>"
        );
    }

    #[test]
    fn is_htmx_request_detects_hx_request_true() {
        let mut headers = HeaderMap::new();
        assert!(!is_htmx_request(&headers));

        headers.insert("HX-Request", HeaderValue::from_static("false"));
        assert!(!is_htmx_request(&headers));

        headers.insert("HX-Request", HeaderValue::from_static("true"));
        assert!(is_htmx_request(&headers));
    }

    #[test]
    fn render_page_or_fragment_switches_on_hx_request() {
        let dir = TempDir::new().expect("tempdir");
        fs::write(
            dir.path().join("page.html"),
            "<html><body>{{ content }}</body></html>",
        )
        .expect("write page");
        fs::write(
            dir.path().join("fragment.html"),
            "<section>{{ content }}</section>",
        )
        .expect("write fragment");

        let engine = TemplateEngine::from_dir(dir.path()).expect("load templates");
        let ctx = TestCtx { content: "hello" };

        let normal_headers = HeaderMap::new();
        let full = render_page_or_fragment(
            &engine,
            &normal_headers,
            "page.html",
            "fragment.html",
            &ctx,
        )
        .expect("render full");
        assert_eq!(full.0, "<html><body>hello</body></html>");

        let mut htmx_headers = HeaderMap::new();
        htmx_headers.insert("HX-Request", HeaderValue::from_static("true"));
        let partial = render_page_or_fragment(
            &engine,
            &htmx_headers,
            "page.html",
            "fragment.html",
            &ctx,
        )
        .expect("render partial");
        assert_eq!(partial.0, "<section>hello</section>");
    }

    #[tokio::test]
    async fn dev_routes_serves_dev_js_with_event_source_and_reload() {
        use axum::body::Body;
        use http::Request;
        use tower::ServiceExt;

        let hub = DevReloadHub::new();
        let app = dev_routes(hub);

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/__forge/dev.js")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");

        assert_eq!(response.status(), StatusCode::OK);
        let content_type = response
            .headers()
            .get(http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(
            content_type.contains("application/javascript"),
            "unexpected content-type: {content_type}"
        );

        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body bytes");
        let body = String::from_utf8(bytes.to_vec()).expect("utf8");
        assert!(body.contains("EventSource('/__forge/events')"));
        assert!(body.contains("location.reload()"));
    }

    #[tokio::test]
    async fn dev_reload_hub_notifies_subscribers() {
        let hub = DevReloadHub::new();
        let mut rx = hub.subscribe();

        hub.notify_reload();

        let msg = rx.recv().await.expect("receive reload");
        assert_eq!(msg, ());
    }
}
