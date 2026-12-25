//! Managed-process backend adapters for Go, Python, and Rust in Forge.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Supported backend languages for a Forge application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackendLanguage {
    Rust,
    Go,
    Python,
}

/// Configuration for a managed-process backend adapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterConfig {
    pub language: BackendLanguage,
    pub entrypoint: String,
    pub port: u16,
    pub health_path: String,
}

/// Errors returned by backend adapter operations.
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

/// Managed-process backend adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendAdapter {
    config: AdapterConfig,
}

impl BackendAdapter {
    /// Creates a new [`BackendAdapter`] from the given configuration.
    pub fn new(config: AdapterConfig) -> Self {
        Self { config }
    }

    /// Returns a reference to the adapter's configuration.
    pub fn config(&self) -> &AdapterConfig {
        &self.config
    }

    /// Builds the command and arguments used to launch the backend process.
    pub fn command_args(&self) -> Vec<String> {
        match self.config.language {
            BackendLanguage::Rust => vec![
                "cargo".to_string(),
                "run".to_string(),
                "--manifest-path".to_string(),
                self.config.entrypoint.clone(),
            ],
            BackendLanguage::Go => vec!["go".to_string(), "run".to_string(), self.config.entrypoint.clone()],
            BackendLanguage::Python => vec!["python3".to_string(), self.config.entrypoint.clone()],
        }
    }

    /// Returns the full local health-check URL for the backend process.
    pub fn health_url(&self) -> String {
        let path = if self.config.health_path.starts_with('/') {
            self.config.health_path.clone()
        } else {
            format!("/{}", self.config.health_path)
        };
        format!("http://127.0.0.1:{}{}", self.config.port, path)
    }

    /// Validates whether the configured backend language is supported on the target platform.
    pub fn validate_target(&self, is_mobile: bool) -> Result<(), AdapterError> {
        if is_mobile && matches!(self.config.language, BackendLanguage::Go | BackendLanguage::Python) {
            return Err(AdapterError::UnsupportedTarget(self.config.language));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(language: BackendLanguage, entrypoint: &str, port: u16, health_path: &str) -> BackendAdapter {
        BackendAdapter::new(AdapterConfig {
            language,
            entrypoint: entrypoint.to_string(),
            port,
            health_path: health_path.to_string(),
        })
    }

    #[test]
    fn command_args_match_language() {
        assert_eq!(
            adapter(BackendLanguage::Rust, "Cargo.toml", 8080, "/health").command_args(),
            vec!["cargo", "run", "--manifest-path", "Cargo.toml"]
        );
        assert_eq!(
            adapter(BackendLanguage::Go, "cmd/server/main.go", 8080, "/health").command_args(),
            vec!["go", "run", "cmd/server/main.go"]
        );
        assert_eq!(
            adapter(BackendLanguage::Python, "app.py", 8080, "/health").command_args(),
            vec!["python3", "app.py"]
        );
    }

    #[test]
    fn health_url_normalizes_leading_slash() {
        assert_eq!(
            adapter(BackendLanguage::Go, "main.go", 3000, "healthz").health_url(),
            "http://127.0.0.1:3000/healthz"
        );
        assert_eq!(
            adapter(BackendLanguage::Python, "app.py", 5000, "/ready").health_url(),
            "http://127.0.0.1:5000/ready"
        );
    }

    #[test]
    fn validate_target_rejects_go_and_python_on_mobile() {
        assert!(adapter(BackendLanguage::Rust, "Cargo.toml", 8080, "/health")
            .validate_target(true)
            .is_ok());
        assert_eq!(
            adapter(BackendLanguage::Go, "main.go", 8080, "/health").validate_target(true),
            Err(AdapterError::UnsupportedTarget(BackendLanguage::Go))
        );
        assert_eq!(
            adapter(BackendLanguage::Python, "app.py", 8080, "/health").validate_target(true),
            Err(AdapterError::UnsupportedTarget(BackendLanguage::Python))
        );
        assert!(adapter(BackendLanguage::Go, "main.go", 8080, "/health")
            .validate_target(false)
            .is_ok());
        assert!(adapter(BackendLanguage::Python, "app.py", 8080, "/health")
            .validate_target(false)
            .is_ok());
    }
}
