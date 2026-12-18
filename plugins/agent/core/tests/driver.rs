use std::process::Command;

#[test]
fn driver_runs_a_fake_provider_text_turn() {
    let temp = tempfile::tempdir().expect("tempdir");
    let output = Command::new(env!("CARGO_BIN_EXE_agent-core-driver"))
        .arg("hello")
        .current_dir(temp.path())
        .output()
        .expect("run agent-core-driver");
    assert!(
        output.status.success(),
        "driver failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "echo: hello"
    );
}
