use brick_core::loader::{
    BrickLoader, BrickUserConfig, DiscoveredBrick, DiscoveryConfig,
    LoadReport,
};
use brick_core::BrickHost;
use brick_sdk::{
    BrickEvent, BrickManifest, BrickTier, BufferId, BufferSnapshot, TextEdit, UiSlot,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

const MAX_RECENT_EVENTS: usize = 100;
const INITIAL_BUFFER_TEXT: &str =
    "Welcome to BrickIDE!\nType here to test live Buffer -> EventBus -> HTMX updates.\n";

/// Callback invoked whenever a [`BrickEvent`] is published on the core bus.
pub type EventSink = Arc<dyn Fn(&BrickEvent) + Send + Sync>;

/// Serializable summary of a discovered or loaded Brick exposed to the Brick Manager UI and IPC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrickSummary {
    pub id: String,
    pub name: String,
    pub version: String,
    pub tier: BrickTier,
    pub enabled: bool,
    pub loaded: bool,
    pub default_slot: Option<UiSlot>,
    pub active_slot: Option<UiSlot>,
    pub slot_override: Option<UiSlot>,
    pub path: Option<String>,
    pub is_theme: bool,
    pub error: Option<String>,
}

struct AppStateInner {
    host: Arc<BrickHost>,
    events: Mutex<VecDeque<BrickEvent>>,
    event_sink: RwLock<Option<EventSink>>,
    load_report: RwLock<LoadReport>,
    discovery_config: RwLock<DiscoveryConfig>,
    catalog: RwLock<Vec<DiscoveredBrick>>,
    loaded_dirs: RwLock<HashMap<String, PathBuf>>,
    active_theme_brick: RwLock<Option<String>>,
    config_path: RwLock<Option<PathBuf>>,
    search_modal_html: Mutex<Option<String>>,
}

/// Shared Tauri application state bridging the webview UI to [`BrickHost`].
#[derive(Clone)]
pub struct AppState {
    inner: Arc<AppStateInner>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    /// Boots a pure `BrickHost` with no Bricks loaded and opens an initial untitled buffer.
    pub fn new() -> Self {
        let state = Self::init_with_host(BrickHost::new(), DiscoveryConfig::default(), None);
        state
            .inner
            .host
            .buffers()
            .create_untitled(INITIAL_BUFFER_TEXT)
            .expect("failed to create initial untitled buffer");
        state
    }

    /// Boots `BrickHost` rooted at `workspace_root`, discovers available Bricks without auto-loading them, and opens an initial buffer.
    pub fn with_workspace(workspace_root: impl Into<PathBuf>) -> Self {
        let workspace_root = workspace_root.into();
        let config = DiscoveryConfig::with_workspace(&workspace_root);
        Self::with_discovery(Some(workspace_root), config, None)
    }

    /// Boots `BrickHost` with explicit discovery and optional persisted user config path, keeping startup pure (0 Bricks loaded).
    pub fn with_discovery(
        workspace_root: Option<PathBuf>,
        discovery_config: DiscoveryConfig,
        config_path: Option<PathBuf>,
    ) -> Self {
        let host = match &workspace_root {
            Some(root) => BrickHost::with_workspace(root),
            None => BrickHost::new(),
        };
        let state = Self::init_with_host(host, discovery_config, config_path.clone());

        let mut restored_any = false;
        let mut active_restore_path: Option<String> = None;
        if let Some(path) = &config_path {
            if let Ok(user_cfg) = BrickUserConfig::load_from_path(path) {
                let _ = user_cfg.apply_to_host(&state.inner.host);
                active_restore_path = user_cfg.active_buffer_path.clone();
                for rel_path in &user_cfg.open_buffers {
                    match state.dispatch_command("core.open_file", json!({ "path": rel_path })) {
                        Ok(_) => restored_any = true,
                        Err(err) => {
                            let _ = state.inner.host.bus().publish(
                                "core",
                                "brick:error",
                                json!({
                                    "brick_id": "core",
                                    "message": format!("failed to restore buffer '{rel_path}': {err}")
                                }),
                            );
                        }
                    }
                }
            }
        }

        let _ = state.discover_bricks();
        if !restored_any {
            state
                .inner
                .host
                .buffers()
                .create_untitled(INITIAL_BUFFER_TEXT)
                .expect("failed to create initial untitled buffer");
        } else if let Some(active_path) = active_restore_path {
            if let Some(buf) = state
                .list_buffers()
                .into_iter()
                .find(|b| b.path.as_deref() == Some(Path::new(active_path.as_str())))
            {
                let _ = state
                    .inner
                    .host
                    .buffers()
                    .set_active_buffer(buf.id);
            }
        }

        state
    }

    fn init_with_host(
        host: Arc<BrickHost>,
        discovery_config: DiscoveryConfig,
        config_path: Option<PathBuf>,
    ) -> Self {
        let inner = Arc::new(AppStateInner {
            host,
            events: Mutex::new(VecDeque::with_capacity(MAX_RECENT_EVENTS)),
            event_sink: RwLock::new(None),
            load_report: RwLock::new(LoadReport::default()),
            discovery_config: RwLock::new(discovery_config),
            catalog: RwLock::new(Vec::new()),
            loaded_dirs: RwLock::new(HashMap::new()),
            active_theme_brick: RwLock::new(None),
            config_path: RwLock::new(config_path),
            search_modal_html: Mutex::new(None),
        });

        let weak_inner = Arc::downgrade(&inner);
        inner
            .host
            .bus()
            .subscribe(
                "tauri-ui-bridge",
                "*",
                Arc::new(move |event| {
                    if let Some(state) = weak_inner.upgrade() {
                        {
                            let mut log = state.events.lock().expect("events lock poisoned");
                            if log.len() >= MAX_RECENT_EVENTS {
                                log.pop_front();
                            }
                            log.push_back(event.clone());
                        }
                        if let Some(sink) = state
                            .event_sink
                            .read()
                            .expect("event_sink lock poisoned")
                            .as_ref()
                        {
                            sink(event);
                        }
                    }
                    Ok(())
                }),
            )
            .expect("failed to subscribe tauri-ui-bridge");

        Self { inner }
    }

    /// Scans configured plugin roots and updates the discovered-Brick catalog without loading any Bricks.
    pub fn discover_bricks(&self) -> Vec<DiscoveredBrick> {
        let config = self
            .inner
            .discovery_config
            .read()
            .expect("discovery_config lock poisoned")
            .clone();
        let has_roots =
            config.workspace_root.is_some() || config.resolve_user_plugins_dir().is_some();
        let discovered = if has_roots {
            BrickLoader::discover(&config)
        } else {
            Vec::new()
        };
        *self.inner.catalog.write().expect("catalog lock poisoned") = discovered.clone();
        discovered
    }

