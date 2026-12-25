//! Tier 2 WASM Brick runtime adapter powered by `wasmi` with fuel metering, memory limits, and capability gating.

use crate::bus::EventCommandBus;
use crate::loader::confine_package_path;
use brick_sdk::wasm::{
    pack_ptr_len, unpack_ptr_len, GuestCommandResponse, GuestRenderResponse, GuestStatusResponse,
    HostErrorPayload, HostResponse,
};
use std::sync::Arc;
use brick_sdk::{
    BrickContext, BrickError, BrickEvent, BrickExtension, BrickManifest, BrickTier, BufferId,
    TextEdit, UiSlot, DEFAULT_WASM_ENTRY, DEFAULT_WASM_FUEL_LIMIT,
    DEFAULT_WASM_MEMORY_LIMIT_BYTES,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::json;
use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, Weak};
use std::thread::ThreadId;
use wasmi::core::Trap;
use wasmi::{
    Caller, Config, Engine, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder,
    TypedFunc,
};

const MAX_REENTRANT_DRAIN: usize = 64;
const MAX_PENDING_EVENTS: usize = 1024;

struct WasmStoreState {
    limits: StoreLimits,
    active_ctx: Option<Arc<dyn BrickContext>>,
}

impl WasmStoreState {
    fn new(memory_limit_bytes: usize) -> Self {
        let limits = StoreLimitsBuilder::new()
            .memory_size(memory_limit_bytes)
            .build();
        Self {
            limits,
            active_ctx: None,
        }
    }

    fn ctx(&self) -> Result<&dyn BrickContext, BrickError> {
        self.active_ctx
            .as_deref()
            .ok_or_else(|| BrickError::Internal("host import invoked without active BrickContext".into()))
    }
}

struct WasmInstanceState {
    store: Store<WasmStoreState>,
    memory: Memory,
    brick_alloc: TypedFunc<i32, i32>,
    brick_dealloc: Option<TypedFunc<(i32, i32), ()>>,
    brick_on_load: TypedFunc<(), i64>,
    brick_on_unload: Option<TypedFunc<(), i64>>,
    brick_on_event: Option<TypedFunc<(i32, i32), i64>>,
    brick_on_command: Option<TypedFunc<(i32, i32, i32, i32), i64>>,
    brick_render_slot: TypedFunc<(i32, i32), i64>,
}

struct ActiveThreadGuard<'a> {
    active_thread: &'a Mutex<Option<ThreadId>>,
}

impl Drop for ActiveThreadGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.active_thread.lock() {
            *guard = None;
        }
    }
}

/// Tier 2 runtime adapter executing sandboxed `.wasm` Bricks under fuel and memory limits.
pub struct WasmBrickAdapter {
    manifest: BrickManifest,
    fuel_limit: u64,
    bus: Option<Weak<EventCommandBus>>,
    state: Mutex<WasmInstanceState>,
    active_thread: Mutex<Option<ThreadId>>,
    pending_events: Mutex<VecDeque<BrickEvent>>,
}

impl WasmBrickAdapter {
    /// Loads and instantiates a Tier 2 WASM Brick from `brick_dir`.
    pub fn new(manifest: BrickManifest, brick_dir: impl Into<PathBuf>) -> Result<Self, BrickError> {
        Self::new_with_bus(manifest, brick_dir, None)
    }

    /// Loads and instantiates a Tier 2 WASM Brick with an optional Event Bus reference for trap reporting.
    pub fn new_with_bus(
        manifest: BrickManifest,
        brick_dir: impl Into<PathBuf>,
        bus: Option<Weak<EventCommandBus>>,
    ) -> Result<Self, BrickError> {
        manifest.validate()?;
        if manifest.brick.tier != BrickTier::Wasm {
            return Err(BrickError::InvalidManifest(format!(
                "WasmBrickAdapter requires tier 'wasm', got '{:?}'",
                manifest.brick.tier
            )));
        }

        let brick_dir = brick_dir.into();
        let (entry_rel, memory_limit_bytes, fuel_limit) = match &manifest.wasm {
            Some(cfg) => (cfg.entry.as_str(), cfg.memory_limit_bytes, cfg.fuel_limit),
            None => (
                DEFAULT_WASM_ENTRY,
                DEFAULT_WASM_MEMORY_LIMIT_BYTES,
                DEFAULT_WASM_FUEL_LIMIT,
            ),
        };

        let wasm_path = confine_package_path(&brick_dir, entry_rel)?;
        let wasm_bytes = fs::read(&wasm_path).map_err(|err| {
            BrickError::InvalidManifest(format!(
                "failed to read WASM binary '{}': {err}",
                wasm_path.display()
            ))
        })?;

        let memory_limit = usize::try_from(memory_limit_bytes).unwrap_or(usize::MAX);

        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);

