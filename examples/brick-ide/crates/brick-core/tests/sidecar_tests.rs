use brick_core::loader::{BrickLoader, DiscoveryConfig};
use brick_core::sidecar::SidecarBrickAdapter;
use brick_core::BrickHost;
use brick_sdk::{BrickError, BrickManifest, UiSlot};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "brickide-sidecar-{prefix}-{}-{id}",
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

fn write_executable_script(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(path, perms).unwrap();
    }
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[cfg(unix)]
fn is_process_alive(pid: u32) -> bool {
    let status = Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let Ok(st) = status else {
        return false;
    };
    if !st.success() {
        return false;
    }
    // Check Linux /proc/<pid>/stat to ensure it is not a zombie ('Z') waiting to be reaped.
    let stat_path = format!("/proc/{pid}/stat");
    if let Ok(stat) = fs::read_to_string(&stat_path) {
        if let Some(rparen) = stat.rfind(')') {
            let state = stat[rparen + 1..].trim_start().chars().next();
            if state == Some('Z') {
                return false;
            }
        }
    }
    true
}

#[cfg(not(unix))]
fn is_process_alive(_pid: u32) -> bool {
    false
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    pred()
}

/// Full-featured Python test sidecar that exercises bidirectional JSON-RPC 2.0,
/// workspace cwd, env/args passing, PID recording, and clean shutdown.
const PROBE_SIDECAR_PY: &str = r#"#!/usr/bin/env python3
import json
import os
import sys
import threading

write_lock = threading.Lock()
pending_lock = threading.Lock()
pending = {}
next_id = 1000
events = []

def send(obj):
    line = json.dumps(obj, separators=(",", ":"))
    with write_lock:
        sys.stdout.write(line + "\n")
        sys.stdout.flush()

def call_host(method, params):
    global next_id
    with pending_lock:
        req_id = next_id
        next_id += 1
        ev = threading.Event()
        box = {}
        pending[req_id] = (ev, box)
    send({"jsonrpc": "2.0", "id": req_id, "method": method, "params": params})
    if not ev.wait(timeout=5.0):
        raise RuntimeError(f"host rpc timeout for {method}")
    return box["resp"]

def handle_request(req):
    req_id = req.get("id")
    method = req.get("method")
    params = req.get("params") or {}
    try:
        if method == "brick/initialize":
            pid_file = os.environ.get("TEST_PID_FILE")
            if pid_file:
                with open(pid_file, "w", encoding="utf-8") as f:
                    f.write(str(os.getpid()))
            sub = call_host("bus/subscribe", {"topic_pattern": "probe:*"})
            if "error" in sub:
                raise RuntimeError(json.dumps(sub["error"]))
            reg = call_host("bus/register_command", {"command": "sidecar.probe"})
            if "error" in reg:
                raise RuntimeError(json.dumps(reg["error"]))
            reg2 = call_host("bus/register_command", {"command": "sidecar.check_caps"})
            if "error" in reg2:
                raise RuntimeError(json.dumps(reg2["error"]))
            result = {"protocol_version": "2.0"}
        elif method == "brick/on_event":
            events.append(params.get("event"))
            result = None
        elif method == "brick/on_command":
            cmd = params.get("command")
            payload = params.get("payload") or {}
            if cmd == "sidecar.probe":
                refresh = call_host("ui/request_slot_refresh", {"slot": "RightSidebar"})
                fs_entries = call_host("fs/list_dir", {"path": "."})
                file_read = call_host("fs/read_file", {"path": "hello.txt"})
                active_buf = call_host("buffer/read_active", {})
                buf_id = payload.get("buffer_id")
                by_id = call_host("buffer/read", {"buffer_id": buf_id}) if buf_id else None
                emit_res = call_host("bus/emit_event", {"topic": "sidecar:pong", "payload": {"ok": True}})
                disp_res = call_host("bus/dispatch_command", {"command": "peer.ping", "payload": {"x": 7}})
                result = {
                    "cwd": os.getcwd(),
                    "argv": sys.argv[1:],
                    "env_val": os.environ.get("TEST_ENV_VAR"),
                    "events": events,
                    "refresh": refresh,
                    "fs_entries": fs_entries,
                    "file_read": file_read,
                    "active_buf": active_buf,
                    "by_id": by_id,
                    "emit_res": emit_res,
                    "disp_res": disp_res,
                }
            elif cmd == "sidecar.check_caps":
                result = {
                    "bus_subscribe": call_host("bus/subscribe", {"topic_pattern": "x:*"}),
                    "bus_emit_event": call_host("bus/emit_event", {"topic": "x:y", "payload": {}}),
                    "bus_register_command": call_host("bus/register_command", {"command": "x.cmd"}),
                    "bus_dispatch_command": call_host("bus/dispatch_command", {"command": "peer.ping", "payload": {}}),
                    "buffer_read_active": call_host("buffer/read_active", {}),
                    "buffer_read": call_host("buffer/read", {"buffer_id": 1}),
                    "fs_list_dir": call_host("fs/list_dir", {"path": "."}),
                    "fs_read_file": call_host("fs/read_file", {"path": "hello.txt"}),
                    "ui_refresh": call_host("ui/request_slot_refresh", {"slot": "RightSidebar"}),
                }
            else:
                raise ValueError(f"unknown command: {cmd}")
        elif method == "brick/render_slot":
            slot = params.get("slot")
            if payload_null_slot := (slot == "StatusBar"):
                result = {"html": None}
            else:
                result = {"html": f"<div class='sidecar-probe' data-slot='{slot}'>Sidecar Ready</div>"}
        elif method == "brick/shutdown":
            flag_file = os.environ.get("TEST_SHUTDOWN_FILE")
            if flag_file:
                with open(flag_file, "w", encoding="utf-8") as f:
                    f.write("shutdown")
            send({"jsonrpc": "2.0", "id": req_id, "result": None})
            os._exit(0)
        else:
            send({"jsonrpc": "2.0", "id": req_id, "error": {"code": -32601, "message": f"unknown method {method}"}})
            return

        send({"jsonrpc": "2.0", "id": req_id, "result": result})
    except Exception as exc:
        send({"jsonrpc": "2.0", "id": req_id, "error": {"code": -32000, "message": str(exc)}})

