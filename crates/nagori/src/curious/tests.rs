use super::*;
use crate::storage::IntervalKind;
struct Fixture {
    dir: tempfile::TempDir,
    config: Config,
    activity: Storage,
    store: std::path::PathBuf,
}
fn focus(s: &Storage, key: &str, a: i64, b: i64) {
    let id = s
        .start_interval(IntervalKind::Focused, key, None, None, a)
        .unwrap();
    s.close_interval(id, b).unwrap();
}
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let config = Config::default();
    let mut activity = Storage::open(Some(&dir.path().join("activity.db")), &config).unwrap();
    let start = NaiveDate::from_ymd_opt(2026, 3, 2).unwrap();
    for n in 0..28 {
        let a = activity::midnight(start + Duration::days(n)).unwrap();
        let b = activity::midnight(start + Duration::days(n + 1)).unwrap();
        let run = activity.start_daemon_run(a).unwrap();
        activity.finish_daemon_run(run.run_id, b).unwrap();
        for (key, hour, seconds) in [
            ("terminal", 7, 1800),
            ("code", if n < 14 { 8 } else { 14 }, 1800),
            ("research", 10, 900),
            ("notes", 10, 900),
        ] {
            let offset = if key == "notes" { 900 } else { 0 };
            focus(
                &activity,
                key,
                a + hour * 3600 + offset,
                a + hour * 3600 + offset + seconds,
            );
        }
        if n < 14 {
            focus(&activity, "old-game", a + 18 * 3600, a + 20 * 3600);
        } else {
            focus(&activity, "anki", a + 17 * 3600, a + 17 * 3600 + 1800);
        }
        if !(7..21).contains(&n) {
            focus(
                &activity,
                "krita",
                a + 16 * 3600,
                a + 16 * 3600 + if n < 7 { 1800 } else { 3600 },
            );
        }
        if n == 27 {
            focus(&activity, "exception-game", a + 19 * 3600, b - 600);
        }
        // Independently recorded system playback, not application-open overlap.
        activity
            .record_media_snapshot(
                "system",
                &[("music-player".into(), "player".into())],
                a + 10 * 3600,
                1800,
            )
            .unwrap();
        activity
            .record_media_snapshot("system", &[], a + 10 * 3600 + 1800, 1800)
            .unwrap();
    }
    let store = dir.path().join("discoveries.db");
    drop(Writer::create(&store).unwrap());
    std::fs::write(dir.path().join("config.toml"), "").unwrap();
    Fixture {
        dir,
        config,
        activity,
        store,
    }
}
fn inputs(
    f: &Fixture,
) -> (
    explore::DailyReport,
    AnalysisContext,
    crate::multitasking::MultitaskingReport,
) {
    let args = explore::DailyArgs {
        from: "2026-03-02".into(),
        through: "2026-03-29".into(),
        format: explore::JsonFormat::Json,
        include_current: false,
        method_version: 1,
    };
    let r = explore::daily(&f.activity, &f.config, &mut SteamResolver::default(), &args).unwrap();
    let context = AnalysisContext::load_bounded(
        &f.activity,
        &f.config,
        &mut SteamResolver::default(),
        r.actual_range.start_ts,
        r.actual_range.end_exclusive_ts,
    )
    .unwrap();
    let media = f
        .activity
        .multitasking_from_metadata(
            r.actual_range.start_ts,
            r.actual_range.end_exclusive_ts,
            &context.metadata,
            &f.config,
            true,
        )
        .unwrap();
    (r, context, media)
}
fn evaluate_fixture(f: &Fixture, enroll: bool) -> Result<Evaluation> {
    evaluate(
        &f.store,
        &f.dir.path().join("activity.db"),
        &f.dir.path().join("config.toml"),
        "2026-03-29",
        "synthetic-v2",
        enroll,
    )
}

