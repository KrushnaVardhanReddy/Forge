use crate::buffer::BufferManager;
use crate::bus::EventCommandBus;
use crate::slots::SlotManager;
use brick_sdk::{
    BrickContext, BrickError, BrickExtension, BrickManifest, BufferId, BufferSnapshot, Capability,
    FsEntry, SubscriptionId, TextEdit, UiSlot,
};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex, RwLock, Weak};
use std::time::{Duration, Instant};

/// Maximum file size (1 MiB) allowed for `fs_read_file` and `core.open_file`.
pub const MAX_FS_READ_BYTES: usize = 1024 * 1024;
/// Maximum buffer content size (1 MiB) allowed for `core.save_file` workspace writes.
pub const MAX_FS_WRITE_BYTES: usize = 1024 * 1024;
/// Cap on files returned by [`BrickHost::list_workspace_files`].
const WORKSPACE_LIST_MAX_FILES: usize = 500;
/// Directory depth cap for [`BrickHost::list_workspace_files`].
const WORKSPACE_LIST_MAX_DEPTH: usize = 8;
/// Well-known noise directories skipped by [`BrickHost::list_workspace_files`].
const WORKSPACE_LIST_SKIP_DIRS: &[&str] = &["target", "node_modules", "dist", "graphify-out"];

struct LoadedBrick {
    manifest: BrickManifest,
    extension: Arc<dyn BrickExtension>,
    context: Arc<CoreBrickContext>,
}

/// Capability-scoped [`BrickContext`] implementation backed by [`BrickHost`].
#[derive(Clone)]
struct CoreBrickContext {
    brick_id: String,
    capabilities: HashSet<Capability>,
    host: Weak<BrickHost>,
    extension: Weak<dyn BrickExtension>,
}

impl BrickContext for CoreBrickContext {
    fn clone_arc(&self) -> Option<Arc<dyn BrickContext>> {
        Some(Arc::new(self.clone()))
    }

    fn brick_id(&self) -> &str {
        &self.brick_id
    }

    fn has_capability(&self, cap: Capability) -> bool {
        self.capabilities.contains(&cap)
    }

    fn subscribe(&self, topic_pattern: &str) -> Result<SubscriptionId, BrickError> {
        self.require_capability(Capability::EventsSubscribe)?;
        let host = self.upgrade_host()?;
        self.ensure_loaded(&host)?;
        let ext = self.extension.clone();
        let host_weak = self.host.clone();
        let brick_id = self.brick_id.clone();

        let sub_id = host.bus.subscribe(
            &self.brick_id,
            topic_pattern,
            Arc::new(move |event| {
                let (Some(host), Some(ext)) = (host_weak.upgrade(), ext.upgrade()) else {
                    return Ok(());
                };
                let Some(ctx) = host.context_for(&brick_id) else {
                    return Ok(());
                };
                ext.on_event(&*ctx, event)
            }),
        )?;

        if let Err(err) = self.ensure_loaded(&host) {
            host.bus.unsubscribe(sub_id);
            return Err(err);
        }

        Ok(sub_id)
    }

    fn emit_event(&self, topic: &str, payload: serde_json::Value) -> Result<(), BrickError> {
        self.require_capability(Capability::EventsPublish)?;
        let host = self.upgrade_host()?;
        host.bus.publish(&self.brick_id, topic, payload)?;
        Ok(())
    }

    fn register_command(&self, command: &str) -> Result<(), BrickError> {
        self.require_capability(Capability::CommandsRegister)?;
        let host = self.upgrade_host()?;
        self.ensure_loaded(&host)?;
        let ext = self.extension.clone();
        let host_weak = self.host.clone();
        let brick_id = self.brick_id.clone();

        host.bus.register_command(
            &self.brick_id,
            command,
            Arc::new(move |cmd, payload| {
                let host = host_weak
                    .upgrade()
                    .ok_or_else(|| BrickError::Internal("brick host shut down".into()))?;
                let ext = ext
                    .upgrade()
                    .ok_or_else(|| BrickError::NotFound(format!("brick '{brick_id}' unloaded")))?;
                let ctx = host
                    .context_for(&brick_id)
                    .ok_or_else(|| BrickError::NotFound(format!("brick '{brick_id}' unloaded")))?;
                ext.on_command(&*ctx, cmd, payload)
            }),
        )?;

        if let Err(err) = self.ensure_loaded(&host) {
            host.bus.remove_brick(&self.brick_id);
            return Err(err);
        }

        Ok(())
    }

    fn dispatch_command(
        &self,
        command: &str,
        payload: serde_json::Value,
    ) -> Result<serde_json::Value, BrickError> {
        self.require_capability(Capability::CommandsExecute)?;
        if command == "core.open_file" {
            self.require_capability(Capability::FsRead)?;
        }
        let host = self.upgrade_host()?;
        host.bus.dispatch_command(command, payload)
    }

    fn read_active_buffer(&self) -> Result<Option<BufferSnapshot>, BrickError> {
        self.require_capability(Capability::BufferRead)?;
        let host = self.upgrade_host()?;
        host.buffers.active_buffer()
    }

    fn read_buffer(&self, id: BufferId) -> Result<BufferSnapshot, BrickError> {
        self.require_capability(Capability::BufferRead)?;
        let host = self.upgrade_host()?;
        host.buffers.get(id)
    }

    fn apply_buffer_edit(&self, id: BufferId, edit: TextEdit) -> Result<u64, BrickError> {
        self.require_capability(Capability::BufferWrite)?;
        let host = self.upgrade_host()?;
        host.buffers.apply_edit(id, edit)
    }

    fn request_slot_refresh(&self, slot: UiSlot) -> Result<(), BrickError> {
        self.require_capability(Capability::UiSlot)?;
        let host = self.upgrade_host()?;
        let target_slot = host.slots.brick_slot(&self.brick_id).unwrap_or(slot);
        host.slots.request_refresh(target_slot, Some(&self.brick_id))
    }

    fn workspace_root(&self) -> Option<PathBuf> {
        self.host.upgrade().and_then(|host| host.workspace_root())
    }

    fn fs_list_dir(&self, rel_path: &str) -> Result<Vec<FsEntry>, BrickError> {
        self.require_capability(Capability::FsRead)?;
        let host = self.upgrade_host()?;
        host.list_workspace_dir(rel_path)
    }

    fn fs_read_file(&self, rel_path: &str) -> Result<String, BrickError> {
        self.require_capability(Capability::FsRead)?;
        let host = self.upgrade_host()?;
        host.read_workspace_file(rel_path).map(|(_, content)| content)
    }
}

