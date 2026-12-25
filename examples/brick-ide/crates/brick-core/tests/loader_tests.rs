use brick_core::loader::{
    confine_package_path, BrickInstaller, BrickLoader, BrickUserConfig, DiscoveryConfig,
    UiOnlyBrickAdapter,
};
use brick_core::BrickHost;
use brick_sdk::{
    BrickContext, BrickError, BrickExtension, BrickManifest, Capability, FsEntry, UiSlot,
};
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
            "brickide-{prefix}-{}-{id}",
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

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

struct FsProbeBrick {
    id: &'static str,
    observed_entries: Arc<Mutex<Vec<FsEntry>>>,
    observed_content: Arc<Mutex<Option<String>>>,
}

impl FsProbeBrick {
    fn new(id: &'static str) -> Self {
        Self {
            id,
            observed_entries: Arc::new(Mutex::new(Vec::new())),
            observed_content: Arc::new(Mutex::new(None)),
        }
    }
}

impl BrickExtension for FsProbeBrick {
    fn id(&self) -> &str {
        self.id
    }

    fn on_load(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
        let entries = ctx.fs_list_dir(".")?;
        *self.observed_entries.lock().unwrap() = entries;
        let text = ctx.fs_read_file("src/main.rs")?;
        *self.observed_content.lock().unwrap() = Some(text);
        Ok(())
    }
}

#[test]
fn core_context_fs_read_enforces_capability_and_workspace_jail() {
    let ws = TempDir::new("ws-jail");
    let outside = TempDir::new("ws-outside");
    write_file(&ws.path().join("src/main.rs"), "fn main() {}\n");
    write_file(&ws.path().join("README.md"), "# BrickIDE\n");
    write_file(&outside.path().join("secret.txt"), "top secret");

    #[cfg(unix)]
    std::os::unix::fs::symlink(
        outside.path().join("secret.txt"),
        ws.path().join("escape_link.txt"),
    )
    .unwrap();

    // Missing capability fails before touching filesystem
    let host_no_cap = BrickHost::with_workspace(ws.path());
    let no_cap_err = host_no_cap
        .load_brick_from_toml(
            r#"
[brick]
id = "@test/fs-denied"
version = "0.1.0"
tier = "ui"
[permissions]
capabilities = ["buffer:read"]
"#,
            Arc::new(FsProbeBrick::new("@test/fs-denied")),
        )
        .unwrap_err();
    assert_eq!(
        no_cap_err,
        BrickError::PermissionDenied {
            brick_id: "@test/fs-denied".into(),
            capability: Capability::FsRead,
        }
    );

    // Unconfigured workspace_root returns NotFound
    let host_no_ws = BrickHost::new();
    let no_ws_err = host_no_ws
        .load_brick_from_toml(
            r#"
[brick]
id = "@test/no-ws"
version = "0.1.0"
tier = "ui"
[permissions]
capabilities = ["fs:read"]
"#,
            Arc::new(FsProbeBrick::new("@test/no-ws")),
        )
        .unwrap_err();
    assert!(matches!(no_ws_err, BrickError::NotFound(_)));

    // Configured workspace reads validly and blocks traversal / absolute / symlink / binary / oversized
    let host = BrickHost::with_workspace(ws.path());
    let probe = Arc::new(FsProbeBrick::new("@test/fs-ok"));
    host.load_brick_from_toml(
        r#"
[brick]
id = "@test/fs-ok"
version = "0.1.0"
tier = "ui"
[permissions]
capabilities = ["fs:read"]
"#,
        Arc::clone(&probe) as Arc<dyn BrickExtension>,
    )
    .unwrap();

    assert_eq!(
        probe.observed_content.lock().unwrap().as_deref(),
        Some("fn main() {}\n")
    );
    let entries = probe.observed_entries.lock().unwrap();
    assert!(entries
        .iter()
        .any(|e| e.name == "src" && e.path == "src" && e.is_dir));
    assert!(entries
        .iter()
        .any(|e| e.name == "README.md" && e.path == "README.md" && !e.is_dir));

    // Probe security rejections via a second brick that records check results
    struct JailBreakerBrick;
    impl BrickExtension for JailBreakerBrick {
        fn id(&self) -> &str {
            "@test/jail-breaker"
        }

        fn on_load(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
            assert!(ctx.workspace_root().is_some());
            assert!(matches!(
                ctx.fs_read_file("../outside.txt"),
                Err(BrickError::InvalidInput(_))
            ));
            assert!(matches!(
                ctx.fs_list_dir(".."),
                Err(BrickError::InvalidInput(_))
            ));
            assert!(matches!(
                ctx.fs_read_file("/etc/passwd"),
                Err(BrickError::InvalidInput(_))
            ));
            #[cfg(unix)]
            assert!(matches!(
                ctx.fs_read_file("escape_link.txt"),
                Err(BrickError::InvalidInput(_))
            ));
            assert!(matches!(
                ctx.fs_read_file("src"),
                Err(BrickError::InvalidInput(_))
            ));
            assert!(matches!(
                ctx.fs_read_file("binary.bin"),
                Err(BrickError::InvalidInput(_))
            ));
            assert!(matches!(
                ctx.fs_read_file("huge.txt"),
                Err(BrickError::InvalidInput(_))
            ));
            Ok(())
        }
    }

    fs::write(ws.path().join("binary.bin"), [0xff, 0xfe, 0x00, 0x80]).unwrap();
    fs::write(ws.path().join("huge.txt"), vec![b'a'; 1024 * 1024 + 1]).unwrap();

    host.load_brick_from_toml(
        r#"
[brick]
id = "@test/jail-breaker"
version = "0.1.0"
tier = "ui"
[permissions]
capabilities = ["fs:read"]
"#,
        Arc::new(JailBreakerBrick),
    )
    .unwrap();
}

