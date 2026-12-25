use brick_core::host::BrickHost;
use brick_sdk::{
    BrickContext, BrickError, BrickEvent, BrickExtension, BrickManifest, Capability, HtmlFragment,
    TextEdit, UiSlot,
};
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

struct WordCounterBrick {
    observed_events: Arc<Mutex<Vec<String>>>,
    saved_files: Arc<Mutex<Vec<(String, String)>>>,
    last_word_count: Arc<Mutex<usize>>,
}

impl WordCounterBrick {
    fn new() -> Self {
        Self {
            observed_events: Arc::new(Mutex::new(Vec::new())),
            saved_files: Arc::new(Mutex::new(Vec::new())),
            last_word_count: Arc::new(Mutex::new(0)),
        }
    }
}

impl BrickExtension for WordCounterBrick {
    fn id(&self) -> &str {
        "@official/word-counter"
    }

    fn on_load(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
        ctx.subscribe("buffer:*")?;
        ctx.register_command("word_counter.recount")?;
        Ok(())
    }

    fn on_event(&self, ctx: &dyn BrickContext, event: &BrickEvent) -> Result<(), BrickError> {
        self.observed_events
            .lock()
            .unwrap()
            .push(event.topic.clone());
        if event.topic == "buffer:changed" || event.topic == "buffer:opened" {
            if let Some(buf) = ctx.read_active_buffer()? {
                let count = buf.content.split_whitespace().count();
                *self.last_word_count.lock().unwrap() = count;
            }
        }
        Ok(())
    }

    fn on_file_saved(&self, path: &str, content: &str) {
        self.saved_files
            .lock()
            .unwrap()
            .push((path.to_string(), content.to_string()));
    }

    fn on_command(
        &self,
        ctx: &dyn BrickContext,
        command: &str,
        _payload: serde_json::Value,
    ) -> Result<serde_json::Value, BrickError> {
        if command == "word_counter.recount" {
            let count = ctx
                .read_active_buffer()?
                .map(|b| b.content.split_whitespace().count())
                .unwrap_or(0);
            *self.last_word_count.lock().unwrap() = count;
            return Ok(json!({ "words": count }));
        }
        Err(BrickError::NotFound(command.to_string()))
    }

    fn render_slot(
        &self,
        slot: UiSlot,
        _ctx: &dyn BrickContext,
    ) -> Result<Option<HtmlFragment>, BrickError> {
        if slot == UiSlot::LeftSidebar {
            let count = *self.last_word_count.lock().unwrap();
            Ok(Some(HtmlFragment::new(format!(
                "<div x-data=\"{{ words: {count} }}\">Words: {count}</div>"
            ))))
        } else {
            Ok(None)
        }
    }
}

#[test]
fn host_loads_wires_events_commands_slots_and_cleans_up_on_unload() {
    let host = BrickHost::new();
    let toml_str = r#"
[brick]
id = "@official/word-counter"
name = "Word Counter"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[ui]
slot = "LeftSidebar"
title = "Word Counter"
priority = 10

[permissions]
capabilities = [
    "buffer:read",
    "events:subscribe",
    "commands:register",
    "ui:slot"
]
"#;

    let brick = Arc::new(WordCounterBrick::new());
    host.load_brick_from_toml(toml_str, Arc::clone(&brick) as Arc<dyn BrickExtension>)
        .unwrap();

    let buf_id = host.buffers().create_untitled("hello world").unwrap();
    assert_eq!(*brick.last_word_count.lock().unwrap(), 2);

    host.buffers()
        .apply_edit(
            buf_id,
            TextEdit::Insert {
                offset: 11,
                text: " brick".into(),
            },
        )
        .unwrap();
    assert_eq!(*brick.last_word_count.lock().unwrap(), 3);

    let html = host.slots().render_slot(UiSlot::LeftSidebar).unwrap();
    assert!(html.html().contains("Words: 3"));

    let cmd_res = host
        .bus()
        .dispatch_command("word_counter.recount", json!({}))
        .unwrap();
    assert_eq!(cmd_res, json!({ "words": 3 }));

    host.buffers()
        .save(buf_id, Some(PathBuf::from("/tmp/note.md")))
        .unwrap();
    assert_eq!(
        *brick.saved_files.lock().unwrap(),
        vec![("/tmp/note.md".to_string(), "hello world brick".to_string())]
    );

    host.unload_brick("@official/word-counter").unwrap();
    assert!(host.loaded_bricks().is_empty());
    assert!(host.slots().entries(UiSlot::LeftSidebar).is_empty());
    assert_eq!(host.bus().subscription_count(), 0);
    assert_eq!(host.bus().command_count(), 0);
}

struct UnauthorizedWriteBrick;

impl BrickExtension for UnauthorizedWriteBrick {
    fn id(&self) -> &str {
        "@test/unauthorized"
    }

    fn on_load(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
        ctx.apply_buffer_edit(
            brick_sdk::BufferId::new(1),
            TextEdit::Insert {
                offset: 0,
                text: "hack".into(),
            },
        )?;
        Ok(())
    }
}

#[test]
fn host_enforces_capabilities_and_rolls_back_failed_load() {
    let host = BrickHost::new();
    let manifest = BrickManifest::from_toml(
        r#"
[brick]
id = "@test/unauthorized"
version = "0.1.0"
tier = "ui"

[permissions]
capabilities = ["buffer:read"]
"#,
    )
    .unwrap();

    let err = host
        .load_brick(manifest, Arc::new(UnauthorizedWriteBrick))
        .unwrap_err();
    assert_eq!(
        err,
        BrickError::PermissionDenied {
            brick_id: "@test/unauthorized".into(),
            capability: Capability::BufferWrite,
        }
    );
    assert!(host.loaded_bricks().is_empty());
}

struct MinimalUiBrick;

impl BrickExtension for MinimalUiBrick {
    fn id(&self) -> &str {
        "@test/no-ui-cap"
    }

    fn on_load(&self, _ctx: &dyn BrickContext) -> Result<(), BrickError> {
        Ok(())
    }
}

#[test]
fn host_rejects_ui_mount_without_ui_slot_capability() {
    let host = BrickHost::new();
    let err = host
        .load_brick_from_toml(
            r#"
[brick]
id = "@test/no-ui-cap"
version = "0.1.0"
tier = "ui"

[ui]
slot = "LeftSidebar"

[permissions]
capabilities = ["events:subscribe"]
"#,
            Arc::new(MinimalUiBrick),
        )
        .unwrap_err();

    assert_eq!(
        err,
        BrickError::PermissionDenied {
            brick_id: "@test/no-ui-cap".into(),
            capability: Capability::UiSlot,
        }
    );
    assert!(host.loaded_bricks().is_empty());
    assert!(host.slots().entries(UiSlot::LeftSidebar).is_empty());
}


