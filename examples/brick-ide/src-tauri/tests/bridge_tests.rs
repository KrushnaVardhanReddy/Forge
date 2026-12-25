use brick_core::loader::DiscoveryConfig;
use brick_ide_lib::state::BrickSummary;
use brick_ide_lib::{configure_builder, AppState};
use brick_sdk::{BufferId, BufferSnapshot, TextEdit, UiSlot};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::webview::InvokeRequest;
use tauri::Manager;

struct TempWorkspace {
    path: PathBuf,
}

impl TempWorkspace {
    fn new(prefix: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "brickide-bridge-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("failed to create temp workspace");
        Self { path }
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_ui_brick(
    workspace_root: &Path,
    dir_name: &str,
    brick_id: &str,
    slot: &str,
    html: &str,
) -> PathBuf {
    let brick_dir = workspace_root.join("bricks").join(dir_name);
    fs::create_dir_all(brick_dir.join("ui")).unwrap();
    fs::write(
        brick_dir.join("brick.toml"),
        format!(
            r#"
[brick]
id = "{brick_id}"
name = "{dir_name}"
version = "0.1.0"
tier = "ui"

[ui]
slot = "{slot}"
title = "{dir_name}"
priority = 5

[permissions]
capabilities = ["ui:slot"]
"#
        ),
    )
    .unwrap();
    fs::write(brick_dir.join("ui/index.html"), html).unwrap();
    brick_dir
}

#[test]
fn app_state_boots_pure_with_initial_buffer_and_no_loaded_bricks() {
    let state = AppState::new();

    let buf = state
        .active_buffer()
        .expect("active_buffer failed")
        .expect("expected initial active buffer");
    assert!(!buf.content.is_empty());
    assert!(!buf.is_dirty);

    let report = state.load_report();
    assert!(report.loaded.is_empty(), "expected 0 loaded bricks, got {:?}", report.loaded);
    assert!(report.skipped.is_empty(), "expected 0 skipped bricks, got {:?}", report.skipped);
    assert!(report.failed.is_empty(), "expected 0 failed bricks, got {:?}", report.failed);

    let loaded = state.host().loaded_bricks();
    assert!(
        loaded.is_empty(),
        "expected AppState::new() to start pure with 0 Bricks loaded, got {loaded:?}"
    );

    let left_html = state.render_slot(UiSlot::LeftSidebar).unwrap();
    assert!(left_html.contains("id=\"slot-left-sidebar\""));
    assert!(!left_html.contains("brick-official-word-counter"));

    let right_html = state.render_slot(UiSlot::RightSidebar).unwrap();
    assert!(right_html.contains("id=\"slot-right-sidebar\""));
    assert!(!right_html.contains("brick-official-welcome-panel"));
}

#[test]
fn app_state_with_workspace_discovers_bricks_without_auto_loading() {
    let ws = TempWorkspace::new("custom-bricks");
    write_ui_brick(
        &ws.path,
        "hello-brick",
        "@test/hello-brick",
        "LeftSidebar",
        r#"<div class="brick-panel">Hello from disk</div>"#,
    );

    let state = AppState::with_workspace(&ws.path);
    assert!(
        state.host().loaded_bricks().is_empty(),
        "expected pure startup with 0 auto-loaded bricks, got {:?}",
        state.host().loaded_bricks()
    );

    let catalog = state.list_bricks();
    let entry = catalog
        .iter()
        .find(|b| b.id == "@test/hello-brick")
        .expect("expected @test/hello-brick in discovered catalog");
    assert!(!entry.loaded);
    assert_eq!(entry.default_slot, Some(UiSlot::LeftSidebar));

    let loaded_summary = state.load_brick("@test/hello-brick").unwrap();
    assert!(loaded_summary.loaded);
    assert_eq!(loaded_summary.active_slot, Some(UiSlot::LeftSidebar));

    let html = state.render_slot(UiSlot::LeftSidebar).unwrap();
    assert!(html.contains("id=\"brick-test-hello-brick\""));
    assert!(html.contains("Hello from disk"));
}

#[test]
fn app_state_load_brick_from_path_loads_single_brick_explicitly() {
    let ws = TempWorkspace::new("explicit-path");
    let brick_dir = write_ui_brick(
        &ws.path,
        "explicit-brick",
        "@test/explicit-brick",
        "RightSidebar",
        r#"<div class="brick-panel">Loaded explicitly</div>"#,
    );

    let state = AppState::new();
    assert!(state.host().loaded_bricks().is_empty());

    let loaded_id = state.load_brick_from_path(&brick_dir).unwrap();
    assert_eq!(loaded_id, "@test/explicit-brick");

    let loaded = state.host().loaded_bricks();
    assert_eq!(loaded, vec!["@test/explicit-brick".to_string()]);
    assert_eq!(state.load_report().loaded, vec!["@test/explicit-brick".to_string()]);

    let right_html = state.render_slot(UiSlot::RightSidebar).unwrap();
    assert!(right_html.contains("id=\"brick-test-explicit-brick\""));
    assert!(right_html.contains("Loaded explicitly"));

    let events = state.recent_events();
    assert!(
        events.iter().any(|e| e.topic == "brick:loaded"),
        "expected brick:loaded event after explicit load, got {events:?}"
    );

    let missing_err = state.load_brick_from_path(ws.path.join("bricks/does-not-exist"));
    assert!(missing_err.is_err());
}

#[test]
fn typing_updates_buffer_emits_events_and_updates_active_buffer_endpoint() {
    let state = AppState::new();
    let initial = state.active_buffer().unwrap().unwrap();

    // No-op content update should not increment version or mark dirty.
    let unchanged = state
        .set_buffer_content(initial.id, initial.content.clone())
        .unwrap();
    assert_eq!(unchanged.version, initial.version);
    assert!(!unchanged.is_dirty);

    let observed_topics = Arc::new(Mutex::new(Vec::new()));
    let observed_c = Arc::clone(&observed_topics);
    state.set_event_sink(Arc::new(move |ev| {
        observed_c.lock().unwrap().push(ev.topic.clone());
    }));

    let updated = state
        .set_buffer_content(initial.id, "alpha beta gamma\ndelta".to_string())
        .unwrap();
    assert_eq!(updated.content, "alpha beta gamma\ndelta");
    assert!(updated.version > initial.version);
    assert!(updated.is_dirty);

    let sink_topics = observed_topics.lock().unwrap().clone();
    assert!(sink_topics.contains(&"buffer:changed".to_string()));

    let events = state.recent_events();
    assert!(
        events.iter().any(|e| e.topic == "buffer:changed"),
        "expected buffer:changed event, got {events:?}"
    );

    let active_json = state.handle_htmx_request("GET", "/buffers/active").unwrap();
    let parsed: BufferSnapshot = serde_json::from_str(&active_json).unwrap();
    assert_eq!(parsed.id, initial.id);
    assert_eq!(parsed.content, "alpha beta gamma\ndelta");
    assert!(parsed.is_dirty);
}

#[test]
fn undo_redo_save_and_create_buffer_update_active_buffer_and_emit_refresh() {
    let ws = TempWorkspace::new("save-ipc");
    let state = AppState::with_workspace(&ws.path);
    let initial = state.active_buffer().unwrap().unwrap();

    let edited = state
        .set_buffer_content(initial.id, "one two three four five".to_string())
        .unwrap();
    assert!(edited.is_dirty);

    let undone = state.undo_buffer(initial.id).unwrap();
    assert_eq!(undone.content, initial.content);
    assert!(!undone.is_dirty);

    let redone = state.redo_buffer(initial.id).unwrap();
    assert_eq!(redone.content, "one two three four five");
    assert!(redone.is_dirty);

    let saved = state
        .save_buffer(initial.id, Some("notes.txt".to_string()))
        .unwrap();
    assert!(!saved.is_dirty);
    assert!(saved
        .path
        .expect("saved buffer must adopt the provided path")
        .ends_with("notes.txt"));
    // Out-of-workspace save paths must be rejected by the validated IPC surface.
    let escaped = state.save_buffer(initial.id, Some("../escape.txt".to_string()));
    assert!(escaped.is_err());
    let absolute = state.save_buffer(initial.id, Some("/tmp/brick_test.txt".to_string()));
    assert!(absolute.is_err());

    let created = state.create_buffer("fresh buffer".to_string()).unwrap();
    assert_ne!(created.id, initial.id);
    assert_eq!(created.content, "fresh buffer");

    let events = state.recent_events();
    assert!(events.iter().any(|e| e.topic == "ui:slot_refresh"));

    let active_json = state.handle_htmx_request("GET", "/buffers/active").unwrap();
    let parsed: BufferSnapshot = serde_json::from_str(&active_json).unwrap();
    assert_eq!(parsed.id, created.id);
    assert_eq!(parsed.content, "fresh buffer");
}

#[test]
fn dispatch_command_and_htmx_bridge_return_expected_fragments() {
    let ws = TempWorkspace::new("htmx-bridge");
    let left_dir = write_ui_brick(
        &ws.path,
        "left-panel",
        "@test/left-panel",
        "LeftSidebar",
        r#"<div class="brick-panel">Left Panel</div>"#,
    );
    let right_dir = write_ui_brick(
        &ws.path,
        "right-panel",
        "@test/right-panel",
        "RightSidebar",
        r#"<div class="brick-panel">Right Panel</div>"#,
    );

    let state = AppState::new();
    state.load_brick_from_path(&left_dir).unwrap();
    state.load_brick_from_path(&right_dir).unwrap();

    let buf = state.active_buffer().unwrap().unwrap();
    state
        .set_buffer_content(buf.id, "brick one two".to_string())
        .unwrap();

    state
        .host()
        .bus()
        .register_command(
            "test-caller",
            "test.echo",
            Arc::new(|_, payload| Ok(json!({ "ok": true, "payload": payload }))),
        )
        .unwrap();

    let res = state
        .dispatch_command("test.echo", json!({ "count": 3 }))
        .unwrap();
    assert_eq!(res["ok"], true);
    assert_eq!(res["payload"]["count"], 3);

    let left_slot_html = state
        .handle_htmx_request("GET", "/slots/left-sidebar")
        .unwrap();
    assert!(left_slot_html.contains("id=\"slot-left-sidebar\""));
    assert!(left_slot_html.contains("id=\"brick-test-left-panel\""));

    let right_slot_html = state
        .handle_htmx_request("GET", "/slots/right-sidebar")
        .unwrap();
    assert!(right_slot_html.contains("id=\"slot-right-sidebar\""));
    assert!(right_slot_html.contains("id=\"brick-test-right-panel\""));

    let active_json = state.handle_htmx_request("GET", "/buffers/active").unwrap();
    let active: BufferSnapshot = serde_json::from_str(&active_json).unwrap();
    assert_eq!(active.content, "brick one two");

    let cmd_html = state
        .handle_htmx_request("POST", "/commands/test.echo")
        .unwrap();
    assert!(cmd_html.contains("id=\"slot-left-sidebar\""));

    let async_html = state
        .handle_htmx_request("POST", "/commands-async/test.echo")
        .unwrap();
    assert!(async_html.contains("data-request-id=\""));
    assert!(async_html.contains("data-command=\"test.echo\""));

    let events_html = state.handle_htmx_request("GET", "/events").unwrap();
    assert!(events_html.contains("id=\"event-feed-list\""));
    assert!(events_html.contains("buffer:changed"));

    let err = state
        .handle_htmx_request("GET", "/slots/unknown-slot")
        .unwrap_err();
    assert!(err.contains("unknown"));

    let missing_buf = state.set_buffer_content(BufferId::new(9999), "nope".to_string());
    assert!(missing_buf.is_err());
}

fn ipc_call<T: serde::de::DeserializeOwned>(
    webview: &tauri::WebviewWindow<tauri::test::MockRuntime>,
    cmd: &str,
    payload: serde_json::Value,
) -> T {
    let body = tauri::test::get_ipc_response(
        webview,
        InvokeRequest {
            cmd: cmd.into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            url: "tauri://localhost".parse().unwrap(),
            body: tauri::ipc::InvokeBody::Json(payload),
            headers: Default::default(),
            invoke_key: tauri::test::INVOKE_KEY.to_string(),
        },
    )
    .unwrap_or_else(|err| panic!("IPC '{cmd}' failed: {err:?}"));

    match body {
        tauri::ipc::InvokeResponseBody::Json(raw) => serde_json::from_str(&raw)
            .unwrap_or_else(|e| panic!("failed to decode JSON response for '{cmd}': {e}: {raw}")),
        tauri::ipc::InvokeResponseBody::Raw(bytes) => {
            panic!("unexpected raw IPC response for '{cmd}': {} bytes", bytes.len())
        }
    }
}

#[test]
fn tauri_mock_ipc_commands_bridge_buffer_edits_and_htmx_swaps() {
    let ws = TempWorkspace::new("mock-ipc");
    let left_dir = write_ui_brick(
        &ws.path,
        "left-panel",
        "@test/left-panel",
        "LeftSidebar",
        r#"<div class="brick-panel">Left Panel</div>"#,
    );
    let right_dir = write_ui_brick(
        &ws.path,
        "right-panel",
        "@test/right-panel",
        "RightSidebar",
        r#"<div class="brick-panel">Right Panel</div>"#,
    );

    let state = AppState::new();
    state.load_brick_from_path(&left_dir).unwrap();
    state.load_brick_from_path(&right_dir).unwrap();

    let app = configure_builder(tauri::test::mock_builder(), state)
        .build(tauri::generate_context!())
        .expect("failed to build mock tauri app");
    let webview = match app.get_webview_window("main") {
        Some(existing) => existing,
        None => {
            let data_dir = std::env::temp_dir().join(format!(
                "brickide-mock-{}",
                std::process::id()
            ));
            let _ = std::fs::create_dir_all(&data_dir);
            tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
                .data_directory(data_dir)
                .build()
                .expect("failed to build mock webview window")
        }
    };

    let active: BufferSnapshot = ipc_call(&webview, "get_active_buffer", json!({}));

    let edited: BufferSnapshot = ipc_call(
        &webview,
        "apply_buffer_edit",
        json!({
            "bufferId": active.id.as_u64(),
            "edit": TextEdit::Replace {
                start: 0,
                end: active.content.len(),
                text: "hello tauri htmx alpine".to_string(),
            }
        }),
    );
    assert_eq!(edited.content, "hello tauri htmx alpine");
    assert!(edited.is_dirty);

    let left_html: String = ipc_call(
        &webview,
        "htmx_request",
        json!({
            "method": "GET",
            "path": "/slots/left-sidebar"
        }),
    );
    assert!(left_html.contains("id=\"slot-left-sidebar\""));
    assert!(left_html.contains("id=\"brick-test-left-panel\""));

    let right_html: String = ipc_call(
        &webview,
        "htmx_request",
        json!({
            "method": "GET",
            "path": "/slots/right-sidebar"
        }),
    );
    assert!(right_html.contains("id=\"slot-right-sidebar\""));
    assert!(right_html.contains("id=\"brick-test-right-panel\""));

    let active_json: String = ipc_call(
        &webview,
        "htmx_request",
        json!({
            "method": "GET",
            "path": "/buffers/active"
        }),
    );
    let active_snap: BufferSnapshot = serde_json::from_str(&active_json).unwrap();
    assert_eq!(active_snap.content, "hello tauri htmx alpine");
    assert!(active_snap.is_dirty);

    // Ensure AppState managed inside Tauri recorded lifecycle and buffer events.
    let managed = app.state::<AppState>();
    let events = managed.recent_events();
    assert!(events.iter().any(|e| e.topic == "brick:loaded"));
    assert!(events.iter().any(|e| e.topic == "buffer:changed"));
}

#[test]
fn ui_index_html_uses_htmx_and_alpine_without_node_pipeline() {
    let html = format!(
        "{}\n{}",
        include_str!("../ui/index.html"),
        include_str!("../ui/shell.js")
    );
    assert!(html.contains("htmx"), "index.html must reference HTMX");
    assert!(
        html.contains("alpine") || html.contains("Alpine"),
        "index.html must reference Alpine.js"
    );
    assert!(html.contains("hx-get="));
    assert!(html.contains("hx-target="));
    assert!(html.contains("x-data="));
    assert!(html.contains("slot-left-sidebar-host"));
    assert!(html.contains("slot-right-sidebar-host"));
    assert!(html.contains("slot-bottom-panel-host"));
    assert!(html.contains("slot-status-bar-host"));
    assert!(html.contains("slot-main-editor-host"));
    assert!(html.contains("slot-command-palette-host"));
    assert!(html.contains("slot-modal-host"));
    assert!(html.contains("/slots/main-editor"));
    assert!(html.contains("/slots/command-palette"));
    assert!(html.contains("/slots/modal"));
    assert!(!html.contains("brick-manager-htmx-sync"));
    assert!(html.contains("/buffers"));
    assert!(html.contains("list_bricks") || html.contains("/bricks"));
}

#[test]
fn app_state_discover_bricks_resolves_user_plugins_dir_without_workspace() {
    struct EnvRestore {
        key: &'static str,
        prev: Option<String>,
    }
    impl Drop for EnvRestore {
        fn drop(&mut self) {
            match &self.prev {
                Some(val) => std::env::set_var(self.key, val),
                None => std::env::remove_var(self.key),
            }
        }
    }

    let ws = TempWorkspace::new("env-user-plugins");
    let plugins_dir = ws.path.join("user-plugins");
    let brick_dir = plugins_dir.join("user-hello");
    fs::create_dir_all(brick_dir.join("ui")).unwrap();
    fs::write(
        brick_dir.join("brick.toml"),
        r#"
[brick]
id = "@user/hello-plugin"
name = "User Hello"
version = "0.1.0"
tier = "ui"

[ui]
slot = "MainEditor"
title = "User Hello"

[permissions]
capabilities = ["ui:slot"]
"#,
    )
    .unwrap();
    fs::write(
        brick_dir.join("ui/index.html"),
        r#"<div class="brick-panel">User Plugin</div>"#,
    )
    .unwrap();

    let _guard = EnvRestore {
        key: "BRICK_PLUGINS_DIR",
        prev: std::env::var("BRICK_PLUGINS_DIR").ok(),
    };
    std::env::set_var("BRICK_PLUGINS_DIR", &plugins_dir);

    let state = AppState::with_discovery(None, DiscoveryConfig::default(), None);
    assert!(state.host().loaded_bricks().is_empty());

    let discovered = state.discover_bricks();
    assert!(
        discovered
            .iter()
            .any(|b| b.id.as_deref() == Some("@user/hello-plugin")),
        "expected @user/hello-plugin to be discovered via BRICK_PLUGINS_DIR when workspace_root is None, got {discovered:?}"
    );
}

#[test]
fn tauri_brick_manager_ipc_and_theme_swapping_work_end_to_end() {
    let ws = TempWorkspace::new("brick-manager-ipc");
    write_ui_brick(
        &ws.path,
        "alpha-panel",
        "@test/alpha-panel",
        "LeftSidebar",
        r#"<div class="brick-panel">Alpha Panel</div>"#,
    );
    let dir_a = write_ui_brick(
        &ws.path,
        "theme-a",
        "@test/theme-a",
        "StatusBar",
        r#"<div data-brick-theme="theme-a"><style id="brick-theme-vars">:root { --bg: #111111; --accent: #ff0000; }</style>Theme A</div>"#,
    );
    let dir_b = write_ui_brick(
        &ws.path,
        "theme-b",
        "@test/theme-b",
        "StatusBar",
        r#"<div data-brick-theme="theme-b"><style id="brick-theme-vars">:root { --bg: #222222; --accent: #00ff00; }</style>Theme B</div>"#,
    );
    for (dir, name) in [(dir_a, "Theme A"), (dir_b, "Theme B")] {
        let toml_path = dir.join("brick.toml");
        let mut toml = fs::read_to_string(&toml_path).unwrap();
        toml.push_str(&format!("\n[theme]\nname = \"{name}\"\nvars = {{ bg = \"#111111\" }}\n"));
        fs::write(&toml_path, toml).unwrap();
    }

    let state = AppState::with_workspace(&ws.path);
    let app = configure_builder(tauri::test::mock_builder(), state)
        .build(tauri::generate_context!())
        .expect("failed to build mock tauri app");
    let webview = match app.get_webview_window("main") {
        Some(existing) => existing,
        None => {
            let data_dir = std::env::temp_dir().join(format!(
                "brickide-mock-bm-{}",
                std::process::id()
            ));
            let _ = std::fs::create_dir_all(&data_dir);
            tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
                .data_directory(data_dir)
                .build()
                .expect("failed to build mock webview window")
        }
    };

    // Pure startup: discovered bricks are listed with loaded=false
    let bricks: Vec<BrickSummary> = ipc_call(&webview, "list_bricks", json!({}));
    assert!(bricks.iter().any(|b| b.id == "@test/alpha-panel" && !b.loaded));
    assert!(bricks.iter().any(|b| b.id == "@test/theme-a" && b.is_theme && !b.loaded));
    assert!(bricks.iter().any(|b| b.id == "@test/theme-b" && b.is_theme && !b.loaded));

    // Load alpha-panel via IPC and move it to BottomPanel via set_brick_slot IPC
    let loaded_alpha: BrickSummary =
        ipc_call(&webview, "load_brick", json!({ "brickId": "@test/alpha-panel" }));
    assert!(loaded_alpha.loaded);
    assert_eq!(loaded_alpha.active_slot, Some(UiSlot::LeftSidebar));

    let moved_alpha: BrickSummary = ipc_call(
        &webview,
        "set_brick_slot",
        json!({ "brickId": "@test/alpha-panel", "slot": "BottomPanel" }),
    );
    assert_eq!(moved_alpha.active_slot, Some(UiSlot::BottomPanel));
    assert_eq!(moved_alpha.slot_override, Some(UiSlot::BottomPanel));

    let bottom_html: String = ipc_call(
        &webview,
        "htmx_request",
        json!({ "method": "GET", "path": "/slots/bottom-panel" }),
    );
    assert!(bottom_html.contains("Alpha Panel"));

    // Reset back to default slot (slot: null)
    let reset_alpha: BrickSummary = ipc_call(
        &webview,
        "set_brick_slot",
        json!({ "brickId": "@test/alpha-panel", "slot": null }),
    );
    assert_eq!(reset_alpha.active_slot, Some(UiSlot::LeftSidebar));
    assert_eq!(reset_alpha.slot_override, None);

    // Theme swapping: loading theme-b automatically unloads theme-a (single active theme)
    let _: BrickSummary = ipc_call(&webview, "load_brick", json!({ "brickId": "@test/theme-a" }));
    let status_a: String = ipc_call(
        &webview,
        "htmx_request",
        json!({ "method": "GET", "path": "/slots/status-bar" }),
    );
    assert!(status_a.contains("--bg: #111111"));

    let _: BrickSummary = ipc_call(&webview, "load_brick", json!({ "brickId": "@test/theme-b" }));
    let status_b: String = ipc_call(
        &webview,
        "htmx_request",
        json!({ "method": "GET", "path": "/slots/status-bar" }),
    );
    assert!(!status_b.contains("--bg: #111111"));
    assert!(status_b.contains("--bg: #222222"));

    let bricks_after_swap: Vec<BrickSummary> = ipc_call(&webview, "list_bricks", json!({}));
    assert!(!bricks_after_swap.iter().find(|b| b.id == "@test/theme-a").unwrap().loaded);
    assert!(bricks_after_swap.iter().find(|b| b.id == "@test/theme-b").unwrap().loaded);

    // Unloading theme-b removes #brick-theme-vars so :root reverts cleanly
    let _: serde_json::Value =
        ipc_call(&webview, "unload_brick", json!({ "brickId": "@test/theme-b" }));
    let status_reverted: String = ipc_call(
        &webview,
        "htmx_request",
        json!({ "method": "GET", "path": "/slots/status-bar" }),
    );
    assert!(!status_reverted.contains("brick-theme-vars"));

    // Unload alpha-panel and verify HTMX /bricks route works
    let _: serde_json::Value =
        ipc_call(&webview, "unload_brick", json!({ "brickId": "@test/alpha-panel" }));
    let bricks_html: String = ipc_call(
        &webview,
        "htmx_request",
        json!({ "method": "GET", "path": "/bricks" }),
    );
    assert!(bricks_html.contains("brick-manager-list"));
}

#[test]
fn tauri_repo_bricks_and_theme_nord_load_move_and_execute_via_ipc() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf();

    let state = AppState::with_workspace(&repo_root);
    assert!(state.host().loaded_bricks().is_empty());

    let app = configure_builder(tauri::test::mock_builder(), state)
        .build(tauri::generate_context!())
        .expect("failed to build mock tauri app");
    let webview = match app.get_webview_window("main") {
        Some(existing) => existing,
        None => {
            let data_dir = std::env::temp_dir().join(format!(
                "brickide-mock-repo-{}",
                std::process::id()
            ));
            let _ = std::fs::create_dir_all(&data_dir);
            tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
                .data_directory(data_dir)
                .build()
                .expect("failed to build mock webview window")
        }
    };

    let bricks: Vec<BrickSummary> = ipc_call(&webview, "list_bricks", json!({}));
    assert!(bricks.iter().any(|b| b.id == "@official/theme-nord" && b.is_theme && !b.loaded));
    assert!(bricks.iter().any(|b| b.id == "@official/file-explorer" && !b.loaded));
    assert!(bricks.iter().any(|b| b.id == "@official/git-status-sidecar" && !b.loaded));

    // Load @official/theme-nord via IPC and verify :root overrides in StatusBar
    let nord: BrickSummary = ipc_call(
        &webview,
        "load_brick",
        json!({ "brickId": "@official/theme-nord" }),
    );
    assert!(nord.loaded);
    assert!(nord.is_theme);
    let status_html: String = ipc_call(
        &webview,
        "htmx_request",
        json!({ "method": "GET", "path": "/slots/status-bar" }),
    );
    assert!(status_html.contains("brick-theme-vars"));
    assert!(status_html.contains("--bg: #2e3440"));
    assert!(status_html.contains("Theme: Nord"));

    // Load Tier 2 @official/file-explorer, move to RightSidebar, and open Cargo.toml via htmx_request params
    let _: BrickSummary = ipc_call(
        &webview,
        "load_brick",
        json!({ "brickId": "@official/file-explorer" }),
    );
    let moved_fe: BrickSummary = ipc_call(
        &webview,
        "set_brick_slot",
        json!({ "brickId": "@official/file-explorer", "slot": "RightSidebar" }),
    );
    assert_eq!(moved_fe.active_slot, Some(UiSlot::RightSidebar));

    let right_html: String = ipc_call(
        &webview,
        "htmx_request",
        json!({ "method": "GET", "path": "/slots/right-sidebar" }),
    );
    assert!(right_html.contains("brick-official-file-explorer"));

    let _: String = ipc_call(
        &webview,
        "htmx_request",
        json!({
            "method": "POST",
            "path": "/commands/file_explorer.open",
            "params": { "path": "Cargo.toml" }
        }),
    );
    let active_after_open: BufferSnapshot = ipc_call(&webview, "get_active_buffer", json!({}));
    assert!(active_after_open.content.contains("[workspace]"));
    let events_after_open: Vec<brick_sdk::BrickEvent> =
        ipc_call(&webview, "get_recent_events", json!({}));
    assert!(
        events_after_open
            .iter()
            .any(|e| e.topic == "buffer:active_changed"),
        "explorer-triggered core.open_file must publish buffer:active_changed for the webview refresh path"
    );

    // Load Tier 3 @official/git-status-sidecar, move to BottomPanel, then unload cleanly
    let _: BrickSummary = ipc_call(
        &webview,
        "load_brick",
        json!({ "brickId": "@official/git-status-sidecar" }),
    );
    let _: BrickSummary = ipc_call(
        &webview,
        "set_brick_slot",
        json!({ "brickId": "@official/git-status-sidecar", "slot": "BottomPanel" }),
    );
    let bottom_html: String = ipc_call(
        &webview,
        "htmx_request",
        json!({ "method": "GET", "path": "/slots/bottom-panel" }),
    );
    assert!(bottom_html.contains("brick-official-git-status-sidecar"));

    let _: serde_json::Value = ipc_call(
        &webview,
        "unload_brick",
        json!({ "brickId": "@official/git-status-sidecar" }),
    );
    let _: serde_json::Value = ipc_call(
        &webview,
        "unload_brick",
        json!({ "brickId": "@official/file-explorer" }),
    );
    let _: serde_json::Value = ipc_call(
        &webview,
        "unload_brick",
        json!({ "brickId": "@official/theme-nord" }),
    );

    let status_after_unload: String = ipc_call(
        &webview,
        "htmx_request",
        json!({ "method": "GET", "path": "/slots/status-bar" }),
    );
    assert!(!status_after_unload.contains("brick-theme-vars"));
}

// --- Spec 003: /files/* HTMX routes, File menu markup, editor refresh events ---

#[test]
fn htmx_files_routes_open_and_save_workspace_files() {
    let ws = TempWorkspace::new("files-routes");
    std::fs::write(ws.path.join("hello.txt"), "file body").unwrap();
    std::fs::create_dir_all(ws.path.join("nested")).unwrap();
    std::fs::write(ws.path.join("nested/deep.md"), "nested body").unwrap();

    let state = AppState::with_workspace(&ws.path);

    let open_html = state.handle_htmx_request("GET", "/files/open").unwrap();
    assert!(
        open_html.contains("hello.txt"),
        "open fragment must list workspace files: {open_html}"
    );
    assert!(
        open_html.contains("nested/deep.md"),
        "open fragment must list nested files: {open_html}"
    );
    assert!(
        open_html.contains("hx-post=\"/files/open\""),
        "open fragment entries must post to /files/open: {open_html}"
    );
    assert!(
        open_html.contains("hx-target=\"#slot-modal-host\""),
        "open fragment entries must target the modal host: {open_html}"
    );
    assert!(
        open_html.contains("hx-get=\"/files/close\""),
        "open fragment must offer a modal close control: {open_html}"
    );

    let opened = state
        .handle_htmx_request_with_params(
            "POST",
            "/files/open",
            Some(json!({ "path": "hello.txt" })),
        )
        .unwrap();
    assert_eq!(opened, "", "successful open must clear the modal host");
    let active = state.active_buffer().unwrap().unwrap();
    assert_eq!(active.content, "file body");
    assert!(state
        .recent_events()
        .iter()
        .any(|e| e.topic == "buffer:active_changed"));

    let missing = state
        .handle_htmx_request_with_params(
            "POST",
            "/files/open",
            Some(json!({ "path": "missing.txt" })),
        )
        .unwrap();
    assert!(
        missing.contains("missing.txt"),
        "failed open must render an error fragment naming the path: {missing}"
    );

    let save_form = state.handle_htmx_request("GET", "/files/save").unwrap();
    assert!(
        save_form.contains("hx-post=\"/files/save\""),
        "save fragment must post to /files/save: {save_form}"
    );
    assert!(
        save_form.contains("value=\"hello.txt\""),
        "save fragment must pre-fill the active buffer's workspace-relative path: {save_form}"
    );

    let saved = state
        .handle_htmx_request_with_params(
            "POST",
            "/files/save",
            Some(json!({ "path": "written.md" })),
        )
        .unwrap();
    assert_eq!(saved, "", "successful save must clear the modal host");
    // The active buffer at save time is the opened hello.txt buffer, so its content is written.
    assert_eq!(
        std::fs::read_to_string(ws.path.join("written.md")).unwrap(),
        "file body"
    );

    let closed = state.handle_htmx_request("GET", "/files/close").unwrap();
    assert_eq!(closed, "", "close route must clear the modal host");

    let no_workspace = AppState::new();
    let notice = no_workspace.handle_htmx_request("GET", "/files/open").unwrap();
    assert!(
        notice.contains("No workspace"),
        "open fragment without workspace must degrade to a notice: {notice}"
    );

    let unknown = state
        .handle_htmx_request("POST", "/files/delete")
        .unwrap_err();
    assert!(unknown.contains("unknown"));
}

#[test]
fn ui_index_html_exposes_file_menu_and_editor_refresh_events() {
    let html = format!(
        "{}\n{}",
        include_str!("../ui/index.html"),
        include_str!("../ui/shell.js")
    );
    assert!(html.contains("menubar"), "index.html must render a menu bar");
    assert!(html.contains("New Buffer"));
    assert!(html.contains("Open File"));
    assert!(html.contains("Save As"));
    assert!(html.contains("menu-file"), "index.html must declare a File menu");
    assert!(html.contains("menu-edit"), "index.html must declare an Edit menu");
    assert!(html.contains("menu-view"), "index.html must declare a View menu");
    assert!(
        html.contains("/files/open"),
        "index.html must wire the Open File flow to /files/open"
    );
    assert!(
        html.contains("/files/save"),
        "index.html must wire the Save As flow to /files/save"
    );
    assert!(
        html.contains("/files/"),
        "HTMX bridge allowlist must include /files/ paths"
    );
    assert!(
        html.contains("buffer:active_changed"),
        "editor refresh must listen for buffer:active_changed"
    );
    assert!(
        html.contains("refreshEditor"),
        "editor refresh handler must exist"
    );
    assert!(
        !html.contains("buffer:changed"),
        "editor must not refresh on buffer:changed to avoid clobbering typing"
    );
}

#[test]
fn htmx_buffers_routes_list_activate_close_revert_and_last_buffer_fallback() {
    let ws = TempWorkspace::new("buffers-routes");
    std::fs::write(ws.path.join("alpha.txt"), "alpha-disk").unwrap();
    std::fs::write(ws.path.join("beta<1>.txt"), "beta-disk").unwrap();

    let state = AppState::with_workspace(&ws.path);
    // Open alpha.txt and beta<1>.txt
    state
        .handle_htmx_request_with_params("POST", "/files/open", Some(json!({ "path": "alpha.txt" })))
        .unwrap();
    state
        .handle_htmx_request_with_params("POST", "/files/open", Some(json!({ "path": "beta<1>.txt" })))
        .unwrap();

    let buffers = state.list_buffers();
    assert_eq!(buffers.len(), 3); // initial untitled + alpha.txt + beta<1>.txt
    let alpha_id = buffers
        .iter()
        .find(|b| b.path.as_deref().map(|p| p.ends_with("alpha.txt")).unwrap_or(false))
        .unwrap()
        .id
        .as_u64();
    let beta_id = buffers
        .iter()
        .find(|b| b.path.as_deref().map(|p| p.ends_with("beta<1>.txt")).unwrap_or(false))
        .unwrap()
        .id
        .as_u64();

    // Edit alpha.txt so it becomes dirty
    state
        .apply_buffer_edit(
            brick_sdk::BufferId::new(alpha_id),
            brick_sdk::TextEdit::Insert {
                offset: 10,
                text: "-dirty".into(),
            },
        )
        .unwrap();

    // GET /buffers returns tab-strip fragment with escaped title, dirty dot, active highlight, and close buttons
    let strip = state.handle_htmx_request("GET", "/buffers").unwrap();
    assert!(strip.contains("alpha.txt"), "strip missing alpha.txt: {strip}");
    assert!(
        strip.contains("beta&lt;1&gt;.txt"),
        "strip must HTML-escape tab titles: {strip}"
    );
    assert!(strip.contains("hx-post=\"/buffers/activate\""), "strip missing activate: {strip}");
    assert!(strip.contains("hx-post=\"/buffers/close\""), "strip missing close: {strip}");
    assert!(strip.contains("dirty"), "strip missing dirty indicator: {strip}");
    assert!(strip.contains("active"), "strip missing active highlight: {strip}");

    // POST /buffers/activate switches active buffer
    let activated_strip = state
        .handle_htmx_request_with_params(
            "POST",
            "/buffers/activate",
            Some(json!({ "buffer_id": alpha_id })),
        )
        .unwrap();
    assert_eq!(
        state.active_buffer().unwrap().unwrap().id.as_u64(),
        alpha_id
    );
    assert!(activated_strip.contains("alpha.txt"));

    // POST /buffers/revert restores disk content and clears dirty
    let reverted_strip = state
        .handle_htmx_request_with_params(
            "POST",
            "/buffers/revert",
            Some(json!({ "buffer_id": alpha_id })),
        )
        .unwrap();
    assert_eq!(
        state.active_buffer().unwrap().unwrap().content,
        "alpha-disk"
    );
    assert!(!state.active_buffer().unwrap().unwrap().is_dirty);
    assert!(reverted_strip.contains("alpha.txt"));

    // Unknown buffer_id returns NotFound error fragment
    let unknown_err = state
        .handle_htmx_request_with_params(
            "POST",
            "/buffers/activate",
            Some(json!({ "buffer_id": 99999 })),
        )
        .unwrap_err();
    assert!(
        unknown_err.to_lowercase().contains("not found"),
        "expected NotFound error, got: {unknown_err}"
    );

    // Close all buffers; closing the last buffer must create a fresh untitled buffer
    for b in state.list_buffers() {
        state
            .handle_htmx_request_with_params(
                "POST",
                "/buffers/close",
                Some(json!({ "buffer_id": b.id.as_u64() })),
            )
            .unwrap();
    }
    let remaining = state.list_buffers();
    assert_eq!(
        remaining.len(),
        1,
        "closing the last buffer must create a fresh untitled buffer"
    );
    assert!(remaining[0].path.is_none());
    let _ = beta_id;
}

#[test]
fn ui_index_html_exposes_tab_strip_and_close_revert_menu_entries() {
    let html = include_str!("../ui/index.html");
    assert!(
        html.contains("/buffers"),
        "index.html must load /buffers tab strip"
    );
    assert!(
        html.contains("Close Buffer"),
        "File menu must include Close Buffer"
    );
    assert!(
        html.contains("Revert Buffer"),
        "File menu must include Revert Buffer"
    );
    let shell_js = include_str!("../ui/shell.js");
    assert!(
        html.contains("closeActiveBuffer") && shell_js.contains("core.close_buffer"),
        "Close Buffer must dispatch core.close_buffer"
    );
    assert!(
        html.contains("revertActiveBuffer") && shell_js.contains("core.revert_buffer"),
        "Revert Buffer must dispatch core.revert_buffer"
    );
    for topic in [
        "buffer:opened",
        "buffer:active_changed",
        "buffer:closed",
        "buffer:saved",
        "workspace:file_saved",
    ] {
        assert!(
            html.contains(topic),
            "index.html must refresh tab strip on {topic}"
        );
    }
}

#[test]
fn htmx_palette_routes_list_commands_and_files_close_and_handle_errors() {
    let ws = TempWorkspace::new("palette");
    std::fs::write(ws.path.join("hello.rs"), "fn main() {}\n").unwrap();

    let state = AppState::with_workspace(&ws.path);

    let html = state
        .handle_htmx_request("GET", "/palette")
        .expect("GET /palette should succeed");
    assert!(
        html.contains("core.save_file") && html.contains("core.open_file"),
        "palette must list core commands"
    );
    assert!(
        html.contains("hx-post=\"/commands/core.save_file\""),
        "palette entries must use hx-post=/commands/<command>"
    );
    assert!(
        html.contains("hx-target=\"#slot-command-palette-host\""),
        "palette entries must target #slot-command-palette-host"
    );
    assert!(
        html.contains("hello.rs"),
        "palette must include workspace files for quick open"
    );

    let closed = state
        .handle_htmx_request("POST", "/palette/close")
        .expect("POST /palette/close should succeed");
    assert!(closed.is_empty(), "POST /palette/close must return empty");

    let ok_exec = state
        .handle_htmx_request_with_params(
            "POST",
            "/commands/core.list_buffers",
            Some(json!({ "_source": "palette" })),
        )
        .expect("palette command dispatch should succeed");
    assert!(
        ok_exec.is_empty(),
        "successful palette command dispatch must clear palette"
    );

    let err_exec = state
        .handle_htmx_request_with_params(
            "POST",
            "/commands/nonexistent.cmd",
            Some(json!({ "_source": "palette" })),
        )
        .expect("palette command failure should render error fragment");
    assert!(
        err_exec.contains("nonexistent.cmd"),
        "palette error fragment must name the failed command"
    );
}

#[test]
fn ui_index_html_exposes_command_palette_and_core_keybindings() {
    let html = format!(
        "{}\n{}",
        include_str!("../ui/index.html"),
        include_str!("../ui/shell.js")
    );
    for needle in [
        "slot-command-palette-host",
        "/palette",
        "/palette/close",
        "Escape",
        "core.save_file",
        "core.close_buffer",
        "/files/open",
        "toggleLeftSidebar",
        "toggleBottomPanel",
    ] {
        assert!(
            html.contains(needle),
            "ui/index.html must contain '{needle}' for spec 005"
        );
    }
}

#[test]
fn ui_csp_and_externalized_assets_have_no_inline_scripts_or_unsafe_eval() {
    let html = include_str!("../ui/index.html");
    assert!(
        html.contains("./shell.js") && html.contains("./shell.css"),
        "index.html must reference ./shell.js and ./shell.css"
    );
    assert!(
        !html.contains("<style>") && !html.contains("<script>"),
        "index.html must not contain inline <style> or <script> blocks"
    );

    let conf: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).expect("valid tauri.conf.json");
    let csp = conf["app"]["security"]["csp"]
        .as_str()
        .expect("csp string in tauri.conf.json");
    assert!(
        !csp.contains("unsafe-eval"),
        "CSP must not contain unsafe-eval: {csp}"
    );
    let script_src = csp
        .split(';')
        .find(|part| part.trim_start().starts_with("script-src"))
        .expect("script-src directive in CSP");
    assert!(
        !script_src.contains("unsafe-inline"),
        "script-src must not contain unsafe-inline: {script_src}"
    );
}

