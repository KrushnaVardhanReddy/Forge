use crate::bus::EventCommandBus;
use brick_sdk::{BrickError, BufferId, BufferSnapshot, Position, TextEdit};
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone)]
struct EditRecord {
    start: usize,
    old_text: String,
    new_text: String,
    prev_revision: u64,
    next_revision: u64,
    prev_cursor: Position,
    next_cursor: Position,
}

/// In-memory UTF-8 text buffer with undo/redo history and dirty revision tracking.
#[derive(Debug, Clone)]
pub struct TextBuffer {
    id: BufferId,
    path: Option<PathBuf>,
    content: String,
    version: u64,
    current_revision: u64,
    saved_revision: Option<u64>,
    next_revision: u64,
    cursor: Position,
    undo_stack: Vec<EditRecord>,
    redo_stack: Vec<EditRecord>,
}

impl TextBuffer {
    /// Creates a new buffer initialized at version 1 and clean relative to `initial_content`.
    pub fn new(id: BufferId, path: Option<PathBuf>, initial_content: impl Into<String>) -> Self {
        Self {
            id,
            path,
            content: initial_content.into(),
            version: 1,
            current_revision: 0,
            saved_revision: Some(0),
            next_revision: 1,
            cursor: Position::default(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn id(&self) -> BufferId {
        self.id
    }

    pub fn path(&self) -> Option<&PathBuf> {
        self.path.as_ref()
    }

    pub fn content(&self) -> &str {
        &self.content
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn is_dirty(&self) -> bool {
        self.saved_revision != Some(self.current_revision)
    }

    pub fn cursor(&self) -> Position {
        self.cursor
    }

    pub fn set_cursor(&mut self, pos: Position) -> Result<(), BrickError> {
        let _ = self.position_to_offset(pos)?;
        self.cursor = pos;
        Ok(())
    }

    /// Inserts `text` at byte `offset`, validating UTF-8 character boundaries.
    pub fn insert(&mut self, offset: usize, text: &str) -> Result<u64, BrickError> {
        self.replace(offset, offset, text)
    }

    /// Deletes bytes in `[start, end)`, validating bounds and UTF-8 boundaries.
    pub fn delete(&mut self, start: usize, end: usize) -> Result<u64, BrickError> {
        self.replace(start, end, "")
    }

    /// Replaces bytes in `[start, end)` with `text`, validating bounds and UTF-8 boundaries.
    pub fn replace(&mut self, start: usize, end: usize, text: &str) -> Result<u64, BrickError> {
        self.validate_range(start, end)?;

        let prev_cursor = self.cursor;
        let old_text = self.content[start..end].to_string();
        let prev_revision = self.current_revision;
        let next_revision = self.next_revision;
        self.next_revision += 1;

        self.content.replace_range(start..end, text);
        let new_end = start + text.len();
        let next_cursor = self.offset_to_position(new_end).unwrap_or(prev_cursor);

        self.undo_stack.push(EditRecord {
            start,
            old_text,
            new_text: text.to_string(),
            prev_revision,
            next_revision,
            prev_cursor,
            next_cursor,
        });
        self.redo_stack.clear();

        self.current_revision = next_revision;
        self.cursor = next_cursor;
        self.version += 1;

        // If the saved revision lived only on the cleared redo branch, it is no longer reachable.
        if let Some(saved) = self.saved_revision {
            let reachable = saved == self.current_revision
                || self.undo_stack.iter().any(|e| e.prev_revision == saved);
            if !reachable {
                self.saved_revision = None;
            }
        }

        Ok(self.version)
    }

    /// Applies a [`TextEdit`] (byte-offset or `(line, column)` based).
    pub fn apply_edit(&mut self, edit: TextEdit) -> Result<u64, BrickError> {
        match edit {
            TextEdit::Insert { offset, text } => self.insert(offset, &text),
            TextEdit::Delete { start, end } => self.delete(start, end),
            TextEdit::Replace { start, end, text } => self.replace(start, end, &text),
            TextEdit::InsertAt { line, column, text } => {
                let offset = self.position_to_offset(Position::new(line, column))?;
                self.insert(offset, &text)
            }
            TextEdit::DeleteRange { start, end } => {
                let s = self.position_to_offset(start)?;
                let e = self.position_to_offset(end)?;
                self.delete(s, e)
            }
            TextEdit::ReplaceRange { start, end, text } => {
                let s = self.position_to_offset(start)?;
                let e = self.position_to_offset(end)?;
                self.replace(s, e, &text)
            }
        }
    }

    /// Undoes the last edit, returning `Ok(true)` if an edit was undone or `Ok(false)` if empty.
    pub fn undo(&mut self) -> Result<bool, BrickError> {
        let Some(record) = self.undo_stack.pop() else {
            return Ok(false);
        };
        let end = record.start + record.new_text.len();
        self.content.replace_range(record.start..end, &record.old_text);
        self.current_revision = record.prev_revision;
        self.cursor = record.prev_cursor;
        self.version += 1;
        self.redo_stack.push(record);
        Ok(true)
    }

    /// Redoes the most recently undone edit, returning `Ok(true)` if applied or `Ok(false)` if empty.
    pub fn redo(&mut self) -> Result<bool, BrickError> {
        let Some(record) = self.redo_stack.pop() else {
            return Ok(false);
        };
        let end = record.start + record.old_text.len();
        self.content.replace_range(record.start..end, &record.new_text);
        self.current_revision = record.next_revision;
        self.cursor = record.next_cursor;
        self.version += 1;
        self.undo_stack.push(record);
        Ok(true)
    }

    /// Marks the current revision as saved and optionally updates the associated file path.
    pub fn mark_saved(&mut self, new_path: Option<PathBuf>) {
        if let Some(path) = new_path {
            self.path = Some(path);
        }
        self.saved_revision = Some(self.current_revision);
    }

    /// Returns the number of logical lines in the buffer (at least 1).
    pub fn line_count(&self) -> usize {
        self.line_spans().len()
    }

    /// Converts a byte offset to a zero-indexed `(line, column)` [`Position`].
    pub fn offset_to_position(&self, offset: usize) -> Result<Position, BrickError> {
        if offset > self.content.len() {
            return Err(BrickError::InvalidInput(format!(
                "byte offset {offset} out of bounds (len {})",
                self.content.len()
            )));
        }
        if !self.content.is_char_boundary(offset) {
            return Err(BrickError::InvalidUtf8Boundary { offset });
        }

        for (line_idx, (start, end)) in self.line_spans().into_iter().enumerate() {
            if offset <= end {
                let col = self.content[start..offset].chars().count();
                return Ok(Position::new(line_idx, col));
            }
            // If offset falls on the '\r' of a "\r\n" terminator, snap to the end of this line.
            if self.content.as_bytes().get(end) == Some(&b'\r') && offset == end + 1 {
                let col = self.content[start..end].chars().count();
                return Ok(Position::new(line_idx, col));
            }
        }

        let spans = self.line_spans();
        let last_idx = spans.len().saturating_sub(1);
        let (start, end) = spans[last_idx];
        Ok(Position::new(last_idx, self.content[start..end].chars().count()))
    }

    /// Converts a zero-indexed `(line, column)` [`Position`] into a UTF-8 byte offset.
    pub fn position_to_offset(&self, pos: Position) -> Result<usize, BrickError> {
        let spans = self.line_spans();
        let Some(&(start, end)) = spans.get(pos.line) else {
            return Err(BrickError::InvalidInput(format!(
                "line {} out of bounds (line count {})",
                pos.line,
                spans.len()
            )));
        };

        let line_str = &self.content[start..end];
        let mut char_count = 0usize;
        for (byte_idx, _) in line_str.char_indices() {
            if char_count == pos.column {
                return Ok(start + byte_idx);
            }
            char_count += 1;
        }
        if char_count == pos.column {
            return Ok(end);
        }

        Err(BrickError::InvalidInput(format!(
            "column {} out of bounds for line {} (len {} chars)",
            pos.column, pos.line, char_count
        )))
    }

    /// Returns an immutable [`BufferSnapshot`] of the current buffer state.
    pub fn snapshot(&self) -> BufferSnapshot {
        BufferSnapshot {
            id: self.id,
            path: self.path.clone(),
            content: self.content.clone(),
            version: self.version,
            is_dirty: self.is_dirty(),
            cursor: self.cursor,
        }
    }

    fn validate_range(&self, start: usize, end: usize) -> Result<(), BrickError> {
        if start > end || end > self.content.len() {
            return Err(BrickError::InvalidInput(format!(
                "invalid byte range [{start}, {end}) for buffer len {}",
                self.content.len()
            )));
        }
        if !self.content.is_char_boundary(start) {
            return Err(BrickError::InvalidUtf8Boundary { offset: start });
        }
        if !self.content.is_char_boundary(end) {
            return Err(BrickError::InvalidUtf8Boundary { offset: end });
        }
        Ok(())
    }

    /// Returns `(byte_start, byte_end)` for every line, excluding `\n` and `\r\n` terminators.
    fn line_spans(&self) -> Vec<(usize, usize)> {
        let bytes = self.content.as_bytes();
        let mut spans = Vec::new();
        let mut line_start = 0usize;

        for (i, &b) in bytes.iter().enumerate() {
            if b == b'\n' {
                let line_end = if i > line_start && bytes[i - 1] == b'\r' {
                    i - 1
                } else {
                    i
                };
                spans.push((line_start, line_end));
                line_start = i + 1;
            }
        }
        spans.push((line_start, bytes.len()));
        spans
    }
}

struct BufferManagerInner {
    next_id: u64,
    active_buffer: Option<BufferId>,
    buffers: HashMap<BufferId, TextBuffer>,
}

/// Manages all open [`TextBuffer`] instances and emits buffer lifecycle events onto [`EventCommandBus`].
pub struct BufferManager {
    inner: RwLock<BufferManagerInner>,
    bus: Option<Arc<EventCommandBus>>,
}

impl Default for BufferManager {
    fn default() -> Self {
        Self::new()
    }
}

impl BufferManager {
    /// Creates a standalone `BufferManager` without an attached Event Bus.
    pub fn new() -> Self {
        Self {
            inner: RwLock::new(BufferManagerInner {
                next_id: 1,
                active_buffer: None,
                buffers: HashMap::new(),
            }),
            bus: None,
        }
    }

    /// Creates a `BufferManager` wired to emit buffer lifecycle events onto `bus`.
    pub fn with_bus(bus: Arc<EventCommandBus>) -> Self {
        Self {
            inner: RwLock::new(BufferManagerInner {
                next_id: 1,
                active_buffer: None,
                buffers: HashMap::new(),
            }),
            bus: Some(bus),
        }
    }

    /// Creates a new untitled buffer with `initial_content` and makes it active if none is active.
    pub fn create_untitled(&self, initial_content: impl Into<String>) -> Result<BufferId, BrickError> {
        self.open_text(None, initial_content)
    }

    /// Opens a buffer from in-memory text and an optional file path.
    pub fn open_text(
        &self,
        path: Option<PathBuf>,
        content: impl Into<String>,
    ) -> Result<BufferId, BrickError> {
        let (id, path_str) = {
            let mut inner = self.inner.write().expect("buffer lock poisoned");
            let id = BufferId::new(inner.next_id);
            inner.next_id += 1;
            let path_str = path.as_ref().map(|p| p.to_string_lossy().into_owned());
            let buf = TextBuffer::new(id, path, content);
            inner.buffers.insert(id, buf);
            if inner.active_buffer.is_none() {
                inner.active_buffer = Some(id);
            }
            (id, path_str)
        };

        self.emit(
            "buffer:opened",
            json!({
                "buffer_id": id.as_u64(),
                "path": path_str,
            }),
        )?;
        Ok(id)
    }

    /// Reads a UTF-8 file from disk and opens it as a buffer.
    pub fn open_file(&self, path: impl AsRef<Path>) -> Result<BufferId, BrickError> {
        let path_ref = path.as_ref();
        let content = std::fs::read_to_string(path_ref).map_err(|err| {
            BrickError::Internal(format!("failed to read '{}': {err}", path_ref.display()))
        })?;
        self.open_text(Some(path_ref.to_path_buf()), content)
    }

    /// Returns a snapshot of the buffer identified by `id`.
    pub fn get(&self, id: BufferId) -> Result<BufferSnapshot, BrickError> {
        let inner = self.inner.read().expect("buffer lock poisoned");
        inner
            .buffers
            .get(&id)
            .map(TextBuffer::snapshot)
            .ok_or_else(|| BrickError::NotFound(format!("buffer {id} not found")))
    }

    /// Returns snapshots of all open buffers ordered by `BufferId` ascending.
    pub fn list(&self) -> Vec<BufferSnapshot> {
        let inner = self.inner.read().expect("buffer lock poisoned");
        let mut snaps: Vec<BufferSnapshot> = inner.buffers.values().map(TextBuffer::snapshot).collect();
        snaps.sort_by_key(|s| s.id.as_u64());
        snaps
    }

    /// Finds an open buffer whose path matches `path`.
    pub fn find_by_path(&self, path: &Path) -> Option<BufferId> {
        let inner = self.inner.read().expect("buffer lock poisoned");
        inner
            .buffers
            .iter()
            .find(|(_, buf)| buf.path().map(PathBuf::as_path) == Some(path))
            .map(|(id, _)| *id)
    }

    /// Returns the currently active buffer ID, if any.
    pub fn active_buffer_id(&self) -> Option<BufferId> {
        self.inner
            .read()
            .expect("buffer lock poisoned")
            .active_buffer
    }

    /// Sets the active buffer to `id`, emitting `buffer:active_changed` when the active buffer changes.
    pub fn set_active_buffer(&self, id: BufferId) -> Result<(), BrickError> {
        let (changed, path_str) = {
            let mut inner = self.inner.write().expect("buffer lock poisoned");
            let buf = inner
                .buffers
                .get(&id)
                .ok_or_else(|| BrickError::NotFound(format!("buffer {id} not found")))?;
            let path_str = buf.path().map(|p| p.to_string_lossy().into_owned());
            let changed = inner.active_buffer != Some(id);
            inner.active_buffer = Some(id);
            (changed, path_str)
        };
        if changed {
            // Activation already mutated state; a bus publish failure must not surface as a
            // failed activation, so the emission is best-effort here.
            let _ = self.emit(
                "buffer:active_changed",
                json!({
                    "buffer_id": id.as_u64(),
                    "path": path_str,
                }),
            );
        }
        Ok(())
    }

    /// Returns a snapshot of the currently active buffer, if any.
    pub fn active_buffer(&self) -> Result<Option<BufferSnapshot>, BrickError> {
        let inner = self.inner.read().expect("buffer lock poisoned");
        Ok(inner
            .active_buffer
            .and_then(|id| inner.buffers.get(&id))
            .map(TextBuffer::snapshot))
    }

    /// Sets the cursor position on buffer `id`.
    pub fn set_cursor(&self, id: BufferId, pos: Position) -> Result<(), BrickError> {
        let mut inner = self.inner.write().expect("buffer lock poisoned");
        let buf = inner
            .buffers
            .get_mut(&id)
            .ok_or_else(|| BrickError::NotFound(format!("buffer {} not found", id.as_u64())))?;
        buf.set_cursor(pos)
    }

    /// Applies a [`TextEdit`] to buffer `id`, returning its new version and emitting `buffer:changed`.
    pub fn apply_edit(&self, id: BufferId, edit: TextEdit) -> Result<u64, BrickError> {
        let (version, is_dirty) = {
            let mut inner = self.inner.write().expect("buffer lock poisoned");
            let buf = inner
                .buffers
                .get_mut(&id)
                .ok_or_else(|| BrickError::NotFound(format!("buffer {id} not found")))?;
            let version = buf.apply_edit(edit)?;
            (version, buf.is_dirty())
        };

        self.emit(
            "buffer:changed",
            json!({
                "buffer_id": id.as_u64(),
                "version": version,
                "is_dirty": is_dirty,
            }),
        )?;
        Ok(version)
    }

    /// Undoes the last edit in buffer `id` and emits `buffer:changed` if state changed.
    pub fn undo(&self, id: BufferId) -> Result<bool, BrickError> {
        let (changed, version, is_dirty) = {
            let mut inner = self.inner.write().expect("buffer lock poisoned");
            let buf = inner
                .buffers
                .get_mut(&id)
                .ok_or_else(|| BrickError::NotFound(format!("buffer {id} not found")))?;
            let changed = buf.undo()?;
            (changed, buf.version(), buf.is_dirty())
        };

        if changed {
            self.emit(
                "buffer:changed",
                json!({
                    "buffer_id": id.as_u64(),
                    "version": version,
                    "is_dirty": is_dirty,
                }),
            )?;
        }
        Ok(changed)
    }

    /// Redoes the last undone edit in buffer `id` and emits `buffer:changed` if state changed.
    pub fn redo(&self, id: BufferId) -> Result<bool, BrickError> {
        let (changed, version, is_dirty) = {
            let mut inner = self.inner.write().expect("buffer lock poisoned");
            let buf = inner
                .buffers
                .get_mut(&id)
                .ok_or_else(|| BrickError::NotFound(format!("buffer {id} not found")))?;
            let changed = buf.redo()?;
            (changed, buf.version(), buf.is_dirty())
        };

        if changed {
            self.emit(
                "buffer:changed",
                json!({
                    "buffer_id": id.as_u64(),
                    "version": version,
                    "is_dirty": is_dirty,
                }),
            )?;
        }
        Ok(changed)
    }

    /// Marks buffer `id` as saved (optionally updating its path) and emits `buffer:saved`.
    pub fn save(&self, id: BufferId, new_path: Option<PathBuf>) -> Result<u64, BrickError> {
        let (version, path_str) = {
            let mut inner = self.inner.write().expect("buffer lock poisoned");
            let buf = inner
                .buffers
                .get_mut(&id)
                .ok_or_else(|| BrickError::NotFound(format!("buffer {id} not found")))?;
            buf.mark_saved(new_path);
            (
                buf.version(),
                buf.path().map(|p| p.to_string_lossy().into_owned()),
            )
        };

        self.emit(
            "buffer:saved",
            json!({
                "buffer_id": id.as_u64(),
                "path": path_str,
                "version": version,
            }),
        )?;
        Ok(version)
    }

    /// Re-reads the buffer's on-disk file, replaces content as a single undoable edit,
    /// resets dirty tracking, and emits `buffer:changed` and `buffer:reverted`.
    pub fn revert(&self, id: BufferId) -> Result<u64, BrickError> {
        let path = {
            let inner = self.inner.read().expect("buffer lock poisoned");
            let buf = inner
                .buffers
                .get(&id)
                .ok_or_else(|| BrickError::NotFound(format!("buffer {id} not found")))?;
            buf.path().cloned().ok_or_else(|| {
                BrickError::InvalidInput(format!("cannot revert untitled buffer {id}"))
            })?
        };

        let disk_content = std::fs::read_to_string(&path).map_err(|err| {
            BrickError::Internal(format!("failed to read '{}': {err}", path.display()))
        })?;

        let (version, is_dirty, path_str) = {
            let mut inner = self.inner.write().expect("buffer lock poisoned");
            let buf = inner
                .buffers
                .get_mut(&id)
                .ok_or_else(|| BrickError::NotFound(format!("buffer {id} not found")))?;
            let current_len = buf.content().len();
            buf.apply_edit(TextEdit::Replace {
                start: 0,
                end: current_len,
                text: disk_content,
            })?;
            buf.mark_saved(None);
            (
                buf.version(),
                buf.is_dirty(),
                buf.path().map(|p| p.to_string_lossy().into_owned()),
            )
        };

        self.emit(
            "buffer:changed",
            json!({
                "buffer_id": id.as_u64(),
                "version": version,
                "is_dirty": is_dirty,
            }),
        )?;
        self.emit(
            "buffer:reverted",
            json!({
                "buffer_id": id.as_u64(),
                "path": path_str,
            }),
        )?;
        Ok(version)
    }

    /// Closes buffer `id`, updates the active buffer if needed, and emits `buffer:closed`.
    pub fn close(&self, id: BufferId) -> Result<(), BrickError> {
        let (fallback_id, fallback_path) = {
            let mut inner = self.inner.write().expect("buffer lock poisoned");
            if inner.buffers.remove(&id).is_none() {
                return Err(BrickError::NotFound(format!("buffer {id} not found")));
            }
            let mut fallback = (None, None);
            if inner.active_buffer == Some(id) {
                let new_active = inner.buffers.keys().copied().min();
                inner.active_buffer = new_active;
                fallback = (
                    new_active,
                    new_active
                        .and_then(|nid| inner.buffers.get(&nid))
                        .and_then(|buf| buf.path().map(|p| p.to_string_lossy().into_owned())),
                );
            }
            fallback
        };

        self.emit(
            "buffer:closed",
            json!({
                "buffer_id": id.as_u64(),
            }),
        )?;
        if let Some(new_id) = fallback_id {
            self.emit(
                "buffer:active_changed",
                json!({
                    "buffer_id": new_id.as_u64(),
                    "path": fallback_path,
                }),
            )?;
        }
        Ok(())
    }

    fn emit(&self, topic: &str, payload: serde_json::Value) -> Result<(), BrickError> {
        if let Some(bus) = &self.bus {
            bus.publish("core", topic, payload)?;
        }
        Ok(())
    }
}
