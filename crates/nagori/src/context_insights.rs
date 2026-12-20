//! Observation-backed context, kept descriptive rather than a productivity score.
use crate::{
    activity::{AnalysisContext, midnight, subtract_windows},
    analytics,
    config::Config,
    identity,
    insights::{
        Insight, InsightCategory, InsightConfidence, InsightEvidence, InsightKind, InsightSupport,
        InsightTone, TrendComparison,
    },
    multitasking::MultitaskingReport,
};
use anyhow::Result;
use jiff::civil::Date;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub(crate) struct Block {
    pub(crate) app: String,
    pub(crate) start: i64,
    pub(crate) end: i64,
    pub(crate) date: Date,
}

fn median(mut values: Vec<i64>) -> i64 {
    values.sort_unstable();
    analytics::median(&values)
}

// Intersect with observation and subtract pauses before constructing stretches.
// Audio changes and window-title changes never create artificial app switches.
pub(crate) fn blocks(context: &AnalysisContext, from: i64, to: i64) -> Result<Vec<Block>> {
    let mut out: Vec<Block> = Vec::new();
    for interval in &context.focus {
        let a = interval.started_at.max(from);
        let b = interval.ended_at.min(to);
        if b <= a {
            continue;
        }
        let first = context
            .observation
            .windows
            .partition_point(|(_, end)| *end <= a);
        for &(x, y) in &context.observation.windows[first..] {
            if x >= b {
                break;
            }
            let x = x.max(a);
            let y = y.min(b);
            let gap = context.pauses.windows.partition_point(|(_, end)| *end <= x);
            for (mut start, end) in subtract_windows(&[(x, y)], &context.pauses.windows[gap..]) {
                while start < end {
                    let date = crate::clock::local_at(start).unwrap().date();
                    let stop = end.min(midnight(date + jiff::Span::new().days(1))?);
                    let app = identity::canonical_app_class(&interval.app_class);
                    if let Some(last) = out.last_mut()
                        && last.app == app
                        && last.end == start
                        && last.date == date
                    {
                        last.end = stop;
                    } else {
                        out.push(Block {
                            app,
                            start,
                            end: stop,
                            date,
                        });
                    }
                    start = stop;
                }
            }
        }
    }
    Ok(out)
}

fn evidence(points: usize, minimum: usize, seconds: i64) -> InsightEvidence {
    InsightEvidence {
        data_points: points,
        minimum_data_points: minimum,
        observed_focus_seconds: seconds,
        observed_open_seconds: 0,
    }
}

pub(crate) fn history(
    context: &AnalysisContext,
    config: &Config,
    cutoff: Date,
    selector: Option<(&str, &str)>,
) -> Result<Vec<Insight>> {
    // App transitions cannot be inferred from website totals or browser titles.
    if selector.is_some_and(|(kind, _)| kind != "app") {
        return Ok(Vec::new());
    }
    let from = cutoff - jiff::Span::new().days(35);
    let blocks = blocks(context, midnight(from)?, midnight(cutoff)?)?;
    let mut out = Vec::new();
    if let Some(trend) = stretch_trend(context, config, &blocks, cutoff, selector)? {
        out.push(trend);
    }
    if let Some(handoff) = handoff(config, &blocks, cutoff, selector) {
        out.push(handoff);
    }
    out.extend(change_patterns(context, config, &blocks, cutoff, selector)?);
    if let Some(item) = return_loops(config, &blocks, selector) {
        out.push(item);
    }
    Ok(out)
}