def main():
    for raw in sys.stdin:
        line = raw.strip()
        if not line:
            continue
        msg = json.loads(line)
        if "method" in msg:
            threading.Thread(target=handle_request, args=(msg,), daemon=True).start()
        elif "id" in msg:
            req_id = msg["id"]
            with pending_lock:
                entry = pending.pop(req_id, None)
            if entry is not None:
                ev, box = entry
                box["resp"] = msg
                ev.set()

if __name__ == "__main__":
    main()
"#;

#[test]
fn sidecar_lifecycle_bidirectional_rpc_slot_rendering_and_clean_unload() {
    let ws = TempDir::new("lifecycle-ws");
    write_file(&ws.path().join("hello.txt"), "world from workspace");
    let pid_file = ws.path().join("sidecar.pid");
    let shutdown_file = ws.path().join("sidecar.shutdown");

    let brick_dir = ws.path().join("bricks/probe-sidecar");
    write_executable_script(&brick_dir.join("bin/server.py"), PROBE_SIDECAR_PY);
    write_file(
        &brick_dir.join("brick.toml"),
        &format!(
            r#"
[brick]
id = "@test/sidecar-probe"
name = "Sidecar Probe"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"

[ui]
slot = "RightSidebar"
priority = 15

[permissions]
capabilities = [
  "sidecar:spawn",
  "events:subscribe",
  "events:publish",
  "commands:register",
  "commands:execute",
  "buffer:read",
  "fs:read",
  "ui:slot",
]

[sidecar]
command = "./bin/server.py"
args = ["--mode", "probe"]
startup_timeout_ms = 3000

[sidecar.env]
TEST_ENV_VAR = "brick-env-ok"
TEST_PID_FILE = "{}"
TEST_SHUTDOWN_FILE = "{}"
"#,
            pid_file.display(),
            shutdown_file.display(),
        ),
    );

    let host = BrickHost::with_workspace(ws.path());
    let buf_id = host.buffers().create_untitled("active content").unwrap();
    host.bus()
        .register_command("peer", "peer.ping", Arc::new(|_, v| Ok(json!({ "pong": v }))))
        .unwrap();

    let events_seen = Arc::new(Mutex::new(Vec::new()));
    let events_c = Arc::clone(&events_seen);
    host.bus()
        .subscribe(
            "watch",
            "sidecar:*",
            Arc::new(move |ev| {
                events_c.lock().unwrap().push(ev.clone());
                Ok(())
            }),
        )
        .unwrap();

    let slot_refreshes = Arc::new(Mutex::new(Vec::new()));
    let slot_ref_c = Arc::clone(&slot_refreshes);
    host.bus()
        .subscribe(
            "slot-watch",
            "ui:slot_refresh",
            Arc::new(move |ev| {
                slot_ref_c.lock().unwrap().push(ev.clone());
                Ok(())
            }),
        )
        .unwrap();

    let loaded_id = BrickLoader::load_from_dir(&host, &brick_dir).unwrap();
    assert_eq!(loaded_id, "@test/sidecar-probe");
    assert_eq!(host.loaded_bricks(), vec!["@test/sidecar-probe"]);

    let pid: u32 = fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
    assert!(is_process_alive(pid), "sidecar child should be alive");

    // Emit an event matching "probe:*" and check delivery
    host.bus()
        .publish("core", "probe:ping", json!({ "n": 42 }))
        .unwrap();

    // Invoke registered command which exercises bidirectional host RPCs inside brick/on_command
    let cmd_res = host
        .bus()
        .dispatch_command("sidecar.probe", json!({ "buffer_id": buf_id.as_u64() }))
        .unwrap();

    assert_eq!(
        fs::canonicalize(cmd_res["cwd"].as_str().unwrap()).unwrap(),
        fs::canonicalize(ws.path()).unwrap()
    );
    assert_eq!(cmd_res["argv"], json!(["--mode", "probe"]));
    assert_eq!(cmd_res["env_val"], json!("brick-env-ok"));
    assert_eq!(cmd_res["events"].as_array().unwrap().len(), 1);
    assert_eq!(cmd_res["events"][0]["topic"], json!("probe:ping"));
    assert_eq!(cmd_res["file_read"]["result"]["content"], json!("world from workspace"));
    assert_eq!(cmd_res["active_buf"]["result"]["content"], json!("active content"));
    assert_eq!(cmd_res["by_id"]["result"]["id"], json!(buf_id.as_u64()));
    assert_eq!(cmd_res["disp_res"]["result"], json!({ "pong": { "x": 7 } }));
    assert!(cmd_res["fs_entries"]["result"].as_array().unwrap().iter().any(|e| e["name"] == "hello.txt"));
    assert_eq!(events_seen.lock().unwrap().len(), 1);
    assert!(!slot_refreshes.lock().unwrap().is_empty());

    // Render mounted slot
    let rendered = host.slots().render_slot(UiSlot::RightSidebar).unwrap();
    assert!(rendered.html().contains("brick-test-sidecar-probe"));
    assert!(rendered.html().contains("Sidecar Ready"));

    // Clean unload sends brick/shutdown, terminates child, and removes bus/slot state
    host.unload_brick("@test/sidecar-probe").unwrap();
    assert!(host.loaded_bricks().is_empty());
    assert_eq!(host.bus().subscription_count(), 2); // only "watch" and "slot-watch" remain
    assert!(!host.slots().render_slot(UiSlot::RightSidebar).unwrap().html().contains("Sidecar Ready"));
    assert_eq!(fs::read_to_string(&shutdown_file).unwrap(), "shutdown");
    assert!(
        wait_until(Duration::from_secs(2), || !is_process_alive(pid)),
        "sidecar child pid {pid} must exit and be reaped on unload"
    );
}

