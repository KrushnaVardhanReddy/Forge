use crate::host::{validate_relative_subpath, BrickHost};
use crate::sidecar::SidecarBrickAdapter;
use crate::wasm::WasmBrickAdapter;
use brick_sdk::{
    BrickContext, BrickError, BrickExtension, BrickManifest, BrickTier, HtmlFragment, UiSlot,
    DEFAULT_WASM_ENTRY,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// Configuration for runtime Brick discovery across workspace and user plugin directories.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoveryConfig {
    pub workspace_root: Option<PathBuf>,
    pub user_plugins_dir: Option<PathBuf>,
    pub allow_workspace_override: bool,
}

impl DiscoveryConfig {
    /// Creates a discovery configuration targeting `<workspace_root>/bricks` and default user plugins.
    pub fn with_workspace(workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            workspace_root: Some(workspace_root.into()),
            user_plugins_dir: None,
            allow_workspace_override: false,
        }
    }

    /// Resolves the user plugins directory from config, `$BRICK_PLUGINS_DIR`, or `$HOME/.brick/plugins`.
    pub fn resolve_user_plugins_dir(&self) -> Option<PathBuf> {
        if let Some(dir) = &self.user_plugins_dir {
            return Some(dir.clone());
        }
        default_user_plugins_dir()
    }
}

/// Resolves `$BRICK_PLUGINS_DIR` if non-empty, otherwise `$HOME/.brick/plugins`.
pub fn default_user_plugins_dir() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("BRICK_PLUGINS_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".brick").join("plugins"))
}

/// Failure details recorded when a discovered Brick package cannot be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadFailure {
    pub brick_id: Option<String>,
    pub path: PathBuf,
    pub error: String,
}

/// Summary returned by [`BrickLoader::load_all`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadReport {
    pub loaded: Vec<String>,
    pub skipped: Vec<PathBuf>,
    pub failed: Vec<LoadFailure>,
}

/// Metadata describing a Brick package installed in a plugins directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledBrickInfo {
    pub name: String,
    pub path: PathBuf,
    pub manifest: BrickManifest,
}

/// Catalog entry produced by [`BrickLoader::discover`] without activating the Brick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredBrick {
    pub id: Option<String>,
    pub dir_name: String,
    pub path: PathBuf,
    pub source: String,
    pub manifest: Option<BrickManifest>,
    pub enabled: bool,
    pub error: Option<String>,
}

/// Persisted user preferences for active Theme Brick, user slot overrides, session, and disabled bricks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrickUserConfig {
    #[serde(default)]
    pub active_theme: Option<String>,
    #[serde(default)]
    pub slot_overrides: BTreeMap<String, UiSlot>,
    #[serde(default)]
    pub workspace_root: Option<String>,
    #[serde(default)]
    pub open_buffers: Vec<String>,
    #[serde(default)]
    pub active_buffer_path: Option<String>,
    #[serde(default)]
    pub disabled_bricks: Vec<String>,
}

/// Minimal persisted editor settings (`settings.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrickSettings {
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default = "default_tab_size")]
    pub tab_size: u8,
    #[serde(default = "default_font_size")]
    pub font_size: u16,
}

fn default_tab_size() -> u8 {
    4
}

fn default_font_size() -> u16 {
    14
}

impl Default for BrickSettings {
    fn default() -> Self {
        Self {
            theme: None,
            tab_size: default_tab_size(),
            font_size: default_font_size(),
        }
    }
}

