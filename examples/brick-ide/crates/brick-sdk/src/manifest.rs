use crate::BrickError;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

pub const DEFAULT_UI_ENTRY: &str = "ui/index.html";
pub const DEFAULT_WASM_ENTRY: &str = "plugin.wasm";
pub const DEFAULT_WASM_MEMORY_LIMIT_BYTES: u64 = 16 * 1024 * 1024;
pub const DEFAULT_WASM_FUEL_LIMIT: u64 = 5_000_000;
pub const DEFAULT_SIDECAR_STARTUP_TIMEOUT_MS: u64 = 5_000;

/// Capabilities a Brick may request in `brick.toml` under `[permissions]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Capability {
    FsRead,
    FsWrite,
    BufferRead,
    BufferWrite,
    EventsSubscribe,
    EventsPublish,
    CommandsRegister,
    CommandsExecute,
    UiSlot,
    NetFetch,
    TerminalExec,
    SidecarSpawn,
}

impl Capability {
    /// Returns the canonical `brick.toml` capability string.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::FsRead => "fs:read",
            Self::FsWrite => "fs:write",
            Self::BufferRead => "buffer:read",
            Self::BufferWrite => "buffer:write",
            Self::EventsSubscribe => "events:subscribe",
            Self::EventsPublish => "events:publish",
            Self::CommandsRegister => "commands:register",
            Self::CommandsExecute => "commands:execute",
            Self::UiSlot => "ui:slot",
            Self::NetFetch => "net:fetch",
            Self::TerminalExec => "terminal:exec",
            Self::SidecarSpawn => "sidecar:spawn",
        }
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Capability {
    type Err = BrickError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "fs:read" => Ok(Self::FsRead),
            "fs:write" => Ok(Self::FsWrite),
            "buffer:read" => Ok(Self::BufferRead),
            "buffer:write" => Ok(Self::BufferWrite),
            "events:subscribe" => Ok(Self::EventsSubscribe),
            "events:publish" => Ok(Self::EventsPublish),
            "commands:register" => Ok(Self::CommandsRegister),
            "commands:execute" => Ok(Self::CommandsExecute),
            "ui:slot" => Ok(Self::UiSlot),
            "net:fetch" => Ok(Self::NetFetch),
            "terminal:exec" => Ok(Self::TerminalExec),
            "sidecar:spawn" => Ok(Self::SidecarSpawn),
            other => Err(BrickError::InvalidManifest(format!(
                "unknown capability '{other}'"
            ))),
        }
    }
}

impl Serialize for Capability {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Capability {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        raw.parse::<Self>().map_err(serde::de::Error::custom)
    }
}

/// Extension runtime tier declared in `[brick].tier`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BrickTier {
    Ui,
    Wasm,
    Sidecar,
}

/// Standard UI layout slots managed by `brick-core`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum UiSlot {
    LeftSidebar,
    RightSidebar,
    BottomPanel,
    StatusBar,
    MainEditor,
    CommandPalette,
    Modal,
}

impl UiSlot {
    /// Returns the DOM-safe slug used in `id="slot-<slot_name>"`.
    pub const fn slot_name(&self) -> &'static str {
        match self {
            Self::LeftSidebar => "left-sidebar",
            Self::RightSidebar => "right-sidebar",
            Self::BottomPanel => "bottom-panel",
            Self::StatusBar => "status-bar",
            Self::MainEditor => "main-editor",
            Self::CommandPalette => "command-palette",
            Self::Modal => "modal",
        }
    }
}

pub const BRICK_SDK_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const WASM_ABI_VERSION: u32 = 1;

fn default_enabled() -> bool {
    true
}

fn default_wasm_abi() -> u32 {
    WASM_ABI_VERSION
}

fn default_wasm_entry() -> String {
    DEFAULT_WASM_ENTRY.to_string()
}

fn default_wasm_memory_limit_bytes() -> u64 {
    DEFAULT_WASM_MEMORY_LIMIT_BYTES
}

fn default_wasm_fuel_limit() -> u64 {
    DEFAULT_WASM_FUEL_LIMIT
}

fn default_sidecar_startup_timeout_ms() -> u64 {
    DEFAULT_SIDECAR_STARTUP_TIMEOUT_MS
}

/// Metadata table `[brick]` inside `brick.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrickMetadata {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub version: String,
    pub tier: BrickTier,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub sdk: Option<String>,
}

/// Optional UI contribution table `[ui]` inside `brick.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiConfig {
    pub slot: UiSlot,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub entry: Option<String>,
    #[serde(default)]
    pub island: bool,
}

