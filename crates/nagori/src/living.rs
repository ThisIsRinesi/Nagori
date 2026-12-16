//! Explicit, bounded living-discovery evaluation. Telemetry is read only; only the
//! separately selected repository is writable. No scheduling or AI narration.
use crate::{discovery::*, explore};
use anyhow::{Result, ensure};
use chrono::{Datelike, Duration, NaiveDate};
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

pub const FAMILY: &str = "foreground-share-rise";
pub const METHOD: u32 = 2;

/// A caller-asserted namespace, NOT an authoritative telemetry UUID.
pub fn validate_source(source: &str) -> Result<()> {
    ensure!(
        !source.is_empty()
            && source.len() <= 128
            && source
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_:.".contains(&c)),
        "invalid source label"
    );
    Ok(())
}
pub fn window(through: &str) -> Result<(NaiveDate, NaiveDate)> {
    let date = NaiveDate::parse_from_str(through, "%Y-%m-%d")?;
    ensure!(
        date.to_string() == through && date < crate::clock::local_now().date_naive(),
        "use a completed ISO date"
    );
    // Last completed Sunday at or before the requested cutoff.
    let end = date - Duration::days(i64::from(date.weekday().num_days_from_sunday()));
    Ok((end - Duration::days(27), end))
}
#[derive(Debug, Clone)]
pub(crate) struct Sample {
    date: String,
    total: i64,
    domain_eligible: bool,
    amounts: BTreeMap<(ActivityKind, String), (String, i64)>,
}
pub(crate) fn samples(report: &explore::DailyReport) -> Result<Vec<Option<Sample>>> {
    ensure!(
        report.schema_version == 1
            && report.analytical_method_version == 1
            && report.days.len() == 28
            && !report.limits.truncated,
        "unsupported daily evidence"
    );
    // Comparing eras with changing browser attribution or collection policies is
    // unsafe. Unknown provenance remains a limitation, never upgraded to known.
    let policies: std::collections::BTreeSet<_> = report
        .provenance
        .focus_policy
        .versions
        .iter()
        .map(|p| p.version.clone())
        .collect();
    // Mixed known policy eras are unavailable comparisons, not zero activity.
    let policy_compatible = policies.len() <= 1;
    Ok(report
        .days
        .iter()
        .map(|d| {
            if !policy_compatible
                || !d.completed
                || d.coverage_percent.unwrap_or(0.0) < 50.0
                || d.excluded_foreground_seconds != 0
            {
                return None;
            }
            let total = d.foreground.seconds?;
            if total < 1800 {
                return None;
            }
            let browser_focus: i64 = d
                .canonical_composition
                .as_ref()?
                .iter()
                .filter(|a| {
                    a.activity.kind == explore::ActivityKind::App
                        && crate::browser::is_browser_class(&a.activity.key)
                })
                .map(|a| a.focused_seconds)
                .sum();
            let unattributed: i64 = d
                .exclusive_composition
                .as_ref()?
                .iter()
                .filter(|a| {
                    a.activity.kind == explore::ActivityKind::App
                        && crate::browser::is_browser_class(&a.activity.key)
                })
                .map(|a| a.focused_seconds)
                .sum();
            let domain_eligible = matches!(
                d.capabilities.browser_domains.state,
                explore::Availability::Available | explore::Availability::ObservedZero
            ) && d.capabilities.browser_domains.schema_support
                == explore::Availability::Available
                && browser_focus > 0
                && unattributed as f64 <= browser_focus as f64 * 0.1;
            let amounts = d
                .exclusive_composition
                .as_ref()?
                .iter()
                .map(|a| {
                    (
                        (
                            match a.activity.kind {
                                explore::ActivityKind::App => ActivityKind::App,
                                explore::ActivityKind::Domain => ActivityKind::Domain,
                            },
                            a.activity.key.clone(),
                        ),
                        (a.name.clone(), a.focused_seconds),
                    )
                })
                .collect();
            Some(Sample {
                date: d.date.clone(),
                total,
                domain_eligible,
                amounts,
            })
        })
        .collect())
}
#[derive(Debug, Serialize)]
pub struct Evaluation {
    pub evaluated_from: String,
    pub evaluated_through: String,
    pub eligible_baseline_days: usize,
    pub eligible_recent_days: usize,
    pub created: usize,
    pub revised: usize,
    pub unchanged: usize,
    pub abstention: Option<&'static str>,
}
fn totals(
    samples: &[Option<Sample>],
    subject: &(ActivityKind, String),
) -> (usize, i64, i64, usize, Vec<String>) {
    let valid: Vec<_> = samples
        .iter()
        .flatten()
        .filter(|d| subject.0 != ActivityKind::Domain || d.domain_eligible)
        .collect();
    (
        valid.len(),
        valid.iter().map(|d| d.total).sum(),
        valid
            .iter()
            .map(|d| d.amounts.get(subject).map_or(0, |v| v.1))
            .sum(),
        valid
            .iter()
            .filter(|d| d.amounts.get(subject).is_some_and(|v| v.1 >= 300))
            .count(),
        valid.iter().map(|d| d.date.clone()).collect(),
    )
}
fn apply(writer: &mut Writer, operation: Operation) -> Result<()> {
    crate::analysis_control::checkpoint()?;
    writer.apply(&WriteRequest {
        id: Id::generate()?,
        operation,
    })?;
    Ok(())
}
/// Reuse one snapshot-consistent exploration read; release telemetry before writing.
pub fn evaluate(
    store: &Path,
    database: &Path,
    config: &Path,
    through: &str,
    source: &str,
) -> Result<Evaluation> {
    Ok(crate::curious::evaluate(store, database, config, through, source, false)?.phase1)
}

