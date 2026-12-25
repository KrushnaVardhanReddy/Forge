use forge_adapter::{AdapterConfig, AdapterError, BackendAdapter, BackendLanguage};

#[test]
fn e2e_go_and_python_adapters() {
    let go_adapter = BackendAdapter::new(AdapterConfig {
        language: BackendLanguage::Go,
        entrypoint: "cmd/api/main.go".to_string(),
        port: 8090,
        health_path: "healthz".to_string(),
    });
    assert_eq!(go_adapter.command_args(), vec!["go", "run", "cmd/api/main.go"]);
    assert_eq!(go_adapter.health_url(), "http://127.0.0.1:8090/healthz");
    assert!(go_adapter.validate_target(false).is_ok());
    assert_eq!(
        go_adapter.validate_target(true),
        Err(AdapterError::UnsupportedTarget(BackendLanguage::Go))
    );

    let py_adapter = BackendAdapter::new(AdapterConfig {
        language: BackendLanguage::Python,
        entrypoint: "server.py".to_string(),
        port: 8091,
        health_path: "/health".to_string(),
    });
    assert_eq!(py_adapter.command_args(), vec!["python3", "server.py"]);
    assert_eq!(py_adapter.health_url(), "http://127.0.0.1:8091/health");
    assert!(py_adapter.validate_target(false).is_ok());
    assert_eq!(
        py_adapter.validate_target(true),
        Err(AdapterError::UnsupportedTarget(BackendLanguage::Python))
    );
}