#[test]
fn core_open_file_command_opens_workspace_file_into_active_buffer() {
    let ws = TempDir::new("open-file");
    write_file(&ws.path().join("notes/todo.md"), "// TODO: test open_file\n");

    let host = BrickHost::with_workspace(ws.path());
    assert_eq!(host.bus().command_count(), 0);

    let res = host
        .bus()
        .dispatch_command("core.open_file", json!({ "path": "notes/todo.md" }))
        .unwrap();
    assert!(res["buffer_id"].as_u64().is_some());

    let active = host.buffers().active_buffer().unwrap().unwrap();
    assert_eq!(active.content, "// TODO: test open_file\n");

    // Traversal through core.open_file is rejected
    let err = host
        .bus()
        .dispatch_command("core.open_file", json!({ "path": "../secret.txt" }))
        .unwrap_err();
    assert!(matches!(err, BrickError::InvalidInput(_)));

    // Calling core.open_file from a Brick without fs:read is denied
    struct OpenFileNoFsBrick;
    impl BrickExtension for OpenFileNoFsBrick {
        fn id(&self) -> &str {
            "@test/open-no-fs"
        }

        fn on_load(&self, ctx: &dyn BrickContext) -> Result<(), BrickError> {
            assert_eq!(
                ctx.dispatch_command("core.open_file", json!({ "path": "notes/todo.md" })),
                Err(BrickError::PermissionDenied {
                    brick_id: "@test/open-no-fs".into(),
                    capability: Capability::FsRead,
                })
            );
            Ok(())
        }
    }

    host.load_brick_from_toml(
        r#"
[brick]
id = "@test/open-no-fs"
version = "0.1.0"
tier = "ui"
[permissions]
capabilities = ["commands:execute"]
"#,
        Arc::new(OpenFileNoFsBrick),
    )
    .unwrap();
}

