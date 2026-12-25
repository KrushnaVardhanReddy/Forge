//! Tier 3 Sidecar Brick runtime adapter communicating via NDJSON JSON-RPC 2.0 over stdio.

use crate::bus::EventCommandBus;
use crate::host::BrickHost;
use crate::loader::confine_package_path;
use brick_sdk::{
    BrickContext, BrickError, BrickEvent, BrickExtension, BrickManifest, BrickTier, BufferId,
    Capability, HtmlFragment, RestartPolicy, SidecarConfig, UiSlot,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 15_000;
const SHUTDOWN_GRACE_MS: u64 = 500;
const MAX_AUTO_RESTARTS: u32 = 1;

const JSONRPC_PERMISSION_DENIED: i64 = -32003;
const JSONRPC_NOT_FOUND: i64 = -32004;
const JSONRPC_INTERNAL_ERROR: i64 = -32000;
const JSONRPC_METHOD_NOT_FOUND: i64 = -32601;
const JSONRPC_INVALID_PARAMS: i64 = -32602;

struct ScopedCtxInner {
    active: Option<Arc<dyn BrickContext>>,
    in_flight: usize,
}

struct ScopedCtxState {
    inner: Mutex<ScopedCtxInner>,
    drained: Condvar,
}

impl ScopedCtxState {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(ScopedCtxInner {
                active: None,
                in_flight: 0,
            }),
            drained: Condvar::new(),
        })
    }
}

struct ScopedCtxGuard {
    state: Arc<ScopedCtxState>,
}

impl ScopedCtxGuard {
    fn enter(state: &Arc<ScopedCtxState>, ctx: &dyn BrickContext) -> Self {
        let mut guard = state.inner.lock().expect("scoped_ctx lock poisoned");
        guard.active = ctx.clone_arc();
        Self {
            state: Arc::clone(state),
        }
    }
}

impl Drop for ScopedCtxGuard {
    fn drop(&mut self) {
        let mut guard = self.state.inner.lock().expect("scoped_ctx lock poisoned");
        guard.active = None;
        while guard.in_flight > 0 {
            guard = self
                .state
                .drained
                .wait(guard)
                .expect("scoped_ctx lock poisoned");
        }
    }
}

struct ScopedCtxRef {
    state: Arc<ScopedCtxState>,
    ctx: Arc<dyn BrickContext>,
}

impl ScopedCtxRef {
    fn acquire(state: &Arc<ScopedCtxState>) -> Option<Self> {
        let mut guard = state.inner.lock().ok()?;
        let ctx = guard.active.clone()?;
        guard.in_flight += 1;
        Some(Self {
            state: Arc::clone(state),
            ctx,
        })
    }

    fn as_ctx(&self) -> &dyn BrickContext {
        self.ctx.as_ref()
    }
}

impl Drop for ScopedCtxRef {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.state.inner.lock() {
            guard.in_flight = guard.in_flight.saturating_sub(1);
            if guard.in_flight == 0 {
                self.state.drained.notify_all();
            }
        }
    }
}

enum ContextHandle {
    Arc(Arc<dyn BrickContext>),
    Scoped(ScopedCtxRef),
}

impl ContextHandle {
    fn as_ctx(&self) -> &dyn BrickContext {
        match self {
            Self::Arc(arc) => &**arc,
            Self::Scoped(scoped) => scoped.as_ctx(),
        }
    }
}

type PendingMap = Arc<Mutex<HashMap<u64, mpsc::Sender<Result<Value, BrickError>>>>>;

enum WriterMsg {
    Line(String),
    Close,
}

struct SpawnConfig<'a> {
    manifest: &'a BrickManifest,
    brick_dir: &'a Path,
    sidecar: &'a SidecarConfig,
    workspace_root: Option<&'a Path>,
    host: Option<Weak<BrickHost>>,
    bus: Option<Weak<EventCommandBus>>,
    scoped_ctx: Arc<ScopedCtxState>,
    on_unexpected_exit: Arc<dyn Fn() + Send + Sync>,
}

struct StdoutReaderConfig {
    brick_id: String,
    stdout: std::process::ChildStdout,
    stdin_tx: mpsc::Sender<WriterMsg>,
    pending: PendingMap,
    shutting_down: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    host: Option<Weak<BrickHost>>,
    bus: Option<Weak<EventCommandBus>>,
    scoped_ctx: Arc<ScopedCtxState>,
    on_unexpected_exit: Arc<dyn Fn() + Send + Sync>,
}