    /// Lists all discovered and loaded Bricks with their current lifecycle, slot, and theme metadata.
    pub fn list_bricks(&self) -> Vec<BrickSummary> {
        let discovered = self.discover_bricks();
        let loaded_ids = self.inner.host.loaded_bricks();
        let loaded_dirs = self
            .inner
            .loaded_dirs
            .read()
            .expect("loaded_dirs lock poisoned")
            .clone();
        let overrides = self.inner.host.slot_overrides();

        let mut summaries = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        for item in discovered {
            if let Some(manifest) = &item.manifest {
                let id = manifest.brick.id.clone();
                let loaded = loaded_ids.contains(&id);
                let default_slot = manifest.ui.as_ref().map(|u| u.slot);
                let slot_override = overrides.get(&id).copied();
                let active_slot = if loaded {
                    self.inner.host.brick_slot(&id)
                } else {
                    slot_override.or(default_slot)
                };
                let is_theme = manifest.is_theme();

                seen_ids.insert(id.clone());
                summaries.push(BrickSummary {
                    id,
                    name: manifest
                        .brick
                        .name
                        .clone()
                        .unwrap_or_else(|| item.dir_name.clone()),
                    version: manifest.brick.version.clone(),
                    tier: manifest.brick.tier,
                    enabled: item.enabled,
                    loaded,
                    default_slot,
                    active_slot,
                    slot_override,
                    path: Some(item.path.to_string_lossy().into_owned()),
                    is_theme,
                    error: item.error,
                });
            } else {
                summaries.push(BrickSummary {
                    id: item.dir_name.clone(),
                    name: item.dir_name,
                    version: "0.0.0".to_string(),
                    tier: BrickTier::Ui,
                    enabled: false,
                    loaded: false,
                    default_slot: None,
                    active_slot: None,
                    slot_override: None,
                    path: Some(item.path.to_string_lossy().into_owned()),
                    is_theme: false,
                    error: item.error,
                });
            }
        }

        for id in loaded_ids {
            if seen_ids.contains(&id) {
                continue;
            }
            if let Some(manifest) = self.inner.host.brick_manifest(&id) {
                let dir_path = loaded_dirs.get(&id);
                let default_slot = manifest.ui.as_ref().map(|u| u.slot);
                let slot_override = overrides.get(&id).copied();
                let active_slot = self.inner.host.brick_slot(&id);
                let is_theme = dir_path
                    .map(|_| manifest.is_theme())
                    .unwrap_or(false);
                summaries.push(BrickSummary {
                    id: id.clone(),
                    name: manifest.brick.name.clone().unwrap_or(id),
                    version: manifest.brick.version.clone(),
                    tier: manifest.brick.tier,
                    enabled: manifest.brick.enabled,
                    loaded: true,
                    default_slot,
                    active_slot,
                    slot_override,
                    path: dir_path.map(|p| p.to_string_lossy().into_owned()),
                    is_theme,
                    error: None,
                });
            }
        }

        summaries
    }

    /// Explicitly loads a discovered Brick by ID or directory name, returning its updated summary.
    pub fn load_brick(&self, brick_id_or_name: &str) -> Result<BrickSummary, String> {
        let target = brick_id_or_name.trim();
        if target.is_empty() {
            return Err("brick identifier must not be empty".to_string());
        }

        let catalog = self.discover_bricks();
        let entry = catalog
            .into_iter()
            .find(|item| {
                item.error.is_none()
                    && (item.id.as_deref() == Some(target) || item.dir_name == target)
            })
            .ok_or_else(|| format!("brick '{target}' not found or invalid in discovery catalog"))?;

        if !entry.enabled {
            return Err(format!("brick '{target}' is disabled in brick.toml"));
        }

        let loaded_id = self.load_brick_from_path(&entry.path)?;
        self.find_brick_summary(&loaded_id)
            .ok_or_else(|| format!("brick '{loaded_id}' loaded but missing summary"))
    }

    /// Unloads an active Brick by ID and cleans up theme state if it was the active Theme Brick.
    pub fn unload_brick(&self, brick_id: &str) -> Result<(), String> {
        self.inner
            .host
            .unload_brick(brick_id)
            .map_err(|err| err.to_string())?;

        self.inner
            .loaded_dirs
            .write()
            .expect("loaded_dirs lock poisoned")
            .remove(brick_id);
        self.inner
            .load_report
            .write()
            .expect("load_report lock poisoned")
            .loaded
            .retain(|id| id != brick_id);

        let cleared_theme = {
            let mut active = self
                .inner
                .active_theme_brick
                .write()
                .expect("active_theme_brick lock poisoned");
            if active.as_deref() == Some(brick_id) {
                *active = None;
                true
            } else {
                false
            }
        };

        if cleared_theme {
            let _ = self.inner.host.bus().publish(
                "core",
                "brick:theme_changed",
                json!({ "brick_id": serde_json::Value::Null }),
            );
            self.persist_user_config();
        }

        Ok(())
    }

    /// Sets or clears (`slot = None`) a user `UiSlot` override for `brick_id`, returning its summary.
    pub fn set_brick_slot(
        &self,
        brick_id: &str,
        slot: Option<UiSlot>,
    ) -> Result<BrickSummary, String> {
        if self.find_brick_summary(brick_id).is_none() {
            return Err(format!("brick '{brick_id}' not found"));
        }

        match slot {
            Some(target_slot) => self
                .inner
                .host
                .set_brick_slot(brick_id, target_slot)
                .map_err(|err| err.to_string())?,
            None => self
                .inner
                .host
                .clear_brick_slot(brick_id)
                .map_err(|err| err.to_string())?,
        }

        self.persist_user_config();
        self.find_brick_summary(brick_id)
            .ok_or_else(|| format!("brick '{brick_id}' not found"))
    }

    /// Explicitly loads a single Brick package directory into the host, returning its Brick ID.
    pub fn load_brick_from_path(&self, brick_dir: impl AsRef<Path>) -> Result<String, String> {
        let brick_dir = brick_dir.as_ref();
        let manifest_path = brick_dir.join("brick.toml");
        let manifest_raw = fs::read_to_string(&manifest_path)
            .map_err(|err| format!("failed to read '{}': {err}", manifest_path.display()))?;
        let manifest = BrickManifest::from_toml(&manifest_raw).map_err(|err| err.to_string())?;
        if !manifest.brick.enabled {
            return Err(format!("brick '{}' is disabled", manifest.brick.id));
        }
        let is_theme = manifest.is_theme();

        if manifest.brick.id == "@official/search" {
            let _ = self.inner.host.bus().register_command(
                "@official/search",
                "search.open",
                Arc::new(|_cmd, _payload| Ok(json!({ "opened": true }))),
            );
            let _ = self.inner.host.bus().register_command(
                "@official/search",
                "search.replace_all",
                Arc::new(|_cmd, _payload| Ok(json!({ "replaced": true }))),
            );
        }

        if is_theme {
            let previous_theme = self
                .inner
                .active_theme_brick
                .read()
                .expect("active_theme_brick lock poisoned")
                .clone();
            if let Some(prev_id) = previous_theme {
                if prev_id != manifest.brick.id {
                    self.unload_brick(&prev_id)?;
                }
            }
        }

        let brick_id =
            BrickLoader::load_from_dir(&self.inner.host, brick_dir).map_err(|err| err.to_string())?;

        self.inner
            .loaded_dirs
            .write()
            .expect("loaded_dirs lock poisoned")
            .insert(brick_id.clone(), brick_dir.to_path_buf());
        self.inner
            .load_report
            .write()
            .expect("load_report lock poisoned")
            .loaded
            .push(brick_id.clone());

        if manifest.brick.id == "@official/search" {
            let _ = self.inner.host.bus().register_command(
                "@official/search",
                "search.open",
                Arc::new(|_cmd, _payload| Ok(json!({ "opened": true }))),
            );
            let _ = self.inner.host.bus().register_command(
                "@official/search",
                "search.replace_all",
                Arc::new(|_cmd, _payload| Ok(json!({ "replaced": true }))),
            );
        }

        if is_theme {
            *self
                .inner
                .active_theme_brick
                .write()
                .expect("active_theme_brick lock poisoned") = Some(brick_id.clone());
            let _ = self.inner.host.bus().publish(
                "core",
                "brick:theme_changed",
                json!({ "brick_id": brick_id }),
            );
            self.persist_user_config();
        }

        Ok(brick_id)
    }

