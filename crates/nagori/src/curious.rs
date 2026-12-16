//! Curious v2: bounded deterministic families sharing provenance, novelty and rank.
pub mod backfill;
pub(crate) mod history;
mod provenance;
mod rules;
use crate::{
    activity::{self, AnalysisContext},
    config::Config,
    discovery::*,
    explore,
    steam::SteamResolver,
    storage::Storage,
};
use anyhow::{Result, ensure};
use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone, Timelike};
pub use provenance::ContinuityError;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub const METHOD: u32 = 2;
pub const FAMILIES: [&str; 9] = [
    "emerging-interest",
    "growing-interest",
    "frequent-interest",
    "fading-interest",
    "returning-interest",
    "unusual-day",
    "directed-handoff",
    "verified-playback-companion",
    "time-of-day-shift",
];
#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    family: &'static str,
    subjects: Vec<Subject>,
    title: String,
    conclusion: String,
    comparison: Value,
    measures: Value,
    before: f64,
    after: f64,
    unit: &'static str,
    score: f64,
    established: bool,
    dates: Vec<String>,
    baseline: Vec<String>,
    instance: Option<String>,
    supported: bool,
}
impl Candidate {
    fn signature(&self, source: &str) -> Result<String> {
        Ok(format!(
            "{source}|{}",
            serde_json::to_string(&(&self.subjects, &self.instance))?
        ))
    }
}
#[derive(Debug, Serialize, Default)]
pub struct Quality {
    pub candidates_by_family: BTreeMap<String, usize>,
    pub selected_by_family: BTreeMap<String, usize>,
    pub rejected_by_reason: BTreeMap<String, usize>,
    pub new_findings: usize,
    pub material_revisions: usize,
    pub routine_updates: usize,
    pub identical: usize,
    pub source_witness: Option<Id>,
    pub historical_verification: BTreeMap<String, usize>,
    pub abstentions_by_family: BTreeMap<String, BTreeMap<String, usize>>,
}
fn object(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}
fn subject(kind: ActivityKind, key: &str, role: SubjectRole) -> Subject {
    Subject {
        activity: ActivityRef {
            kind,
            key: key.into(),
        },
        role,
    }
}
fn write(writer: &mut Writer, operation: Operation) -> Result<()> {
    crate::analysis_control::checkpoint()?;
    writer.apply(&WriteRequest {
        id: Id::generate()?,
        operation,
    })?;
    Ok(())
}
fn bounds(r: &explore::DailyReport) -> DateBounds {
    DateBounds {
        from: r.requested_range.from.clone(),
        through: r.requested_range.through.clone(),
        timezone: r.timezone.clone(),
    }
}
fn provenance(r: &explore::DailyReport, guard: Option<&Id>) -> SourceProvenance {
    SourceProvenance{dataset_id:None,telemetry_revision:None,cutoff_ts:r.analysis_cutoff_ts,
      coverage:object(json!({"source_witness_revision":guard,"observed_seconds":r.days.iter().map(|d|(&d.date,d.observed_seconds)).collect::<BTreeMap<_,_>>()})),
      capabilities:object(json!({"focus_policy":r.provenance.focus_policy,"browser_domains":r.days[0].capabilities.browser_domains,"media":"positive observed playback only; absence does not establish silence"})),
      limitations:vec!["Bounded content witnesses validate the anchor and previous analysis window, not immutable dataset identity or all historical corrections. Older evidence outside those windows has not been revalidated.".into(),"Coverage and significance are deterministic heuristics, not calibrated probabilities. Historical short visits may never have been recorded. No causal, emotional or personal-life inference.".into()]}
}
#[derive(Debug, Serialize)]
pub struct Evaluation {
    #[serde(flatten)]
    pub phase1: crate::living::Evaluation,
    pub abstention_scope: &'static str,
    pub quality: Quality,
}
/// Every telemetry read, including continuity checks, shares one pinned snapshot.
pub fn evaluate(
    store: &Path,
    database: &Path,
    config_path: &Path,
    through: &str,
    source: &str,
    enroll: bool,
) -> Result<Evaluation> {
    crate::living::validate_source(source)?;
    let reader = Reader::open(store)?;
    let existing = reader.discoveries(None, 100)?;
    ensure!(
        existing.len() < 92,
        "bounded discovery store budget reached"
    );
    for d in existing
        .iter()
        .filter(|d| d.semantic_signature.starts_with(&format!("{source}|")))
    {
        if let Some(id) = &d.current_revision {
            let r = reader.revision(id)?.ok_or(RepositoryError::NotFound)?;
            ensure!(
                (r.evidence.method.version <= METHOD
                    || (d.analytical_family == SOURCE_WITNESS_FAMILY
                        && r.evidence.method.version == 2))
                    && r.evidence.method.parameters_version == 1,
                "unsupported existing analytical method"
            );
        }
    }
    let config = Config::load(Some(config_path))?;
    let storage = Storage::open_read_only(Some(database), &config)?;
    let (from, end) = crate::living::window(through)?;
    let (report, context, playback, checked, historical_checks) = storage.read_snapshot(|| {
        provenance::preflight(
            &storage,
            activity::midnight(from)?,
            activity::midnight(end + Duration::days(1))?,
            config.privacy.browser_domains,
        )?;
        let report = explore::daily(
            &storage,
            &config,
            &mut SteamResolver::default(),
            &explore::DailyArgs {
                from: from.to_string(),
                through: end.to_string(),
                format: explore::JsonFormat::Json,
                include_current: false,
                method_version: 1,
            },
        )?;
        let checked = provenance::check(&storage, &reader, &report, source, enroll)?;
        // Bounds are enforced before the existing context/media loaders allocate.
        let context = AnalysisContext::load_bounded(
            &storage,
            &config,
            &mut SteamResolver::default(),
            report.actual_range.start_ts,
            report.actual_range.end_exclusive_ts,
        )?;
        let playback = storage.multitasking_from_metadata(
            report.actual_range.start_ts,
            report.actual_range.end_exclusive_ts,
            &context.metadata,
            &config,
            true,
        )?;
        let historical_checks = history::check_originals(&storage, &reader)?;
        Ok((report, context, playback, checked, historical_checks))
    })?;
    drop(storage);
    drop(reader);
    // Validate shared coverage/policy gates before any write, including enrollment.
    crate::living::samples(&report)?;
    let (mut candidates, mut quality) = rules::detect(&report, &context, &playback, &config)?;
    for status in historical_checks.values() {
        *quality
            .historical_verification
            .entry(serde_json::to_value(status)?.as_str().unwrap().into())
            .or_default() += 1;
    }
    ensure!(candidates.len() <= 256, "candidate budget reached");
    crate::analysis_control::checkpoint()?;
    let mut writer = Writer::open_existing(store)?;
    writer.atomic(|writer| {
        let guard = provenance::persist(writer, &report, source, checked)?;
        quality.source_witness = Some(guard.clone());
        let phase1 =
            crate::living::evaluate_guarded(writer, &report, source, &guard, &historical_checks)?;
        if let Some(reason) = phase1.abstention {
            quality
                .abstentions_by_family
                .entry(crate::living::FAMILY.into())
                .or_default()
                .insert(reason.into(), 1);
        }
        reconcile(writer, &report, source, &mut candidates)?;
        persist_checked(
            writer,
            &report,
            source,
            &guard,
            candidates,
            &mut quality,
            &historical_checks,
        )?;
        crate::discovery_lifecycle::success_in_transaction(
            writer,
            &report.requested_range.through,
            quality
                .historical_verification
                .get("not_revalidated")
                .copied()
                .unwrap_or(0),
        )?;
        Ok(Evaluation {
            phase1,
            quality,
            abstention_scope: crate::living::FAMILY,
        })
    })
}
#[cfg(test)]
fn persist(
    writer: &mut Writer,
    report: &explore::DailyReport,
    source: &str,
    guard: &Id,
    candidates: Vec<Candidate>,
    quality: &mut Quality,
) -> Result<()> {
    persist_checked(
        writer,
        report,
        source,
        guard,
        candidates,
        quality,
        &writer
            .read()
            .discoveries(None, 100)?
            .into_iter()
            .map(|d| (d.id, history::Validity::Valid))
            .collect(),
    )
}
fn persist_checked(
    writer: &mut Writer,
    report: &explore::DailyReport,
    source: &str,
    guard: &Id,
    mut candidates: Vec<Candidate>,
    quality: &mut Quality,
    historical_checks: &history::Checks,
) -> Result<()> {
    ensure!(
        writer.read().discoveries(None, 100)?.len() < 96,
        "discovery evaluation record budget reached"
    );
    candidates.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(a.family.cmp(b.family))
            .then(a.subjects.cmp(&b.subjects))
    });
    let mut families = BTreeSet::new();
    let mut subjects = BTreeSet::new();
    let mut winners = BTreeSet::new();
    for c in &candidates {
        if c.supported
            && winners.len() < 3
            && !families.contains(c.family)
            && !c.subjects.iter().any(|s| subjects.contains(&s.activity))
        {
            families.insert(c.family);
            for s in &c.subjects {
                subjects.insert(s.activity.clone());
            }
            winners.insert((c.family, c.signature(source)?));
        }
    }
    for c in candidates {
        if c.supported {
            *quality
                .candidates_by_family
                .entry(c.family.into())
                .or_default() += 1;
        }
        let signature = c.signature(source)?;
        let prior = writer.read().find_discovery(c.family, &signature)?;
        if let Some(old) = &prior {
            if history::update(
                writer,
                old,
                report,
                Some(guard),
                historical_checks,
                c.supported,
            )? {
                let latest = writer.read().discovery(&old.id)?.unwrap();
                let revision = writer
                    .read()
                    .revision(latest.current_revision.as_ref().unwrap())?
                    .unwrap();
                if revision.evidence.parameters["attention"] == "material_revision" {
                    quality.material_revisions += 1;
                } else {
                    quality.routine_updates += 1;
                }
            } else {
                quality.identical += 1;
            }
            continue;
        }
        if !c.supported {
            continue;
        }
        if !winners.contains(&(c.family, signature.clone())) {
            *quality
                .rejected_by_reason
                .entry("diversity_budget".into())
                .or_default() += 1;
            continue;
        }
        if ["emerging-interest", "growing-interest", "frequent-interest"].contains(&c.family) {
            let overlapping = writer.read().discoveries(None, 100)?.into_iter().any(|d| {
                ["emerging-interest", "growing-interest", "frequent-interest"]
                    .contains(&d.analytical_family.as_str())
                    && d.subjects == c.subjects
                    && d.current_revision
                        .as_ref()
                        .and_then(|id| writer.read().revision(id).ok().flatten())
                        .is_some_and(|r| {
                            r.evidence.original_bounds.from <= report.requested_range.through
                                && r.evidence.original_bounds.through >= report.requested_range.from
                        })
            });
            if overlapping {
                *quality
                    .rejected_by_reason
                    .entry("overlapping_interest_already_known".into())
                    .or_default() += 1;
                continue;
            }
        }
        let id = Id::generate()?;
        write(
            writer,
            Operation::CreateDiscovery {
                discovery: NewDiscovery {
                    id: id.clone(),
                    analytical_family: c.family.into(),
                    semantic_signature: signature,
                    subjects: c.subjects.clone(),
                },
            },
        )?;
        let mut analysis = object(
            json!({"measurements":c.measures,"comparison":c.comparison,"before":if c.baseline.is_empty(){Value::Null}else{json!(c.before)},"after":c.after,"unit":c.unit,"title":c.title,"score":c.score,"dates":c.dates,"baseline":c.baseline,"rule_supported":true}),
        );
        analysis.insert(
            "historical_validity".into(),
            json!(history::Validity::Valid),
        );
        analysis.insert(
            "trajectory".into(),
            history::trajectory(report, c.family, &c.subjects, true),
        );
        let state = if c.established {
            DiscoveryState::Established
        } else {
            DiscoveryState::Tentative
        };
        let evidence = Evidence {
            original_bounds: bounds(report),
            method: Method {
                name: c.family.into(),
                version: METHOD,
                parameters_version: 1,
            },
            parameters: object(
                json!({"source_label":source,"attention":"new","policy":"historical-truth-v2"}),
            ),
            supporting: analysis,
            denominators: object(
                json!({"window_days":28,"coverage_rule":"Completed observed days; family-specific eligibility documented in measurements"}),
            ),
            source: provenance(report, Some(guard)),
            activity_references: c.subjects,
            conclusion: c.conclusion,
            reason: RevisionReason::UnknownOrigin,
            change_reference: None,
        };
        write(
            writer,
            Operation::AppendRevision {
                discovery_id: id,
                expected_current: None,
                revision_id: Id::generate()?,
                state,
                evidence: Box::new(evidence),
            },
        )?;
        quality.new_findings += 1;
        *quality
            .selected_by_family
            .entry(c.family.into())
            .or_default() += 1;
    }

    Ok(())
}