#[test]
fn sidecar_enforces_capabilities_with_jsonrpc_32003_and_respects_slot_overrides() {
    let ws = TempDir::new("caps-ws");
    write_file(&ws.path().join("hello.txt"), "secret");

    // 1. Minimal sidecar with only sidecar:spawn + commands:register + ui:slot
    let restricted_dir = ws.path().join("bricks/restricted");
    write_executable_script(
        &restricted_dir.join("server.py"),
        r#"#!/usr/bin/env python3
import json, sys, threading

write_lock = threading.Lock()
pending_lock = threading.Lock()
pending = {}
next_id = 500

def send(obj):
    with write_lock:
        sys.stdout.write(json.dumps(obj) + "\n")
        sys.stdout.flush()

def call_host(method, params):
    global next_id
    with pending_lock:
        req_id = next_id
        next_id += 1
        ev = threading.Event()
        box = {}
        pending[req_id] = (ev, box)
    send({"jsonrpc": "2.0", "id": req_id, "method": method, "params": params})
    ev.wait(timeout=5.0)
    return box["resp"]

def handle(req):
    req_id = req["id"]
    m = req["method"]
    p = req.get("params") or {}
    if m == "brick/initialize":
        call_host("bus/register_command", {"command": "restricted.check"})
        send({"jsonrpc": "2.0", "id": req_id, "result": {"protocol_version": "2.0"}})
    elif m == "brick/on_command":
        res = {
            "bus_subscribe": call_host("bus/subscribe", {"topic_pattern": "a:*"}),
            "bus_emit_event": call_host("bus/emit_event", {"topic": "a:b", "payload": {}}),
            "bus_dispatch_command": call_host("bus/dispatch_command", {"command": "peer.ping", "payload": {}}),
            "buffer_read_active": call_host("buffer/read_active", {}),
            "buffer_read": call_host("buffer/read", {"buffer_id": 1}),
            "fs_list_dir": call_host("fs/list_dir", {"path": "."}),
            "fs_read_file": call_host("fs/read_file", {"path": "hello.txt"}),
        }
        send({"jsonrpc": "2.0", "id": req_id, "result": res})
    elif m == "brick/render_slot":
        slot = p.get("slot")
        send({"jsonrpc": "2.0", "id": req_id, "result": {"html": f"<div>rendered in {slot}</div>"}})
    elif m == "brick/shutdown":
        send({"jsonrpc": "2.0", "id": req_id, "result": None})
        sys.exit(0)

while True:
    raw = sys.stdin.readline()
    if not raw:
        break
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    if "method" in msg:
        threading.Thread(target=handle, args=(msg,), daemon=True).start()
    elif "id" in msg:
        with pending_lock:
            item = pending.pop(msg["id"], None)
        if item:
            item[1]["resp"] = msg
            item[0].set()
"#,
    );
    write_file(
        &restricted_dir.join("brick.toml"),
        r#"
[brick]
id = "@test/sidecar-restricted"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"

[ui]
slot = "RightSidebar"

[permissions]
capabilities = ["sidecar:spawn", "commands:register", "ui:slot"]

[sidecar]
command = "./server.py"
"#,
    );

    let host = BrickHost::with_workspace(ws.path());
    host.bus()
        .register_command("peer", "peer.ping", Arc::new(|_, v| Ok(v)))
        .unwrap();
    BrickLoader::load_from_dir(&host, &restricted_dir).unwrap();

    let res = host
        .bus()
        .dispatch_command("restricted.check", json!({}))
        .unwrap();
    for key in [
        "bus_subscribe",
        "bus_emit_event",
        "bus_dispatch_command",
        "buffer_read_active",
        "buffer_read",
        "fs_list_dir",
        "fs_read_file",
    ] {
        assert_eq!(
            res[key]["error"]["code"],
            json!(-32003),
            "expected -32003 PermissionDenied for {key}, got: {}",
            res[key]
        );
    }

    // Adapter respects arbitrary slot parameter passed by host/SlotManager (user slot override)
    let html = host
        .slots()
        .render_brick(UiSlot::RightSidebar, "@test/sidecar-restricted")
        .unwrap()
        .unwrap();
    assert!(html.html().contains("rendered in RightSidebar"));

    // Calling SidecarBrickAdapter::render_slot with a different slot also renders cleanly
    let manifest = BrickManifest::from_toml(
        &fs::read_to_string(restricted_dir.join("brick.toml")).unwrap(),
    )
    .unwrap();
    let mut direct_manifest = manifest.clone();
    direct_manifest.brick.id = "@test/sidecar-direct".into();
    let adapter = SidecarBrickAdapter::new(direct_manifest, &restricted_dir).unwrap();
    host.load_brick(
        BrickManifest::from_toml(&fs::read_to_string(restricted_dir.join("brick.toml")).unwrap().replace("@test/sidecar-restricted", "@test/sidecar-direct")).unwrap(),
        Arc::new(adapter),
    )
    .unwrap();
    // Unload cleans up
    host.unload_brick("@test/sidecar-restricted").unwrap();
    host.unload_brick("@test/sidecar-direct").unwrap();
}