#[test]
fn ui_only_brick_adapter_loads_renders_hot_reloads_and_confines_paths() {
    let ws = TempDir::new("ui-adapter");
    let outside = TempDir::new("ui-outside");
    write_file(&outside.path().join("secret.html"), "<div>secret</div>");

    let brick_dir = ws.path().join("bricks/hello-panel");
    write_file(
        &brick_dir.join("brick.toml"),
        r#"
[brick]
id = "@test/hello-panel"
name = "Hello Panel"
version = "0.1.0"
tier = "ui"

[ui]
slot = "RightSidebar"
priority = 5

[permissions]
capabilities = ["ui:slot"]
"#,
    );
    write_file(
        &brick_dir.join("ui/index.html"),
        "<div x-data=\"{ v: 1 }\">Hello v1</div>",
    );

    let manifest =
        BrickManifest::from_toml(&fs::read_to_string(brick_dir.join("brick.toml")).unwrap())
            .unwrap();
    let adapter = Arc::new(UiOnlyBrickAdapter::new(manifest.clone(), &brick_dir).unwrap());
    let host = BrickHost::new();
    host.load_brick(manifest, adapter).unwrap();

    let rendered_v1 = host.slots().render_slot(UiSlot::RightSidebar).unwrap();
    assert!(rendered_v1.html().contains("Hello v1"));
    assert!(host
        .slots()
        .render_slot(UiSlot::LeftSidebar)
        .unwrap()
        .html()
        .contains("slot-left-sidebar"));

    // Hot-reload on disk without restarting BrickHost
    write_file(
        &brick_dir.join("ui/index.html"),
        "<div x-data=\"{ v: 2 }\">Hello v2</div>",
    );
    let rendered_v2 = host.slots().render_slot(UiSlot::RightSidebar).unwrap();
    assert!(rendered_v2.html().contains("Hello v2"));

    // Path traversal rejection in [ui].entry
    let traversal_manifest = BrickManifest::from_toml(
        r#"
[brick]
id = "@test/traversal"
version = "0.1.0"
tier = "ui"

[ui]
slot = "RightSidebar"
entry = "../../secret.html"

[permissions]
capabilities = ["ui:slot"]
"#,
    )
    .unwrap();
    let err = UiOnlyBrickAdapter::new(traversal_manifest, &brick_dir)
        .err()
        .expect("traversal must fail");
    assert!(matches!(err, BrickError::InvalidManifest(_)));

    // Symlink escape rejection in confine_package_path
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            outside.path().join("secret.html"),
            brick_dir.join("ui/escape.html"),
        )
        .unwrap();
        let sym_err = confine_package_path(&brick_dir, "ui/escape.html").unwrap_err();
        assert!(matches!(sym_err, BrickError::InvalidManifest(_)));
    }
}

#[test]
fn brick_loader_discovers_deterministically_isolates_errors_and_handles_overrides() {
    let ws = TempDir::new("loader-ws");
    let user_plugins = TempDir::new("loader-plugins");

    // Non-brick file and dir without brick.toml should be ignored cleanly
    write_file(&ws.path().join("bricks/README.txt"), "ignore me");
    fs::create_dir_all(ws.path().join("bricks/empty-dir")).unwrap();

    // Workspace brick: @test/alpha (priority 20)
    write_file(
        &ws.path().join("bricks/alpha/brick.toml"),
        r#"
[brick]
id = "@test/alpha"
version = "0.1.0"
tier = "ui"

[ui]
slot = "LeftSidebar"
priority = 20

[permissions]
capabilities = ["ui:slot"]
"#,
    );
    write_file(
        &ws.path().join("bricks/alpha/ui/index.html"),
        "<div>workspace alpha</div>",
    );

    // Disabled workspace brick
    write_file(
        &ws.path().join("bricks/disabled-brick/brick.toml"),
        r#"
[brick]
id = "@test/disabled"
version = "0.1.0"
tier = "ui"
enabled = false

[ui]
slot = "LeftSidebar"

[permissions]
capabilities = ["ui:slot"]
"#,
    );

    // Corrupt workspace brick
    write_file(
        &ws.path().join("bricks/broken-brick/brick.toml"),
        "this is = [not valid toml",
    );

    // User-installed brick: @test/beta and duplicate @test/alpha
    write_file(
        &user_plugins.path().join("beta/brick.toml"),
        r#"
[brick]
id = "@test/beta"
version = "0.1.0"
tier = "ui"

[ui]
slot = "LeftSidebar"
priority = 10

[permissions]
capabilities = ["ui:slot"]
"#,
    );
    write_file(
        &user_plugins.path().join("beta/ui/index.html"),
        "<div>user beta</div>",
    );

    write_file(
        &user_plugins.path().join("alpha-dup/brick.toml"),
        r#"
[brick]
id = "@test/alpha"
version = "0.2.0"
tier = "ui"

[ui]
slot = "LeftSidebar"

[permissions]
capabilities = ["ui:slot"]
"#,
    );
    write_file(
        &user_plugins.path().join("alpha-dup/ui/index.html"),
        "<div>user alpha override</div>",
    );

    // Default: allow_workspace_override = false -> duplicate emits brick:error and fails
    let host = BrickHost::with_workspace(ws.path());
    let errors = Arc::new(Mutex::new(Vec::new()));
    let errors_c = Arc::clone(&errors);
    host.bus()
        .subscribe(
            "test-err-watch",
            "brick:error",
            Arc::new(move |ev| {
                errors_c.lock().unwrap().push(ev.clone());
                Ok(())
            }),
        )
        .unwrap();

    let mut config = DiscoveryConfig::with_workspace(ws.path());
    config.user_plugins_dir = Some(user_plugins.path().to_path_buf());

    let report = BrickLoader::load_all(&host, &config);
    assert_eq!(report.loaded, vec!["@test/alpha", "@test/beta"]);
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.failed.len(), 2); // broken-brick + alpha-dup
    assert_eq!(errors.lock().unwrap().len(), 2);
    assert!(host
        .slots()
        .render_slot(UiSlot::LeftSidebar)
        .unwrap()
        .html()
        .contains("workspace alpha"));

    // With allow_workspace_override = true -> alpha-dup is skipped cleanly without error
    let host2 = BrickHost::with_workspace(ws.path());
    let errors2 = Arc::new(Mutex::new(Vec::new()));
    let errors2_c = Arc::clone(&errors2);
    host2
        .bus()
        .subscribe(
            "test-err-watch",
            "brick:error",
            Arc::new(move |ev| {
                errors2_c.lock().unwrap().push(ev.clone());
                Ok(())
            }),
        )
        .unwrap();

    config.allow_workspace_override = true;
    let report2 = BrickLoader::load_all(&host2, &config);
    assert_eq!(report2.loaded, vec!["@test/alpha", "@test/beta"]);
    assert_eq!(report2.skipped.len(), 2); // disabled-brick + alpha-dup
    assert_eq!(report2.failed.len(), 1); // only broken-brick
    assert_eq!(errors2.lock().unwrap().len(), 1);
}

