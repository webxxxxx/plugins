//! `mcp --check-config` 必须与运行期使用同一条 `${secret:...}` 展开路径。

use std::path::PathBuf;
use std::process::Command;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mcp-check-config-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn check_config_expands_secret_expressions_like_runtime() {
    let dir = temp_dir("secret");
    let vault_path = dir.join("secrets.env");
    let key_path = dir.join("master.key");
    let master = svcd_secret::load_or_create_master(&key_path).expect("master key");
    let mut vault = svcd_secret::Vault::load(&vault_path).expect("vault");
    vault
        .put_group(
            &master,
            "gh",
            None,
            &[("host".to_string(), "example.com".to_string())],
            true,
        )
        .expect("put secret");
    vault.save().expect("save vault");

    let config_path = dir.join("config");
    std::fs::write(
        &config_path,
        r#"{"servers":[{"name":"gh","transport":"http","url":"https://${secret:gh.host}/mcp"}]}"#,
    )
    .expect("config");
    let output = Command::new(env!("CARGO_BIN_EXE_mcp"))
        .arg("--check-config")
        .env("SVCD_CONFIG", &config_path)
        .env("SVCD_SECRET_VAULT", &vault_path)
        .env("SVCD_SECRET_KEY_FILE", &key_path)
        .output()
        .expect("run --check-config");
    assert!(
        output.status.success(),
        "check-config must expand secrets like runtime; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn check_config_discovers_the_secret_component_from_plugin_dir() {
    let root = temp_dir("layout");
    let plugin_dir = root.join("data").join("cores").join("mcp");
    let secret_data = root.join("data").join("cores").join("secret").join("data");
    std::fs::create_dir_all(&plugin_dir).expect("plugin dir");
    std::fs::create_dir_all(&secret_data).expect("secret data dir");
    let vault_path = secret_data.join("secrets.env");
    let key_path = secret_data.join("master.key");
    let master = svcd_secret::load_or_create_master(&key_path).expect("master key");
    let mut vault = svcd_secret::Vault::load(&vault_path).expect("vault");
    vault
        .put_group(
            &master,
            "gh",
            None,
            &[("host".to_string(), "example.com".to_string())],
            true,
        )
        .expect("put secret");
    vault.save().expect("save vault");

    let config_path = root.join("config");
    std::fs::write(
        &config_path,
        r#"{"servers":[{"name":"gh","transport":"http","url":"https://${secret:gh.host}/mcp"}]}"#,
    )
    .expect("config");
    let output = Command::new(env!("CARGO_BIN_EXE_mcp"))
        .arg("--check-config")
        .env("SVCD_CONFIG", &config_path)
        .env("SVCD_PLUGIN_DIR", &plugin_dir)
        .output()
        .expect("run --check-config");
    assert!(
        output.status.success(),
        "SVCD_PLUGIN_DIR layout must locate the secret component; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn check_config_still_fails_for_a_missing_candidate() {
    let dir = temp_dir("missing");
    let missing = dir.join("absent");
    let output = Command::new(env!("CARGO_BIN_EXE_mcp"))
        .arg("--check-config")
        .env("SVCD_CONFIG", &missing)
        .output()
        .expect("run --check-config");
    assert!(!output.status.success(), "missing candidate must fail");
    let _ = std::fs::remove_dir_all(&dir);
}