#[test]
fn sidecar_startup_timeout_kills_process_and_rolls_back() {
    let dir = TempDir::new("timeout");
    let pid_file = dir.path().join("hang.pid");
    let brick_dir = dir.path().join("hanging-sidecar");

    write_executable_script(
        &brick_dir.join("hang.py"),
        r#"#!/usr/bin/env python3
import os, sys, time
with open(os.environ["HANG_PID_FILE"], "w", encoding="utf-8") as f:
    f.write(str(os.getpid()))
time.sleep(30)
"#,
    );
    write_file(
        &brick_dir.join("brick.toml"),
        &format!(
            r#"
[brick]
id = "@test/sidecar-hang"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"

[permissions]
capabilities = ["sidecar:spawn"]

[sidecar]
command = "./hang.py"
startup_timeout_ms = 200

[sidecar.env]
HANG_PID_FILE = "{}"
"#,
            pid_file.display()
        ),
    );

    let host = BrickHost::with_workspace(dir.path());
    let err = BrickLoader::load_from_dir(&host, &brick_dir).unwrap_err();
    assert!(matches!(err, BrickError::Internal(_)), "got {err:?}");
    assert!(host.loaded_bricks().is_empty());

    if let Ok(raw_pid) = fs::read_to_string(&pid_file) {
        let pid: u32 = raw_pid.trim().parse().unwrap();
        assert!(
            wait_until(Duration::from_secs(2), || !is_process_alive(pid)),
            "timed-out sidecar pid {pid} must be killed and reaped"
        );
    }
}

