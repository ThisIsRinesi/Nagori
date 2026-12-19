use super::*;
use rusqlite::Connection;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

fn id(n: u64) -> Id {
    Id::try_from(format!("{n:032x}")).unwrap()
}
fn bounds(from: &str, through: &str) -> DateBounds {
    DateBounds {
        from: from.into(),
        through: through.into(),
        timezone: Some("UTC".into()),
    }
}
fn original() -> DateBounds {
    bounds("2026-01-01", "2026-01-14")
}
fn subject(key: &str) -> Subject {
    Subject {
        activity: ActivityRef {
            kind: ActivityKind::App,
            key: key.into(),
        },
        role: SubjectRole::Subject,
    }
}
fn evidence() -> Evidence {
    Evidence {
        original_bounds: original(),
        method: Method {
            name: "fixture-composition".into(),
            version: 1,
            parameters_version: 1,
        },
        parameters: json!({"window_days":14}).as_object().unwrap().clone(),
        supporting: json!({"matching_days":10}).as_object().unwrap().clone(),
        denominators: json!({"eligible_days":{"count":12,"unit":"days"}})
            .as_object()
            .unwrap()
            .clone(),
        source: SourceProvenance {
            dataset_id: Some("synthetic:dataset-a".into()),
            telemetry_revision: Some("synthetic-generation-1".into()),
            cutoff_ts: 1_769_385_600,
            coverage: json!({"observed_seconds":100000,"unknown_seconds":2000})
                .as_object()
                .unwrap()
                .clone(),
            capabilities: json!({"historical_policy":"unknown","media":"unavailable"})
                .as_object()
                .unwrap()
                .clone(),
            limitations: vec!["synthetic fixture; no activity database opened".into()],
        },
        activity_references: vec![subject("fixture-editor")],
        conclusion: "Observed composition shifted in the supported dates".into(),
        reason: RevisionReason::UnknownOrigin,
        change_reference: None,
    }
}
fn create_discovery(id: Id) -> Operation {
    Operation::CreateDiscovery {
        discovery: NewDiscovery {
            id,
            analytical_family: "composition".into(),
            semantic_signature: "app:fixture-editor|weekday-evening".into(),
            subjects: vec![subject("fixture-editor")],
        },
    }
}
fn append(
    discovery_id: Id,
    expected_current: Option<Id>,
    revision_id: Id,
    state: DiscoveryState,
) -> Operation {
    Operation::AppendRevision {
        discovery_id,
        expected_current,
        revision_id,
        state,
        evidence: Box::new(evidence()),
    }
}
fn apply(w: &mut Writer, operation: Operation) -> Receipt {
    w.apply(&WriteRequest {
        id: Id::generate().unwrap(),
        operation,
    })
    .unwrap()
}
fn fresh() -> (tempfile::TempDir, Writer) {
    let dir = tempfile::tempdir().unwrap();
    let writer = Writer::create(&dir.path().join("discoveries.db")).unwrap();
    (dir, writer)
}
fn established(w: &mut Writer) {
    apply(w, create_discovery(id(1)));
    apply(w, append(id(1), None, id(2), DiscoveryState::Established));
}
fn context() -> SourceContext {
    SourceContext {
        dataset: SourceDataset::Present {
            dataset_id: Some("synthetic:dataset-a".into()),
            telemetry_revision: Some("synthetic-generation-1".into()),
            available_bounds: Some(original()),
        },
        supported_methods: BTreeSet::from([evidence().method]),
        identities: Some(BTreeMap::from([(
            subject("fixture-editor").activity,
            IdentityResolution::Present,
        )])),
    }
}
fn assert_code(error: anyhow::Error, code: RepositoryError) {
    assert_eq!(error.downcast_ref::<RepositoryError>(), Some(&code));
}

