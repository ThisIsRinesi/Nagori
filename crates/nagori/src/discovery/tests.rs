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
fn user_chapter(n: u64, range: DateBounds) -> Operation {
    Operation::CreateUserChapter {
        id: id(n),
        title: format!("User chapter {n}"),
        description: None,
        bounds: range,
    }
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
        1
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
    let invalid = format!("{}\nTHIS IS NOT SQL;", schema::V1);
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
    schema::migrate_initial(&mut c, schema::V1).unwrap();
    schema::validate(&c).unwrap();
}
#[test]
fn independent_overlapping_manual_chapters_preserve_authorship_and_archive() {
    let (_dir, mut w) = fresh();
    apply(&mut w, user_chapter(10, original()));
    apply(&mut w, user_chapter(11, bounds("2026-01-07", "2026-01-25")));
    assert_eq!(w.read().chapters(None, 100).unwrap().len(), 2);
    assert!(w.read().discoveries(None, 100).unwrap().is_empty());
    apply(
        &mut w,
        Operation::EditChapter {
            id: id(10),
            expected_version: 1,
            edit: ChapterEdit::Rename {
                title: "My named season".into(),
            },
        },
    );
    apply(
        &mut w,
        Operation::EditChapter {
            id: id(10),
            expected_version: 2,
            edit: ChapterEdit::Describe {
                description: Some("Authored, not an analytical conclusion".into()),
            },
        },
    );
    apply(
        &mut w,
        Operation::EditChapter {
            id: id(10),
            expected_version: 3,
            edit: ChapterEdit::SetStatus {
                archived: true,
                dismissed: true,
            },
        },
    );
    let c = w.read().chapter(&id(10)).unwrap().unwrap();
    assert!(c.archived && c.dismissed);
    assert_eq!(c.effective_title(), Some("My named season"));
    assert_eq!(c.effective_bounds(), Some(&original()));
    apply(
        &mut w,
        Operation::EditChapter {
            id: id(10),
            expected_version: 4,
            edit: ChapterEdit::SetStatus {
                archived: false,
                dismissed: false,
            },
        },
    );
    assert!(!w.read().chapter(&id(10)).unwrap().unwrap().archived);
    assert!(
        w.apply(&WriteRequest {
            id: id(100),
            operation: Operation::EditChapter {
                id: id(10),
                expected_version: 5,
                edit: ChapterEdit::ClearBounds
            }
        })
        .is_err()
    );
    assert!(w.read().actions(0, 100).unwrap().iter().any(|a| matches!(
        a.operation,
        Operation::EditChapter {
            edit: ChapterEdit::Rename { .. },
            ..
        }
    )));
    assert!(
        w.reader
            .conn
            .execute(
                "INSERT OR REPLACE INTO chapters SELECT * FROM chapters WHERE id=?1",
                [id(10).as_str()]
            )
            .is_err()
    );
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
fn user_dates_and_names_survive_new_automatic_suggestions_and_lost_support() {
    let (_dir, mut w) = fresh();
    established(&mut w);
    apply(
        &mut w,
        Operation::CreateSuggestedChapter {
            id: id(10),
            generated_title: "Generated title".into(),
            bounds: original(),
            discovery_id: id(1),
            revision_id: id(2),
        },
    );
    let edited = bounds("2026-01-03", "2026-01-19");
    apply(
        &mut w,
        Operation::EditChapter {
            id: id(10),
            expected_version: 1,
            edit: ChapterEdit::SetBounds {
                bounds: edited.clone(),
            },
        },
    );
    apply(
        &mut w,
        Operation::EditChapter {
            id: id(10),
            expected_version: 2,
            edit: ChapterEdit::Rename {
                title: "My chosen title".into(),
            },
        },
    );
    apply(
        &mut w,
        append(id(1), Some(id(2)), id(3), DiscoveryState::Established),
    );
    let suggestion = |v| Operation::UpdateSuggestion {
        id: id(10),
        expected_version: v,
        generated_title: "Revised generated title".into(),
        bounds: bounds("2026-01-07", "2026-01-21"),
        revision_id: id(3),
    };
    assert_code(
        w.apply(&WriteRequest {
            id: id(100),
            operation: suggestion(1),
        })
        .unwrap_err(),
        RepositoryError::Conflict,
    );
    apply(&mut w, suggestion(3));
    let c = w.read().chapter(&id(10)).unwrap().unwrap();
    assert_eq!(c.effective_bounds(), Some(&edited));
    assert_eq!(c.effective_title(), Some("My chosen title"));
    assert_eq!(c.original_suggested_bounds, Some(original()));
    assert_eq!(c.latest_revision, Some(id(3)));
    apply(
        &mut w,
        append(id(1), Some(id(3)), id(4), DiscoveryState::Unsupported),
    );
    assert_eq!(
        w.read()
            .chapter(&id(10))
            .unwrap()
            .unwrap()
            .effective_bounds(),
        Some(&edited)
    );
    assert!(
        w.apply(&WriteRequest {
            id: id(101),
            operation: Operation::CreateSuggestedChapter {
                id: id(11),
                generated_title: "Not stable".into(),
                bounds: original(),
                discovery_id: id(1),
                revision_id: id(4)
            }
        })
        .is_err()
    );
}
#[test]
fn exact_retries_replay_original_receipt_and_reused_ids_cannot_change_payload() {
    let (_dir, mut w) = fresh();
    let req = WriteRequest {
        id: id(100),
        operation: user_chapter(10, original()),
    };
    let first = w.apply(&req).unwrap();
    let replay = w.apply(&req).unwrap();
    assert!(!first.replayed && replay.replayed);
    assert_eq!(first.entity_id, replay.entity_id);
    assert_eq!(w.read().chapters(None, 100).unwrap().len(), 1);
    let changed = WriteRequest {
        id: req.id.clone(),
        operation: user_chapter(11, original()),
    };
    assert_code(
        w.apply(&changed).unwrap_err(),
        RepositoryError::IdempotencyConflict,
    );
    apply(
        &mut w,
        Operation::EditChapter {
            id: id(10),
            expected_version: 1,
            edit: ChapterEdit::Rename {
                title: "Later edit".into(),
            },
        },
    );
    assert_eq!(w.apply(&req).unwrap().version, 1);
    assert_eq!(w.read().chapter(&id(10)).unwrap().unwrap().version, 2);
    assert_eq!(w.read().actions(0, 100).unwrap().len(), 2);
}
#[test]
fn two_writers_detect_stale_user_and_analytical_updates() {
    let (dir, mut a) = fresh();
    apply(&mut a, user_chapter(10, original()));
    let mut b = Writer::open_existing(&dir.path().join("discoveries.db")).unwrap();
    apply(
        &mut a,
        Operation::EditChapter {
            id: id(10),
            expected_version: 1,
            edit: ChapterEdit::Rename {
                title: "Writer A".into(),
            },
        },
    );
    assert_code(
        b.apply(&WriteRequest {
            id: id(100),
            operation: Operation::EditChapter {
                id: id(10),
                expected_version: 1,
                edit: ChapterEdit::Rename {
                    title: "Writer B".into(),
                },
            },
        })
        .unwrap_err(),
        RepositoryError::Conflict,
    );
    established(&mut a);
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
    assert_eq!(
        b.read()
            .chapter(&id(10))
            .unwrap()
            .unwrap()
            .effective_title(),
        Some("Writer A")
    );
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
fn associations_and_seen_references_enforce_discovery_ownership() {
    let (_dir, mut w) = fresh();
    established(&mut w);
    apply(&mut w, user_chapter(10, original()));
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
            id: id(100),
            operation: Operation::Associate {
                chapter_id: id(10),
                expected_version: 1,
                discovery_id: id(1),
                revision_id: Some(id(21)),
                role: AssociationRole::Nested
            }
        })
        .is_err()
    );
    assert_eq!(w.read().chapter(&id(10)).unwrap().unwrap().version, 1);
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
    apply(
        &mut w,
        Operation::Associate {
            chapter_id: id(10),
            expected_version: 1,
            discovery_id: id(1),
            revision_id: Some(id(2)),
            role: AssociationRole::Nested,
        },
    );
    assert_eq!(
        w.read().associations(&id(10), None, 100).unwrap()[0].discovery_id,
        id(1)
    );
    apply(
        &mut w,
        Operation::Associate {
            chapter_id: id(10),
            expected_version: 2,
            discovery_id: id(1),
            revision_id: None,
            role: AssociationRole::Supporting,
        },
    );
    let first = w.read().associations(&id(10), None, 1).unwrap();
    let cursor = AssociationCursor::from(&first[0]);
    let next = w.read().associations(&id(10), Some(&cursor), 1).unwrap();
    assert_eq!(first[0].role, AssociationRole::Nested);
    assert_eq!(next[0].role, AssociationRole::Supporting);
    assert!(
        w.read()
            .associations(&id(10), Some(&AssociationCursor::from(&next[0])), 1)
            .unwrap()
            .is_empty()
    );
    w.read().verify_integrity().unwrap();
}