pub fn evaluate_report(
    writer: &mut Writer,
    report: &explore::DailyReport,
    source: &str,
) -> Result<Evaluation> {
    validate_source(source)?;
    let days = samples(report)?;
    evaluate_samples(writer, report, &days, source, None, None)
}
pub(crate) fn evaluate_guarded(
    writer: &mut Writer,
    report: &explore::DailyReport,
    source: &str,
    guard: &Id,
    checks: &crate::curious::history::Checks,
) -> Result<Evaluation> {
    let days = samples(report)?;
    evaluate_samples(writer, report, &days, source, Some(guard), Some(checks))
}
fn evaluate_samples(
    writer: &mut Writer,
    report: &explore::DailyReport,
    days: &[Option<Sample>],
    source: &str,
    guard: Option<&Id>,
    checks: Option<&crate::curious::history::Checks>,
) -> Result<Evaluation> {
    let mut result = Evaluation {
        evaluated_from: report.requested_range.from.clone(),
        evaluated_through: report.requested_range.through.clone(),
        eligible_baseline_days: days[..14].iter().flatten().count(),
        eligible_recent_days: days[14..].iter().flatten().count(),
        created: 0,
        revised: 0,
        unchanged: 0,
        abstention: None,
    };
    let existing = writer.read().discoveries(None, 100)?;
    let empty_checks = crate::curious::history::Checks::default();
    for d in &existing {
        if d.analytical_family == FAMILY && d.semantic_signature.starts_with(&format!("{source}|"))
        {
            if crate::curious::history::update(
                writer,
                d,
                report,
                guard,
                checks.unwrap_or(&empty_checks),
                true,
            )? {
                result.revised += 1;
            } else {
                result.unchanged += 1;
            }
        }
    }
    if result.eligible_baseline_days < 6 || result.eligible_recent_days < 6 {
        result.abstention = Some("insufficient_observed_days");
        return Ok(result);
    }
    let existing = writer.read().discoveries(None, 100)?;
    ensure!(existing.len() < 100, "repository evaluation budget reached");
    let mut subjects: BTreeMap<_, _> = days
        .iter()
        .flatten()
        .flat_map(|d| {
            d.amounts
                .iter()
                .map(|(key, (name, _))| (key.clone(), name.clone()))
        })
        .collect();
    for d in &existing {
        if d.analytical_family == FAMILY && d.semantic_signature.starts_with(&format!("{source}|"))
        {
            let s = &d.subjects[0].activity;
            subjects
                .entry((s.kind, s.key.clone()))
                .or_insert(s.key.clone());
        }
    }
    let mut candidates = Vec::new();
    for (subject, name) in subjects {
        let (bc, bt, b, _, bd) = totals(&days[..14], &subject);
        let (rc, rt, r, visits, rd) = totals(&days[14..], &subject);
        if bc < 6 || rc < 6 {
            continue;
        }
        let before = b as f64 / bt as f64;
        let after = r as f64 / rt as f64;
        let delta = after - before;
        let qualifies = delta >= 0.10 && after >= before * 1.5 && r >= 7200 && visits >= 6;
        let signature = format!("{source}|{}", serde_json::to_string(&subject)?);
        if subject.0 == ActivityKind::App && crate::browser::is_browser_class(&subject.1) {
            continue;
        }
        let old = writer.read().find_discovery(FAMILY, &signature)?;
        if !qualifies && old.is_none() {
            continue;
        }
        let state = if !qualifies {
            DiscoveryState::Unsupported
        } else if bc >= 10 && rc >= 10 && delta >= 0.15 && after >= before * 1.8 {
            DiscoveryState::Established
        } else {
            DiscoveryState::Tentative
        };
        candidates.push((
            old, subject, name, signature, state, before, after, delta, b, r, bt, rt, bc, rc, bd,
            rd,
        ));
    }
    // Existing claims are always reconsidered. At most one new subject per run;
    // rank deterministic magnitude of share change, tie by typed identity.
    candidates.sort_by(|a, b| {
        b.0.is_some()
            .cmp(&a.0.is_some())
            .then_with(|| b.7.total_cmp(&a.7))
            .then_with(|| a.1.cmp(&b.1))
    });
    let winner = candidates
        .iter()
        .filter(|c| c.4 != DiscoveryState::Unsupported)
        .max_by(|a, b| a.7.total_cmp(&b.7).then_with(|| b.1.cmp(&a.1)))
        .map(|c| c.3.clone());
    for (
        old,
        subject,
        name,
        signature,
        state,
        before,
        after,
        delta,
        b,
        r,
        bt,
        rt,
        bc,
        rc,
        bd,
        rd,
    ) in candidates
    {
        if old.is_some() {
            continue;
        }
        if old.is_none() && (result.created >= 1 || winner.as_ref() != Some(&signature)) {
            continue;
        }
        let current = old
            .as_ref()
            .and_then(|d| d.current_revision.as_ref())
            .map(|id| writer.read().revision(id))
            .transpose()?
            .flatten();
        if let Some(previous) = &current {
            ensure!(
                previous.evidence.method.name == FAMILY
                    && previous.evidence.method.version <= METHOD
                    && previous.evidence.method.parameters_version == 1,
                "unsupported saved analytical method"
            );
            let prior = previous
                .evidence
                .supporting
                .get("delta_share")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            if previous.state == state
                && previous.evidence.method.version == METHOD
                && (guard.is_none()
                    || previous
                        .evidence
                        .source
                        .coverage
                        .get("source_witness_revision")
                        .and_then(Value::as_str)
                        .is_some())
                && (prior - delta).abs() < 0.05
            {
                result.unchanged += 1;
                continue;
            }
        }
        let subjects = vec![Subject {
            activity: ActivityRef {
                kind: subject.0,
                key: subject.1.clone(),
            },
            role: SubjectRole::Subject,
        }];
        let discovery = if let Some(d) = old {
            d
        } else {
            let id = Id::generate()?;
            apply(
                writer,
                Operation::CreateDiscovery {
                    discovery: NewDiscovery {
                        id: id.clone(),
                        analytical_family: FAMILY.into(),
                        semantic_signature: signature,
                        subjects: subjects.clone(),
                    },
                },
            )?;
            result.created += 1;
            writer.read().discovery(&id)?.unwrap()
        };
        let conclusion = if state == DiscoveryState::Unsupported {
            format!(
                "The earlier increase in {name}'s recorded activity share is no longer supported by the latest comparison."
            )
        } else {
            format!(
                "{name} accounts for {:.0}% of recorded foreground time in the recent fortnight, compared with {:.0}% in the earlier fortnight.",
                after * 100.0,
                before * 100.0
            )
        };
        let baseline_enrollment = current.as_ref().is_some_and(|r| {
            guard.is_some()
                && r.evidence
                    .source
                    .coverage
                    .get("source_witness_revision")
                    .and_then(Value::as_str)
                    .is_none()
        });
        let attention = if current.is_none() {
            "new"
        } else if baseline_enrollment {
            "routine_update"
        } else {
            "material_revision"
        };
        let attention_revision = if baseline_enrollment {
            current.as_ref().map(|r| {
                r.evidence
                    .parameters
                    .get("attention_revision")
                    .cloned()
                    .filter(|v| !v.is_null())
                    .unwrap_or(json!(r.id))
            })
        } else {
            None
        };
        let mut evidence=Evidence {
            original_bounds:DateBounds {from:report.requested_range.from.clone(),through:report.requested_range.through.clone(),timezone:report.timezone.clone()},
            method:Method {name:FAMILY.into(),version:METHOD,parameters_version:1},
            parameters:json!({"attention":attention,"attention_revision":attention_revision,"source_label":source,"source_label_authority":if guard.is_some(){"bounded_content_witness"}else{"caller_asserted_only"},"minimum_domain_browser_attribution_fraction":0.9,"minimum_daily_coverage_percent":50,"minimum_focus_seconds":1800,"window_days":14,"meaningful_revision_delta_share":0.05,"tentative_delta_share":0.10,"established_delta_share":0.15,"tentative_ratio":1.5,"established_ratio":1.8,"minimum_eligible_days_per_window":6,"established_eligible_days_per_window":10,"minimum_recent_activity_seconds":7200,"minimum_recent_days_with_300_seconds":6}).as_object().unwrap().clone(),
            supporting:json!({"name":name,"baseline_share":before,"recent_share":after,"delta_share":delta,"baseline_activity_seconds":b,"recent_activity_seconds":r,"comparison":{"baseline_dates":bd,"current_dates":rd}}).as_object().unwrap().clone(),
            denominators:json!({"baseline_focus_seconds":bt,"recent_focus_seconds":rt,"baseline_eligible_days":bc,"recent_eligible_days":rc}).as_object().unwrap().clone(),
            source:SourceProvenance {dataset_id:None,telemetry_revision:None,cutoff_ts:report.analysis_cutoff_ts,coverage:json!({"source_witness_revision":guard,"daily_observed_seconds":report.days.iter().map(|d| (&d.date,d.observed_seconds)).collect::<BTreeMap<_,_>>(),"selection":"completed days, >=50% observed and >=30 minutes focus; missing days excluded"}).as_object().unwrap().clone(),capabilities:json!({"focus_policy":report.provenance.focus_policy,"browser_domains":report.days[0].capabilities.browser_domains}).as_object().unwrap().clone(),limitations:vec![if guard.is_some(){"Bounded source content verified; no immutable dataset identity or global telemetry revision is claimed.".into()}else{"No authoritative dataset identity exists; source label alone is caller asserted.".into()},"Unknown historical tracking policy remains unknown; no missing visits reconstructed. Selection bias remains possible on incomplete days.".into(),"Composition describes recorded foreground, not elapsed time or concurrent playback; this is an experimental rule, not a causal claim.".into()]},
            activity_references:subjects,conclusion,reason:RevisionReason::UnknownOrigin,change_reference:None,
        };
        evidence.supporting.insert(
            "historical_validity".into(),
            json!(if guard.is_some() {
                "valid"
            } else {
                "unverified"
            }),
        );
        evidence.supporting.insert(
            "trajectory".into(),
            crate::curious::history::trajectory(
                report,
                FAMILY,
                &evidence.activity_references,
                true,
            ),
        );
        apply(
            writer,
            Operation::AppendRevision {
                discovery_id: discovery.id,
                expected_current: discovery.current_revision,
                revision_id: Id::generate()?,
                state,
                evidence: Box::new(evidence),
            },
        )?;
        if current.is_some() {
            result.revised += 1;
        }
    }
    Ok(result)
}