impl BrickSettings {
    /// Resolves `$BRICK_CONFIG_DIR/settings.json` or `$HOME/.brick/settings.json`.
    pub fn default_path() -> Option<PathBuf> {
        if let Ok(custom) = std::env::var("BRICK_CONFIG_DIR") {
            let trimmed = custom.trim();
            if !trimmed.is_empty() {
                return Some(PathBuf::from(trimmed).join("settings.json"));
            }
        }
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".brick").join("settings.json"))
    }

    /// Loads settings from `path`, returning `Default` if the file does not exist.
    pub fn load_from_path(path: &Path) -> Result<Self, BrickError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path).map_err(|err| {
            BrickError::Internal(format!(
                "failed to read settings '{}': {err}",
                path.display()
            ))
        })?;
        serde_json::from_str(&raw).map_err(|err| {
            BrickError::InvalidManifest(format!(
                "failed to parse settings '{}': {err}",
                path.display()
            ))
        })
    }

    /// Persists settings to `path`, creating parent directories if necessary.
    pub fn save_to_path(&self, path: &Path) -> Result<(), BrickError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                BrickError::Internal(format!(
                    "failed to create settings dir '{}': {err}",
                    parent.display()
                ))
            })?;
        }
        let body = serde_json::to_string_pretty(self).map_err(|err| {
            BrickError::Internal(format!("failed to serialize settings: {err}"))
        })?;
        fs::write(path, body).map_err(|err| {
            BrickError::Internal(format!(
                "failed to write settings '{}': {err}",
                path.display()
            ))
        })
    }
}

impl BrickUserConfig {
    /// Resolves `$BRICK_CONFIG_DIR/config.toml` or `$HOME/.brick/config.toml`.
    pub fn default_path() -> Option<PathBuf> {
        if let Ok(custom) = std::env::var("BRICK_CONFIG_DIR") {
            let trimmed = custom.trim();
            if !trimmed.is_empty() {
                return Some(PathBuf::from(trimmed).join("config.toml"));
            }
        }
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".brick").join("config.toml"))
    }

    /// Loads user configuration from `path`, returning `Default` if the file does not exist.
    pub fn load_from_path(path: &Path) -> Result<Self, BrickError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path).map_err(|err| {
            BrickError::Internal(format!(
                "failed to read user config '{}': {err}",
                path.display()
            ))
        })?;
        toml::from_str(&raw).map_err(|err| {
            BrickError::InvalidManifest(format!(
                "failed to parse user config '{}': {err}",
                path.display()
            ))
        })
    }

    /// Persists user configuration to `path`, creating parent directories if necessary.
    pub fn save_to_path(&self, path: &Path) -> Result<(), BrickError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                BrickError::Internal(format!(
                    "failed to create config dir '{}': {err}",
                    parent.display()
                ))
            })?;
        }
        let body = toml::to_string_pretty(self).map_err(|err| {
            BrickError::Internal(format!("failed to serialize user config: {err}"))
        })?;
        fs::write(path, body).map_err(|err| {
            BrickError::Internal(format!(
                "failed to write user config '{}': {err}",
                path.display()
            ))
        })
    }

    /// Applies stored slot overrides onto `host` before or after Bricks are loaded.
    pub fn apply_to_host(&self, host: &BrickHost) -> Result<(), BrickError> {
        for (brick_id, slot) in &self.slot_overrides {
            host.set_brick_slot(brick_id, *slot)?;
        }
        Ok(())
    }

    /// Updates `slot_overrides` from the current override map on `host`.
    pub fn sync_from_host(&mut self, host: &BrickHost) {
        self.slot_overrides = host.slot_overrides().into_iter().collect();
    }
}

/// Resolves `rel_path` and guarantees it canonically resides as a regular file inside `brick_dir`.
pub fn confine_package_path(brick_dir: &Path, rel_path: &str) -> Result<PathBuf, BrickError> {
    validate_relative_subpath(rel_path, false).map_err(|err| {
        BrickError::InvalidManifest(format!("invalid package path '{rel_path}': {err}"))
    })?;

    let canon_dir = fs::canonicalize(brick_dir).map_err(|err| {
        BrickError::InvalidManifest(format!(
            "brick directory '{}' cannot be resolved: {err}",
            brick_dir.display()
        ))
    })?;
    let candidate = canon_dir.join(rel_path);
    let canon_target = fs::canonicalize(&candidate).map_err(|err| {
        BrickError::InvalidManifest(format!(
            "entry path '{rel_path}' missing or unreadable inside '{}': {err}",
            brick_dir.display()
        ))
    })?;

    if !canon_target.starts_with(&canon_dir) {
        return Err(BrickError::InvalidManifest(format!(
            "entry path '{rel_path}' escapes brick directory '{}'",
            brick_dir.display()
        )));
    }
    if !canon_target.is_file() {
        return Err(BrickError::InvalidManifest(format!(
            "entry path '{rel_path}' inside '{}' is not a regular file",
            brick_dir.display()
        )));
    }

    Ok(canon_target)
}