        let module = Module::new(&engine, &wasm_bytes[..]).map_err(|err| {
            BrickError::InvalidManifest(format!(
                "invalid WASM module '{}': {err}",
                wasm_path.display()
            ))
        })?;

        let mut store = Store::new(&engine, WasmStoreState::new(memory_limit));
        store.limiter(|state| &mut state.limits);
        replenish_fuel(&mut store, fuel_limit)?;

        let mut linker = Linker::new(&engine);
        register_host_imports(&mut linker)?;

        let instance = linker
            .instantiate(&mut store, &module)
            .map_err(|err| {
                BrickError::Internal(format!(
                    "failed to instantiate WASM brick '{}': {err}",
                    manifest.brick.id
                ))
            })?
            .start(&mut store)
            .map_err(|err| {
                BrickError::Internal(format!(
                    "failed to start WASM brick '{}': {err}",
                    manifest.brick.id
                ))
            })?;

        let memory = instance.get_memory(&store, "memory").ok_or_else(|| {
            BrickError::InvalidManifest(format!(
                "WASM brick '{}' must export 'memory'",
                manifest.brick.id
            ))
        })?;
        let brick_alloc = instance
            .get_typed_func::<i32, i32>(&store, "brick_alloc")
            .map_err(|err| {
                BrickError::InvalidManifest(format!(
                    "WASM brick '{}' missing or invalid 'brick_alloc': {err}",
                    manifest.brick.id
                ))
            })?;
        let brick_dealloc = instance
            .get_typed_func::<(i32, i32), ()>(&store, "brick_dealloc")
            .ok();
        let brick_on_load = instance
            .get_typed_func::<(), i64>(&store, "brick_on_load")
            .map_err(|err| {
                BrickError::InvalidManifest(format!(
                    "WASM brick '{}' missing or invalid 'brick_on_load': {err}",
                    manifest.brick.id
                ))
            })?;
        let brick_render_slot = instance
            .get_typed_func::<(i32, i32), i64>(&store, "brick_render_slot")
            .map_err(|err| {
                BrickError::InvalidManifest(format!(
                    "WASM brick '{}' missing or invalid 'brick_render_slot': {err}",
                    manifest.brick.id
                ))
            })?;
        let brick_on_unload = instance
            .get_typed_func::<(), i64>(&store, "brick_on_unload")
            .ok();
        let brick_on_event = instance
            .get_typed_func::<(i32, i32), i64>(&store, "brick_on_event")
            .ok();
        let brick_on_command = instance
            .get_typed_func::<(i32, i32, i32, i32), i64>(&store, "brick_on_command")
            .ok();

