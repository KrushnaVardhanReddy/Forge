use brick_core::loader::BrickLoader;
use brick_core::wasm::WasmBrickAdapter;
use brick_core::BrickHost;
use brick_sdk::{BrickError, BrickManifest, UiSlot};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "brickide-wasm-{prefix}-{}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("failed to create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn probe_wasm_bytes() -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/wasm-probe/plugin.wasm");
    fs::read(&path).expect("wasm-probe/plugin.wasm must exist")
}

fn write_file(path: &Path, bytes: impl AsRef<[u8]>) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn push_section(out: &mut Vec<u8>, id: u8, payload: &[u8]) {
    out.push(id);
    out.push(payload.len() as u8);
    out.extend_from_slice(payload);
}

fn build_minimal_wasm(initial_pages: u8, on_load_body: &[u8]) -> Vec<u8> {
    let mut out = vec![0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00];

    // Type section: (i32)->i32, ()->i64, (i32, i32)->i64
    let types = [
        3, // count
        0x60, 1, 0x7f, 1, 0x7f, // func 0
        0x60, 0, 1, 0x7e, // func 1
        0x60, 2, 0x7f, 0x7f, 1, 0x7e, // func 2
    ];
    push_section(&mut out, 1, &types);

    // Function section
    push_section(&mut out, 3, &[3, 0, 1, 2]);

    // Memory section
    push_section(&mut out, 5, &[1, 0x00, initial_pages]);

    // Export section
    let mut exports = vec![4];
    for (name, kind, idx) in [
        ("memory", 0x02u8, 0u8),
        ("brick_alloc", 0x00, 0),
        ("brick_on_load", 0x00, 1),
        ("brick_render_slot", 0x00, 2),
    ] {
        exports.push(name.len() as u8);
        exports.extend_from_slice(name.as_bytes());
        exports.push(kind);
        exports.push(idx);
    }
    push_section(&mut out, 7, &exports);

    // Code section
    let mut code = vec![3];
    // func 0: i32.const 0; end
    code.extend_from_slice(&[4, 0, 0x41, 0x00, 0x0b]);
    // func 1: custom body
    code.push((on_load_body.len() + 2) as u8);
    code.push(0); // 0 locals
    code.extend_from_slice(on_load_body);
    code.push(0x0b); // end
    // func 2: i64.const 0; end
    code.extend_from_slice(&[4, 0, 0x42, 0x00, 0x0b]);
    push_section(&mut out, 10, &code);

    out
}

/// Minimal valid WASM binary whose `brick_on_load` loops forever until out-of-fuel trap.
fn infinite_loop_wasm_bytes() -> Vec<u8> {
    // loop void; br 0; end; i64.const 0
    build_minimal_wasm(1, &[0x03, 0x40, 0x0c, 0x00, 0x0b, 0x42, 0x00])
}

/// Minimal valid WASM binary declaring 64 initial pages (4 MiB).
fn large_memory_wasm_bytes() -> Vec<u8> {
    build_minimal_wasm(64, &[0x42, 0x00])
}