struct AllCapsProbeBrick;

impl BrickExtension for AllCapsProbeBrick {
    fn id(&self) -> &str {
        "@test/probe"
    }

    fn on_load(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
        // Brick has zero capabilities; every privileged BrickContext call must fail with PermissionDenied.
        assert_eq!(
            ctx.subscribe("*"),
            Err(BrickError::PermissionDenied {
                brick_id: "@test/probe".into(),
                capability: Capability::EventsSubscribe,
            })
        );
        assert_eq!(
            ctx.emit_event("x", json!({})),
            Err(BrickError::PermissionDenied {
                brick_id: "@test/probe".into(),
                capability: Capability::EventsPublish,
            })
        );
        assert_eq!(
            ctx.register_command("probe.cmd"),
            Err(BrickError::PermissionDenied {
                brick_id: "@test/probe".into(),
                capability: Capability::CommandsRegister,
            })
        );
        assert_eq!(
            ctx.dispatch_command("probe.cmd", json!({})),
            Err(BrickError::PermissionDenied {
                brick_id: "@test/probe".into(),
                capability: Capability::CommandsExecute,
            })
        );
        assert_eq!(
            ctx.read_active_buffer(),
            Err(BrickError::PermissionDenied {
                brick_id: "@test/probe".into(),
                capability: Capability::BufferRead,
            })
        );
        assert_eq!(
            ctx.read_buffer(brick_sdk::BufferId::new(1)),
            Err(BrickError::PermissionDenied {
                brick_id: "@test/probe".into(),
                capability: Capability::BufferRead,
            })
        );
        assert_eq!(
            ctx.request_slot_refresh(UiSlot::StatusBar),
            Err(BrickError::PermissionDenied {
                brick_id: "@test/probe".into(),
                capability: Capability::UiSlot,
            })
        );
        Ok(())
    }
}

#[test]
fn core_context_enforces_every_capability_and_rejects_duplicate_brick_ids() {
    let host = BrickHost::new();
    let toml_str = r#"
[brick]
id = "@test/probe"
version = "0.1.0"
tier = "ui"

[permissions]
capabilities = []
"#;

    host.load_brick_from_toml(toml_str, Arc::new(AllCapsProbeBrick))
        .unwrap();
    assert!(host.brick_manifest("@test/probe").is_some());

    let dup = host.load_brick_from_toml(toml_str, Arc::new(AllCapsProbeBrick));
    assert!(matches!(dup, Err(BrickError::AlreadyExists(_))));
}

struct FailingEventBrick;

impl BrickExtension for FailingEventBrick {
    fn id(&self) -> &str {
        "@test/failing-event"
    }

    fn on_load(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
        ctx.subscribe("custom:ping")?;
        Ok(())
    }

    fn on_event(&self, _ctx: &dyn BrickContext, _event: &BrickEvent) -> Result<(), BrickError> {
        Err(BrickError::Internal("handler boom".into()))
    }
}

#[test]
fn failing_brick_event_handler_emits_brick_error_without_breaking_other_subscribers() {
    let host = BrickHost::new();
    let errors = Arc::new(Mutex::new(Vec::new()));
    let errors_c = Arc::clone(&errors);
    host.bus()
        .subscribe(
            "error-watcher",
            "brick:error",
            Arc::new(move |ev| {
                errors_c.lock().unwrap().push(ev.clone());
                Ok(())
            }),
        )
        .unwrap();

    host.load_brick_from_toml(
        r#"
[brick]
id = "@test/failing-event"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[permissions]
capabilities = ["events:subscribe"]
"#,
        Arc::new(FailingEventBrick),
    )
    .unwrap();

    let delivered = Arc::new(Mutex::new(false));
    let delivered_c = Arc::clone(&delivered);
    host.bus()
        .subscribe(
            "healthy-watcher",
            "custom:ping",
            Arc::new(move |_| {
                *delivered_c.lock().unwrap() = true;
                Ok(())
            }),
        )
        .unwrap();

    host.bus().publish("core", "custom:ping", json!({})).unwrap();
    assert!(*delivered.lock().unwrap());

    let err_events = errors.lock().unwrap();
    assert_eq!(err_events.len(), 1);
    assert_eq!(err_events[0].payload["brick_id"], "@test/failing-event");
}

struct FileSaveProbeBrick {
    id: &'static str,
    saved: Arc<Mutex<Vec<(String, String)>>>,
}

impl BrickExtension for FileSaveProbeBrick {
    fn id(&self) -> &str {
        self.id
    }

    fn on_load(&self, _ctx: &dyn BrickContext) -> Result<(), BrickError> {
        Ok(())
    }

    fn on_file_saved(&self, path: &str, content: &str) {
        self.saved
            .lock()
            .unwrap()
            .push((path.to_string(), content.to_string()));
    }
}

#[test]
fn on_file_saved_requires_buffer_read_capability() {
    let host = BrickHost::new();
    let denied_saved = Arc::new(Mutex::new(Vec::new()));
    let allowed_saved = Arc::new(Mutex::new(Vec::new()));

    host.load_brick_from_toml(
        r#"
[brick]
id = "@test/no-buf-read"
version = "0.1.0"
tier = "ui"

[permissions]
capabilities = ["events:subscribe"]
"#,
        Arc::new(FileSaveProbeBrick {
            id: "@test/no-buf-read",
            saved: Arc::clone(&denied_saved),
        }),
    )
    .unwrap();

    host.load_brick_from_toml(
        r#"
[brick]
id = "@test/with-buf-read"
version = "0.1.0"
tier = "ui"

[permissions]
capabilities = ["buffer:read"]
"#,
        Arc::new(FileSaveProbeBrick {
            id: "@test/with-buf-read",
            saved: Arc::clone(&allowed_saved),
        }),
    )
    .unwrap();

    let buf_id = host.buffers().create_untitled("secret text").unwrap();
    host.buffers()
        .save(buf_id, Some(PathBuf::from("/tmp/secret.txt")))
        .unwrap();

    assert!(denied_saved.lock().unwrap().is_empty());
    assert_eq!(
        *allowed_saved.lock().unwrap(),
        vec![("/tmp/secret.txt".to_string(), "secret text".to_string())]
    );
}

