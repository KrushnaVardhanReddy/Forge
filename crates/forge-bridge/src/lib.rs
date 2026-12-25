use forge_config::PermissionsConfig;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use thiserror::Error;

/// Execution target for the Forge Bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BridgeTarget {
    Desktop,
    Web,
}

/// Errors returned by [`ForgeBridge::invoke`].
#[derive(Debug, Error, PartialEq, Eq)]
pub enum BridgeError {
    #[error("permission denied for capability: {0}")]
    PermissionDenied(String),
    #[error("capability unsupported on web target: {0}")]
    UnsupportedOnWeb(String),
    #[error("invalid payload for capability {capability}: {message}")]
    InvalidPayload { capability: String, message: String },
    #[error("execution failed for capability {capability}: {message}")]
    ExecutionFailed { capability: String, message: String },
}

/// Capability-gated native OS bridge with graceful Web fallbacks.
#[derive(Debug, Clone)]
pub struct ForgeBridge {
    permissions: PermissionsConfig,
    target: BridgeTarget,
}

impl ForgeBridge {
    /// Creates a new [`ForgeBridge`] with the given permissions and target.
    pub fn new(permissions: PermissionsConfig, target: BridgeTarget) -> Self {
        Self {
            permissions,
            target,
        }
    }

    /// Returns the configured [`BridgeTarget`].
    pub fn target(&self) -> BridgeTarget {
        self.target
    }

    /// Returns the configured [`PermissionsConfig`].
    pub fn permissions(&self) -> &PermissionsConfig {
        &self.permissions
    }

    /// Invokes a named capability with a JSON payload, enforcing permissions and target support.
    pub fn invoke(&self, capability: &str, payload: Value) -> Result<Value, BridgeError> {
        self.check_permission(capability)?;

        if self.target == BridgeTarget::Web {
            return match capability {
                "dialogs.open_file"
                | "dialogs.save_file"
                | "notifications.send"
                | "clipboard.read"
                | "clipboard.write"
                | "window.set_title" => Err(BridgeError::UnsupportedOnWeb(capability.to_string())),
                _ => Err(BridgeError::InvalidPayload {
                    capability: capability.to_string(),
                    message: "unknown capability".to_string(),
                }),
            };
        }

        self.dispatch_desktop(capability, payload)
    }

    fn check_permission(&self, capability: &str) -> Result<(), BridgeError> {
        let allowed = match capability {
            "dialogs.open_file" | "dialogs.save_file" => self.permissions.dialogs,
            "notifications.send" => self.permissions.notifications,
            "clipboard.read" | "clipboard.write" => {
                !self.permissions.filesystem.is_empty() || self.permissions.dialogs
            }
            "window.set_title" => true,
            _ => {
                return Err(BridgeError::InvalidPayload {
                    capability: capability.to_string(),
                    message: "unknown capability".to_string(),
                });
            }
        };

        if !allowed {
            return Err(BridgeError::PermissionDenied(capability.to_string()));
        }
        Ok(())
    }

    fn dispatch_desktop(&self, capability: &str, payload: Value) -> Result<Value, BridgeError> {
        match capability {
            "dialogs.open_file" => Ok(json!({
                "path": Value::Null,
                "cancelled": false,
                "title": payload.get("title").cloned().unwrap_or(Value::Null),
            })),
            "dialogs.save_file" => Ok(json!({
                "path": Value::Null,
                "cancelled": false,
                "default_name": payload.get("default_name").cloned().unwrap_or(Value::Null),
            })),
            "notifications.send" => {
                let title = require_non_empty_str(&payload, capability, "title")?;
                let body = payload.get("body").and_then(Value::as_str).unwrap_or("");
                Ok(json!({
                    "sent": true,
                    "title": title,
                    "body": body,
                }))
            }
            "clipboard.read" => Ok(json!({ "text": "" })),
            "clipboard.write" => {
                let text = payload
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| BridgeError::InvalidPayload {
                        capability: capability.to_string(),
                        message: "missing string field 'text'".to_string(),
                    })?;
                Ok(json!({
                    "written": true,
                    "length": text.len(),
                }))
            }
            "window.set_title" => {
                let title = require_non_empty_str(&payload, capability, "title")?;
                Ok(json!({ "title": title }))
            }
            _ => Err(BridgeError::InvalidPayload {
                capability: capability.to_string(),
                message: "unknown capability".to_string(),
            }),
        }
    }
}