struct ProcessTransport {
    child: Mutex<Option<Child>>,
    stdin_tx: Mutex<Option<mpsc::Sender<WriterMsg>>>,
    writer_thread: Mutex<Option<JoinHandle<()>>>,
    pending: PendingMap,
    next_id: AtomicU64,
    shutting_down: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
}

impl ProcessTransport {
    fn spawn(cfg: SpawnConfig<'_>) -> Result<Arc<Self>, BrickError> {
        let cmd_str = cfg.sidecar.command.trim();
        let resolved_cmd = if cmd_str.contains('/') || cmd_str.contains('\\') || cmd_str.starts_with('.') {
            confine_package_path(cfg.brick_dir, cmd_str)?
        } else {
            PathBuf::from(cmd_str)
        };

        let cwd = cfg.workspace_root.unwrap_or(cfg.brick_dir);
        let mut command = Command::new(&resolved_cmd);
        command
            .args(&cfg.sidecar.args)
            .envs(&cfg.sidecar.env)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = command.spawn().map_err(|err| {
            BrickError::Internal(format!(
                "failed to spawn sidecar '{}' for '{}': {err}",
                resolved_cmd.display(),
                cfg.manifest.brick.id
            ))
        })?;

        let stdin = child.stdin.take().ok_or_else(|| {
            BrickError::Internal(format!(
                "failed to capture stdin for sidecar '{}'",
                cfg.manifest.brick.id
            ))
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            BrickError::Internal(format!(
                "failed to capture stdout for sidecar '{}'",
                cfg.manifest.brick.id
            ))
        })?;
        let stderr = child.stderr.take().ok_or_else(|| {
            BrickError::Internal(format!(
                "failed to capture stderr for sidecar '{}'",
                cfg.manifest.brick.id
            ))
        })?;

        let (stdin_tx, stdin_rx) = mpsc::channel::<WriterMsg>();
        let writer_handle = spawn_stdin_writer(cfg.manifest.brick.id.clone(), stdin, stdin_rx);

        let transport = Arc::new(Self {
            child: Mutex::new(Some(child)),
            stdin_tx: Mutex::new(Some(stdin_tx.clone())),
            writer_thread: Mutex::new(Some(writer_handle)),
            pending: Arc::new(Mutex::new(HashMap::new())),
            next_id: AtomicU64::new(1),
            shutting_down: Arc::new(AtomicBool::new(false)),
            alive: Arc::new(AtomicBool::new(true)),
        });

        spawn_stderr_reader(
            cfg.manifest.brick.id.clone(),
            stderr,
            cfg.bus.clone(),
            Arc::clone(&transport.shutting_down),
        );

        spawn_stdout_reader(StdoutReaderConfig {
            brick_id: cfg.manifest.brick.id.clone(),
            stdout,
            stdin_tx,
            pending: Arc::clone(&transport.pending),
            shutting_down: Arc::clone(&transport.shutting_down),
            alive: Arc::clone(&transport.alive),
            host: cfg.host,
            bus: cfg.bus,
            scoped_ctx: cfg.scoped_ctx,
            on_unexpected_exit: cfg.on_unexpected_exit,
        });

        Ok(transport)
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    fn send_raw(&self, line: String) -> Result<(), BrickError> {
        let guard = self
            .stdin_tx
            .lock()
            .map_err(|_| BrickError::Internal("sidecar stdin lock poisoned".into()))?;
        let tx = guard
            .as_ref()
            .ok_or_else(|| BrickError::Internal("sidecar stdin is closed".into()))?;
        tx.send(WriterMsg::Line(line))
            .map_err(|_| BrickError::Internal("sidecar stdin writer has exited".into()))
    }

    fn call(
        &self,
        brick_id: &str,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, BrickError> {
        if !self.is_alive() {
            return Err(BrickError::Internal(format!(
                "sidecar '{brick_id}' process is not running"
            )));
        }

        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (resp_tx, resp_rx) = mpsc::channel();
        {
            let mut pending = self
                .pending
                .lock()
                .map_err(|_| BrickError::Internal("sidecar pending lock poisoned".into()))?;
            pending.insert(id, resp_tx);
        }

        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let encoded = serde_json::to_string(&payload).map_err(|err| {
            self.remove_pending(id);
            BrickError::InvalidInput(format!("failed to serialize JSON-RPC request: {err}"))
        })?;

        if let Err(err) = self.send_raw(encoded) {
            self.remove_pending(id);
            return Err(err);
        }

        match resp_rx.recv_timeout(timeout) {
            Ok(res) => res,
            Err(RecvTimeoutError::Timeout) => {
                self.remove_pending(id);
                Err(BrickError::Internal(format!(
                    "sidecar '{brick_id}' timed out waiting for '{method}' after {}ms",
                    timeout.as_millis()
                )))
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.remove_pending(id);
                Err(BrickError::Internal(format!(
                    "sidecar '{brick_id}' disconnected while waiting for '{method}'"
                )))
            }
        }
    }

    fn remove_pending(&self, id: u64) {
        if let Ok(mut pending) = self.pending.lock() {
            pending.remove(&id);
        }
    }

    fn shutdown(&self, brick_id: &str, send_rpc: bool) {
        self.shutting_down.store(true, Ordering::SeqCst);

        if send_rpc && self.is_alive() {
            let _ = self.call(
                brick_id,
                "brick/shutdown",
                json!({}),
                Duration::from_millis(SHUTDOWN_GRACE_MS),
            );
        }

        if let Ok(mut tx_guard) = self.stdin_tx.lock() {
            if let Some(tx) = tx_guard.take() {
                let _ = tx.send(WriterMsg::Close);
            }
        }
        if let Ok(mut writer_guard) = self.writer_thread.lock() {
            if let Some(handle) = writer_guard.take() {
                let _ = handle.join();
            }
        }

        if let Ok(mut child_guard) = self.child.lock() {
            if let Some(mut child) = child_guard.take() {
                let grace_deadline = Instant::now() + Duration::from_millis(100);
                loop {
                    match child.try_wait() {
                        Ok(Some(_)) => break,
                        Ok(None) if Instant::now() < grace_deadline => {
                            thread::sleep(Duration::from_millis(10));
                        }
                        _ => {
                            let _ = child.kill();
                            let _ = child.wait();
                            break;
                        }
                    }
                }
            }
        }

        self.alive.store(false, Ordering::SeqCst);
        if let Ok(mut pending) = self.pending.lock() {
            for (_, tx) in pending.drain() {
                let _ = tx.send(Err(BrickError::Internal(format!(
                    "sidecar '{brick_id}' shut down"
                ))));
            }
        }
    }
}

/// Tier 3 runtime adapter executing native or scripted sidecars over NDJSON JSON-RPC 2.0 stdio.
pub struct SidecarBrickAdapter {
    manifest: BrickManifest,
    brick_dir: PathBuf,
    sidecar: SidecarConfig,
    host: Option<Weak<BrickHost>>,
    bus: Option<Weak<EventCommandBus>>,
    transport: Mutex<Option<Arc<ProcessTransport>>>,
    scoped_ctx: Arc<ScopedCtxState>,
    restart_attempts: Arc<AtomicU32>,
    unloaded: Arc<AtomicBool>,
}

impl SidecarBrickAdapter {
    /// Creates a Tier 3 adapter from a validated manifest and package directory.
    pub fn new(manifest: BrickManifest, brick_dir: impl Into<PathBuf>) -> Result<Self, BrickError> {
        Self::new_with_host(manifest, brick_dir, None)
    }

    /// Creates a Tier 3 adapter wired to a [`BrickHost`] for event emission and async context lookup.
    pub fn new_with_host(
        manifest: BrickManifest,
        brick_dir: impl Into<PathBuf>,
        host: Option<Weak<BrickHost>>,
    ) -> Result<Self, BrickError> {
        manifest.validate()?;
        if manifest.brick.tier != BrickTier::Sidecar {
            return Err(BrickError::InvalidManifest(format!(
                "SidecarBrickAdapter requires tier 'sidecar', got '{:?}'",
                manifest.brick.tier
            )));
        }

        let sidecar = manifest.sidecar.clone().ok_or_else(|| {
            BrickError::InvalidManifest(format!(
                "tier 'sidecar' brick '{}' must declare [sidecar]",
                manifest.brick.id
            ))
        })?;

        let brick_dir = brick_dir.into();
        let cmd_str = sidecar.command.trim();
        if cmd_str.contains('/') || cmd_str.contains('\\') || cmd_str.starts_with('.') {
            let _ = confine_package_path(&brick_dir, cmd_str)?;
        }

        let bus = host
            .as_ref()
            .and_then(Weak::upgrade)
            .map(|h| Arc::downgrade(h.bus()));

        Ok(Self {
            manifest,
            brick_dir,
            sidecar,
            host,
            bus,
            transport: Mutex::new(None),
            scoped_ctx: ScopedCtxState::new(),
            restart_attempts: Arc::new(AtomicU32::new(0)),
            unloaded: Arc::new(AtomicBool::new(false)),
        })
    }

    fn spawn_and_initialize(&self, workspace_root: Option<PathBuf>) -> Result<Arc<ProcessTransport>, BrickError> {
        let bus_weak = self.bus.clone().or_else(|| {
            self.host
                .as_ref()
                .and_then(Weak::upgrade)
                .map(|h| Arc::downgrade(h.bus()))
        });

        let brick_id = self.manifest.brick.id.clone();
        let restart_policy = self.sidecar.restart_policy;
        let restart_attempts = Arc::clone(&self.restart_attempts);
        let unloaded = Arc::clone(&self.unloaded);
        let bus_for_exit = bus_weak.clone();

        let on_unexpected_exit = Arc::new(move || {
            if unloaded.load(Ordering::SeqCst) {
                return;
            }
            if let Some(bus) = bus_for_exit.as_ref().and_then(Weak::upgrade) {
                let _ = bus.publish(
                    "core",
                    "brick:error",
                    json!({
                        "brick_id": brick_id,
                        "error": format!("sidecar '{brick_id}' exited unexpectedly"),
                    }),
                );
            }
            if restart_policy == RestartPolicy::OnFailure {
                restart_attempts.fetch_add(1, Ordering::Relaxed);
            }
        });

        let transport = ProcessTransport::spawn(SpawnConfig {
            manifest: &self.manifest,
            brick_dir: &self.brick_dir,
            sidecar: &self.sidecar,
            workspace_root: workspace_root.as_deref(),
            host: self.host.clone(),
            bus: bus_weak,
            scoped_ctx: Arc::clone(&self.scoped_ctx),
            on_unexpected_exit,
        })?;

        let caps: Vec<&'static str> = self
            .manifest
            .permissions
            .capabilities
            .iter()
            .map(Capability::as_str)
            .collect();
        let ws_str = workspace_root
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());

        let init_timeout = Duration::from_millis(self.sidecar.startup_timeout_ms);
        let init_res = transport.call(
            &self.manifest.brick.id,
            "brick/initialize",
            json!({
                "brick_id": self.manifest.brick.id,
                "workspace_root": ws_str,
                "capabilities": caps,
            }),
            init_timeout,
        );

        match init_res {
            Ok(val) => {
                if let Some(ver) = val.get("protocol_version").and_then(|v| v.as_str()) {
                    if ver != "2.0" {
                        transport.shutdown(&self.manifest.brick.id, false);
                        return Err(BrickError::Internal(format!(
                            "sidecar '{}' returned unsupported protocol_version '{ver}'",
                            self.manifest.brick.id
                        )));
                    }
                }
                Ok(transport)
            }
            Err(err) => {
                transport.shutdown(&self.manifest.brick.id, false);
                Err(err)
            }
        }
    }

    fn active_transport(&self, ctx: &dyn BrickContext) -> Result<Arc<ProcessTransport>, BrickError> {
        let current = {
            let guard = self
                .transport
                .lock()
                .map_err(|_| BrickError::Internal("sidecar transport lock poisoned".into()))?;
            guard.clone()
        };

        if let Some(t) = current {
            if t.is_alive() {
                return Ok(t);
            }
            if self.sidecar.restart_policy == RestartPolicy::OnFailure
                && !self.unloaded.load(Ordering::SeqCst)
                && self.restart_attempts.load(Ordering::Relaxed) <= MAX_AUTO_RESTARTS
            {
                let new_t = self.spawn_and_initialize(ctx.workspace_root())?;
                let mut guard = self
                    .transport
                    .lock()
                    .map_err(|_| BrickError::Internal("sidecar transport lock poisoned".into()))?;
                *guard = Some(Arc::clone(&new_t));
                return Ok(new_t);
            }
        }

        Err(BrickError::Internal(format!(
            "sidecar '{}' process is not running",
            self.manifest.brick.id
        )))
    }

    fn shutdown_internal(&self, send_rpc: bool) {
        self.unloaded.store(true, Ordering::SeqCst);
        let existing = self
            .transport
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        if let Some(transport) = existing {
            transport.shutdown(&self.manifest.brick.id, send_rpc);
        }
    }

    fn call_with_ctx(
        &self,
        ctx: &dyn BrickContext,
        method: &str,
        params: Value,
    ) -> Result<Value, BrickError> {
        let _ctx_guard = ScopedCtxGuard::enter(&self.scoped_ctx, ctx);
        let transport = self.active_transport(ctx)?;
        transport.call(
            &self.manifest.brick.id,
            method,
            params,
            Duration::from_millis(DEFAULT_REQUEST_TIMEOUT_MS),
        )
    }
}

impl Drop for SidecarBrickAdapter {
    fn drop(&mut self) {
        self.shutdown_internal(true);
    }
}

impl BrickExtension for SidecarBrickAdapter {
    fn id(&self) -> &str {
        &self.manifest.brick.id
    }