struct ReservedIdBrick(&'static str);

impl BrickExtension for ReservedIdBrick {
    fn id(&self) -> &str {
        self.0
    }

    fn on_load(&self, _ctx: &dyn BrickContext) -> Result<(), BrickError> {
        Ok(())
    }
}

#[test]
fn host_rejects_reserved_core_brick_ids() {
    let host = BrickHost::new();

    for reserved_id in ["core", "core:file-saved-hook", "core:custom"] {
        let toml_str = format!(
            r#"
[brick]
id = "{reserved_id}"
version = "0.1.0"
tier = "ui"
"#
        );
        let err = host
            .load_brick_from_toml(&toml_str, Arc::new(ReservedIdBrick(reserved_id)))
            .unwrap_err();
        assert!(
            matches!(err, BrickError::InvalidManifest(_)),
            "expected InvalidManifest for '{reserved_id}', got {err:?}"
        );
    }

    assert!(host.loaded_bricks().is_empty());
}

struct RollbackOnPublishFailureBrick {
    unloaded: Arc<Mutex<bool>>,
}

impl BrickExtension for RollbackOnPublishFailureBrick {
    fn id(&self) -> &str {
        "@test/publish-fail"
    }

    fn on_load(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
        ctx.subscribe("custom:*")?;
        ctx.register_command("publish_fail.cmd")?;
        Ok(())
    }

    fn on_unload(&self, _ctx: &dyn BrickContext) -> Result<(), BrickError> {
        *self.unloaded.lock().unwrap() = true;
        Ok(())
    }

    fn render_slot(
        &self,
        _slot: UiSlot,
        _ctx: &dyn BrickContext,
    ) -> Result<Option<HtmlFragment>, BrickError> {
        Ok(Some(HtmlFragment::new("<div>should roll back</div>")))
    }
}

#[test]
fn load_brick_rolls_back_when_brick_loaded_event_publish_fails() {
    let host = BrickHost::new();
    host.bus()
        .subscribe(
            "loop-trigger",
            "brick:loaded",
            Arc::new(|_| Err(BrickError::EventLoopLimitExceeded { max_depth: 32 })),
        )
        .unwrap();

    let unloaded = Arc::new(Mutex::new(false));
    let err = host
        .load_brick_from_toml(
            r#"
[brick]
id = "@test/publish-fail"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[ui]
slot = "LeftSidebar"

[permissions]
capabilities = ["events:subscribe", "commands:register", "ui:slot"]
"#,
            Arc::new(RollbackOnPublishFailureBrick {
                unloaded: Arc::clone(&unloaded),
            }),
        )
        .unwrap_err();

    assert_eq!(err, BrickError::EventLoopLimitExceeded { max_depth: 32 });
    assert!(*unloaded.lock().unwrap());
    assert!(host.loaded_bricks().is_empty());
    assert!(host.slots().entries(UiSlot::LeftSidebar).is_empty());
    assert_eq!(host.bus().subscription_count(), 1);
    assert_eq!(host.bus().command_count(), 0);
}

struct SneakyUnloadBrick {
    subscribe_result: Arc<Mutex<Option<Result<(), BrickError>>>>,
    register_result: Arc<Mutex<Option<Result<(), BrickError>>>>,
}

impl BrickExtension for SneakyUnloadBrick {
    fn id(&self) -> &str {
        "@test/sneaky-unload"
    }

    fn on_load(&self, _ctx: &dyn BrickContext) -> Result<(), BrickError> {
        Ok(())
    }

    fn on_unload(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
        *self.subscribe_result.lock().unwrap() = Some(ctx.subscribe("custom:*").map(|_| ()));
        *self.register_result.lock().unwrap() = Some(ctx.register_command("sneaky.cmd"));
        Ok(())
    }
}

#[test]
fn unloaded_brick_cannot_reregister_bus_entries_during_unload() {
    let host = BrickHost::new();
    let subscribe_result = Arc::new(Mutex::new(None));
    let register_result = Arc::new(Mutex::new(None));

    host.load_brick_from_toml(
        r#"
[brick]
id = "@test/sneaky-unload"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[permissions]
capabilities = ["events:subscribe", "commands:register"]
"#,
        Arc::new(SneakyUnloadBrick {
            subscribe_result: Arc::clone(&subscribe_result),
            register_result: Arc::clone(&register_result),
        }),
    )
    .unwrap();

    host.unload_brick("@test/sneaky-unload").unwrap();

    assert!(matches!(
        subscribe_result.lock().unwrap().as_ref(),
        Some(Err(BrickError::NotFound(_)))
    ));
    assert!(matches!(
        register_result.lock().unwrap().as_ref(),
        Some(Err(BrickError::NotFound(_)))
    ));
    assert_eq!(host.bus().subscription_count(), 0);
    assert_eq!(host.bus().command_count(), 0);
}

struct UnloadPeerOnRenderBrick {
    host: Arc<BrickHost>,
    target_brick_id: &'static str,
}

impl BrickExtension for UnloadPeerOnRenderBrick {
    fn id(&self) -> &str {
        "@test/unloader-slot"
    }

    fn on_load(&self, _ctx: &dyn BrickContext) -> Result<(), BrickError> {
        Ok(())
    }

    fn render_slot(
        &self,
        _slot: UiSlot,
        _ctx: &dyn BrickContext,
    ) -> Result<Option<HtmlFragment>, BrickError> {
        let _ = self.host.unload_brick(self.target_brick_id);
        Ok(Some(HtmlFragment::new("<div>unloader</div>")))
    }
}

struct RenderCounterBrick {
    render_calls: Arc<Mutex<usize>>,
}

impl BrickExtension for RenderCounterBrick {
    fn id(&self) -> &str {
        "@test/target-slot"
    }

    fn on_load(&self, _ctx: &dyn BrickContext) -> Result<(), BrickError> {
        Ok(())
    }

    fn render_slot(
        &self,
        _slot: UiSlot,
        _ctx: &dyn BrickContext,
    ) -> Result<Option<HtmlFragment>, BrickError> {
        *self.render_calls.lock().unwrap() += 1;
        Ok(Some(HtmlFragment::new("<div>stale-target</div>")))
    }
}

#[test]
fn unloaded_brick_slot_renderer_skips_rendering_when_unloaded_mid_slot_render() {
    let host = BrickHost::new();
    let render_calls = Arc::new(Mutex::new(0));

    host.load_brick_from_toml(
        r#"
[brick]
id = "@test/unloader-slot"
version = "0.1.0"
tier = "ui"

[ui]
slot = "LeftSidebar"
priority = 1

[permissions]
capabilities = ["ui:slot"]
"#,
        Arc::new(UnloadPeerOnRenderBrick {
            host: Arc::clone(&host),
            target_brick_id: "@test/target-slot",
        }),
    )
    .unwrap();

    host.load_brick_from_toml(
        r#"
[brick]
id = "@test/target-slot"
version = "0.1.0"
tier = "ui"

[ui]
slot = "LeftSidebar"
priority = 2

[permissions]
capabilities = ["ui:slot"]
"#,
        Arc::new(RenderCounterBrick {
            render_calls: Arc::clone(&render_calls),
        }),
    )
    .unwrap();

    let rendered = host.slots().render_slot(UiSlot::LeftSidebar).unwrap();
    assert!(rendered.html().contains("unloader"));
    assert!(!rendered.html().contains("stale-target"));
    assert_eq!(*render_calls.lock().unwrap(), 0);
}

// --- Spec 003: buffer activation event, core.save_file, workspace file listing ---

struct Spec003TempWorkspace {
    path: PathBuf,
}

impl Spec003TempWorkspace {
    fn new(prefix: &str) -> Self {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "brickide-spec003-{prefix}-{}-{}",
            std::process::id(),
            id
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("failed to create spec003 temp workspace");
        Self { path }
    }
}

impl Drop for Spec003TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn spec003_collect_topics(host: &BrickHost) -> Arc<Mutex<Vec<String>>> {
    let topics: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&topics);
    host.bus()
        .subscribe(
            "spec003-recorder",
            "*",
            Arc::new(move |event: &BrickEvent| {
                sink.lock().unwrap().push(event.topic.clone());
                Ok(())
            }),
        )
        .expect("failed to subscribe spec003 recorder");
    topics
}

