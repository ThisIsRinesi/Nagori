//! Tentative activity meanings, separated from evidence that a start recurs.
//! Labels use app identities and optional configured categories, never titles.
use crate::{
    activity::{AnalysisContext, Slice, Visit, midnight, visits},
    config::Config,
    identity,
    insights::Prediction,
    routines::{self, Calendar},
};
use anyhow::Result;
use chrono::{Duration, Local, TimeZone};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize)]
pub struct CurrentActivity {
    pub generated_at: i64,
    pub key: String,
    pub label: String,
    pub start: i64,
    pub recorded_seconds: i64,
    pub related_apps: Vec<String>,
    pub related_labels: Vec<String>,
    pub explanation: String,
}

pub(crate) struct Interpreted {
    pub predictions: Vec<Prediction>,
    pub outlook: Vec<Prediction>,
    pub current: Option<CurrentActivity>,
}

struct Group {
    label: String,
    intervals: Vec<Slice>,
    apps: BTreeSet<String>,
}

fn family(config: &Config, raw: &str, resolved: &str) -> Option<(String, String)> {
    if crate::browser::is_browser_class(&identity::canonical_app_class(raw))
        || crate::browser::is_browser_class(resolved)
    {
        return None;
    }
    let category = config.app_category(resolved);
    if !["neutral", "productive", "distracting"].contains(&category.as_str()) {
        return Some((format!("category:{category}"), category.replace('-', " ")));
    }
    let id = identity::canonical_app_class(raw).to_ascii_lowercase();
    let group = match id.as_str() {
        "code" | "code-oss" | "codium" | "vscodium" | "dev.zed.zed" | "zed"
        | "org.omarchy.nvim" | "neovim" | "nvim" => Some(("coding", "Coding")),
        "discord"
        | "slack"
        | "com.slack.slack"
        | "org.telegram.desktop"
        | "telegram-desktop"
        | "signal"
        | "org.signal.signal" => Some(("catching-up", "Catching up")),
        "obsidian" | "md.obsidian.obsidian" | "logseq" | "libreoffice-writer" => {
            Some(("writing", "Writing or notes"))
        }
        "blender"
        | "org.blender.blender"
        | "krita"
        | "org.kde.krita"
        | "gimp"
        | "org.gimp.gimp"
        | "inkscape"
        | "org.inkscape.inkscape" => Some(("creative", "Creative work")),
        "cs2" | "tf_linux64" | "minecraft" => Some(("gaming", "Gaming")),
        _ if id.starts_with("jetbrains-") || id.starts_with("com.jetbrains.") => {
            Some(("coding", "Coding"))
        }
        _ if crate::steam::steam_app_id(&id).is_some() => Some(("gaming", "Gaming")),
        _ => None,
    }?;
    Some((group.0.into(), group.1.into()))
}

fn grouped(context: &AnalysisContext, config: &Config, now: i64) -> BTreeMap<String, Group> {
    let mut output = BTreeMap::<String, Group>::new();
    let mut preceding: Option<(String, String, i64)> = None;
    for (index, interval) in context.focus.iter().enumerate() {
        if interval.started_at >= now || interval.ended_at <= interval.started_at {
            continue;
        }
        let raw = context
            .metadata
            .get(index)
            .map_or(interval.app_class.as_str(), |m| m.app_class.as_str());
        let mut meaning = family(config, raw, &interval.app_class);
        // A terminal immediately following an IDE is weak corroboration of the
        // same development episode. A standalone terminal stays uninterpreted.
        if meaning.is_none()
            && crate::terminal::is_terminal_class(raw)
            && let Some((key, label, end)) = &preceding
            && key == "coding"
            && *end == interval.started_at
            && context.pauses.covered(*end, interval.ended_at.min(now)) == 0
        {
            meaning = Some((key.clone(), label.clone()));
        }
        let Some((key, label)) = meaning else {
            preceding = None;
            continue;
        };
        let end = interval.ended_at.min(now);
        preceding = Some((key.clone(), label.clone(), end));
        let group = output.entry(key).or_insert_with(|| Group {
            label,
            intervals: vec![],
            apps: BTreeSet::new(),
        });
        group.apps.insert(interval.app_class.clone());
        group.intervals.push(Slice {
            start: interval.started_at,
            end,
        });
    }
    output
}