/// Tier 1 runtime adapter serving HTML/HTMX/Alpine.js fragments directly from `ui/index.html`.
pub struct UiOnlyBrickAdapter {
    manifest: BrickManifest,
    brick_dir: PathBuf,
    entry_rel: String,
}

impl UiOnlyBrickAdapter {
    /// Validates a Tier 1 Brick manifest and verifies its confined UI entry file is readable UTF-8.
    pub fn new(manifest: BrickManifest, brick_dir: impl Into<PathBuf>) -> Result<Self, BrickError> {
        manifest.validate()?;
        if manifest.brick.tier != BrickTier::Ui {
            return Err(BrickError::InvalidManifest(format!(
                "UiOnlyBrickAdapter requires tier 'ui', got '{:?}'",
                manifest.brick.tier
            )));
        }

        let ui = manifest.ui.as_ref().ok_or_else(|| {
            BrickError::InvalidManifest(format!(
                "tier 'ui' brick '{}' must declare a [ui] slot table",
                manifest.brick.id
            ))
        })?;
        let brick_dir = brick_dir.into();
        let entry_rel = ui.entry_or_default().to_string();

        let adapter = Self {
            manifest,
            brick_dir,
            entry_rel,
        };
        let _ = adapter.read_entry_html()?;
        Ok(adapter)
    }

    fn read_entry_html(&self) -> Result<String, BrickError> {
        let entry_path = confine_package_path(&self.brick_dir, &self.entry_rel)?;
        fs::read_to_string(&entry_path).map_err(|err| {
            BrickError::InvalidManifest(format!(
                "failed to read UI entry '{}': {err}",
                entry_path.display()
            ))
        })
    }
}

impl BrickExtension for UiOnlyBrickAdapter {
    fn id(&self) -> &str {
        &self.manifest.brick.id
    }

    fn on_load(&self, _ctx: &dyn BrickContext) -> Result<(), BrickError> {
        let _ = self.read_entry_html()?;
        Ok(())
    }

    fn render_slot(
        &self,
        _slot: UiSlot,
        _ctx: &dyn BrickContext,
    ) -> Result<Option<HtmlFragment>, BrickError> {
        let html = self.read_entry_html()?;
        Ok(Some(HtmlFragment::new(html)))
    }
}

/// Discovers and dynamically loads Brick packages from disk into [`BrickHost`].
pub struct BrickLoader;

impl BrickLoader {
    /// Scans configured plugin roots and returns the discovered Brick catalog without loading or spawning any Bricks.
    pub fn discover(config: &DiscoveryConfig) -> Vec<DiscoveredBrick> {
        let mut catalog = Vec::new();
        let mut seen_ids = HashSet::new();
        let mut workspace_ids = HashSet::new();

        if let Some(ws_root) = &config.workspace_root {
            let ws_bricks_root = ws_root.join("bricks");
            Self::discover_root(
                &ws_bricks_root,
                "workspace",
                true,
                config.allow_workspace_override,
                &mut workspace_ids,
                &mut seen_ids,
                &mut catalog,
            );
        }

        if let Some(user_root) = config.resolve_user_plugins_dir() {
            Self::discover_root(
                &user_root,
                "user",
                false,
                config.allow_workspace_override,
                &mut workspace_ids,
                &mut seen_ids,
                &mut catalog,
            );
        }

        catalog
    }

