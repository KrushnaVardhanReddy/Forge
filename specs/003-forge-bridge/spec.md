# Spec 003: `forge-bridge`

## 1. Purpose
`forge-bridge` provides a capability-gated native OS bridge for Forge applications, supporting both Desktop (native/mocked dispatch) and Web (graceful fallback) targets. Every capability invocation is checked against `PermissionsConfig` from `forge-config`.

## 2. Core Types

### `BridgeTarget`
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeTarget {
    Desktop,
    Web,
}
```

### `BridgeError`
```rust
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
```

### `ForgeBridge`
```rust
pub struct ForgeBridge {
    permissions: PermissionsConfig,
    target: BridgeTarget,
}
```
Methods:
- `pub fn new(permissions: PermissionsConfig, target: BridgeTarget) -> Self`
- `pub fn target(&self) -> BridgeTarget`
- `pub fn permissions(&self) -> &PermissionsConfig`
- `pub fn invoke(&self, capability: &str, payload: Value) -> Result<Value, BridgeError>`

## 3. Capabilities & Permissions

| Capability | Permission Check (`PermissionsConfig`) | Web Behavior | Desktop Behavior |
|---|---|---|---|
| `dialogs.open_file` | `permissions.dialogs == true` | `Err(BridgeError::UnsupportedOnWeb)` | Validates optional `title` / `filters`, returns `Ok(json!({ "path": null, "cancelled": false }))` |
| `dialogs.save_file` | `permissions.dialogs == true` | `Err(BridgeError::UnsupportedOnWeb)` | Validates optional `default_name`, returns `Ok(json!({ "path": null, "cancelled": false }))` |
| `notifications.send` | `permissions.notifications == true` | `Err(BridgeError::UnsupportedOnWeb)` | Requires `title` (non-empty string) in payload; returns `Ok(json!({ "sent": true, "title": ... }))` |
| `clipboard.read` | `!permissions.filesystem.is_empty()` or `permissions.dialogs` (or always allowed if any capability? Wait: let's check) | `Err(BridgeError::UnsupportedOnWeb)` | Returns `Ok(json!({ "text": "" }))` |
| `clipboard.write` | `!permissions.filesystem.is_empty()` or `permissions.dialogs` | `Err(BridgeError::UnsupportedOnWeb)` | Requires `text` (string) in payload; returns `Ok(json!({ "written": true }))` |
| `window.set_title` | Always allowed (no special permission required) | `Err(BridgeError::UnsupportedOnWeb)` | Requires `title` (non-empty string) in payload; returns `Ok(json!({ "title": ... }))` |
| Unknown capability | N/A | `Err(BridgeError::InvalidPayload { capability, message: "unknown capability" })` | `Err(BridgeError::InvalidPayload { capability, message: "unknown capability" })` |

## 4. Edge Cases
- Permission check runs **before** target check (or target check after permission check): unauthorized calls always return `BridgeError::PermissionDenied(capability.to_string())` regardless of target.
- Missing or wrong-typed required payload fields return `BridgeError::InvalidPayload`.
- Empty `title` in `notifications.send` or `window.set_title` returns `BridgeError::InvalidPayload`.