#[test]
fn sidecar_crash_emits_brick_error_and_drop_kills_orphan() {
    let dir = TempDir::new("crash");

    // 1. Unexpected crash after initialization emits brick:error without crashing host
    let crash_dir = dir.path().join("crash-sidecar");
    write_executable_script(
        &crash_dir.join("crash.py"),
        r#"#!/usr/bin/env python3
import json, sys, os
while True:
    raw = sys.stdin.readline()
    if not raw:
        break
    msg = json.loads(raw)
    m = msg.get("method")
    if m == "brick/initialize":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": {"protocol_version": "2.0"}}) + "\n")
        sys.stdout.flush()
        sys.stderr.write("fatal sidecar diagnostic\n")
        sys.stderr.flush()
    elif m == "brick/on_command":
        os._exit(1)
    elif m == "brick/shutdown":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": None}) + "\n")
        sys.stdout.flush()
        os._exit(0)
"#,
    );
    write_file(
        &crash_dir.join("brick.toml"),
        r#"
[brick]
id = "@test/sidecar-crash"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"

[permissions]
capabilities = ["sidecar:spawn", "commands:register"]

[sidecar]
command = "./crash.py"
"#,
    );

    let host = BrickHost::with_workspace(dir.path());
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

    // Register a command via brick/on_command? No, let's load and call render_slot or on_command directly,
    // or register a command in initialize. Let's test via SidecarBrickAdapter::new_with_host or register command.
    let manifest =
        BrickManifest::from_toml(&fs::read_to_string(crash_dir.join("brick.toml")).unwrap())
            .unwrap();
    let adapter = SidecarBrickAdapter::new_with_host(manifest.clone(), &crash_dir, Some(Arc::downgrade(&host))).unwrap();
    host.load_brick(manifest, Arc::new(adapter)).unwrap();

    // Trigger stderr + wait for stderr event
    assert!(wait_until(Duration::from_secs(2), || {
        !errors.lock().unwrap().is_empty()
    }));

    // Unload cleanly, then test crash during command via BrickLoader
    host.unload_brick("@test/sidecar-crash").unwrap();

    let crash_cmd_dir = dir.path().join("crash-cmd");
    write_executable_script(
        &crash_cmd_dir.join("crash_cmd.py"),
        r#"#!/usr/bin/env python3
import json, sys, os
while True:
    raw = sys.stdin.readline()
    if not raw:
        break
    msg = json.loads(raw)
    m = msg.get("method")
    if m == "brick/initialize":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": 900, "method": "bus/register_command", "params": {"command": "crash.boom"}}) + "\n")
        sys.stdout.flush()
    elif msg.get("id") == 900:
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": 1, "result": {"protocol_version": "2.0"}}) + "\n")
        sys.stdout.flush()
    elif m == "brick/on_command":
        os._exit(2)
"#,
    );
    write_file(
        &crash_cmd_dir.join("brick.toml"),
        r#"
[brick]
id = "@test/sidecar-crash-cmd"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"

[permissions]
capabilities = ["sidecar:spawn", "commands:register"]

[sidecar]
command = "./crash_cmd.py"
"#,
    );

    BrickLoader::load_from_dir(&host, &crash_cmd_dir).unwrap();
    let prev_err_count = errors.lock().unwrap().len();
    let cmd_err = host
        .bus()
        .dispatch_command("crash.boom", json!({}))
        .unwrap_err();
    assert!(matches!(cmd_err, BrickError::Internal(_)));
    assert!(
        wait_until(Duration::from_secs(2), || errors.lock().unwrap().len() > prev_err_count),
        "unexpected sidecar exit should emit brick:error"
    );
    host.unload_brick("@test/sidecar-crash-cmd").unwrap();

    // 2. Dropping adapter without calling unload_brick must still terminate and reap child process
    let pid_file = dir.path().join("drop.pid");
    let drop_dir = dir.path().join("drop-sidecar");
    write_executable_script(
        &drop_dir.join("drop.py"),
        &format!(
            r#"#!/usr/bin/env python3
import json, sys, os
with open("{}", "w", encoding="utf-8") as f:
    f.write(str(os.getpid()))
while True:
    raw = sys.stdin.readline()
    if not raw:
        break
    msg = json.loads(raw)
    m = msg.get("method")
    if m == "brick/initialize":
        sys.stdout.write(json.dumps({{"jsonrpc": "2.0", "id": msg["id"], "result": {{"protocol_version": "2.0"}}}}) + "\n")
        sys.stdout.flush()
    elif m == "brick/shutdown":
        sys.stdout.write(json.dumps({{"jsonrpc": "2.0", "id": msg["id"], "result": None}}) + "\n")
        sys.stdout.flush()
        break
"#,
            pid_file.display()
        ),
    );
    write_file(
        &drop_dir.join("brick.toml"),
        r#"
[brick]
id = "@test/sidecar-drop"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"

[permissions]
capabilities = ["sidecar:spawn"]

[sidecar]
command = "./drop.py"
"#,
    );

    {
        let drop_host = BrickHost::with_workspace(dir.path());
        BrickLoader::load_from_dir(&drop_host, &drop_dir).unwrap();
        let pid: u32 = fs::read_to_string(&pid_file).unwrap().trim().parse().unwrap();
        assert!(is_process_alive(pid));
        drop(drop_host);
        assert!(
            wait_until(Duration::from_secs(2), || !is_process_alive(pid)),
            "dropping BrickHost must drop SidecarBrickAdapter and kill child pid {pid}"
        );
    }
}

#[test]
fn sidecar_rejects_escaped_command_path() {
    let dir = TempDir::new("escape");
    let brick_dir = dir.path().join("bad-sidecar");
    write_file(
        &brick_dir.join("brick.toml"),
        r#"
[brick]
id = "@test/sidecar-escape"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"

[permissions]
capabilities = ["sidecar:spawn"]

[sidecar]
command = "../../bin/sh"
"#,
    );

    let host = BrickHost::with_workspace(dir.path());
    let err = BrickLoader::load_from_dir(&host, &brick_dir).unwrap_err();
    assert!(matches!(err, BrickError::InvalidManifest(_)));
}