impl UiConfig {
    /// Returns the configured UI entry path or [`DEFAULT_UI_ENTRY`].
    pub fn entry_or_default(&self) -> &str {
        self.entry.as_deref().unwrap_or(DEFAULT_UI_ENTRY)
    }
}

/// Optional WASM runtime configuration table `[wasm]` inside `brick.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WasmConfig {
    #[serde(default = "default_wasm_entry")]
    pub entry: String,
    #[serde(default = "default_wasm_memory_limit_bytes")]
    pub memory_limit_bytes: u64,
    #[serde(default = "default_wasm_fuel_limit")]
    pub fuel_limit: u64,
    #[serde(default = "default_wasm_abi")]
    pub abi: u32,
}

impl Default for WasmConfig {
    fn default() -> Self {
        Self {
            entry: default_wasm_entry(),
            memory_limit_bytes: default_wasm_memory_limit_bytes(),
            fuel_limit: default_wasm_fuel_limit(),
            abi: default_wasm_abi(),
        }
    }
}

/// Optional theme declaration table `[theme]` inside `brick.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeConfig {
    pub name: String,
    #[serde(default)]
    pub slot: Option<UiSlot>,
    #[serde(default)]
    pub vars: BTreeMap<String, String>,
}

/// Restart policy for Tier 3 sidecar processes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestartPolicy {
    #[default]
    Never,
    OnFailure,
}

/// Sidecar runtime configuration table `[sidecar]` inside `brick.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarConfig {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default = "default_sidecar_startup_timeout_ms")]
    pub startup_timeout_ms: u64,
    #[serde(default)]
    pub restart_policy: RestartPolicy,
}

/// Permissions table `[permissions]` inside `brick.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionsConfig {
    #[serde(default)]
    pub capabilities: Vec<Capability>,
}

/// Parsed and validated `brick.toml` manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrickManifest {
    pub brick: BrickMetadata,
    #[serde(default)]
    pub ui: Option<UiConfig>,
    #[serde(default)]
    pub permissions: PermissionsConfig,
    #[serde(default)]
    pub wasm: Option<WasmConfig>,
    #[serde(default)]
    pub sidecar: Option<SidecarConfig>,
    #[serde(default)]
    pub theme: Option<ThemeConfig>,
}