fn require_non_empty_str<'a>(
    payload: &'a Value,
    capability: &str,
    field: &str,
) -> Result<&'a str, BridgeError> {
    let val = payload
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| BridgeError::InvalidPayload {
            capability: capability.to_string(),
            message: format!("missing string field '{field}'"),
        })?;
    if val.trim().is_empty() {
        return Err(BridgeError::InvalidPayload {
            capability: capability.to_string(),
            message: format!("field '{field}' must not be empty"),
        });
    }
    Ok(val)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full_permissions() -> PermissionsConfig {
        PermissionsConfig {
            dialogs: true,
            notifications: true,
            filesystem: vec!["./data".to_string()],
        }
    }

    #[test]
    fn permission_denied_when_disabled() {
        let bridge = ForgeBridge::new(PermissionsConfig::default(), BridgeTarget::Desktop);

        assert_eq!(
            bridge.invoke("dialogs.open_file", json!({})),
            Err(BridgeError::PermissionDenied("dialogs.open_file".into()))
        );
        assert_eq!(
            bridge.invoke("dialogs.save_file", json!({})),
            Err(BridgeError::PermissionDenied("dialogs.save_file".into()))
        );
        assert_eq!(
            bridge.invoke("notifications.send", json!({"title": "Hi"})),
            Err(BridgeError::PermissionDenied("notifications.send".into()))
        );
        assert_eq!(
            bridge.invoke("clipboard.read", json!({})),
            Err(BridgeError::PermissionDenied("clipboard.read".into()))
        );
        assert_eq!(
            bridge.invoke("clipboard.write", json!({"text": "hi"})),
            Err(BridgeError::PermissionDenied("clipboard.write".into()))
        );
    }

    #[test]
    fn web_target_returns_unsupported_for_allowed_capabilities() {
        let bridge = ForgeBridge::new(full_permissions(), BridgeTarget::Web);

        for cap in [
            "dialogs.open_file",
            "dialogs.save_file",
            "notifications.send",
            "clipboard.read",
            "clipboard.write",
            "window.set_title",
        ] {
            assert_eq!(
                bridge.invoke(cap, json!({})),
                Err(BridgeError::UnsupportedOnWeb(cap.to_string()))
            );
        }
    }

    #[test]
    fn desktop_dispatch_succeeds_with_valid_payloads() {
        let bridge = ForgeBridge::new(full_permissions(), BridgeTarget::Desktop);

        let open_res = bridge
            .invoke("dialogs.open_file", json!({"title": "Open"}))
            .unwrap();
        assert_eq!(open_res["cancelled"], false);

        let save_res = bridge
            .invoke("dialogs.save_file", json!({"default_name": "out.txt"}))
            .unwrap();
        assert_eq!(save_res["default_name"], "out.txt");

        let notif_res = bridge
            .invoke("notifications.send", json!({"title": "Done", "body": "OK"}))
            .unwrap();
        assert_eq!(notif_res["sent"], true);
        assert_eq!(notif_res["title"], "Done");

        let clip_read = bridge.invoke("clipboard.read", json!({})).unwrap();
        assert_eq!(clip_read["text"], "");

        let clip_write = bridge
            .invoke("clipboard.write", json!({"text": "hello"}))
            .unwrap();
        assert_eq!(clip_write["written"], true);
        assert_eq!(clip_write["length"], 5);

        let win_res = bridge
            .invoke("window.set_title", json!({"title": "My App"}))
            .unwrap();
        assert_eq!(win_res["title"], "My App");
    }

    #[test]
    fn desktop_dispatch_rejects_invalid_payloads_and_unknown_capabilities() {
        let bridge = ForgeBridge::new(full_permissions(), BridgeTarget::Desktop);

        assert!(matches!(
            bridge.invoke("notifications.send", json!({"title": "  "})),
            Err(BridgeError::InvalidPayload { .. })
        ));
        assert!(matches!(
            bridge.invoke("clipboard.write", json!({})),
            Err(BridgeError::InvalidPayload { .. })
        ));
        assert!(matches!(
            bridge.invoke("window.set_title", json!({})),
            Err(BridgeError::InvalidPayload { .. })
        ));
        assert!(matches!(
            bridge.invoke("unknown.cap", json!({})),
            Err(BridgeError::InvalidPayload { .. })
        ));
    }
}