    fn discover_root(
        root: &Path,
        source: &str,
        is_workspace_root: bool,
        allow_workspace_override: bool,
        workspace_ids: &mut HashSet<String>,
        seen_ids: &mut HashSet<String>,
        out: &mut Vec<DiscoveredBrick>,
    ) {
        let Ok(dirs) = Self::discover_package_dirs(root) else {
            return;
        };

        for dir in dirs {
            let dir_name = dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();

            let manifest = match read_package_manifest(&dir) {
                Ok(manifest) => manifest,
                Err(err) => {
                    out.push(DiscoveredBrick {
                        id: None,
                        dir_name,
                        path: dir,
                        source: source.to_string(),
                        manifest: None,
                        enabled: false,
                        error: Some(err.to_string()),
                    });
                    continue;
                }
            };

            let brick_id = manifest.brick.id.clone();
            if !is_workspace_root && allow_workspace_override && workspace_ids.contains(&brick_id) {
                continue;
            }

            let enabled = manifest.brick.enabled;
            let error = if !seen_ids.insert(brick_id.clone()) {
                Some(
                    BrickError::AlreadyExists(format!(
                        "brick '{brick_id}' is already discovered"
                    ))
                    .to_string(),
                )
            } else if let Err(err) = validate_package_assets(&manifest, &dir) {
                Some(err.to_string())
            } else {
                if is_workspace_root {
                    workspace_ids.insert(brick_id.clone());
                }
                None
            };

            out.push(DiscoveredBrick {
                id: Some(brick_id),
                dir_name,
                path: dir,
                source: source.to_string(),
                manifest: Some(manifest),
                enabled,
                error,
            });
        }
    }

    /// Scans `<workspace_root>/bricks` and user plugins directories in deterministic order.
    pub fn load_all(host: &Arc<BrickHost>, config: &DiscoveryConfig) -> LoadReport {
        let mut report = LoadReport::default();
        let mut workspace_ids = HashSet::new();

        if let Some(ws_root) = &config.workspace_root {
            let ws_bricks_root = ws_root.join("bricks");
            Self::scan_root(
                host,
                &ws_bricks_root,
                true,
                config.allow_workspace_override,
                &mut workspace_ids,
                &mut report,
            );
        }

        if let Some(user_root) = config.resolve_user_plugins_dir() {
            Self::scan_root(
                host,
                &user_root,
                false,
                config.allow_workspace_override,
                &mut workspace_ids,
                &mut report,
            );
        }

        report
    }

    /// Loads a single Brick package directory into `host`.
    pub fn load_from_dir(host: &Arc<BrickHost>, brick_dir: &Path) -> Result<String, BrickError> {
        let manifest = read_package_manifest(brick_dir)?;
        if !manifest.brick.enabled {
            return Err(BrickError::InvalidManifest(format!(
                "brick '{}' is disabled",
                manifest.brick.id
            )));
        }
        Self::load_manifest(host, manifest, brick_dir)
    }