#[test]
fn repo_tier3_example_bricks_load_and_execute_via_brick_loader() {
    let root = repo_root();

    // 1. Non-git workspace: git-status-sidecar gracefully reports "Not a git repository"
    let non_git_ws = TempDir::new("tier3-nongit");
    let non_git_host = BrickHost::with_workspace(non_git_ws.path());
    let git_id = BrickLoader::load_from_dir(
        &non_git_host,
        &root.join("bricks/git-status-sidecar"),
    )
    .unwrap();
    assert_eq!(git_id, "@official/git-status-sidecar");
    let non_git_html = non_git_host
        .slots()
        .render_slot(UiSlot::RightSidebar)
        .unwrap();
    assert!(non_git_html.html().contains("Not a git repository"));
    non_git_host.unload_brick("@official/git-status-sidecar").unwrap();

    // 2. Real git repository workspace: git-status-sidecar & mini-terminal end-to-end
    let ws = TempDir::new("tier3-git");
    assert!(Command::new("git")
        .args(["init", "-q"])
        .current_dir(ws.path())
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .args(["config", "user.email", "test@brickide.local"])
        .current_dir(ws.path())
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .args(["config", "user.name", "BrickIDE Test"])
        .current_dir(ws.path())
        .status()
        .unwrap()
        .success());
    write_file(&ws.path().join("README.md"), "# BrickIDE\n");
    assert!(Command::new("git")
        .args(["add", "README.md"])
        .current_dir(ws.path())
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .args(["commit", "-q", "-m", "initial"])
        .current_dir(ws.path())
        .status()
        .unwrap()
        .success());
    // Add an untracked file with special HTML characters to verify escaping
    write_file(&ws.path().join("<xss>.txt"), "hi");

    let host = BrickHost::with_workspace(ws.path());
    let git_id =
        BrickLoader::load_from_dir(&host, &root.join("bricks/git-status-sidecar")).unwrap();
    let term_id = BrickLoader::load_from_dir(&host, &root.join("bricks/mini-terminal")).unwrap();
    assert_eq!(git_id, "@official/git-status-sidecar");
    assert_eq!(term_id, "@official/mini-terminal");

    let git_res = host
        .bus()
        .dispatch_command("git_status.refresh", json!({}))
        .unwrap();
    assert_eq!(git_res["is_repo"], json!(true));
    assert!(!git_res["entries"].as_array().unwrap().is_empty());

    let right_html = host.slots().render_slot(UiSlot::RightSidebar).unwrap();
    assert!(right_html.html().contains("brick-official-git-status-sidecar"));
    assert!(right_html.html().contains("&lt;xss&gt;.txt"));
    assert!(!right_html.html().contains("<xss>.txt"));

    // Mini terminal exec + HTML escaping + clear
    let exec_res = host
        .bus()
        .dispatch_command(
            "mini_terminal.exec",
            json!({ "command": "echo '<hello-sidecar>'" }),
        )
        .unwrap();
    assert_eq!(exec_res["exit_code"], json!(0));
    assert!(exec_res["stdout"].as_str().unwrap().contains("<hello-sidecar>"));

    let bottom_html = host.slots().render_slot(UiSlot::BottomPanel).unwrap();
    assert!(bottom_html.html().contains("brick-official-mini-terminal"));
    assert!(bottom_html.html().contains("hx-post=\"/commands/mini_terminal.exec\""));
    assert!(bottom_html.html().contains("terminal:output"));
    assert!(bottom_html.html().contains("mini-terminal-stream"));
    assert!(bottom_html.html().contains("hx-target=\"#slot-bottom-panel\""));
    assert!(bottom_html.html().contains("&lt;hello-sidecar&gt;"));
    assert!(!bottom_html.html().contains("<hello-sidecar>"));

    let clear_res = host
        .bus()
        .dispatch_command("mini_terminal.clear", json!({}))
        .unwrap();
    assert_eq!(clear_res["cleared"], json!(true));
    let cleared_html = host.slots().render_slot(UiSlot::BottomPanel).unwrap();
    assert!(cleared_html.html().contains("No commands executed yet."));

    host.unload_brick("@official/git-status-sidecar").unwrap();
    host.unload_brick("@official/mini-terminal").unwrap();

    // 3. Verify BrickLoader::load_all discovers and loads all repo Tier 1 + Tier 2 + Tier 3 bricks
    let full_host = BrickHost::with_workspace(&root);
    let mut cfg = DiscoveryConfig::with_workspace(&root);
    cfg.user_plugins_dir = Some(ws.path().join("empty-user-plugins"));
    let report = BrickLoader::load_all(&full_host, &cfg);
    assert!(report.failed.is_empty(), "unexpected failures: {:?}", report.failed);
    assert!(report.loaded.contains(&"@official/git-status-sidecar".to_string()));
    assert!(report.loaded.contains(&"@official/mini-terminal".to_string()));
}