#[test]
fn wasm_adapter_lifecycle_events_commands_slot_rendering_and_unload() {
    let dir = TempDir::new("lifecycle");
    let brick_dir = dir.path().join("probe");
    write_file(
        &brick_dir.join("brick.toml"),
        r#"
[brick]
id = "@test/wasm-probe"
name = "WASM Probe"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[ui]
slot = "LeftSidebar"
priority = 10

[wasm]
entry = "plugin.wasm"

[permissions]
capabilities = ["events:subscribe", "events:publish", "commands:register", "ui:slot"]
"#,
    );
    write_file(&brick_dir.join("plugin.wasm"), probe_wasm_bytes());

    let host = BrickHost::new();
    let unloading_events = Arc::new(Mutex::new(Vec::new()));
    let unloading_c = Arc::clone(&unloading_events);
    host.bus()
        .subscribe(
            "test-watcher",
            "probe:unloading",
            Arc::new(move |ev| {
                unloading_c.lock().unwrap().push(ev.clone());
                Ok(())
            }),
        )
        .unwrap();

    let loaded_id = BrickLoader::load_from_dir(&host, &brick_dir).unwrap();
    assert_eq!(loaded_id, "@test/wasm-probe");
    assert_eq!(host.bus().subscription_count(), 2);
    assert_eq!(host.bus().command_count(), 4);

    // Event delivery reaches WASM brick_on_event
    host.bus()
        .publish("core", "probe:hello", json!({ "n": 42 }))
        .unwrap();

    // Command execution reaches WASM brick_on_command
    let echo = host
        .bus()
        .dispatch_command("probe.echo", json!({ "msg": "hi" }))
        .unwrap();
    assert_eq!(echo, json!({ "echo": { "msg": "hi" } }));

    // Slot rendering invokes brick_render_slot and adapts to any slot requested by SlotManager
    let left_html = host.slots().render_slot(UiSlot::LeftSidebar).unwrap();
    assert!(left_html.html().contains("data-slot=\"left-sidebar\""));
    assert!(left_html.html().contains("data-events=\"1\""));

    // Unload calls brick_on_unload and cleans up bus & slot entries
    host.unload_brick("@test/wasm-probe").unwrap();
    assert_eq!(unloading_events.lock().unwrap().len(), 1);
    assert!(host.loaded_bricks().is_empty());
    assert!(host.slots().entries(UiSlot::LeftSidebar).is_empty());
    assert_eq!(host.bus().subscription_count(), 1);
    assert_eq!(host.bus().command_count(), 0);
}

#[test]
fn wasm_adapter_enforces_all_capabilities_at_host_boundary() {
    let ws = TempDir::new("caps-ws");
    write_file(&ws.path().join("mode.txt"), b"normal");

    let denied_dir = ws.path().join("bricks/probe-denied");
    write_file(
        &denied_dir.join("brick.toml"),
        r#"
[brick]
id = "@test/wasm-probe"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[permissions]
capabilities = ["commands:register"]
"#,
    );
    write_file(&denied_dir.join("plugin.wasm"), probe_wasm_bytes());

    let host_denied = BrickHost::with_workspace(ws.path());
    host_denied
        .bus()
        .register_command("peer", "peer.ping", Arc::new(|_, v| Ok(v)))
        .unwrap();
    host_denied.buffers().create_untitled("hello").unwrap();
    BrickLoader::load_from_dir(&host_denied, &denied_dir).unwrap();

    let denied_caps = host_denied
        .bus()
        .dispatch_command("probe.check_caps", json!({}))
        .unwrap();
    assert_eq!(denied_caps["subscribe"], json!(false));
    assert_eq!(denied_caps["emit_event"], json!(false));
    assert_eq!(denied_caps["dispatch_command"], json!(false));
    assert_eq!(denied_caps["read_active_buffer"], json!(false));
    assert_eq!(denied_caps["read_buffer"], json!(false));
    assert_eq!(denied_caps["apply_buffer_edit"], json!(false));
    assert_eq!(denied_caps["fs_list_dir"], json!(false));
    assert_eq!(denied_caps["fs_read_file"], json!(false));
    assert_eq!(denied_caps["request_slot_refresh"], json!(false));
    assert_eq!(denied_caps["register_command"], json!(true));

    // Now grant all capabilities and verify every host import succeeds
    let allowed_dir = ws.path().join("bricks/probe-allowed");
    write_file(
        &allowed_dir.join("brick.toml"),
        r#"
[brick]
id = "@test/wasm-probe"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[permissions]
capabilities = [
  "events:subscribe",
  "events:publish",
  "commands:register",
  "commands:execute",
  "buffer:read",
  "buffer:write",
  "fs:read",
  "ui:slot",
]
"#,
    );
    write_file(&allowed_dir.join("plugin.wasm"), probe_wasm_bytes());

    let host_allowed = BrickHost::with_workspace(ws.path());
    host_allowed
        .bus()
        .register_command("peer", "peer.ping", Arc::new(|_, v| Ok(v)))
        .unwrap();
    host_allowed.buffers().create_untitled("hello").unwrap();
    BrickLoader::load_from_dir(&host_allowed, &allowed_dir).unwrap();

    let allowed_caps = host_allowed
        .bus()
        .dispatch_command("probe.check_caps", json!({}))
        .unwrap();
    assert_eq!(
        allowed_caps,
        json!({
            "subscribe": true,
            "emit_event": true,
            "register_command": true,
            "dispatch_command": true,
            "read_active_buffer": true,
            "read_buffer": true,
            "apply_buffer_edit": true,
            "fs_list_dir": true,
            "fs_read_file": true,
            "request_slot_refresh": true,
        })
    );
    assert_eq!(
        host_allowed
            .buffers()
            .active_buffer()
            .unwrap()
            .unwrap()
            .content,
        "//hello"
    );
}