        Ok(Self {
            manifest,
            fuel_limit,
            bus,
            state: Mutex::new(WasmInstanceState {
                store,
                memory,
                brick_alloc,
                brick_dealloc,
                brick_on_load,
                brick_on_unload,
                brick_on_event,
                brick_on_command,
                brick_render_slot,
            }),
            active_thread: Mutex::new(None),
            pending_events: Mutex::new(VecDeque::new()),
        })
    }

    fn is_reentrant_on_current_thread(&self) -> bool {
        let current = std::thread::current().id();
        self.active_thread
            .lock()
            .map(|guard| *guard == Some(current))
            .unwrap_or(false)
    }

    fn with_instance<R>(
        &self,
        ctx: &dyn BrickContext,
        f: impl FnOnce(&mut WasmInstanceState) -> Result<R, BrickError>,
    ) -> Result<R, BrickError> {
        let current = std::thread::current().id();
        if self.is_reentrant_on_current_thread() {
            return Err(BrickError::Internal(format!(
                "re-entrant synchronous WASM call into '{}' is not allowed",
                self.manifest.brick.id
            )));
        }

        let mut guard = self
            .state
            .lock()
            .map_err(|_| BrickError::Internal("WASM instance mutex poisoned".into()))?;
        {
            let mut thread_guard = self
                .active_thread
                .lock()
                .map_err(|_| BrickError::Internal("WASM thread tracker mutex poisoned".into()))?;
            *thread_guard = Some(current);
        }
        let _thread_reset = ActiveThreadGuard {
            active_thread: &self.active_thread,
        };

        replenish_fuel(&mut guard.store, self.fuel_limit)?;

        let result = {
            struct StateCtxGuard<'a>(&'a mut WasmInstanceState);
            impl Drop for StateCtxGuard<'_> {
                fn drop(&mut self) {
                    self.0.store.data_mut().active_ctx = None;
                }
            }
            guard.store.data_mut().active_ctx = ctx.clone_arc();
            let state_guard = StateCtxGuard(&mut guard);
            f(state_guard.0)
        };

        drop(_thread_reset);
        drop(guard);

        if let Err(err) = &result {
            self.emit_error_if_trap(err);
        }

        result
    }

    fn drain_pending_events(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
        for _ in 0..MAX_REENTRANT_DRAIN {
            let next_event = {
                let mut queue = self
                    .pending_events
                    .lock()
                    .map_err(|_| BrickError::Internal("pending_events mutex poisoned".into()))?;
                queue.pop_front()
            };
            let Some(event) = next_event else {
                return Ok(());
            };
            self.deliver_event_direct(ctx, &event)?;
        }
        Err(BrickError::EventLoopLimitExceeded {
            max_depth: MAX_REENTRANT_DRAIN,
        })
    }

    fn deliver_event_direct(
        &self,
        ctx: &dyn BrickContext,
        event: &BrickEvent,
    ) -> Result<(), BrickError> {
        let event_bytes = serde_json::to_vec(event)
            .map_err(|err| BrickError::InvalidInput(format!("failed to serialize event: {err}")))?;

        self.with_instance(ctx, |inst| {
            let Some(func) = inst.brick_on_event else {
                return Ok(());
            };
            let (ptr, len) = write_guest_arg(inst, &event_bytes)?;
            let packed = func
                .call(&mut inst.store, (ptr, len))
                .map_err(|trap| self.trap_error("brick_on_event", trap));
            dealloc_guest_arg(inst, ptr, len);
            let packed = packed?;
            let resp: GuestStatusResponse = read_guest_response(inst, packed)?;
            match resp {
                GuestStatusResponse::Ok { ok: true } => Ok(()),
                GuestStatusResponse::Ok { ok: false } => Err(BrickError::Internal(
                    "brick_on_event returned ok=false".into(),
                )),
                GuestStatusResponse::Err { error } => Err(BrickError::Internal(error)),
            }
        })
    }

    fn trap_error(&self, export_name: &str, err: Trap) -> BrickError {
        BrickError::Internal(format!(
            "WASM trap in '{}' ({export_name}): {err}",
            self.manifest.brick.id
        ))
    }

    fn emit_error_if_trap(&self, err: &BrickError) {
        if let BrickError::Internal(msg) = err {
            if msg.starts_with("WASM trap in ") {
                if let Some(bus) = self.bus.as_ref().and_then(Weak::upgrade) {
                    let _ = bus.publish(
                        "core",
                        "brick:error",
                        json!({
                            "brick_id": self.manifest.brick.id,
                            "error": msg,
                        }),
                    );
                }
            }
        }
    }
}

impl BrickExtension for WasmBrickAdapter {
    fn id(&self) -> &str {
        &self.manifest.brick.id
    }