#[test]
fn brick_installer_validates_installs_lists_and_removes_packages() {
    let src = TempDir::new("installer-src");
    let plugins = TempDir::new("installer-dest");

    let valid_pkg = src.path().join("my-welcome");
    write_file(
        &valid_pkg.join("brick.toml"),
        r#"
[brick]
id = "@community/my-welcome"
version = "0.1.0"
tier = "ui"

[ui]
slot = "RightSidebar"

[permissions]
capabilities = ["ui:slot"]
"#,
    );
    write_file(&valid_pkg.join("ui/index.html"), "<div>Hi</div>");

    let invalid_pkg = src.path().join("bad-pkg");
    write_file(&invalid_pkg.join("brick.toml"), "invalid toml");

    let installer = BrickInstaller::new(plugins.path());
    assert!(installer.install(&invalid_pkg, None).is_err());
    assert!(installer.list().unwrap().is_empty());

    let installed = installer.install(&valid_pkg, Some("custom-welcome")).unwrap();
    assert_eq!(installed.name, "custom-welcome");
    assert_eq!(installed.manifest.brick.id, "@community/my-welcome");
    assert!(plugins.path().join("custom-welcome/ui/index.html").is_file());

    // Duplicate install name is rejected
    assert!(matches!(
        installer.install(&valid_pkg, Some("custom-welcome")),
        Err(BrickError::AlreadyExists(_))
    ));

    let listed = installer.list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "custom-welcome");

    // Unsafe removal path is rejected
    assert!(matches!(
        installer.remove("../escape"),
        Err(BrickError::InvalidInput(_))
    ));

    installer.remove("custom-welcome").unwrap();
    assert!(installer.list().unwrap().is_empty());

    // Sidecar package preserves executable permissions on Unix
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let sidecar_pkg = src.path().join("my-sidecar");
        write_file(
            &sidecar_pkg.join("brick.toml"),
            r#"
[brick]
id = "@community/my-sidecar"
version = "0.1.0"
tier = "sidecar"
sdk = "^0.1"

[permissions]
capabilities = ["sidecar:spawn"]

[sidecar]
command = "./bin/server"
"#,
        );
        let bin_path = sidecar_pkg.join("bin/server");
        write_file(&bin_path, "#!/bin/sh\nexit 0\n");
        let mut perms = fs::metadata(&bin_path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&bin_path, perms).unwrap();

        let installed_sidecar = installer.install(&sidecar_pkg, None).unwrap();
        let dest_mode = fs::metadata(installed_sidecar.path.join("bin/server"))
            .unwrap()
            .permissions()
            .mode();
        assert_ne!(dest_mode & 0o111, 0, "executable bit should be preserved");
    }
}

