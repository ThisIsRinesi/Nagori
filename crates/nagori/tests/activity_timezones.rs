use jiff::civil::Date;
use nagori::{
    config::Config,
    storage::{IntervalKind, SessionIntervalKind, Storage, SystemIntervalKind},
};
use serde_json::Value;
use std::process::Command;
use std::str::FromStr;

#[test]
fn local_day_and_hour_totals_reconcile_through_dst_transitions() {
    for (date, from, to) in [
        (
            "2026-03-08",
            "2026-03-08T01:30:00-05:00",
            "2026-03-08T04:30:00-04:00",
        ),
        (
            "2025-11-02",
            "2025-11-02T01:30:00-04:00",
            "2025-11-02T02:30:00-05:00",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("dst.db");
        let storage = Storage::open(Some(&db), &Config::default()).unwrap();
        let from = jiff::Timestamp::from_str(from).unwrap().as_second();
        let to = jiff::Timestamp::from_str(to).unwrap().as_second();
        let id = storage
            .start_interval(IntervalKind::Focused, "editor", None, None, from)
            .unwrap();
        storage.close_interval(id, to).unwrap();
        let idle = storage
            .start_session_interval(SessionIntervalKind::Idle, None, from)
            .unwrap();
        storage.close_session_interval(idle, to).unwrap();
        let sleep = storage
            .start_system_interval(SystemIntervalKind::Sleep, None, from)
            .unwrap();
        storage.close_system_interval(sleep, to).unwrap();
        // Read the target timezone's current date from the CLI itself, avoiding process-global TZ mutation.
        let current = Command::new(env!("CARGO_BIN_EXE_nagori"))
            .env("TZ", "America/New_York")
            .arg("--config")
            .arg(dir.path().join("config.toml"))
            .args([
                "--database",
                db.to_str().unwrap(),
                "widget-summary",
                "--lens",
                "day",
            ])
            .output()
            .unwrap();
        assert!(
            current.status.success(),
            "{}",
            String::from_utf8_lossy(&current.stderr)
        );
        let current: Value = serde_json::from_slice(&current.stdout).unwrap();
        let today = Date::strptime("%Y-%m-%d", current["today_key"].as_str().unwrap()).unwrap();
        let date = Date::strptime("%Y-%m-%d", date).unwrap();
        let offset = (date - today).get_days().to_string();
        let output = Command::new(env!("CARGO_BIN_EXE_nagori"))
            .env("TZ", "America/New_York")
            .arg("--config")
            .arg(dir.path().join("config.toml"))
            .args([
                "--database",
                db.to_str().unwrap(),
                "activity-detail",
                "--lens",
                "day",
                "--offset",
                &offset,
                "--app",
                "editor",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        let summary = Command::new(env!("CARGO_BIN_EXE_nagori"))
            .env("TZ", "America/New_York")
            .arg("--config")
            .arg(dir.path().join("config.toml"))
            .args([
                "--database",
                db.to_str().unwrap(),
                "summary",
                "--lens",
                "day",
                "--offset",
                &offset,
                "--days",
                "1",
            ])
            .output()
            .unwrap();
        assert!(
            summary.status.success(),
            "{}",
            String::from_utf8_lossy(&summary.stderr)
        );
        let summary: Value = serde_json::from_slice(&summary.stdout).unwrap();
        for field in ["focused_seconds", "idle_seconds", "sleep_seconds"] {
            assert_eq!(summary["daily"][0][field], 7200, "{date}: {field}");
        }
        assert_eq!(report["activities"][0]["focused_seconds"], 7200);
        assert_eq!(report["daily"].as_array().unwrap().len(), 1);
        assert_eq!(report["daily"][0]["focused_seconds"], 7200);
        assert_eq!(
            report["heatmap"]
                .as_array()
                .unwrap()
                .iter()
                .map(|h| h["focused_seconds"].as_i64().unwrap())
                .sum::<i64>(),
            7200
        );
    }
}

#[test]
fn evening_routines_keep_local_times_and_distinct_dates_across_dst() {
    for (end, transition, before_offset, after_offset) in [
        ("2026-03-16", "2026-03-08", "-05:00", "-04:00"),
        ("2025-11-10", "2025-11-02", "-04:00", "-05:00"),
    ] {
        let end = Date::strptime("%Y-%m-%d", end).unwrap();
        let transition = Date::strptime("%Y-%m-%d", transition).unwrap();
        let timestamp = |date: Date, hour: u32| {
            jiff::Timestamp::from_str(&format!(
                "{date}T{hour:02}:00:00{}",
                if date < transition {
                    before_offset
                } else {
                    after_offset
                }
            ))
            .unwrap()
            .as_second()
        };
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("routines.db");
        let config = Config::default();
        let mut storage = Storage::open(Some(&db), &config).unwrap();
        let from = end - jiff::Span::new().days(14);
        let run = storage.start_daemon_run(timestamp(from, 0)).unwrap();
        storage
            .finish_daemon_run(run.run_id, timestamp(end, 0))
            .unwrap();
        for n in 1..=14 {
            let start = timestamp(end - jiff::Span::new().days(n), 20);
            let id = storage
                .start_interval(IntervalKind::Focused, "evening", None, None, start)
                .unwrap();
            storage.close_interval(id, start + 1800).unwrap();
        }
        let cli = |args: &[&str]| {
            let output = Command::new(env!("CARGO_BIN_EXE_nagori"))
                .env("TZ", "America/New_York")
                .arg("--config")
                .arg(dir.path().join("config.toml"))
                .args(["--database", db.to_str().unwrap()])
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            serde_json::from_slice::<Value>(&output.stdout).unwrap()
        };
        let current = cli(&["widget-summary"]);
        let today = Date::strptime("%Y-%m-%d", current["today_key"].as_str().unwrap()).unwrap();
        let offset = (end - jiff::Span::new().days(1) - today)
            .get_days()
            .to_string();
        let detail = cli(&[
            "activity-detail",
            "--lens",
            "day",
            "--offset",
            &offset,
            "--app",
            "evening",
        ]);
        let routine = &detail["insights"][0];
        assert_eq!(routine["supporting"]["occurrence_count"], 14);
        assert_eq!(routine["supporting"]["eligible_count"], 14);
        let window = &routine["supporting"]["routine"];
        let start = window["start_minute"].as_u64().unwrap();
        let end = window["end_minute"].as_u64().unwrap();
        assert!(start <= 20 * 60 && end >= 20 * 60);
        assert_eq!(
            routine["supporting"]["matching_dates"]
                .as_array()
                .unwrap()
                .len(),
            14
        );
    }
}

#[test]
fn flow_clips_visits_at_local_day_boundaries_across_unusual_transitions() {
    // Independent offsets fix the expected Unix bounds. Santiago's local
    // date starts at 01:00, and Lord Howe changes by only half an hour.
    for (zone, day, start, stop) in [
        (
            "America/Santiago",
            "2026-09-06",
            "2026-09-06T01:00:00-03:00",
            "2026-09-07T00:00:00-03:00",
        ),
        (
            "Australia/Lord_Howe",
            "2026-04-05",
            "2026-04-05T00:00:00+11:00",
            "2026-04-06T00:00:00+10:30",
        ),
        (
            "Australia/Lord_Howe",
            "2026-10-04",
            "2026-10-04T00:00:00+10:30",
            "2026-10-05T00:00:00+11:00",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("day.db");
        let mut storage = Storage::open(Some(&db), &Config::default()).unwrap();
        let a = start.parse::<jiff::Timestamp>().unwrap().as_second();
        let b = stop.parse::<jiff::Timestamp>().unwrap().as_second();
        let run = storage.start_daemon_run(a - 1).unwrap();
        let id = storage
            .start_interval(IntervalKind::Focused, "editor", None, None, a - 1)
            .unwrap();
        storage.close_interval(id, b + 1).unwrap();
        storage.finish_daemon_run(run.run_id, b + 1).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_nagori"))
            .env("TZ", zone)
            .arg("--config")
            .arg(dir.path().join("config.toml"))
            .arg("--database")
            .arg(&db)
            .args(["flow", "--from", day, "--through", day])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let flow: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(flow["visits"], serde_json::json!([[0, a, b]]));
        let total: i64 = flow["apps"][0]["focus"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_i64().unwrap())
            .sum();
        assert_eq!(total, b - a);
    }
}