    /// Returns immediate child directories under `root` containing `brick.toml`, sorted lexicographically.
    pub fn discover_package_dirs(root: &Path) -> Result<Vec<PathBuf>, BrickError> {
        if !root.is_dir() {
            return Ok(Vec::new());
        }

        let entries = fs::read_dir(root).map_err(|err| {
            BrickError::Internal(format!(
                "failed to scan plugin root '{}': {err}",
                root.display()
            ))
        })?;

        let mut dirs: Vec<(String, PathBuf)> = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|err| {
                BrickError::Internal(format!("failed reading directory entry: {err}"))
            })?;
            let path = entry.path();
            if path.is_dir() && path.join("brick.toml").is_file() {
                let name = entry.file_name().to_string_lossy().into_owned();
                dirs.push((name, path));
            }
        }

        dirs.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(dirs.into_iter().map(|(_, p)| p).collect())
    }

    fn scan_root(
        host: &Arc<BrickHost>,
        root: &Path,
        is_workspace_root: bool,
        allow_workspace_override: bool,
        workspace_ids: &mut HashSet<String>,
        report: &mut LoadReport,
    ) {
        let dirs = match Self::discover_package_dirs(root) {
            Ok(dirs) => dirs,
            Err(err) => {
                Self::emit_load_error(host, None, root, &err);
                report.failed.push(LoadFailure {
                    brick_id: None,
                    path: root.to_path_buf(),
                    error: err.to_string(),
                });
                return;
            }
        };

        for dir in dirs {
            let manifest = match read_package_manifest(&dir) {
                Ok(manifest) => manifest,
                Err(err) => {
                    Self::emit_load_error(host, None, &dir, &err);
                    report.failed.push(LoadFailure {
                        brick_id: None,
                        path: dir,
                        error: err.to_string(),
                    });
                    continue;
                }
            };

            if !manifest.brick.enabled {
                report.skipped.push(dir);
                continue;
            }

            let brick_id = manifest.brick.id.clone();
            if !is_workspace_root && allow_workspace_override && workspace_ids.contains(&brick_id) {
                report.skipped.push(dir);
                continue;
            }

            match Self::load_manifest(host, manifest, &dir) {
                Ok(loaded_id) => {
                    if is_workspace_root {
                        workspace_ids.insert(loaded_id.clone());
                    }
                    report.loaded.push(loaded_id);
                }
                Err(err) => {
                    Self::emit_load_error(host, Some(&brick_id), &dir, &err);
                    report.failed.push(LoadFailure {
                        brick_id: Some(brick_id),
                        path: dir,
                        error: err.to_string(),
                    });
                }
            }
        }
    }

    fn load_manifest(
        host: &Arc<BrickHost>,
        manifest: BrickManifest,
        brick_dir: &Path,
    ) -> Result<String, BrickError> {
        let brick_id = manifest.brick.id.clone();
        validate_package_assets(&manifest, brick_dir)?;

        let extension: Arc<dyn BrickExtension> = match manifest.brick.tier {
            BrickTier::Ui => Arc::new(UiOnlyBrickAdapter::new(manifest.clone(), brick_dir)?),
            BrickTier::Wasm => Arc::new(WasmBrickAdapter::new_with_bus(
                manifest.clone(),
                brick_dir,
                Some(Arc::downgrade(host.bus())),
            )?),
            BrickTier::Sidecar => Arc::new(SidecarBrickAdapter::new_with_host(
                manifest.clone(),
                brick_dir,
                Some(Arc::downgrade(host)),
            )?),
        };

        host.load_brick(manifest, extension)?;
        Ok(brick_id)
    }

    fn emit_load_error(host: &BrickHost, brick_id: Option<&str>, path: &Path, err: &BrickError) {
        let _ = host.bus().publish(
            "core",
            "brick:error",
            json!({
                "brick_id": brick_id.unwrap_or("<unknown>"),
                "path": path.to_string_lossy(),
                "error": err.to_string(),
            }),
        );
    }
}

/// Helper for validating, installing, listing, and removing Brick packages in a plugins directory.
pub struct BrickInstaller {
    plugins_dir: PathBuf,
}

impl BrickInstaller {
    /// Creates an installer targeting `plugins_dir`.
    pub fn new(plugins_dir: impl Into<PathBuf>) -> Self {
        Self {
            plugins_dir: plugins_dir.into(),
        }
    }

    /// Creates an installer targeting `$BRICK_PLUGINS_DIR` or `$HOME/.brick/plugins`.
    pub fn from_env() -> Result<Self, BrickError> {
        let dir = default_user_plugins_dir().ok_or_else(|| {
            BrickError::NotFound(
                "neither BRICK_PLUGINS_DIR nor HOME is set to locate plugins directory".into(),
            )
        })?;
        Ok(Self::new(dir))
    }

    pub fn plugins_dir(&self) -> &Path {
        &self.plugins_dir
    }

