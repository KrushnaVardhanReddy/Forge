use brick_sdk::{
    BrickContext, BrickError, BrickExtension, BrickManifest, BrickTier, BufferId, BufferSnapshot,
    Capability, FsEntry, HtmlFragment, RestartPolicy, SidecarConfig, SubscriptionId, TextEdit,
    UiSlot, WasmConfig,
};
use std::path::PathBuf;

#[test]
fn parse_valid_brick_manifest() {
    let toml_str = r#"
[brick]
id = "@official/file-explorer"
name = "File Explorer"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[ui]
slot = "LeftSidebar"
priority = 10

[permissions]
capabilities = ["fs:read", "events:subscribe", "ui:slot"]
"#;

    let manifest = BrickManifest::from_toml(toml_str).expect("valid manifest should parse");
    assert_eq!(manifest.brick.id, "@official/file-explorer");
    assert_eq!(manifest.brick.tier, BrickTier::Wasm);
    assert_eq!(manifest.ui.as_ref().unwrap().slot, UiSlot::LeftSidebar);
    assert_eq!(manifest.ui.as_ref().unwrap().priority, 10);
    assert!(manifest.has_capability(&Capability::FsRead));
    assert!(manifest.has_capability(&Capability::EventsSubscribe));
    assert!(manifest.has_capability(&Capability::UiSlot));
    assert!(!manifest.has_capability(&Capability::FsWrite));
}

#[test]
fn reject_unknown_capability_in_manifest() {
    let toml_str = r#"
[brick]
id = "@community/bad"
name = "Bad"
version = "0.1.0"
tier = "ui"

[permissions]
capabilities = ["kernel:root"]
"#;

    let err = BrickManifest::from_toml(toml_str).unwrap_err();
    assert!(matches!(err, BrickError::InvalidManifest(_)));
}

#[test]
fn reject_invalid_tier_in_manifest() {
    let toml_str = r#"
[brick]
id = "@community/bad-tier"
name = "Bad Tier"
version = "0.1.0"
tier = "electron"

[permissions]
capabilities = []
"#;

    let err = BrickManifest::from_toml(toml_str).unwrap_err();
    assert!(matches!(err, BrickError::InvalidManifest(_)));
}

#[test]
fn html_fragment_wraps_content() {
    let frag = HtmlFragment::new("<div x-data=\"{ open: true }\">Hello</div>");
    assert_eq!(frag.html(), "<div x-data=\"{ open: true }\">Hello</div>");
}


#[test]
fn reject_privileged_capabilities_on_ui_tier() {
    for cap in ["sidecar:spawn", "terminal:exec"] {
        let toml_str = format!(
            r#"
[brick]
id = "@community/ui-only"
version = "0.1.0"
tier = "ui"

[permissions]
capabilities = ["{cap}"]
"#
        );

        let err = BrickManifest::from_toml(&toml_str).unwrap_err();
        assert!(matches!(err, BrickError::InvalidManifest(_)));
    }
}

#[test]
fn capability_strings_roundtrip_and_slot_names_are_valid() {
    let caps = [
        (Capability::FsRead, "fs:read"),
        (Capability::FsWrite, "fs:write"),
        (Capability::BufferRead, "buffer:read"),
        (Capability::BufferWrite, "buffer:write"),
        (Capability::EventsSubscribe, "events:subscribe"),
        (Capability::EventsPublish, "events:publish"),
        (Capability::CommandsRegister, "commands:register"),
        (Capability::CommandsExecute, "commands:execute"),
        (Capability::UiSlot, "ui:slot"),
        (Capability::NetFetch, "net:fetch"),
        (Capability::TerminalExec, "terminal:exec"),
        (Capability::SidecarSpawn, "sidecar:spawn"),
    ];
    for (cap, s) in caps {
        assert_eq!(cap.as_str(), s);
        assert_eq!(s.parse::<Capability>().unwrap(), cap);
    }

    assert_eq!(UiSlot::LeftSidebar.slot_name(), "left-sidebar");
    assert_eq!(UiSlot::CommandPalette.slot_name(), "command-palette");
}

struct DummyCtx {
    id: &'static str,
    caps: Vec<Capability>,
}

