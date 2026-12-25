mod commands;
pub mod state;

pub use state::{AppState, BrickSummary, EventSink};
use brick_core::loader::{BrickUserConfig, DiscoveryConfig};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{Builder, Emitter, Runtime};

/// Configures any Tauri [`Builder`] (Wry or MockRuntime) with `state`, event forwarding, and IPC commands.
pub fn configure_builder<R: Runtime>(builder: Builder<R>, state: AppState) -> Builder<R> {
    let setup_state = state.clone();
    builder
        .manage(state)
        .setup(move |app| {
            let handle = app.handle().clone();
            setup_state.set_event_sink(Arc::new(move |event| {
                let _ = handle.emit("brick:event", event);
                if event.topic == "ui:slot_refresh" {
                    let _ = handle.emit("ui:slot_refresh", &event.payload);
                }
            }));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_active_buffer,
            commands::list_buffers,
            commands::close_buffer,
            commands::revert_buffer,
            commands::create_buffer,
            commands::set_buffer_content,
            commands::apply_buffer_edit,
            commands::undo_buffer,
            commands::redo_buffer,
            commands::save_buffer,
            commands::render_slot,
            commands::dispatch_command,
            commands::htmx_request,
            commands::get_recent_events,
            commands::list_bricks,
            commands::load_brick,
            commands::unload_brick,
            commands::set_brick_slot,
        ])
}

/// Builds the Tauri application wired to `state`.
pub fn build_app(state: AppState) -> Builder<tauri::Wry> {
    configure_builder(Builder::default(), state)
}

fn detect_workspace_root() -> Option<PathBuf> {
    let cwd = std::env::current_dir().ok()?;
    if cwd.join("bricks").is_dir() {
        return Some(cwd);
    }
    cwd.parent()
        .filter(|parent| parent.join("bricks").is_dir())
        .map(PathBuf::from)
}

/// Launches the BrickIDE Tauri desktop shell with pure core startup (zero Bricks auto-loaded).
pub fn run() {
    let workspace_root = detect_workspace_root();
    let discovery = DiscoveryConfig {
        workspace_root: workspace_root.clone(),
        user_plugins_dir: None,
        allow_workspace_override: true,
    };
    let state = AppState::with_discovery(workspace_root, discovery, BrickUserConfig::default_path());
    build_app(state)
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
