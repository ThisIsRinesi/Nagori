//! Replayable milestones. Read the old baseline in the same snapshot as the album.
use super::{Album, Detail, Flow, Story, ViewOptions, collect, daily_visits};
use crate::{clock, config::Config, identity, steam::SteamResolver, storage::Storage};
use anyhow::{Context, Result};
use jiff::civil::{Date, Weekday};
use std::collections::BTreeMap;

fn local_date(at: i64) -> Result<Date> {
    Ok(crate::clock::local_at(at)
        .context("invalid visit time")?
        .date())
}

fn trace(flow: &Flow, app: usize, start: usize, end: usize) -> Vec<Option<i64>> {
    (start..end)
        .map(|day| (flow.bins[day].observed > 0).then_some(flow.apps[app].focus[day]))
        .collect()
}

fn story(flow: &Flow, id: usize, day: usize, at: i64, detail: Detail) -> Result<Story> {
    let start = day
        .saturating_sub(14)
        .min(flow.bins.len().saturating_sub(29));
    Ok(Story {
        day: local_date(at)?.to_string(),
        at,
        names: vec![flow.apps[id].label.clone()],
        trace: trace(flow, id, start, (start + 29).min(flow.bins.len())),
        trace_from: local_date(flow.bins[start].start)?.to_string(),
        marker: day - start,
        detail,
    })
}

// For each app compare like periods, never counting an unobserved day as zero.
fn records(flow: &Flow, dates: &[Date], out: &mut Vec<Story>) -> Result<()> {
    let mut evenings = BTreeMap::<(usize, usize), (i64, i64)>::new();
    let mut weekends = BTreeMap::<(usize, usize), (i64, i64)>::new();
    let today = clock::local_now().date();
    for (i, (&date, bin)) in dates.iter().zip(&flow.bins).enumerate() {
        if date >= today {
            break;
        }
        let evening = crate::clock::at_local(date.at(18, 0, 0, 0))
            .map_or(bin.end, |t| t.timestamp().as_second());
        let sat = match date.weekday() {
            Weekday::Saturday => Some(i),
            Weekday::Sunday => i.checked_sub(1),
            _ => None,
        }
        .filter(|&s| {
            s + 1 < dates.len()
                && dates[s + 1] < today
                && flow.bins[s].observed > 0
                && flow.bins[s + 1].observed > 0
        });
        for (id, a, b) in daily_visits(flow, i) {
            if b > evening {
                let at = a.max(evening);
                evenings.entry((id, i)).or_insert((0, at)).0 += b - at;
            }
            if let Some(s) = sat {
                weekends.entry((id, s)).or_insert((0, a)).0 += b - a;
            }
        }
    }
    for (is_weekend, entries) in [(false, evenings), (true, weekends)] {
        let mut counts = BTreeMap::new();
        for &(app, _) in entries.keys() {
            *counts.entry(app).or_insert(0) += 1;
        }
        if let Some(((id, i), (seconds, at))) = entries
            .into_iter()
            .filter(|((app, _), (amount, _))| counts[app] >= 2 && *amount >= 1800)
            // Prefer a record for a different app when one is available.
            .max_by_key(|((id, _), value)| {
                let fresh = !out.iter().any(|s| s.names.contains(&flow.apps[*id].label));
                (fresh, *value)
            })
        {
            let detail = if is_weekend {
                Detail::Weekend {
                    seconds,
                    saturday: dates[i].to_string(),
                }
            } else {
                Detail::Evening { seconds }
            };
            let day = if at >= flow.bins[i].end { i + 1 } else { i };
            out.push(story(flow, id, day, at, detail)?);
        }
    }
    Ok(())
}

// Seek only the first raw sighting of each class. A visit must also exist
// in the supported foreground report before it can be offered for Replay.
fn origins(storage: &Storage, end: i64) -> Result<BTreeMap<String, Date>> {
    let mut stmt = storage.conn.prepare(
        "SELECT app_class, MIN(started_at) FROM report_intervals
         WHERE kind='focused' AND started_at < ?1 AND COALESCE(ended_at, ?1) > started_at
         GROUP BY app_class",
    )?;
    let rows = stmt.query_map([end], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    let mut first = BTreeMap::new();
    let mut steam = SteamResolver::default();
    for row in rows {
        let (class, at) = row?;
        let key = identity::canonical_app_class(&steam.resolve_class(&class));
        let day = local_date(at)?;
        first
            .entry(key)
            .and_modify(|date: &mut Date| *date = (*date).min(day))
            .or_insert(day);
    }
    Ok(first)
}

fn debut(flow: &Flow, key: &str, first: Date, years: i32, focus: &[i64]) -> Result<Option<Story>> {
    for &(id, at, end) in &flow.visits {
        if flow.apps[id].key == key && local_date(at)? == first {
            let day = flow.bins.partition_point(|bin| bin.end <= at);
            let seconds = end.min(flow.bins[day].end) - at;
            return Ok(Some(story(
                flow,
                id,
                day,
                at,
                Detail::Debut {
                    years,
                    seconds,
                    days: focus.iter().filter(|&&n| n > 0).count(),
                    total: focus.iter().sum(),
                },
            )?));
        }
    }
    Ok(None)
}

const WINDOW: usize = 28;
// The current album already holds the recent four weeks, and often both
// windows. Keep the original app IDs and slice the existing daily bins.
#[derive(Clone, Copy)]
struct Window<'a> {
    flow: &'a Flow,
    start: usize,
}

