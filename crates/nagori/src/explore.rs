//! Bounded, observation-backed daily exploration. No persistent derived state.
use crate::{
    activity::{self, AnalysisContext, Coverage},
    clock,
    config::{self, Config},
    steam::SteamResolver,
    storage::{Storage, TimelineInterval},
};
use anyhow::{Context, Result};
use chrono::NaiveDate;
use clap::{Args, Subcommand, ValueEnum};
use serde::Serialize;
use std::{collections::BTreeMap, path::Path};

pub const SCHEMA_VERSION: u32 = 1;
pub const METHOD_VERSION: u32 = 1;
pub const MAX_DAYS: usize = 31;
pub const MAX_ACTIVITY_ROWS: usize = 2048;
pub const MAX_JSON_BYTES: usize = 1_048_576;

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Exclusive foreground composition and coverage for at most 31 local days.
    Daily(DailyArgs),
}
#[derive(Debug, Args)]
pub struct DailyArgs {
    #[arg(long)]
    pub from: String,
    #[arg(long)]
    pub through: String,
    #[arg(long, value_enum, default_value = "json")]
    pub format: JsonFormat,
    /// Permit today's cutoff-bounded partial summary. Future dates are rejected.
    #[arg(long)]
    pub include_current: bool,
    #[arg(long, default_value_t = METHOD_VERSION)]
    pub method_version: u32,
}
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum JsonFormat {
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Available,
    ObservedZero,
    NotObserved,
    NotSupportedHistorically,
    Disabled,
    PartiallyAvailable,
    Unknown,
    InsufficientEvidence,
}
#[derive(Debug, Serialize)]
pub struct Capability {
    pub state: Availability,
    pub schema_support: Availability,
    /// Schema boundary, not proof of continuous runtime collection.
    pub schema_available_since: Option<i64>,
    pub basis: &'static str,
}
#[derive(Debug, Serialize)]
pub struct Capabilities {
    pub browser_domains: Capability,
    pub idle: Capability,
    pub locked: Capability,
    pub sleep: Capability,
}
#[derive(Debug, Serialize)]
pub struct Seconds {
    pub state: Availability,
    /// Recorded/observed seconds, not an estimate for unknown time.
    pub seconds: Option<i64>,
}
#[derive(Debug, Clone, Serialize)]
pub struct Bounds {
    pub start_ts: i64,
    pub end_exclusive_ts: i64,
}
#[derive(Debug, Serialize)]
pub struct DateRange {
    pub from: String,
    pub through: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityKind {
    App,
    Domain,
}
#[derive(Debug, Serialize)]
pub struct ActivityId {
    pub kind: ActivityKind,
    pub key: String,
}
#[derive(Debug, Serialize)]
pub struct ActivityAmount {
    pub activity: ActivityId,
    pub name: String,
    pub focused_seconds: i64,
}
#[derive(Debug, Serialize)]
pub struct Day {
    pub date: String,
    pub calendar_bounds: Bounds,
    pub calendar_day_seconds: i64,
    pub actual_bounds: Bounds,
    pub evaluated_seconds: i64,
    pub completed: bool,
    pub state: Availability,
    pub observed_seconds: i64,
    pub unknown_seconds: i64,
    pub coverage_percent: Option<f64>,
    pub foreground: Seconds,
    /// Same recorded interval total as ordinary report daily totals, before masking.
    pub recorded_foreground_seconds: i64,
    pub excluded_foreground_seconds: i64,
    pub idle: Seconds,
    pub locked: Seconds,
    pub sleep: Seconds,
    /// Two alternative views of foreground, NEVER additive with each other.
    pub canonical_composition: Option<Vec<ActivityAmount>>,
    pub exclusive_composition: Option<Vec<ActivityAmount>>,
    pub capabilities: Capabilities,
    pub uncertainty: Vec<&'static str>,
    pub focus_policy: crate::storage::FocusPolicySummary,
}
#[derive(Debug, Serialize)]
pub struct Provenance {
    pub collection_policy: Availability,
    pub collection_policy_version: Option<String>,
    pub focus_policy: crate::storage::FocusPolicySummary,
    pub identity_method: &'static str,
    pub identity_method_version: u32,
    pub application_version: &'static str,
    pub snapshot_scope: &'static str,
    pub reusable_snapshot_token: Option<String>,
    pub recording_start_ts: Option<i64>,
    pub schema_versions: Vec<i64>,
}
#[derive(Debug, Serialize)]
pub struct Limits {
    pub max_calendar_days: usize,
    pub max_activity_rows: usize,
    pub max_json_bytes: usize,
    pub returned_activity_rows: usize,
    pub truncated: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultState {
    Complete,
    Partial,
    Unavailable,
}
#[derive(Debug, Serialize)]
pub struct DailyReport {
    pub schema_version: u32,
    pub analytical_method_version: u32,
    pub state: ResultState,
    pub requested_range: DateRange,
    /// Evaluated range, including unobserved days; not the extent of known activity.
    pub actual_range: Bounds,
    pub timezone: Option<String>,
    pub analysis_cutoff_ts: i64,
    pub provenance: Provenance,
    pub limits: Limits,
    pub days: Vec<Day>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidRange,
    UnsupportedMethod,
    ConfigurationUnavailable,
    StorageUnavailable,
    AnalysisFailed,
    ResponseTooLarge,
}
#[derive(Debug, Serialize)]
pub struct ExplorationError {
    pub schema_version: u32,
    pub analytical_method_version: u32,
    pub code: ErrorCode,
    pub message: &'static str,
}
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Response {
    Ok { report: Box<DailyReport> },
    Error { error: ExplorationError },
}
impl Response {
    pub fn is_err(&self) -> bool {
        matches!(self, Self::Error { .. })
    }
}
#[derive(Debug)]
struct ResponseLimit;
impl std::fmt::Display for ResponseLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("exploration response limit exceeded")
    }
}
impl std::error::Error for ResponseLimit {}