fn stretch_trend(
    context: &AnalysisContext,
    config: &Config,
    blocks: &[Block],
    cutoff: Date,
    selector: Option<(&str, &str)>,
) -> Result<Option<Insight>> {
    let mut days = BTreeMap::<Date, Vec<&Block>>::new();
    for b in blocks {
        if selector.is_none_or(|(_, key)| key == b.app) {
            days.entry(b.date).or_default().push(b);
        }
    }
    let mut samples = BTreeMap::new();
    for (date, list) in days {
        let total: i64 = list.iter().map(|b| b.end - b.start).sum();
        if list.len() < 5
            || total < 1800
            || context
                .observation
                .covered(midnight(date)?, midnight(date + jiff::Span::new().days(1))?)
                < 4 * 3600
            || !context
                .observation
                .eligible(list[0].start, list.last().unwrap().end)
        {
            continue;
        }
        samples.insert(date, median(list.iter().map(|b| b.end - b.start).collect()));
    }
    let recent_start = cutoff - jiff::Span::new().days(7);
    let mut pairs = Vec::new();
    let mut baseline_dates = BTreeSet::new();
    let mut noise = Vec::new();
    for (&date, &value) in samples.range(recent_start..) {
        let baseline: Vec<_> = samples
            .range(..recent_start)
            .filter(|(d, _)| d.weekday() == date.weekday())
            .collect();
        if baseline.len() < 2 {
            continue;
        }
        let expected = median(baseline.iter().map(|(_, n)| **n).collect());
        noise.extend(baseline.iter().map(|(_, n)| (**n - expected).abs()));
        baseline_dates.extend(baseline.iter().map(|(d, _)| d.to_string()));
        pairs.push((date, value, expected));
    }
    if pairs.len() < 4 || baseline_dates.len() < 8 {
        return Ok(None);
    }
    let current = median(pairs.iter().map(|(_, n, _)| *n).collect());
    let baseline = median(pairs.iter().map(|(_, _, n)| *n).collect());
    let delta = current - baseline;
    let threshold = 60.max(baseline / 4).max(median(noise).saturating_mul(2));
    let agreeing = pairs
        .iter()
        .filter(|(_, n, old)| (*n - *old).signum() == delta.signum())
        .count();
    if delta.abs() < threshold || delta == 0 || agreeing * 4 < pairs.len() * 3 {
        return Ok(None);
    }
    let direction = if delta > 0 { "longer" } else { "shorter" };
    let label = selector.map(|(_, key)| config.app_label(key, || identity::display_name(key)));
    let subject = label.as_deref().unwrap_or("Your app");
    let current_dates: Vec<_> = pairs.iter().map(|(d, _, _)| d.to_string()).collect();
    let comparison = TrendComparison {
        current_seconds: current,
        baseline_seconds: baseline,
        current_dates: current_dates.clone(),
        baseline_dates: baseline_dates.into_iter().collect(),
    };
    Ok(Some(Insight {
        kind: InsightKind::StretchTrend, category: InsightCategory::Patterns, tone: InsightTone::Info,
        title: format!("{subject} stretches have been {direction}"),
        value: format!("{} → {}", analytics::format_duration(baseline), analytics::format_duration(current)),
        explanation: format!("Across {} comparable days in the last week, the middle uninterrupted stretch was {}, versus {} on matching weekdays in the prior four weeks.", pairs.len(), analytics::format_duration(current), analytics::format_duration(baseline)),
        confidence: InsightConfidence::Medium,
        evidence: evidence(pairs.len() + comparison.baseline_dates.len(), 12, blocks.iter().filter(|b| selector.is_none_or(|(_, key)| key == b.app)).map(|b| b.end-b.start).sum()),
        supporting: InsightSupport {
            activity_kind: selector.map(|_| "app".into()), activity_key: selector.map(|(_, key)| key.into()), app_label: label,
            period_start_date: Some((cutoff - jiff::Span::new().days(35)).to_string()), period_end_date: Some((cutoff - jiff::Span::new().days(1)).to_string()),
            matching_dates: Some(current_dates), comparison: Some(comparison),
            method: Some("Completed local days only. Each day needs five stretches, 30 minutes of focused use, four hours of observation, and 90% coverage between its first and last recorded stretch. Recent days are matched to at least two earlier instances of the same weekday. At least four recent and eight earlier days must qualify. A change must reach one minute, 25% of the baseline and twice the baseline's median absolute deviation; at least 75% of paired days must agree. Pauses and missing observation break stretches.".into()),
            ..Default::default()
        },
    }))
}

fn handoff(
    config: &Config,
    blocks: &[Block],
    cutoff: Date,
    selector: Option<(&str, &str)>,
) -> Option<Insight> {
    let first = cutoff - jiff::Span::new().days(28);
    let mut pairs = BTreeMap::<(&str, &str), (usize, BTreeSet<Date>, i64)>::new();
    for adjacent in blocks.windows(2) {
        let (a, b) = (&adjacent[0], &adjacent[1]);
        if a.date < first
            || a.date != b.date
            || a.end != b.start
            || a.app == b.app
            || crate::browser::is_browser_class(&a.app)
            || crate::browser::is_browser_class(&b.app)
            || a.end - a.start < 30
            || b.end - b.start < 30
            || selector.is_some_and(|(_, key)| key != a.app && key != b.app)
        {
            continue;
        }
        let entry = pairs.entry((&a.app, &b.app)).or_default();
        entry.0 += 1;
        entry.1.insert(a.date);
        entry.2 += b.end - b.start;
    }
    let ((from, to), (count, days, seconds)) = pairs
        .into_iter()
        .filter(|(_, (count, days, _))| *count >= 6 && days.len() >= 3)
        .max_by(|a, b| {
            a.1.1
                .len()
                .cmp(&b.1.1.len())
                .then(a.1.0.cmp(&b.1.0))
                .then(b.0.cmp(&a.0))
        })?;
    let from_label = config.app_label(from, || identity::display_name(from));
    let to_label = config.app_label(to, || identity::display_name(to));
    Some(Insight {
        kind: InsightKind::AppHandoff, category: InsightCategory::Patterns, tone: InsightTone::Info,
        title: format!("From {from_label} to {to_label}"), value: format!("{count} transitions · {} days", days.len()),
        explanation: format!("You moved directly from {from_label} to {to_label} {count} times across {} recorded days in the last four weeks. Both stays lasted at least 30 seconds.", days.len()),
        confidence: if days.len() >= 7 { InsightConfidence::High } else { InsightConfidence::Medium },
        evidence: evidence(days.len(), 3, seconds),
        supporting: InsightSupport {
            activity_kind: Some("app".into()), activity_key: Some(to.into()), app_label: Some(to_label),
            occurrence_count: Some(count), matching_dates: Some(days.iter().map(ToString::to_string).collect()),
            period_start_date: Some(first.to_string()), period_end_date: Some((cutoff-jiff::Span::new().days(1)).to_string()),
            method: Some("Only directly adjacent, observed app stretches count. Each side must last at least 30 seconds. Pauses, observation gaps, midnight and same-app title changes do not count as handoffs. At least six transitions on three distinct completed days are required; only the strongest pair is shown.".into()),
            ..Default::default()
        },
    })
}

