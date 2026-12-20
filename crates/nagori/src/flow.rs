//! A bounded graph snapshot for the standalone viewer. No titles or URLs.
pub mod memories;

use crate::{
    activity::{self, Coverage},
    browser, clock,
    config::Config,
    identity,
    steam::SteamResolver,
    storage::{FocusedIntervalMetadata, IntervalKind, Storage, TimelineInterval},
};
use anyhow::{Context, Result, ensure};
use jiff::civil::Date;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

#[derive(Serialize)]
pub struct Flow {
    filtered: bool,
    tracker: &'static str,
    bins: Vec<Bin>,
    apps: Vec<App>,
    background_audio: i64,
    // Origin and destination index into apps, followed by direct handoff count.
    switches: Vec<(usize, usize, u64)>,
    // One day only. App index and the half-open span of an observed foreground visit.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    visits: Vec<Visit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    zen_sites: Option<&'static str>,
}

#[derive(Serialize)]
struct Bin {
    start: i64,
    end: i64,
    observed: i64,
}

#[derive(Serialize)]
struct App {
    key: String,
    label: String,
    open: Option<i64>,
    focus: Vec<i64>,
}

pub fn report(storage: &Storage, config: &Config, from: Date, through: Date) -> Result<Flow> {
    report_with_sites(storage, config, from, through, false)
}

fn is_zen(key: &str) -> bool {
    matches!(
        key.trim().to_ascii_lowercase().as_str(),
        "zen" | "zen-bin" | "zen_browser" | "zen-browser" | "app.zen_browser.zen"
    )
}

fn zen_intervals(
    storage: &Storage,
    start: i64,
    end: i64,
    timeline: &[TimelineInterval],
) -> Result<Vec<TimelineInterval>> {
    let focus: Vec<_> = timeline
        .iter()
        .filter(|row| row.kind == IntervalKind::Focused && is_zen(&row.app_class))
        .map(|row| FocusedIntervalMetadata {
            app_class: "zen".into(),
            workspace: None,
            started_at: row.started_at,
            ended_at: row.ended_at,
        })
        .collect();
    if focus.is_empty() {
        return Ok(Vec::new());
    }
    // Reuse the collector's expiry and latest-confirmation rules. Never infer a
    // site from a title, a background audio event or a browser history file.
    let slices =
        storage.browser_slices(start, end, &focus, |key| is_zen(&key).then(|| "zen".into()))?;
    Ok(slices
        .into_iter()
        .filter_map(|(_, mut row)| {
            row.app_class = browser::normalize_domain(&row.app_class)?;
            Some(row)
        })
        .collect())
}

#[derive(Clone, Copy, Debug, Default, clap::Args)]
pub struct ViewOptions {
    /// Replace attributed Zen foreground time with recorded site domains.
    #[arg(long)]
    pub zen_sites: bool,
    /// Count app switches under three seconds toward the preceding settled app.
    #[arg(long)]
    pub smooth_switches: bool,
}

pub fn report_with_sites(
    storage: &Storage,
    config: &Config,
    from: Date,
    through: Date,
    zen_sites: bool,
) -> Result<Flow> {
    report_with_options(
        storage,
        config,
        from,
        through,
        ViewOptions {
            zen_sites,
            ..Default::default()
        },
    )
}

pub fn report_with_options(
    storage: &Storage,
    config: &Config,
    from: Date,
    through: Date,
    options: ViewOptions,
) -> Result<Flow> {
    collect(storage, config, from, through, options, false)
}

type Visit = (usize, i64, i64);

fn push_visit(visits: &mut Vec<Visit>, app: usize, start: i64, end: i64) {
    if let Some((prev, _, until)) = visits.last_mut()
        && *prev == app
        && *until == start
    {
        *until = end;
    } else {
        visits.push((app, start, end));
    }
}