impl CoreBrickContext {
    fn upgrade_host(&self) -> Result<Arc<BrickHost>, BrickError> {
        self.host
            .upgrade()
            .ok_or_else(|| BrickError::Internal("brick host shut down".into()))
    }

    fn ensure_loaded(&self, host: &BrickHost) -> Result<(), BrickError> {
        if host.context_for(&self.brick_id).is_none() {
            return Err(BrickError::NotFound(format!(
                "brick '{}' is not loaded",
                self.brick_id
            )));
        }
        Ok(())
    }
}

struct WorkspaceWatcher {
    _watcher: RecommendedWatcher,
    stop_tx: mpsc::Sender<()>,
    join_handle: Option<std::thread::JoinHandle<()>>,
}

impl Drop for WorkspaceWatcher {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(());
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

/// Coordinates the three core subsystems and manages Brick lifecycles.
pub struct BrickHost {
    buffers: Arc<BufferManager>,
    bus: Arc<EventCommandBus>,
    slots: Arc<SlotManager>,
    workspace_root: RwLock<Option<PathBuf>>,
    bricks: RwLock<HashMap<String, LoadedBrick>>,
    watcher: Mutex<Option<WorkspaceWatcher>>,
}

impl BrickHost {
    /// Creates a new `BrickHost` with wired [`BufferManager`], [`EventCommandBus`], and [`SlotManager`].
    pub fn new() -> Arc<Self> {
        Self::create(None)
    }

    /// Creates a new `BrickHost` rooted at `workspace_root` for workspace-jailed `fs:read` operations.
    pub fn with_workspace(workspace_root: impl Into<PathBuf>) -> Arc<Self> {
        Self::create(Some(workspace_root.into()))
    }

    fn create(workspace_root: Option<PathBuf>) -> Arc<Self> {
        let bus = Arc::new(EventCommandBus::new());
        let buffers = Arc::new(BufferManager::with_bus(Arc::clone(&bus)));
        let slots = Arc::new(SlotManager::with_bus(Arc::clone(&bus)));

        let host = Arc::new(Self {
            buffers,
            bus,
            slots,
            workspace_root: RwLock::new(workspace_root),
            bricks: RwLock::new(HashMap::new()),
            watcher: Mutex::new(None),
        });

        let host_weak = Arc::downgrade(&host);
        let _ = host.bus.subscribe_internal(
            "core:file-saved-hook",
            "buffer:saved",
            Arc::new(move |event| {
                let Some(host) = host_weak.upgrade() else {
                    return Ok(());
                };
                let Some(path) = event.payload["path"].as_str() else {
                    return Ok(());
                };
                let Some(buf_id) = event.payload["buffer_id"].as_u64() else {
                    return Ok(());
                };
                let Ok(snap) = host.buffers.get(BufferId::new(buf_id)) else {
                    return Ok(());
                };
                let extensions: Vec<Arc<dyn BrickExtension>> = {
                    let bricks = host.bricks.read().expect("bricks lock poisoned");
                    bricks
                        .values()
                        .filter(|b| b.context.has_capability(Capability::BufferRead))
                        .map(|b| Arc::clone(&b.extension))
                        .collect()
                };
                for ext in extensions {
                    ext.on_file_saved(path, &snap.content);
                }
                Ok(())
            }),
        );

        let host_weak = Arc::downgrade(&host);
        let _ = host.bus.register_internal_command(
            "core",
            "core.open_file",
            Arc::new(move |_cmd, payload| {
                let host = host_weak
                    .upgrade()
                    .ok_or_else(|| BrickError::Internal("brick host shut down".into()))?;
                let rel_path = payload["path"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        BrickError::InvalidInput("core.open_file requires non-empty 'path'".into())
                    })?;
                let (canon_path, content) = host.read_workspace_file(rel_path)?;
                let id = if let Some(existing_id) = host.buffers.find_by_path(&canon_path) {
                    existing_id
                } else {
                    host.buffers.open_text(Some(canon_path.clone()), content)?
                };
                host.buffers.set_active_buffer(id)?;
                Ok(json!({
                    "buffer_id": id.as_u64(),
                    "path": rel_path,
                }))
            }),
        );

        let host_weak = Arc::downgrade(&host);
        let _ = host.bus.register_internal_command(
            "core",
            "core.search_workspace",
            Arc::new(move |_cmd, payload| {
                let host = host_weak
                    .upgrade()
                    .ok_or_else(|| BrickError::Internal("brick host shut down".into()))?;
                let query = payload["query"].as_str().unwrap_or("");
                if query.trim().is_empty() {
                    return Err(BrickError::InvalidInput(
                        "core.search_workspace requires non-empty 'query'".into(),
                    ));
                }
                let is_regex = payload["regex"].as_bool().unwrap_or(false);
                let case_sensitive = payload["case_sensitive"].as_bool().unwrap_or(false);
                let file_glob = payload["file_glob"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let (matches, truncated) =
                    host.search_workspace(query, is_regex, case_sensitive, file_glob)?;
                Ok(json!({
                    "matches": matches,
                    "truncated": truncated,
                }))
            }),
        );

        let host_weak = Arc::downgrade(&host);
        let _ = host.bus.register_internal_command(
            "core",
            "core.buffer_replace_all",
            Arc::new(move |_cmd, payload| {
                let host = host_weak
                    .upgrade()
                    .ok_or_else(|| BrickError::Internal("brick host shut down".into()))?;
                let find = payload["find"].as_str().unwrap_or("");
                if find.is_empty() {
                    return Err(BrickError::InvalidInput(
                        "core.buffer_replace_all requires non-empty 'find'".into(),
                    ));
                }
                let replace = payload["replace"].as_str().unwrap_or("");
                let is_regex = payload["regex"].as_bool().unwrap_or(false);
                let case_sensitive = payload["case_sensitive"].as_bool().unwrap_or(false);
                let buffer_id = payload["buffer_id"]
                    .as_u64()
                    .or_else(|| payload["bufferId"].as_u64())
                    .map(BufferId::new)
                    .or_else(|| host.buffers.active_buffer_id())
                    .ok_or_else(|| {
                        BrickError::InvalidInput(
                            "core.buffer_replace_all requires an active buffer".into(),
                        )
                    })?;

                let re = compile_search_regex(find, is_regex, case_sensitive)?;
                let snap = host.buffers.get(buffer_id)?;
                let mut count: usize = 0;
                let mut new_content = String::with_capacity(snap.content.len());
                let mut last_end = 0;
                for caps in re.captures_iter(&snap.content) {
                    let m = caps.get(0).expect("full match must exist");
                    new_content.push_str(&snap.content[last_end..m.start()]);
                    if is_regex {
                        caps.expand(replace, &mut new_content);
                    } else {
                        new_content.push_str(replace);
                    }
                    last_end = m.end();
                    count += 1;
                }
                if count == 0 {
                    return Ok(json!({ "replacements": 0 }));
                }
                new_content.push_str(&snap.content[last_end..]);
                host.buffers.apply_edit(
                    buffer_id,
                    brick_sdk::TextEdit::Replace {
                        start: 0,
                        end: snap.content.len(),
                        text: new_content,
                    },
                )?;
                Ok(json!({ "replacements": count }))
            }),
        );

        let host_weak = Arc::downgrade(&host);
        let _ = host.bus.register_internal_command(
            "core",
            "core.reveal_buffer",
            Arc::new(move |_cmd, payload| {
                let host = host_weak
                    .upgrade()
                    .ok_or_else(|| BrickError::Internal("brick host shut down".into()))?;
                let rel_path = payload["path"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        BrickError::InvalidInput(
                            "core.reveal_buffer requires non-empty 'path'".into(),
                        )
                    })?;
                let (canon_path, content) = host.read_workspace_file(rel_path)?;
                let id = if let Some(existing_id) = host.buffers.find_by_path(&canon_path) {
                    existing_id
                } else {
                    host.buffers.open_text(Some(canon_path.clone()), content)?
                };
                if let Some(line_1) = payload["line"].as_u64() {
                    let col_1 = payload["column"].as_u64().unwrap_or(1);
                    let snap = host.buffers.get(id)?;
                    let lines: Vec<&str> = snap.content.split('\n').collect();
                    let max_line = lines.len().max(1);
                    let clamped_line = (line_1 as usize).clamp(1, max_line);
                    let line_text = lines.get(clamped_line - 1).copied().unwrap_or("");
                    let max_col = line_text.chars().count() + 1;
                    let clamped_col = (col_1 as usize).clamp(1, max_col);
                    // Cursor position is 0-based in Position.
                    let _ = host.buffers.set_cursor(
                        id,
                        brick_sdk::Position {
                            line: clamped_line - 1,
                            column: clamped_col - 1,
                        },
                    );
                }
                host.buffers.set_active_buffer(id)?;
                Ok(json!({
                    "buffer_id": id.as_u64(),
                }))
            }),
        );