#[test]
fn editor_codemirror_island_mounts_into_main_editor_and_restores_fallback() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("repo root");
    let state = AppState::with_workspace(repo_root);

    // 1. Discovered in catalog, not loaded by default
    let bricks = state.list_bricks();
    let cm = bricks
        .iter()
        .find(|b| b.id == "@official/editor-codemirror")
        .expect("@official/editor-codemirror must be discovered");
    assert!(!cm.loaded);
    assert_eq!(cm.default_slot, Some(UiSlot::MainEditor));

    // 2. Active buffer has content before loading
    let initial_buf = state
        .active_buffer()
        .expect("active buffer")
        .expect("initial buffer");
    let buf_id = initial_buf.id;
    let updated = state
        .apply_buffer_edit(
            buf_id,
            brick_sdk::TextEdit::Replace {
                start: 0,
                end: initial_buf.content.len(),
                text: "fn main() {\n    println!(\"hello\");\n}\n".to_string(),
            },
        )
        .expect("apply edit");
    assert_eq!(updated.content, "fn main() {\n    println!(\"hello\");\n}\n");

    // 3. Load the island brick -> /slots/main-editor renders island container + bundle script (unsanitized)
    let loaded = state
        .load_brick("@official/editor-codemirror")
        .expect("load @official/editor-codemirror");
    assert!(loaded.loaded);
    assert_eq!(loaded.active_slot, Some(UiSlot::MainEditor));

    let slot_html = state
        .handle_htmx_request("GET", "/slots/main-editor")
        .expect("render main-editor slot");
    assert!(
        slot_html.contains("brick-official-editor-codemirror"),
        "slot should contain island container: {slot_html}"
    );
    assert!(
        slot_html.contains("codemirror-bundle.js") && slot_html.contains("<script"),
        "island slot should preserve script tag for codemirror-bundle.js: {slot_html}"
    );

    // 4. Unload the island brick -> /slots/main-editor is empty and buffer content is preserved
    state
        .unload_brick("@official/editor-codemirror")
        .expect("unload @official/editor-codemirror");
    let empty_slot = state
        .handle_htmx_request("GET", "/slots/main-editor")
        .expect("render empty main-editor slot");
    assert!(
        !empty_slot.contains("brick-official-editor-codemirror")
            && empty_slot.contains("slot-main-editor"),
        "main-editor slot must revert to empty placeholder after unload: {empty_slot}"
    );
    let after_buf = state
        .active_buffer()
        .expect("active buffer after unload")
        .expect("buffer present");
    assert_eq!(after_buf.id, buf_id);
    assert_eq!(after_buf.content, "fn main() {\n    println!(\"hello\");\n}\n");

    // 5. Shell index.html hides fallback textarea when MainEditor slot is occupied
    let index_html = include_str!("../ui/index.html");
    let shell_js = include_str!("../ui/shell.js");
    assert!(
        index_html.contains("showFallbackEditor") && shell_js.contains("mainEditorOccupied"),
        "index.html must toggle fallback textarea visibility via showFallbackEditor/mainEditorOccupied"
    );
}