    fn on_load(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
        ctx.require_capability(Capability::SidecarSpawn)?;
        self.unloaded.store(false, Ordering::SeqCst);
        let _ctx_guard = ScopedCtxGuard::enter(&self.scoped_ctx, ctx);
        let transport = self.spawn_and_initialize(ctx.workspace_root())?;
        let mut guard = self
            .transport
            .lock()
            .map_err(|_| BrickError::Internal("sidecar transport lock poisoned".into()))?;
        *guard = Some(transport);
        Ok(())
    }

    fn on_unload(&self, _ctx: &dyn BrickContext) -> Result<(), BrickError> {
        self.shutdown_internal(true);
        Ok(())
    }

    fn on_event(&self, ctx: &dyn BrickContext, event: &BrickEvent) -> Result<(), BrickError> {
        let _ = self.call_with_ctx(ctx, "brick/on_event", json!({ "event": event }))?;
        Ok(())
    }

    fn on_command(
        &self,
        ctx: &dyn BrickContext,
        command: &str,
        payload: Value,
    ) -> Result<Value, BrickError> {
        self.call_with_ctx(
            ctx,
            "brick/on_command",
            json!({
                "command": command,
                "payload": payload,
            }),
        )
    }

    fn render_slot(
        &self,
        slot: UiSlot,
        ctx: &dyn BrickContext,
    ) -> Result<Option<HtmlFragment>, BrickError> {
        let res = self.call_with_ctx(ctx, "brick/render_slot", json!({ "slot": slot }))?;
        let html = res
            .get("html")
            .and_then(|v| {
                if v.is_null() {
                    Some(None)
                } else {
                    v.as_str().map(|s| Some(s.to_string()))
                }
            })
            .ok_or_else(|| {
                BrickError::Internal(format!(
                    "sidecar '{}' brick/render_slot result must contain 'html' string or null",
                    self.manifest.brick.id
                ))
            })?;
        Ok(html.map(HtmlFragment::new))
    }
}

fn spawn_stdin_writer(
    brick_id: String,
    mut stdin: std::process::ChildStdin,
    rx: mpsc::Receiver<WriterMsg>,
) -> JoinHandle<()> {
    thread::Builder::new()
        .name(format!("sidecar-stdin-{brick_id}"))
        .spawn(move || {
            while let Ok(msg) = rx.recv() {
                let WriterMsg::Line(line) = msg else {
                    break;
                };
                if stdin.write_all(line.as_bytes()).is_err()
                    || stdin.write_all(b"\n").is_err()
                    || stdin.flush().is_err()
                {
                    break;
                }
            }
        })
        .expect("failed to spawn sidecar stdin writer thread")
}

fn spawn_stderr_reader(
    brick_id: String,
    stderr: std::process::ChildStderr,
    bus: Option<Weak<EventCommandBus>>,
    shutting_down: Arc<AtomicBool>,
) {
    let _ = thread::Builder::new()
        .name(format!("sidecar-stderr-{brick_id}"))
        .spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() || shutting_down.load(Ordering::SeqCst) {
                            continue;
                        }
                        if let Some(bus) = bus.as_ref().and_then(Weak::upgrade) {
                            let _ = bus.publish(
                                "core",
                                "brick:error",
                                json!({
                                    "brick_id": brick_id,
                                    "stream": "stderr",
                                    "error": trimmed,
                                }),
                            );
                        }
                    }
                }
            }
        });
}

