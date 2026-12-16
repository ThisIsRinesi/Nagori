//! Bounded content continuity, never an immutable dataset ID or telemetry revision.
use super::*;
use crate::storage::Storage;
use rusqlite::params;
use sha2::{Digest, Sha256};

#[derive(Debug)]
pub enum ContinuityError {
    EnrollmentRequired,
    AnchorMismatch,
    EvidenceChanged,
    InterpretationChanged,
    NamespaceMismatch,
    RangeRegression,
    InputRowBudget,
    InputByteBudget,
}
impl std::fmt::Display for ContinuityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for ContinuityError {}
pub(super) const GUARD: &str = SOURCE_WITNESS_FAMILY;
pub(super) const MAX_ROWS: usize = 131_072;
pub(super) const MAX_BYTES: usize = 16_777_216;
const LEGACY_ROWS: usize = 8192;
const LEGACY_BYTES: usize = 393_216;
#[derive(Clone)]
pub(super) struct Checked {
    pub existing: Option<Discovery>,
    pub anchor: Value,
    pub current: Value,
}
/// Check input row budgets before shared analytics can allocate interval vectors.
pub(super) fn preflight(storage: &Storage, from: i64, to: i64, domains: bool) -> Result<()> {
    let mut total = 0i64;
    for sql in [
        "SELECT COUNT(*) FROM (SELECT 1 FROM intervals WHERE kind='focused' AND started_at<?2 AND COALESCE(ended_at,?2)>?1 LIMIT 131073)",
        "SELECT COUNT(*) FROM (SELECT 1 FROM browser_domain_intervals WHERE started_at<?2 AND COALESCE(ended_at,?2)>?1 LIMIT 131073)",
        "SELECT COUNT(*) FROM (SELECT 1 FROM media_intervals WHERE started_at<?2 AND COALESCE(ended_at,last_confirmed_at+ttl)>?1 LIMIT 131073)",
        "SELECT COUNT(*) FROM (SELECT 1 FROM daemon_runs WHERE started_at<?2 AND COALESCE(stopped_at,last_heartbeat_at)>?1 LIMIT 131073)",
        "SELECT COUNT(*) FROM (SELECT 1 FROM session_intervals WHERE started_at<?2 AND COALESCE(ended_at,?2)>?1 LIMIT 131073)",
        "SELECT COUNT(*) FROM (SELECT 1 FROM unobserved_intervals WHERE started_at<?2 AND COALESCE(ended_at,?2)>?1 LIMIT 131073)",
    ] {
        if !domains && sql.contains("browser_domain_intervals") {
            continue;
        }
        total += storage
            .conn
            .query_row(sql, params![from, to], |r| r.get::<_, i64>(0))?;
        ensure!(total <= MAX_ROWS as i64, ContinuityError::InputRowBudget);
    }
    Ok(())
}
fn visit_records(
    storage: &Storage,
    from: i64,
    to: i64,
    domains: bool,
    mut visit: impl FnMut(&str, &str) -> Result<()>,
) -> Result<()> {
    preflight(storage, from, to, domains)?;
    let policy: bool=storage.conn.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('intervals') WHERE name='focus_policy_version')",[],|r|r.get(0))?;
    let focus = format!(
        "SELECT json_array(id,kind,app_class,started_at,MIN(COALESCE(ended_at,?2),?2),{}) FROM main.intervals WHERE kind='focused' AND started_at<?2 AND COALESCE(ended_at,?2)>?1 ORDER BY started_at,id LIMIT 131073",
        if policy {
            "focus_policy_version"
        } else {
            "NULL"
        }
    );
    let mut rows = 0;
    for (name, sql) in [
        ("focus", focus.as_str()),
        (
            "domains",
            "SELECT json_array(id,source,app_class,domain,started_at,MIN(COALESCE(ended_at,?2),?2)) FROM browser_domain_intervals WHERE started_at<?2 AND COALESCE(ended_at,?2)>?1 ORDER BY started_at,id LIMIT 131073",
        ),
        (
            "media",
            "SELECT json_array(id,source,app_class,label,started_at,MIN(COALESCE(ended_at,?2),last_confirmed_at+ttl,?2)) FROM media_intervals WHERE started_at<?2 AND COALESCE(ended_at,last_confirmed_at+ttl)>?1 ORDER BY started_at,id LIMIT 131073",
        ),
    ] {
        if name == "domains" && !domains {
            continue;
        }
        let sql = if name == "media" {
            format!(
                "SELECT json_array(id,source,app_class,CASE WHEN source LIKE 'browser:%' AND {} THEN label ELSE NULL END,started_at,MIN(COALESCE(ended_at,?2),last_confirmed_at+ttl,?2)) FROM media_intervals WHERE (source='system' OR ({} AND source LIKE 'browser:%')) AND started_at<?2 AND COALESCE(ended_at,last_confirmed_at+ttl)>?1 ORDER BY started_at,id LIMIT 131073",
                i32::from(domains),
                i32::from(domains)
            )
        } else {
            sql.to_owned()
        };
        let mut stmt = storage.conn.prepare(&sql)?;
        let mut records = stmt.query(params![from, to])?;
        while let Some(row) = records.next()? {
            if rows % 256 == 0 {
                crate::analysis_control::checkpoint()?;
            }
            rows += 1;
            ensure!(rows <= MAX_ROWS, ContinuityError::InputRowBudget);
            let record: String = row.get(0)?;
            ensure!(record.len() <= MAX_BYTES, ContinuityError::InputByteBudget);
            visit(name, &record)?;
        }
    }
    Ok(())
}
/// Legacy exact witnesses remain verifiable; conversion never trusts a new digest
/// without first comparing the old retained content against the same snapshot.
pub(super) fn legacy_content(
    storage: &Storage,
    from: i64,
    to: i64,
    domains: bool,
) -> Result<Value> {
    let mut tables: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for name in ["focus", "domains", "media"] {
        if name != "domains" || domains {
            tables.insert(name.into(), Vec::new());
        }
    }
    let mut rows = 0;
    let mut bytes = 0;
    visit_records(storage, from, to, domains, |name, record| {
        rows += 1;
        bytes += record.len();
        ensure!(
            rows <= LEGACY_ROWS && bytes <= LEGACY_BYTES,
            ContinuityError::InputByteBudget
        );
        tables
            .get_mut(name)
            .unwrap()
            .push(serde_json::from_str(record)?);
        Ok(())
    })?;
    let value = json!({"from_ts":from,"through_exclusive_ts":to,"records":tables,"observation":storage.observation_windows(from,to)?,"pauses":storage.pause_windows(from,to)?});
    ensure!(
        serde_json::to_vec(&value)?.len() <= LEGACY_BYTES,
        ContinuityError::InputByteBudget
    );
    Ok(value)
}
/// Length-framed SHA-256 stream; the witness stores only bounded metadata, never
/// raw source records. A digest proves bounded content continuity, not identity.
pub(super) fn content(storage: &Storage, from: i64, to: i64, domains: bool) -> Result<Value> {
    let mut digest = Sha256::new();
    digest.update(b"nagori-source-witness-v2\0");
    digest.update(from.to_be_bytes());
    digest.update(to.to_be_bytes());
    digest.update([u8::from(domains)]);
    let mut rows = 0usize;
    let mut bytes = 0usize;
    let mut feed = |name: &str, data: &[u8]| -> Result<()> {
        bytes = bytes
            .checked_add(data.len())
            .ok_or(ContinuityError::InputByteBudget)?;
        ensure!(bytes <= MAX_BYTES, ContinuityError::InputByteBudget);
        digest.update((name.len() as u64).to_be_bytes());
        digest.update(name.as_bytes());
        digest.update((data.len() as u64).to_be_bytes());
        digest.update(data);
        Ok(())
    };
    visit_records(storage, from, to, domains, |name, record| {
        rows += 1;
        feed(name, record.as_bytes())
    })?;
    feed(
        "observation",
        &serde_json::to_vec(&storage.observation_windows(from, to)?)?,
    )?;
    feed(
        "pauses",
        &serde_json::to_vec(&storage.pause_windows(from, to)?)?,
    )?;
    Ok(
        json!({"from_ts":from,"through_exclusive_ts":to,"encoding":"sha256-framed-v2","digest":format!("{:x}",digest.finalize()),"record_count":rows,"input_bytes":bytes}),
    )
}
pub(super) fn verified_content(
    storage: &Storage,
    old: &Value,
    domains: bool,
    legacy: bool,
) -> Result<Value> {
    let a = old["from_ts"]
        .as_i64()
        .ok_or_else(|| anyhow::anyhow!("invalid source witness"))?;
    let b = old["through_exclusive_ts"]
        .as_i64()
        .ok_or_else(|| anyhow::anyhow!("invalid source witness"))?;
    if legacy {
        legacy_content(storage, a, b, domains)
    } else {
        content(storage, a, b, domains)
    }
}
pub(super) fn check(
    storage: &Storage,
    reader: &Reader,
    report: &explore::DailyReport,
    source: &str,
    enroll: bool,
) -> Result<Checked> {
    let domains =
        report.days[0].capabilities.browser_domains.state != explore::Availability::Disabled;
    let existing = reader.find_discovery(GUARD, source)?;
    let records = reader.discoveries(None, 100)?;
    ensure!(
        !records.iter().any(
            |d| (d.analytical_family == GUARD && d.semantic_signature != source)
                || ((d.analytical_family == crate::living::FAMILY
                    || FAMILIES.contains(&d.analytical_family.as_str()))
                    && !d.semantic_signature.starts_with(&format!("{source}|")))
        ),
        ContinuityError::NamespaceMismatch
    );
    let current = content(
        storage,
        report.actual_range.start_ts,
        report.actual_range.end_exclusive_ts,
        domains,
    )?;
    let anchor = if let Some(d) = &existing {
        let r = reader
            .revision(
                d.current_revision
                    .as_ref()
                    .ok_or(RepositoryError::NotFound)?,
            )?
            .ok_or(RepositoryError::NotFound)?;
        ensure!(
            matches!(r.evidence.method.version, 1 | 2)
                && r.evidence.method.parameters_version == 1
                && r.evidence.method.name == GUARD,
            "unsupported source witness method"
        );
        ensure!(
            r.evidence.parameters["identity_method_version"]
                == report.provenance.identity_method_version
                && r.evidence.parameters["identity_method"] == report.provenance.identity_method
                && r.evidence.parameters["timezone"] == json!(report.timezone)
                && r.evidence.parameters["domain_policy"] == json!(domains),
            ContinuityError::InterpretationChanged
        );
        let old = &r.evidence.supporting["anchor"];
        let a = old["from_ts"]
            .as_i64()
            .ok_or_else(|| anyhow::anyhow!("invalid source witness"))?;
        let b = old["through_exclusive_ts"]
            .as_i64()
            .ok_or_else(|| anyhow::anyhow!("invalid source witness"))?;
        ensure!(b > a && b - a <= 90000, "invalid source witness bounds");
        ensure!(
            verified_content(storage, old, domains, r.evidence.method.version == 1)? == *old,
            ContinuityError::AnchorMismatch
        );
        let previous = &r.evidence.supporting["current"];
        let a = previous["from_ts"]
            .as_i64()
            .ok_or_else(|| anyhow::anyhow!("invalid source witness"))?;
        let b = previous["through_exclusive_ts"]
            .as_i64()
            .ok_or_else(|| anyhow::anyhow!("invalid source witness"))?;
        ensure!(
            b > a && b - a <= 29 * 86400,
            "invalid source witness bounds"
        );
        ensure!(
            report.actual_range.end_exclusive_ts >= b,
            ContinuityError::RangeRegression
        );
        ensure!(
            verified_content(storage, previous, domains, r.evidence.method.version == 1)?
                == *previous,
            ContinuityError::EvidenceChanged
        );
        content(
            storage,
            old["from_ts"].as_i64().unwrap(),
            old["through_exclusive_ts"].as_i64().unwrap(),
            domains,
        )?
    } else {
        ensure!(enroll, ContinuityError::EnrollmentRequired);
        let day = report
            .days
            .iter()
            .find(|d| d.completed && d.observed_seconds > 0 && d.recorded_foreground_seconds > 0)
            .ok_or_else(|| anyhow::anyhow!("no observed source anchor"))?;
        content(
            storage,
            day.calendar_bounds.start_ts,
            day.calendar_bounds.end_exclusive_ts,
            domains,
        )?
    };
    Ok(Checked {
        existing,
        anchor,
        current,
    })
}
pub(super) fn persist(
    writer: &mut Writer,
    report: &explore::DailyReport,
    source: &str,
    checked: Checked,
) -> Result<Id> {
    if let Some(d) = &checked.existing {
        let revision = writer
            .read()
            .revision(d.current_revision.as_ref().unwrap())?
            .unwrap();
        if revision.evidence.supporting["current"] == checked.current {
            return Ok(revision.id);
        }
    }
    let d = if let Some(d) = checked.existing {
        d
    } else {
        let id = Id::generate()?;
        write(
            writer,
            Operation::CreateDiscovery {
                discovery: NewDiscovery {
                    id: id.clone(),
                    analytical_family: GUARD.into(),
                    semantic_signature: source.into(),
                    subjects: vec![subject(
                        ActivityKind::Activity,
                        source,
                        SubjectRole::Subject,
                    )],
                },
            },
        )?;
        writer.read().discovery(&id)?.unwrap()
    };
    let id = Id::generate()?;
    let evidence = Evidence {
        original_bounds: bounds(report),
        method: Method {
            name: GUARD.into(),
            version: 2,
            parameters_version: 1,
        },
        parameters: object(
            json!({"identity_method":report.provenance.identity_method,"identity_method_version":report.provenance.identity_method_version,"timezone":report.timezone,"domain_policy":report.days[0].capabilities.browser_domains.state!=explore::Availability::Disabled}),
        ),
        supporting: object(json!({"anchor":checked.anchor,"current":checked.current})),
        denominators: object(
            json!({"max_rows_per_window":MAX_ROWS,"max_bytes_per_window":MAX_BYTES}),
        ),
        source: provenance(report, None),
        activity_references: d.subjects.clone(),
        conclusion:
            "Bounded SHA-256 content continuity validated; not a global identity or revision token."
                .into(),
        reason: RevisionReason::UnknownOrigin,
        change_reference: None,
    };
    write(
        writer,
        Operation::AppendRevision {
            discovery_id: d.id,
            expected_current: d.current_revision,
            revision_id: id.clone(),
            state: DiscoveryState::Established,
            evidence: Box::new(evidence),
        },
    )?;
    Ok(id)
}