pub(crate) fn audio(
    report: &MultitaskingReport,
    focused: i64,
    config: &Config,
    start_date: Option<&str>,
    end_date: Option<&str>,
) -> Option<Insight> {
    let source = report.sources.first()?;
    if focused < 1800 || source.seconds < 600 || source.seconds * 2 < report.total_seconds {
        return None;
    }
    let domain = source.attribution == "domain";
    if !domain && crate::browser::is_browser_class(&source.app_class) {
        return None;
    }
    let label = if domain {
        source.label.clone()
    } else {
        config.app_label(&source.app_class, || source.label.clone())
    };
    let share = (source.seconds as f64 / focused as f64).clamp(0.0, 1.0);
    Some(Insight {
        kind: InsightKind::AudioCompanion, category: InsightCategory::Patterns, tone: InsightTone::Info,
        title: format!("{label}, in the background"), value: format!("{} · {:.0}% of focused time", analytics::format_duration(source.seconds), share*100.0),
        explanation: format!("{label} played in the background for {} while you used other apps in this period. That playback overlaps your focused time.", analytics::format_duration(source.seconds)),
        confidence: InsightConfidence::Medium,
        evidence: evidence(report.daily.len(), 1, focused),
        supporting: InsightSupport {
            activity_kind: Some(if domain { "domain" } else { "app" }.into()),
            activity_key: Some(if domain { source.label.clone() } else { source.app_class.clone() }), app_label: Some(label),
            focused_seconds: Some(focused), total_seconds: Some(source.seconds), share: Some(share),
            period_start_date: start_date.map(str::to_owned), period_end_date: end_date.map(str::to_owned),
            method: Some("A description of this report period, not a long-term habit. Requires 30 minutes of focused activity and at least ten minutes from one source covering half of recorded audio overlap. Simultaneous streams from that source are unioned. Audio comes from live playback snapshots and, when enabled, audible website domains. Missing audio history is never interpreted as silence.".into()),
            ..Default::default()
        },
    })
}

// Compare complete, observable pairs exactly one week apart. All components
// use the same cohort, so their signed deltas reconcile with the total.
/// Replace browser containers with their recorded foreground domains, once.
/// Unknown browser time remains a neutral residual so components still reconcile.
fn contribution_sums(
    context: &AnalysisContext,
    blocks: &[Block],
    pairs: &[(Date, Date)],
) -> Option<BTreeMap<String, [i64; 2]>> {
    let mut domains = BTreeMap::<String, Vec<(i64, i64, String)>>::new();
    for (browser, interval) in &context.domains {
        if interval.app_class.trim().is_empty() {
            continue;
        }
        domains
            .entry(identity::canonical_app_class(browser))
            .or_default()
            .push((
                interval.started_at,
                interval.ended_at,
                interval.app_class.clone(),
            ));
    }
    for intervals in domains.values_mut() {
        intervals.sort_by_key(|i| i.0);
        let mut cursor = i64::MIN;
        intervals.retain_mut(|i| {
            i.0 = i.0.max(cursor);
            if i.1 <= i.0 {
                return false;
            }
            cursor = i.1;
            true
        });
    }
    let mut sums = BTreeMap::<String, [i64; 2]>::new();
    let mut coverage = BTreeMap::<Date, [i64; 2]>::new();
    for block in blocks {
        for side in 0..2 {
            if !pairs
                .iter()
                .any(|p| block.date == if side == 0 { p.0 } else { p.1 })
            {
                continue;
            }
            if !crate::browser::is_browser_class(&block.app) {
                sums.entry(block.app.clone()).or_default()[side] += block.end - block.start;
                continue;
            }
            // Foreground is exclusive. Clip overlapping/malformed domain rows
            // to a monotonic cursor rather than double-counting browser time.
            let mut cursor = block.start;
            let mut captured = 0;
            if let Some(intervals) = domains.get(&block.app) {
                let first = intervals.partition_point(|i| i.1 <= block.start);
                for (start, end, domain) in &intervals[first..] {
                    if *start >= block.end {
                        break;
                    }
                    let a = (*start).max(cursor);
                    let b = (*end).min(block.end);
                    if b <= a {
                        continue;
                    }
                    sums.entry("unattributed-browsing".into()).or_default()[side] += a - cursor;
                    sums.entry(format!("domain:{domain}")).or_default()[side] += b - a;
                    captured += b - a;
                    cursor = b;
                }
            }
            sums.entry("unattributed-browsing".into()).or_default()[side] += block.end - cursor;
            let day = coverage.entry(block.date).or_default();
            day[0] += captured;
            day[1] += block.end - block.start;
        }
    }
    sums.retain(|_, seconds| seconds[0] > 0 || seconds[1] > 0);
    // Each compared day needs attributable browsing; missing capture is not
    // evidence that a website went unused.
    coverage
        .values()
        .all(|c| c[0] * 100 >= c[1] * 90)
        .then_some(sums)
}