impl Window<'_> {
    fn days(self) -> std::ops::Range<usize> {
        self.start..self.start + WINDOW
    }

    fn seconds(self, app: usize) -> i64 {
        self.flow.apps[app].focus[self.days()].iter().sum()
    }

    fn total(self) -> i64 {
        (0..self.flow.apps.len()).map(|id| self.seconds(id)).sum()
    }

    fn trace(self, app: Option<usize>) -> impl Iterator<Item = Option<i64>> {
        self.days().map(move |i| {
            (self.flow.bins[i].observed > 0)
                .then(|| app.map_or(0, |id| self.flow.apps[id].focus[i]))
        })
    }

    fn first(self) -> Result<Date> {
        local_date(self.flow.bins[self.start].start)
    }
}

fn comparisons(early: Window, late: Window, out: &mut Vec<Story>) -> Result<()> {
    if [early, late].iter().any(|w| {
        w.days().end > w.flow.bins.len()
            || w.days().filter(|&i| w.flow.bins[i].observed > 0).count() < 7
    }) {
        return Ok(());
    }
    let (before_total, after_total) = (early.total(), late.total());
    if before_total == 0 || after_total == 0 {
        return Ok(());
    }
    let mut pairs = BTreeMap::new();
    for (side, window) in [early, late].into_iter().enumerate() {
        for (id, app) in window.flow.apps.iter().enumerate() {
            if app.key != "zen-site:" {
                pairs.entry(&app.key).or_insert([None; 2])[side] = Some(id);
            }
        }
    }
    let mut candidates = vec![];
    for [i, j] in pairs.into_values() {
        let before = i.map_or(0, |id| early.seconds(id));
        let after = j.map_or(0, |id| late.seconds(id));
        let change = (after * before_total - before * after_total).abs();
        if 100 * change >= 3 * before_total * after_total {
            candidates.push((change, i, j, before, after));
        }
    }
    candidates.sort_unstable();
    for (_, i, j, before, after) in candidates.into_iter().rev().take(2) {
        // Replay a visit on the side where this app had the larger share.
        let (source, app, offset) = if after * before_total > before * after_total {
            (late, j, WINDOW)
        } else {
            (early, i, 0)
        };
        let Some((day, id, at, _)) = source
            .days()
            .flat_map(|day| daily_visits(source.flow, day).map(move |(id, a, b)| (day, id, a, b)))
            .filter(|&(_, id, _, _)| Some(id) == app)
            .max_by_key(|&(_, _, a, b)| b - a)
        else {
            continue;
        };
        out.push(Story {
            day: local_date(at)?.to_string(),
            at,
            names: vec![source.flow.apps[id].label.clone()],
            trace: early.trace(i).chain(late.trace(j)).collect(),
            trace_from: early.first()?.to_string(),
            marker: offset + day - source.start,
            detail: Detail::ThenNow {
                recent: late.first()?.to_string(),
                before,
                after,
                before_total,
                after_total,
            },
        });
    }
    Ok(())
}