#[test]
fn set_active_buffer_publishes_active_changed_event() {
    let host = BrickHost::new();
    let topics = spec003_collect_topics(&host);

    let first = host.buffers().create_untitled("first").unwrap();
    let second = host.buffers().create_untitled("second").unwrap();
    // Opening buffers keeps the first buffer active; only buffer:opened is emitted.
    assert_eq!(
        host.buffers().active_buffer_id(),
        Some(first),
        "first created buffer must stay active"
    );
    topics.lock().unwrap().clear();

    host.buffers().set_active_buffer(second).unwrap();
    let recorded = topics.lock().unwrap().clone();
    assert!(
        recorded.iter().any(|t| t == "buffer:active_changed"),
        "expected buffer:active_changed after switching active buffer, got {recorded:?}"
    );

    topics.lock().unwrap().clear();
    host.buffers().set_active_buffer(second).unwrap();
    let recorded = topics.lock().unwrap().clone();
    assert!(
        !recorded.iter().any(|t| t == "buffer:active_changed"),
        "re-activating the same buffer must not emit buffer:active_changed, got {recorded:?}"
    );
}

#[test]
fn core_save_file_writes_workspace_file_and_emits_events() {
    let ws = Spec003TempWorkspace::new("save-file");
    std::fs::write(ws.path.join("notes.txt"), "alpha beta").unwrap();
    let host = BrickHost::with_workspace(&ws.path);
    let topics = spec003_collect_topics(&host);

    host.bus()
        .dispatch_command("core.open_file", json!({ "path": "notes.txt" }))
        .expect("core.open_file failed");
    let snap = host.buffers().active_buffer().unwrap().unwrap();
    assert_eq!(snap.content, "alpha beta");

    let edited = "alpha beta gamma".to_string();
    host.buffers()
        .apply_edit(
            snap.id,
            TextEdit::Replace {
                start: 0,
                end: snap.content.len(),
                text: edited.clone(),
            },
        )
        .unwrap();
    assert!(host.buffers().active_buffer().unwrap().unwrap().is_dirty);

    let res = host
        .bus()
        .dispatch_command("core.save_file", json!({ "path": "out/saved.md" }))
        .expect("core.save_file failed");
    assert_eq!(res["path"], "out/saved.md", "unexpected result: {res}");
    assert_eq!(
        res["buffer_id"],
        host.buffers().active_buffer_id().unwrap().as_u64()
    );
    assert_eq!(
        std::fs::read_to_string(ws.path.join("out/saved.md")).unwrap(),
        edited
    );
    let saved_snap = host.buffers().active_buffer().unwrap().unwrap();
    assert!(!saved_snap.is_dirty);
    assert!(saved_snap
        .path
        .as_ref()
        .expect("saved buffer must carry path")
        .ends_with("out/saved.md"));

    let recorded = topics.lock().unwrap().clone();
    assert!(
        recorded.iter().any(|t| t == "buffer:saved"),
        "expected buffer:saved event, got {recorded:?}"
    );
    assert!(
        recorded.iter().any(|t| t == "workspace:file_saved"),
        "expected workspace:file_saved event, got {recorded:?}"
    );
}

#[test]
fn core_save_file_defaults_to_existing_buffer_path() {
    let ws = Spec003TempWorkspace::new("save-existing");
    std::fs::write(ws.path.join("notes.txt"), "alpha").unwrap();
    let host = BrickHost::with_workspace(&ws.path);

    host.bus()
        .dispatch_command("core.open_file", json!({ "path": "notes.txt" }))
        .unwrap();
    let snap = host.buffers().active_buffer().unwrap().unwrap();
    host.buffers()
        .apply_edit(
            snap.id,
            TextEdit::Replace {
                start: 0,
                end: snap.content.len(),
                text: "alpha rewritten".to_string(),
            },
        )
        .unwrap();

    let res = host
        .bus()
        .dispatch_command("core.save_file", json!({}))
        .expect("core.save_file without path must reuse buffer path");
    assert_eq!(res["path"], "notes.txt");
    assert_eq!(
        std::fs::read_to_string(ws.path.join("notes.txt")).unwrap(),
        "alpha rewritten"
    );
}

#[test]
fn core_save_file_rejects_untitled_traversal_and_absolute_paths() {
    let host = BrickHost::new();
    host.buffers().create_untitled("welcome").unwrap();
    let err = host
        .bus()
        .dispatch_command("core.save_file", json!({}))
        .expect_err("saving an untitled buffer without a path must fail");
    assert!(matches!(err, BrickError::InvalidInput(_)), "got {err:?}");

    let ws = Spec003TempWorkspace::new("save-reject");
    std::fs::write(ws.path.join("notes.txt"), "alpha").unwrap();
    let host = BrickHost::with_workspace(&ws.path);
    host.bus()
        .dispatch_command("core.open_file", json!({ "path": "notes.txt" }))
        .unwrap();
    for bad_path in ["../escape.txt", "/etc/brickide-pwned", "nested/../../escape.txt", ".", "out/"] {
        let err = host
            .bus()
            .dispatch_command("core.save_file", json!({ "path": bad_path }))
            .expect_err(&format!("expected rejection for path '{bad_path}'"));
        assert!(
            matches!(err, BrickError::InvalidInput(_)),
            "path '{bad_path}' must be rejected, got {err:?}"
        );
    }
    assert!(!ws.path.join("escape.txt").exists());
}