fn spawn_stdout_reader(cfg: StdoutReaderConfig) {
    let brick_id = cfg.brick_id;
    let stdout = cfg.stdout;
    let stdin_tx = cfg.stdin_tx;
    let pending = cfg.pending;
    let shutting_down = cfg.shutting_down;
    let alive = cfg.alive;
    let host = cfg.host;
    let bus = cfg.bus;
    let scoped_ctx = cfg.scoped_ctx;
    let on_unexpected_exit = cfg.on_unexpected_exit;

    const MAX_NOTIFICATION_QUEUE: usize = 1024;
    type NotificationQueue =
        Arc<(Mutex<(std::collections::VecDeque<Value>, bool)>, std::sync::Condvar)>;
    let notif_queue: NotificationQueue =
        Arc::new((Mutex::new((std::collections::VecDeque::new(), false)), std::sync::Condvar::new()));

    let notif_queue_worker = Arc::clone(&notif_queue);
    let brick_id_worker = brick_id.clone();
    let host_worker = host.clone();
    let bus_worker = bus.clone();
    let scoped_worker = Arc::clone(&scoped_ctx);
    let _ = thread::Builder::new()
        .name(format!("sidecar-notif-{brick_id}"))
        .spawn(move || {
            let (lock, cvar) = &*notif_queue_worker;
            loop {
                let msg = {
                    let mut guard = match lock.lock() {
                        Ok(g) => g,
                        Err(_) => break,
                    };
                    while guard.0.is_empty() && !guard.1 {
                        guard = match cvar.wait(guard) {
                            Ok(g) => g,
                            Err(_) => return,
                        };
                    }
                    if let Some(m) = guard.0.pop_front() {
                        m
                    } else if guard.1 {
                        break;
                    } else {
                        continue;
                    }
                };
                handle_sidecar_notification(
                    &brick_id_worker,
                    msg,
                    host_worker.as_ref(),
                    bus_worker.as_ref(),
                    &scoped_worker,
                );
            }
        });

    let _ = thread::Builder::new()
        .name(format!("sidecar-stdout-{brick_id}"))
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = match std::str::from_utf8(&buf) {
                            Ok(s) => s,
                            Err(err) => {
                                if !shutting_down.load(Ordering::SeqCst) {
                                    if let Some(bus) = bus.as_ref().and_then(Weak::upgrade) {
                                        let _ = bus.publish(
                                            "core",
                                            "brick:error",
                                            json!({
                                                "brick_id": brick_id,
                                                "error": format!("non-UTF-8 line from sidecar: {err}"),
                                            }),
                                        );
                                    }
                                }
                                continue;
                            }
                        };
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        let msg: Value = match serde_json::from_str(trimmed) {
                            Ok(val) => val,
                            Err(err) => {
                                if !shutting_down.load(Ordering::SeqCst) {
                                    if let Some(bus) = bus.as_ref().and_then(Weak::upgrade) {
                                        let _ = bus.publish(
                                            "core",
                                            "brick:error",
                                            json!({
                                                "brick_id": brick_id,
                                                "error": format!("invalid NDJSON from sidecar: {err}"),
                                            }),
                                        );
                                    }
                                }
                                continue;
                            }
                        };

                        if msg.get("method").and_then(|v| v.as_str()).is_some() {
                            let has_id = msg.get("id").is_some_and(|v| !v.is_null());
                            if has_id {
                                let brick_id_c = brick_id.clone();
                                let stdin_tx_c = stdin_tx.clone();
                                let host_c = host.clone();
                                let scoped_c = Arc::clone(&scoped_ctx);
                                thread::spawn(move || {
                                    handle_sidecar_request(
                                        &brick_id_c,
                                        msg,
                                        &stdin_tx_c,
                                        host_c.as_ref(),
                                        &scoped_c,
                                    );
                                });
                            } else {
                                let (lock, cvar) = &*notif_queue;
                                let mut overflowed = false;
                                if let Ok(mut guard) = lock.lock() {
                                    if guard.0.len() >= MAX_NOTIFICATION_QUEUE {
                                        guard.0.pop_front();
                                        overflowed = true;
                                    }
                                    guard.0.push_back(msg);
                                    cvar.notify_one();
                                }
                                if overflowed {
                                    if let Some(bus) = bus.as_ref().and_then(Weak::upgrade) {
                                        let _ = bus.publish(
                                            "core",
                                            "brick:error",
                                            json!({
                                                "brick_id": brick_id,
                                                "error": "sidecar notification queue overflow (1024); dropped oldest",
                                            }),
                                        );
                                    }
                                }
                            }
                        } else if let Some(id) = msg.get("id").and_then(|v| v.as_u64()) {
                            let resp_tx = pending
                                .lock()
                                .ok()
                                .and_then(|mut map| map.remove(&id));
                            if let Some(tx) = resp_tx {
                                let res = parse_jsonrpc_response(&msg);
                                let _ = tx.send(res);
                            }
                        }
                    }
                }
            }

            {
                let (lock, cvar) = &*notif_queue;
                if let Ok(mut guard) = lock.lock() {
                    guard.1 = true;
                    cvar.notify_one();
                }
            }

            alive.store(false, Ordering::SeqCst);
            if let Ok(mut map) = pending.lock() {
                for (_, tx) in map.drain() {
                    let _ = tx.send(Err(BrickError::Internal(format!(
                        "sidecar '{brick_id}' closed stdout unexpectedly"
                    ))));
                }
            }
            if !shutting_down.load(Ordering::SeqCst) {
                on_unexpected_exit();
            }
        });
}