// Prefer a different day and a different cast on each turn. A sparse
// album may legitimately have several kinds of evidence on the same day.
fn curate(stories: &mut Vec<Story>) {
    let varied = stories
        .iter()
        .map(|s| &s.day)
        .collect::<std::collections::BTreeSet<_>>()
        .len()
        >= 6;
    let mut selected: Vec<Story> = Vec::new();
    for story in stories.drain(..) {
        let kind = std::mem::discriminant(&story.detail);
        if selected
            .iter()
            .filter(|s| std::mem::discriminant(&s.detail) == kind)
            .count()
            >= 2
        {
            continue;
        }
        if selected.iter().any(|other| {
            (varied && other.day == story.day)
                || (other.at == story.at
                    && other.names == story.names
                    && !matches!(
                        story.detail,
                        Detail::Weekend { .. } | Detail::Evening { .. }
                    ))
        }) {
            continue;
        }
        if varied
            && story
                .names
                .iter()
                .any(|name| selected.iter().filter(|s| s.names.contains(name)).count() >= 2)
        {
            continue;
        }
        if matches!(story.detail, Detail::First { .. })
            && selected
                .iter()
                .any(|s| matches!(s.detail, Detail::First { .. } | Detail::Debut { .. }))
        {
            continue;
        }
        selected.push(story);
        if selected.len() == 18 {
            break;
        }
    }
    for i in 1..selected.len() {
        let (before, rest) = selected.split_at_mut(i);
        let prev = &before[i - 1];
        if let Some(next) = rest.iter().position(|s| {
            !s.names.iter().any(|n| prev.names.contains(n))
                && std::mem::discriminant(&prev.detail) != std::mem::discriminant(&s.detail)
        }) {
            rest[..=next].rotate_right(1);
        }
    }
    *stories = selected;
}

pub(super) fn add(
    album: &mut Album,
    storage: &Storage,
    config: &Config,
    flow: &Flow,
    through: Date,
    options: ViewOptions,
) -> Result<()> {
    let dates = flow
        .bins
        .iter()
        .map(|b| local_date(b.start))
        .collect::<Result<Vec<_>>>()?;
    let first = origins(storage, flow.bins.last().unwrap().end)?;
    let mut extra = Vec::new();
    let read = |start| {
        collect(
            storage,
            config,
            start,
            start + jiff::Span::new().days(27),
            options,
            true,
        )
    };
    // A calendar anniversary can point outside the rolling year. Limit the
    // extra read to one original month, including its surrounding trace.
    let mut choices = vec![];
    let beginning = first.values().min().copied();
    for app in &flow.apps {
        let Some(&day) = first.get(&app.key) else {
            continue;
        };
        let years = i32::from(through.year() - day.year());
        let anniversary =
            years > 0 && day.with().year(through.year()).build().ok() == Some(through);
        let total = app.focus.iter().sum::<i64>();
        if total > 0
            && (anniversary
                || (day >= dates[0]
                    && total >= 900
                    && app.focus.iter().filter(|&&n| n > 0).count() >= 3))
        {
            // An app discovered later tells more than one already present
            // when the collector first switched on.
            let later = beginning.is_some_and(|start| (day - start).get_days() >= 7);
            choices.push((anniversary, later, total, day, &app.key, &app.focus));
        }
    }
    if let Some((anniversary, _, _, day, key, focus)) = choices.into_iter().max() {
        let old;
        let source = if day < dates[0] {
            old = read(day)?;
            &old
        } else {
            flow
        };
        let years = if anniversary {
            i32::from(through.year() - day.year())
        } else {
            0
        };
        if let Some(memory) = debut(source, key, day, years, focus)? {
            album.stories.retain(|s| {
                s.at != memory.at
                    || !matches!(
                        s.detail,
                        Detail::First { .. } | Detail::Anniversary { .. } | Detail::Moment { .. }
                    )
            });
            extra.push(memory);
        }
    }
    records(flow, &dates, &mut extra)?;
    if let Some(start) = beginning {
        let end = through.min(clock::local_now().date().yesterday()?);
        if (end - start).get_days() >= 55 {
            let old;
            let early = if start < dates[0] {
                old = read(start)?;
                Window {
                    flow: &old,
                    start: 0,
                }
            } else {
                Window {
                    flow,
                    start: dates.partition_point(|&d| d < start),
                }
            };
            let late = Window {
                flow,
                start: dates.partition_point(|&d| d <= end).saturating_sub(WINDOW),
            };
            comparisons(early, late, &mut extra)?;
        }
    }
    // Open on an anniversary or the strongest shift in habits.
    extra.sort_by_key(|s| match s.detail {
        Detail::Debut { years: 1.., .. } => 0,
        Detail::ThenNow { .. } => 1,
        _ => 2,
    });
    if extra.len() > 2
        && matches!(extra[0].detail, Detail::ThenNow { .. })
        && matches!(extra[1].detail, Detail::ThenNow { .. })
    {
        extra[1..].rotate_left(1);
    }
    // A record or a true debut takes precedence over a generic sighting
    // of that same visit, even in a short album.
    album.stories.retain(|s| {
        !matches!(s.detail, Detail::First { .. } | Detail::Moment { .. })
            || !extra.iter().any(|other| other.at == s.at)
    });
    for (i, story) in extra.into_iter().enumerate() {
        album
            .stories
            .insert((i * 2).min(album.stories.len()), story);
    }
    curate(&mut album.stories);
    Ok(())
}
