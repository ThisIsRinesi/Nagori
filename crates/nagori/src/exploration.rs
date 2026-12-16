//! Calendar-based chart evidence; missing records mean zero PC use. Historical ranges describe past observations,
//! never a calibrated forecast. All baselines precede the displayed local day.
use crate::activity::{AnalysisContext, Coverage, midnight};
use anyhow::Result;
use chrono::{Datelike, Duration, Local, TimeZone, Timelike};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct HourProfile {
    pub weekday: u32,
    pub hour: u32,
    pub focused_seconds: i64,
    pub observed_seconds: i64,
    pub eligible_count: usize,
}
#[derive(Debug, Clone, Serialize)]
pub struct DayProfile {
    pub date: String,
    pub state: &'static str,
    pub baseline: Option<i64>,
    pub baseline_low: Option<i64>,
    pub baseline_high: Option<i64>,
    pub baseline_count: usize,
}

pub(crate) fn profiles(
    context: &AnalysisContext,
    start: i64,
    end: i64,
    selector: Option<(&str, &str)>,
) -> Result<(Vec<HourProfile>, Vec<DayProfile>)> {
    if end <= start {
        return Ok((vec![], vec![]));
    }
    let observation = if selector.is_some_and(|(kind, _)| kind == "domain") {
        &context.domain_observation
    } else {
        &context.observation
    };
    let intervals: Vec<_> = if let Some(("domain", key)) = selector {
        context
            .domains
            .iter()
            .filter(|(_, i)| i.app_class == key)
            .map(|(_, i)| (i.started_at, i.ended_at))
            .collect()
    } else {
        context
            .focus
            .iter()
            .filter(|i| selector.is_none_or(|(_, key)| i.app_class == key))
            .map(|i| (i.started_at, i.ended_at))
            .collect()
    };
    let focus = Coverage::new(intervals);
    let mut hours: Vec<_> = (0..7)
        .flat_map(|weekday| {
            (0..24).map(move |hour| HourProfile {
                weekday,
                hour,
                focused_seconds: 0,
                observed_seconds: 0,
                eligible_count: 0,
            })
        })
        .collect();
    let mut at = start;
    while at < end {
        let local = Local.timestamp_opt(at, 0).single().unwrap();
        let remaining = 3600 - i64::from(local.minute() * 60 + local.second());
        let stop = (at + remaining).min(end);
        let cell =
            &mut hours[(local.weekday().num_days_from_monday() * 24 + local.hour()) as usize];
        cell.observed_seconds += observation.covered(at, stop);
        // Only complete real hours qualify. Repeated DST hours are separate
        // calendar occurrences; missing DST hours never become zero samples.
        if stop - at == 3600 {
            cell.eligible_count += 1;
            cell.focused_seconds += focus.covered(at, stop);
        }
        at = stop;
    }
    let first = Local.timestamp_opt(start, 0).single().unwrap().date_naive();
    let last = Local
        .timestamp_opt(end - 1, 0)
        .single()
        .unwrap()
        .date_naive();
    let mut days = Vec::new();
    for n in 0..=(last - first).num_days() {
        let date = first + Duration::days(n);
        let a = midnight(date)?;
        let b = midnight(date + Duration::days(1))?;
        let from = a.max(start);
        let to = b.min(end);
        let complete = from == a && to == b;
        let state = if complete { "observed" } else { "partial" };
        let mut past = Vec::new();
        // Partial days have no full-day baseline; same-time pace is separately
        // calculated by the existing engine.
        if complete {
            for week in 1..=8 {
                let earlier = date - Duration::weeks(week);
                let x = midnight(earlier)?;
                let y = midnight(earlier + Duration::days(1))?;
                if x >= context.scan_start {
                    past.push(focus.covered(x, y));
                }
            }
        }
        past.sort_unstable();
        let enough = past.len() >= 3;
        days.push(DayProfile {
            date: date.to_string(),
            state,
            baseline: enough.then(|| crate::analytics::median(&past)),
            baseline_low: enough.then(|| past[(past.len() - 1) / 4]),
            baseline_high: enough.then(|| past[(past.len() - 1) * 3 / 4]),
            baseline_count: past.len(),
        });
    }
    Ok((hours, days))
}