impl BrickContext for DummyCtx {
    fn brick_id(&self) -> &str {
        self.id
    }

    fn has_capability(&self, cap: Capability) -> bool {
        self.caps.contains(&cap)
    }

    fn subscribe(&self, _topic_pattern: &str) -> Result<SubscriptionId, BrickError> {
        self.require_capability(Capability::EventsSubscribe)?;
        Ok(SubscriptionId::new(1))
    }

    fn emit_event(&self, _topic: &str, _payload: serde_json::Value) -> Result<(), BrickError> {
        self.require_capability(Capability::EventsPublish)
    }

    fn register_command(&self, _command: &str) -> Result<(), BrickError> {
        self.require_capability(Capability::CommandsRegister)
    }

    fn dispatch_command(
        &self,
        _command: &str,
        _payload: serde_json::Value,
    ) -> Result<serde_json::Value, BrickError> {
        self.require_capability(Capability::CommandsExecute)?;
        Ok(serde_json::Value::Null)
    }

    fn read_active_buffer(&self) -> Result<Option<BufferSnapshot>, BrickError> {
        self.require_capability(Capability::BufferRead)?;
        Ok(None)
    }

    fn read_buffer(&self, _id: BufferId) -> Result<BufferSnapshot, BrickError> {
        self.require_capability(Capability::BufferRead)?;
        Err(BrickError::NotFound("no buffer".into()))
    }

    fn apply_buffer_edit(&self, _id: BufferId, _edit: TextEdit) -> Result<u64, BrickError> {
        self.require_capability(Capability::BufferWrite)?;
        Ok(1)
    }

    fn request_slot_refresh(&self, _slot: UiSlot) -> Result<(), BrickError> {
        self.require_capability(Capability::UiSlot)
    }

    fn workspace_root(&self) -> Option<PathBuf> {
        None
    }

    fn fs_list_dir(&self, _rel_path: &str) -> Result<Vec<FsEntry>, BrickError> {
        self.require_capability(Capability::FsRead)?;
        Ok(Vec::new())
    }

    fn fs_read_file(&self, _rel_path: &str) -> Result<String, BrickError> {
        self.require_capability(Capability::FsRead)?;
        Err(BrickError::NotFound("no workspace".into()))
    }
}

struct MinimalExtension;

impl BrickExtension for MinimalExtension {
    fn id(&self) -> &str {
        "@test/minimal"
    }

    fn on_load(&self, _ctx: &dyn BrickContext) -> Result<(), BrickError> {
        Ok(())
    }
}

#[test]
fn brick_context_require_capability_enforces_permissions() {
    let ctx = DummyCtx {
        id: "@test/limited",
        caps: vec![Capability::BufferRead],
    };

    assert!(ctx.read_active_buffer().is_ok());
    assert_eq!(
        ctx.apply_buffer_edit(
            BufferId::new(1),
            TextEdit::Insert {
                offset: 0,
                text: "x".into(),
            }
        ),
        Err(BrickError::PermissionDenied {
            brick_id: "@test/limited".into(),
            capability: Capability::BufferWrite,
        })
    );
    assert_eq!(
        ctx.subscribe("buffer:*"),
        Err(BrickError::PermissionDenied {
            brick_id: "@test/limited".into(),
            capability: Capability::EventsSubscribe,
        })
    );

    let ext = MinimalExtension;
    assert!(ext.on_load(&ctx).is_ok());
    assert!(ext.on_unload(&ctx).is_ok());
    assert!(ext.render_slot(UiSlot::LeftSidebar, &ctx).unwrap().is_none());
}

#[test]
fn reject_reserved_core_brick_ids_in_manifest() {
    for reserved_id in ["core", "core:file-saved-hook", "core:anything", " core "] {
        let toml_str = format!(
            r#"
[brick]
id = "{reserved_id}"
version = "0.1.0"
tier = "ui"
"#
        );

        let err = BrickManifest::from_toml(&toml_str).unwrap_err();
        assert!(
            matches!(err, BrickError::InvalidManifest(_)),
            "expected InvalidManifest for '{reserved_id}', got {err:?}"
        );
    }
}