fn parse_jsonrpc_response(msg: &Value) -> Result<Value, BrickError> {
    if let Some(err) = msg.get("error").filter(|v| !v.is_null()) {
        let code = err
            .get("code")
            .and_then(|v| v.as_i64())
            .unwrap_or(JSONRPC_INTERNAL_ERROR);
        let message = err
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown sidecar error");
        return Err(BrickError::Internal(format!(
            "sidecar error ({code}): {message}"
        )));
    }
    if let Some(result) = msg.get("result") {
        return Ok(result.clone());
    }
    Err(BrickError::Internal(
        "malformed JSON-RPC response missing 'result' and 'error'".into(),
    ))
}

fn handle_sidecar_notification(
    brick_id: &str,
    msg: Value,
    host: Option<&Weak<BrickHost>>,
    bus: Option<&Weak<crate::bus::EventCommandBus>>,
    scoped_ctx: &Arc<ScopedCtxState>,
) {
    let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    match method {
        "brick/event" => {
            let Some(topic) = params.get("topic").and_then(|v| v.as_str()) else {
                if let Some(bus) = bus.and_then(Weak::upgrade) {
                    let _ = bus.publish(
                        "core",
                        "brick:error",
                        json!({
                            "brick_id": brick_id,
                            "error": "brick/event notification missing 'topic'",
                        }),
                    );
                }
                return;
            };
            let payload = params.get("payload").cloned().unwrap_or(Value::Null);
            let res = resolve_context(brick_id, host, scoped_ctx)
                .and_then(|ctx| ctx.as_ctx().emit_event(topic, payload));
            if let Err(err) = res {
                if let Some(bus) = bus.and_then(Weak::upgrade) {
                    let _ = bus.publish(
                        "core",
                        "brick:error",
                        json!({
                            "brick_id": brick_id,
                            "error": err.to_string(),
                        }),
                    );
                }
            }
        }
        "brick/log" => {
            let message = params
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if let Some(bus) = bus.and_then(Weak::upgrade) {
                let _ = bus.publish(
                    brick_id,
                    "brick:log",
                    json!({
                        "brick_id": brick_id,
                        "message": message,
                    }),
                );
            }
        }
        other => {
            if let Some(bus) = bus.and_then(Weak::upgrade) {
                let _ = bus.publish(
                    "core",
                    "brick:error",
                    json!({
                        "brick_id": brick_id,
                        "error": format!("unknown sidecar notification method '{other}'"),
                    }),
                );
            }
        }
    }
}