#[derive(Debug, Clone, Serialize)]
pub struct Episode {
    pub label: String,
    pub category: String,
    pub start: i64,
    pub end: i64,
    pub focused_seconds: i64,
    pub apps: Vec<String>,
}

pub(crate) fn episodes(
    context: &AnalysisContext,
    config: &crate::config::Config,
    start: i64,
    end: i64,
    selector: Option<(&str, &str)>,
) -> Vec<Episode> {
    if selector.is_some_and(|(kind, _)| kind != "app") {
        return vec![];
    }
    let mut result: Vec<Episode> = Vec::new();
    for interval in &context.focus {
        let a = interval.started_at.max(start);
        let b = interval.ended_at.min(end);
        if b <= a || context.observation.covered(a, b) != b - a || context.pauses.covered(a, b) != 0
        {
            continue;
        }
        let category = config.app_category(&interval.app_class);
        let key = if category == "neutral" {
            format!("app:{}", interval.app_class)
        } else {
            format!("category:{category}")
        };
        if let Some(last) = result.last_mut() {
            let gap = a - last.end;
            if last.category == key
                && (0..=300).contains(&gap)
                && Local.timestamp_opt(a, 0).single().unwrap().date_naive()
                    == Local
                        .timestamp_opt(last.start, 0)
                        .single()
                        .unwrap()
                        .date_naive()
                && context.observation.covered(last.end, a) == gap
                && context.pauses.covered(last.end, a) == 0
            {
                last.end = b;
                last.focused_seconds += b - a;
                if !last.apps.contains(&interval.app_class) {
                    last.apps.push(interval.app_class.clone());
                }
                continue;
            }
        }
        result.push(Episode {
            label: if category == "neutral" {
                config.app_label(&interval.app_class, || {
                    crate::identity::display_name(&interval.app_class)
                })
            } else {
                category
            },
            category: key,
            start: a,
            end: b,
            focused_seconds: b - a,
            apps: vec![interval.app_class.clone()],
        });
    }
    result.retain(|e| {
        e.focused_seconds >= 300 && selector.is_none_or(|(_, key)| e.apps.iter().any(|a| a == key))
    });
    // Bounded dashboard payload; most recent sessions remain chronological.
    if result.len() > 100 {
        result.drain(..result.len() - 100);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{IntervalKind, TimelineInterval};
    #[test]
    fn profiles_include_quiet_days_keep_today_partial_and_exclude_future_baselines() {
        let date = chrono::NaiveDate::from_ymd_opt(2026, 1, 28).unwrap();
        let start = midnight(date).unwrap();
        let end = midnight(date + Duration::days(1)).unwrap();
        let mut observation = vec![(start, end)];
        let mut focus = Vec::new();
        for week in 1..=4 {
            let a = midnight(date - Duration::weeks(week)).unwrap();
            observation.push((
                a,
                midnight(date - Duration::weeks(week) + Duration::days(1)).unwrap(),
            ));
            focus.push(TimelineInterval {
                kind: IntervalKind::Focused,
                app_class: "editor".into(),
                started_at: a,
                ended_at: a + week * 600,
            });
        }
        let mut context = AnalysisContext {
            metadata: vec![],
            focus,
            domains: vec![],
            observation: Coverage::new(observation),
            domain_observation: Coverage::default(),
            pauses: Coverage::default(),
            scan_start: start - 60 * 86400,
        };
        let (hours, days) = profiles(&context, start, end, None).unwrap();
        assert_eq!(days[0].baseline, Some(300));
        assert_eq!(days[0].state, "observed");
        let comparison = day_comparison(&context, start, end, None).unwrap().unwrap();
        assert_eq!(comparison.baseline_seconds, 300);
        assert_eq!(comparison.current_seconds, 0);
        assert_eq!(comparison.dates.len(), 8);
        assert!(!comparison.partial);
        let partial = day_comparison(&context, start, start + 1800, None)
            .unwrap()
            .unwrap();
        assert!(partial.partial);
        assert_eq!(partial.baseline_seconds, 300);
        assert!(
            day_comparison(&context, start, end + 1, None)
                .unwrap()
                .is_none()
        );
        assert!(
            day_comparison(&context, start, end, Some(("domain", "example.org")))
                .unwrap()
                .is_some_and(|comparison| comparison.baseline_seconds == 0)
        );
        assert_eq!(hours.iter().map(|h| h.eligible_count).sum::<usize>(), 24);
        assert_eq!(hours.iter().map(|h| h.focused_seconds).sum::<i64>(), 0);
        context.focus.push(TimelineInterval {
            kind: IntervalKind::Focused,
            app_class: "editor".into(),
            started_at: end,
            ended_at: end + 9000,
        });
        assert_eq!(
            profiles(&context, start, end, None).unwrap().1[0].baseline,
            Some(300)
        );
        assert_eq!(
            profiles(&context, start, start + 1800, None).unwrap().1[0].state,
            "partial"
        );
        context.observation = Coverage::default();
        let (hours, days) = profiles(&context, start, end, None).unwrap();
        assert_eq!(days[0].state, "observed");
        assert_eq!(hours.iter().map(|h| h.eligible_count).sum::<usize>(), 24);
    }
}

/// Same weekday and local-clock window, with at least three calendar samples.
#[derive(Debug, Clone, Serialize)]
pub struct DayComparison {
    pub baseline_seconds: i64,
    pub current_seconds: i64,
    pub dates: Vec<String>,
    pub weekday: String,
    pub until: String,
    pub partial: bool,
}
pub(crate) fn day_comparison(
    context: &AnalysisContext,
    start: i64,
    end: i64,
    selector: Option<(&str, &str)>,
) -> Result<Option<DayComparison>> {
    if end <= start {
        return Ok(None);
    }
    let from = Local.timestamp_opt(start, 0).single().unwrap();
    let through = Local.timestamp_opt(end - 1, 0).single().unwrap();
    if from.date_naive() != through.date_naive() {
        return Ok(None);
    }
    let windows = if let Some(("domain", key)) = selector {
        context
            .domains
            .iter()
            .filter(|(_, i)| i.app_class == key)
            .map(|(_, i)| (i.started_at, i.ended_at))
            .collect()
    } else {
        context
            .focus
            .iter()
            .filter(|i| selector.is_none_or(|(_, key)| i.app_class == key))
            .map(|i| (i.started_at, i.ended_at))
            .collect()
    };
    let focus = Coverage::new(windows);
    let date = from.date_naive();
    let complete = end == midnight(date + Duration::days(1))?;
    let stop_time = Local.timestamp_opt(end, 0).single().unwrap().time();
    let mut values = Vec::new();
    let mut dates = Vec::new();
    for week in 1..=8 {
        let earlier = date - Duration::weeks(week);
        // Skip ambiguous or missing DST wall-clock boundaries rather than guess.
        let Some(a) = Local
            .from_local_datetime(&earlier.and_time(from.time()))
            .single()
            .map(|t| t.timestamp())
        else {
            continue;
        };
        let b = if complete {
            midnight(earlier + Duration::days(1))?
        } else {
            let Some(b) = Local
                .from_local_datetime(&earlier.and_time(stop_time))
                .single()
                .map(|t| t.timestamp())
            else {
                continue;
            };
            b
        };
        if a >= context.scan_start {
            values.push(focus.covered(a, b));
            dates.push(earlier.to_string());
        }
    }
    if values.len() < 3 {
        return Ok(None);
    }
    values.sort_unstable();
    Ok(Some(DayComparison {
        baseline_seconds: crate::analytics::median(&values),
        current_seconds: focus.covered(start, end),
        dates,
        weekday: date.format("%A").to_string(),
        until: Local
            .timestamp_opt(end, 0)
            .single()
            .unwrap()
            .format("%H:%M")
            .to_string(),
        partial: !complete,
    }))
}