    /// Validates `source_dir` and copies it into `<plugins_dir>/<name>/`, preserving permissions.
    pub fn install(
        &self,
        source_dir: &Path,
        target_name: Option<&str>,
    ) -> Result<InstalledBrickInfo, BrickError> {
        if !source_dir.is_dir() {
            return Err(BrickError::NotFound(format!(
                "source brick directory '{}' does not exist",
                source_dir.display()
            )));
        }

        let manifest = read_package_manifest(source_dir)?;
        validate_package_assets(&manifest, source_dir)?;

        let dir_name = match target_name {
            Some(name) => validate_install_dir_name(name)?.to_string(),
            None => {
                let raw = source_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(|| {
                        BrickError::InvalidInput(format!(
                            "cannot infer target directory name from '{}'",
                            source_dir.display()
                        ))
                    })?;
                validate_install_dir_name(raw)?.to_string()
            }
        };

        fs::create_dir_all(&self.plugins_dir).map_err(|err| {
            BrickError::Internal(format!(
                "failed to create plugins dir '{}': {err}",
                self.plugins_dir.display()
            ))
        })?;

        let dest_dir = self.plugins_dir.join(&dir_name);
        if dest_dir.exists() {
            return Err(BrickError::AlreadyExists(format!(
                "brick package '{}' is already installed at '{}'",
                dir_name,
                dest_dir.display()
            )));
        }

        if let Err(err) = copy_package_dir(source_dir, &dest_dir) {
            let _ = fs::remove_dir_all(&dest_dir);
            return Err(err);
        }

        Ok(InstalledBrickInfo {
            name: dir_name,
            path: dest_dir,
            manifest,
        })
    }

    /// Lists valid Brick packages installed in `plugins_dir`, sorted lexicographically by name.
    pub fn list(&self) -> Result<Vec<InstalledBrickInfo>, BrickError> {
        let dirs = BrickLoader::discover_package_dirs(&self.plugins_dir)?;
        let mut installed = Vec::new();
        for path in dirs {
            let manifest = read_package_manifest(&path)?;
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            installed.push(InstalledBrickInfo {
                name,
                path,
                manifest,
            });
        }
        Ok(installed)
    }

    /// Removes an installed Brick package by directory name.
    pub fn remove(&self, name: &str) -> Result<(), BrickError> {
        let safe_name = validate_install_dir_name(name)?;
        let target = self.plugins_dir.join(safe_name);
        if !target.exists() {
            return Err(BrickError::NotFound(format!(
                "installed brick '{safe_name}' not found"
            )));
        }
        fs::remove_dir_all(&target).map_err(|err| {
            BrickError::Internal(format!(
                "failed to remove installed brick '{}': {err}",
                target.display()
            ))
        })
    }
}

fn read_package_manifest(brick_dir: &Path) -> Result<BrickManifest, BrickError> {
    let manifest_path = brick_dir.join("brick.toml");
    let raw = fs::read_to_string(&manifest_path).map_err(|err| {
        BrickError::InvalidManifest(format!(
            "failed to read '{}': {err}",
            manifest_path.display()
        ))
    })?;
    BrickManifest::from_toml(&raw)
}

fn validate_package_assets(manifest: &BrickManifest, brick_dir: &Path) -> Result<(), BrickError> {
    match manifest.brick.tier {
        BrickTier::Ui => {
            let ui = manifest.ui.as_ref().ok_or_else(|| {
                BrickError::InvalidManifest(format!(
                    "tier 'ui' brick '{}' must declare [ui]",
                    manifest.brick.id
                ))
            })?;
            let _ = confine_package_path(brick_dir, ui.entry_or_default())?;
        }
        BrickTier::Wasm => {
            let entry = manifest
                .wasm
                .as_ref()
                .map(|w| w.entry.as_str())
                .unwrap_or(DEFAULT_WASM_ENTRY);
            let _ = confine_package_path(brick_dir, entry)?;
        }
        BrickTier::Sidecar => {
            if let Some(ui) = &manifest.ui {
                if let Some(entry) = &ui.entry {
                    let _ = confine_package_path(brick_dir, entry)?;
                }
            }
            let sidecar = manifest.sidecar.as_ref().ok_or_else(|| {
                BrickError::InvalidManifest(format!(
                    "tier 'sidecar' brick '{}' must declare [sidecar]",
                    manifest.brick.id
                ))
            })?;
            let cmd = sidecar.command.trim();
            if cmd.contains('/') || cmd.contains('\\') || cmd.starts_with('.') {
                let _ = confine_package_path(brick_dir, cmd)?;
            }
        }
    }
    Ok(())
}