fn failure(code: ErrorCode, message: &'static str) -> Response {
    Response::Error {
        error: ExplorationError {
            schema_version: SCHEMA_VERSION,
            analytical_method_version: METHOD_VERSION,
            code,
            message,
        },
    }
}

struct Range {
    from: NaiveDate,
    through: NaiveDate,
    days: usize,
}
fn range(args: &DailyArgs, today: NaiveDate) -> std::result::Result<Range, ErrorCode> {
    if args.method_version != METHOD_VERSION {
        return Err(ErrorCode::UnsupportedMethod);
    }
    let parse = |s: &str| {
        NaiveDate::parse_from_str(s, "%Y-%m-%d")
            .ok()
            .filter(|d| d.format("%Y-%m-%d").to_string() == s)
    };
    let from = parse(&args.from).ok_or(ErrorCode::InvalidRange)?;
    let through = parse(&args.through).ok_or(ErrorCode::InvalidRange)?;
    let days = (through - from).num_days() + 1;
    if !(1..=MAX_DAYS as i64).contains(&days)
        || through > today
        || through == today && !args.include_current
        || through.succ_opt().is_none()
    {
        return Err(ErrorCode::InvalidRange);
    }
    Ok(Range {
        from,
        through,
        days: days as usize,
    })
}

/// Only this entry point opens files. It deliberately avoids legacy config copying.
/// Runtime errors contain no private activity identifiers, SQL or filesystem paths.
pub fn execute(command: &Command, config_path: Option<&Path>, database: Option<&Path>) -> Response {
    let Command::Daily(args) = command;
    if let Err(code) = range(args, clock::local_now().date_naive()) {
        return failure(
            code,
            "Use method 1 and an inclusive ISO-date range of 1–31 completed days; --include-current permits today, never future dates.",
        );
    }
    let existing = config::existing_config_path();
    let config = match Config::load(Some(config_path.unwrap_or(&existing))) {
        Ok(c) => c,
        Err(_) => {
            return failure(
                ErrorCode::ConfigurationUnavailable,
                "Configuration could not be read.",
            );
        }
    };
    let storage = match Storage::open_read_only(database, &config) {
        Ok(s) => s,
        Err(_) => {
            return failure(
                ErrorCode::StorageUnavailable,
                "Activity storage is missing, incompatible, busy or unreadable; exploration never initializes or migrates it.",
            );
        }
    };
    match daily(&storage, &config, &mut SteamResolver::default(), args) {
        Ok(report) => bounded_json(Response::Ok {
            report: Box::new(report),
        }),
        Err(error) if error.is::<ResponseLimit>() => failure(
            ErrorCode::ResponseTooLarge,
            "Exploration response exceeds the v1 activity-row limit; request fewer days.",
        ),
        Err(_) => failure(
            ErrorCode::AnalysisFailed,
            "Daily exploration could not be evaluated.",
        ),
    }
}

