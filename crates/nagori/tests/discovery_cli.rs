//! All processes and databases are confined to per-test synthetic temporary paths.
use nagori::discovery::*;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

fn id(n: usize) -> String {
    format!("{n:032x}")
}
fn command(store: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_nagori"));
    cmd.env("HOME", store.parent().unwrap())
        .env("XDG_DATA_HOME", store.parent().unwrap().join("data"))
        .args(["--json", "--config"])
        .arg(store.parent().unwrap().join("must-not-read.toml"))
        .arg("--database")
        .arg(store.parent().unwrap().join("must-not-open-activity.db"))
        .args(["discovery", "--store"])
        .arg(store);
    cmd
}
fn call(store: &Path, args: &[&str]) -> (Output, Value) {
    let out = command(store).args(args).output().unwrap();
    let value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("non-JSON: {}", String::from_utf8_lossy(&out.stderr)));
    assert!(out.stdout.len() <= nagori::discovery_cli::MAX_OUTPUT_BYTES);
    (out, value)
}
fn success(store: &Path, args: &[&str]) -> Value {
    let (out, value) = call(store, args);
    assert!(out.status.success(), "{value}");
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["status"], "ok");
    value["data"].clone()
}
fn create_args(entity: &str, req: &str) -> Vec<String> {
    [
        "chapter",
        "create",
        "--id",
        entity,
        "--request-id",
        req,
        "--title",
        "Synthetic chapter",
        "--from",
        "2026-01-01",
        "--through",
        "2026-01-14",
        "--timezone",
        "UTC",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}
fn create(store: &Path, entity: usize, req: usize) -> Value {
    let args = create_args(&id(entity), &id(req));
    success(store, &args.iter().map(String::as_str).collect::<Vec<_>>())
}
fn entries(dir: &Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    names
}
#[test]
fn chapter_lifecycle_overlaps_retries_and_conflicts() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("discovery.db");
    let activity = dir.path().join("must-not-open-activity.db");
    drop(
        nagori::storage::Storage::open(Some(&activity), &nagori::config::Config::default())
            .unwrap(),
    );
    let activity_before = fs::read(&activity).unwrap();
    let cfg = dir.path().join("must-not-read.toml");
    fs::write(&cfg, "this is intentionally invalid TOML").unwrap();
    success(&store, &["init"]);
    create(&store, 1, 101);
    create(&store, 2, 102);
    assert_eq!(
        success(&store, &["chapter", "list"])["chapters"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(create(&store, 1, 101)["receipt"]["replayed"], true);
    fn edit<'a>(action: &'a str, req: &'a str, version: &'a str) -> Vec<&'a str> {
        vec![
            "chapter",
            action,
            "--id",
            "00000000000000000000000000000001",
            "--request-id",
            req,
            "--expected-version",
            version,
        ]
    }
    let mut rename = edit("rename", "00000000000000000000000000000067", "1");
    rename.extend(["--title", "User title"]);
    success(&store, &rename);
    assert_eq!(success(&store, &rename)["receipt"]["replayed"], true);
    let (_, conflict) = call(
        &store,
        &[
            "chapter",
            "rename",
            "--id",
            &id(1),
            "--request-id",
            &id(104),
            "--expected-version",
            "1",
            "--title",
            "stale",
        ],
    );
    assert_eq!(conflict["error"]["code"], "conflict");
    let mut bounds = edit("bounds", "00000000000000000000000000000068", "2");
    bounds.extend(["--from", "2026-01-02", "--through", "2026-01-20"]);
    success(&store, &bounds);
    success(
        &store,
        &edit("archive", "00000000000000000000000000000069", "3"),
    );
    assert_eq!(
        success(&store, &["chapter", "get", "--id", &id(1)])["chapter"]["archived"],
        true
    );
    success(
        &store,
        &edit("restore", "0000000000000000000000000000006a", "4"),
    );
    let c = success(&store, &["chapter", "get", "--id", &id(1)])["chapter"].clone();
    assert_eq!(c["id"], id(1));
    assert_eq!(c["version"], 5);
    assert_eq!(c["archived"], false);
    assert_eq!(c["user_title"], "User title");
    assert_eq!(c["user_bounds"]["through"], "2026-01-20");
    let (_, changed) = call(
        &store,
        &[
            "chapter",
            "rename",
            "--id",
            &id(1),
            "--request-id",
            &id(103),
            "--expected-version",
            "1",
            "--title",
            "different",
        ],
    );
    assert_eq!(changed["error"]["code"], "idempotency_conflict");
    assert_eq!(fs::read(&activity).unwrap(), activity_before);
    assert_eq!(
        fs::read(&cfg).unwrap(),
        b"this is intentionally invalid TOML"
    );
    assert!(!dir.path().join("data").exists());
}
#[test]
fn reads_never_create_files_or_migrate_and_wrong_stores_are_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("d.db");
    for args in [
        vec!["status"],
        vec!["chapter", "list"],
        vec!["chapter", "get", "--id", "00000000000000000000000000000001"],
    ] {
        assert!(!call(&store, &args).0.status.success());
        assert!(entries(dir.path()).is_empty());
    }
    let orphan = dir.path().join("orphan.db");
    let orphan_wal = dir.path().join("orphan.db-wal");
    fs::write(&orphan_wal, b"unrelated sidecar").unwrap();
    assert!(!call(&orphan, &["init"]).0.status.success());
    assert!(!orphan.exists());
    assert_eq!(fs::read(&orphan_wal).unwrap(), b"unrelated sidecar");
    success(&store, &["init"]);
    create(&store, 1, 101);
    let names = entries(dir.path());
    let before = fs::read(&store).unwrap();
    success(&store, &["status"]);
    success(&store, &["chapter", "list"]);
    success(&store, &["chapter", "get", "--id", &id(1)]);
    assert_eq!(entries(dir.path()), names);
    assert_eq!(fs::read(&store).unwrap(), before);
    // Missing WAL sidecars must cause refusal rather than implicit initialization.
    fs::remove_file(dir.path().join("d.db-wal")).unwrap();
    fs::remove_file(dir.path().join("d.db-shm")).unwrap();
    let names = entries(dir.path());
    assert_eq!(
        call(&store, &["status"]).1["error"]["code"],
        "recovery_required"
    );
    assert_eq!(entries(dir.path()), names);
    let foreign = dir.path().join("foreign.db");
    let conn = Connection::open(&foreign).unwrap();
    conn.execute_batch("CREATE TABLE private(value TEXT); INSERT INTO private VALUES('private evidence must not leak');").unwrap();
    drop(conn);
    let bytes = fs::read(&foreign).unwrap();
    for args in [
        vec!["status"],
        vec!["init"],
        vec![
            "chapter",
            "archive",
            "--id",
            "00000000000000000000000000000001",
            "--request-id",
            "00000000000000000000000000000002",
            "--expected-version",
            "1",
        ],
    ] {
        let (out, _) = call(&foreign, &args);
        assert!(!out.status.success());
        assert!(!String::from_utf8_lossy(&out.stdout).contains("private evidence"));
        assert_eq!(fs::read(&foreign).unwrap(), bytes);
    }
}
#[test]
fn independent_cli_writers_and_duplicate_retries() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("d.db");
    success(&store, &["init"]);
    create(&store, 1, 101);
    let args = |req: usize| {
        vec![
            "chapter".to_owned(),
            "rename".into(),
            "--id".into(),
            id(1),
            "--request-id".into(),
            id(req),
            "--expected-version".into(),
            "1".into(),
            "--title".into(),
            "Concurrent title".into(),
        ]
    };
    let a = command(&store)
        .args(args(201))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let b = command(&store)
        .args(args(202))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let outputs = [a.wait_with_output().unwrap(), b.wait_with_output().unwrap()];
    assert_eq!(outputs.iter().filter(|o| o.status.success()).count(), 1);
    let loser: Value =
        serde_json::from_slice(&outputs.iter().find(|o| !o.status.success()).unwrap().stdout)
            .unwrap();
    assert!(matches!(
        loser["error"]["code"].as_str(),
        Some("conflict" | "busy")
    ));
    let args = create_args(&id(2), &id(203));
    let a = command(&store)
        .args(&args)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let b = command(&store)
        .args(&args)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let a: Value = serde_json::from_slice(&a.wait_with_output().unwrap().stdout).unwrap();
    let b: Value = serde_json::from_slice(&b.wait_with_output().unwrap().stdout).unwrap();
    assert_eq!(a["status"], "ok");
    assert_eq!(b["status"], "ok");
    assert_ne!(
        a["data"]["receipt"]["replayed"],
        b["data"]["receipt"]["replayed"]
    );
}
#[test]
fn busy_timeout_interrupted_cli_and_wal_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("d.db");
    success(&store, &["init"]);
    create(&store, 1, 101);
    let _owner = Writer::open_existing(&store).unwrap();
    let lock = Connection::open(&store).unwrap();
    lock.execute_batch("BEGIN IMMEDIATE").unwrap();
    let args = create_args(&id(2), &id(102));
    let start = Instant::now();
    let output = command(&store).args(&args).output().unwrap();
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["error"]["code"], "busy");
    assert!(start.elapsed() < Duration::from_secs(3));
    let mut child = command(&store)
        .args(&args)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    // Writer is held outside the CLI; killing during its bounded wait cannot commit.
    std::thread::sleep(Duration::from_millis(30));
    child.kill().unwrap();
    child.wait().unwrap();
    lock.execute_batch("ROLLBACK").unwrap();
    drop(lock);
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    assert_eq!(success(&store, &args)["receipt"]["replayed"], false);
    assert_eq!(success(&store, &args)["receipt"]["replayed"], true);
    Reader::open(&store).unwrap().verify_integrity().unwrap();
    let args = create_args(&id(3), &id(103));
    let mut unacknowledged = command(&store)
        .args(&args)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    drop(unacknowledged.stdout.take());
    assert!(unacknowledged.wait().unwrap().success());
    assert_eq!(
        success(&store, &args.iter().map(String::as_str).collect::<Vec<_>>())["receipt"]["replayed"],
        true
    );
}
#[test]
fn invalid_inputs_future_schema_permissions_and_bounded_output() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("d.db");
    success(&store, &["init"]);
    let (out, _) = call(
        &store,
        &[
            "chapter",
            "create",
            "--id",
            &id(1),
            "--request-id",
            &id(101),
            "--title",
            "bad dates",
            "--from",
            "2026-02-30",
            "--through",
            "2026-01-01",
        ],
    );
    assert!(!out.status.success());
    assert!(
        success(&store, &["chapter", "list"])["chapters"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        command(&store)
            .args(["chapter", "list", "--limit", "101"])
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
    // Multi-byte titles exercise the actual pretty-JSON byte bound and pagination.
    let title = "é".repeat(32000);
    for n in 1..=18 {
        let mut args = create_args(&id(n), &id(100 + n));
        args[7] = title.clone();
        success(&store, &args.iter().map(String::as_str).collect::<Vec<_>>());
    }
    let first = success(&store, &["chapter", "list", "--limit", "100"]);
    let len = first["chapters"].as_array().unwrap().len();
    assert!((1..18).contains(&len));
    let next = success(
        &store,
        &[
            "chapter",
            "list",
            "--after",
            first["next_after"].as_str().unwrap(),
            "--limit",
            "100",
        ],
    );
    assert_eq!(len + next["chapters"].as_array().unwrap().len(), 18);
    let conn = Connection::open(&store).unwrap();
    conn.execute_batch("PRAGMA user_version=99").unwrap();
    drop(conn);
    let before = fs::read(&store).unwrap();
    assert_eq!(
        call(&store, &["status"]).1["error"]["code"],
        "incompatible_schema"
    );
    assert!(
        !call(
            &store,
            &[
                "chapter",
                "archive",
                "--id",
                &id(1),
                "--request-id",
                &id(500),
                "--expected-version",
                "1"
            ]
        )
        .0
        .status
        .success()
    );
    assert_eq!(fs::read(&store).unwrap(), before);
    let locked = dir.path().join("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
    let out = command(&locked.join("new.db"))
        .arg("init")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!locked.join("new.db").exists());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
}
#[test]
fn source_inventory_is_explicit_bounded_and_never_reconciles_by_writing() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("d.db");
    success(&store, &["init"]);
    let inventory = dir.path().join("inventory.json");
    fs::write(&inventory, json!({"schema_version":1,"dataset":{"state":"missing"},"supported_methods":[],"identities":null}).to_string()).unwrap();
    let mut writer = Writer::open_existing(&store).unwrap();
    let discovery = Id::try_from(id(10)).unwrap();
    let revision = Id::try_from(id(11)).unwrap();
    let subject = Subject {
        activity: ActivityRef {
            kind: ActivityKind::App,
            key: "synthetic-editor".into(),
        },
        role: SubjectRole::Subject,
    };
    writer
        .apply(&WriteRequest {
            id: Id::try_from(id(20)).unwrap(),
            operation: Operation::CreateDiscovery {
                discovery: NewDiscovery {
                    id: discovery.clone(),
                    analytical_family: "fixture".into(),
                    semantic_signature: "synthetic-change".into(),
                    subjects: vec![subject.clone()],
                },
            },
        })
        .unwrap();
    let evidence: Evidence = serde_json::from_value(json!({
        "original_bounds":{"from":"2026-01-01","through":"2026-01-14","timezone":"UTC"},
        "method":{"name":"fixture","version":1,"parameters_version":1},"parameters":{},"supporting":{},"denominators":{},
        "source":{"dataset_id":null,"telemetry_revision":null,"cutoff_ts":1,"coverage":{},"capabilities":{},"limitations":["fixture provenance unknown"]},
        "activity_references":[subject],"conclusion":"Synthetic evidence", "reason":"unknown_origin","change_reference":null
    })).unwrap();
    writer
        .apply(&WriteRequest {
            id: Id::try_from(id(21)).unwrap(),
            operation: Operation::AppendRevision {
                discovery_id: discovery,
                expected_current: None,
                revision_id: revision,
                state: DiscoveryState::Tentative,
                evidence: Box::new(evidence),
            },
        })
        .unwrap();
    drop(writer);
    let before = fs::read(&store).unwrap();
    let args = [
        "source-check",
        "--revision",
        "0000000000000000000000000000000b",
        "--inventory",
        inventory.to_str().unwrap(),
    ];
    let data = success(&store, &args);
    assert!(
        data["check"]["issues"]
            .as_array()
            .unwrap()
            .contains(&json!("missing_dataset"))
    );
    assert_eq!(data["authority"], "caller_asserted_inventory");
    fs::write(&inventory, json!({"schema_version":1,"dataset":{"state":"present","dataset_id":null,"telemetry_revision":null,"available_bounds":{"from":"2026-01-01","through":"2026-01-14","timezone":"UTC"}},"supported_methods":[{"name":"fixture","version":1,"parameters_version":1}],"identities":null}).to_string()).unwrap();
    let data = success(&store, &args);
    assert!(
        data["check"]["issues"]
            .as_array()
            .unwrap()
            .contains(&json!("unknown_dataset_identity"))
    );
    fs::write(&inventory, vec![b' '; MAX_REQUEST_BYTES + 1]).unwrap();
    assert!(!call(&store, &args).0.status.success());
    assert_eq!(fs::read(&store).unwrap(), before);
}