#[test]
fn htmx_workspace_open_modal_post_and_status_bar_path() {
    let ws1 = TempWorkspace::new("ws-open-1");
    let ws2 = TempWorkspace::new("ws-open-2");
    let canon2 = std::fs::canonicalize(&ws2.path)
        .unwrap()
        .to_string_lossy()
        .into_owned();

    let state = AppState::with_workspace(&ws1.path);

    // 1. File menu in index.html exposes "Open Folder…"
    let index_html = include_str!("../ui/index.html");
    let shell_js = include_str!("../ui/shell.js");
    assert!(
        index_html.contains("openWorkspaceModal()")
            && shell_js.contains("openModal(\"/workspace/open\")")
            && index_html.contains("Open Folder"),
        "index.html File menu must expose Open Folder…"
    );

    // 2. GET /workspace/open returns modal form posting to /workspace/open
    let modal = state
        .handle_htmx_request("GET", "/workspace/open")
        .expect("GET /workspace/open");
    assert!(
        modal.contains("hx-post=\"/workspace/open\""),
        "modal must post to /workspace/open: {modal}"
    );

    // 3. POST /workspace/open with invalid path renders error fragment
    let err_html = state
        .handle_htmx_request_with_params(
            "POST",
            "/workspace/open",
            Some(serde_json::json!({"path": "/nonexistent/brickide/ws/999"})),
        )
        .expect("POST /workspace/open invalid");
    assert!(
        err_html.contains(r#"data-modal="error""#),
        "invalid workspace path must render error fragment: {err_html}"
    );

    // 4. POST /workspace/open with valid path switches workspace and clears modal
    let ok_html = state
        .handle_htmx_request_with_params(
            "POST",
            "/workspace/open",
            Some(serde_json::json!({"path": ws2.path.display().to_string()})),
        )
        .expect("POST /workspace/open valid");
    assert!(
        ok_html.trim().is_empty(),
        "successful workspace open must clear modal: {ok_html}"
    );

    // 5. Status bar displays active workspace path
    let status_bar = state
        .handle_htmx_request("GET", "/slots/status-bar")
        .expect("GET /slots/status-bar");
    assert!(
        status_bar.contains(&canon2),
        "status-bar must display active workspace path '{canon2}': {status_bar}"
    );
}

#[test]
fn search_brick_loads_into_modal_and_renders_matches_replace_and_close() {
    let ws = TempWorkspace::new("search-brick");
    std::fs::write(ws.path.join("hello.rs"), "fn needle_fn() {}\n").unwrap();
    let state = AppState::with_workspace(&ws.path);

    let search_brick_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bricks/search");
    let loaded = state
        .load_brick_from_path(&search_brick_dir)
        .expect("@official/search brick must load");
    assert_eq!(loaded, "@official/search");

    let modal_html = state
        .handle_htmx_request("GET", "/slots/Modal")
        .expect("GET /slots/Modal must succeed");
    assert!(modal_html.contains("/commands/search.open"));
    assert!(modal_html.contains("/commands/search.replace_all"));
    assert!(modal_html.contains("/files/close"));

    // Dispatch search.open with a query and verify rendered matches in Modal slot
    state
        .handle_htmx_request_with_params(
            "POST",
            "/commands/search.open",
            Some(json!({ "query": "needle_fn" })),
        )
        .expect("search.open must succeed");
    let results_html = state
        .handle_htmx_request("GET", "/slots/Modal")
        .expect("GET /slots/Modal after search.open must succeed");
    assert!(results_html.contains("hello.rs"));
    assert!(results_html.contains("/commands/core.reveal_buffer"));
}

#[test]
fn palette_lists_search_workspace_only_when_search_brick_is_loaded() {
    let ws = TempWorkspace::new("palette-search");
    let state = AppState::with_workspace(&ws.path);

    // Without search brick loaded, Search Workspace is absent
    let palette_before = state
        .handle_htmx_request("GET", "/palette")
        .expect("GET /palette must succeed");
    assert!(!palette_before.contains("Search Workspace"));

    // Load search brick -> Search Workspace appears
    let search_brick_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("bricks/search");
    state.load_brick_from_path(&search_brick_dir).unwrap();

    let palette_after = state
        .handle_htmx_request("GET", "/palette")
        .expect("GET /palette must succeed");
    assert!(palette_after.contains("Search Workspace"));
}

#[test]
fn editor_codemirror_island_references_search_keymap_and_replace_all() {
    let island_js = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("bricks/editor-codemirror/ui/island.js"),
    )
    .expect("bricks/editor-codemirror/island.js must exist");
    assert!(island_js.contains("core.buffer_replace_all"));
}

