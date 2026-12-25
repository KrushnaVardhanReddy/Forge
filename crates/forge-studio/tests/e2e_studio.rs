use std::sync::Arc;

use forge_core::dispatch_protocol_request;
use forge_mcp::ForgeMcpServer;
use forge_studio::{studio_router, StudioState};
use http::{Request, StatusCode};

#[tokio::test]
async fn e2e_studio_via_forge_protocol() {
    let mcp = Arc::new(ForgeMcpServer::new(None, false));
    let state = StudioState::new(mcp, "e2e-studio-project");
    let router = studio_router(state);

    let root_req = Request::builder()
        .uri("forge://app/")
        .body(Vec::new())
        .unwrap();
    let root_res = dispatch_protocol_request(router.clone(), root_req)
        .await
        .unwrap();
    assert_eq!(root_res.status(), StatusCode::OK);
    let root_body = String::from_utf8(root_res.into_body()).unwrap();
    assert!(root_body.contains("Forge Studio"));
    assert!(root_body.contains("e2e-studio-project"));

    let logs_req = Request::builder()
        .uri("forge://app/api/logs")
        .body(Vec::new())
        .unwrap();
    let logs_res = dispatch_protocol_request(router, logs_req).await.unwrap();
    assert_eq!(logs_res.status(), StatusCode::OK);
    let logs_body = String::from_utf8(logs_res.into_body()).unwrap();
    assert!(logs_body.contains("logs-fragment"));
}