fn change_patterns(
    context: &AnalysisContext,
    config: &Config,
    blocks: &[Block],
    cutoff: Date,
    selector: Option<(&str, &str)>,
) -> Result<Vec<Insight>> {
    let mut pairs = Vec::new();
    for n in 1..=7 {
        let recent = cutoff - jiff::Span::new().days(n);
        let previous = recent - jiff::Span::new().days(7);
        if [recent, previous].iter().all(|d| {
            let a = midnight(*d).unwrap();
            let b = midnight(*d + jiff::Span::new().days(1)).unwrap();
            context.observation.eligible(a, b)
        }) {
            pairs.push((recent, previous));
        }
    }
    if pairs.len() < 4 {
        return Ok(vec![]);
    }
    let clock_shift = schedule_shift(blocks, &pairs, config, selector);
    let mut sums = BTreeMap::<String, [i64; 2]>::new();
    let mut counts = BTreeMap::<String, [usize; 2]>::new();
    for block in blocks {
        if selector.is_some_and(|(_, key)| key != block.app) {
            continue;
        }
        for side in 0..2 {
            if pairs
                .iter()
                .any(|p| block.date == if side == 0 { p.0 } else { p.1 })
            {
                sums.entry(block.app.clone()).or_default()[side] += block.end - block.start;
                // Completed uninterrupted stays only, no fragments clipped by
                // midnight, a pause, report cutoff, or observation loss.
                if block.start > midnight(block.date)?
                    && block.end < midnight(block.date + jiff::Span::new().days(1))?
                    && context.observation.covered(block.start - 1, block.end + 1)
                        == block.end - block.start + 2
                    && context.pauses.covered(block.start - 1, block.end + 1) == 0
                {
                    counts.entry(block.app.clone()).or_default()[side] += 1;
                }
            }
        }
    }
    let current_dates: Vec<_> = pairs.iter().rev().map(|p| p.0.to_string()).collect();
    let baseline_dates: Vec<_> = pairs.iter().rev().map(|p| p.1.to_string()).collect();
    let current: i64 = sums.values().map(|v| v[0]).sum();
    let baseline: i64 = sums.values().map(|v| v[1]).sum();
    let comparison = TrendComparison {
        current_seconds: current,
        baseline_seconds: baseline,
        current_dates: current_dates.clone(),
        baseline_dates: baseline_dates.clone(),
    };
    let support = InsightSupport {
        comparison: Some(comparison), period_start_date: current_dates.first().cloned(), period_end_date: current_dates.last().cloned(),
        method: Some("Sums over at least four pairs of completed local days, exactly seven days apart. Both days require at least 90% observation; each compared day also needs at least 90% website attribution of any browser time. Contributions use the same dates and reconcile to the total. Recorded websites replace their browser time; unknown browser time is an unattributed residual. Website time and background audio are never added on top of app time. This describes a change, not its cause.".into()),
        ..Default::default()
    };
    let mut out = Vec::new();
    out.extend(clock_shift);
    let delta = current - baseline;
    if selector.is_none()
        && delta.abs() >= 1800
        && delta.abs() * 100 >= baseline.max(1) * 15
        && let Some(driver_sums) = contribution_sums(context, blocks, &pairs)
    {
        let mut contributions: Vec<_> = driver_sums
            .iter()
            .map(|(app, seconds)| crate::insights::ChangeContribution {
                app_class: app.clone(),
                label: if let Some(domain) = app.strip_prefix("domain:") {
                    domain.into()
                } else if app == "unattributed-browsing" {
                    "Unattributed browsing".into()
                } else {
                    config.app_label(app, || identity::display_name(app))
                },
                current_seconds: seconds[0],
                baseline_seconds: seconds[1],
                delta_seconds: seconds[0] - seconds[1],
            })
            .collect();
        contributions.sort_by_key(|c| {
            (
                std::cmp::Reverse(c.delta_seconds.abs()),
                c.app_class.clone(),
            )
        });
        let lead = &contributions[0];
        out.push(Insight {
            kind: InsightKind::ChangeDrivers, category: InsightCategory::Patterns, tone: InsightTone::Info,
            title: "What's behind the change".into(), value: format!("{} {}", analytics::format_duration(delta.abs()), if delta > 0 { "more" } else { "less" }),
            explanation: format!("Across {} comparable days, {} changed by {} {}. Open the breakdown to see each app or website contribution.", pairs.len(), lead.label, analytics::format_duration(lead.delta_seconds.abs()), if lead.delta_seconds > 0 { "more" } else { "less" }),
            confidence: InsightConfidence::Medium, evidence: evidence(pairs.len() * 2, 8, current),
            supporting: InsightSupport { contributions, delta_seconds: Some(delta), ..support.clone() },
        });
    }
    for (app, count) in counts {
        if crate::browser::is_browser_class(&app) {
            continue;
        }
        if count[0] < 8 || count[1] < 8 {
            continue;
        }
        let difference = count[0] as i64 - count[1] as i64;
        if difference.abs() < 5 || difference.abs() * 100 < count[1] as i64 * 30 {
            continue;
        }
        let label = config.app_label(&app, || identity::display_name(&app));
        let seconds = sums[&app];
        out.push(Insight {
            kind: InsightKind::VisitFrequency, category: InsightCategory::Apps, tone: InsightTone::Info,
            title: format!("More or fewer stops in {label}"), value: format!("{} → {} stays", count[1], count[0]),
            explanation: format!("Across {} matched days, completed uninterrupted stays changed from {} to {}. Recorded time changed from {} to {}. A stay is not necessarily a separate task.", pairs.len(), count[1], count[0], analytics::format_duration(seconds[1]), analytics::format_duration(seconds[0])),
            confidence: InsightConfidence::Medium, evidence: evidence(pairs.len() * 2, 8, seconds[0]),
            supporting: InsightSupport { activity_kind: Some("app".into()), activity_key: Some(app.clone()), app_class: Some(app), app_label: Some(label), occurrence_count: Some(count[0]), eligible_count: Some(pairs.len()), comparison: Some(TrendComparison { current_seconds: seconds[0], baseline_seconds: seconds[1], current_dates: current_dates.clone(), baseline_dates: baseline_dates.clone() }),
                method: Some("Matched completed days with at least 90% observation. Counts exclude stays touching midnight, observation boundaries, or pauses. Time includes all recorded app stretches on those dates. A 30% and five-stay change is required; this is descriptive, not a sustained-trend test.".into()), ..support.clone() },
        });
    }
    Ok(out)
}