#[test]
fn dirty_close_guard_prompts_confirm_and_force_or_save_closes() {
    let ws = TempWorkspace::new("dirty-close");
    let state = AppState::with_workspace(&ws.path);

    let active_id = state.active_buffer().unwrap().unwrap().id.as_u64();
    state
        .set_buffer_content(brick_sdk::BufferId::new(active_id), "unsaved edits".to_string())
        .unwrap();

    // Closing dirty buffer without force returns confirm modal and keeps buffer open
    let resp = state
        .handle_htmx_request_with_params(
            "POST",
            "/buffers/close",
            Some(json!({ "buffer_id": active_id })),
        )
        .expect("POST /buffers/close on dirty buffer must succeed");
    assert!(resp.contains("Save"), "confirm modal must offer Save: {resp}");
    assert!(resp.contains("Discard"), "confirm modal must offer Discard: {resp}");
    assert!(resp.contains("Cancel"), "confirm modal must offer Cancel: {resp}");
    assert_eq!(state.list_buffers().len(), 1, "dirty buffer must still be open");

    // Closing with force: true discards and closes (creating fallback untitled if last)
    let force_resp = state
        .handle_htmx_request_with_params(
            "POST",
            "/buffers/close",
            Some(json!({ "buffer_id": active_id, "force": true })),
        )
        .expect("POST /buffers/close with force:true must succeed");
    assert!(!force_resp.contains("Discard"), "force close should not re-prompt: {force_resp}");
    let buffers = state.list_buffers();
    assert_ne!(buffers[0].id.0, active_id, "original dirty buffer should be closed");
    assert!(!buffers[0].is_dirty, "fallback buffer should be clean");
}

