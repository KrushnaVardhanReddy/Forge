# Spec 006: Multi-Language Backend Adapters (`crates/forge-adapter`)

## Overview
`forge-adapter` provides managed-process adapter configurations and validation for non-Rust backends (`Go`, `Python`) alongside `Rust` in Forge applications.

## Types & Contracts

### `BackendLanguage`
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackendLanguage {
    Rust,
    Go,
    Python,
}
```

### `AdapterConfig`
```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterConfig {
    pub language: BackendLanguage,
    pub entrypoint: String,
    pub port: u16,
    pub health_path: String,
}
```

### `AdapterError`
```rust
#[derive(Debug, Error, PartialEq, Eq)]
pub enum AdapterError {
    #[error("failed to spawn backend process: {0}")]
    SpawnFailed(String),
    #[error("health check failed at {0}")]
    HealthCheckFailed(String),
    #[error("backend process exited unexpectedly with code {0:?}")]
    ProcessExited(Option<i32>),
    #[error("backend language {0:?} is unsupported on mobile targets")]
    UnsupportedTarget(BackendLanguage),
}
```

### `BackendAdapter`
- `BackendAdapter::new(config: AdapterConfig) -> Self`
- `command_args(&self) -> Vec<String>`:
  - `Rust`: `["cargo", "run", "--manifest-path", &entrypoint]`
  - `Go`: `["go", "run", &entrypoint]`
  - `Python`: `["python3", &entrypoint]`
- `health_url(&self) -> String`:
  - Returns `http://127.0.0.1:{port}{normalized_health_path}` (ensuring a leading `/` on `health_path`).
- `validate_target(&self, is_mobile: bool) -> Result<(), AdapterError>`:
  - Returns `Err(AdapterError::UnsupportedTarget(self.config.language))` when `is_mobile` is `true` and `language` is `Go` or `Python`.
  - Returns `Ok(())` otherwise.