    fn on_load(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
        self.with_instance(ctx, |inst| {
            let packed = inst
                .brick_on_load
                .call(&mut inst.store, ())
                .map_err(|trap| self.trap_error("brick_on_load", trap))?;
            let resp: GuestStatusResponse = read_guest_response(inst, packed)?;
            match resp {
                GuestStatusResponse::Ok { ok: true } => Ok(()),
                GuestStatusResponse::Ok { ok: false } => {
                    Err(BrickError::Internal("brick_on_load returned ok=false".into()))
                }
                GuestStatusResponse::Err { error } => Err(BrickError::Internal(error)),
            }
        })?;
        self.drain_pending_events(ctx)
    }

    fn on_unload(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
        let res = self.with_instance(ctx, |inst| {
            let Some(func) = inst.brick_on_unload else {
                return Ok(());
            };
            let packed = func
                .call(&mut inst.store, ())
                .map_err(|trap| self.trap_error("brick_on_unload", trap))?;
            let resp: GuestStatusResponse = read_guest_response(inst, packed)?;
            match resp {
                GuestStatusResponse::Ok { ok: true } => Ok(()),
                GuestStatusResponse::Ok { ok: false } => Err(BrickError::Internal(
                    "brick_on_unload returned ok=false".into(),
                )),
                GuestStatusResponse::Err { error } => Err(BrickError::Internal(error)),
            }
        });
        if let Ok(mut queue) = self.pending_events.lock() {
            queue.clear();
        }
        res
    }

    fn on_event(&self, ctx: &dyn BrickContext, event: &BrickEvent) -> Result<(), BrickError> {
        if self.is_reentrant_on_current_thread() {
            let mut queue = self
                .pending_events
                .lock()
                .map_err(|_| BrickError::Internal("pending_events mutex poisoned".into()))?;
            if queue.len() >= MAX_PENDING_EVENTS {
                return Err(BrickError::EventLoopLimitExceeded {
                    max_depth: MAX_PENDING_EVENTS,
                });
            }
            queue.push_back(event.clone());
            return Ok(());
        }

        self.deliver_event_direct(ctx, event)?;
        self.drain_pending_events(ctx)
    }

    fn on_command(
        &self,
        ctx: &dyn BrickContext,
        command: &str,
        payload: serde_json::Value,
    ) -> Result<serde_json::Value, BrickError> {
        let payload_bytes = serde_json::to_vec(&payload).map_err(|err| {
            BrickError::InvalidInput(format!("failed to serialize command payload: {err}"))
        })?;

        let value = self.with_instance(ctx, |inst| {
            let Some(func) = inst.brick_on_command else {
                return Err(BrickError::NotFound(format!(
                    "command '{command}' not handled by '{}'",
                    self.manifest.brick.id
                )));
            };
            let (cmd_ptr, cmd_len) = write_guest_arg(inst, command.as_bytes())?;
            let (payload_ptr, payload_len) = match write_guest_arg(inst, &payload_bytes) {
                Ok(pair) => pair,
                Err(err) => {
                    dealloc_guest_arg(inst, cmd_ptr, cmd_len);
                    return Err(err);
                }
            };
            let packed = func
                .call(&mut inst.store, (cmd_ptr, cmd_len, payload_ptr, payload_len))
                .map_err(|trap| self.trap_error("brick_on_command", trap));
            dealloc_guest_arg(inst, cmd_ptr, cmd_len);
            dealloc_guest_arg(inst, payload_ptr, payload_len);
            let packed = packed?;
            let resp: GuestCommandResponse = read_guest_response(inst, packed)?;
            match resp {
                GuestCommandResponse::Value { value } => Ok(value),
                GuestCommandResponse::Err { error } => Err(BrickError::Internal(error)),
            }
        })?;
        self.drain_pending_events(ctx)?;
        Ok(value)
    }