#[test]
fn parse_extended_manifest_defaults_and_tier_configs() {
    let ui_manifest = BrickManifest::from_toml(
        r#"
[brick]
id = "@official/welcome-panel"
version = "0.1.0"
tier = "ui"

[ui]
slot = "RightSidebar"

[permissions]
capabilities = ["ui:slot"]
"#,
    )
    .unwrap();
    assert!(ui_manifest.brick.enabled);
    assert_eq!(ui_manifest.ui.as_ref().unwrap().entry, None);
    assert_eq!(ui_manifest.ui.as_ref().unwrap().entry_or_default(), "ui/index.html");
    assert_eq!(ui_manifest.wasm, None);
    assert_eq!(ui_manifest.sidecar, None);

    let wasm_manifest = BrickManifest::from_toml(
        r#"
[brick]
id = "@official/file-explorer"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"
enabled = false

[wasm]
entry = "custom/explorer.wasm"
memory_limit_bytes = 8388608
fuel_limit = 1000000

[permissions]
capabilities = ["fs:read"]
"#,
    )
    .unwrap();
    assert!(!wasm_manifest.brick.enabled);
    assert_eq!(
        wasm_manifest.wasm,
        Some(WasmConfig {
            entry: "custom/explorer.wasm".to_string(),
            memory_limit_bytes: 8_388_608,
            fuel_limit: 1_000_000,
            abi: 1,
        })
    );

    let wasm_default_manifest = BrickManifest::from_toml(
        r#"
[brick]
id = "@official/wasm-default"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[wasm]
"#,
    )
    .unwrap();
    assert_eq!(wasm_default_manifest.wasm, Some(WasmConfig::default()));

    let sidecar_manifest = BrickManifest::from_toml(
        r#"
[brick]
id = "@official/git-status-sidecar"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"

[ui]
slot = "RightSidebar"
priority = 30

[permissions]
capabilities = ["sidecar:spawn", "fs:read", "ui:slot"]

[sidecar]
command = "./bin/server"
args = ["--stdio"]
startup_timeout_ms = 3000
restart_policy = "on_failure"

[sidecar.env]
GIT_OPTIONAL_LOCKS = "0"
"#,
    )
    .unwrap();
    let sidecar = sidecar_manifest.sidecar.unwrap();
    assert_eq!(sidecar.command, "./bin/server");
    assert_eq!(sidecar.args, vec!["--stdio".to_string()]);
    assert_eq!(sidecar.startup_timeout_ms, 3000);
    assert_eq!(sidecar.restart_policy, RestartPolicy::OnFailure);
    assert_eq!(
        sidecar.env.get("GIT_OPTIONAL_LOCKS").map(String::as_str),
        Some("0")
    );
    assert_eq!(
        SidecarConfig {
            command: "./bin/server".into(),
            args: vec![],
            env: Default::default(),
            startup_timeout_ms: 5000,
            restart_policy: RestartPolicy::Never,
        }
        .restart_policy,
        RestartPolicy::Never
    );
}