#[test]
fn repo_tier1_example_bricks_load_cleanly_from_workspace() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();

    let host = BrickHost::with_workspace(&repo_root);
    let welcome_dir = repo_root.join("bricks/welcome-panel");
    let word_counter_dir = repo_root.join("bricks/word-counter");

    let welcome_id = BrickLoader::load_from_dir(&host, &welcome_dir).unwrap();
    let wc_id = BrickLoader::load_from_dir(&host, &word_counter_dir).unwrap();

    assert_eq!(welcome_id, "@official/welcome-panel");
    assert_eq!(wc_id, "@official/word-counter");

    let right_html = host.slots().render_slot(UiSlot::RightSidebar).unwrap();
    assert!(right_html.html().contains("brick-official-welcome-panel"));
    assert!(right_html.html().contains("x-data="));

    let left_html = host.slots().render_slot(UiSlot::LeftSidebar).unwrap();
    assert!(left_html.html().contains("brick-official-word-counter"));
    assert!(left_html.html().contains("x-data="));

    let theme_dir = repo_root.join("bricks/theme-nord");
    let theme_id = BrickLoader::load_from_dir(&host, &theme_dir).unwrap();
    assert_eq!(theme_id, "@official/theme-nord");

    let status_html = host.slots().render_slot(UiSlot::StatusBar).unwrap();
    assert!(status_html.html().contains("brick-official-theme-nord"));
    assert!(status_html.html().contains("brick-theme-vars"));
    assert!(status_html.html().contains("--bg:"));
    assert!(status_html.html().contains("--accent:"));
}

#[test]
fn brick_loader_discover_catalogs_bricks_without_loading_them() {
    let ws = TempDir::new("discover-only");
    write_file(
        &ws.path().join("bricks/ui-one/brick.toml"),
        r#"
[brick]
id = "@test/ui-one"
name = "UI One"
version = "0.1.0"
tier = "ui"

[ui]
slot = "LeftSidebar"

[permissions]
capabilities = ["ui:slot"]
"#,
    );
    write_file(
        &ws.path().join("bricks/ui-one/ui/index.html"),
        "<div>UI One</div>",
    );
    write_file(
        &ws.path().join("bricks/disabled-one/brick.toml"),
        r#"
[brick]
id = "@test/disabled-one"
version = "0.1.0"
tier = "ui"
enabled = false

[ui]
slot = "RightSidebar"

[permissions]
capabilities = ["ui:slot"]
"#,
    );
    write_file(
        &ws.path().join("bricks/disabled-one/ui/index.html"),
        "<div>Disabled</div>",
    );
    write_file(
        &ws.path().join("bricks/bad-one/brick.toml"),
        "not = [valid",
    );

    let host = BrickHost::with_workspace(ws.path());
    let config = DiscoveryConfig::with_workspace(ws.path());
    let catalog = BrickLoader::discover(&config);

    // Pure discovery never loads or activates any Brick on BrickHost.
    assert!(host.loaded_bricks().is_empty());
    assert_eq!(catalog.len(), 3);
    assert_eq!(catalog[0].dir_name, "bad-one");

    let ui_entry = catalog
        .iter()
        .find(|d| d.id.as_deref() == Some("@test/ui-one"))
        .expect("expected @test/ui-one in catalog");
    assert!(ui_entry.enabled);
    assert!(ui_entry.error.is_none());

    let disabled_entry = catalog
        .iter()
        .find(|d| d.id.as_deref() == Some("@test/disabled-one"))
        .expect("expected @test/disabled-one in catalog");
    assert!(!disabled_entry.enabled);
    assert!(disabled_entry.error.is_none());

    let bad_entry = catalog
        .iter()
        .find(|d| d.dir_name == "bad-one")
        .expect("expected bad-one in catalog");
    assert!(bad_entry.error.is_some());
}

