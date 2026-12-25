use axum::{body::Body, Router};
use forge_config::ForgeConfig;
use http_body_util::BodyExt;
#[cfg(feature = "desktop")]
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop},
    window::WindowBuilder,
};
use thiserror::Error;
use tower::ServiceExt;
#[cfg(feature = "desktop")]
use wry::WebViewBuilder;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("invalid protocol URI: {0}")]
    InvalidUri(String),
    #[error("router dispatch failed: {0}")]
    Dispatch(String),
    #[cfg(feature = "desktop")]
    #[error("webview error: {0}")]
    WebView(String),
    #[cfg(feature = "web")]
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

pub struct ForgeApp {
    config: ForgeConfig,
    router: Router,
}

impl ForgeApp {
    pub fn new(config: ForgeConfig, router: Router) -> Self {
        Self { config, router }
    }

    pub fn config(&self) -> &ForgeConfig {
        &self.config
    }

    pub fn router(&self) -> &Router {
        &self.router
    }

    /// Binds a TCP listener to the given address for the web target.
    #[cfg(feature = "web")]
    pub async fn bind_web_listener(addr: &str) -> Result<tokio::net::TcpListener, CoreError> {
        Ok(tokio::net::TcpListener::bind(addr).await?)
    }

    /// Serves the given `axum::Router` on a bound TCP listener.
    #[cfg(feature = "web")]
    pub async fn serve_listener(
        listener: tokio::net::TcpListener,
        router: Router,
    ) -> Result<(), CoreError> {
        axum::serve(listener, router).await?;
        Ok(())
    }

    /// Runs the Forge application as a web server using `config.web.host` and `config.web.port`.
    #[cfg(feature = "web")]
    pub async fn run_web(self) -> Result<(), CoreError> {
        let addr = format!("{}:{}", self.config.web.host, self.config.web.port);
        let listener = Self::bind_web_listener(&addr).await?;
        Self::serve_listener(listener, self.router).await
    }
}

pub async fn dispatch_protocol_request(
    router: Router,
    request: http::Request<Vec<u8>>,
) -> Result<http::Response<Vec<u8>>, CoreError> {
    let (parts, body) = request.into_parts();
    let path_and_query = parts
        .uri
        .path_and_query()
        .map(|pq| pq.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("/");

    let mut builder = http::Request::builder()
        .method(parts.method)
        .uri(path_and_query);

    if let Some(headers) = builder.headers_mut() {
        *headers = parts.headers;
    }

    let axum_req = builder
        .body(Body::from(body))
        .map_err(|e| CoreError::InvalidUri(e.to_string()))?;

    let axum_res = router
        .oneshot(axum_req)
        .await
        .map_err(|e| CoreError::Dispatch(e.to_string()))?;

    let (res_parts, res_body) = axum_res.into_parts();
    let bytes = res_body
        .collect()
        .await
        .map_err(|e| CoreError::Dispatch(e.to_string()))?
        .to_bytes()
        .to_vec();

    let mut res_builder = http::Response::builder().status(res_parts.status);
    if let Some(headers) = res_builder.headers_mut() {
        *headers = res_parts.headers;
    }

    res_builder
        .body(bytes)
        .map_err(|e| CoreError::Dispatch(e.to_string()))
}

#[cfg(feature = "desktop")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DesktopOptions {
    pub devtools: bool,
    pub inspect: bool,
    pub verbose: bool,
}

#[cfg(feature = "desktop")]
pub fn run_desktop(app: ForgeApp) -> Result<(), CoreError> {
    run_desktop_with_options(app, DesktopOptions::default())
}

