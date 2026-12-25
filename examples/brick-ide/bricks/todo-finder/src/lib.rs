use brick_sdk::wasm::escape_html;
use brick_sdk::{
    export_wasm_brick, BrickContext, BrickError, BrickEvent, BrickExtension, HtmlFragment, UiSlot,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Mutex;

const MAX_SCAN_DEPTH: usize = 4;
const MAX_SCAN_FILES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct TodoMatch {
    source: String,
    is_workspace_file: bool,
    line: usize,
    tag: String,
    text: String,
}

#[derive(Default)]
pub struct TodoFinderBrick {
    last_slot: Mutex<Option<UiSlot>>,
    cached_matches: Mutex<Option<Vec<TodoMatch>>>,
}

impl TodoFinderBrick {
    fn effective_slot(&self) -> UiSlot {
        self.last_slot
            .lock()
            .ok()
            .and_then(|guard| *guard)
            .unwrap_or(UiSlot::RightSidebar)
    }

    fn scan_all(&self, ctx: &dyn BrickContext) -> Result<Vec<TodoMatch>, BrickError> {
        let mut matches = Vec::new();
        let mut scanned_files = 0usize;

        if ctx.fs_list_dir(".").is_ok() {
            Self::scan_dir(ctx, ".", 0, &mut scanned_files, &mut matches);
        }

        if let Ok(Some(active)) = ctx.read_active_buffer() {
            let source = active
                .path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| format!("[Active Buffer #{}]", active.id));
            Self::scan_text(&source, false, &active.content, &mut matches);
        }

        if let Ok(mut guard) = self.cached_matches.lock() {
            *guard = Some(matches.clone());
        }
        Ok(matches)
    }

    fn scan_dir(
        ctx: &dyn BrickContext,
        rel_dir: &str,
        depth: usize,
        scanned_files: &mut usize,
        matches: &mut Vec<TodoMatch>,
    ) {
        if depth > MAX_SCAN_DEPTH || *scanned_files >= MAX_SCAN_FILES {
            return;
        }
        let Ok(entries) = ctx.fs_list_dir(rel_dir) else {
            return;
        };
        for entry in entries {
            if *scanned_files >= MAX_SCAN_FILES {
                break;
            }
            if entry.is_dir {
                if matches!(
                    entry.name.as_str(),
                    ".git" | "target" | "node_modules" | "dist"
                ) || entry.name.starts_with('.')
                {
                    continue;
                }
                Self::scan_dir(ctx, &entry.path, depth + 1, scanned_files, matches);
            } else {
                *scanned_files += 1;
                if let Ok(content) = ctx.fs_read_file(&entry.path) {
                    Self::scan_text(&entry.path, true, &content, matches);
                }
            }
        }
    }

    fn scan_text(
        source: &str,
        is_workspace_file: bool,
        content: &str,
        matches: &mut Vec<TodoMatch>,
    ) {
        for (idx, line) in content.lines().enumerate() {
            let tag = if line.contains("TODO:") {
                Some("TODO")
            } else if line.contains("FIXME:") {
                Some("FIXME")
            } else {
                None
            };
            if let Some(tag) = tag {
                matches.push(TodoMatch {
                    source: source.to_string(),
                    is_workspace_file,
                    line: idx + 1,
                    tag: tag.to_string(),
                    text: line.trim().to_string(),
                });
            }
        }
    }
}

impl BrickExtension for TodoFinderBrick {
    fn id(&self) -> &str {
        "@official/todo-finder"
    }

    fn on_load(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
        ctx.subscribe("buffer:saved")?;
        ctx.subscribe("workspace:*")?;
        ctx.register_command("todo_finder.scan")?;
        ctx.register_command("todo_finder.open")?;
        Ok(())
    }

    fn on_event(&self, ctx: &dyn BrickContext, event: &BrickEvent) -> Result<(), BrickError> {
        if event.topic == "buffer:saved" || event.topic.starts_with("workspace:") {
            let _ = self.scan_all(ctx);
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
            "todo_finder.scan" => {
                let matches = self.scan_all(ctx)?;
                let _ = ctx.request_slot_refresh(self.effective_slot());
                Ok(json!({
                    "count": matches.len(),
                    "matches": matches,
                }))
            }
            "todo_finder.open" => {
                let path = payload["path"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        BrickError::InvalidInput("todo_finder.open requires non-empty 'path'".into())
                    })?;
                ctx.dispatch_command("core.open_file", json!({ "path": path }))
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

        let matches = self.scan_all(ctx)?;
        let mut grouped: BTreeMap<String, (bool, Vec<TodoMatch>)> = BTreeMap::new();
        for item in matches {
            let entry = grouped
                .entry(item.source.clone())
                .or_insert_with(|| (item.is_workspace_file, Vec::new()));
            entry.1.push(item);
        }

        let mut body = String::new();
        for (source, (is_ws, items)) in &grouped {
            let escaped_src = escape_html(source);
            let header = if *is_ws {
                let vals = serde_json::to_string(&json!({ "path": source }))
                    .unwrap_or_else(|_| "{}".to_string());
                let escaped_vals = escape_html(&vals);
                format!(
                    "<button type=\"button\" class=\"btn-ghost\" hx-post=\"/commands/core.open_file\" hx-vals=\"{escaped_vals}\" hx-swap=\"none\"><strong>{escaped_src}</strong></button>"
                )
            } else {
                format!("<strong>{escaped_src}</strong>")
            };

            let mut list_items = String::new();
            for m in items {
                let tag_badge = if m.tag == "FIXME" {
                    "badge-dirty"
                } else {
                    "badge-clean"
                };
                list_items.push_str(&format!(
                    "<li style=\"display:flex;gap:0.35rem;align-items:baseline;font-size:0.75rem;\">\
                        <span class=\"badge {tag_badge}\">{}</span>\
                        <span style=\"color:var(--muted);\">L{}</span>\
                        <span>{}</span>\
                    </li>",
                    escape_html(&m.tag),
                    m.line,
                    escape_html(&m.text)
                ));
            }
            body.push_str(&format!(
                "<div class=\"todo-group\" style=\"display:flex;flex-direction:column;gap:0.25rem;\">\
                    <div>{header}</div>\
                    <ul style=\"list-style:none;margin:0;padding-left:0.5rem;display:flex;flex-direction:column;gap:0.2rem;\">{list_items}</ul>\
                </div>"
            ));
        }

        if body.is_empty() {
            body.push_str(
                "<p style=\"margin:0;color:var(--muted);font-size:0.78rem;\">No TODO: or FIXME: markers found.</p>",
            );
        }

        let html = format!(
            "<section class=\"brick-panel\" data-brick-tier=\"wasm\">\
                <header class=\"brick-header\">\
                    <div><h3>TODO Finder</h3><span class=\"brick-id\">@official/todo-finder</span></div>\
                    <button type=\"button\" class=\"btn-ghost\" hx-post=\"/commands/todo_finder.scan\" hx-swap=\"none\">Rescan</button>\
                </header>\
                <div class=\"todo-groups\" style=\"display:flex;flex-direction:column;gap:0.55rem;\">{body}</div>\
            </section>"
        );
        Ok(Some(HtmlFragment::new(html)))
    }
}

export_wasm_brick!(TodoFinderBrick);