/// One repository snapshot. No activity access, reconciliation or implicit writes.
pub fn findings(reader: &Reader, range: &DateBounds) -> Result<Value> {
    findings_including(reader, range, false)
}
pub fn browse(reader: &Reader, offset: usize, limit: usize) -> Result<Value> {
    ensure!(
        offset <= 100 && (1..=20).contains(&limit),
        "invalid library bounds"
    );
    let mut data = findings_including(
        reader,
        &DateBounds {
            from: "0001-01-01".into(),
            through: "9999-12-31".into(),
            timezone: None,
        },
        true,
    )?;
    let mut items = std::mem::take(data["findings"].as_array_mut().unwrap());
    items.sort_by(|a, b| {
        b["supporting"]["period_end_date"]
            .as_str()
            .cmp(&a["supporting"]["period_end_date"].as_str())
            .then(
                a["supporting"]["semantic_key"]
                    .as_str()
                    .cmp(&b["supporting"]["semantic_key"].as_str()),
            )
    });
    let count = items.len();
    data["findings"] = json!(
        items
            .into_iter()
            .skip(offset)
            .take(limit)
            .collect::<Vec<_>>()
    );
    data["next_offset"] = if offset + limit < count {
        json!(offset + limit)
    } else {
        Value::Null
    };
    data["includes_hidden_and_dismissed"] = json!(true);
    Ok(data)
}
fn findings_including(reader: &Reader, range: &DateBounds, all_states: bool) -> Result<Value> {
    range.validate()?;
    reader.snapshot(|reader| {
        let records=reader.discoveries(None,100)?;
        let truncated=records.len()==100;
        let mut findings=Vec::new();
        let mut incompatible_methods=0;
        for d in records {
            if d.analytical_family!=FAMILY && !crate::curious::FAMILIES.contains(&d.analytical_family.as_str()) {continue;}
            let Some(id)=d.current_revision.as_ref() else {continue;};
            let r=reader.revision(id)?.ok_or(RepositoryError::NotFound)?;
            if r.evidence.method.name!=d.analytical_family || !(1..=METHOD).contains(&r.evidence.method.version) || r.evidence.method.parameters_version!=1 {incompatible_methods+=1;continue;}
            let u=reader.user_state(&d.id)?.ok_or(RepositoryError::NotFound)?;
            let bounds=&r.evidence.original_bounds;
            let original_overlap=bounds.from<=range.through && bounds.through>=range.from;
            let trajectory=r.evidence.supporting.get("trajectory").unwrap_or(&Value::Null);
            let trajectory_overlap=trajectory["state"]!="unknown" && trajectory.get("from").and_then(Value::as_str).zip(trajectory.get("through").and_then(Value::as_str)).is_some_and(|(a,b)|a<=range.through.as_str() && b>=range.from.as_str());
            if (!all_states && (u.hidden || u.dismissed)) || (!original_overlap && !trajectory_overlap) {continue;}
            if d.analytical_family!=FAMILY {findings.push(crate::curious::presentation(reader,&d,&r,&u)?);continue;}
            let s=&r.evidence.supporting;
            let historical_validity=s.get("historical_validity").cloned().unwrap_or(json!("unverified"));
            let trajectory=s.get("trajectory").cloned().unwrap_or(json!({"state":"unknown","basis":"not assessed by historical-truth method"}));
            let subject=&r.evidence.activity_references[0].activity;
            let status=match r.state { DiscoveryState::Tentative=>"Tentative",DiscoveryState::Established=>"Established",DiscoveryState::Unsupported=>"Unsupported",DiscoveryState::Superseded=>"Superseded" };
            let attention_id=r.evidence.parameters.get("attention_revision").and_then(Value::as_str).map(|s|Id::try_from(s.to_owned()).map_err(anyhow::Error::msg)).transpose()?.unwrap_or(id.clone());
            let attention_sequence=reader.revision(&attention_id)?.ok_or(RepositoryError::NotFound)?.sequence;
            let seen_sequence=u.seen_revision.as_ref().map(|id|reader.revision(id)).transpose()?.flatten().map_or(0,|r|r.sequence);
            let updated=seen_sequence<attention_sequence;
            let attention_state=if updated {if attention_sequence==1{"new"}else{"material_revision"}}else if seen_sequence<r.sequence{"routine_update"}else{"seen"};
            let name=s.get("name").and_then(Value::as_str).unwrap_or(&subject.key);
            let mut detail=format!("Evidence dates: {} through {}.\n\n{}\n\nEarlier: {} eligible days, {} recorded foreground seconds. Recent: {} eligible days, {} recorded foreground seconds.\n\n{}",bounds.from,bounds.through,r.evidence.source.limitations.join("\n"),r.evidence.denominators["baseline_eligible_days"],r.evidence.denominators["baseline_focus_seconds"],r.evidence.denominators["recent_eligible_days"],r.evidence.denominators["recent_focus_seconds"],"Only completed days with at least 50% observation coverage and 30 minutes recorded focus qualify. Evidence revisions remain immutable; an update is not proof of a behavioral change.");
            detail.push_str(&format!("\n\nHistorical evidence: {}. Original revision: {}. Trajectory: {}",s.get("historical_validity").unwrap_or(&Value::Null),s.get("original_revision_id").cloned().unwrap_or(json!(r.id)),s.get("trajectory").unwrap_or(&Value::Null)));
            findings.push(json!({"id":d.id,"kind":"living-share-rise","title":if r.state==DiscoveryState::Unsupported {format!("Revisiting {name}'s earlier increase")}else{format!("More room for {name}")},"value":r.evidence.conclusion,"detail":"A sustained change in the recorded activity mix. Open to inspect the comparison and its limitations.","category":"patterns","confidence":if r.state==DiscoveryState::Established && historical_validity=="valid" {"high"} else {"low"},"evidence":{},
                "supporting":{"family":FAMILY,"semantic_key":d.semantic_signature,"rank_score":0.45+s["delta_share"].as_f64().unwrap_or(0.0).abs().min(0.3),"attention_state":attention_state,"attention_sequence":attention_sequence,"update_kind":r.evidence.parameters.get("attention"),"finding_id":d.id,"discovery_id":d.id,"revision_id":id,"revision_sequence":r.sequence,"user_version":u.version,"seen_revision":u.seen_revision,"hidden":u.hidden,"dismissed":u.dismissed,"lifecycle":status,"revised":attention_sequence>1,"unseen_revision":updated,"activity_kind":subject.kind,"activity_key":subject.key,"app_label":name,"period_start_date":bounds.from,"period_end_date":bounds.through,"comparison":s["comparison"],"historical_validity":historical_validity,"trajectory":trajectory,"original_revision_id":s.get("original_revision_id").cloned().unwrap_or(json!(r.id)),"method":"Experimental composition-share rule v1; duration-weighted eligible days. No causal or personal-life interpretation.","evidence_text":detail,"inference_basis":format!("{status}{} · Evidence revision {} · {}",if r.sequence>1 {" · Revised"}else{""},r.sequence,if updated {"Updated evidence available"}else{"Pinned evidence"})}}));
        }
        for item in &mut findings {
            let support=&mut item["supporting"];
            let original_in_range=support["period_start_date"].as_str().zip(support["period_end_date"].as_str()).is_some_and(|(a,b)|a>=range.from.as_str() && b<=range.through.as_str());
            let relevance=if original_in_range {1.0}else{0.85};
            let score=support["rank_score"].as_f64().unwrap_or(0.5);
            support["period_relevance"]=json!(relevance);
            support["rank_score"]=json!(score*relevance);
        }
        let redundant_findings_suppressed=if all_states{0}else{crate::curious::rank_findings(&mut findings)};
        Ok(json!({"findings":findings,"redundant_findings_suppressed":redundant_findings_suppressed,"incompatible_methods":incompatible_methods,"truncated":truncated,"max_records_scanned":100,"source_consistency":"one_discovery_store_snapshot; independent_of_activity_reports"}))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::Config,
        steam::SteamResolver,
        storage::{IntervalKind, Storage},
    };
    fn fixture() -> (tempfile::TempDir, explore::DailyReport, Writer) {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::default();
        let mut activity = Storage::open(Some(&dir.path().join("activity.db")), &cfg).unwrap();
        let from = NaiveDate::from_ymd_opt(2026, 3, 2).unwrap();
        for n in 0..28 {
            let day = from + Duration::days(n);
            let a = crate::activity::midnight(day).unwrap();
            let end = crate::activity::midnight(day.succ_opt().unwrap()).unwrap();
            let run = activity.start_daemon_run(a).unwrap();
            activity.finish_daemon_run(run.run_id, end).unwrap();
            let seconds = if n < 14 { 1000 } else { 6000 };
            for (key, start, stop) in [
                ("fixture-editor", a + 3600, a + 3600 + seconds),
                ("fixture-other", a + 3600 + seconds, a + 13600),
            ] {
                let id = activity
                    .start_interval(IntervalKind::Focused, key, None, None, start)
                    .unwrap();
                activity.close_interval(id, stop).unwrap();
            }
        }
        let report = explore::daily(
            &activity,
            &cfg,
            &mut SteamResolver::default(),
            &explore::DailyArgs {
                from: from.to_string(),
                through: (from + Duration::days(27)).to_string(),
                format: explore::JsonFormat::Json,
                include_current: false,
                method_version: 1,
            },
        )
        .unwrap();
        drop(activity);
        let writer = Writer::create(&dir.path().join("discoveries.db")).unwrap();
        (dir, report, writer)
    }
    fn change_recent(report: &mut explore::DailyReport, seconds: i64) {
        for day in &mut report.days[14..] {
            for amount in day.exclusive_composition.as_mut().unwrap() {
                amount.focused_seconds = if amount.activity.key == "fixture-editor" {
                    seconds
                } else {
                    10000 - seconds
                };
            }
        }
    }
    pub(super) fn export_to(out: &Path) {
        let (dir, report, mut writer) = fixture();
        evaluate_report(&mut writer, &report, "synthetic-native").unwrap();
        writer
            .read()
            .backup_to(&out.join("discoveries.db"))
            .unwrap();
        std::fs::copy(dir.path().join("activity.db"), out.join("activity.db")).unwrap();
        std::fs::write(out.join("config.toml"), "").unwrap();
        std::fs::write(
            out.join("daily.json"),
            serde_json::to_vec(&json!({"status":"ok","report":report})).unwrap(),
        )
        .unwrap();
    }
    #[test]
    fn source_equivalence_duplicate_suppression_and_read_only_telemetry() {
        let (dir, mut report, mut writer) = fixture();
        let before = std::fs::read(dir.path().join("activity.db")).unwrap();
        assert_eq!(report.days[0].foreground.seconds, Some(10000));
        assert!(report.days.iter().all(|d| {
            d.exclusive_composition
                .as_ref()
                .unwrap()
                .iter()
                .map(|a| a.focused_seconds)
                .sum::<i64>()
                == 10000
        }));
        let first = evaluate_report(&mut writer, &report, "fixture").unwrap();
        assert_eq!(first.created, 1);
        let original = writer.read().discoveries(None, 100).unwrap().remove(0);
        assert_eq!(original.state, DiscoveryState::Established);
        report.analysis_cutoff_ts += 600;
        let again = evaluate_report(&mut writer, &report, "fixture").unwrap();
        assert_eq!(again.unchanged, 1);
        assert_eq!(
            writer.read().revisions(&original.id, 0, 100).unwrap().len(),
            1
        );
        assert_eq!(
            std::fs::read(dir.path().join("activity.db")).unwrap(),
            before
        );
        let data = findings(
            writer.read(),
            &DateBounds {
                from: "2026-03-15".into(),
                through: "2026-04-15".into(),
                timezone: None,
            },
        )
        .unwrap();
        assert_eq!(data["findings"].as_array().unwrap().len(), 1);
        let absent = findings(
            writer.read(),
            &DateBounds {
                from: "2025-01-01".into(),
                through: "2025-01-31".into(),
                timezone: None,
            },
        )
        .unwrap();
        assert!(absent["findings"].as_array().unwrap().is_empty());
    }
    #[test]
    fn repeated_evaluation_does_not_mine_lesser_candidates_from_identical_evidence() {
        let (_dir, mut report, mut writer) = fixture();
        for day in &mut report.days[14..] {
            let rows = day.exclusive_composition.as_mut().unwrap();
            rows.iter_mut()
                .find(|a| a.activity.key == "fixture-editor")
                .unwrap()
                .focused_seconds -= 3000;
            rows.push(explore::ActivityAmount {
                activity: explore::ActivityId {
                    kind: explore::ActivityKind::App,
                    key: "fixture-third".into(),
                },
                name: "Third".into(),
                focused_seconds: 3000,
            });
        }
        assert_eq!(
            evaluate_report(&mut writer, &report, "fixture")
                .unwrap()
                .created,
            1
        );
        assert_eq!(
            evaluate_report(&mut writer, &report, "fixture")
                .unwrap()
                .created,
            0
        );
        assert_eq!(writer.read().discoveries(None, 100).unwrap().len(), 1);
    }
    #[test]
    fn domain_evidence_requires_attribution_and_missing_capture_does_not_withdraw_it() {
        let (_dir, mut report, mut writer) = fixture();
        assert!(crate::browser::is_browser_class("zen"));
        for day in &mut report.days {
            day.capabilities.browser_domains.state = explore::Availability::Available;
            day.capabilities.browser_domains.schema_support = explore::Availability::Available;
            let canonical = day
                .canonical_composition
                .as_mut()
                .unwrap()
                .iter_mut()
                .find(|a| a.activity.key == "fixture-editor")
                .unwrap();
            canonical.activity.key = "zen".into();
            let exclusive = day
                .exclusive_composition
                .as_mut()
                .unwrap()
                .iter_mut()
                .find(|a| a.activity.key == "fixture-editor")
                .unwrap();
            exclusive.activity.kind = explore::ActivityKind::Domain;
            exclusive.activity.key = "example.test".into();
            exclusive.name = "example.test".into();
        }
        assert_eq!(
            evaluate_report(&mut writer, &report, "fixture")
                .unwrap()
                .created,
            1
        );
        let discovery = writer.read().discoveries(None, 100).unwrap().remove(0);
        assert_eq!(discovery.subjects[0].activity.kind, ActivityKind::Domain);
        for day in &mut report.days {
            let rows = day.exclusive_composition.as_mut().unwrap();
            let domain = rows
                .iter_mut()
                .find(|a| a.activity.key == "example.test")
                .unwrap();
            domain.focused_seconds /= 2;
            let leftover = domain.focused_seconds;
            rows.push(explore::ActivityAmount {
                activity: explore::ActivityId {
                    kind: explore::ActivityKind::App,
                    key: "zen".into(),
                },
                name: "Browser".into(),
                focused_seconds: leftover,
            });
        }
        evaluate_report(&mut writer, &report, "fixture").unwrap();
        assert_eq!(
            writer
                .read()
                .revisions(&discovery.id, 0, 100)
                .unwrap()
                .len(),
            2
        );
        assert_eq!(writer.read().discoveries(None, 100).unwrap().len(), 1);
        let d = writer.read().discovery(&discovery.id).unwrap().unwrap();
        let r = writer
            .read()
            .revision(d.current_revision.as_ref().unwrap())
            .unwrap()
            .unwrap();
        assert_ne!(r.state, DiscoveryState::Unsupported);
        assert_eq!(r.evidence.supporting["trajectory"]["state"], "unknown");
    }
    #[test]
    fn promotion_unsupported_revisions_and_user_state_are_independent() {
        let (_dir, mut report, mut writer) = fixture();
        change_recent(&mut report, 2300);
        evaluate_report(&mut writer, &report, "fixture").unwrap();
        let first = writer.read().discoveries(None, 100).unwrap().remove(0);
        assert_eq!(first.state, DiscoveryState::Tentative);
        let user = writer.read().user_state(&first.id).unwrap().unwrap();
        apply(
            &mut writer,
            Operation::SetDiscoveryUserState {
                discovery_id: first.id.clone(),
                expected_version: user.version,
                seen_revision: first.current_revision.clone(),
                hidden: true,
                dismissed: true,
            },
        )
        .unwrap();
        let chapter = Id::generate().unwrap();
        apply(
            &mut writer,
            Operation::CreateUserChapter {
                id: chapter.clone(),
                title: "Authored".into(),
                description: None,
                bounds: DateBounds {
                    from: "2026-03-01".into(),
                    through: "2026-03-31".into(),
                    timezone: None,
                },
            },
        )
        .unwrap();
        change_recent(&mut report, 6000);
        evaluate_report(&mut writer, &report, "fixture").unwrap();
        let established = writer.read().discovery(&first.id).unwrap().unwrap();
        assert_eq!(established.state, DiscoveryState::Tentative);
        change_recent(&mut report, 6200);
        assert_eq!(
            evaluate_report(&mut writer, &report, "fixture")
                .unwrap()
                .unchanged,
            1
        );
        change_recent(&mut report, 1000);
        evaluate_report(&mut writer, &report, "fixture").unwrap();
        let records = writer.read().revisions(&first.id, 0, 100).unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].state, DiscoveryState::Tentative);
        assert_eq!(records[1].state, DiscoveryState::Tentative);
        assert_eq!(
            records[1].evidence.supporting["trajectory"]["state"],
            "stable"
        );
        assert!(
            records
                .iter()
                .all(|r| r.evidence.reason == RevisionReason::UnknownOrigin)
        );
        let user = writer.read().user_state(&first.id).unwrap().unwrap();
        assert!(user.hidden && user.dismissed);
        assert_eq!(user.seen_revision, first.current_revision);
        assert_eq!(
            writer
                .read()
                .chapter(&chapter)
                .unwrap()
                .unwrap()
                .effective_title(),
            Some("Authored")
        );
        assert!(
            findings(writer.read(), &records[0].evidence.original_bounds).unwrap()["findings"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn insufficient_coverage_unknown_days_and_mixed_policies_abstain() {
        let (_dir, mut report, mut writer) = fixture();
        for day in &mut report.days[..10] {
            day.coverage_percent = Some(0.0);
            day.exclusive_composition = None;
            day.foreground.seconds = None;
        }
        let result = evaluate_report(&mut writer, &report, "fixture").unwrap();
        assert_eq!(result.abstention, Some("insufficient_observed_days"));
        assert!(writer.read().discoveries(None, 100).unwrap().is_empty());
        let mut changed = report.provenance.focus_policy.versions[0].clone();
        changed.version = Some("event-focus-v1".into());
        report.provenance.focus_policy.versions.push(changed);
        assert_eq!(
            evaluate_report(&mut writer, &report, "fixture")
                .unwrap()
                .abstention,
            Some("insufficient_observed_days")
        );
    }
    #[test]
    fn future_methods_are_not_interpreted_or_overwritten() {
        let (_dir, report, mut writer) = fixture();
        evaluate_report(&mut writer, &report, "fixture").unwrap();
        let d = writer.read().discoveries(None, 100).unwrap().remove(0);
        let old = writer
            .read()
            .revision(d.current_revision.as_ref().unwrap())
            .unwrap()
            .unwrap();
        let mut evidence = old.evidence.clone();
        evidence.method.version = METHOD + 1;
        apply(
            &mut writer,
            Operation::AppendRevision {
                discovery_id: d.id.clone(),
                expected_current: d.current_revision,
                revision_id: Id::generate().unwrap(),
                state: DiscoveryState::Established,
                evidence: Box::new(evidence),
            },
        )
        .unwrap();
        let result = findings(writer.read(), &old.evidence.original_bounds).unwrap();
        assert_eq!(result["incompatible_methods"], 1);
        assert!(result["findings"].as_array().unwrap().is_empty());
        assert!(evaluate_report(&mut writer, &report, "fixture").is_err());
        assert_eq!(writer.read().revisions(&d.id, 0, 100).unwrap().len(), 2);
    }
    #[test]
    fn overlapping_requests_anchor_to_same_complete_week_and_reject_bad_inputs() {
        assert_eq!(window("2026-03-29").unwrap(), window("2026-03-31").unwrap());
        assert!(window("2026-3-29").is_err());
        assert!(window("2999-01-01").is_err());
        assert!(validate_source("/private/path").is_err());
    }
    #[test]
    fn cli_evaluation_and_evidence_retrieval_use_explicit_sources_only() {
        let (dir, _, writer) = fixture();
        drop(writer);
        let config = dir.path().join("config.toml");
        std::fs::write(&config, "").unwrap();
        let activity = dir.path().join("activity.db");
        let before = std::fs::read(&activity).unwrap();
        let command = crate::discovery_cli::Command {
            store: dir.path().join("discoveries.db"),
            action: crate::discovery_cli::Action::Evaluate {
                activity_database: activity.clone(),
                activity_config: config,
                through: "2026-03-29".into(),
                source_label: "fixture".into(),
                enroll_source: true,
            },
        };
        let output = serde_json::to_value(crate::discovery_cli::execute(&command)).unwrap();
        assert_eq!(output["status"], "ok");
        assert_eq!(output["data"]["evaluation"]["created"], 1);
        assert_eq!(std::fs::read(activity).unwrap(), before);
        let output = serde_json::to_value(crate::discovery_cli::execute(&command)).unwrap();
        assert_eq!(output["data"]["evaluation"]["unchanged"], 1);
    }
}

// Explicit developer fixture export for native acceptance. All files originate
// here from synthetic observations; never opens a default activity path.
#[cfg(test)]
mod native_fixture {
    #[test]
    #[ignore = "explicit synthetic native-preview fixture export"]
    fn export() {
        let out = std::path::PathBuf::from(
            std::env::var("NAGORI_SYNTHETIC_OUTPUT").expect("explicit temporary output directory"),
        );
        assert!(out.starts_with("/tmp/"));
        std::fs::create_dir_all(&out).unwrap();
        super::tests::export_to(&out);
    }
}
