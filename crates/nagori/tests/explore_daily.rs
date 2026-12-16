use chrono::DateTime;
use nagori::{
    config::Config,
    storage::{IntervalKind, Storage},
};
use rusqlite::Connection;
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn cli(root: &Path, args: &[&str], tz: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_nagori"))
        .env("TZ", tz)
        .arg("--config")
        .arg(root.join("config.toml"))
        .arg("--database")
        .arg(root.join("fixture.db"))
        .args(args)
        .output()
        .unwrap()
}
fn json(out: Output) -> Value {
    assert!(
        out.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn timestamp(s: &str) -> i64 {
    DateTime::parse_from_rfc3339(s).unwrap().timestamp()
}

#[test]
fn dst_days_are_23_and_25_hours_and_focus_partitions_at_midnight() {
    for (date, start, end, hours) in [
        (
            "2026-03-08",
            "2026-03-08T00:00:00-05:00",
            "2026-03-09T00:00:00-04:00",
            23,
        ),
        (
            "2025-11-02",
            "2025-11-02T00:00:00-04:00",
            "2025-11-03T00:00:00-05:00",
            25,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::default();
        let mut s = Storage::open(Some(&dir.path().join("fixture.db")), &cfg).unwrap();
        let a = timestamp(start);
        let b = timestamp(end);
        let run = s.start_daemon_run(a).unwrap();
        s.finish_daemon_run(run.run_id, b).unwrap();
        let focus = s
            .start_interval(IntervalKind::Focused, "editor", None, None, a - 10)
            .unwrap();
        s.close_interval(focus, b + 20).unwrap();
        drop(s);
        let r = json(cli(
            dir.path(),
            &["explore", "daily", "--from", date, "--through", date],
            "America/New_York",
        ));
        let d = &r["report"]["days"][0];
        assert_eq!(d["calendar_day_seconds"], hours * 3600);
        assert_eq!(d["observed_seconds"], hours * 3600);
        assert_eq!(d["unknown_seconds"], 0);
        assert_eq!(d["foreground"]["seconds"], hours * 3600);
        assert_eq!(d["coverage_percent"], 100.0);
        assert_eq!(d["calendar_bounds"]["start_ts"], a);
        assert_eq!(d["calendar_bounds"]["end_exclusive_ts"], b);
        assert_eq!(r["report"]["timezone"], "America/New_York");
        // Reconcile the unmodified ordinary report on precisely the same local day.
        let current = json(cli(dir.path(), &["widget-summary"], "America/New_York"));
        let today =
            chrono::NaiveDate::parse_from_str(current["today_key"].as_str().unwrap(), "%Y-%m-%d")
                .unwrap();
        let selected = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
        let offset = (selected - today).num_days().to_string();
        let reference = json(cli(
            dir.path(),
            &[
                "summary", "--lens", "day", "--offset", &offset, "--days", "1",
            ],
            "America/New_York",
        ));
        assert_eq!(
            reference["daily"][0]["focused_seconds"],
            d["recorded_foreground_seconds"]
        );
    }
}
#[test]
fn cli_read_only_preserves_database_config_and_reports_after_failures() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("fixture.db");
    let s = Storage::open(Some(&db), &Config::default()).unwrap();
    let at = timestamp("2025-06-01T12:00:00Z");
    let i = s
        .start_interval(IntervalKind::Focused, "fixture-editor", None, None, at)
        .unwrap();
    s.close_interval(i, at + 60).unwrap();
    drop(s);
    let config = b"# must remain byte identical\n[privacy]\nbrowser_domains = false\n";
    fs::write(dir.path().join("config.toml"), config).unwrap();
    let before = fs::read(&db).unwrap();
    let r = json(cli(
        dir.path(),
        &[
            "explore",
            "daily",
            "--from",
            "2025-06-01",
            "--through",
            "2025-06-01",
            "--format",
            "json",
        ],
        "UTC",
    ));
    assert_eq!(r["report"]["days"][0]["foreground"]["seconds"], 60);
    assert_eq!(r["report"]["schema_version"], 1);
    assert!(r["report"]["provenance"]["reusable_snapshot_token"].is_null());
    for args in [
        vec![
            "explore",
            "daily",
            "--from",
            "2025-06-02",
            "--through",
            "2025-06-01",
        ],
        vec![
            "explore",
            "daily",
            "--from",
            "2025-01-01",
            "--through",
            "2025-02-01",
        ],
        vec![
            "explore",
            "daily",
            "--from",
            "2025-06-01",
            "--through",
            "2025-06-01",
            "--method-version",
            "99",
        ],
    ] {
        let out = cli(dir.path(), &args, "UTC");
        assert!(!out.status.success());
        let err: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(err["status"], "error");
        assert!(err["error"]["code"].is_string());
    }
    let ordinary = json(cli(dir.path(), &["widget-summary"], "UTC"));
    assert!(ordinary["total_focused_seconds"].is_number());
    assert_eq!(fs::read(&db).unwrap(), before);
    assert_eq!(fs::read(dir.path().join("config.toml")).unwrap(), config);
    let c = Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        c.query_row("SELECT COUNT(*) FROM intervals", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
}
#[test]
fn missing_storage_unmigrated_and_future_schemas_are_not_initialized_or_changed() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("fixture.db");
    let args = [
        "explore",
        "daily",
        "--from",
        "2025-06-01",
        "--through",
        "2025-06-01",
    ];
    let out = cli(dir.path(), &args, "UTC");
    assert!(!out.status.success());
    assert!(!db.exists());
    assert!(!dir.path().join("config.toml").exists());
    for unsupported in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("fixture.db");
        let s = Storage::open(Some(&db), &Config::default()).unwrap();
        drop(s);
        let c = Connection::open(&db).unwrap();
        if unsupported {
            c.execute(
                "INSERT INTO schema_migrations(version,applied_at) VALUES(999,0)",
                [],
            )
            .unwrap();
        } else {
            c.execute("DELETE FROM schema_migrations WHERE version=12", [])
                .unwrap();
        }
        let rows: i64 = c
            .query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0))
            .unwrap();
        drop(c);
        let before = fs::read(&db).unwrap();
        let out = cli(dir.path(), &args, "UTC");
        assert!(!out.status.success());
        let err: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(err["error"]["code"], "storage_unavailable");
        assert_eq!(fs::read(&db).unwrap(), before);
        let c =
            Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert_eq!(
            c.query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            rows
        );
        drop(c);
    }
}
#[test]
fn syntax_is_clap_validated_before_storage_and_empty_optional_telemetry_is_safe() {
    let dir = tempfile::tempdir().unwrap();
    for args in [
        vec!["explore", "daily"],
        vec![
            "explore",
            "daily",
            "--from",
            "2025-06-01",
            "--through",
            "2025-06-01",
            "--format",
            "csv",
        ],
        vec!["explore", "unknown"],
    ] {
        let o = cli(dir.path(), &args, "UTC");
        assert_eq!(o.status.code(), Some(2));
        assert!(!dir.path().join("fixture.db").exists());
    }
    let s = Storage::open(Some(&dir.path().join("fixture.db")), &Config::default()).unwrap();
    drop(s);
    let r = json(cli(
        dir.path(),
        &[
            "explore",
            "daily",
            "--from",
            "2025-06-01",
            "--through",
            "2025-06-01",
        ],
        "UTC",
    ));
    assert_eq!(r["report"]["state"], "unavailable");
    assert!(r["report"]["days"][0]["foreground"]["seconds"].is_null());
    assert!(!dir.path().join("config.toml").exists());
}