#[test]
fn wasm_adapter_enforces_fuel_limit_memory_limit_and_isolates_traps() {
    let dir = TempDir::new("limits");

    // 1. Infinite loop hits fuel_limit cleanly without hanging host
    let loop_dir = dir.path().join("loop-brick");
    write_file(
        &loop_dir.join("brick.toml"),
        r#"
[brick]
id = "@test/infinite-loop"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[wasm]
entry = "plugin.wasm"
fuel_limit = 500

[permissions]
capabilities = []
"#,
    );
    write_file(&loop_dir.join("plugin.wasm"), infinite_loop_wasm_bytes());

    let host = BrickHost::new();
    let errors = Arc::new(Mutex::new(Vec::new()));
    let errors_c = Arc::clone(&errors);
    host.bus()
        .subscribe(
            "err-watch",
            "brick:error",
            Arc::new(move |ev| {
                errors_c.lock().unwrap().push(ev.clone());
                Ok(())
            }),
        )
        .unwrap();

    let loop_err = BrickLoader::load_from_dir(&host, &loop_dir).unwrap_err();
    assert!(matches!(loop_err, BrickError::Internal(_)));
    assert!(host.loaded_bricks().is_empty());

    // 2. Memory limit rejects WASM declaring more linear memory than memory_limit_bytes
    let mem_dir = dir.path().join("oom-brick");
    write_file(
        &mem_dir.join("brick.toml"),
        r#"
[brick]
id = "@test/oom"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[wasm]
entry = "plugin.wasm"
memory_limit_bytes = 65536

[permissions]
capabilities = []
"#,
    );
    write_file(&mem_dir.join("plugin.wasm"), large_memory_wasm_bytes());

    let manifest =
        BrickManifest::from_toml(&fs::read_to_string(mem_dir.join("brick.toml")).unwrap()).unwrap();
    let oom_err = WasmBrickAdapter::new(manifest, &mem_dir)
        .err()
        .expect("memory limit must reject 64-page module");
    assert!(matches!(oom_err, BrickError::Internal(_)));

    // 3. Runtime panic/unreachable trap in command and event isolates cleanly and emits brick:error
    let trap_dir = dir.path().join("trap-brick");
    write_file(
        &trap_dir.join("brick.toml"),
        r#"
[brick]
id = "@test/wasm-probe"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[permissions]
capabilities = ["events:subscribe", "commands:register"]
"#,
    );
    write_file(&trap_dir.join("plugin.wasm"), probe_wasm_bytes());
    BrickLoader::load_from_dir(&host, &trap_dir).unwrap();

    let cmd_trap = host
        .bus()
        .dispatch_command("probe.trap", json!({}))
        .unwrap_err();
    assert!(matches!(cmd_trap, BrickError::Internal(_)));

    host.bus()
        .publish("core", "probe:trap_event", json!({}))
        .unwrap();

    // Verify brick:error was emitted for traps and host still responds
    assert!(errors.lock().unwrap().len() >= 2);
    let echo = host
        .bus()
        .dispatch_command("probe.echo", json!({ "alive": true }))
        .unwrap();
    assert_eq!(echo, json!({ "echo": { "alive": true } }));
}

