use super::*;
use crate::{
    explore::{ActivityKind as EK, Availability, Day},
    multitasking::MultitaskingReport,
};
pub(super) fn eligible(d: &Day, kind: ActivityKind) -> bool {
    if !d.completed
        || d.coverage_percent.unwrap_or(0.0) < 90.0
        || d.foreground.seconds.is_none()
        || d.exclusive_composition.is_none()
        || d.canonical_composition.is_none()
        || d.excluded_foreground_seconds != 0
    {
        return false;
    }
    if kind != ActivityKind::Domain {
        return true;
    }
    if d.capabilities.browser_domains.schema_support != Availability::Available
        || !matches!(
            d.capabilities.browser_domains.state,
            Availability::Available | Availability::ObservedZero
        )
    {
        return false;
    }
    let browser = |rows: Option<&Vec<explore::ActivityAmount>>| -> i64 {
        rows.into_iter()
            .flatten()
            .filter(|a| {
                a.activity.kind == EK::App && crate::browser::is_browser_class(&a.activity.key)
            })
            .map(|a| a.focused_seconds)
            .sum()
    };
    let canonical = browser(d.canonical_composition.as_ref());
    let residual = browser(d.exclusive_composition.as_ref());
    canonical == 0 || residual == 0
}
pub(super) fn amount(d: &Day, kind: ActivityKind, key: &str) -> i64 {
    d.exclusive_composition
        .as_ref()
        .into_iter()
        .flatten()
        .filter(|a| {
            a.activity.key == key && (a.activity.kind == EK::App) == (kind == ActivityKind::App)
        })
        .map(|a| a.focused_seconds)
        .sum()
}
fn median(values: &[i64]) -> i64 {
    crate::analytics::median(&{
        let mut v = values.to_vec();
        v.sort_unstable();
        v
    })
}
fn reject(q: &mut Quality, key: &str) {
    *q.rejected_by_reason.entry(key.into()).or_default() += 1;
}
#[allow(clippy::too_many_arguments)]
fn candidate(
    family: &'static str,
    subjects: Vec<Subject>,
    title: String,
    conclusion: String,
    before: f64,
    after: f64,
    unit: &'static str,
    score: f64,
    dates: Vec<String>,
    baseline: Vec<String>,
    mut measures: Value,
) -> Candidate {
    let evidence_quality = if baseline.is_empty() {
        measures["eligible_observed_days"]
            .as_u64()
            .map_or(0.75, |n| (n as f64 / 28.0).min(1.0))
    } else {
        (dates.len().min(baseline.len()) as f64
            / if family == "returning-interest" {
                7.0
            } else if family == "unusual-day" {
                3.0
            } else {
                14.0
            })
        .min(1.0)
    };
    let magnitude = match unit {
        "share" => ((after - before).abs() / 0.15).min(1.0),
        "seconds" => (after / 14400.0).min(1.0),
        "minute_of_day" => {
            (((after - before + 720.0).rem_euclid(1440.0) - 720.0).abs() / 240.0).min(1.0)
        }
        _ => (after / 24.0).min(1.0),
    };
    let distinctiveness = measures["lift"].as_f64().map_or_else(
        || {
            let a = measures["recent_active_fraction"].as_f64().unwrap_or(0.0);
            let b = measures["baseline_active_fraction"].as_f64().unwrap_or(0.0);
            ((a - b).abs() / 0.5).max(magnitude * 0.5).min(1.0)
        },
        |lift| ((lift - 1.0) / 2.0).clamp(0.0, 1.0),
    );
    let recurrence = (dates.len() as f64 / 7.0).min(1.0);
    let ranked = 0.25 * evidence_quality
        + 0.25 * magnitude
        + 0.20 * distinctiveness
        + 0.20 * recurrence
        + 0.10 * score.clamp(0.0, 1.0);
    measures["rank_components"] = json!({"evidence_quality":evidence_quality,"magnitude":magnitude,"distinctiveness":distinctiveness,"recurrence":recurrence,"detector_support":score,"weights":[0.25,0.25,0.20,0.20,0.10],"uncalibrated_score_not_probability":true});
    Candidate {
        family,
        subjects,
        title,
        conclusion,
        before,
        after,
        unit,
        score: ranked,
        established: match family {
            "unusual-day" => false,
            "directed-handoff" | "verified-playback-companion" => dates.len() >= 7,
            "returning-interest" => dates.len() >= 5,
            "time-of-day-shift" => measures["matched_weekdays"].as_u64().unwrap_or(0) >= 6,
            "emerging-interest" => {
                measures["recent_active_days"].as_u64().unwrap_or(0) >= 10
                    && measures["baseline_days"].as_u64().unwrap_or(0) >= 12
            }
            "growing-interest" | "frequent-interest" => {
                measures["recent_active_days"].as_u64().unwrap_or(0) >= 6
                    && measures["baseline_active_days"].as_u64().unwrap_or(0) >= 3
                    && measures["baseline_days"].as_u64().unwrap_or(0) >= 12
            }
            "fading-interest" => measures["baseline_active_days"].as_u64().unwrap_or(0) >= 6,
            _ => true,
        },
        comparison: json!({"current_dates":dates,"baseline_dates":baseline}),
        dates,
        baseline,
        measures,
        instance: None,
        supported: true,
    }
}
fn interests(r: &explore::DailyReport, q: &mut Quality, out: &mut Vec<Candidate>) {
    let identities: BTreeMap<_, _> = r
        .days
        .iter()
        .flat_map(|d| d.exclusive_composition.as_ref().into_iter().flatten())
        .filter(|a| {
            a.activity.kind != EK::App || !crate::browser::is_browser_class(&a.activity.key)
        })
        .map(|a| {
            (
                (
                    if a.activity.kind == EK::App {
                        ActivityKind::App
                    } else {
                        ActivityKind::Domain
                    },
                    a.activity.key.clone(),
                ),
                a.name.clone(),
            )
        })
        .collect();
    for ((kind, key), name) in identities {
        let halves: Vec<Vec<_>> = [&r.days[..14], &r.days[14..]]
            .iter()
            .map(|ds| ds.iter().filter(|d| eligible(d, kind)).collect())
            .collect();
        if halves.iter().any(|d| d.len() < 10) {
            reject(q, "interest_coverage");
            continue;
        }
        let b: i64 = halves[0].iter().map(|d| amount(d, kind, &key)).sum();
        let a: i64 = halves[1].iter().map(|d| amount(d, kind, &key)).sum();
        let bc = halves[0]
            .iter()
            .filter(|d| amount(d, kind, &key) >= 300)
            .count();
        let ac = halves[1]
            .iter()
            .filter(|d| amount(d, kind, &key) >= 300)
            .count();
        let bd: Vec<_> = halves[0].iter().map(|d| d.date.clone()).collect();
        let ad: Vec<_> = halves[1].iter().map(|d| d.date.clone()).collect();
        let totals: Vec<i64> = halves
            .iter()
            .map(|days| days.iter().map(|d| d.foreground.seconds.unwrap()).sum())
            .collect();
        let shares_defined = totals.iter().all(|n| *n > 0);
        if !shares_defined {
            reject(q, "share_denominator_unavailable");
        }
        let before = if totals[0] > 0 {
            b as f64 / totals[0] as f64
        } else {
            0.0
        };
        let after = if totals[1] > 0 {
            a as f64 / totals[1] as f64
        } else {
            0.0
        };
        let baseline_rate = b as f64 / halves[0].len() as f64;
        let recent_rate = a as f64 / halves[1].len() as f64;
        let baseline_frequency = bc as f64 / halves[0].len() as f64;
        let recent_frequency = ac as f64 / halves[1].len() as f64;
        let gain = recent_rate - baseline_rate;
        let (family, title, conclusion) = if shares_defined
            && b <= 600
            && bc <= 1
            && a >= 7200
            && ac >= 6
            && after >= 0.04
        {
            (
                "emerging-interest",
                format!("{name} started appearing regularly"),
                format!(
                    "Recorded use appeared on {ac} of {} well-observed days, after little use in the earlier fortnight.",
                    halves[1].len()
                ),
            )
        } else if shares_defined
            && b > 600
            && a >= 10800
            && ac >= 4
            && recent_rate >= baseline_rate * 1.75
            && gain >= 900.0
            && gain * halves[1].len() as f64 >= 7200.0
            && after - before >= 0.025
            && (recent_frequency - baseline_frequency >= 0.2 || ac >= 6)
        {
            (
                "growing-interest",
                if recent_frequency - baseline_frequency >= 0.25 {
                    format!("{name} is appearing on more days")
                } else {
                    format!("More time is finding its way to {name}")
                },
                format!(
                    "It appeared on {bc} of {} earlier days and {ac} of {} recent days; recorded time per observed day also increased.",
                    halves[0].len(),
                    halves[1].len()
                ),
            )
        } else if shares_defined
            && a >= 7200
            && ac >= 6
            && recent_frequency - baseline_frequency >= 0.30
            && recent_rate >= baseline_rate * 1.25
            && gain >= 300.0
            && after - before >= 0.01
        {
            (
                "frequent-interest",
                format!("{name} is becoming more frequent"),
                format!(
                    "Recorded visits appeared on {ac} of {} recent days, compared with {bc} of {} earlier days, with more time per observed day.",
                    halves[1].len(),
                    halves[0].len()
                ),
            )
        } else if shares_defined
            && b >= 10800
            && bc >= 3
            && recent_rate <= baseline_rate * 0.45
            && before - after >= 0.025
            && -gain >= 900.0
            && -gain * halves[1].len() as f64 >= 7200.0
        {
            (
                "fading-interest",
                format!("Less of the fortnight is going to {name}"),
                format!(
                    "Recorded time per observed day fell, and it appeared on {ac} of {} recent days versus {bc} of {} earlier days.",
                    halves[1].len(),
                    halves[0].len()
                ),
            )
        } else {
            ("", String::new(), String::new())
        };
        let score = 0.35
            + 0.20 * (halves[0].len().min(halves[1].len()) as f64 / 14.0)
            + 0.20 * ((after - before).abs() / 0.15).min(1.0)
            + 0.15 * ((recent_frequency - baseline_frequency).abs() / 0.5).min(1.0)
            + 0.10 * (gain.abs() * halves[0].len().min(halves[1].len()) as f64 / 14400.0).min(1.0);
        if !family.is_empty() {
            out.push(candidate(family,vec![subject(kind,&key,SubjectRole::Subject)],title,conclusion,before,after,"share",score,ad.clone(),bd.clone(),json!({"baseline_seconds":b,"recent_seconds":a,"baseline_days":halves[0].len(),"recent_days":halves[1].len(),"baseline_active_days":bc,"recent_active_days":ac,"minimum_day_coverage_percent":90,"baseline_mean_seconds_per_observed_day":baseline_rate,"recent_mean_seconds_per_observed_day":recent_rate,"baseline_active_fraction":baseline_frequency,"recent_active_fraction":recent_frequency,"baseline_focus_denominator_seconds":totals[0],"recent_focus_denominator_seconds":totals[1]})));
        }
        let weeks: Vec<Vec<_>> = r
            .days
            .chunks(7)
            .map(|ds| ds.iter().filter(|d| eligible(d, kind)).collect())
            .collect();
        if weeks.iter().any(|d| d.len() < 6) || weeks[1].len() != 7 || weeks[2].len() != 7 {
            reject(q, "return_coverage");
            continue;
        }
        let seconds: Vec<i64> = weeks
            .iter()
            .map(|ds| ds.iter().map(|d| amount(d, kind, &key)).sum())
            .collect();
        let visits: Vec<usize> = weeks
            .iter()
            .map(|ds| ds.iter().filter(|d| amount(d, kind, &key) >= 300).count())
            .collect();
        if seconds[0] >= 3600
            && visits[0] >= 3
            && seconds[1] + seconds[2] <= 600
            && seconds[3] >= 3600
            && visits[3] >= 4
        {
            out.push(candidate("returning-interest",vec![subject(kind,&key,SubjectRole::Subject)],format!("You returned to {name} after a quiet stretch"),format!("Recorded use returned on {} days in the return week, after two well-observed weeks with little use.",visits[3]),(seconds[1]+seconds[2]) as f64/2.0,seconds[3] as f64,"seconds",0.91,weeks[3].iter().map(|d|d.date.clone()).collect(),weeks[..3].iter().flatten().map(|d|d.date.clone()).collect(),json!({"weekly_seconds":seconds,"weekly_active_days":visits,"eligible_days_by_week":weeks.iter().map(Vec::len).collect::<Vec<_>>(),"baseline_unit":"mean seconds per quiet week (middle two)","recent_unit":"seconds in recent week","minimum_day_coverage_percent":90})));
        }
    }
}
fn exceptions(r: &explore::DailyReport, q: &mut Quality, out: &mut Vec<Candidate>) -> Result<()> {
    for d in &r.days[21..] {
        if !eligible(d, ActivityKind::App) {
            reject(q, "exception_coverage");
            continue;
        }
        let date = NaiveDate::parse_from_str(&d.date, "%Y-%m-%d")?;
        let past: Vec<_> = r.days[..21]
            .iter()
            .filter(|x| {
                eligible(x, ActivityKind::App)
                    && NaiveDate::parse_from_str(&x.date, "%Y-%m-%d")
                        .is_ok_and(|p| p.weekday() == date.weekday())
            })
            .collect();
        if past.len() < 3 {
            reject(q, "exception_baseline");
            continue;
        }
        let values: Vec<_> = past.iter().map(|x| x.foreground.seconds.unwrap()).collect();
        let b = median(&values);
        let a = d.foreground.seconds.unwrap();
        let mad = median(&values.iter().map(|x| (x - b).abs()).collect::<Vec<_>>());
        if b <= 0 {
            reject(q, "exception_baseline_zero");
            continue;
        }
        if a - b < 7200 || a < b * 2 || a - b < 3 * mad.max(1200) {
            reject(q, "exception_not_significant");
            continue;
        }
        let Some(top) = d.exclusive_composition.as_ref().and_then(|v| {
            v.iter()
                .filter(|a| {
                    a.activity.kind == EK::App && !crate::browser::is_browser_class(&a.activity.key)
                })
                .max_by_key(|a| a.focused_seconds)
        }) else {
            continue;
        };
        let mut c=candidate("unusual-day",vec![subject(ActivityKind::App,&top.activity.key,SubjectRole::Subject)],format!("Recorded activity stood out on {}",date.format("%a, %b %-d")),"Recorded foreground time stood well above the previous three observed days of the same weekday.".into(),b as f64,a as f64,"seconds",0.85,vec![d.date.clone()],past.iter().map(|d|d.date.clone()).collect(),json!({"weekday_baseline_seconds":values,"median_absolute_deviation_seconds":mad,"minimum_day_coverage_percent":90,"comparison_unit":"recorded foreground seconds per matched calendar day"}));
        c.instance = Some(d.date.clone());
        out.push(c);
    }
    Ok(())
}
fn circular_distance(a: i64, b: i64) -> i64 {
    (a - b + 720).rem_euclid(1440) - 720
}
fn clock_median(values: &[i64]) -> i64 {
    *values
        .iter()
        .min_by_key(|a| {
            values
                .iter()
                .map(|b| circular_distance(**a, *b).abs())
                .sum::<i64>()
        })
        .unwrap()
}
fn relationships_and_routines(
    r: &explore::DailyReport,
    context: &AnalysisContext,
    media: &MultitaskingReport,
    config: &Config,
    q: &mut Quality,
    out: &mut Vec<Candidate>,
) -> Result<()> {
    let blocks = crate::context_insights::blocks(
        context,
        r.actual_range.start_ts,
        r.actual_range.end_exclusive_ts,
    )?;
    let eligible_dates: BTreeSet<_> = r
        .days
        .iter()
        .filter(|d| eligible(d, ActivityKind::App))
        .map(|d| d.date.clone())
        .collect();
    let mut pairs = BTreeMap::<(String, String), (usize, BTreeSet<String>)>::new();
    let mut exits = BTreeMap::<String, usize>::new();
    for adjacent in blocks.windows(2) {
        let a = &adjacent[0];
        let b = &adjacent[1];
        if a.end != b.start
            || a.date != b.date
            || a.app == b.app
            || a.end - a.start < 30
            || b.end - b.start < 30
            || !eligible_dates.contains(&a.date.to_string())
            || crate::browser::is_browser_class(&a.app)
            || crate::browser::is_browser_class(&b.app)
        {
            continue;
        }
        let p = pairs.entry((a.app.clone(), b.app.clone())).or_default();
        p.0 += 1;
        p.1.insert(a.date.to_string());
        *exits.entry(a.app.clone()).or_default() += 1;
    }
    let label = |key: &str| config.app_label(key, || crate::identity::display_name(key));
    let all_exits = exits.values().sum::<usize>();
    let mut incoming = BTreeMap::<String, usize>::new();
    for ((_, to), (count, _)) in &pairs {
        *incoming.entry(to.clone()).or_default() += count;
    }
    for ((from, to), (count, dates)) in pairs {
        let denominator = exits[&from];
        let fraction = count as f64 / denominator as f64;
        let base_rate = incoming[&to] as f64 / all_exits as f64;
        let lift = fraction / base_rate;
        if count < 8 || dates.len() < 4 || fraction < 0.6 {
            reject(q, "handoff_support_or_ambiguity");
            let reason = if count < 8 {
                "fewer_than_8_direct_transitions"
            } else if dates.len() < 4 {
                "fewer_than_4_transition_days"
            } else {
                "conditional_handoff_fraction_below_60_percent"
            };
            *q.abstentions_by_family
                .entry("directed-handoff".into())
                .or_default()
                .entry(reason.into())
                .or_default() += 1;
            continue;
        }
        out.push(candidate("directed-handoff",vec![subject(ActivityKind::App,&from,SubjectRole::From),subject(ActivityKind::App,&to,SubjectRole::To)],format!("From {} to {}: a recurring handoff",label(&from),label(&to)),format!("This recorded transition appeared on {} observed days.",dates.len()),0.0,count as f64,"count",0.65+fraction*0.15,dates.into_iter().collect(),vec![],json!({"transition_count":count,"eligible_outgoing_transitions":denominator,"conditional_fraction":fraction,"destination_base_rate":base_rate,"lift":lift,"eligible_observed_days":eligible_dates.len(),"minimum_stay_seconds":30,"minimum_day_coverage_percent":90,"clock_gaps_and_midnight_excluded":true})));
    }
    let mut first = BTreeMap::<(String, String), i64>::new();
    for b in &blocks {
        if b.end - b.start < 300
            || !eligible_dates.contains(&b.date.to_string())
            || crate::browser::is_browser_class(&b.app)
        {
            continue;
        }
        let local = Local
            .timestamp_opt(b.start, 0)
            .single()
            .ok_or_else(|| anyhow::anyhow!("invalid clock time"))?;
        first
            .entry((b.app.clone(), b.date.to_string()))
            .or_insert(i64::from(local.hour() * 60 + local.minute()));
    }
    let apps: BTreeSet<_> = first.keys().map(|(a, _)| a.clone()).collect();
    for app in apps {
        let values: Vec<_> = r
            .days
            .iter()
            .enumerate()
            .filter_map(|(i, d)| {
                first
                    .get(&(app.clone(), d.date.clone()))
                    .map(|m| (i, d.date.clone(), *m))
            })
            .collect();
        let before: Vec<_> = values.iter().filter(|(i, _, _)| *i < 14).collect();
        let after: Vec<_> = values.iter().filter(|(i, _, _)| *i >= 14).collect();
        if before.len() < 10 || after.len() < 10 {
            reject(q, "routine_coverage_or_visits");
            *q.abstentions_by_family
                .entry("time-of-day-shift".into())
                .or_default()
                .entry("fewer_than_10_five_minute_visit_days_per_half".into())
                .or_default() += 1;
            continue;
        }
        let mut shifts = vec![];
        for weekday in 0..7 {
            let group = |v: &Vec<&(usize, String, i64)>| {
                v.iter()
                    .filter(|(_, d, _)| {
                        NaiveDate::parse_from_str(d, "%Y-%m-%d")
                            .unwrap()
                            .weekday()
                            .num_days_from_monday()
                            == weekday
                    })
                    .map(|(_, _, m)| *m)
                    .collect::<Vec<_>>()
            };
            let b = group(&before);
            let a = group(&after);
            if b.len() < 2 || a.len() < 2 {
                continue;
            }
            let bm = clock_median(&b);
            let am = clock_median(&a);
            if b.iter()
                .chain(&a)
                .enumerate()
                .any(|(i, m)| circular_distance(*m, if i < b.len() { bm } else { am }).abs() > 60)
            {
                continue;
            }
            shifts.push(circular_distance(am, bm));
        }
        if shifts.len() < 4 {
            reject(q, "routine_unstable_clock");
            continue;
        }
        let shift = median(&shifts);
        let agreeing = shifts
            .iter()
            .filter(|s| s.signum() == shift.signum() && s.abs() >= 90)
            .count();
        if shift.abs() < 120 || shift.abs() > 480 || agreeing * 4 < shifts.len() * 3 {
            reject(q, "routine_not_significant");
            continue;
        }
        let b = clock_median(&before.iter().map(|(_, _, m)| *m).collect::<Vec<_>>());
        let a = clock_median(&after.iter().map(|(_, _, m)| *m).collect::<Vec<_>>());
        out.push(candidate("time-of-day-shift",vec![subject(ActivityKind::App,&app,SubjectRole::Subject)],format!("{} has been starting {}",label(&app),if shift>0{"later"}else{"earlier"}),"First recorded visits moved across matching weekdays, with consistent timing within each fortnight.".into(),b as f64,a as f64,"minute_of_day",0.8,after.iter().map(|(_,d,_)|d.clone()).collect(),before.iter().map(|(_,d,_)|d.clone()).collect(),json!({"matched_weekdays":shifts.len(),"agreeing_weekdays":agreeing,"signed_shift_minutes":shift,"maximum_within_weekday_deviation_minutes":60,"minimum_stay_seconds":300,"clock_method":"circular median of first recorded visit; no inference about unrecorded visits"})));
    }
    let mut overlap = BTreeMap::<(String, ActivityKind, String), (i64, BTreeSet<String>)>::new();
    if let Some(timeline) = &media.timeline {
        for s in &timeline.segments {
            if crate::browser::is_browser_class(&s.app_class) {
                continue;
            }
            for (x, y) in &context.observation.windows {
                let (a, b) = (s.start.max(*x), s.end.min(*y));
                if b <= a {
                    continue;
                }
                for (mut a, b) in activity::subtract_windows(&[(a, b)], &context.pauses.windows) {
                    while a < b {
                        let date = Local.timestamp_opt(a, 0).single().unwrap().date_naive();
                        let stop = b.min(activity::midnight(date + Duration::days(1))?);
                        if eligible_dates.contains(&date.to_string()) {
                            let mut unique_playback = BTreeSet::new();
                            for audio in &s.audio {
                                let kind = if audio.attribution == "domain" {
                                    ActivityKind::Domain
                                } else {
                                    ActivityKind::App
                                };
                                let key = if kind == ActivityKind::Domain {
                                    audio.label.clone()
                                } else {
                                    audio.app_class.clone()
                                };
                                if kind == ActivityKind::App
                                    && crate::browser::is_browser_class(&key)
                                {
                                    continue;
                                }
                                if !unique_playback.insert((kind, key.clone())) {
                                    continue;
                                }
                                let entry =
                                    overlap.entry((s.app_class.clone(), kind, key)).or_default();
                                entry.0 += stop - a;
                                entry.1.insert(date.to_string());
                            }
                        }
                        a = stop;
                    }
                }
            }
        }
    }
    let mut source_totals = BTreeMap::<(ActivityKind, String), i64>::new();
    for ((_, kind, key), (seconds, _)) in &overlap {
        *source_totals.entry((*kind, key.clone())).or_default() += seconds;
    }
    let all_focus: i64 = blocks
        .iter()
        .filter(|b| {
            eligible_dates.contains(&b.date.to_string())
                && !crate::browser::is_browser_class(&b.app)
        })
        .map(|b| b.end - b.start)
        .sum();
    for ((foreground, kind, playback), (seconds, dates)) in overlap {
        let focus: i64 = blocks
            .iter()
            .filter(|b| b.app == foreground && eligible_dates.contains(&b.date.to_string()))
            .map(|b| b.end - b.start)
            .sum();
        if seconds < 3600 || dates.len() < 4 || focus <= 0 || seconds as f64 / (focus as f64) < 0.4
        {
            reject(q, "overlap_support");
            let reason = if seconds < 3600 {
                "less_than_one_hour_verified_overlap"
            } else if dates.len() < 4 {
                "fewer_than_4_verified_overlap_days"
            } else {
                "overlap_fraction_below_40_percent"
            };
            *q.abstentions_by_family
                .entry("verified-playback-companion".into())
                .or_default()
                .entry(reason.into())
                .or_default() += 1;
            continue;
        }
        let base_rate = source_totals[&(kind, playback.clone())] as f64 / all_focus.max(1) as f64;
        let lift = (seconds as f64 / focus as f64) / base_rate;
        let name = if kind == ActivityKind::Domain {
            playback.clone()
        } else {
            label(&playback)
        };
        out.push(candidate("verified-playback-companion",vec![subject(ActivityKind::App,&foreground,SubjectRole::Foreground),subject(kind,&playback,SubjectRole::Playback)],format!("{name} played alongside {}",label(&foreground)),format!("Independent playback overlapped recorded focus on {} observed days.",dates.len()),0.0,seconds as f64,"seconds",0.72,dates.into_iter().collect(),vec![],json!({"overlap_seconds":seconds,"foreground_seconds":focus,"overlap_fraction":seconds as f64/focus as f64,"playback_base_fraction":base_rate,"lift":lift,"eligible_observed_days":eligible_dates.len(),"media_availability":"positive observations only; historical absence is not silence","minimum_day_coverage_percent":90})));
    }
    Ok(())
}
pub(super) fn detect(
    r: &explore::DailyReport,
    context: &AnalysisContext,
    playback: &MultitaskingReport,
    config: &Config,
) -> Result<(Vec<Candidate>, Quality)> {
    crate::analysis_control::checkpoint()?;
    let mut out = vec![];
    let mut quality = Quality::default();
    let policies: BTreeSet<_> = r
        .provenance
        .focus_policy
        .versions
        .iter()
        .map(|p| p.version.clone())
        .collect();
    if policies.len() > 1 {
        for f in FAMILIES {
            quality
                .abstentions_by_family
                .entry(f.into())
                .or_default()
                .insert("tracking_policy_boundary".into(), 1);
        }
        return Ok((out, quality));
    }
    for f in FAMILIES {
        let reasons = quality.abstentions_by_family.entry(f.into()).or_default();
        let halves: Vec<_> = r
            .days
            .chunks(14)
            .map(|ds| ds.iter().filter(|d| eligible(d, ActivityKind::App)).count())
            .collect();
        let eligible_count = halves.iter().sum::<usize>();
        if [
            "emerging-interest",
            "growing-interest",
            "frequent-interest",
            "fading-interest",
        ]
        .contains(&f)
        {
            if halves[0] < 10 {
                reasons.insert(
                    "baseline_high_coverage_days_missing_from_minimum_10".into(),
                    10 - halves[0],
                );
            }
            if halves[1] < 10 {
                reasons.insert(
                    "recent_high_coverage_days_missing_from_minimum_10".into(),
                    10 - halves[1],
                );
            }
        } else if eligible_count < 20 {
            reasons.insert(
                "insufficient_high_coverage_foreground_days".into(),
                28 - eligible_count,
            );
        }
        if f == "returning-interest" {
            let missing = r.days[7..21]
                .iter()
                .filter(|d| !eligible(d, ActivityKind::App))
                .count();
            if missing > 0 {
                reasons.insert(
                    "quiet_weeks_have_unknown_or_ineligible_days".into(),
                    missing,
                );
            }
        }
        if [
            "emerging-interest",
            "growing-interest",
            "frequent-interest",
            "fading-interest",
            "returning-interest",
        ]
        .contains(&f)
        {
            for d in &r.days {
                if eligible(d, ActivityKind::Domain) {
                    continue;
                }
                let reason = if d.capabilities.browser_domains.schema_support
                    == Availability::NotSupportedHistorically
                {
                    "domain_not_supported_historically_days_apps_still_evaluated"
                } else {
                    match d.capabilities.browser_domains.state {
                        Availability::Disabled => "domain_disabled_days_apps_still_evaluated",
                        Availability::Unknown | Availability::NotObserved => {
                            "domain_unknown_days_apps_still_evaluated"
                        }
                        _ => "domain_partial_or_unattributed_days_apps_still_evaluated",
                    }
                };
                *reasons.entry(reason.into()).or_default() += 1;
            }
        }
        if f == "verified-playback-companion" && playback.total_seconds == 0 {
            reasons.insert(
                "no_verified_playback_overlap_unknown_is_not_silence".into(),
                1,
            );
        }
    }
    interests(r, &mut quality, &mut out);
    crate::analysis_control::checkpoint()?;
    exceptions(r, &mut quality, &mut out)?;
    crate::analysis_control::checkpoint()?;
    relationships_and_routines(r, context, playback, config, &mut quality, &mut out)?;
    for f in FAMILIES {
        if !out.iter().any(|c| c.family == f) {
            quality
                .abstentions_by_family
                .entry(f.into())
                .or_default()
                .insert(
                    "no_candidate_meets_family_coverage_recurrence_and_significance_gates".into(),
                    1,
                );
        }
    }
    Ok((out, quality))
}
