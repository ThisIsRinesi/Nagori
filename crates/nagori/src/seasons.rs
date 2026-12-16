//! Bounded, cached chapter review. Never reads telemetry, schedules work or writes on read.
use crate::discovery::*;
use anyhow::{Result, ensure};
use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub const METHOD: u32 = 1;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Suggestion {
    pub discovery_id: Id,
    pub revision_id: Id,
    pub title: String,
    pub bounds: DateBounds,
    pub supporting_revisions: Vec<Id>,
    pub observed_days: usize,
    pub explanation: String,
    pub finding: Value,
}
fn filter_context(d: &Discovery) -> Value {
    let main = &d.subjects[0].activity;
    json!({"kind":format!("living-{}",d.analytical_family),"confidence":"high","supporting":{"activity_kind":main.kind,"activity_key":main.key,"related_subjects":d.subjects}})
}
fn date(v: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(v, "%Y-%m-%d").ok()
}
fn qualified(revisions: &[EvidenceRevision]) -> Option<(DateBounds, usize, Vec<Id>)> {
    let mut days = BTreeSet::new();
    let mut refs = Vec::new();
    for r in revisions {
        let s = &r.evidence.supporting;
        if r.state != DiscoveryState::Established
            || r.evidence.method.version != crate::curious::METHOD
            || !crate::curious::FAMILIES.contains(&r.evidence.method.name.as_str())
            || s.get("historical_validity") != Some(&json!("valid"))
        {
            continue;
        }
        // Exact family-qualified dates, not elapsed calendar time or absence of telemetry.
        let dates = s.get("dates").and_then(Value::as_array)?;
        for d in dates {
            if let Some(d) = d.as_str().and_then(date)
                && d >= date(&r.evidence.original_bounds.from)?
                && d <= date(&r.evidence.original_bounds.through)?
            {
                days.insert(d);
            }
        }
        if !dates.is_empty() {
            refs.push(r.id.clone());
        }
    }
    // A later immutable trajectory may supply a second NON-overlapping,
    // family-gated fortnight. Keep aggregate counts as aggregate counts: never
    // manufacture individual dates from them. Routine revisions count once.
    let mut segments: Vec<(NaiveDate, NaiveDate, usize, Id)> = Vec::new();
    for r in revisions {
        let s = &r.evidence.supporting;
        if r.state != DiscoveryState::Established
            || r.evidence.method.version != crate::curious::METHOD
            || s.get("historical_validity") != Some(&json!("valid"))
        {
            continue;
        }
        let interest = matches!(
            r.evidence.method.name.as_str(),
            "emerging-interest" | "growing-interest" | "frequent-interest"
        );
        if !interest {
            continue;
        }
        let end = date(&r.evidence.original_bounds.through)?;
        let start = end - Duration::days(13);
        let n = s
            .get("dates")
            .and_then(Value::as_array)
            .map(|ds| {
                ds.iter()
                    .filter_map(|d| d.as_str().and_then(date))
                    .filter(|d| *d >= start && *d <= end)
                    .collect::<BTreeSet<_>>()
                    .len()
            })
            .unwrap_or(0);
        if n >= 12 {
            segments.push((start, end, n, r.id.clone()));
        }
        if let Some(t) = s.get("trajectory") {
            let n = t["eligible_days"][1].as_u64().unwrap_or(0) as usize;
            let rate = t["mean_seconds_per_observed_day"][1]
                .as_f64()
                .unwrap_or(0.0);
            let share = t["shares"][1].as_f64().unwrap_or(0.0);
            if s.get("trajectory_method_version") == Some(&json!(crate::curious::METHOD))
                && matches!(t["state"].as_str(), Some("continuing" | "stable"))
                && (12..=14).contains(&n)
                && rate >= 900.0
                && share >= 0.05
                && let Some(end) = t["through"].as_str().and_then(date)
            {
                segments.push((end - Duration::days(13), end, n, r.id.clone()));
            }
        }
    }
    segments.sort_by_key(|s| (s.0, s.1));
    for a in &segments {
        for b in &segments {
            if b.0 == a.1 + Duration::days(1) {
                return Some((
                    DateBounds {
                        from: a.0.to_string(),
                        through: b.1.to_string(),
                        timezone: revisions.first()?.evidence.original_bounds.timezone.clone(),
                    },
                    a.2 + b.2,
                    vec![a.3.clone(), b.3.clone()],
                ));
            }
        }
    }
    let first = *days.first()?;
    let last = *days.last()?;
    // Four weeks, with evidence in every week. Distinct qualifying recorded dates,
    // not repeated revisions of one original fortnight, establish sustained support.
    if last - first < Duration::days(27) || last - first > Duration::days(366) || days.len() < 24 {
        return None;
    }
    let weeks = (last - first).num_days() / 7 + 1;
    if (0..weeks).any(|w| {
        days.iter()
            .filter(|d| (**d - first).num_days() / 7 == w)
            .count()
            < 4
    }) {
        return None;
    }
    Some((
        DateBounds {
            from: first.to_string(),
            through: last.to_string(),
            timezone: revisions.first()?.evidence.original_bounds.timezone.clone(),
        },
        days.len(),
        refs,
    ))
}
fn proposal(reader: &Reader, id: &Id) -> Result<Option<Suggestion>> {
    let Some(d) = reader.discovery(id)? else {
        return Ok(None);
    };
    if d.state != DiscoveryState::Established
        || d.analytical_family == "unusual-day"
        || !crate::curious::FAMILIES.contains(&d.analytical_family.as_str())
    {
        return Ok(None);
    }
    let revisions = reader.revisions(id, 0, 20)?;
    if revisions.last().map(|r| &r.id) != d.current_revision.as_ref() {
        return Ok(None);
    }
    let Some((bounds, observed_days, supporting_revisions)) = qualified(&revisions) else {
        return Ok(None);
    };
    let r = revisions.last().expect("qualified history");
    Ok(Some(Suggestion{finding:filter_context(&d),discovery_id:d.id.clone(),revision_id:r.id.clone(),title:r.evidence.supporting.get("title").and_then(Value::as_str).unwrap_or(&r.evidence.conclusion).to_owned(),bounds,supporting_revisions,observed_days,explanation:"Experimental sustained-evidence suggestion; user wording and dates remain authoritative.".into()}))
}
pub fn update(
    writer: &mut Writer,
    request: Id,
    id: Id,
    expected: i64,
    revision: Id,
) -> Result<Receipt> {
    writer.atomic(|w| {
        let c = w.read().chapter(&id)?.ok_or(RepositoryError::NotFound)?;
        let (title, bounds) = if c.latest_revision.as_ref() == Some(&revision) {
            (
                c.generated_title.ok_or(RepositoryError::NotFound)?,
                c.latest_suggested_bounds.ok_or(RepositoryError::NotFound)?,
            )
        } else {
            let s = proposal(
                w.read(),
                c.origin_discovery
                    .as_ref()
                    .ok_or(RepositoryError::NotFound)?,
            )?
            .ok_or_else(|| anyhow::anyhow!("updated evidence does not support a suggestion"))?;
            ensure!(s.revision_id == revision, "evidence changed; refresh");
            (s.title, s.bounds)
        };
        w.apply(&WriteRequest {
            id: request,
            operation: Operation::UpdateSuggestion {
                id,
                expected_version: expected,
                generated_title: title,
                bounds,
                revision_id: revision,
            },
        })
    })
}
pub fn review(reader: &Reader) -> Result<Value> {
    let chapters = reader.chapters(None, 100)?;
    let mut shown = Vec::new();
    for c in &chapters {
        crate::analysis_control::checkpoint()?;
        let associations = reader.associations(&c.id, None, 100)?;
        let mut evidence = Vec::new();
        for a in &associations {
            if let Some(id) = &a.revision_id
                && let Some(r) = reader.revision(id)?
            {
                let discovery = reader
                    .discovery(&a.discovery_id)?
                    .ok_or_else(|| anyhow::anyhow!("missing supporting discovery"))?;
                let user = reader
                    .user_state(&a.discovery_id)?
                    .ok_or_else(|| anyhow::anyhow!("missing user state"))?;
                let subject = &discovery.subjects[0].activity;
                let finding = json!({"id":discovery.id,"kind":"chapter-evidence","title":r.evidence.supporting.get("title").and_then(Value::as_str).unwrap_or(&r.evidence.conclusion),"value":r.evidence.conclusion,"category":"patterns","confidence":if r.state==DiscoveryState::Established&&r.evidence.supporting.get("historical_validity")==Some(&json!("valid")){"high"}else{"low"},"supporting":{"discovery_id":discovery.id,"finding_id":discovery.id,"revision_id":r.id,"revision_sequence":r.sequence,"user_version":user.version,"seen_revision":user.seen_revision,"hidden":user.hidden,"dismissed":user.dismissed,"activity_kind":subject.kind,"activity_key":subject.key,"related_subjects":r.evidence.activity_references,"app_label":if subject.kind==ActivityKind::Domain{subject.key.clone()}else{crate::identity::display_name(&subject.key)},"period_start_date":r.evidence.original_bounds.from,"period_end_date":r.evidence.original_bounds.through,"inference_basis":"Pinned chapter evidence; inspect coverage and limitations","evidence_text":format!("{}\n\nMeasurements: {}\n\nSource: {}\n\nMethod: {} v{}",r.evidence.conclusion,serde_json::to_string(&r.evidence.supporting)?,serde_json::to_string(&r.evidence.source)?,r.evidence.method.name,r.evidence.method.version)}});
                evidence.push(json!({"finding":finding,"newer_evidence":discovery.current_revision.as_ref()!=Some(&r.id),"discovery_id":a.discovery_id,"revision_id":r.id,"bounds":r.evidence.original_bounds,"conclusion":r.evidence.conclusion,"subjects":r.evidence.activity_references,"limitations":r.evidence.source.limitations,"method":r.evidence.method}));
            }
        }
        let latest = if let Some(id) = &c.origin_discovery {
            proposal(reader, id)?.filter(|s| Some(&s.revision_id) != c.latest_revision.as_ref())
        } else {
            None
        };
        shown.push(json!({"chapter":c,"latest_proposal":latest,"evidence":evidence,"associations_truncated":associations.len()==100}));
    }
    let mut candidates = Vec::new();
    let mut rejected = Vec::new();
    let discoveries = reader.discoveries(None, 100)?;
    for d in &discoveries {
        crate::analysis_control::checkpoint()?;
        if !crate::curious::FAMILIES.contains(&d.analytical_family.as_str())
            && d.analytical_family != crate::living::FAMILY
        {
            continue;
        }
        let user = reader.user_state(&d.id)?;
        let reason = if d.analytical_family == crate::living::FAMILY {
            Some("legacy_family_requires_sustained_evidence")
        } else if d.state != DiscoveryState::Established {
            Some("not_established")
        } else if user.as_ref().is_some_and(|u| u.hidden || u.dismissed) {
            Some("hidden_or_dismissed")
        } else if d.analytical_family == "unusual-day" {
            Some("exception_is_not_a_season")
        } else if chapters
            .iter()
            .any(|c| c.origin_discovery.as_ref() == Some(&d.id))
        {
            Some("already_reviewed")
        } else {
            None
        };
        if let Some(reason) = reason {
            rejected.push(json!({"discovery_id":d.id,"reason":reason}));
            continue;
        }
        let revisions = reader.revisions(&d.id, 0, 20)?;
        // Do not build on an incomplete revision prefix.
        let current_is_included = revisions.last().map(|r| &r.id) == d.current_revision.as_ref();
        if current_is_included && let Some((bounds, observed_days, refs)) = qualified(&revisions) {
            let last = revisions.last().expect("qualified history");
            let title = last
                .evidence
                .supporting
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or(&last.evidence.conclusion)
                .to_owned();
            candidates.push(Suggestion{finding:filter_context(d),discovery_id:d.id.clone(),revision_id:last.id.clone(),title,bounds,supporting_revisions:refs,observed_days,explanation:"Experimental suggestion: at least four weeks of family-qualified evidence, including 24 observed dates or two adjacent, well-observed fortnights. Review the pinned measurements before accepting.".into()});
        } else {
            rejected.push(json!({"discovery_id":d.id,"reason":if current_is_included{"insufficient_sustained_observed_evidence"}else{"revision_budget_exceeded"}}));
        }
    }
    candidates.sort_by(|a, b| {
        b.observed_days
            .cmp(&a.observed_days)
            .then(a.discovery_id.cmp(&b.discovery_id))
    });
    let candidate_count = candidates.len();
    candidates.truncate(20);
    Ok(
        json!({"method_version":METHOD,"automatic_evaluation":false,"chapters":shown,"suggestions":candidates,"qualifying_count":candidate_count,"rejected":rejected,"truncated":discoveries.len()==100||chapters.len()==100||candidate_count>20,"limits":{"chapters":100,"discoveries":100,"revisions_per_discovery":20,"suggestions":20},"limitations":["Cached evidence review, not a fresh telemetry analysis. Unknown or unavailable dates never establish continuity.","Ordinary trajectory revisions repeat pinned original dates and do not by themselves prove sustained new behavior.","Accepted chapters persist independently of rolling findings; authored boundaries are never recalculated."]}),
    )
}
pub fn accept(
    writer: &mut Writer,
    request: Id,
    chapter_id: Id,
    discovery: &Id,
    revision: &Id,
) -> Result<Receipt> {
    decide(writer, request, chapter_id, discovery, revision, false)
}
pub fn decide(
    writer: &mut Writer,
    request: Id,
    chapter_id: Id,
    discovery: &Id,
    revision: &Id,
    dismissed: bool,
) -> Result<Receipt> {
    writer.atomic(|w| {
        let receipt =
            accept_in_transaction(w, request.clone(), chapter_id.clone(), discovery, revision)?;
        if dismissed {
            use sha2::{Digest, Sha256};
            let digest = format!(
                "{:x}",
                Sha256::digest(format!("seasons-decline:{}", request.as_str()).as_bytes())
            );
            return w.apply(&WriteRequest {
                id: Id::try_from(digest[..32].to_owned()).map_err(anyhow::Error::msg)?,
                operation: Operation::EditChapter {
                    id: chapter_id,
                    expected_version: receipt.version,
                    edit: ChapterEdit::SetStatus {
                        archived: true,
                        dismissed: true,
                    },
                },
            });
        }
        Ok(receipt)
    })
}
fn accept_in_transaction(
    w: &mut Writer,
    request: Id,
    chapter_id: Id,
    discovery: &Id,
    revision: &Id,
) -> Result<Receipt> {
    // Receipt retry must remain valid even after the suggestion has been consumed.
    if let Some(c) = w.read().chapter(&chapter_id)? {
        ensure!(
            c.origin_discovery.as_ref() == Some(discovery)
                && c.original_revision.as_ref() == Some(revision),
            "chapter identity conflict"
        );
        return w.apply(&WriteRequest {
            id: request,
            operation: Operation::CreateSuggestedChapter {
                id: chapter_id,
                generated_title: c.generated_title.unwrap_or_default(),
                bounds: c
                    .original_suggested_bounds
                    .ok_or_else(|| anyhow::anyhow!("missing suggested bounds"))?,
                discovery_id: discovery.clone(),
                revision_id: revision.clone(),
            },
        });
    }
    let data = review(w.read())?;
    let candidate = data["suggestions"]
        .as_array()
        .and_then(|v| {
            v.iter().find(|s| {
                s["discovery_id"] == json!(discovery) && s["revision_id"] == json!(revision)
            })
        })
        .ok_or_else(|| anyhow::anyhow!("suggestion changed or is no longer eligible; refresh"))?;
    let s: Suggestion = serde_json::from_value(candidate.clone())?;
    w.apply(&WriteRequest {
        id: request,
        operation: Operation::CreateSuggestedChapter {
            id: chapter_id,
            generated_title: s.title,
            bounds: s.bounds,
            discovery_id: discovery.clone(),
            revision_id: revision.clone(),
        },
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn bounds(from: &str, through: &str) -> DateBounds {
        DateBounds {
            from: from.into(),
            through: through.into(),
            timezone: Some("UTC".into()),
        }
    }
    fn evidence(days: usize) -> Evidence {
        let dates: Vec<_> = (0..days)
            .map(|i| {
                (NaiveDate::from_ymd_opt(2026, 3, 1).unwrap() + Duration::days(i as i64))
                    .to_string()
            })
            .collect();
        Evidence{original_bounds:bounds("2026-03-01","2026-03-28"),method:Method{name:"frequent-interest".into(),version:2,parameters_version:1},parameters:serde_json::Map::new(),supporting:json!({"historical_validity":"valid","dates":dates,"title":"A month of drawing","score":0.9,"measurements":{"minimum_day_coverage_percent":90}}).as_object().unwrap().clone(),denominators:serde_json::Map::new(),source:SourceProvenance{dataset_id:None,telemetry_revision:None,cutoff_ts:1,coverage:json!({"synthetic_fixture":true}).as_object().unwrap().clone(),capabilities:serde_json::Map::new(),limitations:vec!["Synthetic example; historical policy unknown".into()]},activity_references:vec![Subject{activity:ActivityRef{kind:ActivityKind::App,key:"krita".into()},role:SubjectRole::Subject}],conclusion:"Drawing appeared regularly across four observed weeks.".into(),reason:RevisionReason::UnknownOrigin,change_reference:None}
    }
    fn revision(days: usize) -> EvidenceRevision {
        EvidenceRevision {
            id: Id::generate().unwrap(),
            discovery_id: Id::generate().unwrap(),
            sequence: 1,
            state: DiscoveryState::Established,
            evidence: evidence(days),
            created_at_ts: 1,
        }
    }
    fn apply(w: &mut Writer, operation: Operation) -> Receipt {
        w.apply(&WriteRequest {
            id: Id::generate().unwrap(),
            operation,
        })
        .unwrap()
    }
    fn seed(w: &mut Writer) -> (Id, Id) {
        let d = Id::generate().unwrap();
        let r = Id::generate().unwrap();
        apply(
            w,
            Operation::CreateDiscovery {
                discovery: NewDiscovery {
                    id: d.clone(),
                    analytical_family: "frequent-interest".into(),
                    semantic_signature: "synthetic-art".into(),
                    subjects: evidence(28).activity_references,
                },
            },
        );
        apply(
            w,
            Operation::AppendRevision {
                discovery_id: d.clone(),
                expected_current: None,
                revision_id: r.clone(),
                state: DiscoveryState::Established,
                evidence: Box::new(evidence(28)),
            },
        );
        (d, r)
    }
    #[test]
    fn sustained_days_require_four_weeks_and_never_fill_gaps() {
        assert!(qualified(&[]).is_none());
        assert!(qualified(&[revision(14)]).is_none());
        assert_eq!(qualified(&[revision(28)]).unwrap().1, 28);
        let r = revision(14);
        assert!(
            qualified(&[r.clone(), r]).is_none(),
            "routine revisions do not extend original evidence"
        );
        let mut r = revision(28);
        r.evidence
            .supporting
            .insert("dates".into(), json!(["2026-03-01", "2026-03-28"]));
        assert!(qualified(&[r]).is_none());
        let mut r = revision(28);
        r.state = DiscoveryState::Tentative;
        assert!(qualified(&[r]).is_none());
        let mut r = revision(28);
        r.evidence
            .supporting
            .insert("historical_validity".into(), json!("unverified"));
        assert!(qualified(&[r]).is_none());
    }
    #[test]
    fn acceptance_is_explicit_idempotent_and_user_edits_survive_discovery_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chapters.db");
        let mut w = Writer::create(&path).unwrap();
        let (d, r) = seed(&mut w);
        let before = std::fs::read(&path).unwrap();
        let reviewed = review(w.read()).unwrap();
        assert_eq!(reviewed["qualifying_count"], 1);
        assert!(w.read().chapters(None, 100).unwrap().is_empty());
        assert_eq!(before, std::fs::read(&path).unwrap());
        let id = Id::generate().unwrap();
        let request = Id::generate().unwrap();
        accept(&mut w, request.clone(), id.clone(), &d, &r).unwrap();
        assert!(
            accept(&mut w, request, id.clone(), &d, &r)
                .unwrap()
                .replayed
        );
        let edited = bounds("2026-03-04", "2026-04-07");
        apply(
            &mut w,
            Operation::EditChapter {
                id: id.clone(),
                expected_version: 1,
                edit: ChapterEdit::SetBounds {
                    bounds: edited.clone(),
                },
            },
        );
        let manual = Id::generate().unwrap();
        apply(
            &mut w,
            Operation::CreateUserChapter {
                id: manual,
                title: "My overlapping chapter".into(),
                description: Some("Written by me".into()),
                bounds: edited.clone(),
            },
        );
        let r2 = Id::generate().unwrap();
        let mut expanded = evidence(42);
        expanded.original_bounds = bounds("2026-03-01", "2026-04-11");
        apply(
            &mut w,
            Operation::AppendRevision {
                discovery_id: d.clone(),
                expected_current: Some(r.clone()),
                revision_id: r2.clone(),
                state: DiscoveryState::Established,
                evidence: Box::new(expanded),
            },
        );
        let req = Id::generate().unwrap();
        update(&mut w, req.clone(), id.clone(), 2, r2.clone()).unwrap();
        assert!(
            update(&mut w, req, id.clone(), 2, r2.clone())
                .unwrap()
                .replayed
        );
        let before_c = w.read().chapter(&id).unwrap().unwrap();
        assert_eq!(
            before_c.original_suggested_bounds.unwrap().through,
            "2026-03-28"
        );
        assert_eq!(
            before_c.latest_suggested_bounds.unwrap().through,
            "2026-04-11"
        );
        assert_eq!(before_c.user_bounds, Some(edited.clone()));
        let mut next = evidence(28);
        next.supporting
            .insert("historical_validity".into(), json!("invalidated"));
        apply(
            &mut w,
            Operation::AppendRevision {
                discovery_id: d.clone(),
                expected_current: Some(r2.clone()),
                revision_id: Id::generate().unwrap(),
                state: DiscoveryState::Unsupported,
                evidence: Box::new(next),
            },
        );
        let c = w.read().chapter(&id).unwrap().unwrap();
        assert_eq!(c.user_bounds, Some(edited));
        assert_eq!(c.original_revision, Some(r));
        assert_eq!(w.read().chapters(None, 100).unwrap().len(), 2);
        assert_eq!(
            review(w.read()).unwrap()["chapters"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(
            w.apply(&WriteRequest {
                id: Id::generate().unwrap(),
                operation: Operation::EditChapter {
                    id,
                    expected_version: 1,
                    edit: ChapterEdit::Rename {
                        title: "stale edit".into()
                    }
                }
            })
            .is_err()
        );
    }
    #[test]
    fn distinct_trajectory_support_does_not_invent_daily_dates() {
        let mut first = revision(14);
        first.evidence.original_bounds.through = "2026-03-14".into();
        let mut next = first.clone();
        next.id = Id::generate().unwrap();
        next.sequence = 2;
        next.evidence
            .supporting
            .insert("trajectory_method_version".into(), json!(2));
        next.evidence.supporting.insert("trajectory".into(),json!({"state":"stable","through":"2026-03-28","eligible_days":[14,14],"shares":[0.1,0.15],"mean_seconds_per_observed_day":[1200,1800]}));
        let result = qualified(&[first.clone(), next.clone()]).unwrap();
        assert_eq!(result.1, 28);
        assert_eq!(result.0.through, "2026-03-28");
        next.evidence.supporting.get_mut("trajectory").unwrap()["eligible_days"] = json!([14, 8]);
        assert!(qualified(&[first, next]).is_none());
    }
    #[test]
    fn declined_suggestions_remain_reviewed_without_dismissing_the_discovery() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Writer::create(&dir.path().join("store.db")).unwrap();
        let (d, r) = seed(&mut w);
        let req = Id::generate().unwrap();
        let c = Id::generate().unwrap();
        decide(&mut w, req.clone(), c.clone(), &d, &r, true).unwrap();
        assert!(
            decide(&mut w, req, c.clone(), &d, &r, true)
                .unwrap()
                .replayed
        );
        assert!(w.read().chapter(&c).unwrap().unwrap().dismissed);
        assert!(!w.read().user_state(&d).unwrap().unwrap().dismissed);
        assert_eq!(review(w.read()).unwrap()["qualifying_count"], 0);
        apply(
            &mut w,
            Operation::EditChapter {
                id: c.clone(),
                expected_version: 2,
                edit: ChapterEdit::SetStatus {
                    archived: false,
                    dismissed: false,
                },
            },
        );
        assert!(!w.read().chapter(&c).unwrap().unwrap().dismissed);
    }
    #[test]
    fn cancelled_review_publishes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = Writer::create(&dir.path().join("store.db")).unwrap();
        seed(&mut w);
        let before = w.read().actions(0, 100).unwrap().len();
        let result = crate::analysis_control::scoped(
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            || review(w.read()),
        );
        assert!(result.is_err());
        assert_eq!(w.read().actions(0, 100).unwrap().len(), before);
    }
    #[test]
    fn absent_store_read_never_initializes() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("absent.db");
        assert!(Reader::open(&p).is_err());
        assert!(!p.exists());
    }
    #[test]
    #[ignore]
    fn export_native_seasons() {
        let out = std::path::PathBuf::from(
            std::env::var("NAGORI_SEASONS_FIXTURE").expect("explicit synthetic output"),
        );
        std::fs::create_dir_all(&out).unwrap();
        let mut w = Writer::create(&out.join("discoveries.db")).unwrap();
        seed(&mut w);
        for (title, from, through, note) in [
            (
                "Learning to draw again",
                "2026-03-01",
                "2026-03-24",
                "A chapter I wrote myself. Drawing, reference notes and experiments.",
            ),
            (
                "Small daily rituals",
                "2026-03-14",
                "2026-03-29",
                "An overlapping chapter: brief returns to familiar activities.",
            ),
        ] {
            apply(
                &mut w,
                Operation::CreateUserChapter {
                    id: Id::generate().unwrap(),
                    title: title.into(),
                    description: Some(note.into()),
                    bounds: bounds(from, through),
                },
            );
        }
    }
}
