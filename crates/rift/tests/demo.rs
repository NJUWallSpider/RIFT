//! The public entry point must work with a new, empty home and no external tools.
use std::{
    fs,
    process::{Command, Stdio},
};

fn offline(args: &[&str]) -> String {
    let sandbox = tempfile::tempdir().expect("empty home");
    let home = sandbox.path();
    let output = Command::new(env!("CARGO_BIN_EXE_rift"))
        .args(args)
        .env_clear()
        .env("PATH", home)
        .env("HOME", home)
        .env("LANG", "C")
        .env("RIFT_DATA_DIR", home.join("missing"))
        .env("RIFT_CONFIG_FILE", home.join("no-config.toml"))
        .current_dir(home)
        .stdin(Stdio::null())
        .output()
        .expect("run rift");
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    assert_eq!(fs::read_dir(home).unwrap().count(), 0);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(!text.contains('\x1b'));
    text
}

#[test]
fn starting_without_arguments_is_read_only() {
    let welcome = offline(&[]);
    assert!(welcome.find("rift demo").unwrap() < welcome.find("rift setup").unwrap());
    assert!(welcome.contains("rift login") && welcome.contains("rift solve"));
}

#[test]
fn missing_model_is_detected_before_network_or_setup() {
    let home = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_rift"))
        .args(["start", "missing.mps", "--yes"])
        .env_clear()
        .env("HOME", home.path())
        .env("PATH", home.path())
        .current_dir(home.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("No model file at missing.mps"));
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn piped_and_explicit_text_tours_are_equivalent() {
    let text = offline(&["demo", "--language", "en"]);
    assert_eq!(text, offline(&["demo", "--language", "en", "--no-tui"]));
    for label in [
        "markshare2",
        "52.172 s",
        "88.580 s",
        "93.040 s",
        "331.163 s",
        "331.429 s",
        "Dual 0.9999",
        "Gap 0.01%",
        "rift start",
    ] {
        assert!(text.contains(label), "{text}");
    }
    assert!(text.contains("Method") && !text.contains("180.993 s"));
    let zh = offline(&["demo", "--language", "zh", "--theme", "light"]);
    assert!(zh.contains("离线回放") && zh.contains("331.429 秒通过验收"));
}