#[test]
fn host_slot_overrides_work_across_all_three_tiers_and_persist_in_config() {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let cfg_dir = TempDir::new("user-cfg");
    let cfg_path = cfg_dir.path().join("config.toml");

    let host = BrickHost::with_workspace(&repo_root);

    // Tier 1: @official/welcome-panel defaults to RightSidebar; move to BottomPanel
    BrickLoader::load_from_dir(&host, &repo_root.join("bricks/welcome-panel")).unwrap();
    // Tier 2: @official/file-explorer defaults to LeftSidebar; move to RightSidebar
    BrickLoader::load_from_dir(&host, &repo_root.join("bricks/file-explorer")).unwrap();
    // Tier 3: @official/git-status-sidecar defaults to RightSidebar; move to StatusBar
    BrickLoader::load_from_dir(&host, &repo_root.join("bricks/git-status-sidecar")).unwrap();

    host.set_brick_slot("@official/welcome-panel", UiSlot::BottomPanel)
        .unwrap();
    host.set_brick_slot("@official/file-explorer", UiSlot::RightSidebar)
        .unwrap();
    host.set_brick_slot("@official/git-status-sidecar", UiSlot::StatusBar)
        .unwrap();

    let bottom = host.slots().render_slot(UiSlot::BottomPanel).unwrap();
    assert!(bottom.html().contains("brick-official-welcome-panel"));
    assert!(bottom.html().contains("Welcome to BrickIDE"));

    let right = host.slots().render_slot(UiSlot::RightSidebar).unwrap();
    assert!(right.html().contains("brick-official-file-explorer"));
    assert!(!right.html().contains("brick-official-welcome-panel"));
    assert!(!right.html().contains("brick-official-git-status-sidecar"));

    let status = host.slots().render_slot(UiSlot::StatusBar).unwrap();
    assert!(status.html().contains("brick-official-git-status-sidecar"));

    // Save overrides to user config and restore into a fresh host before loading Bricks
    let mut cfg = BrickUserConfig::default();
    cfg.sync_from_host(&host);
    cfg.active_theme = Some("@official/theme-nord".to_string());
    cfg.save_to_path(&cfg_path).unwrap();

    let reloaded_cfg = BrickUserConfig::load_from_path(&cfg_path).unwrap();
    assert_eq!(
        reloaded_cfg.active_theme.as_deref(),
        Some("@official/theme-nord")
    );
    assert_eq!(
        reloaded_cfg.slot_overrides.get("@official/welcome-panel"),
        Some(&UiSlot::BottomPanel)
    );

    let host2 = BrickHost::with_workspace(&repo_root);
    reloaded_cfg.apply_to_host(&host2).unwrap();
    BrickLoader::load_from_dir(&host2, &repo_root.join("bricks/welcome-panel")).unwrap();
    assert_eq!(
        host2.brick_slot("@official/welcome-panel"),
        Some(UiSlot::BottomPanel)
    );

    host2.clear_brick_slot("@official/welcome-panel").unwrap();
    assert_eq!(
        host2.brick_slot("@official/welcome-panel"),
        Some(UiSlot::RightSidebar)
    );

    // Cleanup Tier 3 sidecar cleanly
    host.unload_brick("@official/git-status-sidecar").unwrap();
}

#[test]
fn user_config_roundtrips_session_fields_and_settings_json() {
    let dir = TempDir::new("user-config-session");
    let cfg_path = dir.path().join("config.toml");
    let cfg = BrickUserConfig {
        active_theme: Some("@official/theme-nord".to_string()),
        slot_overrides: Default::default(),
        workspace_root: Some("/tmp/my-workspace".to_string()),
        open_buffers: vec!["src/main.rs".to_string(), "README.md".to_string()],
        active_buffer_path: Some("src/main.rs".to_string()),
        disabled_bricks: vec!["@official/git-status-sidecar".to_string()],
    };
    cfg.save_to_path(&cfg_path).unwrap();
    let loaded = BrickUserConfig::load_from_path(&cfg_path).unwrap();
    assert_eq!(loaded, cfg);

    let settings_path = dir.path().join("settings.json");
    let default_settings = brick_core::loader::BrickSettings::load_from_path(&settings_path).unwrap();
    assert_eq!(default_settings.tab_size, 4);
    assert_eq!(default_settings.font_size, 14);
    assert_eq!(default_settings.theme, None);

    let custom_settings = brick_core::loader::BrickSettings {
        theme: Some("@official/theme-nord".to_string()),
        tab_size: 2,
        font_size: 15,
    };
    custom_settings.save_to_path(&settings_path).unwrap();
    let loaded_settings = brick_core::loader::BrickSettings::load_from_path(&settings_path).unwrap();
    assert_eq!(loaded_settings, custom_settings);
}