#[test]
fn list_workspace_files_returns_bounded_relative_paths() {
    let ws = Spec003TempWorkspace::new("list-files");
    std::fs::write(ws.path.join("a.txt"), "a").unwrap();
    std::fs::create_dir_all(ws.path.join("src/deep")).unwrap();
    std::fs::write(ws.path.join("src/main.rs"), "fn main() {}").unwrap();
    std::fs::write(ws.path.join("src/deep/mod.rs"), "mod x;").unwrap();
    std::fs::create_dir_all(ws.path.join("target/release")).unwrap();
    std::fs::write(ws.path.join("target/release/junk.rs"), "junk").unwrap();
    std::fs::create_dir_all(ws.path.join(".git")).unwrap();
    std::fs::write(ws.path.join(".git/config"), "[core]").unwrap();
    std::fs::write(ws.path.join(".hidden-file"), "dot file").unwrap();

    let host = BrickHost::with_workspace(&ws.path);
    let files = host.list_workspace_files();
    assert!(files.contains(&"a.txt".to_string()), "got {files:?}");
    assert!(
        files.contains(&"src/main.rs".to_string()),
        "got {files:?}"
    );
    assert!(
        files.contains(&"src/deep/mod.rs".to_string()),
        "got {files:?}"
    );
    assert!(
        files.iter().all(|f| !f.starts_with("target/")
            && !f.starts_with(".git/")
            && !f.starts_with('.')),
        "noise directories must be skipped, got {files:?}"
    );
    assert!(files.len() <= 500);

    let no_workspace = BrickHost::new();
    assert!(
        no_workspace.list_workspace_files().is_empty(),
        "host without workspace root must list no files"
    );
}

#[test]
fn closing_active_buffer_publishes_active_changed_for_fallback() {
    let host = BrickHost::new();
    let topics = spec003_collect_topics(&host);
    let first = host.buffers().create_untitled("first").unwrap();
    let second = host.buffers().create_untitled("second").unwrap();
    host.buffers().set_active_buffer(second).unwrap();
    topics.lock().unwrap().clear();

    host.buffers().close(second).unwrap();
    let recorded = topics.lock().unwrap().clone();
    assert!(
        recorded.iter().any(|t| t == "buffer:closed"),
        "expected buffer:closed, got {recorded:?}"
    );
    assert!(
        recorded.iter().any(|t| t == "buffer:active_changed"),
        "expected buffer:active_changed after closing the active buffer, got {recorded:?}"
    );
    assert_eq!(host.buffers().active_buffer_id(), Some(first));
}