// Start from complete, canonical visits so title changes and bin boundaries
// cannot turn a sustained visit into a series of short ones.
fn smooth_visits(visits: &[Visit], apps: &[App], day_ends: &[i64]) -> Vec<Visit> {
    const MIN_STAY: i64 = 3;
    let mut output = Vec::new();
    let mut day = 0;
    let mut settled = None;
    let mut last_end = None;
    for &(id, mut start, end) in visits {
        while start < end {
            // Restart at local midnight so a day has the same attribution
            // viewed on its own, in a longer period, or in Memories.
            while day_ends[day] <= start {
                day += 1;
                settled = None;
            }
            let stop = end.min(day_ends[day]);
            if last_end != Some(start) {
                settled = None;
            }
            // Website rows have no app open time. Never infer extra site
            // activity or hide a recorded change of domain.
            if apps[id].open.is_none() {
                settled = None;
            } else if stop - start >= MIN_STAY {
                settled = Some(id);
            }
            push_visit(&mut output, settled.unwrap_or(id), start, stop);
            last_end = Some(stop);
            start = stop;
        }
    }
    output
}

fn collect(
    storage: &Storage,
    config: &Config,
    from: Date,
    through: Date,
    options: ViewOptions,
    for_memories: bool,
) -> Result<Flow> {
    let ViewOptions {
        zen_sites,
        smooth_switches,
    } = options;
    storage.read_snapshot(|| {
        let days = (through - from).get_days() + 1;
        ensure!(
            (1..=if for_memories { 367 } else { 366 }).contains(&days)
                && through <= clock::local_now().date(),
            "Choose up to 366 dates ending today or earlier"
        );
        let start = activity::midnight(from)?;
        let now = clock::unix_now();
        let end = activity::midnight(through.tomorrow().context("invalid date")?)?.min(now);
        let timeline = storage.timeline_between(start, end)?;
        let coverage = Coverage::new(
            storage.observation_windows_with_timeline(
                start,
                end,
                config
                    .display
                    .hidden_apps
                    .is_empty()
                    .then_some(timeline.as_slice()),
            )?,
        );
        let background_audio = if for_memories {
            0
        } else {
            storage.multitasked_seconds_with_timeline(start, end, Some(&timeline))?
        };
        let support =
            activity::subtract_windows(&coverage.windows, &storage.pause_windows(start, end)?);
        let domains = if zen_sites && config.privacy.browser_domains {
            zen_intervals(storage, start, end, &timeline)?
        } else {
            Vec::new()
        };
        let mut site_keys = HashMap::new();
        let mut bins = Vec::new();
        let mut day_ends = Vec::new();
        let mut at = start;
        for offset in 0..days {
            let day = from + jiff::Span::new().days(offset);
            let stop = activity::midnight(day.tomorrow().context("invalid day")?)?.min(end);
            day_ends.push(stop);
            let step = match days {
                1 => 600,
                2..=7 => 3 * 3600,
                _ => 26 * 3600,
            };
            while at < stop {
                let next = stop.min(at + step);
                bins.push(Bin {
                    start: at,
                    end: next,
                    observed: coverage.covered(at, next),
                });
                at = next;
            }
        }
        let mut steam = SteamResolver::default();
        let mut keys = HashMap::new();
        let mut apps: Vec<App> = Vec::new();
        let mut visits = Vec::new();
        let mut last_end = start;
        for span in timeline {
            if span.ended_at <= span.started_at {
                continue;
            }
            if for_memories && span.kind == IntervalKind::Open {
                continue;
            }
            let split = !domains.is_empty()
                && span.kind == IntervalKind::Focused
                && is_zen(&span.app_class);
            let app_index = *keys.entry(span.app_class).or_insert_with_key(|raw| {
                let key = identity::canonical_app_class(&steam.resolve_class(raw));
                if let Some(old) = apps.iter().position(|app| app.key == key) {
                    return old;
                }
                let label = config.app_label(&key, || identity::display_name(&key));
                apps.push(App {
                    key,
                    label,
                    open: Some(0),
                    focus: vec![0; bins.len()],
                });
                apps.len() - 1
            });
            if span.kind == IntervalKind::Open {
                *apps[app_index].open.get_or_insert(0) += span.ended_at - span.started_at;
                continue;
            }
            let first = support.partition_point(|&(_, b)| b <= span.started_at);
            for &(a, b) in &support[first..] {
                if a >= span.ended_at {
                    break;
                }
                let mut at = a.max(span.started_at);
                let until = b.min(span.ended_at);
                while at < until {
                    let mut stop = until;
                    let mut index = app_index;
                    if split {
                        let next = domains.partition_point(|slice| slice.ended_at <= at);
                        let host = match domains.get(next) {
                            Some(slice) if slice.started_at <= at => {
                                stop = stop.min(slice.ended_at);
                                slice.app_class.as_str()
                            }
                            Some(slice) => {
                                stop = stop.min(slice.started_at);
                                ""
                            }
                            None => "",
                        };
                        index = *site_keys.entry(host).or_insert_with(|| {
                            apps.push(App {
                                key: format!("zen-site:{host}"),
                                label: if host.is_empty() {
                                    "Zen · Unknown site".into()
                                } else {
                                    browser::desktop_site_label(host)
                                },
                                open: None,
                                focus: vec![0; bins.len()],
                            });
                            apps.len() - 1
                        });
                    }
                    ensure!(at >= last_end, "Overlapping foreground history");
                    push_visit(&mut visits, index, at, stop);
                    last_end = stop;
                    at = stop;
                }
            }
        }

        if smooth_switches {
            visits = smooth_visits(&visits, &apps, &day_ends);
        }
        // Every graph, including aggregate periods, uses the same visits.
        let mut switches = BTreeMap::new();
        if !for_memories {
            for pair in visits.windows(2) {
                let (origin, _, end) = pair[0];
                let (destination, start, _) = pair[1];
                if end == start && origin != destination {
                    *switches.entry((origin, destination)).or_insert(0) += 1;
                }
            }
        }
        let mut bin = 0;
        for &(index, mut at, stop) in &visits {
            while at < stop {
                while bins[bin].end <= at {
                    bin += 1;
                }
                let next = stop.min(bins[bin].end);
                apps[index].focus[bin] += next - at;
                at = next;
            }
        }
        if days > 1 && !for_memories {
            visits = Vec::new();
        }
        let switches = switches
            .into_iter()
            .map(|((a, b), count)| (a, b, count))
            .collect();
        Ok(Flow {
            filtered: !config.display.hidden_apps.is_empty(),
            tracker: storage.tracking_status(config, now)?.tracker,
            background_audio,
            bins,
            apps,
            switches,
            visits,
            zen_sites: zen_sites.then_some(if !config.privacy.browser_domains {
                "disabled"
            } else if site_keys.keys().any(|host| !host.is_empty()) {
                "split"
            } else {
                "unavailable"
            }),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sites_partition_observed_zen_focus_only_when_requested() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("history.db");
        let mut config = Config::default();
        let mut writer = Storage::open(Some(&path), &config)?;
        let date = clock::local_now().date() - jiff::Span::new().days(2);
        let start = activity::midnight(date)?;
        let run = writer.start_daemon_run(start)?;
        writer.finish_daemon_run(run.run_id, start + 1200)?;
        for (kind, app, from, to) in [
            (IntervalKind::Open, "zen-bin", 0, 1200),
            (IntervalKind::Focused, "zen-bin", 550, 780),
            (IntervalKind::Focused, "firefox", 780, 790),
        ] {
            let id = writer.start_interval(kind, app, None, None, start + from)?;
            writer.close_interval(id, start + to)?;
        }
        writer.record_browser_domain("zen", "zen", "www.first.example", start + 580)?;
        writer.record_browser_domain("zen", "zen", "second.example", start + 625)?;
        writer.record_browser_domain("firefox", "firefox", "other.example", start + 760)?;
        writer.conn.execute("INSERT INTO unobserved_intervals(kind,started_at,ended_at) VALUES ('unobserved',?1,?2)",[start+640,start+650])?;
        let reader = Storage::open_read_only(Some(&path), &config)?;
        let plain = report(&reader, &config, date, date)?;
        assert!(!serde_json::to_string(&plain)?.contains(".example"));
        let split = report_with_sites(&reader, &config, date, date, true)?;
        assert_eq!(split.zen_sites, Some("split"));
        let index = |label: &str| split.apps.iter().position(|a| a.label == label).unwrap();
        let (first, second, unknown, firefox) = (
            index("First"),
            index("Second"),
            index("Zen · Unknown site"),
            index("Firefox"),
        );
        assert_eq!(&split.apps[first].focus[..2], &[20, 25]);
        assert_eq!(split.apps[second].focus[1], 80); // confirmation expires at 715
        assert_eq!(&split.apps[unknown].focus[..2], &[30, 65]);
        assert_eq!(split.apps[first].open, None);
        assert_eq!(split.apps[first].key, "zen-site:first.example");
        assert_eq!(split.apps[second].key, "zen-site:second.example");
        assert_eq!(split.apps[index("Zen Browser")].open, Some(1200));
        assert!(!serde_json::to_string(&split)?.contains("other.example"));
        assert_eq!(
            split.visits.iter().map(|v| v.0).collect::<Vec<_>>(),
            [unknown, first, second, second, unknown, firefox]
        );
        assert_eq!(split.switches.len(), 4);
        assert!(split.switches.contains(&(first, second, 1)));
        let grouped = serde_json::to_string(&memories::report(&reader, &config, date, false)?)?;
        assert!(!grouped.contains(".example"));
        let sites = serde_json::to_string(&memories::report(&reader, &config, date, true)?)?;
        assert!(sites.contains("\"Second\""));
        assert!(!sites.contains("second.example"));
        assert!(!sites.contains("Unknown site"));
        assert!(!sites.contains("other.example"));
        for i in 0..plain.bins.len() {
            let total = |r: &Flow| r.apps.iter().map(|a| a.focus[i]).sum::<i64>();
            assert_eq!(total(&plain), total(&split));
        }
        config.privacy.browser_domains = false;
        assert_eq!(
            serde_json::to_string(&memories::report(&reader, &config, date, true)?)?,
            grouped
        );
        let disabled = report_with_sites(&reader, &config, date, date, true)?;
        assert_eq!(disabled.zen_sites, Some("disabled"));
        assert_eq!(disabled.visits, plain.visits);
        assert!(!serde_json::to_string(&disabled)?.contains(".example"));
        Ok(())
    }

    #[test]
    fn hidden_apps_are_recorded_and_restorable_without_connecting_visits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = dir.path().join("history.db");
        let path = dir.path().join("config.toml");
        let date = clock::local_now().date() - jiff::Span::new().days(2);
        let start = activity::midnight(date)?;
        let revision = crate::settings::read(&path)?["revision"].clone();
        let patch = serde_json::json!({"revision":revision,"hidden_apps":["Zen-Bin","ZEN"]});
        let saved = crate::settings::update(&path, &patch.to_string())?;
        assert_eq!(saved["values"]["hidden_apps"], serde_json::json!(["zen"]));
        let filtered = Config::load(Some(&path))?;
        let mut writer = Storage::open(Some(&db), &filtered)?;
        for (app, a, b) in [("a", 0, 60), ("zen-browser", 60, 180), ("b", 180, 240)] {
            let id = writer.start_interval(IntervalKind::Focused, app, None, None, start + a)?;
            writer.close_interval(id, start + b)?;
        }
        writer.record_browser_domain("zen", "zen", "secret.example", start + 60)?;
        writer.record_media_snapshot("system", &[("zen".into(), String::new())], start, 300)?;
        let reader = Storage::open_read_only(Some(&db), &filtered)?;
        let flow = report_with_sites(&reader, &filtered, date, date, true)?;
        assert!(flow.filtered);
        assert_eq!(flow.apps.len(), 2);
        assert_eq!(flow.visits.len(), 2);
        assert!(flow.switches.is_empty());
        assert_eq!(flow.bins[0].observed, 240);
        assert_eq!(flow.background_audio, 0);
        assert_eq!(reader.totals_all_time()?.len(), 2);
        let raw = reader.raw_export_between(start, start + 240)?;
        assert_eq!(raw.intervals.len(), 3);
        assert_eq!(raw.browser_domain_intervals.len(), 1);
        assert_eq!(raw.media_intervals.len(), 1);
        let album = serde_json::to_string(&memories::report(&reader, &filtered, date, true)?)?;
        assert!(!album.contains("secret.example"));
        let picker = crate::settings::visibility(&path, Some(&db))?;
        assert!(picker["apps"]["zen"].is_string());
        assert!(!picker.to_string().contains("secret.example"));
        assert!(crate::settings::update(&path, &patch.to_string()).is_err());
        let restore = serde_json::json!({"revision":saved["revision"],"hidden_apps":[],
            "app_aliases":{"zen":"Research","a":"Research"}});

        crate::settings::update(&path, &restore.to_string())?;
        let restored = Config::load(Some(&path))?;
        let reader = Storage::open_read_only(Some(&db), &restored)?;
        let visible = report(&reader, &restored, date, date)?;
        assert_eq!(
            visible
                .apps
                .iter()
                .filter(|app| app.label == "Research")
                .count(),
            2
        );
        assert_ne!(visible.apps[0].key, visible.apps[1].key);
        assert!(!visible.filtered);
        assert_eq!(visible.apps.len(), 3);
        assert_eq!(visible.switches.len(), 2);
        assert_eq!(visible.bins[0].observed, 240);
        assert!(visible.background_audio > 0);
        Ok(())
    }

    #[test]
    fn switches_require_adjacent_observed_focus_in_different_apps() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let config = Config::default();
        let path = temp.path().join("history.db");
        let mut writer = Storage::open(Some(&path), &config)?;
        let date = clock::local_now().date() - jiff::Span::new().days(2);
        let start = activity::midnight(date)?;
        let run = writer.start_daemon_run(start)?;
        writer.finish_daemon_run(run.run_id, start + 1200)?;
        for (class, a, b) in [
            ("a", 590, 610),
            ("b", 610, 641),
            ("a", 641, 660),
            ("a", 660, 725),
            ("b", 725, 780),
            ("a", 781, 811),
        ] {
            let id = writer.start_interval(IntervalKind::Focused, class, None, None, start + a)?;
            writer.close_interval(id, start + b)?;
        }
        writer.conn.execute("INSERT INTO unobserved_intervals(kind,started_at,ended_at) VALUES ('unobserved',?1,?2)",[start+720,start+760])?;
        let reader = Storage::open_read_only(Some(&path), &config)?;
        let history = report(&reader, &config, date, date)?;
        assert_eq!(history.switches, vec![(0, 1, 1), (1, 0, 1)]);
        assert_eq!(&history.apps[0].focus[..2], &[10, 119]);
        assert_eq!(history.apps[1].focus.iter().sum::<i64>(), 51);
        assert_eq!(history.bins[1].observed, 560);
        let offsets: Vec<_> = history
            .visits
            .iter()
            .map(|&(app, a, b)| (app, a - start, b - start))
            .collect();
        assert_eq!(
            offsets,
            [
                (0, 590, 610),
                (1, 610, 641),
                (0, 641, 720),
                (1, 760, 780),
                (0, 781, 811)
            ]
        );
        assert!(
            report(&reader, &config, date, date + jiff::Span::new().days(1))?
                .visits
                .is_empty()
        );
        assert!(report(&reader, &config, date, date - jiff::Span::new().days(1)).is_err());
        Ok(())
    }

    #[test]
    fn smoothing_preserves_gaps_days_and_website_evidence() {
        let apps: Vec<_> = ["editor", "terminal", "zen-site:example.org", "zen-site:"]
            .into_iter()
            .map(|key| App {
                key: key.into(),
                label: key.into(),
                open: (!key.starts_with("zen-site:")).then_some(0),
                focus: Vec::new(),
            })
            .collect();
        let raw = [
            (0, 0, 8),
            (1, 8, 10),
            (0, 10, 15), // quick detour
            (1, 16, 18), // after a gap
            (0, 18, 30),
            (2, 30, 31),
            (1, 31, 33), // confirmed site
            (0, 33, 38),
            (3, 38, 40),
            (1, 40, 42), // unknown site
            (0, 42, 51),
            (1, 51, 53), // midnight at 50
            (0, 53, 56),
            (1, 56, 57),
        ];
        assert_eq!(
            smooth_visits(&raw, &apps, &[50, 60]),
            [
                (0, 0, 15),
                (1, 16, 18),
                (0, 18, 30),
                (2, 30, 31),
                (1, 31, 33),
                (0, 33, 38),
                (3, 38, 40),
                (1, 40, 42),
                (0, 42, 51),
                (1, 51, 53),
                (0, 53, 57),
            ]
        );
    }

    #[test]
    fn smoothing_is_reversible_and_consistent_across_reports() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let config = Config::default();
        let path = temp.path().join("history.db");
        let mut writer = Storage::open(Some(&path), &config)?;
        let date = Date::new(2025, 4, 5)?;
        let start = activity::midnight(date)?;
        let run = writer.start_daemon_run(start)?;
        writer.finish_daemon_run(run.run_id, start + 1200)?;
        for (class, a, b) in [
            ("editor", 590, 599),
            ("pass", 599, 601),
            ("editor", 601, 606),
            ("pass", 606, 607),
            ("other", 607, 609),
            ("terminal", 609, 610),
            ("terminal", 610, 612),
            ("pass", 612, 613),
            ("editor", 613, 621),
        ] {
            let id = writer.start_interval(IntervalKind::Focused, class, None, None, start + a)?;
            writer.close_interval(id, start + b)?;
        }
        let reader = Storage::open_read_only(Some(&path), &config)?;
        let original = report(&reader, &config, date, date)?;
        let options = ViewOptions {
            smooth_switches: true,
            ..Default::default()
        };
        let day = report_with_options(&reader, &config, date, date, options)?;
        assert_eq!(original.visits.len(), 8);
        let editor = original.visits[0].0;
        let terminal = original.visits[5].0;
        assert_eq!(
            day.visits,
            [
                (editor, start + 590, start + 609),
                (terminal, start + 609, start + 613),
                (editor, start + 613, start + 621),
            ]
        );
        assert_eq!(day.switches, [(editor, terminal, 1), (terminal, editor, 1)]);
        assert_eq!(day.apps[editor].focus[..2], [10, 17]);
        assert_eq!(day.apps[terminal].focus[..2], [0, 4]);
        let week = report_with_options(&reader, &config, date, date.tomorrow()?, options)?;
        assert!(week.visits.is_empty());
        assert_eq!(day.switches, week.switches);
        for (i, app) in day.apps.iter().enumerate() {
            assert_eq!(app.open, original.apps[i].open);
            assert_eq!(app.focus.iter().sum::<i64>(), week.apps[i].focus[0]);
        }
        let album = serde_json::to_value(memories::report_with_options(
            &reader, &config, date, options,
        )?)?;
        assert_eq!(album["stories"][0]["kind"], "moment");
        assert_eq!(album["stories"][0]["seconds"], 19);
        assert_eq!(
            serde_json::to_value(original)?,
            serde_json::to_value(report(&reader, &config, date, date)?)?
        );
        Ok(())
    }
}
