//! Only synthetic files in a temporary directory; never uses live activity paths.
use nagori::{
    config::Config,
    discovery::*,
    storage::{IntervalKind, Storage},
};
use serde_json::Value;
use std::{collections::BTreeSet, fs, process::Command};

#[test]
fn public_repository_roundtrip_and_existing_cli_leave_telemetry_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let activity = dir.path().join("activity.db");
    let store = Storage::open(Some(&activity), &Config::default()).unwrap();
    let interval = store
        .start_interval(
            IntervalKind::Focused,
            "synthetic-editor",
            None,
            None,
            1_748_736_100,
        )
        .unwrap();
    store.close_interval(interval, 1_748_736_160).unwrap();
    drop(store);
    let before = fs::read(&activity).unwrap();
    let cfg = dir.path().join("config.toml");
    fs::write(&cfg, "[privacy]\nbrowser_domains = false\n").unwrap();
    for args in [
        vec!["widget-summary"],
        vec![
            "explore",
            "daily",
            "--from",
            "2025-06-01",
            "--through",
            "2025-06-01",
        ],
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_nagori"))
            .env("HOME", dir.path())
            .env("XDG_DATA_HOME", dir.path().join("data"))
            .env("TZ", "UTC")
            .arg("--database")
            .arg(&activity)
            .arg("--config")
            .arg(&cfg)
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let _: Value = serde_json::from_slice(&result.stdout).unwrap();
    }
    assert!(!dir.path().join("data/nagori/discoveries.db").exists());
    assert!(!dir.path().join("discoveries.db").exists());
    let path = dir.path().join("explicit-store.db");
    let mut writer = Writer::create(&path).unwrap();
    let id = Id::generate().unwrap();
    let req = WriteRequest {
        id: Id::generate().unwrap(),
        operation: Operation::CreateDiscovery {
            discovery: NewDiscovery {
                id: id.clone(),
                analytical_family: "fixture".into(),
                semantic_signature: "synthetic-editor".into(),
                subjects: vec![Subject {
                    activity: ActivityRef {
                        kind: ActivityKind::App,
                        key: "synthetic-editor".into(),
                    },
                    role: SubjectRole::Subject,
                }],
            },
        },
    };
    writer.apply(&req).unwrap();
    assert!(writer.apply(&req).unwrap().replayed);
    let reader = Reader::open(&path).unwrap();
    assert_eq!(
        reader.discovery(&id).unwrap().unwrap().semantic_signature,
        "synthetic-editor"
    );
    let archive = dir.path().join("backup.db");
    reader.backup_to(&archive).unwrap();
    let outcome = restore(
        &archive,
        &dir.path().join("restored.db"),
        &SourceContext {
            dataset: SourceDataset::Missing,
            supported_methods: BTreeSet::new(),
            identities: None,
        },
    )
    .unwrap();
    assert!(outcome.writer.read().discovery(&id).unwrap().is_some());
    outcome.writer.read().verify_integrity().unwrap();
    assert_eq!(fs::read(&activity).unwrap(), before);
    assert_eq!(
        fs::read(&cfg).unwrap(),
        b"[privacy]\nbrowser_domains = false\n"
    );
}