#[test]
fn living_evaluation_concurrent_retry_and_immutable_evidence() {
    use chrono::{Duration, NaiveDate};
    use nagori::{
        activity::midnight,
        config::Config,
        storage::{IntervalKind, Storage},
    };
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("discovery.db");
    success(&store, &["init"]);
    let activity = dir.path().join("synthetic.db");
    let config = dir.path().join("synthetic.toml");
    fs::write(&config, "").unwrap();
    let mut telemetry = Storage::open(Some(&activity), &Config::default()).unwrap();
    let from = NaiveDate::from_ymd_opt(2026, 3, 2).unwrap();
    for n in 0..28 {
        let a = midnight(from + Duration::days(n)).unwrap();
        let b = midnight(from + Duration::days(n + 1)).unwrap();
        let run = telemetry.start_daemon_run(a).unwrap();
        telemetry.finish_daemon_run(run.run_id, b).unwrap();
        let seconds = if n < 14 { 1000 } else { 6000 };
        for (key, start, end) in [
            ("synthetic-editor", a + 3600, a + 3600 + seconds),
            ("synthetic-other", a + 3600 + seconds, a + 13600),
        ] {
            let id = telemetry
                .start_interval(IntervalKind::Focused, key, None, None, start)
                .unwrap();
            telemetry.close_interval(id, end).unwrap();
        }
    }
    drop(telemetry);
    let before = fs::read(&activity).unwrap();
    let args = [
        "evaluate",
        "--activity-database",
        activity.to_str().unwrap(),
        "--activity-config",
        config.to_str().unwrap(),
        "--through",
        "2026-03-29",
        "--source-label",
        "synthetic",
        "--enroll-source",
    ];
    let first = command(&store)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut second = command(&store)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut first = first;
    let _ = first.wait().unwrap();
    let _ = second.wait().unwrap();
    success(&store, &args);
    let reader = Reader::open(&store).unwrap();
    let discoveries = reader.discoveries(None, 100).unwrap();
    let legacy: Vec<_> = discoveries
        .iter()
        .filter(|d| d.analytical_family == nagori::living::FAMILY)
        .collect();
    assert_eq!(legacy.len(), 1);
    let d = legacy[0];
    assert_eq!(reader.revisions(&d.id, 0, 100).unwrap().len(), 1);
    let output = success(
        &store,
        &[
            "findings",
            "--from",
            "2026-03-01",
            "--through",
            "2026-03-31",
        ],
    );
    let same_subject_visible = output["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["supporting"]["activity_key"] == d.subjects[0].activity.key);
    assert!(
        same_subject_visible,
        "the original or a richer same-subject observation remains inspectable"
    );
    // Presentation may suppress the generic card; its stable identity/evidence
    // remain independently retrievable below.
    let evidence = success(
        &store,
        &[
            "evidence",
            "--revision",
            d.current_revision.as_ref().unwrap().as_str(),
        ],
    );
    assert_eq!(evidence["revision"]["sequence"], 1);
    assert_eq!(before, fs::read(activity).unwrap());
    assert!(!dir.path().join("must-not-open-activity.db").exists());
}

#[test]
fn seasons_manual_boundary_description_archive_and_read_safety() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("discovery.db");
    let activity = dir.path().join("must-not-open-activity.db");
    fs::write(&activity, b"activity sentinel, never opened").unwrap();
    success(&store, &["init"]);
    create(&store, 1, 101);
    create(&store, 2, 102);
    let data = success(&store, &["seasons"]);
    assert_eq!(data["chapters"].as_array().unwrap().len(), 2);
    assert_eq!(data["automatic_evaluation"], false);
    success(
        &store,
        &[
            "chapter",
            "describe",
            "--id",
            &id(1),
            "--request-id",
            &id(103),
            "--expected-version",
            "1",
            "--description",
            "My authored note",
        ],
    );
    assert_eq!(
        success(&store, &["chapter", "get", "--id", &id(1)])["chapter"]["user_description"],
        "My authored note"
    );
    success(
        &store,
        &[
            "chapter",
            "archive",
            "--id",
            &id(1),
            "--request-id",
            &id(104),
            "--expected-version",
            "2",
        ],
    );
    success(
        &store,
        &[
            "chapter",
            "restore",
            "--id",
            &id(1),
            "--request-id",
            &id(105),
            "--expected-version",
            "3",
        ],
    );
    let (out, _) = call(
        &store,
        &[
            "chapter",
            "accept",
            "--id",
            &id(3),
            "--request-id",
            &id(106),
            "--discovery",
            &id(99),
            "--revision",
            &id(100),
        ],
    );
    assert!(!out.status.success());
    assert_eq!(
        success(&store, &["seasons"])["chapters"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        fs::read(activity).unwrap(),
        b"activity sentinel, never opened"
    );
    assert!(!dir.path().join("must-not-read.toml").exists());
    let missing = dir.path().join("missing.db");
    assert!(!call(&missing, &["seasons"]).0.status.success());
    assert!(!missing.exists());
}

#[test]
fn fresh_discovery_user_state_accepts_zero_then_advances_and_replays() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("discoveries.db");
    success(&store, &["init"]);
    let entity = Id::try_from(id(501)).unwrap();
    let mut writer = Writer::open_existing(&store).unwrap();
    writer
        .apply(&WriteRequest {
            id: Id::try_from(id(502)).unwrap(),
            operation: Operation::CreateDiscovery {
                discovery: NewDiscovery {
                    id: entity.clone(),
                    analytical_family: "synthetic".into(),
                    semantic_signature: "fresh-zero-version".into(),
                    subjects: vec![Subject {
                        activity: ActivityRef {
                            kind: ActivityKind::App,
                            key: "fixture-editor".into(),
                        },
                        role: SubjectRole::Subject,
                    }],
                },
            },
        })
        .unwrap();
    assert_eq!(
        writer.read().user_state(&entity).unwrap().unwrap().version,
        0
    );
    drop(writer);
    let args = [
        "user-state",
        "--id",
        &id(501),
        "--request-id",
        &id(503),
        "--expected-version",
        "0",
        "--hidden",
        "true",
        "--dismissed",
        "true",
    ];
    assert_eq!(success(&store, &args)["receipt"]["version"], 1);
    assert_eq!(success(&store, &args)["receipt"]["replayed"], true);
    let reader = Reader::open(&store).unwrap();
    let state = reader.user_state(&entity).unwrap().unwrap();
    assert!(state.hidden && state.dismissed);
    assert_eq!(state.version, 1);
    drop(reader);
    success(
        &store,
        &[
            "user-state",
            "--id",
            &id(501),
            "--request-id",
            &id(504),
            "--expected-version",
            "1",
            "--hidden",
            "false",
            "--dismissed",
            "false",
        ],
    );
    let state = Reader::open(&store)
        .unwrap()
        .user_state(&entity)
        .unwrap()
        .unwrap();
    assert!(!state.hidden && !state.dismissed);
    assert_eq!(state.version, 2);
    assert!(!dir.path().join("must-not-open-activity.db").exists());
    assert!(!dir.path().join("must-not-read.toml").exists());
}