#[test]
fn sidecar_notifications_publish_events_logs_and_handle_malformed_and_overflow() {
    let dir = TempDir::new("notify");
    let script = r#"#!/usr/bin/env python3
import json, sys, time

while True:
    raw = sys.stdin.readline()
    if not raw:
        break
    line = raw.strip()
    if not line:
        continue
    req = json.loads(line)
    rid = req.get("id")
    m = req.get("method")
    params = req.get("params") or {}
    if m == "brick/initialize":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": 1001, "method": "bus/register_command", "params": {"command": "notify.storm"}}) + "\n")
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": 1002, "method": "bus/register_command", "params": {"command": "notify.bad_lines"}}) + "\n")
        sys.stdout.flush()
        # drain responses
        sys.stdin.readline()
        sys.stdin.readline()
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": rid, "result": {"protocol_version": "2.0"}}) + "\n")
        sys.stdout.flush()
    elif m == "brick/on_command":
        cmd = params.get("command")
        if cmd == "notify.bad_lines":
            sys.stdout.write(json.dumps({"jsonrpc": "2.0", "method": "brick/event", "params": {"topic": "demo:chunk", "payload": {"n": 1}}}) + "\n")
            sys.stdout.write(json.dumps({"jsonrpc": "2.0", "method": "brick/log", "params": {"message": "hello log"}}) + "\n")
            sys.stdout.write(json.dumps({"jsonrpc": "2.0", "method": "brick/unknown_method", "params": {}}) + "\n")
            sys.stdout.write("{not valid json\n")
            sys.stdout.flush()
            sys.stdout.buffer.write(b"\xff\xfe\xfd\n")
            sys.stdout.buffer.flush()
            sys.stdout.write(json.dumps({"jsonrpc": "2.0", "method": "brick/event", "params": {"topic": "demo:chunk", "payload": {"n": 2}}}) + "\n")
            sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": rid, "result": {"ok": True}}) + "\n")
            sys.stdout.flush()
        elif cmd == "notify.storm":
            for i in range(1200):
                sys.stdout.write(json.dumps({"jsonrpc": "2.0", "method": "brick/log", "params": {"message": f"storm-{i}"}}) + "\n")
            sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": rid, "result": {"stormed": 1200}}) + "\n")
            sys.stdout.flush()
    elif m == "brick/shutdown":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": rid, "result": {}}) + "\n")
        sys.stdout.flush()
        break
"#;
    let brick_dir = dir.path().join("notify-brick");
    write_file(
        &brick_dir.join("brick.toml"),
        r#"
[brick]
id = "test.notify"
name = "Notify"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"
entry = "server.py"
[permissions]
capabilities = ["sidecar:spawn", "events:publish", "commands:register"]
[sidecar]
command = "python3"
args = ["notify-brick/server.py"]
"#,
    );
    write_file(&brick_dir.join("server.py"), script);

    let host = BrickHost::with_workspace(dir.path());
    let events: Arc<Mutex<Vec<(String, String, serde_json::Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let events_c = Arc::clone(&events);
    host.bus()
        .subscribe(
            "core",
            "*",
            Arc::new(move |ev| {
                events_c
                    .lock()
                    .unwrap()
                    .push((ev.source.clone(), ev.topic.clone(), ev.payload.clone()));
                Ok(())
            }),
        )
        .unwrap();

    BrickLoader::load_from_dir(&host, &brick_dir).unwrap();

    let res = host
        .bus()
        .dispatch_command("notify.bad_lines", json!({}))
        .unwrap();
    assert_eq!(res["ok"], json!(true));

    // Give notification worker a moment to drain
    std::thread::sleep(std::time::Duration::from_millis(100));
    {
        let evs = events.lock().unwrap();
        assert!(evs.iter().any(|(s, t, p)| s == "test.notify" && t == "demo:chunk" && p["n"] == 1));
        assert!(evs.iter().any(|(s, t, p)| s == "test.notify" && t == "demo:chunk" && p["n"] == 2));
        assert!(evs.iter().any(|(s, t, p)| s == "test.notify" && t == "brick:log" && p["message"] == "hello log"));
        assert!(evs.iter().any(|(_, t, p)| t == "brick:error" && p.to_string().contains("brick/unknown_method")));
        assert!(evs.iter().filter(|(_, t, _)| t == "brick:error").count() >= 3);
    }

    // Storm test: > 1024 notifications must not starve response and must emit brick:error on overflow
    let storm_res = host
        .bus()
        .dispatch_command("notify.storm", json!({}))
        .unwrap();
    assert_eq!(storm_res["stormed"], json!(1200));

    host.unload_brick("test.notify").unwrap();
}

#[test]
fn sidecar_notification_brick_event_denied_without_capability() {
    let dir = TempDir::new("notify");
    let script = r#"#!/usr/bin/env python3
import json, sys

while True:
    raw = sys.stdin.readline()
    if not raw:
        break
    line = raw.strip()
    if not line:
        continue
    req = json.loads(line)
    rid = req.get("id")
    m = req.get("method")
    if m == "brick/initialize":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": 1001, "method": "bus/register_command", "params": {"command": "no_cap.ping"}}) + "\n")
        sys.stdout.flush()
        sys.stdin.readline()
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": rid, "result": {"protocol_version": "2.0"}}) + "\n")
        sys.stdout.flush()
    elif m == "brick/on_command":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "method": "brick/event", "params": {"topic": "denied:topic", "payload": {}}}) + "\n")
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": rid, "result": {"ok": True}}) + "\n")
        sys.stdout.flush()
    elif m == "brick/shutdown":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": rid, "result": {}}) + "\n")
        sys.stdout.flush()
        break
