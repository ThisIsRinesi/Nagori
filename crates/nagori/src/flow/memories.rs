//! Small, reproducible stories over the same supported foreground visits as Flow.
//! No writes to either the tracker or discovery database.
use super::{Flow, collect};
use crate::{config::Config, storage::Storage};
use anyhow::{Context, Result};
use chrono::{Datelike, Days, Local, NaiveDate, TimeZone};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize)]
pub struct Album {
    filtered: bool,
    from: String,
    through: String,
    stories: Vec<Story>,
}

#[derive(Serialize)]
struct Story {
    day: String,
    at: i64,
    names: Vec<String>,
    // A null day is unknown. Zero is observed without matching focus.
    trace: Vec<Option<i64>>,
    trace_from: String,
    marker: usize,
    #[serde(flatten)]
    detail: Detail,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "kebab-case")]
enum Detail {
    Anniversary {
        seconds: i64,
    },
    Reunion {
        previous: String,
        seconds: i64,
    },
    First {
        days: usize,
        seconds: i64,
    },
    Duet {
        switches: usize,
    },
    Trail {
        visits: usize,
        apps: usize,
        seconds: i64,
    },
    Spell {
        first: String,
        last: String,
        days: usize,
        seconds: i64,
    },
    Moment {
        seconds: i64,
    },
}

struct Candidate {
    score: i64,
    day: usize,
    at: i64,
    apps: Vec<usize>,
    detail: Detail,
}

pub fn report(
    storage: &Storage,
    config: &Config,
    through: NaiveDate,
    sites: bool,
) -> Result<Album> {
    // Keep the same calendar date on both sides of a leap year. Feb 29 has
    // no anniversary in a non-leap year.
    let anniversary = through.with_year(through.year() - 1);
    let from = anniversary
        .or_else(|| through.checked_sub_days(Days::new(365)))
        .context("invalid date")?;
    let flow = collect(storage, config, from, through, sites, true)?;
    album(&flow, from, through, anniversary)
}