#[test]
fn source_reconciliation_is_explicit_and_never_rewrites_chapters() {
    let (_dir, mut w) = fresh();
    established(&mut w);
    apply(&mut w, user_chapter(10, bounds("2025-01-01", "2026-12-31")));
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
        w.read()
            .chapter(&id(10))
            .unwrap()
            .unwrap()
            .effective_bounds(),
        Some(&bounds("2025-01-01", "2026-12-31"))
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
    apply(&mut w, user_chapter(10, original()));
    let req = WriteRequest {
        id: id(100),
        operation: Operation::EditChapter {
            id: id(10),
            expected_version: 1,
            edit: ChapterEdit::Rename {
                title: "Restored title".into(),
            },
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
    tx.execute("INSERT INTO chapters(id,origin,user_title,user_bounds,version,created_at) VALUES(?1,'user','Uncommitted',?2,1,0)",rusqlite::params![id(99).as_str(),serde_json::to_string(&original()).unwrap()]).unwrap();
    let archive = dir.path().join("backup.sqlite");
    reader.backup_to(&archive).unwrap();
    tx.rollback().unwrap();
    let backed = Reader::open(&archive).unwrap();
    backed.verify_integrity().unwrap();
    assert!(backed.chapter(&id(99)).unwrap().is_none());
    assert_eq!(
        backed.chapter(&id(10)).unwrap().unwrap().effective_title(),
        Some("Restored title")
    );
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
    assert!(restored.writer.read().chapter(&id(10)).unwrap().is_some());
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
        operation: user_chapter(10, original()),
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
    assert!(
        w.apply(&WriteRequest {
            id: id(100),
            operation: user_chapter(10, bounds("2026-02-30", "2026-03-02"))
        })
        .is_err()
    );
    assert!(
        w.apply(&WriteRequest {
            id: id(101),
            operation: user_chapter(10, bounds("2026-02-02", "2026-02-01"))
        })
        .is_err()
    );
    apply(&mut w, create_discovery(id(1)));
    assert!(
        w.apply(&WriteRequest {
            id: id(102),
            operation: create_discovery(id(2))
        })
        .is_err()
    );
    assert!(w.read().discovery(&id(2)).unwrap().is_none());
    assert!(w.read().chapters(None, 0).is_err());
    assert!(w.read().discoveries(None, MAX_PAGE_SIZE + 1).is_err());
    assert_eq!(w.read().actions(0, 1).unwrap().len(), 1);
    let huge = WriteRequest {
        id: id(103),
        operation: Operation::CreateUserChapter {
            id: id(10),
            title: "x".repeat(MAX_REQUEST_BYTES),
            description: None,
            bounds: original(),
        },
    };
    assert!(w.apply(&huge).is_err());
    assert!(w.read().chapter(&id(10)).unwrap().is_none());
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
        "UPDATE chapters SET user_title='Uncommitted rename',version=2 WHERE id=?1",
        [id(10).as_str()],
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
    apply(&mut w, user_chapter(10, original()));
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
    assert_eq!(
        recovered
            .read()
            .chapter(&id(10))
            .unwrap()
            .unwrap()
            .effective_title(),
        Some("User chapter 10")
    );
    assert_eq!(recovered.read().actions(0, 100).unwrap().len(), 3);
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
    assert!(
        serde_json::from_value::<ChapterEdit>(
            json!({"kind":"rename","title":"x","unexpected":true})
        )
        .is_err()
    );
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