    fn find_brick_summary(&self, brick_id: &str) -> Option<BrickSummary> {
        self.list_bricks()
            .into_iter()
            .find(|b| b.id == brick_id)
    }

    fn persist_user_config(&self) {
        let Some(path) = self
            .inner
            .config_path
            .read()
            .expect("config_path lock poisoned")
            .clone()
        else {
            return;
        };

        let buffers = self.list_buffers();
        let active_id = self.active_buffer().ok().flatten().map(|b| b.id.0);
        let open_buffers: Vec<String> = buffers
            .iter()
            .filter_map(|b| b.path.as_ref().map(|p| p.to_string_lossy().into_owned()))
            .collect();
        let active_buffer_path = active_id.and_then(|aid| {
            buffers
                .iter()
                .find(|b| b.id.0 == aid)
                .and_then(|b| b.path.as_ref().map(|p| p.to_string_lossy().into_owned()))
        });
        let workspace_root = self
            .inner
            .host
            .workspace_root()
            .map(|p| p.to_string_lossy().into_owned());

        let mut cfg = BrickUserConfig {
            active_theme: self
                .inner
                .active_theme_brick
                .read()
                .expect("active_theme_brick lock poisoned")
                .clone(),
            slot_overrides: Default::default(),
            workspace_root,
            open_buffers,
            active_buffer_path,
            disabled_bricks: Vec::new(),
        };
        cfg.sync_from_host(&self.inner.host);
        let _ = cfg.save_to_path(&path);
    }

    /// Returns the [`LoadReport`] tracking Bricks loaded into this state.
    pub fn load_report(&self) -> LoadReport {
        self.inner
            .load_report
            .read()
            .expect("load_report lock poisoned")
            .clone()
    }

    /// Registers a callback invoked whenever an Event Bus event is published.
    pub fn set_event_sink(&self, sink: EventSink) {
        *self
            .inner
            .event_sink
            .write()
            .expect("event_sink lock poisoned") = Some(sink);
    }

    /// Returns the underlying [`BrickHost`].
    pub fn host(&self) -> &Arc<BrickHost> {
        &self.inner.host
    }

    /// Returns a snapshot of the currently active buffer, if any.
    pub fn active_buffer(&self) -> Result<Option<BufferSnapshot>, String> {
        self.inner
            .host
            .buffers()
            .active_buffer()
            .map_err(|err| err.to_string())
    }

    /// Returns snapshots of all open buffers ordered by `BufferId` ascending.
    pub fn list_buffers(&self) -> Vec<BufferSnapshot> {
        self.inner.host.buffers().list()
    }

    /// Closes `buffer_id`. If it was the last open buffer, creates a fresh untitled buffer.
    pub fn close_buffer(&self, buffer_id: u64) -> Result<(), String> {
        let id = BufferId::new(buffer_id);
        self.inner
            .host
            .buffers()
            .close(id)
            .map_err(|err| err.to_string())?;
        if self.inner.host.buffers().list().is_empty() {
            let new_id = self
                .inner
                .host
                .buffers()
                .create_untitled("")
                .map_err(|err| err.to_string())?;
            self.inner
                .host
                .buffers()
                .set_active_buffer(new_id)
                .map_err(|err| err.to_string())?;
        }
        Ok(())
    }

    /// Reverts `buffer_id` to its on-disk content and returns the updated snapshot.
    pub fn revert_buffer(&self, buffer_id: u64) -> Result<BufferSnapshot, String> {
        let id = BufferId::new(buffer_id);
        self.inner
            .host
            .buffers()
            .revert(id)
            .map_err(|err| err.to_string())?;
        self.inner
            .host
            .buffers()
            .get(id)
            .map_err(|err| err.to_string())
    }

    /// Creates a new untitled buffer and returns its snapshot.
    pub fn create_buffer(&self, initial_content: String) -> Result<BufferSnapshot, String> {
        let id = self
            .inner
            .host
            .buffers()
            .create_untitled(initial_content)
            .map_err(|err| err.to_string())?;
        self.inner
            .host
            .buffers()
            .set_active_buffer(id)
            .map_err(|err| err.to_string())?;
        self.inner
            .host
            .slots()
            .request_refresh(UiSlot::LeftSidebar, None)
            .map_err(|err| err.to_string())?;
        self.inner
            .host
            .buffers()
            .get(id)
            .map_err(|err| err.to_string())
    }

    /// Replaces the full text of `buffer_id` if changed, returning the updated snapshot.
    pub fn set_buffer_content(
        &self,
        buffer_id: BufferId,
        content: String,
    ) -> Result<BufferSnapshot, String> {
        let current = self
            .inner
            .host
            .buffers()
            .get(buffer_id)
            .map_err(|err| err.to_string())?;
        if current.content == content {
            return Ok(current);
        }

        self.inner
            .host
            .buffers()
            .apply_edit(
                buffer_id,
                TextEdit::Replace {
                    start: 0,
                    end: current.content.len(),
                    text: content,
                },
            )
            .map_err(|err| err.to_string())?;

        self.inner
            .host
            .buffers()
            .get(buffer_id)
            .map_err(|err| err.to_string())
    }

    /// Applies an arbitrary [`TextEdit`] to `buffer_id` and returns the updated snapshot.
    pub fn apply_buffer_edit(
        &self,
        buffer_id: BufferId,
        edit: TextEdit,
    ) -> Result<BufferSnapshot, String> {
        self.inner
            .host
            .buffers()
            .apply_edit(buffer_id, edit)
            .map_err(|err| err.to_string())?;
        self.inner
            .host
            .buffers()
            .get(buffer_id)
            .map_err(|err| err.to_string())
    }

    /// Undoes the last edit on `buffer_id` and returns the current snapshot.
    pub fn undo_buffer(&self, buffer_id: BufferId) -> Result<BufferSnapshot, String> {
        self.inner
            .host
            .buffers()
            .undo(buffer_id)
            .map_err(|err| err.to_string())?;
        self.inner
            .host
            .buffers()
            .get(buffer_id)
            .map_err(|err| err.to_string())
    }