fn album(
    flow: &Flow,
    from: NaiveDate,
    through: NaiveDate,
    anniversary: Option<NaiveDate>,
) -> Result<Album> {
    let dates: Vec<_> = flow
        .bins
        .iter()
        .map(|bin| {
            Local
                .timestamp_opt(bin.start, 0)
                .single()
                .map(|t| t.date_naive())
                .context("invalid local timestamp")
        })
        .collect::<Result<_>>()?;
    let mut groups: [Vec<Candidate>; 7] = Default::default();
    let mut annual_switches = BTreeMap::<_, usize>::new();
    let mut first_visit = BTreeMap::new();
    let mut visits = Vec::new();
    let mut cursor = 0;
    for (day, bin) in flow.bins.iter().enumerate() {
        visits.clear();
        while let Some(&(app, start, end)) = flow.visits.get(cursor) {
            if start >= bin.end {
                break;
            }
            let at = start.max(bin.start);
            let until = end.min(bin.end);
            if until > at && flow.apps[app].key != "zen-site:" {
                first_visit.entry((day, app)).or_insert(at);
                visits.push((app, at, until));
            }
            if end > bin.end {
                break;
            }
            cursor += 1;
        }
        let Some(&(app, at, end)) = visits.iter().max_by_key(|&&(_, a, b)| b - a) else {
            continue;
        };
        if Some(dates[day]) == anniversary {
            groups[0].push(Candidate {
                score: 0,
                day,
                at,
                apps: vec![app],
                detail: Detail::Anniversary { seconds: end - at },
            });
        }
        groups[6].push(Candidate {
            score: end - at,
            day,
            at,
            apps: vec![app],
            detail: Detail::Moment { seconds: end - at },
        });
        // Count only actual, adjacent handoffs. Do not connect visits across
        // idle periods, missing coverage, unknown sites or midnight.
        let mut pairs = BTreeMap::new();
        let mut start = 0;
        for (i, &(app, at, end)) in visits.iter().enumerate() {
            if i > 0 && visits[i - 1].2 == at {
                let (other, previous, _) = visits[i - 1];
                let key = (other.min(app), other.max(app));
                let entry = pairs.entry(key).or_insert(([0usize; 2], previous));
                entry.0[usize::from(app == key.0)] += 1;
            }
            if visits.get(i + 1).is_some_and(|next| next.1 == end) {
                continue;
            }
            let chain = &visits[start..=i];
            let seconds = end - chain[0].1;
            start = i + 1;
            if chain.len() < 7 || !(300..=5400).contains(&seconds) {
                continue;
            }
            let apps = chain.iter().map(|v| v.0).collect::<BTreeSet<_>>().len();
            if apps >= 3 {
                groups[3].push(Candidate {
                    score: apps as i64 * 100 + chain.len().min(99) as i64,
                    day,
                    at: chain[0].1,
                    apps: vec![chain[0].0, app],
                    detail: Detail::Trail {
                        visits: chain.len(),
                        apps,
                        seconds,
                    },
                });
            }
        }
        for ((a, b), ([forward, reverse], at)) in pairs {
            *annual_switches.entry([a, b]).or_default() += forward + reverse;
            if forward >= 2 && reverse >= 2 {
                groups[2].push(Candidate {
                    score: (forward.min(reverse) * 2 + forward + reverse) as i64,
                    day,
                    at,
                    apps: vec![a, b],
                    detail: Detail::Duet {
                        switches: forward + reverse,
                    },
                });
            }
        }
    }

    // Favor pairs whose handoffs stand out on this date compared with
    // their own history. Keep a bias toward long exchanges.
    for candidate in &mut groups[2] {
        let total = annual_switches[candidate.apps.as_slice()] as i64;
        candidate.score = candidate.score * candidate.score * 100 / total;
    }

    for (id, app) in flow.apps.iter().enumerate() {
        if app.key == "zen-site:" {
            continue;
        }
        let active: Vec<_> = app
            .focus
            .iter()
            .enumerate()
            .filter_map(|(i, &n)| (n > 0).then_some(i))
            .collect();
        let Some(&first) = active.first() else {
            continue;
        };
        let seconds: i64 = app.focus.iter().sum();
        let single = |day, score, detail| Candidate {
            day,
            score,
            at: first_visit[&(day, id)],
            apps: vec![id],
            detail,
        };
        if active.len() >= 3 && seconds >= 900 {
            groups[4].push(single(
                first,
                seconds,
                Detail::First {
                    days: active.len(),
                    seconds,
                },
            ));
        }
        for window in active.windows(2) {
            let (a, b) = (window[0], window[1]);
            let gap = (dates[b] - dates[a]).num_days();
            if gap >= 14 && app.focus[a] >= 60 && app.focus[b] >= 60 {
                // Two positive sightings only. No inference about what
                // happened during the time between them.
                groups[1].push(single(
                    b,
                    gap * 86400 + app.focus[b],
                    Detail::Reunion {
                        previous: dates[a].to_string(),
                        seconds: app.focus[b],
                    },
                ));
            }
        }
        // A concentration of recorded time, never a claim that use stopped.
        if seconds >= 3600 && active.len() >= 3 {
            let mut sum = 0;
            let mut left = 0;
            let mut best = (0, 0, 0);
            for (right, &day) in active.iter().enumerate() {
                // Only rank windows that have had a week to recede. A small
                // recent visit must not displace an eligible earlier window.
                if day + 7 >= dates.len() {
                    break;
                }
                sum += app.focus[day];
                while (dates[day] - dates[active[left]]).num_days() >= 14 {
                    sum -= app.focus[active[left]];
                    left += 1;
                }
                if right >= left + 2 && sum > best.0 {
                    best = (sum, left, right);
                }
            }
            let (amount, l, r) = best;
            if amount * 4 >= seconds * 3 {
                let peak = *active[l..=r].iter().max_by_key(|&&i| app.focus[i]).unwrap();
                groups[5].push(single(
                    peak,
                    amount,
                    Detail::Spell {
                        first: dates[active[l]].to_string(),
                        last: dates[active[r]].to_string(),
                        days: r - l + 1,
                        seconds: amount,
                    },
                ));
            }
        }
    }

    // Interleave families and avoid letting one prolific application dominate.
    let mut stories = Vec::new();
    let mut usage = BTreeMap::new();
    for group in &mut groups {
        group.sort_by_key(|c| (c.score, c.day));
    }
    let mut seen = BTreeSet::new();
    for round in 0..4 {
        for (index, group) in groups.iter_mut().enumerate() {
            if index == 6 && stories.len() >= 3 {
                continue;
            }
            while let Some(c) = group.pop() {
                if c.apps
                    .iter()
                    .any(|id| usage.get(id).copied().unwrap_or(0) >= 3)
                    || !seen.insert((index, c.apps.clone()))
                {
                    continue;
                }
                if index == 6 && stories.iter().any(|s: &Story| s.at == c.at) {
                    continue;
                }
                for id in c.apps.iter().collect::<BTreeSet<_>>() {
                    *usage.entry(*id).or_insert(0) += 1;
                }
                let start = c.day.saturating_sub(14).min(dates.len().saturating_sub(29));
                let last = (start + 29).min(dates.len());
                let trace = (start..last)
                    .map(|i| {
                        (flow.bins[i].observed > 0).then(|| {
                            if index == 3 {
                                flow.apps.iter().map(|app| app.focus[i]).sum()
                            } else {
                                c.apps.iter().map(|&id| flow.apps[id].focus[i]).sum()
                            }
                        })
                    })
                    .collect();
                stories.push(Story {
                    day: dates[c.day].to_string(),
                    at: c.at,
                    names: c
                        .apps
                        .iter()
                        .map(|&id| flow.apps[id].label.clone())
                        .collect(),
                    trace,
                    trace_from: dates[start].to_string(),
                    marker: c.day - start,
                    detail: c.detail,
                });
                break;
            }
        }
        if round == 3 || stories.len() >= 18 {
            break;
        }
    }
    stories.truncate(18);
    Ok(Album {
        filtered: flow.filtered,
        from: from.to_string(),
        through: through.to_string(),
        stories,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{activity::midnight, storage::IntervalKind};

    fn date() -> NaiveDate {
        NaiveDate::from_ymd_opt(2024, 3, 1).unwrap()
    }

    fn read(days: &[(u64, &[&str])]) -> Result<Album> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("history.db");
        let config = Config::default();
        let mut db = Storage::open(Some(&path), &config)?;
        for &(offset, apps) in days {
            let mut at = midnight(date() + Days::new(offset))? + 3600;
            let run = db.start_daemon_run(at)?;
            for app in apps {
                if app.is_empty() {
                    at += 1;
                    continue;
                }
                let id = db.start_interval(IntervalKind::Focused, app, None, None, at)?;
                at += 600;
                db.close_interval(id, at)?;
            }
            db.finish_daemon_run(run.run_id, at + 60)?;
        }
        let reader = Storage::open_read_only(Some(&path), &config)?;
        report(&reader, &config, date() + Days::new(365), false)
    }

    #[test]
    fn anniversaries_and_reunions_have_replayable_dates_and_preserve_unknowns() -> Result<()> {
        let album = read(&[(0, &["paint"]), (1, &[]), (15, &["paint"])])?;
        let first = &album.stories[0];
        assert_eq!(first.detail, Detail::Anniversary { seconds: 600 });
        assert_eq!(first.trace[0..3], [Some(600), Some(0), None]);
        let reunion = &album.stories[1];
        assert_eq!(
            reunion.detail,
            Detail::Reunion {
                previous: date().to_string(),
                seconds: 600
            }
        );
        assert_eq!(reunion.marker, 14);
        assert_eq!(reunion.trace[reunion.marker], Some(600));
        assert_eq!(reunion.at, midnight(date() + Days::new(15))? + 3600);
        Ok(())
    }

    #[test]
    fn duets_and_trails_require_real_handoffs() -> Result<()> {
        let album = read(&[(1, &["a", "b", "a", "b", "a", "c", "a"])])?;
        assert_eq!(album.stories[0].detail, Detail::Duet { switches: 4 });
        assert_eq!(album.stories[0].trace[1], Some(3600));
        assert_eq!(
            album.stories[1].detail,
            Detail::Trail {
                visits: 7,
                apps: 3,
                seconds: 4200
            }
        );
        assert_eq!(album.stories[1].trace[1], Some(4200));
        let broken = read(&[(1, &["a", "b", "a", "", "b", "a", "c", "a"])])?;
        assert_eq!(broken.stories.len(), 1);
        assert_eq!(broken.stories[0].detail, Detail::Moment { seconds: 600 });
        Ok(())
    }

    #[test]
    fn recent_visit_does_not_displace_an_eligible_fascination() -> Result<()> {
        let album = read(&[
            (355, &["paint", "paint"]),
            (356, &["paint", "paint"]),
            (358, &["paint", "paint"]),
            (364, &["paint"]),
        ])?;
        assert!(album.stories.iter().any(|s| matches!(
            s.detail,
            Detail::Spell {
                seconds: 3600,
                days: 3,
                ..
            }
        )));
        Ok(())
    }

    #[test]
    fn brief_fascination_and_first_visit_use_the_history_window() -> Result<()> {
        let days = [
            (5, &["paint", "paint"][..]),
            (8, &["paint", "paint"]),
            (10, &["paint", "paint"]),
        ];
        let album = read(&days)?;
        assert_eq!(album.stories[0].day, "2024-03-06");
        assert_eq!(
            album.stories[0].detail,
            Detail::First {
                days: 3,
                seconds: 3600
            }
        );
        assert_eq!(
            album.stories[1].detail,
            Detail::Spell {
                first: "2024-03-06".into(),
                last: "2024-03-11".into(),
                days: 3,
                seconds: 3600
            }
        );
        assert_eq!(
            serde_json::to_string(&album)?,
            serde_json::to_string(&read(&days)?)?
        );
        Ok(())
    }

    #[test]
    fn no_invented_visits_or_leap_day_anniversaries() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("history.db");
        let config = Config::default();
        let mut writer = Storage::open(Some(&path), &config)?;
        let reader = Storage::open_read_only(Some(&path), &config)?;
        assert!(report(&reader, &config, date(), false)?.stories.is_empty());
        let leap = date().pred_opt().unwrap();
        let at = midnight(leap - Days::new(365))?;
        let run = writer.start_daemon_run(at)?;
        let id = writer.start_interval(IntervalKind::Focused, "paint", None, None, at)?;
        writer.close_interval(id, at + 60)?;
        writer.finish_daemon_run(run.run_id, at + 60)?;
        let album = report(&reader, &config, leap, false)?;
        assert_eq!(album.stories[0].detail, Detail::Moment { seconds: 60 });
        assert_eq!(album.from, "2023-03-01");
        assert_eq!(
            report(&reader, &config, date(), false)?.stories[0].detail,
            Detail::Anniversary { seconds: 60 }
        );
        Ok(())
    }
}