#[test]
fn validate_rejects_mismatched_tier_tables_and_capabilities() {
    // Tier 1 cannot declare [wasm] or [sidecar]
    let ui_with_wasm = BrickManifest::from_toml(
        r#"
[brick]
id = "@test/ui-wasm"
version = "0.1.0"
tier = "ui"

[wasm]
entry = "plugin.wasm"
"#,
    );
    assert!(matches!(ui_with_wasm, Err(BrickError::InvalidManifest(_))));

    let ui_with_sidecar = BrickManifest::from_toml(
        r#"
[brick]
id = "@test/ui-sidecar"
version = "0.1.0"
tier = "ui"

[sidecar]
command = "./bin/server"
"#,
    );
    assert!(matches!(ui_with_sidecar, Err(BrickError::InvalidManifest(_))));

    // Tier 2 cannot declare [sidecar] or request sidecar:spawn / terminal:exec
    let wasm_with_sidecar = BrickManifest::from_toml(
        r#"
[brick]
id = "@test/wasm-sidecar"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[sidecar]
command = "./bin/server"
"#,
    );
    assert!(matches!(wasm_with_sidecar, Err(BrickError::InvalidManifest(_))));

    for cap in ["sidecar:spawn", "terminal:exec"] {
        let wasm_priv = BrickManifest::from_toml(&format!(
            r#"
[brick]
id = "@test/wasm-priv"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"

[permissions]
capabilities = ["{cap}"]
"#
        ));
        assert!(
            matches!(wasm_priv, Err(BrickError::InvalidManifest(_))),
            "expected InvalidManifest for wasm requesting {cap}"
        );
    }

    // Tier 3 cannot declare [wasm], must include [sidecar] with non-empty command, and must request sidecar:spawn
    let sidecar_with_wasm = BrickManifest::from_toml(
        r#"
[brick]
id = "@test/sidecar-wasm"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"

[permissions]
capabilities = ["sidecar:spawn"]

[wasm]
entry = "plugin.wasm"

[sidecar]
command = "./bin/server"
"#,
    );
    assert!(matches!(sidecar_with_wasm, Err(BrickError::InvalidManifest(_))));

    let sidecar_missing_table = BrickManifest::from_toml(
        r#"
[brick]
id = "@test/sidecar-no-table"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"

[permissions]
capabilities = ["sidecar:spawn"]
"#,
    );
    assert!(matches!(
        sidecar_missing_table,
        Err(BrickError::InvalidManifest(_))
    ));

    let sidecar_empty_cmd = BrickManifest::from_toml(
        r#"
[brick]
id = "@test/sidecar-empty-cmd"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"

[permissions]
capabilities = ["sidecar:spawn"]

[sidecar]
command = "   "
"#,
    );
    assert!(matches!(
        sidecar_empty_cmd,
        Err(BrickError::InvalidManifest(_))
    ));

    let sidecar_missing_cap = BrickManifest::from_toml(
        r#"
[brick]
id = "@test/sidecar-no-cap"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"

[permissions]
capabilities = ["fs:read"]

[sidecar]
command = "./bin/server"
"#,
    );
    assert!(matches!(
        sidecar_missing_cap,
        Err(BrickError::InvalidManifest(_))
    ));
}

#[test]
fn fs_entry_serializes_and_brick_context_fs_methods_enforce_fs_read() {
    let entry = FsEntry {
        name: "main.rs".to_string(),
        path: "src/main.rs".to_string(),
        is_dir: false,
        size_bytes: 128,
    };
    let json_str = serde_json::to_string(&entry).unwrap();
    let decoded: FsEntry = serde_json::from_str(&json_str).unwrap();
    assert_eq!(decoded, entry);

    let denied_ctx = DummyCtx {
        id: "@test/no-fs",
        caps: vec![Capability::BufferRead],
    };
    assert_eq!(
        denied_ctx.fs_list_dir("."),
        Err(BrickError::PermissionDenied {
            brick_id: "@test/no-fs".into(),
            capability: Capability::FsRead,
        })
    );
    assert_eq!(
        denied_ctx.fs_read_file("Cargo.toml"),
        Err(BrickError::PermissionDenied {
            brick_id: "@test/no-fs".into(),
            capability: Capability::FsRead,
        })
    );

    let allowed_ctx = DummyCtx {
        id: "@test/with-fs",
        caps: vec![Capability::FsRead],
    };
    assert!(allowed_ctx.fs_list_dir(".").is_ok());
    assert!(matches!(
        allowed_ctx.fs_read_file("Cargo.toml"),
        Err(BrickError::NotFound(_))
    ));
}