#[test]
fn session_continuity_restores_open_buffers_and_skips_missing() {
    let ws = TempWorkspace::new("session-restore");
    let file_a = ws.path.join("a.txt");
    std::fs::write(&file_a, "hello a").unwrap();

    let cfg_dir = TempWorkspace::new("session-cfg");
    let cfg_path = cfg_dir.path.join("config.toml");
    let cfg = brick_core::BrickUserConfig {
        workspace_root: Some(ws.path.to_string_lossy().into_owned()),
        open_buffers: vec!["a.txt".to_string(), "missing.txt".to_string()],
        active_buffer_path: Some("a.txt".to_string()),
        ..Default::default()
    };
    cfg.save_to_path(&cfg_path).unwrap();

    let state = AppState::with_discovery(
        Some(ws.path.clone()),
        brick_core::DiscoveryConfig::default(),
        Some(cfg_path),
    );
    let buffers = state.list_buffers();
    assert!(
        buffers.iter().any(|b| b.path.as_ref().is_some_and(|p| p.ends_with("a.txt"))),
        "a.txt should be restored: {buffers:?}"
    );
    assert!(
        !buffers.iter().any(|b| b.path.as_ref().is_some_and(|p| p.ends_with("missing.txt"))),
        "missing.txt should be skipped"
    );
}

#[test]
fn status_bar_and_ui_polish_contracts() {
    let ws = TempWorkspace::new("ui-polish");
    let state = AppState::with_workspace(&ws.path);
    let status = state
        .handle_htmx_request("GET", "/status-bar")
        .expect("GET /status-bar must succeed");
    assert!(status.contains("Ln 1, Col 1"), "status bar must show cursor position: {status}");
    assert!(status.contains("Untitled"), "status bar must show active file name: {status}");

    let index_html = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("ui/index.html"),
    )
    .expect("ui/index.html must exist");
    assert!(index_html.contains("activity-bar"), "ui/index.html must have activity-bar");
    assert!(index_html.contains("Ctrl+P"), "ui/index.html must have Ctrl+P quick open pill");
}
