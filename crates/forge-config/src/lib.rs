use std::path::Path;

use serde::Deserialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config file: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to parse TOML config: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("invalid configuration: {0}")]
    Validation(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ForgeConfig {
    pub app: AppConfig,
    #[serde(default)]
    pub window: WindowConfig,
    #[serde(default)]
    pub web: WebConfig,
    #[serde(default)]
    pub database: DatabaseConfig,
    #[serde(default)]
    pub permissions: PermissionsConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AppConfig {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct WindowConfig {
    pub title: String,
    pub width: u32,
    pub height: u32,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            title: "Forge App".to_string(),
            width: 1024,
            height: 768,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct WebConfig {
    pub host: String,
    pub port: u16,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 3000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct DatabaseConfig {
    pub path: String,
    pub sync_url: Option<String>,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            path: "data/app.db".to_string(),
            sync_url: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct PermissionsConfig {
    pub dialogs: bool,
    pub notifications: bool,
    pub filesystem: Vec<String>,
}

impl ForgeConfig {
    /// Parses a `ForgeConfig` from a TOML string and validates it.
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(toml_str: &str) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(toml_str)?;
        config.validate()?;
        Ok(config)
    }

    /// Loads and validates a `ForgeConfig` from a TOML file on disk.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let content = std::fs::read_to_string(path)?;
        Self::from_str(&content)
    }

    /// Validates all semantic constraints on the configuration.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.app.name.trim().is_empty() {
            return Err(ConfigError::Validation(
                "app.name must not be empty".to_string(),
            ));
        }
        if self.app.version.trim().is_empty() {
            return Err(ConfigError::Validation(
                "app.version must not be empty".to_string(),
            ));
        }
        if self.window.width == 0 || self.window.height == 0 {
            return Err(ConfigError::Validation(
                "window.width and window.height must be greater than 0".to_string(),
            ));
        }
        if self.web.host.trim().is_empty() {
            return Err(ConfigError::Validation(
                "web.host must not be empty".to_string(),
            ));
        }
        if self.web.port == 0 {
            return Err(ConfigError::Validation(
                "web.port must be greater than 0".to_string(),
            ));
        }
        if self.database.path.trim().is_empty() {
            return Err(ConfigError::Validation(
                "database.path must not be empty".to_string(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_valid_config() {
        let toml = r#"
[app]
name = "my-forge-app"
version = "0.1.0"

[window]
title = "My Forge App"
width = 1280
height = 800

[web]
host = "0.0.0.0"
port = 8080

[database]
path = "db/local.db"
sync_url = "libsql://example.turso.io"

[permissions]
dialogs = true
notifications = true
filesystem = ["./data", "~/Downloads"]
"#;

        let config = ForgeConfig::from_str(toml).expect("valid config should parse");
        assert_eq!(config.app.name, "my-forge-app");
        assert_eq!(config.app.version, "0.1.0");
        assert_eq!(config.window.title, "My Forge App");
        assert_eq!(config.window.width, 1280);
        assert_eq!(config.window.height, 800);
        assert_eq!(config.web.host, "0.0.0.0");
        assert_eq!(config.web.port, 8080);
        assert_eq!(config.database.path, "db/local.db");
        assert_eq!(
            config.database.sync_url.as_deref(),
            Some("libsql://example.turso.io")
        );
        assert!(config.permissions.dialogs);
        assert!(config.permissions.notifications);
        assert_eq!(
            config.permissions.filesystem,
            vec!["./data", "~/Downloads"]
        );
    }

    #[test]
    fn applies_defaults_for_optional_sections() {
        let toml = r#"
[app]
name = "minimal-app"
version = "0.1.0"
"#;

        let config = ForgeConfig::from_str(toml).expect("minimal config should parse");
        assert_eq!(config.window, WindowConfig::default());
        assert_eq!(config.web, WebConfig::default());
        assert_eq!(config.database, DatabaseConfig::default());
        assert_eq!(config.permissions, PermissionsConfig::default());
    }

    #[test]
    fn fails_when_required_app_fields_are_missing() {
        let toml = r#"
[window]
title = "Missing App"
"#;
        let err = ForgeConfig::from_str(toml).unwrap_err();
        assert!(matches!(err, ConfigError::Parse(_)));
    }

    #[test]
    fn fails_on_empty_app_name_or_version() {
        let empty_name = r#"
[app]
name = "   "
version = "0.1.0"
"#;
        assert!(matches!(
            ForgeConfig::from_str(empty_name),
            Err(ConfigError::Validation(_))
        ));

        let empty_version = r#"
[app]
name = "app"
version = ""
"#;
        assert!(matches!(
            ForgeConfig::from_str(empty_version),
            Err(ConfigError::Validation(_))
        ));
    }

    #[test]
    fn fails_on_invalid_window_dimensions_and_port() {
        let zero_width = r#"
[app]
name = "app"
version = "0.1.0"

[window]
width = 0
height = 768
"#;
        assert!(matches!(
            ForgeConfig::from_str(zero_width),
            Err(ConfigError::Validation(_))
        ));

        let zero_port = r#"
[app]
name = "app"
version = "0.1.0"

[web]
port = 0
"#;
        assert!(matches!(
            ForgeConfig::from_str(zero_port),
            Err(ConfigError::Validation(_))
        ));
    }

    #[test]
    fn loads_from_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file_path = dir.path().join("forge.config.toml");
        std::fs::write(
            &file_path,
            r#"
[app]
name = "file-app"
version = "1.2.3"
"#,
        )
        .expect("write config");

        let config = ForgeConfig::from_file(&file_path).expect("from_file should succeed");
        assert_eq!(config.app.name, "file-app");
        assert_eq!(config.app.version, "1.2.3");
    }
}
