use crate::state::{AppState, BrickSummary};
use brick_sdk::{BrickEvent, BufferId, BufferSnapshot, TextEdit, UiSlot};
use tauri::State;

#[tauri::command]
pub fn get_active_buffer(state: State<'_, AppState>) -> Result<Option<BufferSnapshot>, String> {
    state.active_buffer()
}

#[tauri::command]
pub fn list_buffers(state: State<'_, AppState>) -> Vec<BufferSnapshot> {
    state.list_buffers()
}

#[tauri::command]
pub fn close_buffer(state: State<'_, AppState>, buffer_id: u64) -> Result<(), String> {
    state.close_buffer(buffer_id)
}

#[tauri::command]
pub fn revert_buffer(state: State<'_, AppState>, buffer_id: u64) -> Result<BufferSnapshot, String> {
    state.revert_buffer(buffer_id)
}

#[tauri::command]
pub fn create_buffer(
    state: State<'_, AppState>,
    initial_content: String,
) -> Result<BufferSnapshot, String> {
    state.create_buffer(initial_content)
}

#[tauri::command]
pub fn set_buffer_content(
    state: State<'_, AppState>,
    buffer_id: u64,
    content: String,
) -> Result<BufferSnapshot, String> {
    state.set_buffer_content(BufferId::new(buffer_id), content)
}

#[tauri::command]
pub fn apply_buffer_edit(
    state: State<'_, AppState>,
    buffer_id: u64,
    edit: TextEdit,
) -> Result<BufferSnapshot, String> {
    state.apply_buffer_edit(BufferId::new(buffer_id), edit)
}

#[tauri::command]
pub fn undo_buffer(state: State<'_, AppState>, buffer_id: u64) -> Result<BufferSnapshot, String> {
    state.undo_buffer(BufferId::new(buffer_id))
}

#[tauri::command]
pub fn redo_buffer(state: State<'_, AppState>, buffer_id: u64) -> Result<BufferSnapshot, String> {
    state.redo_buffer(BufferId::new(buffer_id))
}

#[tauri::command]
pub fn save_buffer(
    state: State<'_, AppState>,
    buffer_id: u64,
    path: Option<String>,
) -> Result<BufferSnapshot, String> {
    state.save_buffer(BufferId::new(buffer_id), path)
}

#[tauri::command]
pub fn render_slot(state: State<'_, AppState>, slot: UiSlot) -> Result<String, String> {
    state.render_slot(slot)
}

#[tauri::command]
pub fn dispatch_command(
    state: State<'_, AppState>,
    command: String,
    payload: serde_json::Value,
) -> Result<serde_json::Value, String> {
    state.dispatch_command(&command, payload)
}

#[tauri::command]
pub fn htmx_request(
    state: State<'_, AppState>,
    method: String,
    path: String,
    params: Option<serde_json::Value>,
) -> Result<String, String> {
    state.handle_htmx_request_with_params(&method, &path, params)
}

#[tauri::command]
pub fn get_recent_events(state: State<'_, AppState>) -> Vec<BrickEvent> {
    state.recent_events()
}

#[tauri::command]
pub fn list_bricks(state: State<'_, AppState>) -> Vec<BrickSummary> {
    state.list_bricks()
}

#[tauri::command]
pub fn load_brick(state: State<'_, AppState>, brick_id: String) -> Result<BrickSummary, String> {
    state.load_brick(&brick_id)
}

#[tauri::command]
pub fn unload_brick(state: State<'_, AppState>, brick_id: String) -> Result<(), String> {
    state.unload_brick(&brick_id)
}

#[tauri::command]
pub fn set_brick_slot(
    state: State<'_, AppState>,
    brick_id: String,
    slot: Option<UiSlot>,
) -> Result<BrickSummary, String> {
    state.set_brick_slot(&brick_id, slot)
}