pub(crate) fn analyze(
    context: &AnalysisContext,
    config: &Config,
    calendar: &Calendar,
    now: i64,
) -> Result<Interpreted> {
    let mut result = Interpreted {
        predictions: vec![],
        outlook: vec![],
        current: None,
    };
    let today = Local.timestamp_opt(now, 0).single().unwrap().date_naive();
    let cutoff = midnight(today)?;
    let fresh = context.observation.covered(now - 120, now) >= 90
        && context.pauses.covered(now - 120, now) == 0;
    if !fresh {
        return Ok(result);
    }
    let from = midnight(today - Duration::days(56))?;
    for (key, mut group) in grouped(context, config, now) {
        group.intervals.sort_by_key(|i| i.start);
        let all_visits = visits(
            &group.intervals,
            &context.observation,
            &context.pauses,
            context.scan_start,
        );
        let training: Vec<_> = all_visits
            .iter()
            .map(|v| Visit {
                seconds: group.intervals[v.first..=v.last]
                    .iter()
                    .map(|i| (i.end.min(cutoff) - i.start.max(from)).max(0))
                    .sum(),
                ..*v
            })
            .collect();
        let apps: Vec<_> = group.apps.into_iter().collect();
        let labels: Vec<_> = apps
            .iter()
            .map(|a| config.app_label(a, || identity::display_name(a)))
            .collect();
        let explain = format!(
            "A tentative interpretation of foreground use of {}. App use suggests an activity; it does not identify your task. You can change this label or hide it.",
            labels.join(", ")
        );
        let decorate = |mut p: Prediction| {
            p.finding.supporting.related_apps = apps.clone();
            p.finding.supporting.related_labels = labels.clone();
            p.finding.supporting.inference_basis = Some(explain.clone());
            p.finding.supporting.method_version = Some(1);
            p
        };
        let (outlook, predictions) = routines::outlook_and_predictions(
            calendar,
            "activity",
            &key,
            &group.label,
            &training,
            now,
        );
        result
            .predictions
            .extend(predictions.into_iter().map(&decorate));
        result.outlook.extend(outlook.into_iter().map(decorate));
        if let Some(current) = all_visits
            .iter()
            .rev()
            .find(|v| v.start >= cutoff && v.end >= now - 15 && v.seconds >= 300)
        {
            // Only contributing apps in this current visit are shown as evidence.
            let current_apps: Vec<_> = context
                .focus
                .iter()
                .filter(|i| {
                    i.started_at < current.end
                        && i.ended_at > current.start
                        && apps.contains(&i.app_class)
                })
                .map(|i| i.app_class.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let current_labels: Vec<_> = current_apps
                .iter()
                .map(|a| config.app_label(a, || identity::display_name(a)))
                .collect();
            let candidate = CurrentActivity {
                generated_at: now,
                key,
                label: group.label,
                start: current.start,
                recorded_seconds: current.seconds,
                related_apps: current_apps,
                related_labels: current_labels.clone(),
                explanation: format!(
                    "Based on your current use of {}. This is a guess about the activity, and you can correct it.",
                    current_labels.join(" and ")
                ),
            };
            if result
                .current
                .as_ref()
                .is_none_or(|old| old.start < candidate.start)
            {
                result.current = Some(candidate);
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        activity::Coverage,
        storage::{IntervalKind, TimelineInterval},
    };
    fn context(start: i64, end: i64) -> AnalysisContext {
        AnalysisContext {
            metadata: vec![],
            focus: vec![],
            domains: vec![],
            observation: Coverage::new(vec![(start, end)]),
            domain_observation: Coverage::default(),
            pauses: Coverage::default(),
            scan_start: start,
        }
    }
    #[test]
    fn ambiguous_apps_are_not_assigned_tasks_and_user_categories_override_defaults() {
        let mut config = Config::default();
        assert!(family(&config, "firefox", "firefox").is_none());
        assert!(family(&config, "ghostty", "ghostty").is_none());
        assert!(family(&config, "steam", "steam").is_none());
        assert_eq!(
            family(&config, "steam_app_123", "Game").unwrap().0,
            "gaming"
        );
        config.apps.insert(
            "code".into(),
            crate::config::AppConfig {
                alias: None,
                category: Some("learning".into()),
            },
        );
        assert_eq!(
            family(&config, "code", "code").unwrap().0,
            "category:learning"
        );
        config.apps.insert(
            "zen".into(),
            crate::config::AppConfig {
                alias: Some("Research browser".into()),
                category: Some("learning".into()),
            },
        );
        assert!(family(&config, "zen-bin", "zen").is_none());
    }
    #[test]
    fn current_interpretation_is_tentative_and_suppressed_after_tracking_loss() {
        let date = chrono::NaiveDate::from_ymd_opt(2026, 9, 21).unwrap();
        let start = midnight(date).unwrap();
        let now = start + 10 * 3600;
        let mut data = context(start - 56 * 86400, now);
        data.focus.push(TimelineInterval {
            kind: IntervalKind::Focused,
            app_class: "code".into(),
            started_at: now - 1200,
            ended_at: now,
        });
        let calendar = Calendar::new(date, &data.observation, &data.domain_observation).unwrap();
        let result = analyze(&data, &Config::default(), &calendar, now).unwrap();
        assert_eq!(result.current.unwrap().key, "coding");
        assert!(result.outlook.is_empty()); // A current episode is not a learned habit.
        data.observation = Coverage::default();
        assert!(
            analyze(&data, &Config::default(), &calendar, now)
                .unwrap()
                .current
                .is_none()
        );
    }
    #[test]
    fn same_activity_can_recur_across_apps_without_using_todays_data_to_train() {
        let date = chrono::NaiveDate::from_ymd_opt(2026, 9, 21).unwrap();
        let today = midnight(date).unwrap();
        let now = today + 9 * 3600;
        let mut data = context(midnight(date - Duration::days(56)).unwrap(), now);
        for day in 1..=28 {
            let at = midnight(date - Duration::days(day)).unwrap() + 20 * 3600;
            data.focus.push(TimelineInterval {
                kind: IntervalKind::Focused,
                app_class: if day % 2 == 0 { "code" } else { "zed" }.into(),
                started_at: at,
                ended_at: at + 1800,
            });
        }
        data.focus.sort_by_key(|i| i.started_at);
        let calendar = Calendar::new(date, &data.observation, &data.domain_observation).unwrap();
        let before = analyze(&data, &Config::default(), &calendar, now).unwrap();
        assert!(!before.outlook.is_empty());
        assert!(before.predictions.is_empty()); // Evening forecast is not imminent at 9 AM.
        assert_eq!(
            before.outlook[0].supporting.activity_kind.as_deref(),
            Some("activity")
        );
        assert_eq!(before.outlook[0].supporting.related_apps.len(), 2);
        // A future record cannot make a new activity prediction.
        data.focus.push(TimelineInterval {
            kind: IntervalKind::Focused,
            app_class: "blender".into(),
            started_at: today + 21 * 3600,
            ended_at: today + 22 * 3600,
        });
        let after = analyze(&data, &Config::default(), &calendar, now).unwrap();
        assert_eq!(before.outlook, after.outlook);
    }
}