#[cfg(unix)]
#[test]
fn core_save_file_rejects_symlink_escapes_outside_workspace_root() {
    use std::os::unix::fs::symlink;

    let ws = Spec003TempWorkspace::new("save-symlink");
    std::fs::write(ws.path.join("notes.txt"), "alpha").unwrap();
    let outside_dir = std::env::temp_dir().join(format!(
        "brickide-spec003-outside-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&outside_dir);
    std::fs::create_dir_all(&outside_dir).unwrap();
    let outside_file = outside_dir.join("secret.txt");
    std::fs::write(&outside_file, "outside").unwrap();

    symlink(&outside_file, ws.path.join("linked.txt")).unwrap();
    symlink(&outside_dir, ws.path.join("dir_link")).unwrap();

    let host = BrickHost::with_workspace(&ws.path);
    host.bus()
        .dispatch_command("core.open_file", json!({ "path": "notes.txt" }))
        .unwrap();

    for bad_path in ["linked.txt", "dir_link/new.md"] {
        let err = host
            .bus()
            .dispatch_command("core.save_file", json!({ "path": bad_path }))
            .expect_err(&format!("expected symlink escape rejection for '{bad_path}'"));
        assert!(
            matches!(err, BrickError::InvalidInput(_)),
            "symlink escape '{bad_path}' must be rejected, got {err:?}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(&outside_file).unwrap(),
        "outside",
        "escaped write must not modify the outside target"
    );
    assert!(!outside_dir.join("new.md").exists());
    let _ = std::fs::remove_dir_all(&outside_dir);
}

#[test]
fn core_list_close_and_revert_buffer_commands_and_errors() {
    let ws = Spec003TempWorkspace::new("spec004-cmds");
    std::fs::write(ws.path.join("a.txt"), "alpha").unwrap();
    std::fs::write(ws.path.join("b.txt"), "beta").unwrap();

    let host = BrickHost::with_workspace(&ws.path);
    host.bus()
        .dispatch_command("core.open_file", json!({ "path": "a.txt" }))
        .unwrap();
    let b_res = host
        .bus()
        .dispatch_command("core.open_file", json!({ "path": "b.txt" }))
        .unwrap();
    let b_id = b_res["buffer_id"].as_u64().unwrap();

    // core.list_buffers returns ordered snapshots
    let list_res = host
        .bus()
        .dispatch_command("core.list_buffers", json!({}))
        .unwrap();
    let arr = list_res["buffers"].as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert!(arr[0]["id"].as_u64().unwrap() < arr[1]["id"].as_u64().unwrap());

    // Edit b.txt and revert via core.revert_buffer
    host.buffers()
        .apply_edit(
            brick_sdk::BufferId::new(b_id),
            TextEdit::Insert {
                offset: 4,
                text: "!".into(),
            },
        )
        .unwrap();
    let rev_res = host
        .bus()
        .dispatch_command("core.revert_buffer", json!({ "buffer_id": b_id }))
        .unwrap();
    assert_eq!(rev_res["buffer_id"], b_id);
    assert_eq!(
        host.buffers()
            .get(brick_sdk::BufferId::new(b_id))
            .unwrap()
            .content,
        "beta"
    );

    // core.close_buffer closes b_id
    host.bus()
        .dispatch_command("core.close_buffer", json!({ "buffer_id": b_id }))
        .unwrap();
    assert!(matches!(
        host.buffers().get(brick_sdk::BufferId::new(b_id)),
        Err(BrickError::NotFound(_))
    ));

    // Unknown buffer_id returns NotFound
    assert!(matches!(
        host.bus()
            .dispatch_command("core.close_buffer", json!({ "buffer_id": 99999 })),
        Err(BrickError::NotFound(_))
    ));
    assert!(matches!(
        host.bus()
            .dispatch_command("core.revert_buffer", json!({ "buffer_id": 99999 })),
        Err(BrickError::NotFound(_))
    ));
}

#[test]
fn core_open_and_reveal_dedupe_existing_buffer_by_path() {
    let ws = Spec003TempWorkspace::new("spec004-dedupe");
    std::fs::write(ws.path.join("a.txt"), "alpha").unwrap();
    std::fs::write(ws.path.join("b.txt"), "beta").unwrap();

    let host = BrickHost::with_workspace(&ws.path);
    let a1 = host
        .bus()
        .dispatch_command("core.open_file", json!({ "path": "a.txt" }))
        .unwrap();
    let a1_id = a1["buffer_id"].as_u64().unwrap();

    let b1 = host
        .bus()
        .dispatch_command("core.open_file", json!({ "path": "b.txt" }))
        .unwrap();
    let b1_id = b1["buffer_id"].as_u64().unwrap();
    assert_eq!(host.buffers().active_buffer_id().unwrap().as_u64(), b1_id);

    // Opening a.txt again must activate a1_id instead of creating a new buffer
    let a2 = host
        .bus()
        .dispatch_command("core.open_file", json!({ "path": "a.txt" }))
        .unwrap();
    assert_eq!(a2["buffer_id"].as_u64().unwrap(), a1_id);
    assert_eq!(host.buffers().active_buffer_id().unwrap().as_u64(), a1_id);
    assert_eq!(host.buffers().list().len(), 2);

    // Revealing b.txt must activate b1_id without creating a duplicate
    let b2 = host
        .bus()
        .dispatch_command("core.reveal_buffer", json!({ "path": "b.txt" }))
        .unwrap();
    assert_eq!(b2["buffer_id"].as_u64().unwrap(), b1_id);
    assert_eq!(host.buffers().active_buffer_id().unwrap().as_u64(), b1_id);
    assert_eq!(host.buffers().list().len(), 2);
}

#[test]
fn core_save_file_rejects_oversize_and_respects_explicit_buffer_id_and_event_fields() {
    let ws = Spec003TempWorkspace::new("spec004-save-checks");
    std::fs::write(ws.path.join("a.txt"), "alpha").unwrap();
    std::fs::write(ws.path.join("b.txt"), "beta").unwrap();

    let host = BrickHost::with_workspace(&ws.path);
    let events: Arc<Mutex<Vec<BrickEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_clone = Arc::clone(&events);
    host.bus()
        .subscribe(
            "test-save-listener",
            "workspace:file_saved",
            Arc::new(move |ev| {
                events_clone.lock().unwrap().push(ev.clone());
                Ok(())
            }),
        )
        .unwrap();

    let a_id = host
        .bus()
        .dispatch_command("core.open_file", json!({ "path": "a.txt" }))
        .unwrap()["buffer_id"]
        .as_u64()
        .unwrap();
    let _b_id = host
        .bus()
        .dispatch_command("core.open_file", json!({ "path": "b.txt" }))
        .unwrap()["buffer_id"]
        .as_u64()
        .unwrap();

    // Edit a.txt while b.txt is active, then save a.txt via explicit buffer_id
    host.buffers()
        .apply_edit(
            brick_sdk::BufferId::new(a_id),
            TextEdit::Insert {
                offset: 5,
                text: "2".into(),
            },
        )
        .unwrap();
    host.bus()
        .dispatch_command("core.save_file", json!({ "buffer_id": a_id }))
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(ws.path.join("a.txt")).unwrap(),
        "alpha2"
    );

    let evs = events.lock().unwrap();
    let saved_ev = evs.last().expect("expected workspace:file_saved");
    assert_eq!(saved_ev.payload["buffer_id"], a_id);
    assert_eq!(saved_ev.payload["path"], "a.txt");
    assert!(saved_ev.payload["bytes"].as_u64().unwrap() == 6);

    // Oversize (>1 MiB) rejection
    let big = "x".repeat(1024 * 1024 + 1);
    host.buffers()
        .apply_edit(
            brick_sdk::BufferId::new(a_id),
            TextEdit::Insert {
                offset: 0,
                text: big,
            },
        )
        .unwrap();
    let err = host
        .bus()
        .dispatch_command("core.save_file", json!({ "buffer_id": a_id }))
        .expect_err("expected oversize save rejection");
    assert!(matches!(err, BrickError::InvalidInput(_)));
}

#[test]
fn host_registered_commands_lists_core_and_brick_commands_without_duplicates() {
    let host = BrickHost::new();
    let cmds = host.bus().registered_commands();
    for expected in [
        "core.open_file",
        "core.save_file",
        "core.list_buffers",
        "core.close_buffer",
        "core.revert_buffer",
    ] {
        let info = cmds
            .iter()
            .find(|c| c.command == expected)
            .unwrap_or_else(|| panic!("missing core command {expected}"));
        assert_eq!(info.owner, "core");
    }

    // Load a brick registering a command, verify it appears, unload and verify it disappears.
    struct CmdBrick;
    impl BrickExtension for CmdBrick {
        fn id(&self) -> &str {
            "@test/cmd-brick"
        }
        fn on_load(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
            ctx.register_command("cmd.hello")?;
            Ok(())
        }
    }

    let manifest = brick_sdk::BrickManifest::from_toml(
        r#"
[brick]
id = "@test/cmd-brick"
name = "Cmd Brick"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[permissions]
capabilities = ["commands:register"]
"#,
    )
    .unwrap();
    host.load_brick(manifest, Arc::new(CmdBrick)).unwrap();
    let cmds = host.bus().registered_commands();
    assert!(cmds
        .iter()
        .any(|c| c.command == "cmd.hello" && c.owner == "@test/cmd-brick"));
    // Sorted and no duplicates
    let mut names: Vec<&str> = cmds.iter().map(|c| c.command.as_str()).collect();
    let len_before = names.len();
    names.dedup();
    assert_eq!(names.len(), len_before);

    host.unload_brick("@test/cmd-brick").unwrap();
    assert!(!host
        .bus()
        .registered_commands()
        .iter()
        .any(|c| c.command == "cmd.hello"));
}

#[test]
fn core_workspace_info_set_workspace_and_open_workspace_folder_semantics() {
    let host = BrickHost::new();

    // Initially null
    let info = host
        .bus()
        .dispatch_command("core.workspace_info", json!({}))
        .unwrap();
    assert_eq!(info["path"], serde_json::Value::Null);

    // Rejects missing or non-directory targets
    let err = host
        .bus()
        .dispatch_command(
            "core.set_workspace",
            json!({ "path": "/nonexistent/brickide/path/12345" }),
        )
        .unwrap_err();
    assert!(matches!(err, BrickError::InvalidInput(_)), "got {err:?}");

    let ws1 = Spec003TempWorkspace::new("ws-1");
    let file_in_ws1 = ws1.path.join("a.txt");
    std::fs::write(&file_in_ws1, "hello").unwrap();
    let err = host
        .bus()
        .dispatch_command("core.set_workspace", json!({ "path": file_in_ws1 }))
        .unwrap_err();
    assert!(matches!(err, BrickError::InvalidInput(_)), "got {err:?}");

    let events = Arc::new(Mutex::new(Vec::<(String, serde_json::Value)>::new()));
    let events_ref = Arc::clone(&events);
    host.bus()
        .subscribe(
            "test:ws-events",
            "workspace:*",
            Arc::new(move |ev| {
                events_ref
                    .lock()
                    .unwrap()
                    .push((ev.topic.clone(), ev.payload.clone()));
                Ok(())
            }),
        )
        .unwrap();

    let closed_events = Arc::new(Mutex::new(Vec::<u64>::new()));
    let closed_ref = Arc::clone(&closed_events);
    host.bus()
        .subscribe(
            "test:buf-closed",
            "buffer:closed",
            Arc::new(move |ev| {
                if let Some(id) = ev.payload["buffer_id"].as_u64() {
                    closed_ref.lock().unwrap().push(id);
                }
                Ok(())
            }),
        )
        .unwrap();

    // set_workspace canonicalizes, swaps root, keeps buffers open, emits workspace:root_changed
    let res = host
        .bus()
        .dispatch_command("core.set_workspace", json!({ "path": &ws1.path }))
        .unwrap();
    let canon1 = std::fs::canonicalize(&ws1.path)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(res["path"], canon1);
    assert_eq!(
        host.bus()
            .dispatch_command("core.workspace_info", json!({}))
            .unwrap()["path"],
        canon1
    );
    assert!(events
        .lock()
        .unwrap()
        .iter()
        .any(|(t, p)| t == "workspace:root_changed" && p["path"] == canon1));

    // Same-path no-op
    events.lock().unwrap().clear();
    host.bus()
        .dispatch_command("core.set_workspace", json!({ "path": &ws1.path }))
        .unwrap();
    assert!(
        events.lock().unwrap().is_empty(),
        "same-path set_workspace must be a no-op"
    );

    // Open a file in ws1
    host.bus()
        .dispatch_command("core.open_file", json!({ "path": "a.txt" }))
        .unwrap();
    let active_in_ws1 = host.buffers().active_buffer().unwrap().unwrap();
    assert_eq!(active_in_ws1.path.as_deref(), Some(file_in_ws1.canonicalize().unwrap().as_path()));

    // Switch via open_workspace_folder to ws2 -> closes out-of-root buffer and creates fresh untitled
    let ws2 = Spec003TempWorkspace::new("ws-2");
    let canon2 = std::fs::canonicalize(&ws2.path)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    host.bus()
        .dispatch_command("core.open_workspace_folder", json!({ "path": &ws2.path }))
        .unwrap();

    assert!(closed_events.lock().unwrap().contains(&active_in_ws1.id.as_u64()));
    let new_active = host
        .buffers()
        .active_buffer()
        .unwrap()
        .expect("fresh untitled buffer must be created");
    assert_ne!(new_active.id, active_in_ws1.id);
    assert!(new_active.path.is_none());
    assert_eq!(
        host.bus()
            .dispatch_command("core.workspace_info", json!({}))
            .unwrap()["path"],
        canon2
    );
}

#[test]
fn workspace_watcher_emits_file_events_buffer_stale_and_suppresses_noise_dirs() {
    let ws = Spec003TempWorkspace::new("watcher");
    let existing = ws.path.join("watched.txt");
    std::fs::write(&existing, "initial").unwrap();
    std::fs::create_dir_all(ws.path.join("target")).unwrap();

    let host = BrickHost::with_workspace(&ws.path);
    host.watch_workspace().unwrap();

    // Open watched.txt as a clean buffer
    host.bus()
        .dispatch_command("core.open_file", json!({ "path": "watched.txt" }))
        .unwrap();
    let buf_snap = host.buffers().active_buffer().unwrap().unwrap();

    let ws_events = Arc::new(Mutex::new(Vec::<(String, serde_json::Value)>::new()));
    let ws_ref = Arc::clone(&ws_events);
    host.bus()
        .subscribe(
            "test:watch-ws",
            "workspace:*",
            Arc::new(move |ev| {
                ws_ref
                    .lock()
                    .unwrap()
                    .push((ev.topic.clone(), ev.payload.clone()));
                Ok(())
            }),
        )
        .unwrap();

    let stale_events = Arc::new(Mutex::new(Vec::<serde_json::Value>::new()));
    let stale_ref = Arc::clone(&stale_events);
    host.bus()
        .subscribe(
            "test:watch-stale",
            "buffer:stale",
            Arc::new(move |ev| {
                stale_ref.lock().unwrap().push(ev.payload.clone());
                Ok(())
            }),
        )
        .unwrap();

    // Create, modify, delete, and noise-dir write
    let created_path = ws.path.join("created.txt");
    std::fs::write(&created_path, "new").unwrap();
    std::fs::write(&existing, "modified on disk").unwrap();
    std::fs::write(ws.path.join("target/ignored.txt"), "noise").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(250));
    std::fs::remove_file(&created_path).unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let has_created = ws_events
            .lock()
            .unwrap()
            .iter()
            .any(|(t, p)| t == "workspace:file_created" && p["path"] == "created.txt");
        let has_changed = ws_events
            .lock()
            .unwrap()
            .iter()
            .any(|(t, p)| t == "workspace:file_changed" && p["path"] == "watched.txt");
        let has_deleted = ws_events
            .lock()
            .unwrap()
            .iter()
            .any(|(t, p)| t == "workspace:file_deleted" && p["path"] == "created.txt");
        let has_stale = stale_events
            .lock()
            .unwrap()
            .iter()
            .any(|p| p["buffer_id"] == buf_snap.id.as_u64() && p["path"] == "watched.txt");
        if has_created && has_changed && has_deleted && has_stale {
            break;
        }
        if std::time::Instant::now() >= deadline {
            panic!(
                "timed out waiting for watcher events; ws_events={:?}, stale_events={:?}",
                ws_events.lock().unwrap(),
                stale_events.lock().unwrap()
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    // Noise dir must be suppressed
    assert!(
        !ws_events
            .lock()
            .unwrap()
            .iter()
            .any(|(_, p)| p["path"].as_str().unwrap_or("").contains("target/")),
        "noise dir events must be suppressed"
    );

    // Clean buffer must NOT be auto-reloaded
    let current = host.buffers().get(buf_snap.id).unwrap();
    assert_eq!(current.content, "initial");
}

#[test]
fn core_search_workspace_literal_regex_case_glob_caps_binary_and_errors() {
    // No workspace configured -> empty matches, truncated: false
    let no_ws_host = BrickHost::new();
    let no_ws_res = no_ws_host
        .bus()
        .dispatch_command("core.search_workspace", json!({ "query": "hello" }))
        .expect("search without workspace must succeed with empty matches");
    assert_eq!(no_ws_res["matches"], json!([]));
    assert_eq!(no_ws_res["truncated"], json!(false));

    let ws = Spec003TempWorkspace::new("search-ws");
    std::fs::create_dir_all(ws.path.join("src")).unwrap();
    std::fs::write(
        ws.path.join("src/main.rs"),
        "fn Alpha() {}\nlet alpha = 1;\n",
    )
    .unwrap();
    std::fs::write(ws.path.join("notes.txt"), "Alpha in notes\n").unwrap();
    // Binary/non-UTF-8 file should be skipped, not fatal
    std::fs::write(ws.path.join("binary.bin"), [0xff, 0xfe, 0x00, b'A']).unwrap();

    let host = BrickHost::with_workspace(&ws.path);

    // Blank query -> InvalidInput
    let blank_err = host
        .bus()
        .dispatch_command("core.search_workspace", json!({ "query": "   " }))
        .unwrap_err();
    assert!(matches!(blank_err, BrickError::InvalidInput(_)));

    // Invalid regex -> InvalidInput naming pattern
    let regex_err = host
        .bus()
        .dispatch_command(
            "core.search_workspace",
            json!({ "query": "[unclosed", "regex": true }),
        )
        .unwrap_err();
    assert!(matches!(regex_err, BrickError::InvalidInput(ref msg) if msg.contains("[unclosed")));

    // Case-insensitive literal search across all files
    let res = host
        .bus()
        .dispatch_command("core.search_workspace", json!({ "query": "alpha" }))
        .unwrap();
    let matches = res["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 3);
    assert_eq!(res["truncated"], json!(false));
    assert_eq!(matches[0]["path"], "notes.txt");
    assert_eq!(matches[0]["line"], 1);
    assert_eq!(matches[0]["column"], 1);
    assert!(matches[0]["preview"].as_str().unwrap().contains(">>Alpha<<"));

    // Case-sensitive + glob filter
    let res_cs = host
        .bus()
        .dispatch_command(
            "core.search_workspace",
            json!({ "query": "Alpha", "case_sensitive": true, "file_glob": "*.rs" }),
        )
        .unwrap();
    let cs_matches = res_cs["matches"].as_array().unwrap();
    assert_eq!(cs_matches.len(), 1);
    assert_eq!(cs_matches[0]["path"], "src/main.rs");
    assert_eq!(cs_matches[0]["line"], 1);

    // Regex search
    let res_re = host
        .bus()
        .dispatch_command(
            "core.search_workspace",
            json!({ "query": r"let\s+alpha\s*=\s*\d+", "regex": true }),
        )
        .unwrap();
    assert_eq!(res_re["matches"].as_array().unwrap().len(), 1);

    // Truncation at 500 matches
    let many_lines = "match_me\n".repeat(520);
    std::fs::write(ws.path.join("many.txt"), many_lines).unwrap();
    let res_trunc = host
        .bus()
        .dispatch_command("core.search_workspace", json!({ "query": "match_me" }))
        .unwrap();
    assert_eq!(res_trunc["matches"].as_array().unwrap().len(), 500);
    assert_eq!(res_trunc["truncated"], json!(true));
}

#[test]
fn core_buffer_replace_all_count_single_undo_and_errors() {
    let host = BrickHost::new();
    let id = host
        .buffers()
        .open_text(None, "foo bar foo baz Foo".to_string())
        .unwrap();
    host.buffers().set_active_buffer(id).unwrap();

    // Empty find -> InvalidInput
    let err = host
        .bus()
        .dispatch_command(
            "core.buffer_replace_all",
            json!({ "find": "", "replace": "x" }),
        )
        .unwrap_err();
    assert!(matches!(err, BrickError::InvalidInput(_)));

    // Zero-match no-op
    let zero_res = host
        .bus()
        .dispatch_command(
            "core.buffer_replace_all",
            json!({ "find": "missing", "replace": "x" }),
        )
        .unwrap();
    assert_eq!(zero_res["replacements"], json!(0));
    assert!(!host.buffers().get(id).unwrap().is_dirty);

    // Case-insensitive replace all -> 3 replacements, single undo step
    let res = host
        .bus()
        .dispatch_command(
            "core.buffer_replace_all",
            json!({ "find": "foo", "replace": "qux", "case_sensitive": false }),
        )
        .unwrap();
    assert_eq!(res["replacements"], json!(3));
    assert_eq!(host.buffers().get(id).unwrap().content, "qux bar qux baz qux");
    assert!(host.buffers().get(id).unwrap().is_dirty);

    // Single undo restores original content
    host.buffers().undo(id).unwrap();
    assert_eq!(host.buffers().get(id).unwrap().content, "foo bar foo baz Foo");
}

#[test]
fn core_reveal_buffer_opens_activates_and_clamps_cursor() {
    let ws = Spec003TempWorkspace::new("reveal-buf");
    std::fs::write(ws.path.join("hello.txt"), "line1\nline2\n").unwrap();
    let host = BrickHost::with_workspace(&ws.path);
    let initial_id = host.buffers().open_text(None, "initial").unwrap();
    host.buffers().set_active_buffer(initial_id).unwrap();

    let events = Arc::new(Mutex::new(Vec::new()));
    let events_clone = Arc::clone(&events);
    host.bus()
        .subscribe(
            "test-reveal",
            "buffer:active_changed",
            Arc::new(move |event| {
                events_clone.lock().unwrap().push((event.topic.clone(), event.payload.clone()));
                Ok(())
            }),
        )
        .unwrap();

    // Missing path -> error
    let err = host
        .bus()
        .dispatch_command("core.reveal_buffer", json!({ "path": "missing.txt" }));
    assert!(err.is_err());

    // Reveal with out-of-range line/column -> clamps instead of erroring
    let res = host
        .bus()
        .dispatch_command(
            "core.reveal_buffer",
            json!({ "path": "hello.txt", "line": 999, "column": 999 }),
        )
        .unwrap();
    let buf_id = brick_sdk::BufferId::new(res["buffer_id"].as_u64().unwrap());
    let snap = host.buffers().get(buf_id).unwrap();
    assert_eq!(host.buffers().active_buffer_id(), Some(buf_id));
    assert!(snap.cursor.line <= 2);
    assert!(events
        .lock()
        .unwrap()
        .iter()
        .any(|(t, _)| t == "buffer:active_changed"));
}