#[test]
fn fresh_owned_schema_and_read_only_do_not_initialize_or_migrate() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, w) = fresh();
    let db = dir.path().join("discoveries.db");
    assert_eq!(
        fs::metadata(&db).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        w.reader
            .conn
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        SCHEMA_VERSION
    );
    assert_eq!(
        w.reader
            .conn
            .pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0))
            .unwrap(),
        "wal"
    );
    assert_eq!(
        w.reader
            .conn
            .pragma_query_value(None, "synchronous", |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
    let r = Reader::open(&db).unwrap();
    assert!(r.conn.is_readonly("main").unwrap());
    assert!(r.conn.execute("DELETE FROM discoveries", []).is_err());
    r.verify_integrity().unwrap();
    let missing = dir.path().join("absent.db");
    assert!(Reader::open(&missing).is_err());
    assert!(Writer::open_existing(&missing).is_err());
    assert!(!missing.exists());
    assert!(Writer::create(&db).is_err());
}
#[test]
fn newer_uninitialized_and_foreign_databases_are_rejected_without_changes() {
    let (dir, w) = fresh();
    let db = dir.path().join("discoveries.db");
    drop(w);
    let c = Connection::open(&db).unwrap();
    c.pragma_update(None, "user_version", 99).unwrap();
    drop(c);
    let before = fs::read(&db).unwrap();
    assert_code(
        Reader::open(&db).err().unwrap(),
        RepositoryError::IncompatibleSchema,
    );
    assert_code(
        Writer::open_existing(&db).err().unwrap(),
        RepositoryError::IncompatibleSchema,
    );
    assert_eq!(fs::read(&db).unwrap(), before);
    let blank = dir.path().join("blank.db");
    fs::write(&blank, []).unwrap();
    assert!(Reader::open(&blank).is_err());
    assert!(Writer::open_existing(&blank).is_err());
    assert!(fs::read(&blank).unwrap().is_empty());
}
#[test]
fn migration_ddl_header_and_log_roll_back_together() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Connection::open(dir.path().join("migration.db")).unwrap();
    c.pragma_update(None, "journal_mode", "WAL").unwrap();
    let invalid = format!("{}\nTHIS IS NOT SQL;", schema::V2);
    assert!(schema::migrate_initial(&mut c, &invalid).is_err());
    assert!(c.is_autocommit());
    assert_eq!(
        c.query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type='table'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    assert_eq!(
        c.pragma_query_value(None, "application_id", |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        c.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    schema::migrate_initial(&mut c, schema::V2).unwrap();
    schema::validate(&c).unwrap();
}
#[test]
fn legacy_stores_skip_retired_operations_without_migration() {
    let (dir, mut w) = fresh();
    let path = dir.path().join("discoveries.db");
    w.reader
        .conn
        .execute_batch(
            "
        PRAGMA user_version=1;
        UPDATE discovery_schema_migrations SET version=1;
        INSERT INTO write_requests(id,operation_json,receipt_json,created_at)
        VALUES('000000000000000000000000000000ff','{\"kind\":\"retired\"}','{}',0);
    ",
        )
        .unwrap();
    established(&mut w);
    drop(w);
    let before = fs::read(&path).unwrap();
    let r = Reader::open(&path).unwrap();
    assert_eq!(r.schema_version().unwrap(), 1);
    let first = r.actions(0, 1).unwrap();
    assert_eq!(first[0].sequence, 2);
    assert_eq!(r.actions(first[0].sequence, 1).unwrap()[0].sequence, 3);
    assert_eq!(fs::read(&path).unwrap(), before);
    drop(r);
    let mut writer = Writer::open_existing(&path).unwrap();
    apply(
        &mut writer,
        append(id(1), Some(id(2)), id(3), DiscoveryState::Established),
    );
    assert_eq!(writer.read().schema_version().unwrap(), 1);
    writer.read().verify_integrity().unwrap();
}

#[test]
fn revisions_promote_demote_and_hide_without_replacing_identity_or_history() {
    let (_dir, mut w) = fresh();
    apply(&mut w, create_discovery(id(1)));
    apply(
        &mut w,
        append(id(1), None, id(2), DiscoveryState::Tentative),
    );
    apply(
        &mut w,
        Operation::SetDiscoveryUserState {
            discovery_id: id(1),
            expected_version: 0,
            seen_revision: Some(id(2)),
            hidden: true,
            dismissed: true,
        },
    );
    apply(
        &mut w,
        append(id(1), Some(id(2)), id(3), DiscoveryState::Established),
    );
    let d = w.read().discovery(&id(1)).unwrap().unwrap();
    assert_eq!(d.state, DiscoveryState::Established);
    assert_eq!(d.current_revision, Some(id(3)));
    assert_eq!(d.version, 2);
    apply(
        &mut w,
        append(id(1), Some(id(3)), id(4), DiscoveryState::Unsupported),
    );
    let d = w.read().discovery(&id(1)).unwrap().unwrap();
    assert_eq!(d.state, DiscoveryState::Unsupported);
    assert_eq!(d.id, id(1));
    let u = w.read().user_state(&id(1)).unwrap().unwrap();
    assert!(u.hidden && u.dismissed);
    assert_eq!(u.seen_revision, Some(id(2)));
    assert_eq!(u.version, 1);
    let revisions = w.read().revisions(&id(1), 0, 100).unwrap();
    assert_eq!(revisions.len(), 3);
    assert_eq!(revisions[0].state, DiscoveryState::Tentative);
    assert_eq!(revisions[1].state, DiscoveryState::Established);
    assert!(
        w.reader
            .conn
            .execute(
                "UPDATE evidence_revisions SET evidence_json='{}' WHERE id=?1",
                [id(2).as_str()]
            )
            .is_err()
    );
    assert!(
        w.reader
            .conn
            .execute(
                "DELETE FROM evidence_revisions WHERE id=?1",
                [id(2).as_str()]
            )
            .is_err()
    );
    // REPLACE must not bypass immutability through SQLite's delete/insert path.
    assert!(w.reader.conn.execute("INSERT OR REPLACE INTO evidence_revisions SELECT * FROM evidence_revisions WHERE id=?1", [id(2).as_str()]).is_err());
    assert!(
        w.reader
            .conn
            .execute(
                "INSERT OR REPLACE INTO write_requests SELECT * FROM write_requests LIMIT 1",
                []
            )
            .is_err()
    );
    assert!(w.reader.conn.execute("INSERT OR REPLACE INTO discovery_user_state SELECT * FROM discovery_user_state WHERE discovery_id=?1", [id(1).as_str()]).is_err());
    w.read().verify_integrity().unwrap();
}
#[test]
fn exact_retries_replay_original_receipt_and_reused_ids_cannot_change_payload() {
    let (_dir, mut w) = fresh();
    let req = WriteRequest {
        id: id(100),
        operation: create_discovery(id(10)),
    };
    let first = w.apply(&req).unwrap();
    let replay = w.apply(&req).unwrap();
    assert!(!first.replayed && replay.replayed);
    assert_eq!(first.entity_id, replay.entity_id);
    assert_eq!(w.read().discoveries(None, 100).unwrap().len(), 1);
    let changed = WriteRequest {
        id: req.id.clone(),
        operation: create_discovery(id(11)),
    };
    assert_code(
        w.apply(&changed).unwrap_err(),
        RepositoryError::IdempotencyConflict,
    );
    apply(
        &mut w,
        append(id(10), None, id(12), DiscoveryState::Established),
    );
    assert_eq!(w.apply(&req).unwrap().version, first.version);
    assert_eq!(w.read().discovery(&id(10)).unwrap().unwrap().version, 1);
    assert_eq!(w.read().actions(0, 100).unwrap().len(), 2);
}
#[test]
fn two_writers_detect_stale_user_and_analytical_updates() {
    let (dir, mut a) = fresh();
    established(&mut a);
    let mut b = Writer::open_existing(&dir.path().join("discoveries.db")).unwrap();
    let state = |hidden| Operation::SetDiscoveryUserState {
        discovery_id: id(1),
        expected_version: 0,
        seen_revision: Some(id(2)),
        hidden,
        dismissed: false,
    };
    apply(&mut a, state(true));
    assert_code(
        b.apply(&WriteRequest {
            id: id(100),
            operation: state(false),
        })
        .unwrap_err(),
        RepositoryError::Conflict,
    );
    apply(
        &mut a,
        append(id(1), Some(id(2)), id(3), DiscoveryState::Established),
    );
    assert_code(
        b.apply(&WriteRequest {
            id: id(101),
            operation: append(id(1), Some(id(2)), id(4), DiscoveryState::Established),
        })
        .unwrap_err(),
        RepositoryError::Conflict,
    );
    assert!(b.read().user_state(&id(1)).unwrap().unwrap().hidden);
    assert!(b.read().revision(&id(4)).unwrap().is_none());
}
#[test]
fn failed_latest_pointer_update_rolls_back_revision_and_request_then_can_retry() {
    let (_dir, mut w) = fresh();
    established(&mut w);
    let count = w.read().actions(0, 100).unwrap().len();
    w.reader.conn.execute_batch("CREATE TRIGGER simulate_failure BEFORE UPDATE ON discoveries BEGIN SELECT RAISE(ABORT,'simulated failure');END;").unwrap();
    let req = WriteRequest {
        id: id(100),
        operation: append(id(1), Some(id(2)), id(3), DiscoveryState::Established),
    };
    assert!(w.apply(&req).is_err());
    assert!(w.reader.conn.is_autocommit());
    assert!(w.read().revision(&id(3)).unwrap().is_none());
    assert_eq!(
        w.read()
            .discovery(&id(1))
            .unwrap()
            .unwrap()
            .current_revision,
        Some(id(2))
    );
    assert_eq!(w.read().actions(0, 100).unwrap().len(), count);
    w.reader
        .conn
        .execute_batch("DROP TRIGGER simulate_failure")
        .unwrap();
    assert!(!w.apply(&req).unwrap().replayed);
    assert!(w.apply(&req).unwrap().replayed);
    w.read().verify_integrity().unwrap();
}
#[test]
fn corrections_and_identity_reclassification_preserve_original_evidence() {
    let (_dir, mut w) = fresh();
    established(&mut w);
    let mut e = evidence();
    e.reason = RevisionReason::HistoricalCorrection;
    let command = |e| Operation::AppendRevision {
        discovery_id: id(1),
        expected_current: Some(id(2)),
        revision_id: id(3),
        state: DiscoveryState::Established,
        evidence: Box::new(e),
    };
    assert!(
        w.apply(&WriteRequest {
            id: id(100),
            operation: command(e.clone())
        })
        .is_err()
    );
    e.change_reference = Some("synthetic-correction-event:1".into());
    e.conclusion = "Corrected prior evidence, not new behavior".into();
    apply(&mut w, command(e));
    let mut newer = evidence();
    newer.reason = RevisionReason::IdentityReclassification;
    newer.change_reference = Some("synthetic-identity-map:2".into());
    newer.activity_references = vec![subject("renamed-editor")];
    apply(
        &mut w,
        Operation::AppendRevision {
            discovery_id: id(1),
            expected_current: Some(id(3)),
            revision_id: id(4),
            state: DiscoveryState::Established,
            evidence: Box::new(newer),
        },
    );
    assert_eq!(
        w.read().revision(&id(2)).unwrap().unwrap().evidence.reason,
        RevisionReason::UnknownOrigin
    );
    assert_eq!(
        w.read().revision(&id(3)).unwrap().unwrap().evidence.reason,
        RevisionReason::HistoricalCorrection
    );
    assert_eq!(
        w.read().discovery(&id(1)).unwrap().unwrap().subjects,
        vec![subject("fixture-editor")]
    );
}
#[test]
fn seen_references_enforce_discovery_ownership() {
    let (_dir, mut w) = fresh();
    established(&mut w);
    let mut other = match create_discovery(id(20)) {
        Operation::CreateDiscovery { discovery } => discovery,
        _ => unreachable!(),
    };
    other.semantic_signature = "a different claim".into();
    apply(&mut w, Operation::CreateDiscovery { discovery: other });
    apply(
        &mut w,
        append(id(20), None, id(21), DiscoveryState::Tentative),
    );
    assert!(
        w.apply(&WriteRequest {
            id: id(101),
            operation: Operation::SetDiscoveryUserState {
                discovery_id: id(1),
                expected_version: 0,
                seen_revision: Some(id(21)),
                hidden: true,
                dismissed: false
            }
        })
        .is_err()
    );
    w.read().verify_integrity().unwrap();
}

#[test]
fn source_reconciliation_is_explicit_and_preserves_discovery_state() {
    let (_dir, mut w) = fresh();
    established(&mut w);
    let r = w.read().revision(&id(2)).unwrap().unwrap();
    assert!(check_source(&r, &context()).references_match());
    let mut current = context();
    current.dataset = SourceDataset::Missing;
    assert!(
        check_source(&r, &current)
            .issues
            .contains(&SourceIssue::MissingDataset)
    );
    current.dataset = SourceDataset::IncompatibleSchema;
    assert!(
        check_source(&r, &current)
            .issues
            .contains(&SourceIssue::IncompatibleSourceSchema)
    );
    current.dataset = SourceDataset::Present {
        dataset_id: Some("different-dataset".into()),
        telemetry_revision: None,
        available_bounds: None,
    };
    let issues = check_source(&r, &current).issues;
    assert!(issues.contains(&SourceIssue::IncompatibleDataset));
    assert!(issues.contains(&SourceIssue::UnknownTelemetryRevision));
    assert!(issues.contains(&SourceIssue::UnavailableHistory));
    let mut current = context();
    current.supported_methods.clear();
    current.identities = None;
    let issues = check_source(&r, &current).issues;
    assert!(issues.contains(&SourceIssue::UnsupportedMethod));
    assert!(issues.contains(&SourceIssue::UnknownIdentityInventory));
    current.identities = Some(BTreeMap::new());
    assert!(
        check_source(&r, &current)
            .issues
            .contains(&SourceIssue::MissingActivity)
    );
    current.identities.as_mut().unwrap().insert(
        subject("fixture-editor").activity,
        IdentityResolution::Reclassified {
            current: subject("renamed-editor").activity,
        },
    );
    assert!(
        check_source(&r, &current)
            .issues
            .contains(&SourceIssue::ReclassifiedActivity)
    );
    let mut unknown = r.clone();
    unknown.evidence.source.dataset_id = None;
    assert!(
        check_source(&unknown, &context())
            .issues
            .contains(&SourceIssue::UnknownDatasetIdentity)
    );
    assert_eq!(
        w.read().discovery(&id(1)).unwrap().unwrap().state,
        DiscoveryState::Established
    );
}
#[test]
fn backup_reads_committed_wal_and_restore_keeps_history_edits_and_requests() {
    let (dir, mut w) = fresh();
    established(&mut w);
    apply(
        &mut w,
        append(id(1), Some(id(2)), id(3), DiscoveryState::Established),
    );
    let req = WriteRequest {
        id: id(100),
        operation: Operation::SetDiscoveryUserState {
            discovery_id: id(1),
            expected_version: 0,
            seen_revision: Some(id(2)),
            hidden: true,
            dismissed: false,
        },
    };
    w.apply(&req).unwrap();
    w.reader
        .conn
        .pragma_update(None, "wal_autocheckpoint", 0)
        .unwrap();
    let wal = dir.path().join("discoveries.db-wal");
    assert!(fs::metadata(&wal).unwrap().len() > 0);
    let reader = Reader::open(&dir.path().join("discoveries.db")).unwrap();
    // An uncommitted writer is deliberately active throughout the online backup.
    let tx = w
        .reader
        .conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    tx.execute(
        "UPDATE discovery_user_state SET hidden=0,version=version+1 WHERE discovery_id=?1",
        [id(1).as_str()],
    )
    .unwrap();
    let archive = dir.path().join("backup.sqlite");
    reader.backup_to(&archive).unwrap();
    tx.rollback().unwrap();
    let backed = Reader::open(&archive).unwrap();
    backed.verify_integrity().unwrap();
    assert!(backed.user_state(&id(1)).unwrap().unwrap().hidden);
    assert_eq!(backed.revisions(&id(1), 0, 100).unwrap().len(), 2);
    assert_eq!(
        backed
            .conn
            .pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0))
            .unwrap(),
        "delete"
    );
    let before = fs::read(&archive).unwrap();
    assert!(reader.backup_to(&archive).is_err());
    assert_eq!(fs::read(&archive).unwrap(), before);
    let target = dir.path().join("restored.db");
    let mut restored = restore(&archive, &target, &context()).unwrap();
    assert_eq!(restored.source_checks.len(), 2);
    let user = restored.writer.read().user_state(&id(1)).unwrap().unwrap();
    assert!(user.hidden);
    assert_eq!(user.seen_revision, Some(id(2)));
    assert!(
        restored
            .source_checks
            .iter()
            .all(SourceCheck::references_match)
    );
    assert!(restored.writer.apply(&req).unwrap().replayed);
    restored.writer.read().verify_integrity().unwrap();
    let mut missing = context();
    missing.dataset = SourceDataset::Missing;
    let restored = restore(&archive, &dir.path().join("missing-source.db"), &missing).unwrap();
    assert!(
        restored.source_checks[0]
            .issues
            .contains(&SourceIssue::MissingDataset)
    );
    assert!(
        restored
            .writer
            .read()
            .user_state(&id(1))
            .unwrap()
            .unwrap()
            .hidden
    );
    let mut incompatible = context();
    incompatible.dataset = SourceDataset::Present {
        dataset_id: Some("wrong-id".into()),
        telemetry_revision: None,
        available_bounds: None,
    };
    let restored = restore(&archive, &dir.path().join("wrong-source.db"), &incompatible).unwrap();
    assert!(
        restored.source_checks[0]
            .issues
            .contains(&SourceIssue::IncompatibleDataset)
    );
    assert!(restore(&archive, &target, &context()).is_err());
}
#[test]
fn discovery_entry_points_cannot_initialize_or_migrate_an_activity_store() {
    let dir = tempfile::tempdir().unwrap();
    let activity = dir.path().join("activity.db");
    let s =
        crate::storage::Storage::open(Some(&activity), &crate::config::Config::default()).unwrap();
    let i = s
        .start_interval(
            crate::storage::IntervalKind::Focused,
            "synthetic",
            None,
            None,
            100,
        )
        .unwrap();
    s.close_interval(i, 110).unwrap();
    drop(s);
    let before = fs::read(&activity).unwrap();
    assert!(Reader::open(&activity).is_err());
    assert!(Writer::open_existing(&activity).is_err());
    assert!(Writer::create(&activity).is_err());
    let (other, w) = fresh();
    let archive = other.path().join("archive.db");
    w.read().backup_to(&archive).unwrap();
    assert!(w.read().backup_to(&activity).is_err());
    assert!(restore(&archive, &activity, &context()).is_err());
    assert_eq!(fs::read(&activity).unwrap(), before);
    let c =
        Connection::open_with_flags(&activity, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(
        c.query_row("SELECT COUNT(*) FROM intervals", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
}
#[test]
fn writer_busy_wait_is_bounded_and_request_can_retry_after_lock_release() {
    let (dir, mut a) = fresh();
    let mut b = Writer::open_existing(&dir.path().join("discoveries.db")).unwrap();
    let tx = a
        .reader
        .conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    let req = WriteRequest {
        id: id(100),
        operation: create_discovery(id(10)),
    };
    let start = std::time::Instant::now();
    let error = b.apply(&req).unwrap_err();
    assert!(start.elapsed() < std::time::Duration::from_secs(3));
    assert!(
        matches!(error.downcast_ref::<rusqlite::Error>(),Some(rusqlite::Error::SqliteFailure(code,_)) if code.code==rusqlite::ErrorCode::DatabaseBusy)
    );
    tx.rollback().unwrap();
    assert!(!b.apply(&req).unwrap().replayed);
}
#[test]
fn input_constraints_cursors_and_stable_signature_are_enforced() {
    let (_dir, mut w) = fresh();
    assert!(Id::try_from("not-an-id".to_owned()).is_err());
    assert!(serde_json::from_str::<Id>("\"bad\"").is_err());
    assert!(bounds("2026-02-30", "2026-03-02").validate().is_err());
    assert!(bounds("2026-02-02", "2026-02-01").validate().is_err());
    apply(&mut w, create_discovery(id(1)));
    assert!(
        w.apply(&WriteRequest {
            id: id(102),
            operation: create_discovery(id(2))
        })
        .is_err()
    );
    assert!(w.read().discovery(&id(2)).unwrap().is_none());
    assert!(w.read().discoveries(None, 0).is_err());
    assert!(w.read().discoveries(None, MAX_PAGE_SIZE + 1).is_err());
    assert_eq!(w.read().actions(0, 1).unwrap().len(), 1);
    let huge = WriteRequest {
        id: id(103),
        operation: Operation::CreateDiscovery {
            discovery: NewDiscovery {
                id: id(10),
                analytical_family: "fixture".into(),
                semantic_signature: "x".repeat(MAX_REQUEST_BYTES),
                subjects: vec![subject("fixture")],
            },
        },
    };
    assert!(w.apply(&huge).is_err());
    assert!(w.read().discovery(&id(10)).unwrap().is_none());
    let mut deep = json!(0);
    for _ in 0..140 {
        deep = json!({"nested": deep});
    }
    let mut invalid_evidence = evidence();
    invalid_evidence.supporting.insert("deep".into(), deep);
    let request = WriteRequest {
        id: id(104),
        operation: Operation::AppendRevision {
            discovery_id: id(1),
            expected_current: None,
            revision_id: id(3),
            state: DiscoveryState::Tentative,
            evidence: Box::new(invalid_evidence),
        },
    };
    assert!(w.apply(&request).is_err());
    assert!(w.read().revision(&id(3)).unwrap().is_none());
}

#[test]
fn crash_worker() {
    use std::io::Write;
    let Some(path) = std::env::var_os("NAGORI_TEST_DISCOVERY_CRASH_DB") else {
        return;
    };
    let path = Path::new(&path);
    assert!(path.starts_with(std::env::temp_dir()));
    let mut w = Writer::open_existing(path).unwrap();
    w.reader.conn.pragma_update(None, "cache_size", 1).unwrap();
    let tx = w
        .reader
        .conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    let mut e = evidence();
    e.supporting
        .insert("spill".into(), json!("x".repeat(200_000)));
    tx.execute("INSERT INTO evidence_revisions(id,discovery_id,sequence,state,evidence_json,created_at) VALUES(?1,?2,2,'established',?3,0)",rusqlite::params![id(3).as_str(),id(1).as_str(),serde_json::to_string(&e).unwrap()]).unwrap();
    tx.execute(
        "UPDATE discoveries SET current_revision=?1,version=2,state='established' WHERE id=?2",
        rusqlite::params![id(3).as_str(), id(1).as_str()],
    )
    .unwrap();
    tx.execute(
        "UPDATE discovery_user_state SET hidden=1,version=version+1 WHERE discovery_id=?1",
        [id(1).as_str()],
    )
    .unwrap();
    let op = append(id(1), Some(id(2)), id(3), DiscoveryState::Established);
    let result = Receipt {
        entity_id: id(1),
        version: 2,
        revision_id: Some(id(3)),
        replayed: false,
    };
    tx.execute(
        "INSERT INTO write_requests(id,operation_json,receipt_json,created_at) VALUES(?1,?2,?3,0)",
        rusqlite::params![
            id(100).as_str(),
            serde_json::to_string(&op).unwrap(),
            serde_json::to_string(&result).unwrap()
        ],
    )
    .unwrap();
    println!("READY");
    std::io::stdout().flush().unwrap();
    loop {
        std::thread::park();
    }
}
#[test]
fn killed_writer_recovers_previous_committed_revision_and_allows_retry() {
    use std::{
        io::{BufRead, BufReader},
        process::{Child, Command, Stdio},
        sync::mpsc,
        time::Duration,
    };
    struct Guard(Child);
    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let (dir, mut w) = fresh();
    established(&mut w);
    let mut child = Guard(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "discovery::tests::crash_worker", "--nocapture"])
            .env(
                "NAGORI_TEST_DISCOVERY_CRASH_DB",
                dir.path().join("discoveries.db"),
            )
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stdout = child.0.stdout.take().unwrap();
    let (send, receive) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if line.unwrap().contains("READY") {
                let _ = send.send(());
                return;
            }
        }
    });
    receive.recv_timeout(Duration::from_secs(5)).unwrap();
    // Neither the pending revision nor pointer is visible to an ordinary reader.
    assert_eq!(
        w.read()
            .discovery(&id(1))
            .unwrap()
            .unwrap()
            .current_revision,
        Some(id(2))
    );
    assert!(w.read().revision(&id(3)).unwrap().is_none());
    child.0.kill().unwrap();
    child.0.wait().unwrap();
    thread.join().unwrap();
    drop(w);
    let mut recovered = Writer::open_existing(&dir.path().join("discoveries.db")).unwrap();
    recovered.read().verify_integrity().unwrap();
    assert_eq!(
        recovered
            .read()
            .discovery(&id(1))
            .unwrap()
            .unwrap()
            .current_revision,
        Some(id(2))
    );
    assert!(recovered.read().revision(&id(3)).unwrap().is_none());
    assert!(!recovered.read().user_state(&id(1)).unwrap().unwrap().hidden);
    assert_eq!(recovered.read().actions(0, 100).unwrap().len(), 2);
    let retry = WriteRequest {
        id: id(100),
        operation: append(id(1), Some(id(2)), id(3), DiscoveryState::Established),
    };
    assert!(!recovered.apply(&retry).unwrap().replayed);
    assert!(recovered.apply(&retry).unwrap().replayed);
    assert_eq!(recovered.read().revisions(&id(1), 0, 100).unwrap().len(), 2);
}