#[test]
fn wasm_adapter_handles_reentrant_events_without_mutex_deadlock() {
    let ws = TempDir::new("reentrant-ws");
    write_file(&ws.path().join("mode.txt"), b"reentrant");

    let brick_dir = ws.path().join("bricks/probe");
    write_file(
        &brick_dir.join("brick.toml"),
        r#"
[brick]
id = "@test/wasm-probe"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[permissions]
capabilities = ["fs:read", "events:subscribe", "events:publish", "commands:register"]
"#,
    );
    write_file(&brick_dir.join("plugin.wasm"), probe_wasm_bytes());

    let host = BrickHost::with_workspace(ws.path());
    BrickLoader::load_from_dir(&host, &brick_dir).unwrap();

    let status = host
        .bus()
        .dispatch_command("probe.status", json!({}))
        .unwrap();
    let events = status["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert!(events[0].as_str().unwrap().contains("probe:self"));

    // Also trigger re-entrant self-emit from inside on_command
    let _ = host
        .bus()
        .dispatch_command("probe.emit_self", json!({}))
        .unwrap();
    let status2 = host
        .bus()
        .dispatch_command("probe.status", json!({}))
        .unwrap();
    assert_eq!(status2["events"].as_array().unwrap().len(), 2);
}

#[test]
fn repo_tier2_example_bricks_load_and_execute_via_brick_loader() {
    let root = repo_root();
    let ws = TempDir::new("tier2-examples");
    write_file(
        &ws.path().join("src/main.rs"),
        "fn main() {\n    // TODO: wire real main\n}\n",
    );
    write_file(
        &ws.path().join("README.md"),
        "# Sample\nFIXME: update docs\n",
    );
    fs::create_dir_all(ws.path().join("docs")).unwrap();

    let host = BrickHost::with_workspace(ws.path());
    host.buffers()
        .create_untitled("// TODO: active buffer marker\n")
        .unwrap();

    let selected_events = Arc::new(Mutex::new(Vec::new()));
    let selected_c = Arc::clone(&selected_events);
    host.bus()
        .subscribe(
            "selected-watch",
            "file_explorer:file_selected",
            Arc::new(move |ev| {
                selected_c.lock().unwrap().push(ev.clone());
                Ok(())
            }),
        )
        .unwrap();

    let explorer_id =
        BrickLoader::load_from_dir(&host, &root.join("bricks/file-explorer")).unwrap();
    let todo_id = BrickLoader::load_from_dir(&host, &root.join("bricks/todo-finder")).unwrap();

    assert_eq!(explorer_id, "@official/file-explorer");
    assert_eq!(todo_id, "@official/todo-finder");

    let left_html = host.slots().render_slot(UiSlot::LeftSidebar).unwrap();
    assert!(left_html.html().contains("brick-official-file-explorer"));
    assert!(left_html.html().contains("[dir] docs"));
    assert!(left_html.html().contains("README.md"));

    // Clicking a file opens it in BufferManager via core.open_file and emits file_explorer:file_selected
    let open_res = host
        .bus()
        .dispatch_command("file_explorer.open", json!({ "path": "src/main.rs" }))
        .unwrap();
    assert!(open_res["buffer_id"].as_u64().is_some());
    assert!(host
        .buffers()
        .active_buffer()
        .unwrap()
        .unwrap()
        .content
        .contains("TODO: wire real main"));
    assert_eq!(selected_events.lock().unwrap().len(), 1);
    assert_eq!(
        selected_events.lock().unwrap()[0].payload["path"],
        json!("src/main.rs")
    );

    // TODO Finder scans workspace files and active buffer
    let scan_res = host
        .bus()
        .dispatch_command("todo_finder.scan", json!({}))
        .unwrap();
    assert!(scan_res["count"].as_u64().unwrap() >= 2);

    let right_html = host.slots().render_slot(UiSlot::RightSidebar).unwrap();
    assert!(right_html.html().contains("brick-official-todo-finder"));
    assert!(right_html.html().contains("TODO: wire real main"));
    assert!(right_html.html().contains("FIXME: update docs"));

    // Verify BrickLoader::load_all discovers and loads all repo Tier 1 + Tier 2 bricks cleanly
    let full_host = BrickHost::with_workspace(&root);
    let mut cfg = brick_core::loader::DiscoveryConfig::with_workspace(&root);
    cfg.user_plugins_dir = Some(ws.path().join("empty-user-plugins"));
    let report = BrickLoader::load_all(&full_host, &cfg);
    assert!(report.failed.is_empty(), "unexpected failures: {:?}", report.failed);
    assert!(report.loaded.contains(&"@official/file-explorer".to_string()));
    assert!(report.loaded.contains(&"@official/todo-finder".to_string()));
    assert!(report.loaded.contains(&"@official/welcome-panel".to_string()));
    assert!(report.loaded.contains(&"@official/word-counter".to_string()));
}