fn validate_install_dir_name(name: &str) -> Result<&str, BrickError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed != name {
        return Err(BrickError::InvalidInput(
            "package directory name must be non-empty without surrounding whitespace".into(),
        ));
    }
    if name.contains('/') || name.contains('\\') {
        return Err(BrickError::InvalidInput(format!(
            "package directory name '{name}' must not contain path separators"
        )));
    }
    let mut comps = Path::new(name).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(name),
        _ => Err(BrickError::InvalidInput(format!(
            "invalid package directory name '{name}'"
        ))),
    }
}

fn copy_package_dir(src: &Path, dst: &Path) -> Result<(), BrickError> {
    let canon_src = fs::canonicalize(src).map_err(|err| {
        BrickError::Internal(format!("failed to canonicalize '{}': {err}", src.display()))
    })?;
    copy_dir_recursive(&canon_src, &canon_src, dst)
}

fn copy_dir_recursive(root_src: &Path, src: &Path, dst: &Path) -> Result<(), BrickError> {
    fs::create_dir_all(dst).map_err(|err| {
        BrickError::Internal(format!("failed to create '{}': {err}", dst.display()))
    })?;

    let entries = fs::read_dir(src).map_err(|err| {
        BrickError::Internal(format!("failed to read '{}': {err}", src.display()))
    })?;

    for item in entries {
        let entry = item.map_err(|err| {
            BrickError::Internal(format!("failed reading directory entry: {err}"))
        })?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == ".git" || name_str == "target" {
            continue;
        }

        let src_path = entry.path();
        let dst_path = dst.join(&name);
        let file_type = entry.file_type().map_err(|err| {
            BrickError::Internal(format!("failed reading file type for '{}': {err}", src_path.display()))
        })?;

        if file_type.is_symlink() {
            let canon = fs::canonicalize(&src_path).map_err(|err| {
                BrickError::InvalidManifest(format!(
                    "broken symlink '{}' in package: {err}",
                    src_path.display()
                ))
            })?;
            if !canon.starts_with(root_src) {
                return Err(BrickError::InvalidManifest(format!(
                    "symlink '{}' escapes brick package directory",
                    src_path.display()
                )));
            }
            if canon.is_dir() {
                copy_dir_recursive(root_src, &canon, &dst_path)?;
            } else {
                copy_file_with_perms(&canon, &dst_path)?;
            }
        } else if file_type.is_dir() {
            copy_dir_recursive(root_src, &src_path, &dst_path)?;
        } else if file_type.is_file() {
            copy_file_with_perms(&src_path, &dst_path)?;
        }
    }

    Ok(())
}

fn copy_file_with_perms(src: &Path, dst: &Path) -> Result<(), BrickError> {
    fs::copy(src, dst).map_err(|err| {
        BrickError::Internal(format!(
            "failed to copy '{}' to '{}': {err}",
            src.display(),
            dst.display()
        ))
    })?;
    let perms = fs::metadata(src)
        .map_err(|err| BrickError::Internal(format!("failed to stat '{}': {err}", src.display())))?
        .permissions();
    fs::set_permissions(dst, perms).map_err(|err| {
        BrickError::Internal(format!(
            "failed to preserve permissions on '{}': {err}",
            dst.display()
        ))
    })?;
    Ok(())
}