    fn render_slot(
        &self,
        slot: UiSlot,
        ctx: &dyn BrickContext,
    ) -> Result<Option<brick_sdk::HtmlFragment>, BrickError> {
        let slot_bytes = serde_json::to_vec(&slot)
            .map_err(|err| BrickError::InvalidInput(format!("failed to serialize UiSlot: {err}")))?;

        let html_opt = self.with_instance(ctx, |inst| {
            let (ptr, len) = write_guest_arg(inst, &slot_bytes)?;
            let packed = inst
                .brick_render_slot
                .call(&mut inst.store, (ptr, len))
                .map_err(|trap| self.trap_error("brick_render_slot", trap));
            dealloc_guest_arg(inst, ptr, len);
            let packed = packed?;
            let resp: GuestRenderResponse = read_guest_response(inst, packed)?;
            match resp {
                GuestRenderResponse::Html { html } => Ok(html),
                GuestRenderResponse::Err { error } => Err(BrickError::Internal(error)),
            }
        })?;
        self.drain_pending_events(ctx)?;
        Ok(html_opt.map(brick_sdk::HtmlFragment::new))
    }
}

fn replenish_fuel(store: &mut Store<WasmStoreState>, fuel_limit: u64) -> Result<(), BrickError> {
    let remaining = store.consume_fuel(0).unwrap_or(0);
    if remaining < fuel_limit {
        store
            .add_fuel(fuel_limit - remaining)
            .map_err(|err| BrickError::Internal(format!("failed to add WASM fuel: {err}")))?;
    }
    Ok(())
}

fn write_guest_arg(inst: &mut WasmInstanceState, bytes: &[u8]) -> Result<(i32, i32), BrickError> {
    if bytes.is_empty() {
        return Ok((0, 0));
    }
    let len = i32::try_from(bytes.len())
        .map_err(|_| BrickError::InvalidInput("WASM argument exceeds i32::MAX bytes".into()))?;
    let ptr = inst
        .brick_alloc
        .call(&mut inst.store, len)
        .map_err(|err| BrickError::Internal(format!("brick_alloc trapped: {err}")))?;
    if ptr == 0 {
        return Err(BrickError::Internal(
            "guest brick_alloc returned null pointer".into(),
        ));
    }
    inst.memory
        .write(&mut inst.store, ptr as u32 as usize, bytes)
        .map_err(|err| BrickError::Internal(format!("failed writing guest argument: {err}")))?;
    Ok((ptr, len))
}

fn dealloc_guest_arg(inst: &mut WasmInstanceState, ptr: i32, len: i32) {
    if ptr == 0 || len <= 0 {
        return;
    }
    if let Some(dealloc) = inst.brick_dealloc {
        let _ = dealloc.call(&mut inst.store, (ptr, len));
    }
}

fn read_guest_response<T: DeserializeOwned>(
    inst: &mut WasmInstanceState,
    packed: i64,
) -> Result<T, BrickError> {
    if packed == 0 {
        return Err(BrickError::Internal(
            "WASM guest returned null response pointer".into(),
        ));
    }
    let (ptr, len) = unpack_ptr_len(packed);
    if ptr == 0 || len <= 0 {
        return Err(BrickError::Internal(format!(
            "WASM guest returned invalid pointer/length ({ptr}, {len})"
        )));
    }
    let mut buf = vec![0u8; len as usize];
    let read_res = inst.memory.read(&inst.store, ptr as u32 as usize, &mut buf);
    dealloc_guest_arg(inst, ptr, len);
    read_res.map_err(|err| {
        BrickError::Internal(format!("failed reading WASM guest response: {err}"))
    })?;
    serde_json::from_slice(&buf).map_err(|err| {
        BrickError::Internal(format!("invalid JSON from WASM guest export: {err}"))
    })
}

fn read_guest_str_from_caller(
    caller: &Caller<'_, WasmStoreState>,
    ptr: i32,
    len: i32,
) -> Result<String, BrickError> {
    if len < 0 || (len > 0 && ptr == 0) {
        return Err(BrickError::InvalidInput(
            "invalid guest pointer/length argument".into(),
        ));
    }
    if len == 0 {
        return Ok(String::new());
    }
    let memory = caller
        .get_export("memory")
        .and_then(|ext| ext.into_memory())
        .ok_or_else(|| BrickError::Internal("WASM module missing 'memory' export".into()))?;
    let mut buf = vec![0u8; len as usize];
    memory.read(caller, ptr as u32 as usize, &mut buf).map_err(|err| {
        BrickError::InvalidInput(format!("guest memory read out of bounds: {err}"))
    })?;
    String::from_utf8(buf).map_err(|err| {
        BrickError::InvalidInput(format!("guest memory slice is not valid UTF-8: {err}"))
    })
}