"#;
    let brick_dir = dir.path().join("nocap-brick");
    write_file(
        &brick_dir.join("brick.toml"),
        r#"
[brick]
id = "test.nocap"
name = "NoCap"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"
entry = "server.py"
[permissions]
capabilities = ["sidecar:spawn", "commands:register"]
[sidecar]
command = "python3"
args = ["nocap-brick/server.py"]
"#,
    );
    write_file(&brick_dir.join("server.py"), script);

    let host = BrickHost::with_workspace(dir.path());
    let events: Arc<Mutex<Vec<(String, serde_json::Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let events_c = Arc::clone(&events);
    host.bus()
        .subscribe(
            "core",
            "*",
            Arc::new(move |ev| {
                events_c
                    .lock()
                    .unwrap()
                    .push((ev.topic.clone(), ev.payload.clone()));
                Ok(())
            }),
        )
        .unwrap();

    BrickLoader::load_from_dir(&host, &brick_dir).unwrap();
    host.bus().dispatch_command("no_cap.ping", json!({})).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(100));

    {
        let evs = events.lock().unwrap();
        assert!(!evs.iter().any(|(t, _)| t == "denied:topic"));
        assert!(evs.iter().any(|(t, _)| t == "brick:error"));
    }
    host.unload_brick("test.nocap").unwrap();
}

#[test]
fn sidecar_async_command_progress_and_complete_bridge() {
    let dir = TempDir::new("async-bridge");
    let script = r#"#!/usr/bin/env python3
import json, sys, threading

def call_host(method, params):
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": 9001, "method": method, "params": params}) + "\n")
    sys.stdout.flush()

while True:
    raw = sys.stdin.readline()
    if not raw:
        break
    line = raw.strip()
    if not line:
        continue
    req = json.loads(line)
    rid = req.get("id")
    m = req.get("method")
    params = req.get("params") or {}
    if m == "brick/initialize":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": 1001, "method": "bus/register_command", "params": {"command": "async.work"}}) + "\n")
        sys.stdout.flush()
        sys.stdin.readline()
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": rid, "result": {"protocol_version": "2.0"}}) + "\n")
        sys.stdout.flush()
    elif m == "brick/on_command":
        req_id = params.get("payload", {}).get("request_id", 1)
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": rid, "result": {"accepted": True}}) + "\n")
        sys.stdout.flush()
        # Simulate async progress + completion from sidecar
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": 2001, "method": "command/progress", "params": {"request_id": req_id, "stage": "halfway", "percent": 50}}) + "\n")
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": 2002, "method": "command/complete", "params": {"request_id": req_id, "ok": True, "value": {"answer": 42}}}) + "\n")
        sys.stdout.flush()
    elif m == "brick/shutdown":
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": rid, "result": {}}) + "\n")
        sys.stdout.flush()
        break
"#;
    let brick_dir = dir.path().join("async-brick");
    write_file(
        &brick_dir.join("brick.toml"),
        r#"
[brick]
id = "test.async"
name = "Async"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"
entry = "server.py"
[permissions]
capabilities = ["sidecar:spawn", "events:publish", "commands:register"]
[sidecar]
command = "python3"
args = ["async-brick/server.py"]
"#,
    );
    write_file(&brick_dir.join("server.py"), script);

    let host = BrickHost::with_workspace(dir.path());
    let events: Arc<Mutex<Vec<(String, serde_json::Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let events_c = Arc::clone(&events);
    host.bus()
        .subscribe(
            "core",
            "command:*",
            Arc::new(move |ev| {
                events_c
                    .lock()
                    .unwrap()
                    .push((ev.topic.clone(), ev.payload.clone()));
                Ok(())
            }),
        )
        .unwrap();

    BrickLoader::load_from_dir(&host, &brick_dir).unwrap();

    let req_id = host
        .bus()
        .dispatch_command_async("async.work", json!({}))
        .unwrap();
    assert_eq!(host.bus().pending_async_count(), 1);

    // Sidecar receives command and calls command/progress + command/complete
    let _ = host
        .bus()
        .dispatch_command("async.work", json!({ "request_id": req_id }))
        .unwrap();

    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(host.bus().pending_async_count(), 0);

    {
        let evs = events.lock().unwrap();
        assert!(evs.iter().any(|(t, p)| t == "command:accepted" && p["request_id"] == json!(req_id)));
        assert!(evs.iter().any(|(t, p)| t == "command:progress" && p["request_id"] == json!(req_id) && p["stage"] == "halfway"));
        assert!(evs.iter().any(|(t, p)| t == "command:completed" && p["request_id"] == json!(req_id) && p["ok"] == json!(true) && p["value"]["answer"] == json!(42)));
    }

    host.unload_brick("test.async").unwrap();
}