#[cfg(feature = "desktop")]
pub fn run_desktop_with_options(
    app: ForgeApp,
    options: DesktopOptions,
) -> Result<(), CoreError> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| CoreError::WebView(e.to_string()))?;

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title(&app.config.window.title)
        .with_inner_size(LogicalSize::new(
            app.config.window.width as f64,
            app.config.window.height as f64,
        ))
        .build(&event_loop)
        .map_err(|e| CoreError::WebView(e.to_string()))?;

    let router = app.router;
    let handle = runtime.handle().clone();
    let verbose = options.verbose;

    let builder = WebViewBuilder::new()
        .with_devtools(options.devtools)
        .with_custom_protocol("forge".into(), move |_webview_id, request| {
            let router = router.clone();
            let method = request.method().clone();
            let uri = request.uri().clone();
            if verbose {
                eprintln!("[forge-core] -> {method} {uri}");
            }
            match handle.block_on(dispatch_protocol_request(router, request)) {
                Ok(res) => {
                    if verbose {
                        eprintln!("[forge-core] <- {method} {uri} {} ({} bytes)",
                            res.status(),
                            res.body().len()
                        );
                    }
                    res.map(Into::into)
                }
                Err(err) => {
                    if verbose {
                        eprintln!("[forge-core] !! {method} {uri}: {err}");
                    }
                    http::Response::builder()
                        .status(500)
                        .body(err.to_string().into_bytes().into())
                        .unwrap_or_default()
                }
            }
        })
        .with_url("forge://app/");

    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window.default_vbox().unwrap();
        builder
            .build_gtk(vbox)
            .map_err(|e| CoreError::WebView(e.to_string()))?
    };

    #[cfg(not(target_os = "linux"))]
    let webview = builder
        .build(&window)
        .map_err(|e| CoreError::WebView(e.to_string()))?;

    #[cfg(debug_assertions)]
    if options.inspect {
        webview.open_devtools();
    }

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            *control_flow = ControlFlow::Exit;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Bytes,
        extract::Query,
        http::{HeaderMap, StatusCode},
        routing::{get, post},
        Router,
    };
    use std::collections::HashMap;

    fn test_router() -> Router {
        Router::new()
            .route("/", get(|| async { "index" }))
            .route("/index.html", get(|| async { "index-html" }))
            .route(
                "/api/ping",
                post(
                    |headers: HeaderMap, Query(q): Query<HashMap<String, String>>, body: Bytes| async move {
                        let hx = headers
                            .get("hx-request")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("false");
                        let tag = q.get("tag").map(String::as_str).unwrap_or("");
                        let body_str = String::from_utf8_lossy(&body);
                        format!("pong:{hx}:{tag}:{body_str}")
                    },
                ),
            )
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn desktop_options_defaults_and_fields() {
        let default_opts = DesktopOptions::default();
        assert!(!default_opts.devtools);
        assert!(!default_opts.inspect);
        assert!(!default_opts.verbose);

        let custom_opts = DesktopOptions {
            devtools: true,
            inspect: true,
            verbose: true,
        };
        assert!(custom_opts.devtools);
        assert!(custom_opts.inspect);
        assert!(custom_opts.verbose);
    }

    #[tokio::test]
    async fn routes_root_and_index_html() {
        let req = http::Request::builder()
            .method("GET")
            .uri("forge://app/")
            .body(Vec::new())
            .unwrap();
        let res = dispatch_protocol_request(test_router(), req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.body(), b"index");

        let req_html = http::Request::builder()
            .method("GET")
            .uri("forge://app/index.html")
            .body(Vec::new())
            .unwrap();
        let res_html = dispatch_protocol_request(test_router(), req_html)
            .await
            .unwrap();
        assert_eq!(res_html.status(), StatusCode::OK);
        assert_eq!(res_html.body(), b"index-html");
    }

    #[tokio::test]
    async fn preserves_method_headers_query_and_body() {
        let req = http::Request::builder()
            .method("POST")
            .uri("forge://app/api/ping?tag=v1")
            .header("HX-Request", "true")
            .body(b"hello".to_vec())
            .unwrap();
        let res = dispatch_protocol_request(test_router(), req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.body(), b"pong:true:v1:hello");
    }

    #[tokio::test]
    async fn returns_404_for_unknown_route() {
        let req = http::Request::builder()
            .method("GET")
            .uri("forge://app/does-not-exist")
            .body(Vec::new())
            .unwrap();
        let res = dispatch_protocol_request(test_router(), req).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[cfg(feature = "web")]
    #[tokio::test]
    async fn serves_web_requests_over_tcp() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = ForgeApp::bind_web_listener("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            ForgeApp::serve_listener(listener, test_router())
                .await
                .unwrap();
        });

        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();

        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();

        assert!(response.starts_with("HTTP/1.1 200 OK"));
        assert!(response.ends_with("index"));

        server.abort();
    }
}
