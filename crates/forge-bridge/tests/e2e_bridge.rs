use forge_bridge::{BridgeError, BridgeTarget, ForgeBridge};
use forge_config::ForgeConfig;
use serde_json::json;

#[test]
fn e2e_bridge_enforces_config_permissions_and_web_fallbacks() {
    let toml = r#"
[app]
name = "bridge-e2e"
version = "0.1.0"

[permissions]
dialogs = true
notifications = false
"#;
    let config = ForgeConfig::from_str(toml).expect("parse config");

    let desktop = ForgeBridge::new(config.permissions.clone(), BridgeTarget::Desktop);
    let ok = desktop
        .invoke("dialogs.open_file", json!({"title": "Select file"}))
        .expect("dialogs enabled on desktop");
    assert_eq!(ok["cancelled"], false);

    let denied = desktop
        .invoke("notifications.send", json!({"title": "Hi", "body": "Test"}))
        .expect_err("notifications disabled");
    assert!(matches!(denied, BridgeError::PermissionDenied(_)));

    let web = ForgeBridge::new(config.permissions, BridgeTarget::Web);
    let web_fallback = web
        .invoke("dialogs.open_file", json!({"title": "Select file"}))
        .expect_err("dialogs unsupported on web");
    assert!(matches!(web_fallback, BridgeError::UnsupportedOnWeb(_)));
}