fn resolve_context(
    brick_id: &str,
    host: Option<&Weak<BrickHost>>,
    scoped_ctx: &Arc<ScopedCtxState>,
) -> Result<ContextHandle, BrickError> {
    if let Some(arc_ctx) = host
        .and_then(Weak::upgrade)
        .and_then(|h| h.brick_context(brick_id))
    {
        return Ok(ContextHandle::Arc(arc_ctx));
    }
    if let Some(scoped) = ScopedCtxRef::acquire(scoped_ctx) {
        return Ok(ContextHandle::Scoped(scoped));
    }
    Err(BrickError::Internal(format!(
        "no active BrickContext available for sidecar '{brick_id}'"
    )))
}

fn handle_sidecar_request(
    brick_id: &str,
    msg: Value,
    stdin_tx: &mpsc::Sender<WriterMsg>,
    host: Option<&Weak<BrickHost>>,
    scoped_ctx: &Arc<ScopedCtxState>,
) {
    let req_id = msg.get("id").cloned().filter(|v| !v.is_null());
    let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

    let outcome = (|| -> Result<Value, (i64, String)> {
        let ctx_handle = resolve_context(brick_id, host, scoped_ctx)
            .map_err(|err| map_brick_error(&err))?;
        dispatch_host_method(ctx_handle.as_ctx(), method, params)
    })();

    if let Some(id) = req_id {
        let response = match outcome {
            Ok(result) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": result,
            }),
            Err((code, message)) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": code,
                    "message": message,
                },
            }),
        };
        if let Ok(line) = serde_json::to_string(&response) {
            let _ = stdin_tx.send(WriterMsg::Line(line));
        }
    }
}