        let host_weak = Arc::downgrade(&host);
        let _ = host.bus.register_internal_command(
            "core",
            "core.save_file",
            Arc::new(move |_cmd, payload| {
                let host = host_weak
                    .upgrade()
                    .ok_or_else(|| BrickError::Internal("brick host shut down".into()))?;
                let buffer_id = payload["buffer_id"]
                    .as_u64()
                    .or_else(|| payload["bufferId"].as_u64())
                    .map(BufferId::new)
                    .or_else(|| host.buffers.active_buffer_id())
                    .ok_or_else(|| {
                        BrickError::InvalidInput(
                            "core.save_file requires an active buffer".into(),
                        )
                    })?;
                let snap = host.buffers.get(buffer_id)?;
                if snap.content.len() > MAX_FS_WRITE_BYTES {
                    return Err(BrickError::InvalidInput(format!(
                        "buffer content exceeds maximum write size of {MAX_FS_WRITE_BYTES} bytes"
                    )));
                }
                let target_abs = match payload["path"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(rel_path) => host.write_workspace_file(rel_path, &snap.content)?,
                    None => {
                        let path = snap.path.clone().ok_or_else(|| {
                            BrickError::InvalidInput(
                                "core.save_file requires 'path' for an untitled buffer".into(),
                            )
                        })?;
                        host.write_existing_workspace_file(&path, &snap.content)?
                    }
                };
                let rel_path = host
                    .workspace_relative_path(&target_abs)
                    .unwrap_or_else(|| target_abs.to_string_lossy().into_owned());
                host.buffers.save(buffer_id, Some(target_abs))?;
                host.bus.publish(
                    "core",
                    "workspace:file_saved",
                    json!({
                        "path": rel_path,
                        "buffer_id": buffer_id.as_u64(),
                        "bytes": snap.content.len(),
                    }),
                )?;
                Ok(json!({
                    "buffer_id": buffer_id.as_u64(),
                    "path": rel_path,
                }))
            }),
        );

        let host_weak = Arc::downgrade(&host);
        let _ = host.bus.register_internal_command(
            "core",
            "core.reveal_buffer",
            Arc::new(move |_cmd, payload| {
                let host = host_weak
                    .upgrade()
                    .ok_or_else(|| BrickError::Internal("brick host shut down".into()))?;
                let rel_path = payload["path"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        BrickError::InvalidInput("core.reveal_buffer requires non-empty 'path'".into())
                    })?;
                let (canon_path, content) = host.read_workspace_file(rel_path)?;
                let id = if let Some(existing_id) = host.buffers.find_by_path(&canon_path) {
                    existing_id
                } else {
                    host.buffers.open_text(Some(canon_path), content)?
                };
                host.buffers.set_active_buffer(id)?;
                Ok(json!({
                    "buffer_id": id.as_u64(),
                    "path": rel_path,
                }))
            }),
        );

        let host_weak = Arc::downgrade(&host);
        let _ = host.bus.register_internal_command(
            "core",
            "core.list_buffers",
            Arc::new(move |_cmd, _payload| {
                let host = host_weak
                    .upgrade()
                    .ok_or_else(|| BrickError::Internal("brick host shut down".into()))?;
                let buffers: Vec<serde_json::Value> = host
                    .buffers
                    .list()
                    .into_iter()
                    .map(|snap| {
                        json!({
                            "id": snap.id.as_u64(),
                            "path": snap.path.map(|p| p.to_string_lossy().into_owned()),
                            "version": snap.version,
                            "is_dirty": snap.is_dirty,
                            "content": snap.content,
                        })
                    })
                    .collect();
                Ok(json!({ "buffers": buffers }))
            }),
        );

        let host_weak = Arc::downgrade(&host);
        let _ = host.bus.register_internal_command(
            "core",
            "core.close_buffer",
            Arc::new(move |_cmd, payload| {
                let host = host_weak
                    .upgrade()
                    .ok_or_else(|| BrickError::Internal("brick host shut down".into()))?;
                let id = payload["buffer_id"]
                    .as_u64()
                    .or_else(|| payload["bufferId"].as_u64())
                    .map(BufferId::new)
                    .ok_or_else(|| {
                        BrickError::InvalidInput("core.close_buffer requires 'buffer_id'".into())
                    })?;
                host.buffers.close(id)?;
                Ok(json!({ "buffer_id": id.as_u64() }))
            }),
        );