fn reconcile(
    writer: &Writer,
    report: &explore::DailyReport,
    source: &str,
    candidates: &mut Vec<Candidate>,
) -> Result<()> {
    let signatures: BTreeSet<_> = candidates
        .iter()
        .map(|c| c.signature(source))
        .collect::<Result<_>>()?;
    for d in writer.read().discoveries(None, 100)? {
        let Some(family) = FAMILIES.iter().find(|f| **f == d.analytical_family) else {
            continue;
        };
        if !d.semantic_signature.starts_with(&format!("{source}|"))
            || signatures.contains(&d.semantic_signature)
        {
            continue;
        }
        let Some(id) = &d.current_revision else {
            continue;
        };
        let old = writer.read().revision(id)?.unwrap();
        candidates.push(Candidate{family,subjects:d.subjects,title:old.evidence.supporting["title"].as_str().unwrap_or("Earlier observation").into(),conclusion:old.evidence.conclusion,comparison:json!({}),measures:json!({"eligible_days":report.days.iter().filter(|d|rules::eligible(d,ActivityKind::App)).count()}),before:0.0,after:0.0,unit:"count",score:0.0,established:false,dates:vec![],baseline:vec![],instance:None,supported:false});
    }
    Ok(())
}

pub(crate) fn presentation(
    reader: &Reader,
    d: &Discovery,
    r: &EvidenceRevision,
    u: &DiscoveryUserState,
) -> Result<Value> {
    let s = &r.evidence.supporting;
    let p = &r.evidence.parameters;
    let attention_id = p
        .get("attention_revision")
        .and_then(Value::as_str)
        .map(|s| Id::try_from(s.to_owned()).map_err(anyhow::Error::msg))
        .transpose()?
        .unwrap_or(r.id.clone());
    let attention = reader
        .revision(&attention_id)?
        .ok_or(RepositoryError::NotFound)?;
    let seen = u
        .seen_revision
        .as_ref()
        .map(|id| reader.revision(id))
        .transpose()?
        .flatten()
        .map_or(0, |r| r.sequence);
    let attention_state = if seen < attention.sequence {
        if attention.sequence == 1 {
            "new"
        } else {
            "material_revision"
        }
    } else if seen < r.sequence {
        "routine_update"
    } else {
        "seen"
    };
    let main = r
        .evidence
        .activity_references
        .iter()
        .find(|s| {
            matches!(
                s.role,
                SubjectRole::Subject | SubjectRole::To | SubjectRole::Foreground
            )
        })
        .unwrap_or(&d.subjects[0]);
    let status = match r.state {
        DiscoveryState::Tentative => "Tentative",
        DiscoveryState::Established => "Established",
        DiscoveryState::Unsupported => "Unsupported",
        DiscoveryState::Superseded => "Superseded",
    };
    let historical_validity = s
        .get("historical_validity")
        .cloned()
        .unwrap_or(json!("unverified"));
    let trajectory = s
        .get("trajectory")
        .cloned()
        .unwrap_or(json!({"state":"unknown","basis":"not assessed by historical-truth method"}));
    let title = s["title"].as_str().unwrap_or(&r.evidence.conclusion);
    let development = format!(
        "Historical evidence: {}. Original revision: {}.\nTrajectory (separate comparison): {}",
        s.get("historical_validity").unwrap_or(&Value::Null),
        s.get("original_revision_id")
            .cloned()
            .unwrap_or(json!(r.id)),
        s.get("trajectory").unwrap_or(&Value::Null)
    );
    let details = format!(
        "Evidence dates: {} through {}.\n\nMeasurements: {}\n\nMethod: {} v{}. {}\n\nAnalysis cutoff: {} Unix seconds. Source witness revision: {}.\n\n{}\n{}",
        r.evidence.original_bounds.from,
        r.evidence.original_bounds.through,
        s["measurements"]
            .as_object()
            .map(|m| m
                .iter()
                .map(|(key, value)| format!("{}: {}", key.replace('_', " "), value))
                .collect::<Vec<_>>()
                .join("\n"))
            .unwrap_or_else(|| "Measurement unavailable".into()),
        r.evidence.method.name,
        r.evidence.method.version,
        "Completed local dates, family-specific coverage and significance gates; no causal inference.",
        r.evidence.source.cutoff_ts,
        r.evidence.source.coverage["source_witness_revision"]
            .as_str()
            .unwrap_or("unverified"),
        r.evidence.source.limitations.join("\n"),
        development
    );
    let visual = if r.state == DiscoveryState::Unsupported
        || s["baseline"].as_array().is_none_or(Vec::is_empty)
    {
        Value::Null
    } else {
        json!({"before":s["before"],"after":s["after"],"unit":s["unit"],"before_label":if d.analytical_family=="returning-interest"{"Quiet week mean"}else if d.analytical_family=="unusual-day"{"Typical matched day"}else{"Earlier"},"after_label":if d.analytical_family=="returning-interest"{"Return week"}else if d.analytical_family=="unusual-day"{"Selected day"}else{"Recent"}})
    };
    Ok(
        json!({"id":d.id,"kind":format!("living-{}",d.analytical_family),"title":title,"value":if r.state==DiscoveryState::Unsupported && s.get("historical_validity")==Some(&json!("invalidated")) {"Original supporting records changed; this historical observation needs review."}else if r.state==DiscoveryState::Unsupported {"This historical conclusion is unsupported; inspect its revision history."}else{&r.evidence.conclusion},"detail":"","category":"patterns","confidence":if r.state==DiscoveryState::Established && historical_validity=="valid"{"high"}else{"low"},"evidence":{},"supporting":{
            "finding_id":d.id,"discovery_id":d.id,"revision_id":r.id,"revision_sequence":r.sequence,"user_version":u.version,"seen_revision":u.seen_revision,"hidden":u.hidden,"dismissed":u.dismissed,"lifecycle":status,"revised":attention.sequence>1,"attention_state":attention_state,"update_kind":p["attention"],"attention_sequence":attention.sequence,"rank_score":s["score"],"family":d.analytical_family,"semantic_key":d.semantic_signature,
            "activity_kind":main.activity.kind,"activity_key":main.activity.key,"app_label":if main.activity.kind==ActivityKind::Domain{main.activity.key.clone()}else{crate::identity::display_name(&main.activity.key)},"related_subjects":r.evidence.activity_references,"period_start_date":r.evidence.original_bounds.from,"period_end_date":r.evidence.original_bounds.through,"comparison":s["comparison"],"evidence_text":details,"inference_basis":format!("{status} · Evidence revision {}",r.sequence),
            "historical_validity":historical_validity,"trajectory":trajectory,"original_revision_id":s.get("original_revision_id").cloned().unwrap_or(json!(r.id)),"visual":visual
        }}),
    )
}
/// Rank attention first, then effect strength, with a family/subject-diverse prefix.
pub(crate) fn rank_findings(items: &mut Vec<Value>) -> usize {
    let rich: BTreeSet<_> = items
        .iter()
        .filter(|v| {
            matches!(
                v["supporting"]["family"].as_str(),
                Some(
                    "emerging-interest"
                        | "growing-interest"
                        | "frequent-interest"
                        | "fading-interest"
                        | "returning-interest"
                )
            )
        })
        .map(|v| {
            format!(
                "{}:{}",
                v["supporting"]["activity_kind"], v["supporting"]["activity_key"]
            )
        })
        .collect();
    let before = items.len();
    items.retain(|v| {
        v["kind"] != "living-share-rise"
            || !rich.contains(&format!(
                "{}:{}",
                v["supporting"]["activity_kind"], v["supporting"]["activity_key"]
            ))
    });
    let suppressed = before - items.len();
    items.sort_by(|a, b| {
        let key = |v: &Value| match v["supporting"]["attention_state"].as_str() {
            Some("new" | "material_revision") => 0,
            Some("routine_update") => 2,
            Some("seen") => 3,
            _ => 1,
        };
        key(a)
            .cmp(&key(b))
            .then_with(|| {
                b["supporting"]["rank_score"]
                    .as_f64()
                    .unwrap_or(0.5)
                    .total_cmp(&a["supporting"]["rank_score"].as_f64().unwrap_or(0.5))
            })
            .then(
                a["supporting"]["semantic_key"]
                    .as_str()
                    .cmp(&b["supporting"]["semantic_key"].as_str()),
            )
    });
    let mut front = vec![];
    let mut rest = vec![];
    let mut families = BTreeSet::new();
    let mut subjects = BTreeSet::new();
    for v in items.drain(..) {
        let family = v["supporting"]["family"]
            .as_str()
            .unwrap_or("foreground-share-rise")
            .to_owned();
        let key = format!(
            "{}:{}",
            v["supporting"]["activity_kind"], v["supporting"]["activity_key"]
        );
        if !families.contains(&family) && !subjects.contains(&key) {
            families.insert(family);
            subjects.insert(key);
            front.push(v)
        } else {
            rest.push(v)
        }
    }
    front.extend(rest);
    *items = front;
    suppressed
}

#[cfg(test)]
mod tests;
