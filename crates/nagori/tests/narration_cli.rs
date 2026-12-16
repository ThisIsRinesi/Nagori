//! No production configuration/activity/model is used by these commands.
use serde_json::Value;
use std::{fs, process::Command};
#[test]
fn narration_commands_do_not_open_telemetry_or_initialize_discovery_storage() {
    let d = tempfile::tempdir().unwrap();
    let config = d.path().join("config.toml");
    fs::write(&config, "").unwrap();
    let activity = d.path().join("activity.db");
    fs::write(&activity, "not a database; must never open").unwrap();
    let call = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_nagori"))
            .env("HOME", d.path())
            .env("XDG_CACHE_HOME", d.path().join("cache"))
            .args(["--json", "--config"])
            .arg(&config)
            .arg("--database")
            .arg(&activity)
            .arg("narration")
            .args(args)
            .output()
            .unwrap();
        let value: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(out.stdout.len() < 8192);
        (out.status.success(), value)
    };
    assert!(!call(&["test"]).0);
    assert_eq!(call(&["clear-cache"]).1["data"]["cleared"], 0);
    let missing = d.path().join("missing.db");
    assert!(
        !call(&[
            "show",
            "--store",
            missing.to_str().unwrap(),
            "--kind",
            "discovery",
            "--id",
            "00000000000000000000000000000001",
            "--revision",
            "00000000000000000000000000000002"
        ])
        .0
    );
    assert!(!missing.exists());
    assert!(!d.path().join("cache").exists());
    assert_eq!(
        fs::read_to_string(activity).unwrap(),
        "not a database; must never open"
    );
    assert_eq!(fs::read_to_string(config).unwrap(), "");
}