fn return_loops(
    config: &Config,
    blocks: &[Block],
    selector: Option<(&str, &str)>,
) -> Option<Insight> {
    let mut loops = BTreeMap::<(String, String), Vec<&Block>>::new();
    for triple in blocks.windows(3) {
        let (a, b, c) = (&triple[0], &triple[1], &triple[2]);
        if a.app == c.app
            && a.app != b.app
            && !crate::browser::is_browser_class(&a.app)
            && !crate::browser::is_browser_class(&b.app)
            && a.end == b.start
            && b.end == c.start
            && a.date == c.date
            && a.end - a.start >= 60
            && c.end - c.start >= 60
            && (30..=300).contains(&(b.end - b.start))
            && selector.is_none_or(|(_, key)| key == a.app || key == b.app)
        {
            loops
                .entry((a.app.clone(), b.app.clone()))
                .or_default()
                .push(b);
        }
    }
    let ((a, b), visits) = loops
        .into_iter()
        .filter(|(_, v)| {
            v.len() >= 6 && v.iter().map(|b| b.date).collect::<BTreeSet<_>>().len() >= 3
        })
        .max_by_key(|(_, v)| v.len())?;
    let dates: Vec<_> = visits
        .iter()
        .map(|b| b.date.to_string())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Some(Insight {
        kind: InsightKind::ReturnLoop, category: InsightCategory::Patterns, tone: InsightTone::Info,
        title: "A familiar round trip".into(), value: format!("{} → {} → {}", config.app_label(&a, || identity::display_name(&a)), config.app_label(&b, || identity::display_name(&b)), config.app_label(&a, || identity::display_name(&a))),
        explanation: format!("This sequence appeared {} times across {} days: at least a minute in the first app, 30 seconds to five minutes in the second, then at least a minute back. These may be useful parts of the same activity.", visits.len(), dates.len()),
        confidence: InsightConfidence::Medium, evidence: evidence(dates.len(), 3, visits.iter().map(|b| b.end-b.start).sum()),
        supporting: InsightSupport { activity_kind: Some("app".into()), activity_key: Some(a.clone()), app_class: Some(a.clone()), app_label: Some(config.app_label(&a, || identity::display_name(&a))), occurrence_count: Some(visits.len()), period_start_date: dates.first().cloned(), period_end_date: dates.last().cloned(), matching_dates: Some(dates), method: Some("Repeated directly adjacent A–B–A sequences over the last 35 completed days. Pauses, midnight and missing observation break the sequence. Counts describe repetition, not distraction or statistical surprise.".into()), ..Default::default() },
    })
}

