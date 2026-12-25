use crate::{
    BrickError, BrickEvent, BufferId, BufferSnapshot, Capability, FsEntry, HtmlFragment,
    SubscriptionId, TextEdit, UiSlot,
};
use std::path::PathBuf;

/// Capability-scoped handle passed to a Brick by `brick-core`.
pub trait BrickContext: Send + Sync {
    /// Returns the Brick identifier associated with this context.
    fn brick_id(&self) -> &str;

    /// Returns `true` if the Brick was granted `cap`.
    fn has_capability(&self, cap: Capability) -> bool;

    /// Returns `Ok(())` if `cap` is granted, or `BrickError::PermissionDenied` otherwise.
    fn require_capability(&self, cap: Capability) -> Result<(), BrickError> {
        if self.has_capability(cap) {
            Ok(())
        } else {
            Err(BrickError::PermissionDenied {
                brick_id: self.brick_id().to_string(),
                capability: cap,
            })
        }
    }

    /// Subscribes to Event Bus topics matching `topic_pattern` (requires `events:subscribe`).
    fn subscribe(&self, topic_pattern: &str) -> Result<SubscriptionId, BrickError>;

    /// Emits an event onto the Event Bus (requires `events:publish`).
    fn emit_event(&self, topic: &str, payload: serde_json::Value) -> Result<(), BrickError>;

    /// Registers a named command owned by this Brick (requires `commands:register`).
    fn register_command(&self, command: &str) -> Result<(), BrickError>;

    /// Dispatches a named command on the bus (requires `commands:execute`).
    fn dispatch_command(
        &self,
        command: &str,
        payload: serde_json::Value,
    ) -> Result<serde_json::Value, BrickError>;

    /// Reads the currently active buffer snapshot, if any (requires `buffer:read`).
    fn read_active_buffer(&self) -> Result<Option<BufferSnapshot>, BrickError>;

    /// Reads a buffer snapshot by ID (requires `buffer:read`).
    fn read_buffer(&self, id: BufferId) -> Result<BufferSnapshot, BrickError>;

    /// Applies an edit to a buffer and returns its new version (requires `buffer:write`).
    fn apply_buffer_edit(&self, id: BufferId, edit: TextEdit) -> Result<u64, BrickError>;

    /// Requests a UI slot refresh for this Brick (requires `ui:slot`).
    fn request_slot_refresh(&self, slot: UiSlot) -> Result<(), BrickError>;

    /// Returns the configured workspace root path, if any.
    fn workspace_root(&self) -> Option<PathBuf>;

    /// Lists entries in a workspace-relative directory (requires `fs:read`).
    fn fs_list_dir(&self, rel_path: &str) -> Result<Vec<FsEntry>, BrickError>;

    /// Reads a workspace-relative UTF-8 text file (requires `fs:read`).
    fn fs_read_file(&self, rel_path: &str) -> Result<String, BrickError>;

    /// Returns an owned `Arc<dyn BrickContext>` if supported by the host context.
    fn clone_arc(&self) -> Option<std::sync::Arc<dyn BrickContext>> {
        None
    }
}

/// Core extension contract implemented by Bricks.
pub trait BrickExtension: Send + Sync {
    /// Unique Brick identifier matching `brick.toml` (e.g. `"@official/word-counter"`).
    fn id(&self) -> &str;

    /// Called once when the Brick is loaded and capabilities are granted.
    fn on_load(&self, ctx: &dyn BrickContext) -> Result<(), BrickError>;

    /// Called before the Brick is unloaded; clean up any external resources.
    fn on_unload(&self, _ctx: &dyn BrickContext) -> Result<(), BrickError> {
        Ok(())
    }

    /// Called when an event matching one of this Brick's subscriptions is published.
    fn on_event(&self, _ctx: &dyn BrickContext, _event: &BrickEvent) -> Result<(), BrickError> {
        Ok(())
    }

    /// Convenience hook invoked when any buffer with a path is saved.
    fn on_file_saved(&self, _path: &str, _content: &str) {}

    /// Called when a command registered by this Brick is invoked.
    fn on_command(
        &self,
        _ctx: &dyn BrickContext,
        _command: &str,
        _payload: serde_json::Value,
    ) -> Result<serde_json::Value, BrickError> {
        Ok(serde_json::Value::Null)
    }

    /// Returns an HTMX + Alpine.js HTML fragment for the requested UI slot.
    fn render_slot(
        &self,
        _slot: UiSlot,
        _ctx: &dyn BrickContext,
    ) -> Result<Option<HtmlFragment>, BrickError> {
        Ok(None)
    }
}
