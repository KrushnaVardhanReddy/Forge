use brick_sdk::wasm::escape_html;
use brick_sdk::{
    export_wasm_brick, BrickContext, BrickError, BrickEvent, BrickExtension, FsEntry,
    HtmlFragment, UiSlot,
};
use serde_json::json;
use std::sync::Mutex;

#[derive(Default)]
pub struct FileExplorerBrick {
    last_slot: Mutex<Option<UiSlot>>,
    selected_path: Mutex<Option<String>>,
}

impl FileExplorerBrick {
    fn sort_entries(entries: &mut [FsEntry]) {
        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.name.cmp(&b.name))
        });
    }

    fn effective_slot(&self) -> UiSlot {
        self.last_slot
            .lock()
            .ok()
            .and_then(|guard| *guard)
            .unwrap_or(UiSlot::LeftSidebar)
    }
}

impl BrickExtension for FileExplorerBrick {
    fn id(&self) -> &str {
        "@official/file-explorer"
    }

    fn on_load(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
        ctx.subscribe("workspace:*")?;
        ctx.subscribe("buffer:saved")?;
        ctx.register_command("file_explorer.refresh")?;
        ctx.register_command("file_explorer.open")?;
        Ok(())
    }

    fn on_event(&self, ctx: &dyn BrickContext, event: &BrickEvent) -> Result<(), BrickError> {
        if event.topic.starts_with("workspace:") || event.topic == "buffer:saved" {
            let _ = ctx.request_slot_refresh(self.effective_slot());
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
            "file_explorer.refresh" => {
                ctx.request_slot_refresh(self.effective_slot())?;
                Ok(json!({ "refreshed": true }))
            }
            "file_explorer.open" => {
                let path = payload["path"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        BrickError::InvalidInput(
                            "file_explorer.open requires non-empty 'path'".into(),
                        )
                    })?;
                let result = ctx.dispatch_command("core.open_file", json!({ "path": path }))?;
                if let Ok(mut guard) = self.selected_path.lock() {
                    *guard = Some(path.to_string());
                }
                ctx.emit_event("file_explorer:file_selected", json!({ "path": path }))?;
                let _ = ctx.request_slot_refresh(self.effective_slot());
                Ok(result)
            }
            other => Err(BrickError::NotFound(format!(
                "unknown command '{other}'"
            ))),
        }
    }

    fn render_slot(
        &self,
        slot: UiSlot,
        ctx: &dyn BrickContext,
    ) -> Result<Option<HtmlFragment>, BrickError> {
        if let Ok(mut guard) = self.last_slot.lock() {
            *guard = Some(slot);
        }

        let mut entries = match ctx.fs_list_dir(".") {
            Ok(entries) => entries,
            Err(BrickError::NotFound(_)) => {
                return Ok(Some(HtmlFragment::new(
                    "<section class=\"brick-panel\"><header class=\"brick-header\"><div><h3>File Explorer</h3><span class=\"brick-id\">@official/file-explorer</span></div></header><p style=\"margin:0;color:var(--muted);font-size:0.78rem;\">No workspace configured.</p></section>",
                )));
            }
            Err(err) => return Err(err),
        };
        Self::sort_entries(&mut entries);

        let selected = self
            .selected_path
            .lock()
            .ok()
            .and_then(|guard| guard.clone());

        let mut items = String::new();
        for entry in &entries {
            let escaped_name = escape_html(&entry.name);
            if entry.is_dir {
                items.push_str(&format!(
                    "<li class=\"explorer-entry explorer-dir\"><span>[dir] {escaped_name}</span></li>"
                ));
            } else {
                let vals = serde_json::to_string(&json!({ "path": entry.path }))
                    .unwrap_or_else(|_| "{}".to_string());
                let escaped_vals = escape_html(&vals);
                let active_cls = if selected.as_deref() == Some(entry.path.as_str()) {
                    " is-selected"
                } else {
                    ""
                };
                items.push_str(&format!(
                    "<li class=\"explorer-entry explorer-file{active_cls}\"><button type=\"button\" class=\"btn-ghost\" hx-post=\"/commands/file_explorer.open\" hx-vals=\"{escaped_vals}\" hx-swap=\"none\">{escaped_name}</button></li>"
                ));
            }
        }

        if items.is_empty() {
            items.push_str(
                "<li style=\"color:var(--muted);font-size:0.76rem;\">(empty workspace)</li>",
            );
        }

        let html = format!(
            "<section class=\"brick-panel\" data-brick-tier=\"wasm\">\
                <header class=\"brick-header\">\
                    <div><h3>File Explorer</h3><span class=\"brick-id\">@official/file-explorer</span></div>\
                    <button type=\"button\" class=\"btn-ghost\" hx-post=\"/commands/file_explorer.refresh\" hx-swap=\"none\">Refresh</button>\
                </header>\
                <ul class=\"explorer-tree\" style=\"list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:0.25rem;font-size:0.8rem;\">{items}</ul>\
            </section>"
        );
        Ok(Some(HtmlFragment::new(html)))
    }
}

export_wasm_brick!(FileExplorerBrick);