fn backfill_target(f: &Fixture) -> std::path::PathBuf {
    let path = f.dir.path().join("backfill-target.db");
    let mut writer = Writer::create(&path).unwrap();
    let (report, _, _) = inputs(f);
    let checked =
        provenance::check(&f.activity, writer.read(), &report, "synthetic-v2", true).unwrap();
    provenance::persist(&mut writer, &report, "synthetic-v2", checked).unwrap();
    path
}
fn import_fixture(f: &Fixture, target: &Path) -> Result<backfill::Imported> {
    backfill::import_history(
        target,
        &f.store,
        &f.dir.path().join("activity.db"),
        &f.dir.path().join("config.toml"),
        "synthetic-v2",
    )
}
#[test]
fn historical_import_preserves_live_cursor_users_and_repeat_identity() {
    let f = fixture();
    evaluate_fixture(&f, true).unwrap();
    let target = backfill_target(&f);
    let before = Reader::open(&target)
        .unwrap()
        .find_discovery(SOURCE_WITNESS_FAMILY, "synthetic-v2")
        .unwrap()
        .unwrap();
    let imported = import_fixture(&f, &target).unwrap();
    assert!(imported.created >= 3);
    let reader = Reader::open(&target).unwrap();
    let live = reader
        .find_discovery(SOURCE_WITNESS_FAMILY, "synthetic-v2")
        .unwrap()
        .unwrap();
    assert_eq!(live.current_revision, before.current_revision);
    assert_eq!(live.version, before.version);
    let all = reader.discoveries(None, 100).unwrap();
    let chosen = all
        .iter()
        .find(|d| FAMILIES.contains(&d.analytical_family.as_str()))
        .unwrap();
    let mut writer = Writer::open_existing(&target).unwrap();
    write(
        &mut writer,
        Operation::SetDiscoveryUserState {
            discovery_id: chosen.id.clone(),
            expected_version: 0,
            seen_revision: chosen.current_revision.clone(),
            hidden: true,
            dismissed: true,
        },
    )
    .unwrap();
    let old_state = serde_json::to_value(writer.read().user_state(&chosen.id).unwrap()).unwrap();
    let actions = writer.read().actions(0, 100).unwrap().len();
    drop(writer);
    let again = import_fixture(&f, &target).unwrap();
    assert_eq!(again.created, 0);
    assert_eq!(again.revisions, 0);
    let reader = Reader::open(&target).unwrap();
    assert_eq!(reader.discoveries(None, 100).unwrap().len(), all.len());
    assert_eq!(reader.actions(0, 100).unwrap().len(), actions);
    assert_eq!(
        serde_json::to_value(reader.user_state(&chosen.id).unwrap()).unwrap(),
        old_state
    );
    let checks = history::check_originals(&f.activity, &reader).unwrap();
    assert!(
        checks
            .values()
            .all(|v| matches!(v, history::Validity::Valid))
    );
    let findings = crate::living::findings(
        &reader,
        &DateBounds {
            from: "2026-03-01".into(),
            through: "2026-03-31".into(),
            timezone: None,
        },
    )
    .unwrap();
    assert!(!findings["findings"].as_array().unwrap().is_empty());
    assert!(
        !findings["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["supporting"]["discovery_id"] == json!(chosen.id))
    );
    drop(reader);
    // The unchanged normal evaluator can continue using the live witness.
    evaluate(
        &target,
        &f.dir.path().join("activity.db"),
        &f.dir.path().join("config.toml"),
        "2026-03-29",
        "synthetic-v2",
        false,
    )
    .unwrap();
}
#[test]
fn historical_import_rejects_changed_source_without_any_target_write() {
    let f = fixture();
    evaluate_fixture(&f, true).unwrap();
    let target = backfill_target(&f);
    let before = std::fs::read(&target).unwrap();
    f.activity
        .conn
        .execute(
            "UPDATE intervals SET app_class='unrelated-history' WHERE kind='focused'",
            [],
        )
        .unwrap();
    assert!(import_fixture(&f, &target).is_err());
    assert_eq!(std::fs::read(&target).unwrap(), before);
}
#[test]
fn historical_import_rolls_back_partial_writes_on_missing_revision_reference() {
    let f = fixture();
    evaluate_fixture(&f, true).unwrap();
    let target = backfill_target(&f);
    let mut input = Writer::open_existing(&f.store).unwrap();
    let d = input
        .read()
        .discoveries(None, 100)
        .unwrap()
        .into_iter()
        .find(|d| FAMILIES.contains(&d.analytical_family.as_str()))
        .unwrap();
    let mut evidence = input
        .read()
        .revision(d.current_revision.as_ref().unwrap())
        .unwrap()
        .unwrap()
        .evidence;
    evidence.supporting.insert(
        "original_revision_id".into(),
        json!(Id::generate().unwrap()),
    );
    write(
        &mut input,
        Operation::AppendRevision {
            discovery_id: d.id,
            expected_current: d.current_revision,
            revision_id: Id::generate().unwrap(),
            state: d.state,
            evidence: Box::new(evidence),
        },
    )
    .unwrap();
    drop(input);
    let reader = Reader::open(&target).unwrap();
    let before = serde_json::to_value(reader.discoveries(None, 100).unwrap()).unwrap();
    let actions = reader.actions(0, 100).unwrap().len();
    assert!(import_fixture(&f, &target).is_err());
    assert_eq!(
        serde_json::to_value(reader.discoveries(None, 100).unwrap()).unwrap(),
        before
    );
    assert_eq!(reader.actions(0, 100).unwrap().len(), actions);
    reader.verify_integrity().unwrap();
}
#[test]
fn diverse_fixture_detects_all_seven_families_without_fabricating_media() {
    let f = fixture();
    let (r, c, m) = inputs(&f);
    let (candidates, quality) = rules::detect(&r, &c, &m, &f.config).unwrap();
    let kinds: BTreeSet<_> = candidates.iter().map(|c| c.family).collect();
    assert!(
        [
            "emerging-interest",
            "fading-interest",
            "returning-interest",
            "unusual-day",
            "directed-handoff",
            "verified-playback-companion",
            "time-of-day-shift"
        ]
        .iter()
        .all(|f| kinds.contains(f))
    );
    assert!(
        candidates.iter().all(|c| c.before.is_finite()
            && c.after.is_finite()
            && c.score >= 0.0
            && c.score <= 1.0)
    );
    let none = crate::multitasking::MultitaskingReport {
        timeline: m
            .timeline
            .as_ref()
            .map(|t| crate::multitasking::ActivityTimeline {
                start: t.start,
                end: t.end,
                segments: vec![],
            }),
        ..Default::default()
    };
    assert!(
        !rules::detect(&r, &c, &none, &f.config)
            .unwrap()
            .0
            .iter()
            .any(|c| c.family == "verified-playback-companion")
    );
    assert!(!quality.rejected_by_reason.is_empty());
}
#[test]
fn enrollment_is_explicit_and_content_mismatch_blocks_every_write() {
    let f = fixture();
    let before = std::fs::read(f.dir.path().join("activity.db")).unwrap();
    assert!(evaluate_fixture(&f, false).is_err());
    assert!(
        Reader::open(&f.store)
            .unwrap()
            .discoveries(None, 100)
            .unwrap()
            .is_empty()
    );
    let first = evaluate_fixture(&f, true).unwrap();
    assert!(first.quality.new_findings >= 2);
    let reader = Reader::open(&f.store).unwrap();
    let actions = reader.actions(0, 100).unwrap().len();
    drop(reader);
    assert!(evaluate_fixture(&f, false).is_ok());
    assert!(std::fs::read(f.dir.path().join("activity.db")).unwrap() == before);
    f.activity
        .conn
        .execute(
            "UPDATE intervals SET app_class='unrelated' WHERE id=(SELECT MIN(id) FROM intervals)",
            [],
        )
        .unwrap();
    assert!(evaluate_fixture(&f, true).is_err());
    assert_eq!(
        Reader::open(&f.store)
            .unwrap()
            .actions(0, 100)
            .unwrap()
            .len(),
        actions
    );
    // WAL may hold the deliberate correction without changing the main file.
    let changed: String = f
        .activity
        .conn
        .query_row(
            "SELECT app_class FROM intervals ORDER BY id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(changed, "unrelated");
}
#[test]
fn identical_evidence_and_cutoff_changes_do_not_mine_more_findings() {
    let f = fixture();
    let first = evaluate_fixture(&f, true).unwrap();
    assert!(first.quality.new_findings <= 3);
    let reader = Reader::open(&f.store).unwrap();
    let records = reader.discoveries(None, 100).unwrap();
    let versions: Vec<_> = records.iter().map(|d| (d.id.clone(), d.version)).collect();
    drop(reader);
    let again = evaluate_fixture(&f, false).unwrap();
    assert_eq!(again.quality.new_findings, 0);
    assert_eq!(again.quality.routine_updates, 0);
    assert_eq!(again.quality.material_revisions, 0);
    let reader = Reader::open(&f.store).unwrap();
    assert_eq!(
        versions,
        reader
            .discoveries(None, 100)
            .unwrap()
            .iter()
            .map(|d| (d.id.clone(), d.version))
            .collect::<Vec<_>>()
    );
}
#[test]
fn sparse_and_unknown_days_cannot_establish_absence_or_false_returns() {
    let f = fixture();
    let (mut r, c, m) = inputs(&f);
    for day in &mut r.days[7..21] {
        day.coverage_percent = None;
        day.foreground.seconds = None;
        day.exclusive_composition = None;
    }
    let (candidates, q) = rules::detect(&r, &c, &m, &f.config).unwrap();
    assert!(!candidates.iter().any(|c| matches!(
        c.family,
        "returning-interest" | "fading-interest" | "emerging-interest" | "time-of-day-shift"
    )));
    assert!(q.rejected_by_reason.contains_key("interest_coverage"));
}
#[test]
fn provenance_restored_copy_is_supported_but_replaced_history_is_not() {
    let f = fixture();
    evaluate_fixture(&f, true).unwrap();
    let copy = f.dir.path().join("restored.db");
    let mut target = rusqlite::Connection::open(&copy).unwrap();
    let backup = rusqlite::backup::Backup::new(&f.activity.conn, &mut target).unwrap();
    backup
        .run_to_completion(64, std::time::Duration::from_millis(1), None)
        .unwrap();
    drop(backup);
    drop(target);
    assert!(
        evaluate(
            &f.store,
            &copy,
            &f.dir.path().join("config.toml"),
            "2026-03-29",
            "synthetic-v2",
            false
        )
        .is_ok()
    );
    let other = f.dir.path().join("other.db");
    drop(Storage::open(Some(&other), &f.config).unwrap());
    assert!(
        evaluate(
            &f.store,
            &other,
            &f.dir.path().join("config.toml"),
            "2026-03-29",
            "synthetic-v2",
            false
        )
        .is_err()
    );
}
#[test]
fn ranking_is_deterministic_and_keeps_diverse_front_page() {
    let f = fixture();
    evaluate_fixture(&f, true).unwrap();
    let r = Reader::open(&f.store).unwrap();
    let data = crate::living::findings(
        &r,
        &DateBounds {
            from: "2026-03-01".into(),
            through: "2026-03-31".into(),
            timezone: None,
        },
    )
    .unwrap();
    let list = data["findings"].as_array().unwrap();
    assert!(list.len() >= 3);
    let families: BTreeSet<_> = list
        .iter()
        .take(3)
        .map(|v| {
            v["supporting"]["family"]
                .as_str()
                .unwrap_or("foreground-share-rise")
        })
        .collect();
    assert!(families.len() >= 2);
    assert_eq!(
        data,
        crate::living::findings(
            &r,
            &DateBounds {
                from: "2026-03-01".into(),
                through: "2026-03-31".into(),
                timezone: None
            }
        )
        .unwrap()
    );
}
#[test]
#[ignore = "explicit synthetic native fixture export"]
fn export_native() {
    let out = std::path::PathBuf::from(std::env::var("NAGORI_SYNTHETIC_OUTPUT").unwrap());
    assert!(out.starts_with("/tmp/"));
    std::fs::create_dir_all(&out).unwrap();
    let f = fixture();
    let result = evaluate_fixture(&f, true).unwrap();
    Reader::open(&f.store)
        .unwrap()
        .backup_to(&out.join("discoveries.db"))
        .unwrap();
    let mut target = rusqlite::Connection::open(out.join("activity.db")).unwrap();
    let backup = rusqlite::backup::Backup::new(&f.activity.conn, &mut target).unwrap();
    backup
        .run_to_completion(64, std::time::Duration::from_millis(1), None)
        .unwrap();
    drop(backup);
    drop(target);
    let (r, _, _) = inputs(&f);
    std::fs::write(
        out.join("daily.json"),
        serde_json::to_vec(&json!({"status":"ok","report":r})).unwrap(),
    )
    .unwrap();
    std::fs::write(out.join("config.toml"), "").unwrap();
    std::fs::write(
        out.join("quality.json"),
        serde_json::to_vec_pretty(&result).unwrap(),
    )
    .unwrap();
}

fn replace_focus(f: &Fixture, mode: &str) {
    f.activity
        .conn
        .execute("DELETE FROM intervals", [])
        .unwrap();
    f.activity
        .conn
        .execute("DELETE FROM media_intervals", [])
        .unwrap();
    let start = NaiveDate::from_ymd_opt(2026, 3, 2).unwrap();
    for n in 0..28 {
        let a = activity::midnight(start + Duration::days(n)).unwrap() + 10 * 3600;
        if mode == "ambiguous" {
            focus(&f.activity, "source", a, a + 900);
            focus(&f.activity, &format!("target-{}", n % 3), a + 900, a + 1800);
        } else {
            focus(&f.activity, "stable", a, a + 3600);
        }
    }
}
#[test]
fn stable_history_has_zero_positive_candidates_and_ambiguous_pairs_abstain() {
    let f = fixture();
    replace_focus(&f, "stable");
    let (r, c, m) = inputs(&f);
    let (candidates, _) = rules::detect(&r, &c, &m, &f.config).unwrap();
    assert!(candidates.is_empty());
    replace_focus(&f, "ambiguous");
    let (r, c, m) = inputs(&f);
    let (candidates, q) = rules::detect(&r, &c, &m, &f.config).unwrap();
    assert!(!candidates.iter().any(|c| c.family == "directed-handoff"));
    assert!(q.rejected_by_reason["handoff_support_or_ambiguity"] >= 3);
}
#[test]
fn no_transition_is_fabricated_across_a_tracking_gap() {
    let f = fixture();
    let start = NaiveDate::from_ymd_opt(2026, 3, 2).unwrap();
    for n in 0..28 {
        let a = activity::midnight(start + Duration::days(n)).unwrap() + 10 * 3600 + 890;
        f.activity.conn.execute("INSERT INTO unobserved_intervals(kind,started_at,ended_at) VALUES('unobserved',?1,?2)",[a,a+20]).unwrap();
    }
    let (r, c, m) = inputs(&f);
    assert!(
        !rules::detect(&r, &c, &m, &f.config)
            .unwrap()
            .0
            .iter()
            .any(|c| c.family == "directed-handoff")
    );
}
#[test]
fn routine_clock_shift_wraps_midnight_instead_of_claiming_twenty_hours() {
    let f = fixture();
    let (r, mut c, m) = inputs(&f);
    for span in &mut c.focus {
        if span.app_class == "code" {
            let date = Local
                .timestamp_opt(span.started_at, 0)
                .single()
                .unwrap()
                .date_naive();
            let recent = date >= NaiveDate::from_ymd_opt(2026, 3, 16).unwrap();
            let a = activity::midnight(date).unwrap() + if recent { 2 * 3600 } else { 22 * 3600 };
            span.started_at = a;
            span.ended_at = a + 1800;
        }
    }
    c.focus.sort_by_key(|s| s.started_at);
    let candidates = rules::detect(&r, &c, &m, &f.config).unwrap().0;
    let routine = candidates
        .iter()
        .find(|c| c.family == "time-of-day-shift")
        .unwrap();
    assert_eq!(routine.measures["signed_shift_minutes"], 240);
}
#[test]
fn routine_revisions_are_quiet_material_revisions_are_distinct_and_hidden_stays_hidden() {
    let f = fixture();
    let (r, c, m) = inputs(&f);
    let original = rules::detect(&r, &c, &m, &f.config)
        .unwrap()
        .0
        .into_iter()
        .find(|c| c.family == "returning-interest")
        .unwrap();
    let mut writer = Writer::open_existing(&f.store).unwrap();
    let checked = provenance::check(&f.activity, writer.read(), &r, "unit", true).unwrap();
    let guard = provenance::persist(&mut writer, &r, "unit", checked).unwrap();
    let mut q = Quality::default();
    persist(
        &mut writer,
        &r,
        "unit",
        &guard,
        vec![original.clone()],
        &mut q,
    )
    .unwrap();
    let d = writer
        .read()
        .discoveries(None, 100)
        .unwrap()
        .into_iter()
        .find(|d| d.analytical_family == "returning-interest")
        .unwrap();
    let first = writer
        .read()
        .revision(d.current_revision.as_ref().unwrap())
        .unwrap()
        .unwrap();
    let user = writer.read().user_state(&d.id).unwrap().unwrap();
    write(
        &mut writer,
        Operation::SetDiscoveryUserState {
            discovery_id: d.id.clone(),
            expected_version: user.version,
            seen_revision: d.current_revision.clone(),
            hidden: true,
            dismissed: true,
        },
    )
    .unwrap();
    let mut routine = original.clone();
    routine.after += 60.0;
    persist(&mut writer, &r, "unit", &guard, vec![routine], &mut q).unwrap();
    assert_eq!(q.routine_updates, 0);
    assert_eq!(q.material_revisions, 0);
    let mut ended = r;
    for day in &mut ended.days[14..] {
        for a in day.exclusive_composition.as_mut().unwrap() {
            if a.activity.key == "krita" {
                a.focused_seconds = 0;
            }
        }
    }
    persist(
        &mut writer,
        &ended,
        "unit",
        &guard,
        vec![original.clone()],
        &mut q,
    )
    .unwrap();
    assert_eq!(q.material_revisions, 1);
    let d = writer.read().discovery(&d.id).unwrap().unwrap();
    let latest = writer
        .read()
        .revision(d.current_revision.as_ref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(latest.state, first.state);
    assert_eq!(
        latest.evidence.original_bounds,
        first.evidence.original_bounds
    );
    assert_eq!(latest.evidence.supporting["trajectory"]["state"], "ended");
    assert_eq!(writer.read().revisions(&d.id, 0, 100).unwrap().len(), 2);
    assert!(
        crate::living::findings(writer.read(), &bounds(&ended)).unwrap()["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn historical_window_changes_outside_anchor_also_block_writes() {
    let f = fixture();
    evaluate_fixture(&f, true).unwrap();
    let count = Reader::open(&f.store)
        .unwrap()
        .actions(0, 100)
        .unwrap()
        .len();
    f.activity
        .conn
        .execute(
            "UPDATE intervals SET ended_at=ended_at-1 WHERE id=(SELECT MAX(id) FROM intervals)",
            [],
        )
        .unwrap();
    assert!(evaluate_fixture(&f, false).is_err());
    assert_eq!(
        count,
        Reader::open(&f.store)
            .unwrap()
            .actions(0, 100)
            .unwrap()
            .len()
    );
}
#[test]
fn row_budget_rejects_source_before_creating_any_discovery() {
    let f = fixture();
    let a = activity::midnight(NaiveDate::from_ymd_opt(2026, 3, 28).unwrap()).unwrap();
    f.activity.conn.execute(
        "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<131073) INSERT INTO unobserved_intervals(kind,started_at,ended_at) SELECT 'unobserved',?1,?1+1 FROM n",[a]).unwrap();
    assert!(matches!(
        evaluate_fixture(&f, true)
            .unwrap_err()
            .downcast_ref::<ContinuityError>(),
        Some(ContinuityError::InputRowBudget)
    ));
    assert!(
        Reader::open(&f.store)
            .unwrap()
            .discoveries(None, 100)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn phase1_enrollment_preserves_identity_and_is_not_a_behavioral_revision() {
    let f = fixture();
    let (report, _, _) = inputs(&f);
    let mut writer = Writer::open_existing(&f.store).unwrap();
    crate::living::evaluate_report(&mut writer, &report, "synthetic-v2").unwrap();
    let original = writer
        .read()
        .discoveries(None, 100)
        .unwrap()
        .into_iter()
        .find(|d| d.analytical_family == crate::living::FAMILY)
        .unwrap();
    let u = writer.read().user_state(&original.id).unwrap().unwrap();
    write(
        &mut writer,
        Operation::SetDiscoveryUserState {
            discovery_id: original.id.clone(),
            expected_version: u.version,
            seen_revision: original.current_revision.clone(),
            hidden: false,
            dismissed: false,
        },
    )
    .unwrap();
    drop(writer);
    evaluate_fixture(&f, true).unwrap();
    let reader = Reader::open(&f.store).unwrap();
    let d = reader.discovery(&original.id).unwrap().unwrap();
    assert_eq!(d.version, 2);
    let revision = reader
        .revision(d.current_revision.as_ref().unwrap())
        .unwrap()
        .unwrap();
    assert!(
        revision.evidence.source.coverage["source_witness_revision"]
            .as_str()
            .is_some()
    );
    // A richer same-subject card may suppress the generic card in the list;
    // inspect its preserved repository state directly.
    assert_eq!(revision.evidence.parameters["attention"], "routine_update");
    assert_eq!(
        revision.evidence.parameters["attention_revision"],
        json!(original.current_revision)
    );
}

#[test]
fn even_one_missing_quiet_day_cannot_establish_a_return() {
    let f = fixture();
    let (mut r, c, m) = inputs(&f);
    r.days[10].coverage_percent = None;
    r.days[10].foreground.seconds = None;
    r.days[10].exclusive_composition = None;
    assert!(
        !rules::detect(&r, &c, &m, &f.config)
            .unwrap()
            .0
            .iter()
            .any(|c| c.family == "returning-interest")
    );
}

#[test]
fn zero_foreground_denominators_are_not_zero_shares() {
    let f = fixture();
    let (mut r, c, m) = inputs(&f);
    for d in &mut r.days[..14] {
        d.foreground.seconds = Some(0);
        d.exclusive_composition = Some(vec![]);
        d.canonical_composition = Some(vec![]);
        d.recorded_foreground_seconds = 0;
    }
    let (candidates, q) = rules::detect(&r, &c, &m, &f.config).unwrap();
    assert!(
        !candidates
            .iter()
            .any(|c| matches!(c.family, "emerging-interest" | "fading-interest"))
    );
    assert!(q.rejected_by_reason["share_denominator_unavailable"] > 0);
}

#[test]
fn changing_the_caller_label_cannot_bypass_a_bound_store() {
    let f = fixture();
    evaluate_fixture(&f, true).unwrap();
    let count = Reader::open(&f.store)
        .unwrap()
        .actions(0, 100)
        .unwrap()
        .len();
    assert!(
        evaluate(
            &f.store,
            &f.dir.path().join("activity.db"),
            &f.dir.path().join("config.toml"),
            "2026-03-29",
            "different-label",
            true
        )
        .is_err()
    );
    assert_eq!(
        count,
        Reader::open(&f.store)
            .unwrap()
            .actions(0, 100)
            .unwrap()
            .len()
    );
}
#[test]
fn reserved_source_binding_is_atomic_across_independent_writers() {
    let f = fixture();
    let mut first = Writer::open_existing(&f.store).unwrap();
    let mut second = Writer::open_existing(&f.store).unwrap();
    let create = |name: &str| Operation::CreateDiscovery {
        discovery: NewDiscovery {
            id: Id::generate().unwrap(),
            analytical_family: SOURCE_WITNESS_FAMILY.into(),
            semantic_signature: name.into(),
            subjects: vec![subject(ActivityKind::Activity, name, SubjectRole::Subject)],
        },
    };
    write(&mut first, create("first")).unwrap();
    assert!(write(&mut second, create("second")).is_err());
    assert_eq!(first.read().discoveries(None, 100).unwrap().len(), 1);
}

#[test]
fn older_ranges_and_stale_witness_writers_cannot_replace_newer_conclusions() {
    let f = fixture();
    evaluate_fixture(&f, true).unwrap();
    let mut writer = Writer::open_existing(&f.store).unwrap();
    let guard = writer
        .read()
        .find_discovery(SOURCE_WITNESS_FAMILY, "synthetic-v2")
        .unwrap()
        .unwrap();
    let source = writer
        .read()
        .revision(guard.current_revision.as_ref().unwrap())
        .unwrap()
        .unwrap();
    let child = writer
        .read()
        .discoveries(None, 100)
        .unwrap()
        .into_iter()
        .find(|d| FAMILIES.contains(&d.analytical_family.as_str()))
        .unwrap();
    let evidence = writer
        .read()
        .revision(child.current_revision.as_ref().unwrap())
        .unwrap()
        .unwrap()
        .evidence;
    write(
        &mut writer,
        Operation::AppendRevision {
            discovery_id: guard.id,
            expected_current: guard.current_revision,
            revision_id: Id::generate().unwrap(),
            state: DiscoveryState::Established,
            evidence: Box::new(source.evidence),
        },
    )
    .unwrap();
    assert!(
        write(
            &mut writer,
            Operation::AppendRevision {
                discovery_id: child.id.clone(),
                expected_current: child.current_revision,
                revision_id: Id::generate().unwrap(),
                state: DiscoveryState::Established,
                evidence: Box::new(evidence)
            }
        )
        .is_err()
    );
    assert_eq!(writer.read().revisions(&child.id, 0, 100).unwrap().len(), 1);
    assert!(
        evaluate(
            &f.store,
            &f.dir.path().join("activity.db"),
            &f.dir.path().join("config.toml"),
            "2026-03-22",
            "synthetic-v2",
            false
        )
        .is_err()
    );
}
#[test]
fn relationship_counts_can_change_quietly_without_a_changed_relationship() {
    let f = fixture();
    let (r, c, m) = inputs(&f);
    let candidates = rules::detect(&r, &c, &m, &f.config).unwrap().0;
    let original = candidates
        .into_iter()
        .find(|c| c.family == "directed-handoff")
        .unwrap();
    let mut writer = Writer::open_existing(&f.store).unwrap();
    let checked = provenance::check(&f.activity, writer.read(), &r, "unit", true).unwrap();
    let guard = provenance::persist(&mut writer, &r, "unit", checked).unwrap();
    let mut q = Quality::default();
    persist(
        &mut writer,
        &r,
        "unit",
        &guard,
        vec![original.clone()],
        &mut q,
    )
    .unwrap();
    let mut more = original;
    more.after += 10.0;
    more.measures["transition_count"] = json!(more.after);
    more.measures["eligible_outgoing_transitions"] = json!(more.after);
    persist(&mut writer, &r, "unit", &guard, vec![more], &mut q).unwrap();
    assert_eq!(q.routine_updates, 0);
    assert_eq!(q.material_revisions, 0);
}

#[test]
fn withdrawal_evidence_counts_actual_eligible_dates_not_the_threshold() {
    let f = fixture();
    evaluate_fixture(&f, true).unwrap();
    let (mut r, _, _) = inputs(&f);
    r.days[0].coverage_percent = None;
    r.days[1].coverage_percent = None;
    let writer = Writer::open_existing(&f.store).unwrap();
    let mut candidates = vec![];
    reconcile(&writer, &r, "synthetic-v2", &mut candidates).unwrap();
    assert!(!candidates.is_empty());
    for c in candidates {
        assert!(!c.supported);
        assert_eq!(c.measures["eligible_days"], 26);
    }
}

#[test]
fn dense_window_above_old_row_and_byte_limits_has_compact_stable_witness() {
    let f = fixture();
    let start = NaiveDate::from_ymd_opt(2026, 3, 2).unwrap();
    f.activity.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    for day in 0..28 {
        let a = activity::midnight(start + Duration::days(day)).unwrap() + 11 * 3600;
        f.activity.conn.execute("WITH RECURSIVE n(x) AS (VALUES(0) UNION ALL SELECT x+1 FROM n WHERE x<399) INSERT INTO intervals(kind,app_class,started_at,ended_at,focus_policy_version) SELECT 'focused','dense-fixture',?1+x,?1+x+1,(SELECT focus_policy_version FROM intervals LIMIT 1) FROM n",[a]).unwrap();
    }
    f.activity.conn.execute_batch("COMMIT").unwrap();
    let first = evaluate_fixture(&f, true).unwrap();
    let r = Reader::open(&f.store).unwrap();
    let revision = r
        .revision(first.quality.source_witness.as_ref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(revision.evidence.method.version, 2);
    assert!(
        revision.evidence.supporting["current"]["record_count"]
            .as_u64()
            .unwrap()
            > 8192
    );
    assert!(
        revision.evidence.supporting["current"]["input_bytes"]
            .as_u64()
            .unwrap()
            > 393216
    );
    assert!(
        serde_json::to_vec(&revision.evidence.supporting)
            .unwrap()
            .len()
            < 1024
    );
    assert!(
        !serde_json::to_string(&revision.evidence.supporting)
            .unwrap()
            .contains("dense-fixture")
    );
    let again = evaluate_fixture(&f, false).unwrap();
    assert_eq!(first.quality.source_witness, again.quality.source_witness);
    assert_eq!(again.quality.new_findings, 0);
    f.activity
        .conn
        .execute(
            "UPDATE intervals SET app_class='changed' WHERE id=(SELECT MAX(id) FROM intervals)",
            [],
        )
        .unwrap();
    assert!(matches!(
        evaluate_fixture(&f, false)
            .unwrap_err()
            .downcast_ref::<ContinuityError>(),
        Some(ContinuityError::EvidenceChanged)
    ));
}

#[test]
fn legacy_witness_is_checked_before_quiet_digest_upgrade() {
    let f = fixture();
    let first = evaluate_fixture(&f, true).unwrap();
    let id = first.quality.source_witness.unwrap();
    let mut writer = Writer::open_existing(&f.store).unwrap();
    let revision = writer.read().revision(&id).unwrap().unwrap();
    let mut evidence = revision.evidence.clone();
    evidence.method.version = 1;
    for key in ["anchor", "current"] {
        let old = &evidence.supporting[key];
        evidence.supporting.insert(
            key.into(),
            provenance::legacy_content(
                &f.activity,
                old["from_ts"].as_i64().unwrap(),
                old["through_exclusive_ts"].as_i64().unwrap(),
                true,
            )
            .unwrap(),
        );
    }
    let legacy = Id::generate().unwrap();
    write(
        &mut writer,
        Operation::AppendRevision {
            discovery_id: revision.discovery_id,
            expected_current: Some(id),
            revision_id: legacy.clone(),
            state: DiscoveryState::Established,
            evidence: Box::new(evidence),
        },
    )
    .unwrap();
    drop(writer);
    let upgraded = evaluate_fixture(&f, false).unwrap();
    assert_eq!(upgraded.quality.new_findings, 0);
    assert_eq!(upgraded.quality.material_revisions, 0);
    let reader = Reader::open(&f.store).unwrap();
    assert_eq!(
        reader
            .revision(&legacy)
            .unwrap()
            .unwrap()
            .evidence
            .method
            .version,
        1
    );
    assert_eq!(
        reader
            .revision(upgraded.quality.source_witness.as_ref().unwrap())
            .unwrap()
            .unwrap()
            .evidence
            .method
            .version,
        2
    );
}

#[test]
fn streaming_byte_budget_rejects_aggregate_input_before_any_write() {
    let f = fixture();
    let a = activity::midnight(NaiveDate::from_ymd_opt(2026, 3, 28).unwrap()).unwrap();
    let label = "x".repeat(1024 * 1024);
    f.activity.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    for n in 0..17 {
        f.activity.conn.execute("INSERT INTO intervals(kind,app_class,started_at,ended_at) VALUES('focused',?1,?2,?2+1)",rusqlite::params![label,a+n]).unwrap();
    }
    f.activity.conn.execute_batch("COMMIT").unwrap();
    let error = provenance::content(&f.activity, a, a + 86400, true).unwrap_err();
    assert!(matches!(
        error.downcast_ref::<ContinuityError>(),
        Some(ContinuityError::InputByteBudget)
    ));
    assert!(
        Reader::open(&f.store)
            .unwrap()
            .discoveries(None, 100)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn app_rules_survive_browser_capability_boundaries_and_media_absence_is_unknown() {
    let f = fixture();
    let (mut r, c, _) = inputs(&f);
    for (i, d) in r.days.iter_mut().enumerate() {
        d.capabilities.browser_domains.state = if i < 14 {
            explore::Availability::Unknown
        } else {
            explore::Availability::Available
        };
        d.capabilities.browser_domains.schema_support = if i < 14 {
            explore::Availability::NotSupportedHistorically
        } else {
            explore::Availability::Available
        };
    }
    let media = crate::multitasking::MultitaskingReport {
        total_seconds: 0,
        daily: vec![],
        heatmap: vec![],
        sources: vec![],
        timeline: None,
    };
    let (found, q) = rules::detect(&r, &c, &media, &f.config).unwrap();
    assert!(found.iter().any(|c| c.family == "emerging-interest"));
    assert!(found.iter().all(|c| {
        c.subjects
            .iter()
            .all(|s| s.activity.kind != ActivityKind::Domain)
    }));
    assert_eq!(
        q.abstentions_by_family["verified-playback-companion"]["no_verified_playback_overlap_unknown_is_not_silence"],
        1
    );
    assert!(crate::living::samples(&r).is_ok());
    let mut writer = Writer::open_existing(&f.store).unwrap();
    assert!(crate::living::evaluate_report(&mut writer, &r, "unit").is_ok());
}
fn add_report_activity(
    report: &mut explore::DailyReport,
    key: &str,
    seconds: impl Fn(usize) -> i64,
) {
    for (i, d) in report.days.iter_mut().enumerate() {
        let n = seconds(i);
        if n == 0 {
            continue;
        }
        let a = explore::ActivityAmount {
            activity: explore::ActivityId {
                kind: explore::ActivityKind::App,
                key: key.into(),
            },
            name: key.into(),
            focused_seconds: n,
        };
        d.canonical_composition
            .as_mut()
            .unwrap()
            .push(explore::ActivityAmount {
                activity: explore::ActivityId {
                    kind: explore::ActivityKind::App,
                    key: key.into(),
                },
                name: key.into(),
                focused_seconds: n,
            });
        d.exclusive_composition.as_mut().unwrap().push(a);
        d.foreground.seconds = Some(d.foreground.seconds.unwrap() + n);
        d.recorded_foreground_seconds += n;
    }
}
#[test]
fn calibrated_growth_fading_and_frequency_have_negative_controls() {
    let f = fixture();
    let (mut r, c, m) = inputs(&f);
    add_report_activity(&mut r, "growing-game", |i| {
        if i == 0 {
            9360
        } else if (14..21).contains(&i) {
            5400
        } else {
            0
        }
    });
    add_report_activity(&mut r, "fading-game", |i| {
        if i < 4 {
            7704
        } else if i == 20 {
            7056
        } else {
            0
        }
    });
    add_report_activity(&mut r, "single-spike", |i| if i == 25 { 36000 } else { 0 });
    add_report_activity(&mut r, "steady-control", |_| 1800);
    let found = rules::detect(&r, &c, &m, &f.config).unwrap().0;
    assert!(found.iter().any(|c|c.family=="growing-interest" && c.subjects[0].activity.key=="growing-game"));
    assert!(
        found
            .iter()
            .any(|c| c.family == "fading-interest" && c.subjects[0].activity.key == "fading-game")
    );
    assert!(!found.iter().any(|c| {
        ["growing-interest", "frequent-interest", "emerging-interest"].contains(&c.family)
            && ["single-spike", "steady-control"].contains(&c.subjects[0].activity.key.as_str())
    }));
    for d in &mut r.days[14..24] {
        d.coverage_percent = None;
        d.foreground.seconds = None;
        d.exclusive_composition = None;
    }
    assert!(
        !rules::detect(&r, &c, &m, &f.config)
            .unwrap()
            .0
            .iter()
            .any(|c| c.subjects[0].activity.key == "fading-game")
    );
}
#[test]
fn historical_validity_and_trajectory_are_independent_and_updates_are_categorical() {
    let f = fixture();
    evaluate_fixture(&f, true).unwrap();
    let (mut r, _, _) = inputs(&f);
    let mut writer = Writer::open_existing(&f.store).unwrap();
    let d = writer
        .read()
        .discoveries(None, 100)
        .unwrap()
        .into_iter()
        .find(|d| d.analytical_family == crate::living::FAMILY)
        .unwrap();
    let first = writer.read().revisions(&d.id, 0, 1).unwrap().remove(0);
    let valid = history::check_originals(&f.activity, writer.read()).unwrap();
    assert_eq!(valid[&d.id], history::Validity::Valid);
    // Equal relative shares in the new comparison: plateau, not invalidation.
    for day in &mut r.days[14..] {
        let rows = day.exclusive_composition.as_mut().unwrap();
        for a in rows {
            if a.activity.key == d.subjects[0].activity.key {
                a.focused_seconds = 0;
            }
        }
    }
    let guard = first.evidence.source.coverage["source_witness_revision"]
        .as_str()
        .unwrap();
    let guard = Id::try_from(guard.to_owned()).unwrap();
    assert!(history::update(&mut writer, &d, &r, Some(&guard), &valid, false).unwrap());
    let current = writer.read().discovery(&d.id).unwrap().unwrap();
    let latest = writer
        .read()
        .revision(current.current_revision.as_ref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(latest.state, first.state);
    assert_eq!(
        latest.evidence.original_bounds,
        first.evidence.original_bounds
    );
    assert_eq!(latest.evidence.conclusion, first.evidence.conclusion);
    assert_eq!(latest.evidence.supporting["historical_validity"], "valid");
    assert_eq!(latest.evidence.supporting["trajectory"]["state"], "ended");
    r.requested_range.from = "2026-03-09".into();
    r.requested_range.through = "2026-04-05".into();
    assert!(!history::update(&mut writer, &current, &r, Some(&guard), &valid, false).unwrap());
    // A changed source record is independently detected, not described as behavior.
    f.activity.conn.execute("UPDATE intervals SET app_class='source-change' WHERE id=(SELECT MIN(id) FROM intervals)",[]).unwrap();
    let changed = history::check_originals(&f.activity, writer.read()).unwrap();
    assert_eq!(changed[&d.id], history::Validity::SourceChanged);
    assert!(history::update(&mut writer, &current, &r, Some(&guard), &changed, false).unwrap());
    assert_eq!(
        writer.read().discovery(&d.id).unwrap().unwrap().state,
        first.state
    );
    assert_eq!(
        writer
            .read()
            .revision(&first.id)
            .unwrap()
            .unwrap()
            .evidence
            .conclusion,
        first.evidence.conclusion
    );
}

#[test]
fn legacy_rolling_withdrawal_is_repaired_but_explicit_unsupported_conclusion_is_preserved() {
    let f = fixture();
    evaluate_fixture(&f, true).unwrap();
    let mut writer = Writer::open_existing(&f.store).unwrap();
    let d = writer
        .read()
        .discoveries(None, 100)
        .unwrap()
        .into_iter()
        .find(|d| d.analytical_family == crate::living::FAMILY)
        .unwrap();
    let first = writer.read().revisions(&d.id, 0, 1).unwrap().remove(0);
    let mut old = first.evidence.clone();
    old.method.version = 1;
    old.supporting.remove("historical_validity");
    old.supporting.remove("trajectory");
    old.parameters.insert("window_days".into(), json!(14));
    old.conclusion = "The rolling comparison no longer qualifies.".into();
    write(
        &mut writer,
        Operation::AppendRevision {
            discovery_id: d.id.clone(),
            expected_current: d.current_revision,
            revision_id: Id::generate().unwrap(),
            state: DiscoveryState::Unsupported,
            evidence: Box::new(old),
        },
    )
    .unwrap();
    drop(writer);
    evaluate_fixture(&f, false).unwrap();
    let mut writer = Writer::open_existing(&f.store).unwrap();
    let repaired = writer.read().discovery(&d.id).unwrap().unwrap();
    let revision = writer
        .read()
        .revision(repaired.current_revision.as_ref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(repaired.state, first.state);
    assert_eq!(revision.evidence.reason, RevisionReason::MethodChange);
    assert_eq!(revision.evidence.conclusion, first.evidence.conclusion);
    let mut explicit = revision.evidence;
    explicit.method.version = METHOD;
    explicit.conclusion = "Explicitly unsupported conclusion.".into();
    write(
        &mut writer,
        Operation::AppendRevision {
            discovery_id: d.id.clone(),
            expected_current: repaired.current_revision,
            revision_id: Id::generate().unwrap(),
            state: DiscoveryState::Unsupported,
            evidence: Box::new(explicit),
        },
    )
    .unwrap();
    drop(writer);
    evaluate_fixture(&f, false).unwrap();
    let reader = Reader::open(&f.store).unwrap();
    let current = reader.discovery(&d.id).unwrap().unwrap();
    let current = reader
        .revision(current.current_revision.as_ref().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(current.state, DiscoveryState::Unsupported);
    assert_eq!(
        current.evidence.conclusion,
        "Explicitly unsupported conclusion."
    );
}
#[test]
fn overlapping_classifier_changes_do_not_bypass_hidden_interest_or_create_duplicate_cards() {
    let f = fixture();
    let (r, c, m) = inputs(&f);
    let mut original = rules::detect(&r, &c, &m, &f.config)
        .unwrap()
        .0
        .into_iter()
        .find(|c| c.family == "emerging-interest")
        .unwrap();
    let mut writer = Writer::open_existing(&f.store).unwrap();
    let checked = provenance::check(&f.activity, writer.read(), &r, "unit", true).unwrap();
    let guard = provenance::persist(&mut writer, &r, "unit", checked).unwrap();
    let mut q = Quality::default();
    persist(
        &mut writer,
        &r,
        "unit",
        &guard,
        vec![original.clone()],
        &mut q,
    )
    .unwrap();
    let d = writer
        .read()
        .discoveries(None, 100)
        .unwrap()
        .into_iter()
        .find(|d| d.analytical_family == "emerging-interest")
        .unwrap();
    let u = writer.read().user_state(&d.id).unwrap().unwrap();
    write(
        &mut writer,
        Operation::SetDiscoveryUserState {
            discovery_id: d.id,
            expected_version: u.version,
            seen_revision: None,
            hidden: true,
            dismissed: true,
        },
    )
    .unwrap();
    original.family = "frequent-interest";
    persist(&mut writer, &r, "unit", &guard, vec![original], &mut q).unwrap();
    assert_eq!(q.new_findings, 1);
    assert_eq!(
        q.rejected_by_reason["overlapping_interest_already_known"],
        1
    );
    assert_eq!(writer.read().discoveries(None, 100).unwrap().len(), 2);
}
#[test]
fn duplicate_playback_sources_do_not_inflate_verified_overlap() {
    let f = fixture();
    let (r, c, mut m) = inputs(&f);
    let before = rules::detect(&r, &c, &m, &f.config)
        .unwrap()
        .0
        .into_iter()
        .filter(|c| c.family == "verified-playback-companion")
        .map(|c| (c.subjects, c.after))
        .collect::<BTreeMap<_, _>>();
    for segment in &mut m.timeline.as_mut().unwrap().segments {
        if let Some(a) = segment.audio.first() {
            segment.audio.push(crate::multitasking::TimelineSource {
                app_class: a.app_class.clone(),
                label: a.label.clone(),
                attribution: a.attribution.clone(),
            });
        }
    }
    let after = rules::detect(&r, &c, &m, &f.config)
        .unwrap()
        .0
        .into_iter()
        .filter(|c| c.family == "verified-playback-companion")
        .map(|c| (c.subjects, c.after))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(before, after);
}

#[test]
fn maintenance_checkpoint_atomicity_cancellation_and_not_due_reads() {
    use std::sync::{Arc, atomic::AtomicBool};
    let f = fixture();
    evaluate_fixture(&f, true).unwrap();
    let before = std::fs::read(f.dir.path().join("activity.db")).unwrap();
    let run = |force, token| {
        crate::discovery_lifecycle::maintain(
            &f.store,
            &f.dir.path().join("activity.db"),
            &f.dir.path().join("config.toml"),
            "2026-03-29",
            "synthetic-v2",
            force,
            Arc::new(AtomicBool::new(token)),
        )
    };
    let completed = run(false, false).unwrap();
    assert_eq!(completed.state, "succeeded");
    assert_eq!(
        completed.last_success_through.as_deref(),
        Some("2026-03-29")
    );
    let reader = Reader::open(&f.store).unwrap();
    let actions = reader.actions(0, 100).unwrap().len();
    drop(reader);
    assert_eq!(run(false, false).unwrap().run_id, completed.run_id);
    assert_eq!(
        Reader::open(&f.store)
            .unwrap()
            .actions(0, 100)
            .unwrap()
            .len(),
        actions
    );
    assert!(run(true, true).is_err());
    let cp = crate::discovery_lifecycle::checkpoint(&Reader::open(&f.store).unwrap()).unwrap();
    assert_eq!(cp.state, "cancelled");
    assert_eq!(cp.last_success_ts, completed.last_success_ts);
    assert!(cp.next_attempt_ts > cp.started_at);
    assert_eq!(
        std::fs::read(f.dir.path().join("activity.db")).unwrap(),
        before
    );
    // Simulated interrupted writer: all analytical rows and receipts roll back.
    let mut writer = Writer::open_existing(&f.store).unwrap();
    let count = writer.read().discoveries(None, 100).unwrap().len();
    let result: Result<()> = writer.atomic(|w| {
        write(
            w,
            Operation::CreateDiscovery {
                discovery: NewDiscovery {
                    id: Id::generate()?,
                    analytical_family: "fixture-rollback".into(),
                    semantic_signature: "fixture-rollback".into(),
                    subjects: vec![subject(ActivityKind::App, "fixture", SubjectRole::Subject)],
                },
            },
        )?;
        anyhow::bail!("synthetic failure")
    });
    assert!(result.is_err());
    assert_eq!(writer.read().discoveries(None, 100).unwrap().len(), count);
}
#[test]
fn saved_library_revisits_hidden_discoveries_without_reinterpreting_evidence() {
    let f = fixture();
    evaluate_fixture(&f, true).unwrap();
    let mut writer = Writer::open_existing(&f.store).unwrap();
    let d = writer
        .read()
        .discoveries(None, 100)
        .unwrap()
        .into_iter()
        .find(|d| FAMILIES.contains(&d.analytical_family.as_str()))
        .unwrap();
    let user = writer.read().user_state(&d.id).unwrap().unwrap();
    write(
        &mut writer,
        Operation::SetDiscoveryUserState {
            discovery_id: d.id.clone(),
            expected_version: user.version,
            seen_revision: d.current_revision.clone(),
            hidden: true,
            dismissed: true,
        },
    )
    .unwrap();
    let (r, _, _) = inputs(&f);
    assert!(
        !crate::living::findings(writer.read(), &bounds(&r)).unwrap()["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["id"] == d.id.as_str())
    );
    let library = crate::living::browse(writer.read(), 0, 20).unwrap();
    assert!(
        library["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["id"] == d.id.as_str() && v["supporting"]["dismissed"] == true)
    );
    assert!(crate::living::browse(writer.read(), 101, 20).is_err());
}

#[test]
fn maintenance_recovers_a_durable_interrupted_checkpoint() {
    use std::sync::{Arc, atomic::AtomicBool};
    let f = fixture();
    evaluate_fixture(&f, true).unwrap();
    let mut writer = Writer::open_existing(&f.store).unwrap();
    let interrupted = crate::discovery_lifecycle::Checkpoint {
        run_id: "interrupted-fixture".into(),
        state: "running".into(),
        through: "2026-03-29".into(),
        method_version: METHOD,
        started_at: chrono::Utc::now().timestamp() - 60,
        next_attempt_ts: chrono::Utc::now().timestamp() + 86400,
        ..Default::default()
    };
    crate::discovery_lifecycle::save(&mut writer, &interrupted).unwrap();
    drop(writer);
    let cp = crate::discovery_lifecycle::maintain(
        &f.store,
        &f.dir.path().join("activity.db"),
        &f.dir.path().join("config.toml"),
        "2026-03-29",
        "synthetic-v2",
        false,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert_eq!(cp.state, "succeeded");
    assert_ne!(cp.run_id, interrupted.run_id);
}
#[test]
fn cooperative_cancel_interrupts_dense_read_without_partial_analytical_revisions() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let f = fixture();
    let a = activity::midnight(NaiveDate::from_ymd_opt(2026, 3, 28).unwrap()).unwrap();
    f.activity.conn.execute("WITH RECURSIVE n(x) AS (VALUES(0) UNION ALL SELECT x+1 FROM n WHERE x<49999) INSERT INTO intervals(kind,app_class,started_at,ended_at) SELECT 'focused','dense-cancel-fixture',?1+x,?1+x+1 FROM n",[a]).unwrap();
    evaluate_fixture(&f, true).unwrap();
    let reader = Reader::open(&f.store).unwrap();
    let before: Vec<_> = reader
        .discoveries(None, 100)
        .unwrap()
        .into_iter()
        .filter(|d| {
            FAMILIES.contains(&d.analytical_family.as_str())
                || d.analytical_family == crate::living::FAMILY
        })
        .map(|d| (d.id, d.current_revision))
        .collect();
    drop(reader);
    let token = Arc::new(AtomicBool::new(false));
    let cancel = token.clone();
    let worker = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(10));
        cancel.store(true, Ordering::Relaxed);
    });
    let result = crate::discovery_lifecycle::maintain(
        &f.store,
        &f.dir.path().join("activity.db"),
        &f.dir.path().join("config.toml"),
        "2026-03-29",
        "synthetic-v2",
        true,
        token,
    );
    worker.join().unwrap();
    assert!(result.is_err());
    let reader = Reader::open(&f.store).unwrap();
    assert_eq!(
        crate::discovery_lifecycle::checkpoint(&reader)
            .unwrap()
            .state,
        "cancelled"
    );
    let after: Vec<_> = reader
        .discoveries(None, 100)
        .unwrap()
        .into_iter()
        .filter(|d| {
            FAMILIES.contains(&d.analytical_family.as_str())
                || d.analytical_family == crate::living::FAMILY
        })
        .map(|d| (d.id, d.current_revision))
        .collect();
    assert_eq!(before, after);
}

#[test]
fn detected_pinned_discoveries_narrate_without_analytical_or_authored_writes() {
    let f = fixture();
    evaluate_fixture(&f, true).unwrap();
    let reader = Reader::open(&f.store).unwrap();
    let discoveries = reader.discoveries(None, 100).unwrap();
    assert!(!discoveries.is_empty());
    let actions = reader.actions(0, 100).unwrap();
    let activity_before = std::fs::read(f.dir.path().join("activity.db")).unwrap();
    for d in discoveries
        .iter()
        .filter(|d| FAMILIES.contains(&d.analytical_family.as_str()))
    {
        let pinned = d.current_revision.as_ref().unwrap();
        let evidence = reader.revision(pinned).unwrap().unwrap().evidence;
        for lens in ["day", "week", "month", "year", "life"] {
            let i = crate::narration::input(
                &reader,
                crate::narration::Kind::Discovery,
                &d.id,
                pinned,
                lens,
                true,
            )
            .unwrap();
            let result = crate::narration::narrate(
                &Default::default(),
                &i,
                &f.dir.path().join("unused-cache"),
                false,
                &|| panic!("Disabled narration must not request inference"),
            )
            .unwrap();
            assert_eq!(result["state"], "disabled");
            assert_eq!(result["revision_id"], pinned.as_str());
            assert!(result["ai"].is_null());
            assert!(!result["deterministic"].as_str().unwrap().is_empty());
        }
        assert_eq!(reader.revision(pinned).unwrap().unwrap().evidence, evidence);
    }
    assert!(!f.dir.path().join("unused-cache").exists());
    assert_eq!(reader.actions(0, 100).unwrap().len(), actions.len());
    drop(reader);
    let repeated = evaluate_fixture(&f, false).unwrap();
    assert_eq!(repeated.quality.new_findings, 0);
    assert_eq!(repeated.quality.material_revisions, 0);
    assert_eq!(repeated.quality.routine_updates, 0);
    assert_eq!(
        std::fs::read(f.dir.path().join("activity.db")).unwrap(),
        activity_before
    );
}
