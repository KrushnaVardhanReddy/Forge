use std::path::Path;

use axum::response::{Html, IntoResponse, Response};
use http::{HeaderMap, StatusCode};
use minijinja::{path_loader, Environment};
use serde::Serialize;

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
}
