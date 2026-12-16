//! Historical truth is pinned; later rolling windows describe trajectory separately.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Validity {
    Valid,
    Invalidated,
    SourceChanged,
    Unverified,
    NotRevalidated,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Trajectory {
    Continuing,
    Stable,
    Reversing,
    Ended,
    Unknown,
}
pub(crate) type Checks = BTreeMap<Id, Validity>;
/// Four distinct original windows at most, in addition to normal continuity checks.
/// A skipped check stays explicitly unknown; it is never treated as invalidation.
pub(super) fn check_originals(storage: &Storage, reader: &Reader) -> Result<Checks> {
    let mut out = Checks::new();
    let mut cache = BTreeMap::<String, bool>::new();
    let mut discoveries = reader.discoveries(None, 100)?;
    discoveries.sort_by(|a, b| {
        a.semantic_signature
            .cmp(&b.semantic_signature)
            .then(a.analytical_family.cmp(&b.analytical_family))
    });
    if !discoveries.is_empty() {
        let count = discoveries.len();
        discoveries.rotate_left(crate::discovery_lifecycle::verification_offset() % count);
    }
    for d in discoveries {
        if d.analytical_family != crate::living::FAMILY
            && !FAMILIES.contains(&d.analytical_family.as_str())
        {
            continue;
        }
        let Some(first) = reader.revisions(&d.id, 0, 1)?.into_iter().next() else {
            continue;
        };
        let Some(id) = first
            .evidence
            .source
            .coverage
            .get("source_witness_revision")
            .and_then(Value::as_str)
        else {
            out.insert(d.id, Validity::Unverified);
            continue;
        };
        let id = Id::try_from(id.to_owned()).map_err(anyhow::Error::msg)?;
        let Some(witness) = reader.revision(&id)? else {
            out.insert(d.id, Validity::Unverified);
            continue;
        };
        ensure!(
            witness.evidence.method.name == SOURCE_WITNESS_FAMILY
                && matches!(witness.evidence.method.version, 1 | 2),
            "unsupported original witness"
        );
        let expected = &witness.evidence.supporting["current"];
        let key =
            serde_json::to_string(&(expected, witness.evidence.parameters.get("domain_policy")))?;
        let valid = if let Some(result) = cache.get(&key) {
            *result
        } else {
            if cache.len() >= 4 {
                out.insert(d.id, Validity::NotRevalidated);
                continue;
            }
            let a = expected["from_ts"]
                .as_i64()
                .ok_or_else(|| anyhow::anyhow!("invalid original witness"))?;
            let b = expected["through_exclusive_ts"]
                .as_i64()
                .ok_or_else(|| anyhow::anyhow!("invalid original witness"))?;
            ensure!(
                b > a && b - a <= 29 * 86400,
                "invalid original witness bounds"
            );
            let domains = witness.evidence.parameters["domain_policy"]
                .as_bool()
                .ok_or_else(|| anyhow::anyhow!("missing original interpretation"))?;
            let actual = if witness.evidence.method.version == 1 {
                provenance::legacy_content(storage, a, b, domains)
            } else {
                provenance::content(storage, a, b, domains)
            };
            let actual = match actual {
                Ok(v) => v,
                Err(e)
                    if matches!(
                        e.downcast_ref::<ContinuityError>(),
                        Some(ContinuityError::InputRowBudget | ContinuityError::InputByteBudget)
                    ) =>
                {
                    out.insert(d.id, Validity::NotRevalidated);
                    continue;
                }
                Err(e) => return Err(e),
            };
            let same = actual == *expected;
            cache.insert(key, same);
            same
        };
        out.insert(
            d.id,
            if valid {
                Validity::Valid
            } else {
                Validity::SourceChanged
            },
        );
    }
    Ok(out)
}
fn interest(family: &str) -> bool {
    matches!(
        family,
        "foreground-share-rise"
            | "emerging-interest"
            | "growing-interest"
            | "frequent-interest"
            | "fading-interest"
            | "returning-interest"
    )
}
pub(crate) fn trajectory(
    report: &explore::DailyReport,
    family: &str,
    subjects: &[Subject],
    qualified: bool,
) -> Value {
    let mut result = trajectory_inner(report, family, subjects, qualified);
    result["from"] = json!(report.requested_range.from);
    result["through"] = json!(report.requested_range.through);
    result
}
fn trajectory_inner(
    report: &explore::DailyReport,
    family: &str,
    subjects: &[Subject],
    qualified: bool,
) -> Value {
    if !interest(family) {
        return json!({"state":if qualified && family!="unusual-day"{Trajectory::Continuing}else{Trajectory::Unknown},"basis":"positive family evidence only; absent playback or relationships do not establish their end"});
    }
    let s = &subjects[0].activity;
    let halves: Vec<Vec<_>> = report
        .days
        .chunks(14)
        .map(|ds| ds.iter().filter(|d| rules::eligible(d, s.kind)).collect())
        .collect();
    let counts: Vec<_> = halves.iter().map(Vec::len).collect();
    let policies: BTreeSet<_> = report
        .provenance
        .focus_policy
        .versions
        .iter()
        .map(|p| p.version.clone())
        .collect();
    if counts.iter().any(|n| *n < 10) || policies.len() > 1 {
        return json!({"state":Trajectory::Unknown,"basis":"insufficient comparable observed evidence","eligible_days":counts});
    }
    let amounts: Vec<i64> = halves
        .iter()
        .map(|ds| ds.iter().map(|d| rules::amount(d, s.kind, &s.key)).sum())
        .collect();
    let totals: Vec<i64> = halves
        .iter()
        .map(|ds| ds.iter().map(|d| d.foreground.seconds.unwrap_or(0)).sum())
        .collect();
    if totals.contains(&0) {
        return json!({"state":Trajectory::Unknown,"basis":"foreground share denominator unavailable"});
    }
    let shares: Vec<f64> = amounts
        .iter()
        .zip(&totals)
        .map(|(a, b)| *a as f64 / *b as f64)
        .collect();
    let rates: Vec<f64> = amounts
        .iter()
        .zip(&counts)
        .map(|(a, b)| *a as f64 / *b as f64)
        .collect();
    let delta = shares[1] - shares[0];
    let state = if amounts[1] == 0 && counts[1] == 14 {
        Trajectory::Ended
    } else if family == "fading-interest" {
        if delta >= 0.025 && rates[1] >= rates[0] * 1.5 {
            Trajectory::Reversing
        } else if delta <= -0.025 && rates[1] <= rates[0] * 0.67 {
            Trajectory::Continuing
        } else {
            Trajectory::Stable
        }
    } else if delta <= -0.025 && rates[1] <= rates[0] * 0.67 {
        Trajectory::Reversing
    } else if delta >= 0.025 && rates[1] >= rates[0] * 1.5 {
        Trajectory::Continuing
    } else {
        Trajectory::Stable
    };
    json!({"state":state,"eligible_days":counts,"activity_seconds":amounts,"foreground_seconds":totals,"shares":shares,"mean_seconds_per_observed_day":rates,"from":report.requested_range.from,"through":report.requested_range.through,"basis":"comparison at this development revision, separate from original historical conclusion; stable means below directional gates, not statistical equivalence; ended means no recorded use across 14 eligible days, not proof of unobserved absence"})
}
/// Append only categorical developments. Advancing dates/counts alone is not a revision.
pub(crate) fn update(
    writer: &mut Writer,
    d: &Discovery,
    report: &explore::DailyReport,
    guard: Option<&Id>,
    checks: &Checks,
    qualified: bool,
) -> Result<bool> {
    let Some(current_id) = &d.current_revision else {
        return Ok(false);
    };
    let current = writer
        .read()
        .revision(current_id)?
        .ok_or(RepositoryError::NotFound)?;
    let first = writer
        .read()
        .revisions(&d.id, 0, 1)?
        .into_iter()
        .next()
        .ok_or(RepositoryError::NotFound)?;
    ensure!(
        (1..=METHOD).contains(&current.evidence.method.version)
            && (1..=METHOD).contains(&first.evidence.method.version),
        "unsupported historical analytical method"
    );
    let validity = checks.get(&d.id).copied().unwrap_or(Validity::Unverified);
    let next = trajectory(report, &d.analytical_family, &d.subjects, qualified);
    let legacy_rolling_withdrawal = current.state == DiscoveryState::Unsupported
        && current.evidence.method.version == 1
        && current
            .evidence
            .supporting
            .get("historical_validity")
            .is_none()
        && ((d.analytical_family == crate::living::FAMILY
            && current.evidence.parameters.get("window_days") == Some(&json!(14)))
            || (current.evidence.parameters.get("policy") == Some(&json!("curious-quality-v1"))
                && current.evidence.supporting.get("rule_supported") == Some(&json!(false))));
    let state = match validity {
        Validity::Invalidated => DiscoveryState::Unsupported,
        Validity::Valid if current.state != DiscoveryState::Unsupported => current.state,
        Validity::Valid
            if legacy_rolling_withdrawal
                || current.evidence.supporting.get("historical_validity")
                    == Some(&json!(Validity::Invalidated)) =>
        {
            first.state
        }
        _ if current.state == DiscoveryState::Unsupported => DiscoveryState::Unsupported,
        _ => first.state,
    };
    let previous_trajectory = current
        .evidence
        .supporting
        .get("trajectory")
        .unwrap_or(&Value::Null);
    let previous_validity = current
        .evidence
        .supporting
        .get("historical_validity")
        .cloned()
        .unwrap_or(json!(Validity::Unverified));
    if previous_trajectory["state"] == next["state"]
        && (previous_validity == json!(validity) || validity == Validity::NotRevalidated)
        && current.state == state
        && (guard.is_none()
            || current
                .evidence
                .source
                .coverage
                .get("source_witness_revision")
                .is_some_and(|v| !v.is_null()))
    {
        return Ok(false);
    }
    let mut evidence = first.evidence.clone();
    if state == DiscoveryState::Unsupported && validity != Validity::Invalidated {
        evidence.conclusion = current.evidence.conclusion.clone();
    }
    evidence
        .supporting
        .insert("original_revision_id".into(), json!(first.id));
    evidence
        .supporting
        .insert("historical_validity".into(), json!(validity));
    evidence.supporting.insert("trajectory".into(), next);
    evidence.supporting.insert(
        "original_source".into(),
        serde_json::to_value(&first.evidence.source)?,
    );
    evidence.source = provenance(report, guard);
    evidence
        .supporting
        .insert("trajectory_method_version".into(), json!(METHOD));
    let material = previous_trajectory["state"] != evidence.supporting["trajectory"]["state"]
        && evidence.supporting["trajectory"]["state"] != "unknown"
        && !previous_trajectory.is_null()
        || current.state != state
        || (validity == Validity::SourceChanged
            && previous_validity != json!(Validity::SourceChanged));
    evidence.parameters.insert(
        "attention".into(),
        json!(if material {
            "material_revision"
        } else {
            "routine_update"
        }),
    );
    evidence.parameters.insert(
        "attention_revision".into(),
        if material {
            Value::Null
        } else {
            current
                .evidence
                .parameters
                .get("attention_revision")
                .cloned()
                .filter(|v| !v.is_null())
                .unwrap_or(json!(current.id))
        },
    );
    evidence
        .parameters
        .insert("policy".into(), json!("historical-truth-v2"));
    evidence.reason = if legacy_rolling_withdrawal && state != DiscoveryState::Unsupported {
        RevisionReason::MethodChange
    } else {
        RevisionReason::UnknownOrigin
    };
    evidence.change_reference = if evidence.reason == RevisionReason::MethodChange {
        Some(format!(
            "historical-truth-v2: verified original revision {}; rolling withdrawal semantics corrected",
            first.id.as_str()
        ))
    } else {
        None
    };
    write(
        writer,
        Operation::AppendRevision {
            discovery_id: d.id.clone(),
            expected_current: Some(current.id),
            revision_id: Id::generate()?,
            state,
            evidence: Box::new(evidence),
        },
    )?;
    Ok(true)
}
