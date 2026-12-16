use crate::{
    browser::{self, BrowserActivity, BrowserHistoryResolver},
    clock,
    config::Config,
    identity,
    insights::{
        self, AnalysisComparisonPeriod, AnalysisInput, AnalysisLens, AnalysisPeriod, Insight,
    },
    steam::SteamResolver,
    storage::{AppTotals, AppWorkspaceTotals, DayTotals, FocusHeatCell, Storage},
};
use anyhow::{Context, Result};
use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lens {
    Day,
    Week,
    Month,
    Year,
    Life,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppBreakdown {
    pub app_class: String,
    pub label: String,
    pub category: String,
    pub focused_seconds: i64,
    pub open_seconds: i64,
    pub share: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Period {
    pub label: String,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub offset: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct UsageReport {
    pub multitasking: crate::multitasking::MultitaskingReport,
    pub activity_analytics: crate::activity::ActivityAnalytics,
    pub generated_at: i64,
    pub query_start_ts: i64,
    pub query_end_ts: i64,
    pub today_key: String,
    pub lens: Lens,
    pub lens_label: &'static str,
    pub period: Period,
    pub total_focused_seconds: i64,
    pub total_open_seconds: i64,
    pub total_elapsed_seconds: i64,
    pub total_observed_seconds: i64,
    pub total_idle_seconds: i64,
    pub total_locked_seconds: i64,
    pub total_sleep_seconds: i64,
    pub total_unobserved_seconds: i64,
    pub rows: Vec<AppTotals>,
    pub apps: Vec<AppBreakdown>,
    pub browser_activity: Vec<BrowserActivity>,
    pub daily: Vec<DayTotals>,
    pub heatmap: Vec<FocusHeatCell>,
    pub insights: Vec<Insight>,
    pub predictions: Vec<crate::insights::Prediction>,
    pub widget_insight: Option<WidgetInsight>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InsightsReport {
    pub schema_version: u32,
    pub generated_at: i64,
    pub query_start_ts: i64,
    pub query_end_ts: i64,
    pub lens: Lens,
    pub lens_label: &'static str,
    pub period: Period,
    pub totals: InsightsTotals,
    pub insights: Vec<Insight>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InsightsTotals {
    pub focused_seconds: i64,
    pub open_seconds: i64,
    pub idle_seconds: i64,
    pub locked_seconds: i64,
    pub sleep_seconds: i64,
    pub unobserved_seconds: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct WidgetInsight {
    pub title: String,
    pub value: String,
    pub tone: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WidgetSummaryReport {
    pub total_multitasked_seconds: i64,
    pub schema_version: u32,
    pub generated_at: i64,
    pub query_start_ts: i64,
    pub query_end_ts: i64,
    pub today_key: String,
    pub lens: Lens,
    pub lens_label: &'static str,
    pub period: Period,
    pub total_focused_seconds: i64,
    pub total_open_seconds: i64,
    pub total_elapsed_seconds: i64,
    pub total_observed_seconds: i64,
    pub total_idle_seconds: i64,
    pub total_locked_seconds: i64,
    pub total_sleep_seconds: i64,
    pub total_unobserved_seconds: i64,
    pub top_app: Option<AppBreakdown>,
    pub display_value: String,
    pub tooltip: String,
    pub status_text: String,
}

impl Lens {
    pub const ALL: [Self; 5] = [Self::Day, Self::Week, Self::Month, Self::Year, Self::Life];

    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "DAY",
            Self::Week => "WEEK",
            Self::Month => "MONTH",
            Self::Year => "YEAR",
            Self::Life => "LIFE",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Day => "Today",
            Self::Week => "Last 7 Days",
            Self::Month => "Last 30 Days",
            Self::Year => "This Year",
            Self::Life => "Lifetime",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Day => 0,
            Self::Week => 1,
            Self::Month => 2,
            Self::Year => 3,
            Self::Life => 4,
        }
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL[index.min(Self::ALL.len() - 1)]
    }

    pub fn next(self) -> Self {
        Self::from_index((self.index() + 1) % Self::ALL.len())
    }

    pub fn previous(self) -> Self {
        if self.index() == 0 {
            Self::Life
        } else {
            Self::from_index(self.index() - 1)
        }
    }

    pub fn history_days(self) -> u32 {
        match self {
            Self::Day => 7,
            Self::Week => 7,
            Self::Month => 30,
            Self::Year | Self::Life => 90,
        }
    }
}

pub fn usage_report(
    storage: &Storage,
    steam: &mut SteamResolver,
    config: &Config,
    lens: Lens,
    days: u32,
) -> Result<UsageReport> {
    usage_report_for_period_with_days(storage, steam, config, lens, 0, Some(days.max(1)))
}

pub fn usage_report_for_period(
    storage: &Storage,
    steam: &mut SteamResolver,
    config: &Config,
    lens: Lens,
    offset: i32,
) -> Result<UsageReport> {
    usage_report_for_period_with_days(storage, steam, config, lens, offset, None)
}

pub fn usage_report_for_period_with_days(
    storage: &Storage,
    steam: &mut SteamResolver,
    config: &Config,
    lens: Lens,
    offset: i32,
    trailing_days_override: Option<u32>,
) -> Result<UsageReport> {
    storage.read_snapshot(|| {
        usage_report_in_snapshot(storage, steam, config, lens, offset, trailing_days_override)
    })
}

pub fn insights_report_for_period(
    storage: &Storage,
    steam: &mut SteamResolver,
    config: &Config,
    lens: Lens,
    offset: i32,
) -> Result<InsightsReport> {
    usage_report_for_period(storage, steam, config, lens, offset).map(InsightsReport::from)
}

pub fn widget_summary_for_period(
    storage: &Storage,
    steam: &mut SteamResolver,
    config: &Config,
    lens: Lens,
    offset: i32,
) -> Result<WidgetSummaryReport> {
    storage.read_snapshot(|| {
        widget_summary_for_period_in_snapshot(storage, steam, config, lens, offset)
    })
}

fn widget_summary_for_period_in_snapshot(
    storage: &Storage,
    steam: &mut SteamResolver,
    config: &Config,
    lens: Lens,
    offset: i32,
) -> Result<WidgetSummaryReport> {
    let period = period_for_storage(storage, lens, offset)?;
    let rows = steam.resolve_totals(rows_for_period(storage, lens, &period)?);
    let total_focused_seconds = focused_total(&rows);
    let total_open_seconds = open_total(&rows);
    let session_totals = storage.session_totals_between(period.start_ts, period.query_end_ts)?;
    let total_elapsed_seconds = period.query_end_ts.saturating_sub(period.start_ts).max(0);
    let total_observed_seconds =
        storage.observed_seconds_between(period.start_ts, period.query_end_ts)?;
    let top_app = rows.iter().find(|row| row.focused_seconds > 0).map(|row| {
        let label = config.app_label(&row.app_class, || app_label(&row.app_class));
        let category = config.app_category(&row.app_class);
        AppBreakdown {
            app_class: row.app_class.clone(),
            label,
            category,
            focused_seconds: row.focused_seconds,
            open_seconds: row.open_seconds,
            share: crate::analytics::ratio(row.focused_seconds, total_focused_seconds.max(1)),
        }
    });
    let display_value = format_duration(total_focused_seconds);
    let period_label = period.meta.label.clone();
    let tooltip = match top_app.as_ref() {
        Some(app) if total_focused_seconds > 0 => format!(
            "{period_label}: {} focused\nObserved: {}\nTop: {} ({})",
            format_duration(total_focused_seconds),
            format_duration(total_observed_seconds),
            app.label,
            format_duration(app.focused_seconds)
        ),
        _ => format!("{period_label}: no focused time"),
    };
    let status_text = match top_app.as_ref() {
        Some(app) if total_focused_seconds > 0 => format!(
            "{} focused, top {}",
            format_duration(total_focused_seconds),
            app.label
        ),
        _ => "No focused time".to_string(),
    };

    Ok(WidgetSummaryReport {
        total_multitasked_seconds: storage
            .multitasked_seconds_between(period.start_ts, period.query_end_ts)?,
        schema_version: 1,
        generated_at: clock::unix_now(),
        query_start_ts: period.start_ts,
        query_end_ts: period.query_end_ts,
        today_key: clock::local_now().format("%Y-%m-%d").to_string(),
        lens,
        lens_label: lens.label(),
        period: period.meta,
        total_focused_seconds,
        total_open_seconds,
        total_elapsed_seconds,
        total_observed_seconds,
        total_idle_seconds: session_totals.idle_seconds,
        total_locked_seconds: session_totals.locked_seconds,
        total_sleep_seconds: session_totals.sleep_seconds,
        total_unobserved_seconds: (total_elapsed_seconds - total_observed_seconds).max(0),
        top_app,
        display_value,
        tooltip,
        status_text,
    })
}

fn usage_report_in_snapshot(
    storage: &Storage,
    steam: &mut SteamResolver,
    config: &Config,
    lens: Lens,
    offset: i32,
    trailing_days_override: Option<u32>,
) -> Result<UsageReport> {
    let period = period_for_storage(storage, lens, offset)?;
    let baseline_end = Local
        .timestamp_opt(period.query_end_ts, 0)
        .single()
        .context("invalid report cutoff")?
        .date_naive();
    let context = crate::activity::AnalysisContext::load(
        storage,
        config,
        steam,
        period.start_ts,
        period.query_end_ts,
        baseline_end,
    )?;
    let rows = steam.resolve_totals(rows_for_period(storage, lens, &period)?);
    let daily = daily_for_period(storage, lens, &period, trailing_days_override)?;
    let total_focused_seconds = focused_total(&rows);
    let total_open_seconds = open_total(&rows);
    let session_totals = storage.session_totals_between(period.start_ts, period.query_end_ts)?;
    let total_elapsed_seconds = period.query_end_ts.saturating_sub(period.start_ts).max(0);
    let total_observed_seconds = context
        .observation
        .covered(period.start_ts, period.query_end_ts);
    let today_key = clock::local_now().format("%Y-%m-%d").to_string();
    let selected_day_key = selected_day_key(lens, &period, &daily, &today_key);
    let apps = app_breakdown_with_config(&rows, 6, config);
    let rollups = storage.focused_rollups_from_metadata(
        period.start_ts,
        period.query_end_ts,
        8,
        64,
        &context.metadata,
    )?;
    let browser_activity = browser_activity_for_period(
        storage,
        config,
        period.start_ts,
        period.query_end_ts,
        &context,
    )?;
    let heatmap = rollups.heatmap;
    let focus_intervals = rollups
        .focus_intervals
        .into_iter()
        .map(|mut interval| {
            interval.app_class = steam.resolve_class(&interval.app_class);
            interval
        })
        .collect::<Vec<_>>();
    let workspaces = rollups.workspaces;
    let app_workspaces = resolve_app_workspace_totals(rollups.app_workspaces, steam);
    let previous_period = previous_period_comparison(storage, steam, lens, &period)?;
    let mut insights = insights::analyze(AnalysisInput {
        rows: &rows,
        daily: &daily,
        heatmap: &heatmap,
        focus_intervals: &focus_intervals,
        workspaces: &workspaces,
        app_workspaces: &app_workspaces,
        today_key: &today_key,
        selected_day_key: &selected_day_key,
        period: AnalysisPeriod {
            lens: lens.into(),
            label: &period.meta.label,
            start_date: period.meta.start_date.as_deref(),
            end_date: period.meta.end_date.as_deref(),
        },
        previous_period,
        total_focused_seconds,
        observed_seconds: total_observed_seconds,
        elapsed_seconds: total_elapsed_seconds,
        continuity: Some(&context.observation),
        pauses: Some(&context.pauses),
        total_open_seconds,
        total_idle_seconds: session_totals.idle_seconds,
        total_locked_seconds: session_totals.locked_seconds,
        total_sleep_seconds: session_totals.sleep_seconds,
        total_unobserved_seconds: (total_elapsed_seconds - total_observed_seconds).max(0),
    });
    if lens == Lens::Day && offset == 0 {
        insights.retain(|i| i.kind != insights::InsightKind::DayComparison);
        if let Some(pace) = crate::activity::same_time_from_context(&context, period.query_end_ts)?
        {
            insights.insert(0, pace);
        }
    }
    let activity_analytics = crate::activity::analyze_context(
        &context,
        config,
        period.start_ts,
        period.query_end_ts,
        baseline_end,
        None,
        false,
    )?;
    let prediction_ready = period.query_end_ts - period.start_ts >= 120
        && context
            .observation
            .covered(period.query_end_ts - 120, period.query_end_ts)
            >= 90
        && context
            .pauses
            .covered(period.query_end_ts - 120, period.query_end_ts)
            == 0;
    let predictions = if offset == 0 && prediction_ready {
        activity_analytics
            .predictions
            .iter()
            .filter(|item| {
                item.supporting.activity_kind.as_deref() != Some("domain")
                    || context
                        .domain_observation
                        .covered(period.query_end_ts - 120, period.query_end_ts)
                        >= 90
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    insights.splice(0..0, activity_analytics.insights.clone());
    let multitasking = storage.multitasking_from_metadata(
        period.start_ts,
        period.query_end_ts,
        &context.metadata,
        config,
        lens == Lens::Day,
    )?;
    if let Some(audio) = crate::context_insights::audio(
        &multitasking,
        total_focused_seconds,
        config,
        period.meta.start_date.as_deref(),
        period.meta.end_date.as_deref(),
    ) {
        insights.insert(0, audio);
    }
    apply_configured_insight_labels(&mut insights, config);
    insights.retain(insights::meaningful_subject);
    insights::rank_findings(&mut insights);

    let generated_at = clock::unix_now();
    let widget_insight = widget_insight_for(&insights, generated_at);

    Ok(UsageReport {
        predictions,
        multitasking,
        activity_analytics,
        generated_at,
        query_start_ts: period.start_ts,
        query_end_ts: period.query_end_ts,
        today_key,
        lens,
        lens_label: lens.label(),
        period: period.meta,
        total_focused_seconds,
        total_open_seconds,
        total_elapsed_seconds,
        total_observed_seconds,
        total_idle_seconds: session_totals.idle_seconds,
        total_locked_seconds: session_totals.locked_seconds,
        total_sleep_seconds: session_totals.sleep_seconds,
        total_unobserved_seconds: (total_elapsed_seconds - total_observed_seconds).max(0),
        rows,
        apps,
        browser_activity,
        daily,
        heatmap,
        insights,
        widget_insight,
    })
}

impl From<UsageReport> for InsightsReport {
    fn from(report: UsageReport) -> Self {
        Self {
            schema_version: 1,
            generated_at: report.generated_at,
            query_start_ts: report.query_start_ts,
            query_end_ts: report.query_end_ts,
            lens: report.lens,
            lens_label: report.lens_label,
            period: report.period,
            totals: InsightsTotals {
                focused_seconds: report.total_focused_seconds,
                open_seconds: report.total_open_seconds,
                idle_seconds: report.total_idle_seconds,
                locked_seconds: report.total_locked_seconds,
                sleep_seconds: report.total_sleep_seconds,
                unobserved_seconds: report.total_unobserved_seconds,
            },
            insights: report.insights,
        }
    }
}

fn rows_for_period(storage: &Storage, lens: Lens, period: &PeriodBounds) -> Result<Vec<AppTotals>> {
    if lens == Lens::Life {
        return storage.totals_all_time();
    }
    storage.totals_between(period.start_ts, period.query_end_ts)
}

pub fn focused_total(rows: &[AppTotals]) -> i64 {
    rows.iter().map(|row| row.focused_seconds).sum()
}

pub fn open_total(rows: &[AppTotals]) -> i64 {
    rows.iter().map(|row| row.open_seconds).sum()
}

pub fn app_breakdown(rows: &[AppTotals], max_items: usize) -> Vec<AppBreakdown> {
    app_breakdown_with_labeler(rows, max_items, |app_class| {
        (app_label(app_class), "neutral".to_string())
    })
}

pub fn app_breakdown_with_config(
    rows: &[AppTotals],
    max_items: usize,
    config: &Config,
) -> Vec<AppBreakdown> {
    app_breakdown_with_labeler(rows, max_items, |app_class| {
        (
            config.app_label(app_class, || app_label(app_class)),
            config.app_category(app_class),
        )
    })
}

fn app_breakdown_with_labeler<F>(
    rows: &[AppTotals],
    max_items: usize,
    mut labeler: F,
) -> Vec<AppBreakdown>
where
    F: FnMut(&str) -> (String, String),
{
    let total = focused_total(rows).max(1) as f64;
    let max_items = max_items.max(1);
    let mut apps = Vec::new();

    let head_count = if rows.len() > max_items {
        max_items.saturating_sub(1)
    } else {
        max_items
    };

    for row in rows.iter().take(head_count) {
        if row.focused_seconds <= 0 {
            continue;
        }
        let (label, category) = labeler(&row.app_class);
        apps.push(AppBreakdown {
            app_class: row.app_class.clone(),
            label,
            category,
            focused_seconds: row.focused_seconds,
            open_seconds: row.open_seconds,
            share: row.focused_seconds as f64 / total,
        });
    }

    let other_focused = rows
        .iter()
        .skip(head_count)
        .map(|row| row.focused_seconds.max(0))
        .sum::<i64>();
    let other_open = rows
        .iter()
        .skip(head_count)
        .map(|row| row.open_seconds.max(0))
        .sum::<i64>();
    if other_focused > 0 {
        apps.push(AppBreakdown {
            app_class: "Other".to_string(),
            label: "Other".to_string(),
            category: "mixed".to_string(),
            focused_seconds: other_focused,
            open_seconds: other_open,
            share: other_focused as f64 / total,
        });
    }

    apps
}

pub fn app_label(app_class: &str) -> String {
    identity::display_name(app_class)
}

pub fn widget_insight_for(insights: &[Insight], generated_at: i64) -> Option<WidgetInsight> {
    let candidates = insights
        .iter()
        .filter(|insight| {
            !matches!(insight.tone, insights::InsightTone::Neutral)
                || matches!(
                    insight.category,
                    insights::InsightCategory::Patterns
                        | insights::InsightCategory::FocusQuality
                        | insights::InsightCategory::SystemSignals
                )
        })
        .collect::<Vec<_>>();
    let candidates = if candidates.is_empty() {
        insights.iter().collect::<Vec<_>>()
    } else {
        candidates
    };
    if candidates.is_empty() {
        return None;
    }

    let index = (generated_at.div_euclid(300) as usize) % candidates.len();
    let insight = candidates[index];
    let text = format!("{}: {}", insight.title, insight.value);
    Some(WidgetInsight {
        title: insight.title.clone(),
        value: insight.value.clone(),
        tone: format!("{:?}", insight.tone).to_lowercase(),
        text,
    })
}

impl From<Lens> for AnalysisLens {
    fn from(value: Lens) -> Self {
        match value {
            Lens::Day => Self::Day,
            Lens::Week => Self::Week,
            Lens::Month => Self::Month,
            Lens::Year => Self::Year,
            Lens::Life => Self::Life,
        }
    }
}

pub fn activity_detail(
    storage: &Storage,
    steam: &mut SteamResolver,
    config: &Config,
    lens: Lens,
    offset: i32,
    kind: &str,
    key: &str,
) -> Result<crate::activity::ActivityAnalytics> {
    storage.read_snapshot(|| {
        activity_detail_in_snapshot(storage, steam, config, lens, offset, kind, key)
    })
}

fn activity_detail_in_snapshot(
    storage: &Storage,
    steam: &mut SteamResolver,
    config: &Config,
    lens: Lens,
    offset: i32,
    kind: &str,
    key: &str,
) -> Result<crate::activity::ActivityAnalytics> {
    let period = period_for_storage(storage, lens, offset)?;
    let baseline_end = if offset == 0 {
        clock::local_now().date_naive()
    } else {
        Local
            .timestamp_opt(period.query_end_ts, 0)
            .single()
            .context("invalid period end")?
            .date_naive()
    };
    crate::activity::analyze(
        storage,
        config,
        steam,
        period.start_ts,
        period.query_end_ts,
        baseline_end,
        Some((kind, key)),
    )
}

pub(crate) fn period_for_storage(
    storage: &Storage,
    lens: Lens,
    offset: i32,
) -> Result<PeriodBounds> {
    let mut period = period_for_lens(lens, offset)?;
    if lens == Lens::Life {
        period.start_ts = storage.recording_start()?.unwrap_or(period.query_end_ts);
    }
    Ok(period)
}

pub(crate) struct PeriodBounds {
    pub(crate) meta: Period,
    start_date: Option<NaiveDate>,
    day_count: usize,
    pub(crate) start_ts: i64,
    pub(crate) query_end_ts: i64,
}

fn period_for_lens(lens: Lens, offset: i32) -> Result<PeriodBounds> {
    let now = clock::local_now();
    let today = now.date_naive();
    let offset = offset.min(0);

    if lens == Lens::Life {
        return Ok(PeriodBounds {
            meta: Period {
                label: "Lifetime".to_string(),
                start_date: None,
                end_date: None,
                offset: 0,
            },
            start_date: None,
            day_count: 90,
            start_ts: 0,
            query_end_ts: now.timestamp(),
        });
    }

    let (start_date, end_date, label) = match lens {
        Lens::Day => {
            let start = today + Duration::days(offset as i64);
            let label = if offset == 0 {
                "Today".to_string()
            } else if offset == -1 {
                "Yesterday".to_string()
            } else {
                start.format("%b %-d, %Y").to_string()
            };
            (start, start + Duration::days(1), label)
        }
        Lens::Week => {
            if offset == 0 {
                let start = today - Duration::days(6);
                (start, today + Duration::days(1), "Last 7 days".to_string())
            } else {
                let days_from_monday = today.weekday().num_days_from_monday() as i64;
                let current_start = today - Duration::days(days_from_monday);
                let start = current_start + Duration::weeks(offset as i64);
                (
                    start,
                    start + Duration::days(7),
                    format!("Week of {}", start.format("%b %-d, %Y")),
                )
            }
        }
        Lens::Month => {
            if offset == 0 {
                let start = today - Duration::days(29);
                (start, today + Duration::days(1), "Last 30 days".to_string())
            } else {
                let current_start = NaiveDate::from_ymd_opt(today.year(), today.month(), 1)
                    .context("failed to compute month start")?;
                let start = add_months(current_start, offset)?;
                (
                    start,
                    add_months(start, 1)?,
                    start.format("%B %Y").to_string(),
                )
            }
        }
        Lens::Year => {
            let year = today.year() + offset;
            let start = NaiveDate::from_ymd_opt(year, 1, 1).context("invalid year start")?;
            let end = NaiveDate::from_ymd_opt(year + 1, 1, 1).context("invalid year end")?;
            (start, end, year.to_string())
        }
        Lens::Life => unreachable!("handled above"),
    };

    let period_start = local_midnight(start_date)?;
    let period_end = local_midnight(end_date)?;
    let query_end_ts = if offset == 0 {
        now.timestamp().min(period_end.timestamp())
    } else {
        period_end.timestamp()
    };
    let day_count = (end_date - start_date).num_days().max(1) as usize;

    Ok(PeriodBounds {
        meta: Period {
            label,
            start_date: Some(start_date.format("%Y-%m-%d").to_string()),
            end_date: Some(
                (end_date - Duration::days(1))
                    .format("%Y-%m-%d")
                    .to_string(),
            ),
            offset,
        },
        start_date: Some(start_date),
        day_count,
        start_ts: period_start.timestamp(),
        query_end_ts,
    })
}

fn daily_for_period(
    storage: &Storage,
    lens: Lens,
    period: &PeriodBounds,
    trailing_days_override: Option<u32>,
) -> Result<Vec<DayTotals>> {
    if lens == Lens::Life {
        if let Some(days) = trailing_days_override {
            return storage.daily_totals(days);
        }
        let start = Local
            .timestamp_opt(period.start_ts, 0)
            .single()
            .context("invalid recording start")?
            .date_naive();
        let end = Local
            .timestamp_opt(period.query_end_ts, 0)
            .single()
            .context("invalid recording end")?
            .date_naive();
        let days = (end - start).num_days().max(0) as usize + 1;
        return storage.daily_totals_for_local_dates(start, days, period.query_end_ts);
    }

    let Some(start_date) = period.start_date else {
        return storage.daily_totals(trailing_days_override.unwrap_or_else(|| lens.history_days()));
    };

    if lens == Lens::Day
        && let Some(days) = trailing_days_override
    {
        if period.meta.offset == 0 {
            return storage.daily_totals(days);
        }

        let days = days.max(1) as usize;
        let start_date = start_date - Duration::days(days.saturating_sub(1) as i64);
        return storage.daily_totals_for_local_dates(start_date, days, period.query_end_ts);
    }

    let day_count = if period.meta.offset == 0 {
        elapsed_day_count(
            start_date,
            period.start_ts,
            period.query_end_ts,
            period.day_count,
        )?
    } else {
        period.day_count
    };
    storage.daily_totals_for_local_dates(start_date, day_count, period.query_end_ts)
}

fn selected_day_key(
    lens: Lens,
    period: &PeriodBounds,
    daily: &[DayTotals],
    today_key: &str,
) -> String {
    if lens != Lens::Day {
        return today_key.to_string();
    }

    period
        .meta
        .start_date
        .clone()
        .or_else(|| daily.last().map(|day| day.date.clone()))
        .unwrap_or_else(|| today_key.to_string())
}

fn previous_period_comparison(
    storage: &Storage,
    steam: &mut SteamResolver,
    lens: Lens,
    period: &PeriodBounds,
) -> Result<Option<AnalysisComparisonPeriod>> {
    if !matches!(lens, Lens::Week | Lens::Month | Lens::Year) {
        return Ok(None);
    }

    let previous = period_for_storage(storage, lens, period.meta.offset.saturating_sub(1))?;
    let matched_elapsed = period.meta.offset == 0;
    let previous_query_end_ts = if matched_elapsed {
        let elapsed = period.query_end_ts.saturating_sub(period.start_ts);
        previous
            .query_end_ts
            .min(previous.start_ts.saturating_add(elapsed))
    } else {
        previous.query_end_ts
    };
    let rows =
        steam.resolve_totals(storage.totals_between(previous.start_ts, previous_query_end_ts)?);

    Ok(Some(AnalysisComparisonPeriod {
        label: previous.meta.label,
        start_date: previous.meta.start_date,
        end_date: previous.meta.end_date,
        focused_seconds: focused_total(&rows),
        matched_elapsed,
        observed_seconds: storage
            .observed_seconds_between(previous.start_ts, previous_query_end_ts)?,
        elapsed_seconds: (previous_query_end_ts - previous.start_ts).max(0),
    }))
}

fn apply_configured_insight_labels(insights: &mut [Insight], config: &Config) {
    for insight in insights {
        let Some(app_class) = insight.supporting.app_class.clone() else {
            continue;
        };
        let fallback = insight
            .supporting
            .app_label
            .clone()
            .unwrap_or_else(|| app_label(&app_class));
        let configured = config.app_label(&app_class, || fallback.clone());
        if configured == fallback {
            continue;
        }
        if !fallback.is_empty() {
            insight.value = insight.value.replacen(&fallback, &configured, 1);
        }
        insight.supporting.app_label = Some(configured);
    }
}

fn resolve_app_workspace_totals(
    rows: Vec<AppWorkspaceTotals>,
    steam: &mut SteamResolver,
) -> Vec<AppWorkspaceTotals> {
    let mut totals = std::collections::BTreeMap::<(String, String), i64>::new();
    for row in rows {
        let app_class = steam.resolve_class(&row.app_class);
        *totals.entry((row.workspace, app_class)).or_default() += row.focused_seconds.max(0);
    }

    let mut rows = totals
        .into_iter()
        .map(
            |((workspace, app_class), focused_seconds)| AppWorkspaceTotals {
                workspace,
                app_class,
                focused_seconds,
            },
        )
        .collect::<Vec<_>>();
    rows.sort_by(|left, right| {
        right
            .focused_seconds
            .cmp(&left.focused_seconds)
            .then_with(|| left.workspace.cmp(&right.workspace))
            .then_with(|| left.app_class.cmp(&right.app_class))
    });
    rows
}

fn browser_activity_for_period(
    storage: &Storage,
    config: &Config,
    start_ts: i64,
    end_ts: i64,
    context: &crate::activity::AnalysisContext,
) -> Result<Vec<BrowserActivity>> {
    if config.privacy.browser_domains {
        let domains = context.domain_totals(start_ts, end_ts);
        let rows = browser::browser_activity_from_domains(&domains, 8);
        if !rows.is_empty() {
            return Ok(rows);
        }
    }

    if !config.capture_titles() {
        return Ok(Vec::new());
    }

    let titles = storage.focused_title_totals_by_app_between(start_ts, end_ts, 32)?;
    let mut history = if config.privacy.browser_history {
        BrowserHistoryResolver::discover_zen()
    } else {
        BrowserHistoryResolver::disabled()
    };
    Ok(browser::browser_activity(&titles, &mut history, 8))
}

fn local_midnight(date: NaiveDate) -> Result<chrono::DateTime<Local>> {
    let naive = date.and_hms_opt(0, 0, 0).context("invalid date")?;
    match Local.from_local_datetime(&naive) {
        chrono::LocalResult::Single(time) => Ok(time),
        chrono::LocalResult::Ambiguous(earliest, _) => Ok(earliest),
        chrono::LocalResult::None => {
            let mut candidate = naive;
            for _ in 0..180 {
                candidate += Duration::minutes(1);
                match Local.from_local_datetime(&candidate) {
                    chrono::LocalResult::Single(time) => return Ok(time),
                    chrono::LocalResult::Ambiguous(earliest, _) => return Ok(earliest),
                    chrono::LocalResult::None => {}
                }
            }
            anyhow::bail!("failed to compute local midnight")
        }
    }
}

fn add_months(date: NaiveDate, months: i32) -> Result<NaiveDate> {
    let month_index = date.year() * 12 + date.month0() as i32 + months;
    let year = month_index.div_euclid(12);
    let month0 = month_index.rem_euclid(12);
    NaiveDate::from_ymd_opt(year, month0 as u32 + 1, 1).context("failed to compute month offset")
}

fn elapsed_day_count(
    start_date: NaiveDate,
    start_ts: i64,
    query_end_ts: i64,
    max_days: usize,
) -> Result<usize> {
    if query_end_ts <= start_ts {
        return Ok(1);
    }
    let end_ts = query_end_ts.saturating_sub(1).max(start_ts);
    let end_date = Local
        .timestamp_opt(end_ts, 0)
        .single()
        .context("failed to compute elapsed report day")?
        .date_naive();
    let days = (end_date - start_date).num_days().max(0) as usize + 1;
    Ok(days.clamp(1, max_days.max(1)))
}

pub fn format_duration(seconds: i64) -> String {
    crate::analytics::format_duration(seconds)
}

pub fn percent(value: f64) -> String {
    crate::analytics::percent(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_apps_with_other_bucket() {
        let rows = (0..8)
            .map(|index| AppTotals {
                app_class: format!("app-{index}"),
                focused_seconds: 10,
                open_seconds: 20,
            })
            .collect::<Vec<_>>();

        let grouped = app_breakdown(&rows, 6);

        assert_eq!(grouped.len(), 6);
        assert_eq!(grouped.last().unwrap().label, "Other");
        assert_eq!(grouped.last().unwrap().focused_seconds, 30);
    }

    #[test]
    fn app_breakdown_applies_config_alias_and_category() {
        let mut config = Config::default();
        config.apps.insert(
            "code".to_string(),
            crate::config::AppConfig {
                alias: Some("Editor".to_string()),
                category: Some("productive".to_string()),
            },
        );
        let rows = vec![AppTotals {
            app_class: "code".to_string(),
            focused_seconds: 60,
            open_seconds: 120,
        }];

        let grouped = app_breakdown_with_config(&rows, 6, &config);

        assert_eq!(grouped[0].label, "Editor");
        assert_eq!(grouped[0].category, "productive");
    }

    #[test]
    fn labels_package_names_compactly() {
        assert_eq!(app_label("com.mitchellh.ghostty"), "Ghostty");
        assert_eq!(app_label("org.omarchy.terminal"), "Terminal");
        assert_eq!(app_label("zen"), "Zen Browser");
    }

    #[test]
    fn previous_month_period_has_replay_label() {
        let period = period_for_lens(Lens::Month, -1).unwrap();

        assert_eq!(period.meta.offset, -1);
        assert!(period.meta.start_date.is_some());
        assert!(period.meta.end_date.is_some());
        assert_ne!(period.meta.label, "This Month");
    }

    #[test]
    fn current_week_and_month_are_rolling_windows() {
        let today = clock::local_now().date_naive();
        let week = period_for_lens(Lens::Week, 0).unwrap();
        let month = period_for_lens(Lens::Month, 0).unwrap();
        let expected_week_start = (today - Duration::days(6)).format("%Y-%m-%d").to_string();
        let expected_month_start = (today - Duration::days(29)).format("%Y-%m-%d").to_string();

        assert_eq!(week.meta.label, "Last 7 days");
        assert_eq!(
            week.meta.start_date.as_deref(),
            Some(expected_week_start.as_str())
        );
        assert_eq!(week.day_count, 7);
        assert_eq!(month.meta.label, "Last 30 days");
        assert_eq!(
            month.meta.start_date.as_deref(),
            Some(expected_month_start.as_str())
        );
        assert_eq!(month.day_count, 30);
    }

    #[test]
    fn navigation_preserves_rolling_and_calendar_periods() {
        let today = clock::local_now().date_naive();
        for lens in [Lens::Day, Lens::Week, Lens::Month, Lens::Year, Lens::Life] {
            for offset in [0, -1, -2] {
                let period = period_for_lens(lens, offset).unwrap();
                if lens == Lens::Life {
                    assert_eq!(period.meta.offset, 0);
                    assert_eq!(period.meta.label, "Lifetime");
                    continue;
                }
                assert_eq!(period.meta.offset, offset);
                let start =
                    NaiveDate::parse_from_str(period.meta.start_date.as_ref().unwrap(), "%Y-%m-%d")
                        .unwrap();
                let end =
                    NaiveDate::parse_from_str(period.meta.end_date.as_ref().unwrap(), "%Y-%m-%d")
                        .unwrap();
                assert!(start <= end);
                match lens {
                    Lens::Week if offset == 0 => {
                        assert_eq!(start, today - Duration::days(6));
                        assert_eq!(end, today);
                        assert_eq!(period.meta.label, "Last 7 days");
                    }
                    Lens::Month if offset == 0 => {
                        assert_eq!(start, today - Duration::days(29));
                        assert_eq!(end, today);
                        assert_eq!(period.meta.label, "Last 30 days");
                    }
                    Lens::Week => {
                        assert_eq!(start.weekday(), chrono::Weekday::Mon);
                        assert_eq!(end - start, Duration::days(6));
                    }
                    Lens::Month => assert_eq!(start.day(), 1),
                    Lens::Year => assert_eq!((start.month(), start.day()), (1, 1)),
                    Lens::Day => assert_eq!(start, end),
                    Lens::Life => unreachable!(),
                }
            }
        }
    }

    #[test]
    fn life_period_ignores_offsets() {
        let period = period_for_lens(Lens::Life, -12).unwrap();

        assert_eq!(period.meta.label, "Lifetime");
        assert_eq!(period.meta.offset, 0);
        assert!(period.meta.start_date.is_none());
    }

    #[test]
    fn period_bounds_expose_query_range_for_reports() {
        let period = period_for_lens(Lens::Week, -1).unwrap();

        assert!(period.start_ts < period.query_end_ts);
    }

    #[test]
    fn current_month_daily_stops_at_today_instead_of_future_dates() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = dir.path().join("nagori.db");
        let config = Config::default();
        let storage = Storage::open(Some(&db), &config)?;
        let mut steam = SteamResolver::default();

        let report = usage_report_for_period(&storage, &mut steam, &config, Lens::Month, 0)?;

        assert_eq!(
            report.daily.last().map(|day| day.date.as_str()),
            Some(report.today_key.as_str())
        );
        assert!(
            report
                .daily
                .iter()
                .all(|day| day.date.as_str() <= report.today_key.as_str())
        );

        Ok(())
    }

    #[test]
    fn month_reports_include_daily_composition_for_time_curves() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let config = Config::default();
        let mut storage = Storage::open(Some(&dir.path().join("nagori.db")), &config)?;
        let mut steam = SteamResolver::default();

        for offset in [0, -1] {
            let period = period_for_lens(Lens::Month, offset)?;
            let first_date =
                NaiveDate::parse_from_str(period.meta.start_date.as_deref().unwrap(), "%Y-%m-%d")?;
            let dates = [first_date, first_date + Duration::days(9)];
            let run = storage.start_daemon_run(period.start_ts)?;
            for (index, date) in dates.iter().enumerate() {
                let start = local_midnight(*date)?.timestamp() + 3600;
                let id = storage.start_interval(
                    crate::storage::IntervalKind::Focused,
                    if index == 0 { "editor" } else { "browser" },
                    None,
                    None,
                    start,
                )?;
                storage.close_interval(id, start + 1200 + index as i64 * 600)?;
            }
            storage.finish_daemon_run(run.run_id, period.query_end_ts)?;
            let report =
                usage_report_for_period(&storage, &mut steam, &config, Lens::Month, offset)?;
            let rows = &report.activity_analytics.daily_activity;
            for date in dates {
                assert!(
                    rows.iter().any(|row| row.date == date.to_string()),
                    "Month offset {offset} must supply daily rows for {date}"
                );
            }
            assert_eq!(
                rows.iter().map(|row| row.focused_seconds).sum::<i64>(),
                report.total_focused_seconds
            );
            assert!(!report.activity_analytics.monthly_activity.is_empty());
            assert!(
                serde_json::to_value(&report)?["activity_analytics"]["daily_activity"].is_array()
            );
        }
        let year = usage_report_for_period(&storage, &mut steam, &config, Lens::Year, 0)?;
        assert!(year.activity_analytics.daily_activity.is_empty());
        assert!(
            serde_json::to_value(&year)?["activity_analytics"]
                .get("daily_activity")
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn historical_day_summary_includes_trailing_days_for_comparison() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = dir.path().join("nagori.db");
        let config = Config::default();
        let mut storage = Storage::open(Some(&db), &config)?;
        let selected_date = Local::now().date_naive() - Duration::days(1);
        let previous_date = selected_date - Duration::days(1);
        let previous_start = local_midnight(previous_date)?.timestamp() + 60 * 60;
        let selected_start = local_midnight(selected_date)?.timestamp() + 60 * 60;

        let previous = storage.start_interval(
            crate::storage::IntervalKind::Focused,
            "code",
            None,
            None,
            previous_start,
        )?;
        storage.close_interval(previous, previous_start + 30 * 60)?;

        let selected = storage.start_interval(
            crate::storage::IntervalKind::Focused,
            "code",
            None,
            None,
            selected_start,
        )?;
        storage.close_interval(selected, selected_start + 40 * 60)?;

        let run = storage.start_daemon_run(local_midnight(previous_date)?.timestamp())?;
        storage.finish_daemon_run(
            run.run_id,
            local_midnight(selected_date + Duration::days(1))?.timestamp(),
        )?;
        let mut steam = SteamResolver::default();
        let report = usage_report_for_period_with_days(
            &storage,
            &mut steam,
            &config,
            Lens::Day,
            -1,
            Some(2),
        )?;

        let selected_key = selected_date.format("%Y-%m-%d").to_string();
        let previous_key = previous_date.format("%Y-%m-%d").to_string();

        assert_eq!(
            report.period.start_date.as_deref(),
            Some(selected_key.as_str())
        );
        assert_eq!(report.daily.len(), 2);
        assert_eq!(report.daily[0].date, previous_key);
        assert_eq!(report.daily[0].focused_seconds, 30 * 60);
        assert_eq!(report.daily[1].date, selected_key);
        assert_eq!(report.daily[1].focused_seconds, 40 * 60);

        let comparison = report
            .insights
            .iter()
            .find(|insight| insight.kind == crate::insights::InsightKind::DayComparison)
            .expect("historical report should compare with the previous day");

        assert_eq!(comparison.title, "Compared with the day before");
        assert_eq!(comparison.value, "10m more");

        Ok(())
    }

    #[test]
    fn insights_report_json_keeps_structured_payload_compact() {
        let usage = UsageReport {
            predictions: vec![],
            activity_analytics: Default::default(),
            generated_at: 1234,
            query_start_ts: 1000,
            query_end_ts: 2000,
            today_key: "2026-08-22".to_string(),
            lens: Lens::Week,
            lens_label: Lens::Week.label(),
            period: Period {
                label: "Week of Aug 17, 2026".to_string(),
                start_date: Some("2026-08-17".to_string()),
                end_date: Some("2026-08-23".to_string()),
                offset: 0,
            },
            multitasking: Default::default(),
            total_focused_seconds: 3600,
            total_open_seconds: 5400,
            total_elapsed_seconds: 1000,
            total_observed_seconds: 1000,
            total_idle_seconds: 300,
            total_locked_seconds: 0,
            total_sleep_seconds: 0,
            total_unobserved_seconds: 0,
            rows: vec![AppTotals {
                app_class: "code".to_string(),
                focused_seconds: 3600,
                open_seconds: 5400,
            }],
            apps: Vec::new(),
            browser_activity: Vec::new(),
            daily: Vec::new(),
            heatmap: vec![FocusHeatCell {
                weekday: 1,
                hour: 9,
                focused_seconds: 1800,
            }],
            insights: vec![Insight {
                kind: crate::insights::InsightKind::TopApp,
                category: crate::insights::InsightCategory::Apps,
                tone: crate::insights::InsightTone::Neutral,
                title: "Top app share".to_string(),
                value: "Code - 1h (100%)".to_string(),
                explanation: "The app with the largest share of focused time.".to_string(),
                confidence: crate::insights::InsightConfidence::High,
                evidence: crate::insights::InsightEvidence {
                    data_points: 7,
                    minimum_data_points: 1,
                    observed_focus_seconds: 3600,
                    observed_open_seconds: 5400,
                },
                supporting: crate::insights::InsightSupport::default(),
            }],
            widget_insight: None,
        };

        let summary_json = serde_json::to_value(&usage).unwrap();

        assert_eq!(summary_json["heatmap"][0]["weekday"], 1);
        assert_eq!(summary_json["heatmap"][0]["hour"], 9);
        assert_eq!(summary_json["heatmap"][0]["focused_seconds"], 1800);

        let json = serde_json::to_value(InsightsReport::from(usage)).unwrap();

        assert_eq!(json["schema_version"], 1);
        assert_eq!(json["lens"], "week");
        assert_eq!(json["period"]["label"], "Week of Aug 17, 2026");
        assert_eq!(json["totals"]["focused_seconds"], 3600);
        assert_eq!(json["insights"][0]["kind"], "top-app");
        assert!(json.get("rows").is_none());
        assert!(json.get("daily").is_none());
        assert!(json.get("apps").is_none());
        assert!(json.get("heatmap").is_none());
    }
}