    /// Redoes the last undone edit on `buffer_id` and returns the current snapshot.
    pub fn redo_buffer(&self, buffer_id: BufferId) -> Result<BufferSnapshot, String> {
        self.inner
            .host
            .buffers()
            .redo(buffer_id)
            .map_err(|err| err.to_string())?;
        self.inner
            .host
            .buffers()
            .get(buffer_id)
            .map_err(|err| err.to_string())
    }

    /// Marks `buffer_id` as saved (optionally updating its path) and returns the updated snapshot.
    /// Marks buffer `buffer_id` as saved (optionally adopting a workspace-confined path) and returns its snapshot.
    pub fn save_buffer(
        &self,
        buffer_id: BufferId,
        path: Option<String>,
    ) -> Result<BufferSnapshot, String> {
        let resolved_path = match path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            None => None,
            Some(rel_path) => {
                let root = self
                    .inner
                    .host
                    .workspace_root()
                    .and_then(|root| std::fs::canonicalize(&root).ok())
                    .ok_or_else(|| {
                        "save paths require a configured workspace root".to_string()
                    })?;
                // Reject absolute and traversing spellings before any containment check.
                if rel_path.starts_with('/') || rel_path.starts_with('\\') {
                    return Err(format!("absolute save path '{rel_path}' is not allowed"));
                }
                if rel_path
                    .split(['/', '\\'])
                    .any(|segment| segment.trim() == "..")
                {
                    return Err(format!("save path '{rel_path}' escapes workspace root"));
                }
                let candidate = root.join(rel_path);
                if let Some(parent) = candidate.parent() {
                    let canon_parent =
                        std::fs::canonicalize(parent).map_err(|err| err.to_string())?;
                    if !canon_parent.starts_with(&root) {
                        return Err(format!(
                            "save path '{rel_path}' escapes workspace root"
                        ));
                    }
                }
                if let Ok(canon_target) = std::fs::canonicalize(&candidate) {
                    if !canon_target.starts_with(&root) {
                        return Err(format!(
                            "save path '{rel_path}' escapes workspace root"
                        ));
                    }
                }
                Some(candidate)
            }
        };
        self.inner
            .host
            .buffers()
            .save(buffer_id, resolved_path)
            .map_err(|err| err.to_string())?;
        self.inner
            .host
            .buffers()
            .get(buffer_id)
            .map_err(|err| err.to_string())
    }

    /// Renders all mounted Bricks for `slot` as an HTML fragment string.
    pub fn render_slot(&self, slot: UiSlot) -> Result<String, String> {
        if slot == UiSlot::Modal {
            if let Some(html) = self
                .inner
                .search_modal_html
                .lock()
                .expect("search_modal_html lock poisoned")
                .clone()
            {
                return Ok(html);
            }
        }
        let html = self
            .inner
            .host
            .slots()
            .render_slot(slot)
            .map(|frag| frag.into_inner())
            .map_err(|err| err.to_string())?;
        if slot == UiSlot::StatusBar {
            let ws_path = self
                .dispatch_command("core.workspace_info", json!({}))
                .ok()
                .and_then(|v| v["path"].as_str().map(str::to_string))
                .unwrap_or_else(|| "No workspace".to_string());
            let escaped_ws = escape_html(&ws_path);
            let active_buf = self.active_buffer().ok().flatten();
            let file_label = active_buf
                .as_ref()
                .and_then(|b| b.path.as_ref().map(|p| p.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "Untitled".to_string());
            let escaped_file = escape_html(&file_label);
            let (line, col) = active_buf
                .as_ref()
                .map(|b| (b.cursor.line + 1, b.cursor.column + 1))
                .unwrap_or((1, 1));
            return Ok(format!(
                r#"<span class="status-workspace" title="Active workspace">{escaped_ws}</span><span class="status-file" title="Active file">{escaped_file}</span><span class="status-cursor" title="Cursor position">Ln {line}, Col {col}</span>{html}"#
            ));
        }
        Ok(html)
    }

    /// Dispatches a named command on the Event & Command Bus.
    pub fn dispatch_command(
        &self,
        command: &str,
        payload: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        self.inner
            .host
            .bus()
            .dispatch_command(command, payload)
            .map_err(|err| err.to_string())
    }

    /// Routes an HTMX HTTP-style request without payload parameters.
    pub fn handle_htmx_request(&self, method: &str, path: &str) -> Result<String, String> {
        self.handle_htmx_request_with_params(method, path, None)
    }

    /// Routes an HTMX HTTP-style request with optional form/JSON parameters to HTML fragments or JSON.
    pub fn handle_htmx_request_with_params(
        &self,
        method: &str,
        path: &str,
        params: Option<serde_json::Value>,
    ) -> Result<String, String> {
        let method = method.trim().to_ascii_uppercase();
        let clean_path = path.split('?').next().unwrap_or(path).trim();

        if method == "GET" {
            if let Some(slot_slug) = clean_path.strip_prefix("/slots/") {
                let slot = parse_slot_slug(slot_slug)?;
                return self.render_slot(slot);
            }
            if clean_path == "/status-bar" {
                return self.render_slot(UiSlot::StatusBar);
            }
            if clean_path == "/events" {
                return Ok(self.render_events_fragment());
            }
            if clean_path == "/buffers" {
                return Ok(self.render_buffer_tabs_fragment());
            }
            if clean_path == "/buffers/active" {
                let snap = self.active_buffer()?;
                return serde_json::to_string(&snap).map_err(|err| err.to_string());
            }
            if clean_path == "/bricks" {
                return Ok(self.render_brick_manager_fragment());
            }
            if clean_path == "/files/open" {
                return Ok(self.render_open_files_fragment());
            }
            if clean_path == "/files/save" {
                return Ok(self.render_save_as_fragment());
            }
            if clean_path == "/workspace/open" {
                return Ok(self.render_open_workspace_fragment());
            }
            if clean_path == "/files/close" {
                *self
                    .inner
                    .search_modal_html
                    .lock()
                    .expect("search_modal_html lock poisoned") = None;
                return Ok(String::new());
            }
            if clean_path == "/palette" {
                return Ok(self.render_palette_fragment());
            }
        }

        if method == "POST" {
            let payload = params.unwrap_or_else(|| json!({}));
            if clean_path == "/buffers/activate" {
                let id = payload["buffer_id"]
                    .as_u64()
                    .or_else(|| payload["bufferId"].as_u64())
                    .ok_or_else(|| "missing 'buffer_id'".to_string())?;
                self.inner
                    .host
                    .buffers()
                    .set_active_buffer(BufferId::new(id))
                    .map_err(|err| err.to_string())?;
                return Ok(self.render_buffer_tabs_fragment());
            }
            if clean_path == "/buffers/close" {
                let id = payload["buffer_id"]
                    .as_u64()
                    .or_else(|| payload["bufferId"].as_u64())
                    .ok_or_else(|| "missing 'buffer_id'".to_string())?;
                let force = payload["force"].as_bool().unwrap_or(false);
                if !force {
                    if let Some(dirty_buf) = self
                        .list_buffers()
                        .into_iter()
                        .find(|b| b.id.0 == id && b.is_dirty)
                    {
                        let title_owned = dirty_buf
                            .path
                            .as_ref()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "Untitled".to_string());
                        let title = escape_html(&title_owned);
                        return Ok(format!(
                            r##"<div id="dirty-close-modal" class="modal-card" data-buffer-id="{id}">
  <h3>Unsaved Changes</h3>
  <p>Save changes to <strong>{title}</strong> before closing?</p>
  <div class="modal-actions">
    <button type="button" class="btn-primary" data-action="save-and-close" data-buffer-id="{id}">Save</button>
    <button type="button" data-action="save-as-and-close" data-buffer-id="{id}">Save As</button>
    <button type="button" class="btn-danger" hx-post="/buffers/close" hx-vals='{{"buffer_id":{id},"force":true}}' hx-target="#buffer-tabs-host" hx-swap="innerHTML">Discard</button>
    <button type="button" data-action="cancel-modal">Cancel</button>
  </div>
</div>"##
                        ));
                    }
                }
                self.close_buffer(id)?;
                return Ok(self.render_buffer_tabs_fragment());
            }
            if clean_path == "/buffers/revert" {
                let id = payload["buffer_id"]
                    .as_u64()
                    .or_else(|| payload["bufferId"].as_u64())
                    .ok_or_else(|| "missing 'buffer_id'".to_string())?;
                self.revert_buffer(id)?;
                return Ok(self.render_buffer_tabs_fragment());
            }
            if clean_path == "/files/open" {
                let path = match extract_path_payload(&payload) {
                    Ok(path) => path,
                    Err(err) => {
                        return Ok(self.render_modal_error_fragment(&err));
                    }
                };
                return match self.dispatch_command("core.open_file", json!({ "path": path })) {
                    Ok(_) => Ok(String::new()),
                    Err(err) => Ok(self.render_modal_error_fragment(&format!(
                        "Failed to open '{path}': {err}"
                    ))),
                };
            }
            if clean_path == "/files/save" {
                let path = match extract_path_payload(&payload) {
                    Ok(path) => path,
                    Err(err) => {
                        return Ok(self.render_modal_error_fragment(&err));
                    }
                };
                return match self.dispatch_command("core.save_file", json!({ "path": path })) {
                    Ok(_) => Ok(String::new()),
                    Err(err) => Ok(self.render_modal_error_fragment(&format!(
                        "Failed to save '{path}': {err}"
                    ))),
                };
            }
            if clean_path == "/workspace/open" {
                let path = match extract_path_payload(&payload) {
                    Ok(path) => path,
                    Err(err) => {
                        return Ok(self.render_modal_error_fragment(&err));
                    }
                };
                return match self
                    .dispatch_command("core.open_workspace_folder", json!({ "path": path }))
                {
                    Ok(_) => Ok(String::new()),
                    Err(err) => Ok(self.render_modal_error_fragment(&format!(
                        "Failed to open workspace '{path}': {err}"
                    ))),
                };
            }
            if clean_path == "/bricks/load" {
                let id = extract_brick_id(&payload)?;
                let _ = self.load_brick(id)?;
                return Ok(self.render_brick_manager_fragment());
            }
            if clean_path == "/bricks/unload" {
                let id = extract_brick_id(&payload)?;
                self.unload_brick(id)?;
                return Ok(self.render_brick_manager_fragment());
            }
            if clean_path == "/bricks/slot" {
                let id = extract_brick_id(&payload)?;
                let slot = extract_optional_slot(&payload)?;
                let _ = self.set_brick_slot(id, slot)?;
                return Ok(self.render_brick_manager_fragment());
            }
            if clean_path == "/palette/close" {
                return Ok(String::new());
            }
            if let Some(command) = clean_path.strip_prefix("/commands-async/") {
                let req_id = self
                    .inner
                    .host
                    .bus()
                    .dispatch_command_async(command, payload)
                    .map_err(|err| err.to_string())?;
                let escaped_cmd = escape_html(command);
                return Ok(format!(
                    "<div class=\"command-accepted\" data-request-id=\"{req_id}\" data-command=\"{escaped_cmd}\">Accepted {escaped_cmd} (#{req_id})</div>"
                ));
            }
            if let Some(command) = clean_path.strip_prefix("/commands/") {
                if command == "search.open" {
                    let html = self.render_search_modal_fragment(&payload);
                    *self
                        .inner
                        .search_modal_html
                        .lock()
                        .expect("search_modal_html lock poisoned") = Some(html.clone());
                    return Ok(html);
                }
                if command == "search.replace_all" {
                    let html = self.render_search_replace_fragment(&payload);
                    *self
                        .inner
                        .search_modal_html
                        .lock()
                        .expect("search_modal_html lock poisoned") = Some(html.clone());
                    return Ok(html);
                }
                let from_palette =
                    payload.get("_source").and_then(|v| v.as_str()) == Some("palette");
                return match self.dispatch_command(command, payload) {
                    Ok(_) if from_palette => Ok(String::new()),
                    Ok(_) => self.render_slot(UiSlot::LeftSidebar),
                    Err(err) if from_palette => {
                        Ok(self.render_palette_error_fragment(command, &err))
                    }
                    Err(err) => Err(err),
                };
            }
        }

        Err(format!("unknown HTMX route: {method} {clean_path}"))
    }

    /// Returns a snapshot of recent Event Bus events in chronological order.
    pub fn recent_events(&self) -> Vec<BrickEvent> {
        self.inner
            .events
            .lock()
            .expect("events lock poisoned")
            .iter()
            .cloned()
            .collect()
    }

    /// Renders the Command Palette overlay (registered commands + workspace files).
    fn render_palette_fragment(&self) -> String {
        const CAP: usize = 50;
        let commands = self.inner.host.bus().registered_commands();
        let files = self.inner.host.list_workspace_files();
        let total = commands.len() + files.len();

        let mut rows = String::new();
        for (idx, info) in commands.iter().enumerate() {
            let display_label = if info.command == "search.open" {
                "Search Workspace"
            } else {
                info.command.as_str()
            };
            let escaped_cmd = escape_html(&info.command);
            let escaped_label = escape_html(display_label);
            let escaped_owner = escape_html(&info.owner);
            let cmd_js = escape_html(
                &serde_json::to_string(display_label).unwrap_or_else(|_| "\"\"".into()),
            );
            rows.push_str(&format!(
                "<button type=\"button\" class=\"btn-ghost palette-row\" \
hx-post=\"/commands/{escaped_cmd}\" \
hx-vals='{{\"_source\":\"palette\"}}' \
hx-target=\"#slot-command-palette-host\" \
hx-swap=\"innerHTML\" \
x-show=\"matches({cmd_js}, {idx})\" \
style=\"display:flex;justify-content:space-between;align-items:center;width:100%;text-align:left;padding:0.35rem 0.5rem;\">\
<span>{escaped_label}</span>\
<span style=\"font-size:0.7rem;opacity:0.7;\">{escaped_owner}</span>\
</button>"
            ));
        }

        for (f_idx, path) in files.iter().enumerate() {
            let idx = commands.len() + f_idx;
            let escaped_path = escape_html(path);
            let path_js =
                escape_html(&serde_json::to_string(path).unwrap_or_else(|_| "\"\"".into()));
            let vals_json = serde_json::to_string(&json!({ "path": path })).unwrap_or_default();
            let escaped_vals = escape_html(&vals_json);
            rows.push_str(&format!(
                "<button type=\"button\" class=\"btn-ghost palette-row\" \
hx-post=\"/files/open\" \
hx-vals=\"{escaped_vals}\" \
hx-target=\"#slot-command-palette-host\" \
hx-swap=\"innerHTML\" \
x-show=\"matches({path_js}, {idx})\" \
style=\"display:flex;justify-content:space-between;align-items:center;width:100%;text-align:left;padding:0.35rem 0.5rem;\">\
<span>{escaped_path}</span>\
<span style=\"font-size:0.7rem;opacity:0.7;\">file</span>\
</button>"
            ));
        }

        let more_hint = if total > CAP {
            format!(
                "<div x-show=\"query.trim() === ''\" style=\"font-size:0.72rem;opacity:0.7;padding:0.25rem 0.5rem;\">… more ({} total)</div>",
                total
            )
        } else {
            String::new()
        };

        format!(
            "<div class=\"palette-card\" \
x-data=\"{{ query: '', matches(text, idx) {{ const q = this.query.trim().toLowerCase(); if (!q) return idx < {CAP}; let ti = 0; const t = text.toLowerCase(); for (let qi = 0; qi < q.length; qi++) {{ ti = t.indexOf(q[qi], ti); if (ti === -1) return false; ti++; }} return true; }} }}\" \
style=\"position:fixed;inset:0;z-index:45;display:flex;align-items:flex-start;justify-content:center;padding-top:4rem;background:rgba(0,0,0,0.45);\" \
@click.self=\"htmx.ajax('POST', '/palette/close', {{ target: '#slot-command-palette-host', swap: 'innerHTML' }})\">\
<div style=\"width:min(560px, 92vw);max-height:70vh;display:flex;flex-direction:column;background:var(--bg-surface, #1e1e2e);border:1px solid var(--border, #313244);border-radius:8px;padding:0.65rem;box-shadow:0 12px 32px rgba(0,0,0,0.45);\">\
<div style=\"display:flex;gap:0.4rem;align-items:center;margin-bottom:0.45rem;\">\
<input id=\"palette-filter-input\" type=\"text\" x-model=\"query\" autofocus \
placeholder=\"Type a command or file...\" \
@keydown.enter.prevent=\"const btn = $el.closest('.palette-card').querySelector('.palette-row:not([style*=\\\"display: none\\\"])'); if (btn) btn.click();\" \
style=\"flex:1;padding:0.4rem 0.55rem;background:var(--bg-base, #11111b);color:inherit;border:1px solid var(--border, #313244);border-radius:4px;\" />\
<button type=\"button\" class=\"btn-ghost\" hx-post=\"/palette/close\" hx-target=\"#slot-command-palette-host\" hx-swap=\"innerHTML\">Esc</button>\
</div>\
<div style=\"overflow-y:auto;display:flex;flex-direction:column;gap:0.15rem;\">{rows}{more_hint}</div>\
</div>\
</div>"
        )
    }

    /// Renders an error fragment inside the palette host without closing it.
    fn render_palette_error_fragment(&self, command: &str, err: &str) -> String {
        let escaped_cmd = escape_html(command);
        let escaped_err = escape_html(err);
        format!(
            "<div class=\"palette-card\" style=\"position:fixed;inset:0;z-index:45;display:flex;align-items:flex-start;justify-content:center;padding-top:4rem;background:rgba(0,0,0,0.45);\">\
<div style=\"width:min(560px, 92vw);background:var(--bg-surface, #1e1e2e);border:1px solid #f38ba8;border-radius:8px;padding:0.85rem;\">\
<div style=\"display:flex;justify-content:space-between;align-items:center;margin-bottom:0.4rem;\">\
<strong>Command failed: {escaped_cmd}</strong>\
<button type=\"button\" class=\"btn-ghost\" hx-post=\"/palette/close\" hx-target=\"#slot-command-palette-host\" hx-swap=\"innerHTML\">Close</button>\
</div>\
<p style=\"margin:0;color:#f38ba8;font-size:0.85rem;\">{escaped_err}</p>\
</div>\
</div>"
        )
    }

    fn render_search_modal_fragment(&self, payload: &serde_json::Value) -> String {
        let query = payload["query"].as_str().unwrap_or("").trim();
        let is_regex = payload["regex"].as_bool().unwrap_or(false)
            || payload["regex"].as_str() == Some("true");
        let case_sensitive = payload["case_sensitive"].as_bool().unwrap_or(false)
            || payload["case_sensitive"].as_str() == Some("true");
        let file_glob = payload["file_glob"].as_str().unwrap_or("").trim();

        let body = if query.is_empty() {
            "<p class=\"brick-search-empty\">Enter a query to search the workspace.</p>".to_string()
        } else if self.inner.host.workspace_root().is_none() {
            "<p class=\"brick-search-empty\">No workspace configured</p>".to_string()
        } else {
            match self.dispatch_command(
                "core.search_workspace",
                json!({
                    "query": query,
                    "regex": is_regex,
                    "case_sensitive": case_sensitive,
                    "file_glob": if file_glob.is_empty() { serde_json::Value::Null } else { json!(file_glob) },
                }),
            ) {
                Ok(res) => {
                    let matches = res["matches"].as_array().cloned().unwrap_or_default();
                    let truncated = res["truncated"].as_bool().unwrap_or(false);
                    if matches.is_empty() {
                        "<p class=\"brick-search-empty\">No matches found.</p>".to_string()
                    } else {
                        let mut rows = String::new();
                        for m in matches {
                            let path = m["path"].as_str().unwrap_or("");
                            let line = m["line"].as_u64().unwrap_or(1);
                            let col = m["column"].as_u64().unwrap_or(1);
                            let preview = m["preview"].as_str().unwrap_or("");
                            let vals = escape_html(
                                &json!({ "path": path, "line": line, "column": col }).to_string(),
                            );
                            rows.push_str(&format!(
                                "<button type=\"button\" class=\"brick-search-row\" \
hx-post=\"/commands/core.reveal_buffer\" \
hx-vals='{vals}' \
hx-target=\"#slot-modal-host\" \
hx-swap=\"innerHTML\">\
<span class=\"brick-search-loc\">{}:{line}:{col}</span> \
<span class=\"brick-search-preview\">{}</span>\
</button>",
                                escape_html(path),
                                escape_html(preview),
                            ));
                        }
                        if truncated {
                            rows.push_str("<p class=\"brick-search-truncated\">Results truncated at 500 matches.</p>");
                        }
                        rows
                    }
                }
                Err(err) => format!(
                    "<p class=\"brick-search-error\">{}</p>",
                    escape_html(&err)
                ),
            }
        };

        let regex_checked = if is_regex { " checked" } else { "" };
        let case_checked = if case_sensitive { " checked" } else { "" };
        format!(
            "<div class=\"brick-search-modal\">\
<div class=\"brick-search-header\"><strong>Search &amp; Replace</strong>\
<button type=\"button\" hx-post=\"/files/close\" hx-target=\"#slot-modal-host\" hx-swap=\"innerHTML\">Close</button></div>\
<form hx-post=\"/commands/search.open\" hx-target=\"#slot-modal-host\" hx-swap=\"innerHTML\">\
<input type=\"text\" name=\"query\" value=\"{}\" placeholder=\"Search workspace...\" required />\
<input type=\"text\" name=\"file_glob\" value=\"{}\" placeholder=\"Files (e.g. *.rs)\" />\
<label><input type=\"checkbox\" name=\"regex\" value=\"true\"{regex_checked} /> Regex</label>\
<label><input type=\"checkbox\" name=\"case_sensitive\" value=\"true\"{case_checked} /> Case</label>\
<button type=\"submit\">Search</button></form>\
<form hx-post=\"/commands/search.replace_all\" hx-target=\"#slot-modal-host\" hx-swap=\"innerHTML\">\
<input type=\"text\" name=\"find\" placeholder=\"Find in active buffer...\" required />\
<input type=\"text\" name=\"replace\" placeholder=\"Replace with...\" />\
<button type=\"submit\">Replace All</button></form>\
<div class=\"brick-search-results\">{body}</div></div>",
            escape_html(query),
            escape_html(file_glob),
        )
    }

    fn render_search_replace_fragment(&self, payload: &serde_json::Value) -> String {
        let find = payload["find"].as_str().unwrap_or("");
        let replace = payload["replace"].as_str().unwrap_or("");
        let is_regex = payload["regex"].as_bool().unwrap_or(false)
            || payload["regex"].as_str() == Some("true");
        let case_sensitive = payload["case_sensitive"].as_bool().unwrap_or(false)
            || payload["case_sensitive"].as_str() == Some("true");
        let msg = match self.dispatch_command(
            "core.buffer_replace_all",
            json!({
                "find": find,
                "replace": replace,
                "regex": is_regex,
                "case_sensitive": case_sensitive,
            }),
        ) {
            Ok(res) => {
                let count = res["replacements"].as_u64().unwrap_or(0);
                format!("<p class=\"brick-search-status\">Replaced {count} occurrence(s).</p>")
            }
            Err(err) => format!("<p class=\"brick-search-error\">{}</p>", escape_html(&err)),
        };
        format!(
            "<div class=\"brick-search-modal\">\
<div class=\"brick-search-header\"><strong>Search &amp; Replace</strong>\
<button type=\"button\" hx-post=\"/files/close\" hx-target=\"#slot-modal-host\" hx-swap=\"innerHTML\">Close</button></div>\
<div class=\"brick-search-results\">{msg}</div></div>"
        )
    }

    /// Renders the workspace file picker modal body for the Open File flow.
    fn render_open_files_fragment(&self) -> String {
        let files = self.inner.host.list_workspace_files();
        if files.is_empty() {
            return r##"<section class="brick-panel modal-panel" data-modal="open-file">
                    <header class="brick-header">
                        <div><h3>Open File</h3><span class="brick-id">core chrome</span></div>
                        <button type="button" class="btn-ghost" hx-get="/files/close" hx-target="#slot-modal-host" hx-swap="innerHTML">Close</button>
                    </header>
                    <p style="margin:0;color:var(--muted);font-size:0.78rem;">No workspace configured. Open a workspace folder to list files.</p>
                </section>"##
                .to_string();
        }
        const MAX_ROWS: usize = 200;
        let mut rows = String::new();
        for path in files.iter().take(MAX_ROWS) {
            let escaped_path = escape_html(path);
            let vals = serde_json::to_string(&json!({ "path": path }))
                .unwrap_or_else(|_| "{}".to_string());
            let escaped_vals = escape_html(&vals);
            rows.push_str(&format!(
                "<li style=\"list-style:none;\"><button type=\"button\" class=\"btn-ghost file-open-row\" hx-post=\"/files/open\" hx-vals=\"{escaped_vals}\" hx-target=\"#slot-modal-host\" hx-swap=\"innerHTML\">{escaped_path}</button></li>"
            ));
        }
        if files.len() > MAX_ROWS {
            rows.push_str(&format!(
                "<li style=\"list-style:none;color:var(--muted);font-size:0.75rem;\">… {} more files not shown</li>",
                files.len() - MAX_ROWS
            ));
        }
        format!(
            r##"<section class="brick-panel modal-panel" data-modal="open-file">
                <header class="brick-header">
                    <div><h3>Open File</h3><span class="brick-id">workspace files</span></div>
                    <button type="button" class="btn-ghost" hx-get="/files/close" hx-target="#slot-modal-host" hx-swap="innerHTML">Close</button>
                </header>
                <ul style="margin:0.45rem 0 0;padding:0;display:flex;flex-direction:column;gap:0.2rem;max-height:320px;overflow-y:auto;font-size:0.8rem;">{rows}</ul>
            </section>"##
        )
    }

    /// Renders the Save As modal body pre-filled with the active buffer's workspace path.
    fn render_save_as_fragment(&self) -> String {
        let current = self
            .active_buffer()
            .ok()
            .flatten()
            .and_then(|snap| snap.path)
            .and_then(|path| {
                self.inner
                    .host
                    .workspace_root()
                    .and_then(|root| std::fs::canonicalize(&root).ok())
                    .and_then(|canon_root| {
                        path.strip_prefix(&canon_root).ok().map(|p| p.to_path_buf())
                    })
            })
            .map(|rel| rel.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let escaped_current = escape_html(&current);
        format!(
            r##"<section class="brick-panel modal-panel" data-modal="save-as">
                <header class="brick-header">
                    <div><h3>Save As</h3><span class="brick-id">workspace-relative path</span></div>
                    <button type="button" class="btn-ghost" hx-get="/files/close" hx-target="#slot-modal-host" hx-swap="innerHTML">Close</button>
                </header>
                <form hx-post="/files/save" hx-target="#slot-modal-host" hx-swap="innerHTML" style="display:flex;flex-direction:column;gap:0.45rem;margin-top:0.45rem;">
                    <input type="text" name="path" value="{escaped_current}" placeholder="src/new-file.md" style="width:100%;padding:0.35rem 0.5rem;border:1px solid var(--border);border-radius:6px;background:var(--panel-alt);color:var(--text);font-size:0.8rem;" />
                    <div style="display:flex;gap:0.4rem;justify-content:flex-end;">
                        <button type="button" class="btn-ghost" hx-get="/files/close" hx-target="#slot-modal-host" hx-swap="innerHTML">Cancel</button>
                        <button type="submit" class="btn-primary">Save</button>
                    </div>
                </form>
            </section>"##
        )
    }

    fn render_open_workspace_fragment(&self) -> String {
        let current = self
            .dispatch_command("core.workspace_info", json!({}))
            .ok()
            .and_then(|v| v["path"].as_str().map(str::to_string))
            .unwrap_or_default();
        let escaped_current = escape_html(&current);
        format!(
            r##"<section class="brick-panel modal-panel" data-modal="open-workspace">
                <header class="brick-header">
                    <div><h3>Open Folder</h3><span class="brick-id">workspace directory path</span></div>
                    <button type="button" class="btn-ghost" hx-get="/files/close" hx-target="#slot-modal-host" hx-swap="innerHTML">Close</button>
                </header>
                <form hx-post="/workspace/open" hx-target="#slot-modal-host" hx-swap="innerHTML" style="display:flex;flex-direction:column;gap:0.45rem;margin-top:0.45rem;">
                    <input type="text" name="path" value="{escaped_current}" placeholder="/path/to/workspace" style="width:100%;padding:0.35rem 0.5rem;border:1px solid var(--border);border-radius:6px;background:var(--panel-alt);color:var(--text);font-size:0.8rem;" />
                    <div style="display:flex;gap:0.4rem;justify-content:flex-end;">
                        <button type="button" class="btn-ghost" hx-get="/files/close" hx-target="#slot-modal-host" hx-swap="innerHTML">Cancel</button>
                        <button type="submit" class="btn-primary">Open</button>
                    </div>
                </form>
            </section>"##
        )
    }

    /// Renders a modal error body keeping the modal open after a failed open/save action.
    fn render_modal_error_fragment(&self, message: &str) -> String {
        let escaped_message = escape_html(message);
        format!(
            r##"<section class="brick-panel modal-panel" data-modal="error">
                <header class="brick-header">
                    <div><h3>Action Failed</h3><span class="brick-id">core chrome</span></div>
                    <button type="button" class="btn-ghost" hx-get="/files/close" hx-target="#slot-modal-host" hx-swap="innerHTML">Close</button>
                </header>
                <p style="margin:0.45rem 0 0;color:var(--warn);font-size:0.78rem;">{escaped_message}</p>
            </section>"##
        )
    }

    fn render_buffer_tabs_fragment(&self) -> String {
        let active_id = self.inner.host.buffers().active_buffer_id();
        let buffers = self.list_buffers();
        let mut html = String::from(r#"<div class="buffer-tabs" role="tablist">"#);
        for snap in buffers {
            let id = snap.id.as_u64();
            let is_active = active_id == Some(snap.id);
            let raw_title = snap
                .path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| format!("Untitled {id}"));
            let title = escape_html(&raw_title);
            let active_cls = if is_active { " active" } else { "" };
            let dirty_cls = if snap.is_dirty { " dirty" } else { "" };
            let dirty_dot = if snap.is_dirty {
                r#"<span class="tab-dirty-dot" title="Unsaved changes">●</span>"#
            } else {
                ""
            };
            html.push_str(&format!(
                r##"<div class="buffer-tab{active_cls}{dirty_cls}" role="tab" aria-selected="{is_active}"><button type="button" class="tab-activate" hx-post="/buffers/activate" hx-vals='{{"buffer_id":{id}}}' hx-target="#buffer-tabs-host" hx-swap="innerHTML">{title}{dirty_dot}</button><button type="button" class="tab-close" title="Close Buffer" hx-post="/buffers/close" hx-vals='{{"buffer_id":{id}}}' hx-target="#buffer-tabs-host" hx-swap="innerHTML">×</button></div>"##
            ));
        }
        html.push_str("</div>");
        html
    }

    fn render_events_fragment(&self) -> String {
        let events = self.recent_events();
        let mut items = String::new();
        for ev in events.iter().rev().take(8) {
            items.push_str(&format!(
                "<li><code>#{}</code> <strong>{}</strong> <span>({})</span></li>",
                ev.sequence,
                escape_html(&ev.topic),
                escape_html(&ev.source)
            ));
        }
        if items.is_empty() {
            items.push_str("<li>No events yet</li>");
        }
        format!(r#"<ul id="event-feed-list" class="event-list">{items}</ul>"#)
    }

    fn render_brick_manager_fragment(&self) -> String {
        let bricks = self.list_bricks();
        if bricks.is_empty() {
            return r#"<div id="brick-manager-list" class="brick-manager-list"><p style="margin:0;color:var(--muted);font-size:0.76rem;">No Bricks discovered.</p></div>"#.to_string();
        }

        let mut rows = String::new();
        for brick in bricks {
            let id_esc = escape_html(&brick.id);
            let name_esc = escape_html(&brick.name);
            let tier_label = match brick.tier {
                BrickTier::Ui => "tier:ui",
                BrickTier::Wasm => "tier:wasm",
                BrickTier::Sidecar => "tier:sidecar",
            };
            let action_path = if brick.loaded {
                "/bricks/unload"
            } else {
                "/bricks/load"
            };
            let action_label = if brick.loaded { "Unload" } else { "Load" };
            let vals = serde_json::to_string(&json!({ "brick_id": brick.id }))
                .unwrap_or_else(|_| "{}".to_string());
            let vals_esc = escape_html(&vals);
            let slot_label = brick
                .active_slot
                .map(|s| format!("{s:?}"))
                .unwrap_or_else(|| "Headless".to_string());
            rows.push_str(&format!(
                "<div class=\"brick-manager-row\">\
                    <div><strong>{name_esc}</strong> <span class=\"brick-id\">{id_esc}</span> <span class=\"badge badge-clean\">{tier_label}</span> <span class=\"brick-id\">({slot_label})</span></div>\
                    <button type=\"button\" class=\"btn-ghost\" hx-post=\"{action_path}\" hx-vals=\"{vals_esc}\" hx-target=\"#brick-manager-list\" hx-swap=\"outerHTML\">{action_label}</button>\
                </div>"
            ));
        }

        format!(r#"<div id="brick-manager-list" class="brick-manager-list">{rows}</div>"#)
    }
}

fn extract_brick_id(payload: &serde_json::Value) -> Result<&str, String> {
    payload
        .get("brick_id")
        .or_else(|| payload.get("brickId"))
        .or_else(|| payload.get("id"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing non-empty 'brick_id'".to_string())
}

fn extract_optional_slot(payload: &serde_json::Value) -> Result<Option<UiSlot>, String> {
    match payload.get("slot") {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") {
                Ok(None)
            } else {
                parse_slot_slug(trimmed).map(Some)
            }
        }
        Some(other) => Err(format!("invalid 'slot' value: {other}")),
    }
}

fn extract_path_payload(payload: &serde_json::Value) -> Result<String, String> {
    let path = payload
        .get("path")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing non-empty 'path'".to_string())?
        .to_string();
    Ok(path)
}

fn parse_slot_slug(slug: &str) -> Result<UiSlot, String> {
    match slug {
        "left-sidebar" | "LeftSidebar" => Ok(UiSlot::LeftSidebar),
        "right-sidebar" | "RightSidebar" => Ok(UiSlot::RightSidebar),
        "bottom-panel" | "BottomPanel" => Ok(UiSlot::BottomPanel),
        "status-bar" | "StatusBar" => Ok(UiSlot::StatusBar),
        "main-editor" | "MainEditor" => Ok(UiSlot::MainEditor),
        "command-palette" | "CommandPalette" => Ok(UiSlot::CommandPalette),
        "modal" | "Modal" => Ok(UiSlot::Modal),
        other => Err(format!("unknown UI slot '{other}'")),
    }
}

fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