        let host_weak = Arc::downgrade(&host);
        let _ = host.bus.register_internal_command(
            "core",
            "core.revert_buffer",
            Arc::new(move |_cmd, payload| {
                let host = host_weak
                    .upgrade()
                    .ok_or_else(|| BrickError::Internal("brick host shut down".into()))?;
                let id = payload["buffer_id"]
                    .as_u64()
                    .or_else(|| payload["bufferId"].as_u64())
                    .map(BufferId::new)
                    .ok_or_else(|| {
                        BrickError::InvalidInput("core.revert_buffer requires 'buffer_id'".into())
                    })?;
                let version = host.buffers.revert(id)?;
                Ok(json!({
                    "buffer_id": id.as_u64(),
                    "version": version,
                }))
            }),
        );

        let host_weak = Arc::downgrade(&host);
        let _ = host.bus.register_internal_command(
            "core",
            "core.workspace_info",
            Arc::new(move |_cmd, _payload| {
                let host = host_weak
                    .upgrade()
                    .ok_or_else(|| BrickError::Internal("brick host shut down".into()))?;
                let path = host
                    .workspace_root()
                    .and_then(|p| std::fs::canonicalize(&p).ok().or(Some(p)))
                    .map(|p| p.to_string_lossy().into_owned());
                Ok(json!({ "path": path }))
            }),
        );

        let host_weak = Arc::downgrade(&host);
        let _ = host.bus.register_internal_command(
            "core",
            "core.set_workspace",
            Arc::new(move |_cmd, payload| {
                let host = host_weak
                    .upgrade()
                    .ok_or_else(|| BrickError::Internal("brick host shut down".into()))?;
                host.swap_workspace_command(payload, false)
            }),
        );

        let host_weak = Arc::downgrade(&host);
        let _ = host.bus.register_internal_command(
            "core",
            "core.open_workspace_folder",
            Arc::new(move |_cmd, payload| {
                let host = host_weak
                    .upgrade()
                    .ok_or_else(|| BrickError::Internal("brick host shut down".into()))?;
                host.swap_workspace_command(payload, true)
            }),
        );