fn encode_host_result<T: Serialize>(
    caller: &mut Caller<'_, WasmStoreState>,
    result: Result<T, BrickError>,
) -> Result<i64, Trap> {
    let envelope = match result {
        Ok(ok) => HostResponse::Ok { ok },
        Err(err) => HostResponse::Err {
            error: HostErrorPayload::from_brick_error(&err),
        },
    };
    let bytes = match serde_json::to_vec(&envelope) {
        Ok(bytes) => bytes,
        Err(_) => return Ok(0),
    };
    let Ok(len) = i32::try_from(bytes.len()) else {
        return Ok(0);
    };

    let alloc_fn = caller
        .get_export("brick_alloc")
        .and_then(|ext| ext.into_func())
        .and_then(|func| func.typed::<i32, i32>(&*caller).ok());
    let Some(alloc_fn) = alloc_fn else {
        return Ok(0);
    };
    let ptr = alloc_fn.call(&mut *caller, len)?;
    if ptr == 0 {
        return Ok(0);
    }

    let memory = caller
        .get_export("memory")
        .and_then(|ext| ext.into_memory());
    let Some(memory) = memory else {
        return Ok(0);
    };
    if memory
        .write(&mut *caller, ptr as u32 as usize, &bytes)
        .is_err()
    {
        return Ok(0);
    }
    Ok(pack_ptr_len(ptr, len))
}

fn parse_json_arg<T: DeserializeOwned>(raw: &str, label: &str) -> Result<T, BrickError> {
    if raw.trim().is_empty() {
        return serde_json::from_str("null")
            .map_err(|err| BrickError::InvalidInput(format!("invalid {label} JSON: {err}")));
    }
    serde_json::from_str(raw)
        .map_err(|err| BrickError::InvalidInput(format!("invalid {label} JSON: {err}")))
}