#[test]
fn legacy_configuration_is_read_without_copying_and_oversize_json_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("fixture.db");
    let s = Storage::open(Some(&db), &Config::default()).unwrap();
    let at = timestamp("2025-06-01T12:00:00Z");
    let id = s
        .start_interval(IntervalKind::Focused, "fixture-editor", None, None, at)
        .unwrap();
    s.close_interval(id, at + 60).unwrap();
    drop(s);
    let cfgdir = dir.path().join("cfg");
    let legacy = cfgdir.join("hours-played/config.toml");
    fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    fs::write(&legacy, "[privacy]\nbrowser_domains = false\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_nagori"))
        .env("TZ", "UTC")
        .env("HOME", dir.path())
        .env("XDG_CONFIG_HOME", &cfgdir)
        .arg("--database")
        .arg(&db)
        .args([
            "explore",
            "daily",
            "--from",
            "2025-06-01",
            "--through",
            "2025-06-01",
        ])
        .output()
        .unwrap();
    let r = json(out);
    assert_eq!(
        r["report"]["days"][0]["capabilities"]["browser_domains"]["state"],
        "disabled"
    );
    assert!(!cfgdir.join("nagori").exists());
    fs::write(
        dir.path().join("config.toml"),
        format!(
            "[apps.fixture-editor]\nalias = '{}'\n",
            "x".repeat(nagori::explore::MAX_JSON_BYTES)
        ),
    )
    .unwrap();
    let o = cli(
        dir.path(),
        &[
            "explore",
            "daily",
            "--from",
            "2025-06-01",
            "--through",
            "2025-06-01",
        ],
        "UTC",
    );
    assert!(!o.status.success());
    let err: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(err["error"]["code"], "response_too_large");
    assert!(o.stdout.len() < 4096);
}