#[test]
fn directed_subject_roles_and_activity_namespaces_are_persisted_without_merging() {
    let (_dir, mut w) = fresh();
    let from = Subject {
        activity: ActivityRef {
            kind: ActivityKind::App,
            key: "same-key".into(),
        },
        role: SubjectRole::From,
    };
    let to = Subject {
        activity: ActivityRef {
            kind: ActivityKind::Domain,
            key: "same-key".into(),
        },
        role: SubjectRole::To,
    };
    apply(
        &mut w,
        Operation::CreateDiscovery {
            discovery: NewDiscovery {
                id: id(1),
                analytical_family: "handoff".into(),
                semantic_signature: "from-app:same-key|to-domain:same-key".into(),
                subjects: vec![from.clone(), to.clone()],
            },
        },
    );
    let d = w
        .read()
        .find_discovery("handoff", "from-app:same-key|to-domain:same-key")
        .unwrap()
        .unwrap();
    assert_eq!(d.id, id(1));
    assert_eq!(d.subjects, vec![from, to]);
    assert!(
        w.reader
            .conn
            .execute(
                "UPDATE discovery_subjects SET role='related' WHERE discovery_id=?1",
                [id(1).as_str()]
            )
            .is_err()
    );
    apply(
        &mut w,
        append(id(1), None, id(2), DiscoveryState::Superseded),
    );
    assert_eq!(
        w.read().discovery(&id(1)).unwrap().unwrap().state,
        DiscoveryState::Superseded
    );
}
#[test]
fn reason_assertions_require_citations_and_user_state_conflicts_are_detected() {
    let (dir, mut w) = fresh();
    established(&mut w);
    let mut b = Writer::open_existing(&dir.path().join("discoveries.db")).unwrap();
    apply(
        &mut w,
        Operation::SetDiscoveryUserState {
            discovery_id: id(1),
            expected_version: 0,
            seen_revision: Some(id(2)),
            hidden: true,
            dismissed: false,
        },
    );
    assert_code(
        b.apply(&WriteRequest {
            id: id(100),
            operation: Operation::SetDiscoveryUserState {
                discovery_id: id(1),
                expected_version: 0,
                seen_revision: Some(id(2)),
                hidden: false,
                dismissed: false,
            },
        })
        .unwrap_err(),
        RepositoryError::Conflict,
    );
    let mut previous = id(2);
    for (i, reason) in [
        RevisionReason::NewlyObservedBehavior,
        RevisionReason::MethodChange,
        RevisionReason::HistoricalCorrection,
        RevisionReason::IdentityReclassification,
    ]
    .into_iter()
    .enumerate()
    {
        let mut e = evidence();
        e.reason = reason;
        let operation = |e| Operation::AppendRevision {
            discovery_id: id(1),
            expected_current: Some(previous.clone()),
            revision_id: id(10 + i as u64),
            state: DiscoveryState::Established,
            evidence: Box::new(e),
        };
        assert!(
            w.apply(&WriteRequest {
                id: Id::generate().unwrap(),
                operation: operation(e.clone())
            })
            .is_err()
        );
        e.change_reference = Some(format!("synthetic-citation:{i}"));
        apply(&mut w, operation(e));
        previous = id(10 + i as u64);
    }
    assert_eq!(w.read().revisions(&id(1), 0, 100).unwrap().len(), 5);
    assert!(w.read().user_state(&id(1)).unwrap().unwrap().hidden);
    let mut malformed = serde_json::to_value(create_discovery(id(10))).unwrap();
    malformed["unexpected"] = json!(true);
    assert!(serde_json::from_value::<Operation>(malformed).is_err());
    assert!(w.read().revisions(&id(1), -1, 100).is_err());
    assert!(w.read().actions(-1, 100).is_err());
}
#[test]
fn failed_backup_removes_only_new_archive_and_leaves_source_transactions_usable() {
    let (dir, mut w) = fresh();
    established(&mut w);
    let r = Reader::open(&dir.path().join("discoveries.db")).unwrap();
    // Fault injection into this temporary source schema, not production behavior.
    w.reader
        .conn
        .execute_batch("DROP TRIGGER revisions_no_update")
        .unwrap();
    let dest = dir.path().join("failed-archive.db");
    assert!(r.backup_to(&dest).is_err());
    assert!(!dest.exists());
    assert!(r.conn.is_autocommit());
    assert_eq!(
        w.read()
            .discovery(&id(1))
            .unwrap()
            .unwrap()
            .current_revision,
        Some(id(2))
    );
    let target = dir.path().join("existing-file");
    fs::write(&target, b"do not overwrite").unwrap();
    assert!(r.backup_to(&target).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"do not overwrite");
}

#[test]
fn corrupt_owned_store_is_rejected_before_journal_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("corrupt.db");
    drop(Writer::create(&path).unwrap());
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA foreign_keys=OFF; INSERT INTO discovery_user_state(discovery_id,hidden,dismissed,version) VALUES('00000000000000000000000000000001',0,0,0);").unwrap();
    drop(conn);
    let before = fs::read(&path).unwrap();
    assert!(Writer::open_existing(&path).is_err());
    assert_eq!(before, fs::read(&path).unwrap());
    let conn = Connection::open(&path).unwrap();
    assert_eq!(
        conn.pragma_query_value(None, "journal_mode", |r| r.get::<_, String>(0))
            .unwrap(),
        "delete"
    );
}
