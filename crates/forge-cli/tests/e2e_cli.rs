use std::process::Command;

#[test]
fn e2e_cli_create_doctor_and_package() {
    let forge_bin = env!("CARGO_BIN_EXE_forge");
    let base = std::env::temp_dir().join("forge_cli_e2e_test");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).expect("create temp base");

    let create_out = Command::new(forge_bin)
        .args(["create", "demo-app"])
        .current_dir(&base)
        .output()
        .expect("run forge create");
    assert!(
        create_out.status.success(),
        "forge create failed: {}",
        String::from_utf8_lossy(&create_out.stderr)
    );

    let app_dir = base.join("demo-app");
    let doctor_out = Command::new(forge_bin)
        .arg("doctor")
        .current_dir(&app_dir)
        .output()
        .expect("run forge doctor");
    assert!(doctor_out.status.success(), "forge doctor failed");
    let doctor_stdout = String::from_utf8_lossy(&doctor_out.stdout);
    assert!(doctor_stdout.contains("[OK]") && doctor_stdout.contains("forge.config.toml"));

    let pkg_out = Command::new(forge_bin)
        .args(["package", "--target", "web"])
        .current_dir(&app_dir)
        .output()
        .expect("run forge package");
    assert!(pkg_out.status.success(), "forge package failed");
    assert!(app_dir.join("dist/web/frontend/index.html").exists());

    let _ = std::fs::remove_dir_all(&base);
}