#[test]
fn wasm_abi_packing_envelopes_and_dispatch_helpers_roundtrip() {
    use brick_sdk::wasm::{
        dealloc_raw, escape_html, pack_ptr_len, unpack_ptr_len, GuestCommandResponse,
        GuestRenderResponse, GuestStatusResponse, HostErrorPayload, HostResponse,
    };

    let packed = pack_ptr_len(0x1234_5678, 42);
    assert_eq!(unpack_ptr_len(packed), (0x1234_5678, 42));

    let neg_ptr = pack_ptr_len(-4, 16);
    assert_eq!(unpack_ptr_len(neg_ptr), (-4, 16));

    let err = BrickError::PermissionDenied {
        brick_id: "@test/wasm".to_string(),
        capability: Capability::FsRead,
    };
    let payload = HostErrorPayload::from_brick_error(&err);
    let err_json = serde_json::to_string(&HostResponse::<()>::Err { error: payload }).unwrap();
    let decoded: HostResponse<()> = serde_json::from_str(&err_json).unwrap();
    match decoded {
        HostResponse::Err { error } => assert_eq!(error.into_brick_error(), err),
        HostResponse::Ok { .. } => panic!("expected error envelope"),
    }

    let opt_err: HostResponse<Option<BufferSnapshot>> = serde_json::from_str(&err_json).unwrap();
    assert!(matches!(opt_err, HostResponse::Err { .. }));

    let ok_json = serde_json::to_string(&HostResponse::Ok { ok: () }).unwrap();
    assert!(matches!(
        serde_json::from_str::<HostResponse<()>>(&ok_json).unwrap(),
        HostResponse::Ok { ok: () }
    ));

    let status: GuestStatusResponse = serde_json::from_str(r#"{"ok":true}"#).unwrap();
    assert_eq!(status, GuestStatusResponse::Ok { ok: true });

    let render: GuestRenderResponse = serde_json::from_str(r#"{"html":null}"#).unwrap();
    assert_eq!(render, GuestRenderResponse::Html { html: None });

    let cmd: GuestCommandResponse = serde_json::from_str(r#"{"value":{"count":3}}"#).unwrap();
    assert_eq!(
        cmd,
        GuestCommandResponse::Value {
            value: serde_json::json!({ "count": 3 })
        }
    );

    assert_eq!(
        escape_html("<script>\"a\" & 'b'</script>"),
        "&lt;script&gt;&quot;a&quot; &amp; &#39;b&#39;&lt;/script&gt;"
    );

    // Ensure alloc/dealloc handles zero/negative safely
    assert_eq!(brick_sdk::wasm::alloc_raw(0), 0);
    assert_eq!(brick_sdk::wasm::alloc_raw(-1), 0);
    unsafe { dealloc_raw(0, 10) };
}

#[test]
fn manifest_enforces_sdk_version_wasm_abi_and_theme_table() {
    // Missing [brick].sdk is rejected for wasm/sidecar, allowed (with warning) for ui
    let wasm_missing_sdk = BrickManifest::from_toml(
        r#"
[brick]
id = "@test/wasm-no-sdk"
version = "0.1.0"
tier = "wasm"

[wasm]
abi = 1

[permissions]
capabilities = ["fs:read"]
"#,
    );
    assert!(wasm_missing_sdk.is_err(), "wasm without sdk must be rejected");

    let ui_missing_sdk = BrickManifest::from_toml(
        r#"
[brick]
id = "@test/ui-no-sdk"
version = "0.1.0"
tier = "ui"

[permissions]
capabilities = ["ui:slot"]
"#,
    );
    assert!(ui_missing_sdk.is_ok(), "ui without sdk should warn, not fail");

    // Incompatible sdk version is rejected
    let bad_sdk = BrickManifest::from_toml(
        r#"
[brick]
id = "@test/bad-sdk"
version = "0.1.0"
tier = "ui"
sdk = "^2.0"

[permissions]
capabilities = ["ui:slot"]
"#,
    );
    assert!(bad_sdk.is_err(), "incompatible sdk ^2.0 must be rejected");

    // [wasm].abi mismatch is rejected
    let bad_abi = BrickManifest::from_toml(
        r#"
[brick]
id = "@test/bad-abi"
version = "0.1.0"
tier = "wasm"
sdk = "^0.1"
sdk = "^0.1"

[wasm]
abi = 99

[permissions]
capabilities = ["fs:read"]
"#,
    );
    assert!(bad_abi.is_err(), "wasm abi != 1 must be rejected");

    // [theme] table parsing
    let theme = BrickManifest::from_toml(
        r##"
[brick]
id = "@test/nord"
version = "0.1.0"
tier = "ui"
sdk = "^0.1"

[theme]
name = "Nord"
vars = { bg = "#2e3440", fg = "#eceff4" }

[permissions]
capabilities = ["ui:slot"]
"##,
    )
    .expect("valid theme manifest");
    assert!(theme.is_theme());
    let theme_cfg = theme.theme.as_ref().expect("theme config");
    assert_eq!(theme_cfg.name, "Nord");
    assert_eq!(theme_cfg.vars.get("bg").map(String::as_str), Some("#2e3440"));
}