fn dispatch_host_method(
    ctx: &dyn BrickContext,
    method: &str,
    params: Value,
) -> Result<Value, (i64, String)> {
    match method {
        "bus/subscribe" => {
            let pattern = require_str_param(&params, "topic_pattern")?;
            let sub_id = ctx.subscribe(pattern).map_err(|e| map_brick_error(&e))?;
            Ok(json!({ "subscription_id": sub_id.as_u64() }))
        }
        "bus/emit_event" => {
            let topic = require_str_param(&params, "topic")?;
            let payload = params.get("payload").cloned().unwrap_or(Value::Null);
            ctx.emit_event(topic, payload)
                .map_err(|e| map_brick_error(&e))?;
            Ok(Value::Null)
        }
        "bus/register_command" => {
            let command = require_str_param(&params, "command")?;
            ctx.register_command(command)
                .map_err(|e| map_brick_error(&e))?;
            Ok(Value::Null)
        }
        "bus/dispatch_command" => {
            let command = require_str_param(&params, "command")?;
            let payload = params.get("payload").cloned().unwrap_or(Value::Null);
            ctx.dispatch_command(command, payload)
                .map_err(|e| map_brick_error(&e))
        }
        "command/progress" => {
            ctx.emit_event("command:progress", params)
                .map_err(|e| map_brick_error(&e))?;
            Ok(Value::Null)
        }
        "command/complete" => {
            ctx.emit_event("command:completed", params)
                .map_err(|e| map_brick_error(&e))?;
            Ok(Value::Null)
        }
        "buffer/read_active" => {
            let snap = ctx.read_active_buffer().map_err(|e| map_brick_error(&e))?;
            serde_json::to_value(snap).map_err(|e| (JSONRPC_INTERNAL_ERROR, e.to_string()))
        }
        "buffer/read" => {
            let id = params
                .get("buffer_id")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| {
                    (
                        JSONRPC_INVALID_PARAMS,
                        "missing or invalid integer param 'buffer_id'".to_string(),
                    )
                })?;
            let snap = ctx
                .read_buffer(BufferId::new(id))
                .map_err(|e| map_brick_error(&e))?;
            serde_json::to_value(snap).map_err(|e| (JSONRPC_INTERNAL_ERROR, e.to_string()))
        }
        "fs/list_dir" => {
            let path = require_str_param(&params, "path")?;
            let entries = ctx.fs_list_dir(path).map_err(|e| map_brick_error(&e))?;
            serde_json::to_value(entries).map_err(|e| (JSONRPC_INTERNAL_ERROR, e.to_string()))
        }
        "fs/read_file" => {
            let path = require_str_param(&params, "path")?;
            let content = ctx.fs_read_file(path).map_err(|e| map_brick_error(&e))?;
            Ok(json!({ "content": content }))
        }
        "ui/request_slot_refresh" => {
            let slot: UiSlot = parse_param(&params, "slot")?;
            ctx.request_slot_refresh(slot)
                .map_err(|e| map_brick_error(&e))?;
            Ok(Value::Null)
        }
        _ => Err((
            JSONRPC_METHOD_NOT_FOUND,
            format!("unknown host RPC method '{method}'"),
        )),
    }
}

fn require_str_param<'a>(params: &'a Value, key: &str) -> Result<&'a str, (i64, String)> {
    params
        .get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| (JSONRPC_INVALID_PARAMS, format!("missing string param '{key}'")))
}

fn parse_param<T: DeserializeOwned>(params: &Value, key: &str) -> Result<T, (i64, String)> {
    let val = params
        .get(key)
        .cloned()
        .ok_or_else(|| (JSONRPC_INVALID_PARAMS, format!("missing param '{key}'")))?;
    serde_json::from_value(val).map_err(|e| {
        (
            JSONRPC_INVALID_PARAMS,
            format!("invalid param '{key}': {e}"),
        )
    })
}

fn map_brick_error(err: &BrickError) -> (i64, String) {
    let code = match err {
        BrickError::PermissionDenied { .. } => JSONRPC_PERMISSION_DENIED,
        BrickError::InvalidInput(_) | BrickError::InvalidUtf8Boundary { .. } => {
            JSONRPC_INVALID_PARAMS
        }
        BrickError::NotFound(_) => JSONRPC_NOT_FOUND,
        _ => JSONRPC_INTERNAL_ERROR,
    };
    (code, err.to_string())
}