        host
    }

    pub fn workspace_root(&self) -> Option<PathBuf> {
        self.workspace_root
            .read()
            .expect("workspace_root lock poisoned")
            .clone()
    }

    pub fn set_workspace_root(&self, workspace_root: Option<PathBuf>) {
        *self
            .workspace_root
            .write()
            .expect("workspace_root lock poisoned") = workspace_root;
    }

    fn swap_workspace_command(
        self: &Arc<Self>,
        payload: serde_json::Value,
        close_out_of_root: bool,
    ) -> Result<serde_json::Value, BrickError> {
        let raw_path = payload["path"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                BrickError::InvalidInput("workspace command requires non-empty 'path'".into())
            })?;
        let target = PathBuf::from(raw_path);
        let canon = std::fs::canonicalize(&target).map_err(|err| {
            BrickError::InvalidInput(format!(
                "invalid workspace path '{}': {err}",
                target.display()
            ))
        })?;
        if !canon.is_dir() {
            return Err(BrickError::InvalidInput(format!(
                "workspace path '{}' is not a directory",
                canon.display()
            )));
        }

        let canon_str = canon.to_string_lossy().into_owned();
        let current_canon = self
            .workspace_root()
            .and_then(|p| std::fs::canonicalize(&p).ok());
        if current_canon.as_ref() == Some(&canon) {
            return Ok(json!({ "path": canon_str }));
        }

        self.set_workspace_root(Some(canon.clone()));

        let had_watcher = self
            .watcher
            .lock()
            .expect("watcher lock poisoned")
            .is_some();
        if had_watcher {
            if let Err(err) = self.watch_workspace() {
                let _ = self.bus.publish(
                    "core",
                    "brick:error",
                    json!({
                        "source": "core",
                        "message": format!("failed to restart workspace watcher: {err}"),
                    }),
                );
            }
        }

        if close_out_of_root {
            let active_id = self.buffers.active_buffer()?.map(|b| b.id);
            let mut closed_active = false;
            for buf in self.buffers.list() {
                if let Some(buf_path) = &buf.path {
                    let in_new_root = std::fs::canonicalize(buf_path)
                        .unwrap_or_else(|_| buf_path.clone())
                        .starts_with(&canon);
                    if !in_new_root {
                        let _ = self.buffers.close(buf.id);
                        if Some(buf.id) == active_id {
                            closed_active = true;
                        }
                    }
                }
            }
            if closed_active {
                let _ = self.buffers.create_untitled("");
            }
        }

        let _ = self.bus.publish(
            "core",
            "workspace:root_changed",
            json!({ "path": canon_str }),
        );

        Ok(json!({ "path": canon_str }))
    }

    /// Starts (or restarts) a debounced recursive file watcher on the current workspace root.
    pub fn watch_workspace(self: &Arc<Self>) -> Result<(), BrickError> {
        let Some(root) = self.workspace_root() else {
            *self.watcher.lock().expect("watcher lock poisoned") = None;
            return Ok(());
        };
        let canon_root = std::fs::canonicalize(&root).map_err(|err| {
            BrickError::InvalidInput(format!("failed to canonicalize workspace root: {err}"))
        })?;

        let (event_tx, event_rx) = mpsc::channel::<notify::Result<notify::Event>>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();

        let mut watcher = notify::recommended_watcher(move |res| {
            let _ = event_tx.send(res);
        })
        .map_err(|err| BrickError::Internal(format!("failed to create file watcher: {err}")))?;

        watcher
            .watch(&canon_root, RecursiveMode::Recursive)
            .map_err(|err| BrickError::Internal(format!("failed to watch workspace: {err}")))?;

        let host_weak = Arc::downgrade(self);
        let root_for_thread = canon_root.clone();
        let join_handle = std::thread::Builder::new()
            .name("brick-workspace-watcher".to_string())
            .spawn(move || {
                let debounce = Duration::from_millis(150);
                loop {
                    if stop_rx.try_recv().is_ok() {
                        break;
                    }
                    let first = match event_rx.recv_timeout(Duration::from_millis(100)) {
                        Ok(ev) => ev,
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    };

                    let mut batch = vec![first];
                    let deadline = Instant::now() + debounce;
                    loop {
                        if stop_rx.try_recv().is_ok() {
                            return;
                        }
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            break;
                        }
                        match event_rx.recv_timeout(remaining) {
                            Ok(ev) => batch.push(ev),
                            Err(mpsc::RecvTimeoutError::Timeout) => break,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    }

                    let Some(host) = host_weak.upgrade() else {
                        break;
                    };

                    let mut pending: HashMap<String, &'static str> = HashMap::new();
                    for item in batch {
                        let Ok(ev) = item else {
                            continue;
                        };
                        let topic = match ev.kind {
                            EventKind::Create(_) => "workspace:file_created",
                            EventKind::Remove(_) => "workspace:file_deleted",
                            EventKind::Modify(_) => "workspace:file_changed",
                            _ => continue,
                        };
                        for path in ev.paths {
                            let Ok(rel) = path.strip_prefix(&root_for_thread) else {
                                continue;
                            };
                            if rel.as_os_str().is_empty() || is_ignored_watch_path(rel) {
                                continue;
                            }
                            let rel_str = rel.to_string_lossy().replace('\\', "/");
                            if !(topic == "workspace:file_changed"
                                && pending.get(&rel_str) == Some(&"workspace:file_created"))
                            {
                                pending.insert(rel_str, topic);
                            }
                        }
                    }

                    for (rel_str, topic) in pending {
                        let _ = host
                            .bus
                            .publish("core", topic, json!({ "path": rel_str }));
                        if topic == "workspace:file_changed" {
                            let abs_path = root_for_thread.join(&rel_str);
                            for buf in host.buffers.list() {
                                if !buf.is_dirty {
                                    if let Some(buf_path) = &buf.path {
                                        if buf_path == &abs_path {
                                            let _ = host.bus.publish(
                                                "core",
                                                "buffer:stale",
                                                json!({
                                                    "buffer_id": buf.id.as_u64(),
                                                    "path": rel_str,
                                                }),
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            })
            .map_err(|err| {
                BrickError::Internal(format!("failed to spawn watcher thread: {err}"))
            })?;

        let new_watcher = WorkspaceWatcher {
            _watcher: watcher,
            stop_tx,
            join_handle: Some(join_handle),
        };
        *self.watcher.lock().expect("watcher lock poisoned") = Some(new_watcher);
        Ok(())
    }
    /// Lists workspace-relative file paths via a bounded recursive walk, skipping noise directories.
    pub fn list_workspace_files(&self) -> Vec<String> {
        let Some(root) = self.workspace_root() else {
            return Vec::new();
        };
        let Ok(canon_root) = std::fs::canonicalize(&root) else {
            return Vec::new();
        };
        let mut files: Vec<String> = Vec::new();
        let mut stack: Vec<(PathBuf, usize)> = vec![(canon_root.clone(), 0)];
        while let Some((dir, depth)) = stack.pop() {
            if files.len() >= WORKSPACE_LIST_MAX_FILES || depth >= WORKSPACE_LIST_MAX_DEPTH {
                continue;
            }
            let Ok(read_dir) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut level: Vec<PathBuf> = read_dir.flatten().map(|e| e.path()).collect();
            level.sort();
            for path in level {
                if files.len() >= WORKSPACE_LIST_MAX_FILES {
                    break;
                }
                let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned())
                else {
                    continue;
                };
                // Use symlink metadata so symlinked directories are never followed while walking.
                let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if metadata.is_dir() {
                    if name.starts_with('.')
                        || WORKSPACE_LIST_SKIP_DIRS.contains(&name.as_str())
                    {
                        continue;
                    }
                    stack.push((path, depth + 1));
                } else if metadata.is_file() {
                    // Dot-files stay hidden from the picker alongside dot-directories.
                    if name.starts_with('.') {
                        continue;
                    }
                    // Skip symlinked files resolving outside the workspace root.
                    if let Ok(canon) = std::fs::canonicalize(&path) {
                        if !canon.starts_with(&canon_root) {
                            continue;
                        }
                    } else {
                        continue;
                    }
                    if let Ok(rel) = path.strip_prefix(&canon_root) {
                        let posix = rel
                            .components()
                            .filter_map(|c| match c {
                                Component::Normal(s) => {
                                    Some(s.to_string_lossy().into_owned())
                                }
                                _ => None,
                            })
                            .collect::<Vec<_>>()
                            .join("/");
                        files.push(posix);
                    }
                }
            }
        }
        files.sort();
        files.truncate(WORKSPACE_LIST_MAX_FILES);
        files
    }

    /// Searches workspace files line-by-line, returning up to 500 matches and a truncation flag.
    pub fn search_workspace(
        &self,
        query: &str,
        is_regex: bool,
        case_sensitive: bool,
        file_glob: Option<&str>,
    ) -> Result<(Vec<serde_json::Value>, bool), BrickError> {
        const MAX_SEARCH_MATCHES: usize = 500;
        let re = compile_search_regex(query, is_regex, case_sensitive)?;
        let Some(root) = self.workspace_root() else {
            return Ok((Vec::new(), false));
        };
        let Ok(canon_root) = std::fs::canonicalize(&root) else {
            return Ok((Vec::new(), false));
        };
        let files = self.list_workspace_files();
        let mut matches = Vec::new();
        let mut truncated = false;

        'outer: for rel in files {
            if let Some(glob) = file_glob {
                if !glob_matches(glob, &rel) {
                    continue;
                }
            }
            let full_path = canon_root.join(&rel);
            let Ok(meta) = std::fs::metadata(&full_path) else {
                continue;
            };
            if meta.len() as usize > MAX_FS_READ_BYTES {
                continue;
            }
            let Ok(bytes) = std::fs::read(&full_path) else {
                continue;
            };
            // Skip binary / non-UTF-8 files without failing the search.
            let Ok(text) = std::str::from_utf8(&bytes) else {
                continue;
            };
            for (line_idx, line) in text.lines().enumerate() {
                if let Some(m) = re.find(line) {
                    if matches.len() >= MAX_SEARCH_MATCHES {
                        truncated = true;
                        break 'outer;
                    }
                    let column = line[..m.start()].chars().count() + 1;
                    let preview = build_preview(line, m.start(), m.end());
                    matches.push(json!({
                        "path": rel,
                        "line": line_idx + 1,
                        "column": column,
                        "preview": preview,
                    }));
                }
            }
        }
        Ok((matches, truncated))
    }

    pub fn buffers(&self) -> &Arc<BufferManager> {
        &self.buffers
    }

    pub fn bus(&self) -> &Arc<EventCommandBus> {
        &self.bus
    }

    pub fn slots(&self) -> &Arc<SlotManager> {
        &self.slots
    }

    /// Parses `toml_str` as a [`BrickManifest`] and loads `extension`.
    pub fn load_brick_from_toml(
        self: &Arc<Self>,
        toml_str: &str,
        extension: Arc<dyn BrickExtension>,
    ) -> Result<(), BrickError> {
        let manifest = BrickManifest::from_toml(toml_str)?;
        self.load_brick(manifest, extension)
    }

    /// Validates `manifest`, enforces permissions, calls `on_load`, and mounts UI slots.
    pub fn load_brick(
        self: &Arc<Self>,
        manifest: BrickManifest,
        extension: Arc<dyn BrickExtension>,
    ) -> Result<(), BrickError> {
        manifest.validate()?;
        let brick_id = manifest.brick.id.clone();

        if extension.id() != brick_id {
            return Err(BrickError::InvalidManifest(format!(
                "manifest id '{brick_id}' does not match extension id '{}'",
                extension.id()
            )));
        }

        if let Some(_ui) = &manifest.ui {
            if !manifest.has_capability(&Capability::UiSlot) {
                return Err(BrickError::PermissionDenied {
                    brick_id,
                    capability: Capability::UiSlot,
                });
            }
        }

        let capabilities: HashSet<Capability> =
            manifest.permissions.capabilities.iter().copied().collect();

        let context = Arc::new(CoreBrickContext {
            brick_id: brick_id.clone(),
            capabilities,
            host: Arc::downgrade(self),
            extension: Arc::downgrade(&extension),
        });

        {
            let mut bricks = self.bricks.write().expect("bricks lock poisoned");
            if bricks.contains_key(&brick_id) {
                return Err(BrickError::AlreadyExists(format!(
                    "brick '{brick_id}' is already loaded"
                )));
            }
            bricks.insert(
                brick_id.clone(),
                LoadedBrick {
                    manifest: manifest.clone(),
                    extension: Arc::clone(&extension),
                    context: Arc::clone(&context),
                },
            );
        }

        if let Err(err) = extension.on_load(&*context) {
            self.rollback_brick(&brick_id);
            return Err(err);
        }

        let mut mounted_slot = None;
        if let Some(ui) = &manifest.ui {
            self.slots.set_default_slot(&brick_id, ui.slot);
            let effective_slot = self.slots.effective_slot(&brick_id, ui.slot);
            let host_weak = Arc::downgrade(self);
            let ext_weak = Arc::downgrade(&extension);
            let slot_brick_id = brick_id.clone();
            let renderer: crate::slots::SlotRenderer = Arc::new(move |slot| {
                let (Some(host), Some(ext)) = (host_weak.upgrade(), ext_weak.upgrade()) else {
                    return Ok(None);
                };
                let Some(ctx) = host.context_for(&slot_brick_id) else {
                    return Ok(None);
                };
                ext.render_slot(slot, &*ctx)
            });
            let mount_result = if ui.island {
                self.slots.mount_trusted(
                    &brick_id,
                    effective_slot,
                    ui.priority,
                    ui.title.clone(),
                    renderer,
                )
            } else {
                self.slots.mount(
                    &brick_id,
                    effective_slot,
                    ui.priority,
                    ui.title.clone(),
                    renderer,
                )
            };
            if let Err(err) = mount_result {
                if self.rollback_brick(&brick_id) {
                    let _ = extension.on_unload(&*context);
                }
                return Err(err);
            }
            mounted_slot = Some(effective_slot);
        }

        if let Err(err) = self.bus.publish(
            "core",
            "brick:loaded",
            json!({
                "brick_id": brick_id,
                "version": manifest.brick.version,
                "tier": manifest.brick.tier,
            }),
        ) {
            if self.rollback_brick(&brick_id) {
                let _ = extension.on_unload(&*context);
            }
            return Err(err);
        }

        if let Some(slot) = mounted_slot {
            let _ = self.slots.request_refresh(slot, Some(&brick_id));
        }

        Ok(())
    }

    /// Calls `on_unload` and atomically removes the Brick's slots, subscriptions, and commands.
    pub fn unload_brick(&self, brick_id: &str) -> Result<(), BrickError> {
        let loaded = {
            let mut bricks = self.bricks.write().expect("bricks lock poisoned");
            bricks
                .remove(brick_id)
                .ok_or_else(|| BrickError::NotFound(format!("brick '{brick_id}' is not loaded")))?
        };

        let prev_slot = self.slots.brick_slot(brick_id);
        let unload_result = loaded.extension.on_unload(&*loaded.context);
        self.slots.unmount_brick(brick_id);
        self.bus.remove_brick(brick_id);

        self.bus.publish(
            "core",
            "brick:unloaded",
            json!({
                "brick_id": brick_id,
            }),
        )?;

        if let Some(slot) = prev_slot {
            let _ = self.slots.request_refresh(slot, Some(brick_id));
        }

        unload_result
    }

    /// Assigns a user-controlled `UiSlot` override for `brick_id`, immediately moving it if loaded.
    pub fn set_brick_slot(&self, brick_id: &str, slot: UiSlot) -> Result<(), BrickError> {
        let loaded_info = {
            let bricks = self.bricks.read().expect("bricks lock poisoned");
            bricks.get(brick_id).map(|b| {
                (
                    b.manifest.ui.is_some(),
                    b.context.has_capability(Capability::UiSlot),
                )
            })
        };

        if let Some((has_ui, has_cap)) = loaded_info {
            if !has_cap {
                return Err(BrickError::PermissionDenied {
                    brick_id: brick_id.to_string(),
                    capability: Capability::UiSlot,
                });
            }
            if !has_ui {
                return Err(BrickError::InvalidInput(format!(
                    "brick '{brick_id}' does not declare a [ui] slot"
                )));
            }
        }

        self.slots.set_brick_slot(brick_id, slot)
    }

    /// Clears any user slot override for `brick_id`, reverting a loaded Brick to its manifest default slot.
    pub fn clear_brick_slot(&self, brick_id: &str) -> Result<(), BrickError> {
        self.slots.clear_brick_slot(brick_id)
    }

    /// Returns the `UiSlot` where `brick_id` is currently mounted, if loaded and mounted.
    pub fn brick_slot(&self, brick_id: &str) -> Option<UiSlot> {
        self.slots.brick_slot(brick_id)
    }

    /// Returns all active user slot overrides keyed by Brick ID.
    pub fn slot_overrides(&self) -> HashMap<String, UiSlot> {
        self.slots.slot_overrides()
    }

    /// Returns the IDs of all currently loaded Bricks, sorted deterministically.
    pub fn loaded_bricks(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .bricks
            .read()
            .expect("bricks lock poisoned")
            .keys()
            .cloned()
            .collect();
        ids.sort();
        ids
    }

    /// Returns the manifest of a loaded Brick, if present.
    pub fn brick_manifest(&self, brick_id: &str) -> Option<BrickManifest> {
        self.bricks
            .read()
            .expect("bricks lock poisoned")
            .get(brick_id)
            .map(|b| b.manifest.clone())
    }

    fn context_for(&self, brick_id: &str) -> Option<Arc<CoreBrickContext>> {
        self.bricks
            .read()
            .expect("bricks lock poisoned")
            .get(brick_id)
            .map(|b| Arc::clone(&b.context))
    }

    pub(crate) fn brick_context(&self, brick_id: &str) -> Option<Arc<dyn BrickContext>> {
        self.context_for(brick_id)
            .map(|ctx| ctx as Arc<dyn BrickContext>)
    }

    fn rollback_brick(&self, brick_id: &str) -> bool {
        let removed = self
            .bricks
            .write()
            .expect("bricks lock poisoned")
            .remove(brick_id)
            .is_some();
        self.slots.unmount_brick(brick_id);
        self.bus.remove_brick(brick_id);
        removed
    }

    fn resolve_workspace_path(&self, rel_path: &str) -> Result<(PathBuf, PathBuf), BrickError> {
        let root = self
            .workspace_root()
            .ok_or_else(|| BrickError::NotFound("workspace root not configured".into()))?;

        validate_relative_subpath(rel_path, true)?;

        let canon_root = std::fs::canonicalize(&root).map_err(|err| {
            BrickError::NotFound(format!(
                "workspace root '{}' unavailable: {err}",
                root.display()
            ))
        })?;

        let candidate = if rel_path.is_empty() || rel_path == "." {
            canon_root.clone()
        } else {
            canon_root.join(rel_path)
        };

        let canon_target = std::fs::canonicalize(&candidate).map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                BrickError::NotFound(format!("path '{rel_path}' not found in workspace"))
            } else {
                BrickError::InvalidInput(format!("failed to resolve '{rel_path}': {err}"))
            }
        })?;

        if !canon_target.starts_with(&canon_root) {
            return Err(BrickError::InvalidInput(format!(
                "path '{rel_path}' escapes workspace root"
            )));
        }

        Ok((canon_root, canon_target))
    }

    fn list_workspace_dir(&self, rel_path: &str) -> Result<Vec<FsEntry>, BrickError> {
        let (canon_root, canon_dir) = self.resolve_workspace_path(rel_path)?;
        if !canon_dir.is_dir() {
            return Err(BrickError::InvalidInput(format!(
                "path '{rel_path}' is not a directory"
            )));
        }

        let mut entries = Vec::new();
        let read_dir = std::fs::read_dir(&canon_dir).map_err(|err| {
            BrickError::Internal(format!("failed to list '{}': {err}", canon_dir.display()))
        })?;

        for item in read_dir {
            let entry = item.map_err(|err| {
                BrickError::Internal(format!("failed reading directory entry: {err}"))
            })?;
            let path = entry.path();
            // Skip symlinks pointing outside workspace root to avoid leaking external entries.
            if let Ok(canon_entry) = std::fs::canonicalize(&path) {
                if !canon_entry.starts_with(&canon_root) {
                    continue;
                }
            }
            let metadata = std::fs::metadata(&path)
                .or_else(|_| entry.metadata())
                .map_err(|err| {
                    BrickError::Internal(format!(
                        "failed reading metadata for '{}': {err}",
                        path.display()
                    ))
                })?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = path
                .strip_prefix(&canon_root)
                .map_err(|_| BrickError::InvalidInput("entry outside workspace root".into()))?;
            let posix_path = rel
                .components()
                .filter_map(|c| match c {
                    Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/");

            entries.push(FsEntry {
                name,
                path: posix_path,
                is_dir: metadata.is_dir(),
                size_bytes: if metadata.is_dir() { 0 } else { metadata.len() },
            });
        }

        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.name.cmp(&b.name))
        });
        Ok(entries)
    }

    fn read_workspace_file(&self, rel_path: &str) -> Result<(PathBuf, String), BrickError> {
        let (_, canon_file) = self.resolve_workspace_path(rel_path)?;
        let metadata = std::fs::metadata(&canon_file).map_err(|err| {
            BrickError::Internal(format!("failed to stat '{rel_path}': {err}"))
        })?;
        if !metadata.is_file() {
            return Err(BrickError::InvalidInput(format!(
                "path '{rel_path}' is not a regular file"
            )));
        }
        if metadata.len() > MAX_FS_READ_BYTES as u64 {
            return Err(BrickError::InvalidInput(format!(
                "file '{rel_path}' exceeds maximum size of {MAX_FS_READ_BYTES} bytes"
            )));
        }

        let bytes = std::fs::read(&canon_file).map_err(|err| {
            BrickError::Internal(format!("failed to read '{rel_path}': {err}"))
        })?;
        if bytes.len() > MAX_FS_READ_BYTES {
            return Err(BrickError::InvalidInput(format!(
                "file '{rel_path}' exceeds maximum size of {MAX_FS_READ_BYTES} bytes"
            )));
        }

        let content = String::from_utf8(bytes).map_err(|_| {
            BrickError::InvalidInput(format!("file '{rel_path}' is not valid UTF-8"))
        })?;
        Ok((canon_file, content))
    }
    fn canonical_workspace_root(&self) -> Result<PathBuf, BrickError> {
        let root = self
            .workspace_root()
            .ok_or_else(|| BrickError::InvalidInput("no workspace root configured".into()))?;
        std::fs::canonicalize(&root).map_err(|err| {
            BrickError::Internal(format!(
                "workspace root '{}' cannot be resolved: {err}",
                root.display()
            ))
        })
    }
    /// Returns the workspace-relative POSIX path for `abs_path` when it lives under the root.
    fn workspace_relative_path(&self, abs_path: &Path) -> Option<String> {
        let root = self.workspace_root()?;
        let canon_root = std::fs::canonicalize(&root).ok()?;
        let canon_target = std::fs::canonicalize(abs_path).ok()?;
        let rel = canon_target.strip_prefix(&canon_root).ok()?;
        Some(
            rel.components()
                .filter_map(|c| match c {
                    Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/"),
        )
    }
    /// Writes `content` to the workspace-relative `rel_path`, creating missing parents inside the root.
    fn write_workspace_file(&self, rel_path: &str, content: &str) -> Result<PathBuf, BrickError> {
        validate_relative_subpath(rel_path, false).map_err(|err| {
            BrickError::InvalidInput(format!("invalid save path '{rel_path}': {err}"))
        })?;
        // Degenerate spellings (".", trailing separators) would target the root itself
        // or a directory-style path rather than a file.
        if rel_path.ends_with('/') || rel_path.ends_with('\\') {
            return Err(BrickError::InvalidInput(format!(
                "save path '{rel_path}' must name a file"
            )));
        }
        if Path::new(rel_path).file_name().is_none() {
            return Err(BrickError::InvalidInput(format!(
                "save path '{rel_path}' must name a file"
            )));
        }
        if content.len() > MAX_FS_WRITE_BYTES {
            return Err(BrickError::InvalidInput(format!(
                "buffer content exceeds maximum write size of {MAX_FS_WRITE_BYTES} bytes"
            )));
        }
        let canon_root = self.canonical_workspace_root()?;
        // The candidate stays confined because `rel_path` passed traversal validation.
        let target = canon_root.join(rel_path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|err| {
                BrickError::Internal(format!(
                    "failed to create parent directories for '{rel_path}': {err}"
                ))
            })?;
            let canon_parent = std::fs::canonicalize(parent).map_err(|err| {
                BrickError::Internal(format!(
                    "failed to resolve parent of '{rel_path}': {err}"
                ))
            })?;
            if !canon_parent.starts_with(&canon_root) {
                return Err(BrickError::InvalidInput(format!(
                    "save path '{rel_path}' escapes workspace root"
                )));
            }
        }
        // Reject existing symlink targets resolving outside the workspace root.
        if let Ok(canon_target) = std::fs::canonicalize(&target) {
            if !canon_target.starts_with(&canon_root) {
                return Err(BrickError::InvalidInput(format!(
                    "save path '{rel_path}' escapes workspace root"
                )));
            }
        }
        std::fs::write(&target, content).map_err(|err| {
            BrickError::Internal(format!("failed to write '{rel_path}': {err}"))
        })?;
        Ok(target)
    }
    /// Writes `content` to an existing absolute buffer path that must stay inside the workspace root.
    fn write_existing_workspace_file(
        &self,
        abs_path: &Path,
        content: &str,
    ) -> Result<PathBuf, BrickError> {
        if content.len() > MAX_FS_WRITE_BYTES {
            return Err(BrickError::InvalidInput(format!(
                "buffer content exceeds maximum write size of {MAX_FS_WRITE_BYTES} bytes"
            )));
        }
        let canon_root = self.canonical_workspace_root()?;
        let parent =
            abs_path
                .parent()
                .ok_or_else(|| BrickError::InvalidInput(format!(
                    "buffer path '{}' has no parent directory",
                    abs_path.display()
                )))?;
        let canon_parent = std::fs::canonicalize(parent).map_err(|err| {
            BrickError::Internal(format!(
                "failed to resolve buffer path '{}': {err}",
                abs_path.display()
            ))
        })?;
        if !canon_parent.starts_with(&canon_root) {
            return Err(BrickError::InvalidInput(format!(
                "buffer path '{}' escapes workspace root",
                abs_path.display()
            )));
        }
        if let Ok(canon_target) = std::fs::canonicalize(abs_path) {
            if !canon_target.starts_with(&canon_root) {
                return Err(BrickError::InvalidInput(format!(
                    "buffer path '{}' escapes workspace root",
                    abs_path.display()
                )));
            }
        }
        std::fs::write(abs_path, content).map_err(|err| {
            BrickError::Internal(format!(
                "failed to write buffer path '{}': {err}",
                abs_path.display()
            ))
        })?;
        Ok(abs_path.to_path_buf())
    }
}

/// Validates that `rel_path` is a relative path that never traverses above its root directory.
pub(crate) fn validate_relative_subpath(
    rel_path: &str,
    allow_dot_root: bool,
) -> Result<(), BrickError> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty() && !allow_dot_root {
        return Err(BrickError::InvalidInput("path must not be empty".into()));
    }
    if Path::new(rel_path).is_absolute()
        || rel_path.starts_with('/')
        || rel_path.starts_with('\\')
    {
        return Err(BrickError::InvalidInput(format!(
            "absolute path '{rel_path}' is not allowed"
        )));
    }

    let mut depth: usize = 0;
    for comp in Path::new(rel_path).components() {
        match comp {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => {
                if depth == 0 {
                    return Err(BrickError::InvalidInput(format!(
                        "path '{rel_path}' escapes root directory"
                    )));
                }
                depth -= 1;
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(BrickError::InvalidInput(format!(
                    "path '{rel_path}' must be relative"
                )));
            }
        }
    }

    Ok(())
}

fn is_ignored_watch_path(rel: &Path) -> bool {
    rel.components().any(|c| match c {
        Component::Normal(name) => {
            let s = name.to_string_lossy();
            WORKSPACE_LIST_SKIP_DIRS.contains(&s.as_ref())
        }
        _ => false,
    })
}

fn compile_search_regex(
    pattern: &str,
    is_regex: bool,
    case_sensitive: bool,
) -> Result<regex::Regex, BrickError> {
    let raw = if is_regex {
        pattern.to_string()
    } else {
        regex::escape(pattern)
    };
    regex::RegexBuilder::new(&raw)
        .case_insensitive(!case_sensitive)
        .size_limit(1 << 20)
        .build()
        .map_err(|err| {
            BrickError::InvalidInput(format!("invalid search pattern '{pattern}': {err}"))
        })
}

fn glob_matches(glob: &str, path: &str) -> bool {
    let target = if glob.contains('/') {
        path
    } else {
        path.rsplit('/').next().unwrap_or(path)
    };
    let mut regex_str = String::from("^");
    for ch in glob.chars() {
        match ch {
            '*' => regex_str.push_str(".*"),
            '?' => regex_str.push('.'),
            other => regex_str.push_str(&regex::escape(&other.to_string())),
        }
    }
    regex_str.push('$');
    regex::Regex::new(&regex_str)
        .map(|re| re.is_match(target))
        .unwrap_or(false)
}

fn build_preview(line: &str, match_start: usize, match_end: usize) -> String {
    const MAX_PREVIEW_CHARS: usize = 200;
    let marked = format!(
        "{}>>{}<<{}",
        &line[..match_start],
        &line[match_start..match_end],
        &line[match_end..]
    );
    let trimmed = marked.trim();
    if trimmed.chars().count() <= MAX_PREVIEW_CHARS {
        trimmed.to_string()
    } else {
        trimmed.chars().take(MAX_PREVIEW_CHARS).collect()
    }
}
