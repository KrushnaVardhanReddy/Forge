use brick_sdk::{
    export_wasm_brick, BrickContext, BrickError, BrickEvent, BrickExtension, BufferId,
    HtmlFragment, TextEdit, UiSlot,
};
use serde_json::json;
use std::sync::Mutex;

#[derive(Default)]
pub struct WasmProbeBrick {
    events: Mutex<Vec<String>>,
    unloaded: Mutex<bool>,
}

impl BrickExtension for WasmProbeBrick {
    fn id(&self) -> &str {
        "@test/wasm-probe"
    }

    fn on_load(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
        let mode = ctx.fs_read_file("mode.txt").unwrap_or_else(|err| match err {
            BrickError::PermissionDenied { .. } => "normal".to_string(),
            _ => "normal".to_string(),
        });

        if mode.trim() == "reentrant" {
            ctx.subscribe("probe:*")?;
            ctx.register_command("probe.status")?;
            ctx.register_command("probe.emit_self")?;
            ctx.emit_event("probe:self", json!({ "from": "on_load" }))?;
            return Ok(());
        }

        if mode.trim() == "fail_load" {
            return Err(BrickError::InvalidInput("intentional load failure".into()));
        }

        let _ = ctx.subscribe("probe:*");
        let _ = ctx.register_command("probe.echo");
        let _ = ctx.register_command("probe.check_caps");
        let _ = ctx.register_command("probe.emit_self");
        let _ = ctx.register_command("probe.trap");
        Ok(())
    }

    fn on_unload(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
        if let Ok(mut guard) = self.unloaded.lock() {
            *guard = true;
        }
        let _ = ctx.emit_event("probe:unloading", json!({ "ok": true }));
        Ok(())
    }

    fn on_event(&self, _ctx: &dyn BrickContext, event: &BrickEvent) -> Result<(), BrickError> {
        if event.topic == "probe:trap_event" {
            panic!("intentional wasm trap in on_event");
        }
        if let Ok(mut guard) = self.events.lock() {
            guard.push(format!("{}:{}", event.topic, event.payload));
        }
        Ok(())
    }

    fn on_command(
        &self,
        ctx: &dyn BrickContext,
        command: &str,
        payload: serde_json::Value,
    ) -> Result<serde_json::Value, BrickError> {
        match command {
            "probe.echo" => Ok(json!({ "echo": payload })),
            "probe.status" => {
                let events = self.events.lock().map(|g| g.clone()).unwrap_or_default();
                Ok(json!({ "events": events }))
            }
            "probe.emit_self" => {
                ctx.emit_event("probe:self", json!({ "from": "on_command" }))?;
                let events = self.events.lock().map(|g| g.clone()).unwrap_or_default();
                Ok(json!({ "immediate_events": events }))
            }
            "probe.check_caps" => {
                let sub = ctx.subscribe("extra:*").is_ok();
                let pub_ev = ctx.emit_event("probe:out", json!({ "ok": true })).is_ok();
                let reg = ctx.register_command("probe.extra").is_ok();
                let exec = ctx.dispatch_command("peer.ping", json!({ "n": 1 })).is_ok();
                let active_buf = ctx.read_active_buffer();
                let read_active = active_buf.is_ok();
                let buf_id = active_buf
                    .ok()
                    .flatten()
                    .map(|b| b.id)
                    .unwrap_or(BufferId::new(1));
                let read_by_id = ctx.read_buffer(buf_id).is_ok();
                let write_buf = ctx
                    .apply_buffer_edit(
                        buf_id,
                        TextEdit::Insert {
                            offset: 0,
                            text: "//".into(),
                        },
                    )
                    .is_ok();
                let fs_list = ctx.fs_list_dir(".").is_ok();
                let fs_read = ctx.fs_read_file("mode.txt").is_ok();
                let refresh = ctx.request_slot_refresh(UiSlot::LeftSidebar).is_ok();

                Ok(json!({
                    "subscribe": sub,
                    "emit_event": pub_ev,
                    "register_command": reg,
                    "dispatch_command": exec,
                    "read_active_buffer": read_active,
                    "read_buffer": read_by_id,
                    "apply_buffer_edit": write_buf,
                    "fs_list_dir": fs_list,
                    "fs_read_file": fs_read,
                    "request_slot_refresh": refresh,
                }))
            }
            "probe.trap" => {
                panic!("intentional wasm trap in on_command");
            }
            other => Err(BrickError::NotFound(format!("unknown command '{other}'"))),
        }
    }

    fn render_slot(
        &self,
        slot: UiSlot,
        _ctx: &dyn BrickContext,
    ) -> Result<Option<HtmlFragment>, BrickError> {
        let events = self.events.lock().map(|g| g.clone()).unwrap_or_default();
        Ok(Some(HtmlFragment::new(format!(
            "<div data-slot=\"{}\" data-events=\"{}\">probe</div>",
            slot.slot_name(),
            events.len()
        ))))
    }
}

export_wasm_brick!(WasmProbeBrick);