fn bounded_json(response: Response) -> Response {
    // print_json adds one newline: accept a total output size of at most 1 MiB.
    match serde_json::to_vec_pretty(&response) {
        Ok(bytes) if bytes.len() < MAX_JSON_BYTES => response,
        _ => failure(
            ErrorCode::ResponseTooLarge,
            "Exploration response exceeds the v1 size limit; request fewer days.",
        ),
    }
}

pub fn daily(
    storage: &Storage,
    config: &Config,
    steam: &mut SteamResolver,
    args: &DailyArgs,
) -> Result<DailyReport> {
    storage.read_snapshot(|| build(storage, config, steam, args))
}

fn build(
    storage: &Storage,
    config: &Config,
    steam: &mut SteamResolver,
    args: &DailyArgs,
) -> Result<DailyReport> {
    let cutoff = clock::unix_now();
    let request =
        range(args, clock::local_now().date_naive()).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let start = activity::midnight(request.from)?;
    let end = activity::midnight(request.through.succ_opt().context("date overflow")?)?.min(cutoff);
    let recorded = storage.daily_totals_for_local_dates(request.from, request.days, end)?;
    let mut context = AnalysisContext::load_bounded(storage, config, steam, start, end)?;
    let schema: BTreeMap<i64, i64> = storage
        .conn
        .prepare("SELECT version,applied_at FROM schema_migrations ORDER BY version")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    let recording_start = storage.recording_start()?;
    // Reuse coverage union/subtraction; do not infer focus in gaps or pauses.
    let support = Coverage::new(activity::subtract_windows(
        &context.observation.windows,
        &context.pauses.windows,
    ));
    let clip = |i: &TimelineInterval| -> Vec<TimelineInterval> {
        let first = support.windows.partition_point(|(_, b)| *b <= i.started_at);
        support.windows[first..]
            .iter()
            .take_while(|(a, _)| *a < i.ended_at)
            .filter_map(|&(a, b)| {
                let (a, b) = (a.max(i.started_at), b.min(i.ended_at));
                (b > a).then(|| TimelineInterval {
                    started_at: a,
                    ended_at: b,
                    ..i.clone()
                })
            })
            .collect()
    };
    context.focus = context.focus.iter().flat_map(&clip).collect();
    context.domains = context
        .domains
        .iter()
        .flat_map(|(app, i)| clip(i).into_iter().map(|i| (app.clone(), i)))
        .collect();
    // Historical rows may predate current alias normalization. Use the same
    // identity function as collection; normalize attribution owners as well.
    for interval in &mut context.focus {
        interval.app_class = crate::identity::canonical_app_class(&interval.app_class);
    }
    for (owner, _) in &mut context.domains {
        *owner = crate::identity::canonical_app_class(owner);
    }
    let canonical = activity::canonical_composition(&context, config, start, end);
    let exclusive = activity::activity_composition(&context, config, start, end, None, false);
    let row_count = canonical.len() + exclusive.len();
    if row_count > MAX_ACTIVITY_ROWS {
        return Err(ResponseLimit.into());
    }
    let focus_coverage = Coverage::new(
        context
            .focus
            .iter()
            .map(|i| (i.started_at, i.ended_at))
            .collect(),
    );
    let mut days = Vec::with_capacity(request.days);
    for raw in recorded {
        let date = NaiveDate::parse_from_str(&raw.date, "%Y-%m-%d")?;
        let a = activity::midnight(date)?;
        let full_end = activity::midnight(date.succ_opt().context("date overflow")?)?;
        let b = full_end.min(end);
        let evaluated = b - a;
        let observed = context.observation.covered(a, b);
        let unknown = evaluated - observed;
        let canonical_rows = amounts(&canonical, &raw.date);
        let exclusive_rows = amounts(&exclusive, &raw.date);
        let focus: i64 = canonical_rows.iter().map(|r| r.focused_seconds).sum();
        let focus_union = focus_coverage.covered(a, b);
        let conflict = focus != focus_union
            || exclusive_rows
                .iter()
                .map(|r| r.focused_seconds)
                .sum::<i64>()
                != focus;
        let focus_policy = storage.focus_policy_between(a, b)?;
        let mut uncertainty = Vec::new();
        if !focus_policy.homogeneous_event_policy() {
            uncertainty.push("historical_collection_policy_unknown");
        }
        if focus_policy.mixed() {
            uncertainty.push("collection_policy_eras_not_directly_comparable");
        }
        if unknown > 0 {
            uncertainty.push("unobserved_time_not_imputed");
        }
        if recording_start.is_none_or(|s| b <= s) {
            uncertainty.push("no_recording_evidence_for_date");
        }
        if b < full_end {
            uncertainty.push("current_day_cutoff");
        }
        if raw.focused_seconds != focus {
            uncertainty.push("recorded_focus_outside_observation_or_in_pause");
        }
        if conflict {
            uncertainty.push("overlapping_or_unreconciled_foreground");
        }
        let state = if conflict {
            Availability::InsufficientEvidence
        } else if observed == 0 {
            Availability::NotObserved
        } else if unknown > 0 || b < full_end {
            Availability::PartiallyAvailable
        } else if focus == 0 {
            Availability::ObservedZero
        } else {
            Availability::Available
        };
        let domain_seconds = exclusive_rows
            .iter()
            .filter(|r| r.activity.kind == ActivityKind::Domain)
            .map(|r| r.focused_seconds)
            .sum();
        let caps = Capabilities {
            browser_domains: capability(
                config.privacy.browser_domains,
                domain_seconds,
                a,
                b,
                schema.get(&9).copied(),
            ),
            idle: capability(true, raw.idle_seconds, a, b, schema.get(&2).copied()),
            locked: capability(true, raw.locked_seconds, a, b, schema.get(&2).copied()),
            sleep: capability(true, raw.sleep_seconds, a, b, schema.get(&6).copied()),
        };
        let value = (!conflict && observed > 0).then_some(focus);
        days.push(Day {
            date: raw.date,
            calendar_bounds: Bounds {
                start_ts: a,
                end_exclusive_ts: full_end,
            },
            calendar_day_seconds: full_end - a,
            actual_bounds: Bounds {
                start_ts: a,
                end_exclusive_ts: b,
            },
            evaluated_seconds: evaluated,
            completed: b == full_end,
            state,
            observed_seconds: observed,
            unknown_seconds: unknown,
            coverage_percent: (evaluated > 0).then_some(observed as f64 * 100.0 / evaluated as f64),
            foreground: Seconds {
                state,
                seconds: value,
            },
            recorded_foreground_seconds: raw.focused_seconds,
            excluded_foreground_seconds: raw.focused_seconds - focus,
            idle: recorded_state(raw.idle_seconds, observed, caps.idle.state),
            locked: recorded_state(raw.locked_seconds, observed, caps.locked.state),
            sleep: recorded_state(raw.sleep_seconds, observed, caps.sleep.state),
            canonical_composition: value.map(|_| canonical_rows),
            exclusive_composition: value.map(|_| exclusive_rows),
            capabilities: caps,
            uncertainty,
            focus_policy,
        });
    }
    let returned_activity_rows = days
        .iter()
        .map(|d| {
            d.canonical_composition.as_ref().map_or(0, Vec::len)
                + d.exclusive_composition.as_ref().map_or(0, Vec::len)
        })
        .sum();
    let state = if days.iter().all(|d| d.observed_seconds == 0) {
        ResultState::Unavailable
    } else if days
        .iter()
        .any(|d| !d.completed || d.unknown_seconds > 0 || d.foreground.seconds.is_none())
    {
        ResultState::Partial
    } else {
        ResultState::Complete
    };
    let focus_policy = storage.focus_policy_between(start, end)?;
    Ok(DailyReport {
        schema_version: SCHEMA_VERSION,
        analytical_method_version: METHOD_VERSION,
        state,
        requested_range: DateRange {
            from: request.from.to_string(),
            through: request.through.to_string(),
        },
        actual_range: Bounds {
            start_ts: start,
            end_exclusive_ts: end,
        },
        timezone: timezone(),
        analysis_cutoff_ts: cutoff,
        provenance: Provenance {
            collection_policy: if focus_policy.homogeneous_event_policy() {
                Availability::Available
            } else if focus_policy
                .versions
                .iter()
                .any(|v| v.version.as_deref() == Some(crate::storage::EVENT_FOCUS_POLICY))
            {
                Availability::PartiallyAvailable
            } else {
                Availability::Unknown
            },
            collection_policy_version: focus_policy
                .homogeneous_event_policy()
                .then(|| crate::storage::EVENT_FOCUS_POLICY.to_owned()),
            focus_policy,
            identity_method: "nagori-canonical-app-class+steam-resolver+configured-labels",
            identity_method_version: 1,
            application_version: env!("CARGO_PKG_VERSION"),
            snapshot_scope: "single_operation_sqlite_read_transaction_and_pinned_clock",
            reusable_snapshot_token: None,
            recording_start_ts: recording_start,
            schema_versions: schema.keys().copied().collect(),
        },
        limits: Limits {
            max_calendar_days: MAX_DAYS,
            max_activity_rows: MAX_ACTIVITY_ROWS,
            max_json_bytes: MAX_JSON_BYTES,
            returned_activity_rows,
            truncated: false,
        },
        days,
    })
}
fn amounts(rows: &[activity::DailyActivity], date: &str) -> Vec<ActivityAmount> {
    rows.iter()
        .filter(|r| r.date == date)
        .map(|r| ActivityAmount {
            activity: ActivityId {
                kind: if r.kind == "domain" {
                    ActivityKind::Domain
                } else {
                    ActivityKind::App
                },
                key: r.key.clone(),
            },
            name: r.label.clone(),
            focused_seconds: r.focused_seconds,
        })
        .collect()
}
fn capability(enabled: bool, positive: i64, a: i64, b: i64, migration: Option<i64>) -> Capability {
    let (state, basis) = if !enabled {
        (Availability::Disabled, "current_privacy_configuration")
    } else if positive > 0 {
        (
            Availability::Available,
            "positive_recorded_evidence_not_continuous_collection",
        )
    } else {
        (
            Availability::Unknown,
            "runtime_capability_history_not_recorded",
        )
    };
    let schema_support = if migration.is_some_and(|t| b <= t) {
        Availability::NotSupportedHistorically
    } else if migration.is_some_and(|t| a < t && t < b) {
        Availability::PartiallyAvailable
    } else if migration.is_some() {
        Availability::Available
    } else {
        Availability::Unknown
    };
    Capability {
        state,
        schema_support,
        schema_available_since: migration,
        basis,
    }
}
fn recorded_state(seconds: i64, observed: i64, capability: Availability) -> Seconds {
    if seconds > 0 {
        Seconds {
            state: Availability::Available,
            seconds: Some(seconds),
        }
    } else {
        Seconds {
            state: if observed == 0 {
                Availability::NotObserved
            } else {
                capability
            },
            seconds: None,
        }
    }
}
fn timezone() -> Option<String> {
    std::env::var("TZ")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::fs::read_link("/etc/localtime").ok().and_then(|p| {
                p.to_str()
                    .and_then(|s| s.split("zoneinfo/").nth(1))
                    .map(str::to_owned)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{report, storage::IntervalKind};
    use chrono::{Duration, Local};

    fn args(date: NaiveDate) -> DailyArgs {
        DailyArgs {
            from: date.to_string(),
            through: date.to_string(),
            format: JsonFormat::Json,
            include_current: false,
            method_version: 1,
        }
    }
    fn fixture() -> (tempfile::TempDir, Storage, Config, NaiveDate, i64) {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::default();
        let store = Storage::open(Some(&dir.path().join("activity.db")), &cfg).unwrap();
        let date = Local::now().date_naive() - Duration::days(7);
        let at = activity::midnight(date).unwrap();
        (dir, store, cfg, date, at)
    }
    fn focus(s: &Storage, app: &str, a: i64, b: i64) {
        let id = s
            .start_interval(IntervalKind::Focused, app, None, None, a)
            .unwrap();
        s.close_interval(id, b).unwrap();
    }
    fn observed(s: &mut Storage, a: i64, b: i64) {
        let run = s.start_daemon_run(a).unwrap();
        s.finish_daemon_run(run.run_id, b).unwrap();
    }
    fn summary(s: &Storage, c: &Config, a: &DailyArgs) -> DailyReport {
        daily(s, c, &mut SteamResolver::default(), a).unwrap()
    }

    #[test]
    fn policy_provenance_is_unknown_for_old_rows_and_explicit_for_mixed_ranges() {
        let (_dir, mut s, c, date, a) = fixture();
        let b = activity::midnight(date.succ_opt().unwrap()).unwrap();
        observed(&mut s, a, b);
        focus(&s, "old-app", a + 100, a + 200);
        let old = summary(&s, &c, &args(date));
        assert_eq!(old.provenance.collection_policy, Availability::Unknown);
        assert_eq!(old.provenance.collection_policy_version, None);
        s.enable_event_focus_policy();
        focus(&s, "new-app", a + 200, a + 210);
        let mixed = summary(&s, &c, &args(date));
        assert_eq!(
            mixed.provenance.collection_policy,
            Availability::PartiallyAvailable
        );
        assert_eq!(mixed.provenance.collection_policy_version, None);
        assert_eq!(mixed.days[0].focus_policy.unknown_policy_seconds, 100);
        assert_eq!(mixed.days[0].focus_policy.recorded_focus_seconds, 110);
        assert!(
            mixed.days[0]
                .uncertainty
                .contains(&"collection_policy_eras_not_directly_comparable")
        );
        assert_eq!(mixed.days[0].foreground.seconds, Some(110));
        let next = date.succ_opt().unwrap();
        let next_end = activity::midnight(next.succ_opt().unwrap()).unwrap();
        observed(&mut s, b, next_end);
        focus(&s, "new-app", b + 100, b + 110);
        let new = summary(&s, &c, &args(next));
        assert_eq!(new.provenance.collection_policy, Availability::Available);
        assert_eq!(
            new.provenance.collection_policy_version.as_deref(),
            Some(crate::storage::EVENT_FOCUS_POLICY)
        );
        assert!(
            !new.days[0]
                .uncertainty
                .contains(&"historical_collection_policy_unknown")
        );
        assert_eq!(new.days[0].foreground.seconds, Some(10));
    }

    #[test]
    fn canonical_and_exclusive_views_reconcile_with_production_reports() {
        let (_dir, mut s, c, date, a) = fixture();
        let end = activity::midnight(date.succ_opt().unwrap()).unwrap();
        observed(&mut s, a, end);
        focus(&s, "firefox", a + 100, a + 400);
        focus(&s, "code", a + 500, a + 620);
        s.record_browser_state("test", "firefox", Some("example.org"), a + 150)
            .unwrap();
        s.record_browser_state("test", "firefox", None, a + 210)
            .unwrap();
        let out = summary(&s, &c, &args(date));
        let d = &out.days[0];
        assert_eq!(d.foreground.seconds, Some(420));
        assert_eq!(d.observed_seconds, end - a);
        assert_eq!(d.unknown_seconds, 0);
        assert_eq!(
            d.exclusive_composition
                .as_ref()
                .unwrap()
                .iter()
                .map(|r| r.focused_seconds)
                .sum::<i64>(),
            420
        );
        let domain = d
            .exclusive_composition
            .as_ref()
            .unwrap()
            .iter()
            .find(|r| r.activity.kind == ActivityKind::Domain)
            .unwrap();
        assert_eq!(domain.focused_seconds, 60);
        let reference = activity::analyze(
            &s,
            &c,
            &mut SteamResolver::default(),
            a,
            end,
            date.succ_opt().unwrap(),
            None,
        )
        .unwrap();
        for row in &reference.daily_activity {
            let amount = d
                .exclusive_composition
                .as_ref()
                .unwrap()
                .iter()
                .find(|r| r.activity.key == row.key)
                .unwrap();
            assert_eq!(amount.focused_seconds, row.focused_seconds);
        }
        assert_eq!(
            s.daily_totals_for_local_dates(date, 1, end).unwrap()[0].focused_seconds,
            d.recorded_foreground_seconds
        );
        assert_eq!(
            d.canonical_composition
                .as_ref()
                .unwrap()
                .iter()
                .map(|r| r.focused_seconds)
                .sum::<i64>(),
            420
        );
    }
    #[test]
    fn gaps_and_pauses_are_not_foreground_or_idle_zeros() {
        let (_dir, mut s, c, date, a) = fixture();
        observed(&mut s, a, a + 600);
        focus(&s, "code", a, a + 600);
        s.conn.execute("INSERT INTO unobserved_intervals(kind,started_at,ended_at) VALUES('unobserved',?1,?2)",[a+100,a+200]).unwrap();
        s.conn
            .execute(
                "INSERT INTO session_intervals(kind,started_at,ended_at) VALUES('idle',?1,?2)",
                [a + 300, a + 400],
            )
            .unwrap();
        s.conn
            .execute(
                "INSERT INTO session_intervals(kind,started_at,ended_at) VALUES('locked',?1,?2)",
                [a + 350, a + 450],
            )
            .unwrap();
        let r = summary(&s, &c, &args(date));
        let d = &r.days[0];
        assert_eq!(d.observed_seconds, 500);
        assert_eq!(d.foreground.seconds, Some(350));
        assert_eq!(d.excluded_foreground_seconds, 250);
        assert_eq!(d.idle.seconds, Some(100));
        assert_eq!(d.locked.seconds, Some(100));
        assert_eq!(d.state, Availability::PartiallyAvailable);
        assert_eq!(d.observed_seconds + d.unknown_seconds, d.evaluated_seconds);
    }
    #[test]
    fn unknown_empty_history_and_observed_zero_are_distinct() {
        let (_dir, mut s, c, date, a) = fixture();
        let empty = summary(&s, &c, &args(date));
        assert_eq!(empty.state, ResultState::Unavailable);
        assert_eq!(empty.days[0].foreground.seconds, None);
        assert!(empty.days[0].canonical_composition.is_none());
        assert_eq!(empty.days[0].idle.seconds, None);
        observed(
            &mut s,
            a,
            activity::midnight(date.succ_opt().unwrap()).unwrap(),
        );
        let zero = summary(&s, &c, &args(date));
        assert_eq!(zero.days[0].foreground.seconds, Some(0));
        assert_eq!(zero.days[0].foreground.state, Availability::ObservedZero);
        assert!(
            zero.days[0]
                .canonical_composition
                .as_ref()
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            zero.days[0].capabilities.browser_domains.schema_support,
            Availability::NotSupportedHistorically
        );
    }
    #[test]
    fn cross_midnight_and_zero_duration_partition_without_loss() {
        let (_dir, s, c, date, _a) = fixture();
        let next = activity::midnight(date.succ_opt().unwrap()).unwrap();
        focus(&s, "code", next - 10, next + 20);
        focus(&s, "empty", next + 40, next + 40);
        let mut a = args(date);
        a.through = date.succ_opt().unwrap().to_string();
        let r = summary(&s, &c, &a);
        assert_eq!(r.days.len(), 2);
        assert_eq!(r.days[0].foreground.seconds, Some(10));
        assert_eq!(r.days[1].foreground.seconds, Some(20));
        assert_eq!(
            r.days[0].calendar_bounds.end_exclusive_ts,
            r.days[1].calendar_bounds.start_ts
        );
        assert_eq!(
            r.days[0].recorded_foreground_seconds + r.days[1].recorded_foreground_seconds,
            30
        );
    }
    #[test]
    fn current_day_requires_opt_in_and_is_cutoff_bounded() {
        let (_dir, mut s, c, _date, _a) = fixture();
        let today = Local::now().date_naive();
        let start = activity::midnight(today).unwrap();
        observed(&mut s, start, clock::unix_now());
        let mut a = args(today);
        assert!(daily(&s, &c, &mut SteamResolver::default(), &a).is_err());
        a.include_current = true;
        let r = summary(&s, &c, &a);
        let d = &r.days[0];
        assert!(!d.completed);
        assert_eq!(d.actual_bounds.end_exclusive_ts, r.analysis_cutoff_ts);
        assert_eq!(d.evaluated_seconds, d.observed_seconds + d.unknown_seconds);
        assert!(d.calendar_day_seconds > d.evaluated_seconds);
    }
    #[test]
    fn strict_ranges_methods_and_historical_capabilities() {
        let today = NaiveDate::from_ymd_opt(2026, 10, 28).unwrap();
        let mut a = args(today - Duration::days(1));
        a.from = "2026-10-1".into();
        assert!(range(&a, today).is_err());
        a.from = "2026-10-28".into();
        assert!(range(&a, today).is_err());
        a.from = "2026-09-01".into();
        assert!(range(&a, today).is_err());
        a.from = "2026-10-29".into();
        a.through = a.from.clone();
        a.include_current = true;
        assert!(range(&a, today).is_err());
        a = args(today - Duration::days(1));
        a.from = (today - Duration::days(31)).to_string();
        assert_eq!(range(&a, today).unwrap().days, 31);
        a.method_version = 99;
        assert!(matches!(
            range(&a, today),
            Err(ErrorCode::UnsupportedMethod)
        ));
        assert_eq!(
            capability(true, 0, 10, 20, Some(30)).schema_support,
            Availability::NotSupportedHistorically
        );
        assert_eq!(
            capability(true, 0, 10, 40, Some(30)).schema_support,
            Availability::PartiallyAvailable
        );
        assert_eq!(
            capability(true, 0, 10, 20, Some(30)).state,
            Availability::Unknown
        );
        assert_eq!(
            capability(true, 0, 40, 50, Some(30)).state,
            Availability::Unknown
        );
        assert_eq!(
            capability(true, 2, 10, 20, Some(30)).state,
            Availability::Available
        );
        assert_eq!(
            capability(false, 0, 40, 50, Some(30)).state,
            Availability::Disabled
        );
    }
    #[test]
    fn disabled_domains_do_not_change_canonical_focus() {
        let (_dir, mut s, mut c, date, a) = fixture();
        focus(&s, "firefox", a + 100, a + 300);
        s.record_browser_state("test", "firefox", Some("example.org"), a + 100)
            .unwrap();
        c.privacy.browser_domains = false;
        let r = summary(&s, &c, &args(date));
        assert_eq!(
            r.days[0].capabilities.browser_domains.state,
            Availability::Disabled
        );
        assert!(
            r.days[0]
                .exclusive_composition
                .as_ref()
                .unwrap()
                .iter()
                .all(|r| r.activity.kind == ActivityKind::App)
        );
        assert_eq!(r.days[0].foreground.seconds, Some(200));
    }
    #[test]
    fn overlapping_legacy_focus_abstains_instead_of_double_counting() {
        let (_dir, s, c, date, a) = fixture();
        focus(&s, "a", a + 100, a + 300);
        focus(&s, "b", a + 200, a + 400);
        let r = summary(&s, &c, &args(date));
        assert_eq!(r.days[0].state, Availability::InsufficientEvidence);
        assert_eq!(r.days[0].foreground.seconds, None);
        assert_eq!(r.days[0].recorded_foreground_seconds, 400);
        assert_eq!(r.limits.returned_activity_rows, 0);
    }
    #[test]
    fn read_snapshot_allows_live_writes_and_rolls_back_errors() {
        let (_dir, s, c, date, a) = fixture();
        focus(&s, "code", a, a + 20);
        let reader = Storage::open_read_only(Some(s.path()), &c).unwrap();
        reader
            .read_snapshot(|| {
                let first = summary(&reader, &c, &args(date));
                focus(&s, "code", a + 30, a + 50);
                let second = summary(&reader, &c, &args(date));
                assert_eq!(
                    first.days[0].recorded_foreground_seconds,
                    second.days[0].recorded_foreground_seconds
                );
                Ok(())
            })
            .unwrap();
        assert_eq!(
            summary(&reader, &c, &args(date)).days[0].recorded_foreground_seconds,
            40
        );
        let mut bad = args(date);
        bad.method_version = 2;
        assert!(daily(&reader, &c, &mut SteamResolver::default(), &bad).is_err());
        assert!(reader.conn.is_autocommit());
        assert!(
            report::widget_summary_for_period(
                &reader,
                &mut SteamResolver::default(),
                &c,
                report::Lens::Day,
                0
            )
            .is_ok()
        );
    }
    #[test]
    fn canonical_identity_and_invalid_closed_intervals_use_shared_rules() {
        let (_dir, s, c, date, a) = fixture();
        focus(&s, "zen-bin", a + 10, a + 20);
        focus(&s, "zen", a + 30, a + 40);
        // Storage clamps an end preceding its start to a zero-length interval.
        focus(&s, "invalid", a + 50, a + 45);
        let r = summary(&s, &c, &args(date));
        let rows = r.days[0].canonical_composition.as_ref().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].activity.key, "zen");
        assert_eq!(rows[0].focused_seconds, 20);
    }

    #[test]
    fn serialized_byte_limit_includes_the_output_newline() {
        let (_dir, s, c, date, _) = fixture();
        for over in [false, true] {
            let mut report = summary(&s, &c, &args(date));
            report.timezone = Some(String::new());
            let mut response = Response::Ok {
                report: Box::new(report),
            };
            let base = serde_json::to_vec_pretty(&response).unwrap().len();
            if let Response::Ok { report } = &mut response {
                report.timezone = Some("x".repeat(MAX_JSON_BYTES - base - usize::from(!over)));
            }
            assert_eq!(
                serde_json::to_vec_pretty(&response).unwrap().len() + 1,
                MAX_JSON_BYTES + usize::from(over)
            );
            assert_eq!(bounded_json(response).is_err(), over);
        }
    }

    #[test]
    fn row_limit_is_enforced_without_truncation() {
        let (_dir, s, c, date, a) = fixture();
        for i in 0..MAX_ACTIVITY_ROWS / 2 {
            focus(
                &s,
                &format!("app-{i}"),
                a + i as i64 * 2,
                a + i as i64 * 2 + 1,
            );
        }
        let at_limit = summary(&s, &c, &args(date));
        assert_eq!(at_limit.limits.returned_activity_rows, MAX_ACTIVITY_ROWS);
        focus(&s, "one-too-many", a + 5000, a + 5001);
        assert!(daily(&s, &c, &mut SteamResolver::default(), &args(date)).is_err());
        let command = Command::Daily(args(date));
        let response = execute(
            &command,
            Some(&_dir.path().join("config.toml")),
            Some(s.path()),
        );
        assert!(matches!(
            response,
            Response::Error {
                error: ExplorationError {
                    code: ErrorCode::ResponseTooLarge,
                    ..
                }
            }
        ));
        assert!(s.conn.is_autocommit());
    }
}