fn register_host_imports(linker: &mut Linker<WasmStoreState>) -> Result<(), BrickError> {
    linker
        .func_wrap(
            "brick",
            "host_subscribe",
            |mut caller: Caller<'_, WasmStoreState>, pat_ptr: i32, pat_len: i32| -> Result<i64, Trap> {
                let res = (|| {
                    let pattern = read_guest_str_from_caller(&caller, pat_ptr, pat_len)?;
                    caller.data().ctx()?.subscribe(&pattern)
                })();
                encode_host_result(&mut caller, res)
            },
        )
        .map_err(linker_err)?;

    linker
        .func_wrap(
            "brick",
            "host_emit_event",
            |mut caller: Caller<'_, WasmStoreState>,
             topic_ptr: i32,
             topic_len: i32,
             payload_ptr: i32,
             payload_len: i32|
             -> Result<i64, Trap> {
                let res = (|| {
                    let topic = read_guest_str_from_caller(&caller, topic_ptr, topic_len)?;
                    let payload_raw =
                        read_guest_str_from_caller(&caller, payload_ptr, payload_len)?;
                    let payload: serde_json::Value = parse_json_arg(&payload_raw, "event payload")?;
                    caller.data().ctx()?.emit_event(&topic, payload)
                })();
                encode_host_result(&mut caller, res)
            },
        )
        .map_err(linker_err)?;

    linker
        .func_wrap(
            "brick",
            "host_register_command",
            |mut caller: Caller<'_, WasmStoreState>, cmd_ptr: i32, cmd_len: i32| -> Result<i64, Trap> {
                let res = (|| {
                    let command = read_guest_str_from_caller(&caller, cmd_ptr, cmd_len)?;
                    caller.data().ctx()?.register_command(&command)
                })();
                encode_host_result(&mut caller, res)
            },
        )
        .map_err(linker_err)?;

    linker
        .func_wrap(
            "brick",
            "host_dispatch_command",
            |mut caller: Caller<'_, WasmStoreState>,
             cmd_ptr: i32,
             cmd_len: i32,
             payload_ptr: i32,
             payload_len: i32|
             -> Result<i64, Trap> {
                let res = (|| {
                    let command = read_guest_str_from_caller(&caller, cmd_ptr, cmd_len)?;
                    let payload_raw =
                        read_guest_str_from_caller(&caller, payload_ptr, payload_len)?;
                    let payload: serde_json::Value =
                        parse_json_arg(&payload_raw, "command payload")?;
                    caller.data().ctx()?.dispatch_command(&command, payload)
                })();
                encode_host_result(&mut caller, res)
            },
        )
        .map_err(linker_err)?;

    linker
        .func_wrap(
            "brick",
            "host_read_active_buffer",
            |mut caller: Caller<'_, WasmStoreState>| -> Result<i64, Trap> {
                let res = caller
                    .data()
                    .ctx()
                    .and_then(|ctx| ctx.read_active_buffer());
                encode_host_result(&mut caller, res)
            },
        )
        .map_err(linker_err)?;

    linker
        .func_wrap(
            "brick",
            "host_read_buffer",
            |mut caller: Caller<'_, WasmStoreState>, buffer_id: u64| -> Result<i64, Trap> {
                let res = caller
                    .data()
                    .ctx()
                    .and_then(|ctx| ctx.read_buffer(BufferId::new(buffer_id)));
                encode_host_result(&mut caller, res)
            },
        )
        .map_err(linker_err)?;

    linker
        .func_wrap(
            "brick",
            "host_apply_buffer_edit",
            |mut caller: Caller<'_, WasmStoreState>,
             buffer_id: u64,
             edit_ptr: i32,
             edit_len: i32|
             -> Result<i64, Trap> {
                let res = (|| {
                    let edit_raw = read_guest_str_from_caller(&caller, edit_ptr, edit_len)?;
                    let edit: TextEdit = parse_json_arg(&edit_raw, "text edit")?;
                    caller
                        .data()
                        .ctx()?
                        .apply_buffer_edit(BufferId::new(buffer_id), edit)
                })();
                encode_host_result(&mut caller, res)
            },
        )
        .map_err(linker_err)?;

    linker
        .func_wrap(
            "brick",
            "host_fs_list_dir",
            |mut caller: Caller<'_, WasmStoreState>, path_ptr: i32, path_len: i32| -> Result<i64, Trap> {
                let res = (|| {
                    let rel_path = read_guest_str_from_caller(&caller, path_ptr, path_len)?;
                    caller.data().ctx()?.fs_list_dir(&rel_path)
                })();
                encode_host_result(&mut caller, res)
            },
        )
        .map_err(linker_err)?;

    linker
        .func_wrap(
            "brick",
            "host_fs_read_file",
            |mut caller: Caller<'_, WasmStoreState>, path_ptr: i32, path_len: i32| -> Result<i64, Trap> {
                let res = (|| {
                    let rel_path = read_guest_str_from_caller(&caller, path_ptr, path_len)?;
                    caller.data().ctx()?.fs_read_file(&rel_path)
                })();
                encode_host_result(&mut caller, res)
            },
        )
        .map_err(linker_err)?;

    linker
        .func_wrap(
            "brick",
            "host_request_slot_refresh",
            |mut caller: Caller<'_, WasmStoreState>, slot_ptr: i32, slot_len: i32| -> Result<i64, Trap> {
                let res = (|| {
                    let slot_raw = read_guest_str_from_caller(&caller, slot_ptr, slot_len)?;
                    let slot: UiSlot = parse_json_arg(&slot_raw, "UiSlot")?;
                    caller.data().ctx()?.request_slot_refresh(slot)
                })();
                encode_host_result(&mut caller, res)
            },
        )
        .map_err(linker_err)?;

    Ok(())
}

fn linker_err(err: impl std::fmt::Display) -> BrickError {
    BrickError::Internal(format!("failed to register WASM host import: {err}"))
}