fn schedule_shift(
    blocks: &[Block],
    pairs: &[(Date, Date)],
    config: &Config,
    selector: Option<(&str, &str)>,
) -> Option<Insight> {
    // Weighted circular center respects activity around midnight. A diffuse or
    // bimodal day has no meaningful single center and is excluded.
    let center = |date: Date| -> Option<i64> {
        let (mut x, mut y, mut seconds) = (0.0, 0.0, 0i64);
        for b in blocks
            .iter()
            .filter(|b| b.date == date && selector.is_none_or(|(_, key)| key == b.app))
        {
            let mut at = b.start;
            while at < b.end {
                let stop = (at + 300).min(b.end);
                let t = crate::clock::local_at(at + (stop - at) / 2)?;
                let angle = (f64::from(t.hour()) * 3600.0
                    + f64::from(t.minute()) * 60.0
                    + f64::from(t.second()))
                    / 86400.0
                    * std::f64::consts::TAU;
                x += angle.cos() * (stop - at) as f64;
                y += angle.sin() * (stop - at) as f64;
                seconds += stop - at;
                at = stop;
            }
        }
        if seconds < 1800 || x.hypot(y) / (seconds as f64) < 0.5 {
            return None;
        }
        Some(
            (y.atan2(x).rem_euclid(std::f64::consts::TAU) / std::f64::consts::TAU * 86400.0).round()
                as i64,
        )
    };
    let comparisons: Vec<_> = pairs
        .iter()
        .filter_map(|&(a, b)| {
            Some((
                a,
                b,
                (center(a)? - center(b)? + 43200).rem_euclid(86400) - 43200,
            ))
        })
        .collect();
    if comparisons.len() < 4 {
        return None;
    }
    let delta = median(comparisons.iter().map(|p| p.2).collect());
    let noise = median(comparisons.iter().map(|p| (p.2 - delta).abs()).collect());
    let agreeing = comparisons
        .iter()
        .filter(|p| p.2.signum() == delta.signum())
        .count();
    if delta.abs() < 1800.max(noise * 2) || agreeing * 4 < comparisons.len() * 3 {
        return None;
    }
    let label = selector.map(|(_, key)| config.app_label(key, || identity::display_name(key)));
    Some(Insight {
        kind: InsightKind::ScheduleShift, category: InsightCategory::Patterns, tone: InsightTone::Info,
        title: label.as_ref().map_or("Your activity shifted on the clock".into(), |label| format!("{label} shifted on the clock")),
        value: format!("{} {}", analytics::format_duration(delta.abs()), if delta > 0 { "later" } else { "earlier" }),
        explanation: format!("The center of recorded activity moved {} on {} comparable weekdays. This describes when computer activity happened, not sleep or attention.", if delta > 0 { "later" } else { "earlier" }, comparisons.len()),
        confidence: InsightConfidence::Medium, evidence: evidence(comparisons.len() * 2, 8, 0),
        supporting: InsightSupport { activity_kind: selector.map(|_| "app".into()), activity_key: selector.map(|(_, key)| key.into()), app_label: label,
            matching_dates: Some(comparisons.iter().map(|p| p.0.to_string()).collect()),
            period_start_date: pairs.iter().map(|p| p.0).min().map(|d| d.to_string()), period_end_date: pairs.iter().map(|p| p.0).max().map(|d| d.to_string()),
            delta_seconds: Some(delta), method: Some("Circular time-of-day centers weighted by foreground duration, on completed days with 90% observation, paired seven days apart. Each day needs 30 minutes of use and circular concentration of at least 0.5. Four pairs, 75% directional agreement, a 30-minute change and twice the median absolute deviation are required. Circular differences take the shorter direction across midnight. These heuristic thresholds are not a significance test.".into()), ..Default::default() },
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn website_contributions_replace_browser_time_and_reconcile_unknown_and_overlap() {
        let (mut context, cutoff) = fixture(1200);
        for interval in &mut context.focus {
            if interval.app_class == "browser" {
                interval.app_class = "zen".into();
                // Two overlapping sources, plus missing capture at the end.
                for (offset, duration, domain) in [
                    (0, 300, "docs.example"),
                    (
                        200,
                        interval.ended_at - interval.started_at - 210,
                        "chat.example",
                    ),
                ] {
                    context.domains.push((
                        "zen-bin".into(),
                        TimelineInterval {
                            kind: IntervalKind::Focused,
                            app_class: domain.into(),
                            started_at: interval.started_at + offset,
                            ended_at: interval.started_at + offset + duration,
                        },
                    ));
                }
            }
        }
        let recorded = blocks(&context, context.scan_start, midnight(cutoff).unwrap()).unwrap();
        let findings =
            change_patterns(&context, &Config::default(), &recorded, cutoff, None).unwrap();
        let change = findings
            .iter()
            .find(|i| i.kind == InsightKind::ChangeDrivers)
            .unwrap();
        let contributions = &change.supporting.contributions;
        assert!(
            contributions
                .iter()
                .any(|c| c.app_class == "domain:docs.example")
        );
        assert!(
            contributions
                .iter()
                .any(|c| c.app_class == "unattributed-browsing")
        );
        assert!(
            !contributions
                .iter()
                .any(|c| crate::browser::is_browser_class(&c.app_class))
        );
        let comparison = change.supporting.comparison.as_ref().unwrap();
        assert_eq!(
            contributions.iter().map(|c| c.current_seconds).sum::<i64>(),
            comparison.current_seconds
        );
        assert_eq!(
            contributions
                .iter()
                .map(|c| c.baseline_seconds)
                .sum::<i64>(),
            comparison.baseline_seconds
        );
        assert_eq!(
            contributions.iter().map(|c| c.delta_seconds).sum::<i64>(),
            change.supporting.delta_seconds.unwrap()
        );
        assert!(handoff(&Config::default(), &recorded, cutoff, None).is_none());
        context
            .domains
            .retain(|(_, i)| i.started_at >= midnight(cutoff - jiff::Span::new().days(7)).unwrap());
        assert!(
            change_patterns(&context, &Config::default(), &recorded, cutoff, None)
                .unwrap()
                .iter()
                .all(|i| i.kind != InsightKind::ChangeDrivers)
        );
    }
    use super::*;
    use crate::{
        activity::Coverage,
        multitasking::{MultitaskingDay, MultitaskingSource},
        storage::{IntervalKind, TimelineInterval},
    };

    #[test]
    fn changes_reconcile_and_unknown_days_cannot_create_a_decline() {
        let (mut context, cutoff) = fixture(1200);
        let history = blocks(&context, context.scan_start, midnight(cutoff).unwrap()).unwrap();
        let findings =
            change_patterns(&context, &Config::default(), &history, cutoff, None).unwrap();
        let change = findings
            .iter()
            .find(|i| i.kind == InsightKind::ChangeDrivers)
            .unwrap();
        assert_eq!(
            change
                .supporting
                .contributions
                .iter()
                .map(|c| c.delta_seconds)
                .sum::<i64>(),
            change.supporting.delta_seconds.unwrap()
        );
        let comparison = change.supporting.comparison.as_ref().unwrap();
        assert_eq!(comparison.current_dates.len(), 7);
        assert!(
            comparison
                .baseline_dates
                .iter()
                .all(|d| d < &comparison.current_dates[0])
        );
        context.observation = Coverage::new(vec![(
            midnight(cutoff - jiff::Span::new().days(3)).unwrap(),
            midnight(cutoff).unwrap(),
        )]);
        assert!(
            change_patterns(&context, &Config::default(), &history, cutoff, None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn return_loops_require_repeated_days_and_never_bridge_gaps() {
        let date = Date::new(2026, 9, 1).unwrap();
        let mut items = Vec::new();
        for n in 0..3 {
            let d = date + jiff::Span::new().days(n);
            let start = midnight(d).unwrap() + 36000;
            for offset in [0, 3600] {
                for (app, a, b) in [
                    ("editor", 0, 600),
                    ("chat", 600, 660),
                    ("editor", 660, 1260),
                ] {
                    items.push(Block {
                        app: app.into(),
                        start: start + offset + a,
                        end: start + offset + b,
                        date: d,
                    });
                }
            }
        }
        assert!(return_loops(&Config::default(), &items, None).is_some());
        for item in items.iter_mut().filter(|b| b.app == "chat") {
            item.start += 1;
        }
        assert!(return_loops(&Config::default(), &items, None).is_none());
    }

    #[test]
    fn clock_shift_requires_consistent_matched_days() {
        let (mut context, cutoff) = fixture(600);
        for i in &mut context.focus {
            if i.started_at >= midnight(cutoff - jiff::Span::new().days(7)).unwrap() {
                i.started_at += 3600;
                i.ended_at += 3600;
            }
        }
        let history = blocks(&context, context.scan_start, midnight(cutoff).unwrap()).unwrap();
        let findings =
            change_patterns(&context, &Config::default(), &history, cutoff, None).unwrap();
        let shift = findings
            .iter()
            .find(|i| i.kind == InsightKind::ScheduleShift)
            .unwrap();
        assert_eq!(shift.supporting.delta_seconds, Some(3600));
    }

    fn fixture(recent: i64) -> (AnalysisContext, Date) {
        let cutoff = Date::new(2026, 9, 21).unwrap();
        let mut context = AnalysisContext {
            metadata: vec![],
            focus: vec![],
            domains: vec![],
            observation: Coverage::new(vec![(
                midnight(cutoff - jiff::Span::new().days(35)).unwrap(),
                midnight(cutoff).unwrap(),
            )]),
            domain_observation: Coverage::new(vec![]),
            pauses: Coverage::new(vec![]),
            scan_start: midnight(cutoff - jiff::Span::new().days(35)).unwrap(),
        };
        for n in 0..35 {
            let date = cutoff - jiff::Span::new().days(35 - n);
            let duration = if n >= 28 { recent } else { 600 };
            let mut at = midnight(date).unwrap() + 9 * 3600;
            for i in 0..12 {
                context.focus.push(TimelineInterval {
                    kind: IntervalKind::Focused,
                    app_class: if i % 2 == 0 { "editor" } else { "browser" }.into(),
                    started_at: at,
                    ended_at: at + duration,
                });
                at += duration;
            }
        }
        (context, cutoff)
    }
    fn trend(context: &AnalysisContext, cutoff: Date) -> Option<Insight> {
        history(context, &Config::default(), cutoff, None)
            .unwrap()
            .into_iter()
            .find(|i| i.kind == InsightKind::StretchTrend)
    }
    #[test]
    fn matched_weekday_change_has_inspectable_before_after_evidence() {
        let (context, cutoff) = fixture(1200);
        let finding = trend(&context, cutoff).unwrap();
        let comparison = finding.supporting.comparison.unwrap();
        assert_eq!(comparison.current_seconds, 1200);
        assert_eq!(comparison.baseline_seconds, 600);
        assert_eq!(comparison.current_dates.len(), 7);
        assert_eq!(comparison.baseline_dates.len(), 28);
        assert_eq!(finding.tone, InsightTone::Info);
        assert!(finding.supporting.method.unwrap().contains("90%"));
        let selected = history(
            &context,
            &Config::default(),
            cutoff,
            Some(("app", "editor")),
        )
        .unwrap();
        assert!(selected.iter().any(|i| i.kind == InsightKind::StretchTrend
            && i.supporting.activity_key.as_deref() == Some("editor")));
        assert!(
            history(
                &context,
                &Config::default(),
                cutoff,
                Some(("domain", "example.com"))
            )
            .unwrap()
            .is_empty()
        );
    }
    #[test]
    fn missing_tracking_pauses_and_thin_history_do_not_make_a_trend() {
        let (mut context, cutoff) = fixture(1200);
        let recent = midnight(cutoff - jiff::Span::new().days(7)).unwrap();
        context.focus.retain(|i| {
            i.started_at < recent
                || i.started_at >= midnight(cutoff - jiff::Span::new().days(3)).unwrap()
        });
        assert!(trend(&context, cutoff).is_none());
        let (mut context, cutoff) = fixture(1200);
        context.observation = Coverage::new(vec![]);
        assert!(
            history(&context, &Config::default(), cutoff, None)
                .unwrap()
                .is_empty()
        );
        let (mut context, cutoff) = fixture(1200);
        context.pauses = Coverage::new(context.observation.windows.clone());
        assert!(
            history(&context, &Config::default(), cutoff, None)
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn one_unusual_day_does_not_become_a_change() {
        let (mut context, cutoff) = fixture(600);
        let day = midnight(cutoff - jiff::Span::new().days(1)).unwrap();
        for i in &mut context.focus {
            if i.started_at >= day {
                i.started_at = day + (i.started_at - day) * 2;
                i.ended_at = day + (i.ended_at - day) * 2;
            }
        }
        assert!(trend(&context, cutoff).is_none());
    }
    #[test]
    fn inconsistent_recent_days_and_noisy_baselines_are_suppressed() {
        let (mut context, cutoff) = fixture(1200);
        for i in &mut context.focus {
            let date = crate::clock::local_at(i.started_at).unwrap().date();
            let anchor = midnight(date).unwrap() + 9 * 3600;
            if date >= cutoff - jiff::Span::new().days(4) {
                i.started_at = anchor + (i.started_at - anchor) / 4;
                i.ended_at = anchor + (i.ended_at - anchor) / 4;
            }
        }
        assert!(trend(&context, cutoff).is_none());
        let (mut context, cutoff) = fixture(1200);
        for i in &mut context.focus {
            let date = crate::clock::local_at(i.started_at).unwrap().date();
            let n = (date - (cutoff - jiff::Span::new().days(35))).get_days();
            if n < 28 {
                let seconds = [300, 900, 2100, 600][n as usize / 7];
                let anchor = midnight(date).unwrap() + 9 * 3600;
                i.started_at = anchor + (i.started_at - anchor) * seconds / 600;
                i.ended_at = anchor + (i.ended_at - anchor) * seconds / 600;
            }
        }
        assert!(trend(&context, cutoff).is_none());
    }
    #[test]
    fn handoffs_need_repetition_across_days_and_do_not_bridge_gaps() {
        let (mut context, cutoff) = fixture(600);
        let output = history(&context, &Config::default(), cutoff, None).unwrap();
        let finding = output
            .iter()
            .find(|i| i.kind == InsightKind::AppHandoff)
            .unwrap();
        assert_eq!(
            finding.supporting.matching_dates.as_ref().unwrap().len(),
            28
        );
        assert!(finding.supporting.occurrence_count.unwrap() >= 6);
        for (n, i) in context.focus.iter_mut().enumerate() {
            i.started_at += n as i64;
            i.ended_at += n as i64;
        }
        assert!(
            !history(&context, &Config::default(), cutoff, None)
                .unwrap()
                .iter()
                .any(|i| i.kind == InsightKind::AppHandoff)
        );
        let (mut context, cutoff) = fixture(600);
        context
            .focus
            .retain(|i| i.started_at >= midnight(cutoff - jiff::Span::new().days(1)).unwrap());
        assert!(
            !history(&context, &Config::default(), cutoff, None)
                .unwrap()
                .iter()
                .any(|i| i.kind == InsightKind::AppHandoff)
        );
    }
    #[test]
    fn recording_a_short_visit_does_not_lower_recurring_handoff_thresholds() {
        let first = Date::new(2026, 1, 1).unwrap();
        for seconds in [1, 10, 29, 30] {
            let mut blocks = Vec::new();
            for day in 0..3 {
                let date = first + jiff::Span::new().days(day);
                for offset in [3600, 7200] {
                    let at = midnight(date).unwrap() + offset;
                    blocks.push(Block {
                        app: "editor".into(),
                        start: at,
                        end: at + 60,
                        date,
                    });
                    blocks.push(Block {
                        app: "music".into(),
                        start: at + 60,
                        end: at + 60 + seconds,
                        date,
                    });
                }
            }
            assert_eq!(
                handoff(
                    &Config::default(),
                    &blocks,
                    first + jiff::Span::new().days(3),
                    None
                )
                .is_some(),
                seconds >= 30
            );
        }
    }

    #[test]
    fn title_fragments_merge_and_future_records_do_not_affect_history() {
        let (mut context, cutoff) = fixture(1200);
        let expected = history(&context, &Config::default(), cutoff, None).unwrap();
        context.focus = context
            .focus
            .iter()
            .flat_map(|i| {
                let mut a = i.clone();
                let mut b = i.clone();
                a.ended_at = (i.started_at + i.ended_at) / 2;
                b.started_at = a.ended_at;
                [a, b]
            })
            .collect();
        assert_eq!(
            expected,
            history(&context, &Config::default(), cutoff, None).unwrap()
        );
        let at = midnight(cutoff).unwrap() + 3600;
        context.focus.push(TimelineInterval {
            kind: IntervalKind::Focused,
            app_class: "future-private-app".into(),
            started_at: at,
            ended_at: at + 3600,
        });
        assert_eq!(
            expected,
            history(&context, &Config::default(), cutoff, None).unwrap()
        );
    }
    #[test]
    fn audio_uses_resolved_domains_and_reports_overlap_without_inference() {
        let mut report = MultitaskingReport {
            total_seconds: 1800,
            sources: vec![MultitaskingSource {
                app_class: "zen".into(),
                label: "youtube.com".into(),
                attribution: "domain".into(),
                seconds: 1200,
            }],
            daily: vec![MultitaskingDay {
                date: "2026-09-20".into(),
                seconds: 1800,
            }],
            ..Default::default()
        };
        let finding = audio(
            &report,
            3600,
            &Config::default(),
            Some("2026-09-20"),
            Some("2026-09-20"),
        )
        .unwrap();
        assert_eq!(finding.supporting.activity_kind.as_deref(), Some("domain"));
        assert_eq!(
            finding.supporting.activity_key.as_deref(),
            Some("youtube.com")
        );
        assert!(
            finding
                .supporting
                .method
                .unwrap()
                .contains("never interpreted as silence")
        );
        assert!(audio(&report, 1200, &Config::default(), None, None).is_none());
        report.sources[0].seconds = 599;
        assert!(audio(&report, 3600, &Config::default(), None, None).is_none());
        assert!(
            audio(
                &MultitaskingReport::default(),
                3600,
                &Config::default(),
                None,
                None
            )
            .is_none()
        );
    }
}