impl BrickManifest {
    /// Returns `true` if this manifest declares a `[theme]` table.
    pub fn is_theme(&self) -> bool {
        self.theme.is_some()
    }
    /// Parses a `brick.toml` string and validates all manifest and permission constraints.
    pub fn from_toml(input: &str) -> Result<Self, BrickError> {
        let manifest: Self = toml::from_str(input)
            .map_err(|err| BrickError::InvalidManifest(err.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Validates manifest fields and tier/capability constraints.
    pub fn validate(&self) -> Result<(), BrickError> {
        let id = self.brick.id.trim();
        if id.is_empty() {
            return Err(BrickError::InvalidManifest(
                "brick.id must not be empty".to_string(),
            ));
        }

        match self.brick.sdk.as_deref() {
            None => {
                if self.brick.tier != BrickTier::Ui {
                    return Err(BrickError::InvalidManifest(
                        "brick.sdk is required for wasm and sidecar bricks".to_string(),
                    ));
                }
            }
            Some(req) => {
                if !sdk_version_matches(req, BRICK_SDK_VERSION) {
                    return Err(BrickError::InvalidManifest(format!(
                        "brick.sdk requirement '{req}' is incompatible with host brick-sdk {BRICK_SDK_VERSION}"
                    )));
                }
            }
        }

        if let Some(wasm) = &self.wasm {
            if wasm.abi != WASM_ABI_VERSION {
                return Err(BrickError::InvalidManifest(format!(
                    "wasm.abi {} is unsupported (expected {WASM_ABI_VERSION})",
                    wasm.abi
                )));
            }
        }

        if let Some(theme) = &self.theme {
            if theme.name.trim().is_empty() {
                return Err(BrickError::InvalidManifest(
                    "theme.name must not be empty".to_string(),
                ));
            }
            if theme.vars.is_empty() {
                return Err(BrickError::InvalidManifest(
                    "theme.vars must declare at least one CSS variable".to_string(),
                ));
            }
        }
        if id == "core" || id.starts_with("core:") {
            return Err(BrickError::InvalidManifest(format!(
                "brick.id '{}' is reserved for core",
                self.brick.id
            )));
        }
        if self.brick.version.trim().is_empty() {
            return Err(BrickError::InvalidManifest(
                "brick.version must not be empty".to_string(),
            ));
        }
        if let Some(ui) = &self.ui {
            if let Some(entry) = &ui.entry {
                if entry.trim().is_empty() {
                    return Err(BrickError::InvalidManifest(
                        "ui.entry must not be empty".to_string(),
                    ));
                }
            }
        }

        match self.brick.tier {
            BrickTier::Ui => {
                if self.wasm.is_some() {
                    return Err(BrickError::InvalidManifest(format!(
                        "tier 'ui' brick '{}' must not include [wasm] table",
                        self.brick.id
                    )));
                }
                if self.sidecar.is_some() {
                    return Err(BrickError::InvalidManifest(format!(
                        "tier 'ui' brick '{}' must not include [sidecar] table",
                        self.brick.id
                    )));
                }
                self.reject_capabilities("ui", &[Capability::SidecarSpawn, Capability::TerminalExec])?;
            }
            BrickTier::Wasm => {
                if self.sidecar.is_some() {
                    return Err(BrickError::InvalidManifest(format!(
                        "tier 'wasm' brick '{}' must not include [sidecar] table",
                        self.brick.id
                    )));
                }
                if let Some(wasm) = &self.wasm {
                    if wasm.entry.trim().is_empty() {
                        return Err(BrickError::InvalidManifest(
                            "wasm.entry must not be empty".to_string(),
                        ));
                    }
                    if wasm.memory_limit_bytes == 0 {
                        return Err(BrickError::InvalidManifest(
                            "wasm.memory_limit_bytes must be greater than zero".to_string(),
                        ));
                    }
                    if wasm.fuel_limit == 0 {
                        return Err(BrickError::InvalidManifest(
                            "wasm.fuel_limit must be greater than zero".to_string(),
                        ));
                    }
                }
                self.reject_capabilities("wasm", &[Capability::SidecarSpawn, Capability::TerminalExec])?;
            }
            BrickTier::Sidecar => {
                if self.wasm.is_some() {
                    return Err(BrickError::InvalidManifest(format!(
                        "tier 'sidecar' brick '{}' must not include [wasm] table",
                        self.brick.id
                    )));
                }
                let sidecar = self.sidecar.as_ref().ok_or_else(|| {
                    BrickError::InvalidManifest(format!(
                        "tier 'sidecar' brick '{}' must include [sidecar] table",
                        self.brick.id
                    ))
                })?;
                if sidecar.command.trim().is_empty() {
                    return Err(BrickError::InvalidManifest(
                        "sidecar.command must not be empty".to_string(),
                    ));
                }
                if sidecar.startup_timeout_ms == 0 {
                    return Err(BrickError::InvalidManifest(
                        "sidecar.startup_timeout_ms must be greater than zero".to_string(),
                    ));
                }
                if !self.has_capability(&Capability::SidecarSpawn) {
                    return Err(BrickError::InvalidManifest(format!(
                        "tier 'sidecar' brick '{}' must declare 'sidecar:spawn' capability",
                        self.brick.id
                    )));
                }
            }
        }

        Ok(())
    }

    /// Returns `true` if the manifest grants the requested capability.
    pub fn has_capability(&self, cap: &Capability) -> bool {
        self.permissions.capabilities.contains(cap)
    }

    fn reject_capabilities(&self, tier: &str, forbidden: &[Capability]) -> Result<(), BrickError> {
        for cap in &self.permissions.capabilities {
            if forbidden.contains(cap) {
                return Err(BrickError::InvalidManifest(format!(
                    "tier '{tier}' brick '{}' cannot request capability '{cap}'",
                    self.brick.id
                )));
            }
        }
        Ok(())
    }
}

fn sdk_version_matches(req: &str, host: &str) -> bool {
    let parse_ver = |s: &str| -> Option<(u64, u64, u64)> {
        let mut parts = s.trim().split('.');
        let maj = parts.next()?.parse().ok()?;
        let min = parts.next().unwrap_or("0").parse().ok()?;
        let pat = parts.next().unwrap_or("0").parse().ok()?;
        Some((maj, min, pat))
    };

    let Some(host_v) = parse_ver(host) else {
        return false;
    };
    let req = req.trim();
    if let Some(rest) = req.strip_prefix('^') {
        let Some(req_v) = parse_ver(rest) else {
            return false;
        };
        if req_v.0 == 0 {
            host_v.0 == 0 && host_v.1 == req_v.1 && host_v.2 >= req_v.2
        } else {
            host_v.0 == req_v.0 && (host_v.1, host_v.2) >= (req_v.1, req_v.2)
        }
    } else if let Some(rest) = req.strip_prefix(">=") {
        parse_ver(rest).is_some_and(|req_v| host_v >= req_v)
    } else {
        parse_ver(req).is_some_and(|req_v| host_v == req_v)
    }
}
