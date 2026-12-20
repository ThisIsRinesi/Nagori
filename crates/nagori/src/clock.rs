use jiff::{
    Timestamp, ZonedDateTime,
    civil::{Date, DateTime},
    tz::TimeZone,
};
use std::cell::Cell;

thread_local! {
    static REPORT_TIME: Cell<Option<Timestamp>> = const { Cell::new(None) };
}

/// Pin time for synchronous report construction, restoring it even on failure.
pub(crate) struct ReportTime(Option<Timestamp>);

impl ReportTime {
    pub(crate) fn pin() -> Self {
        Self(REPORT_TIME.with(|time| time.replace(Some(time.get().unwrap_or_else(Timestamp::now)))))
    }
}

impl Drop for ReportTime {
    fn drop(&mut self) {
        REPORT_TIME.with(|time| time.set(self.0));
    }
}

pub fn utc_now() -> Timestamp {
    REPORT_TIME.with(|time| time.get().unwrap_or_else(Timestamp::now))
}

pub fn local_now() -> ZonedDateTime {
    utc_now().to_zoned_datetime(TimeZone::system())
}

pub fn unix_now() -> i64 {
    utc_now().as_second()
}

pub fn local_at(second: i64) -> Option<ZonedDateTime> {
    Some(
        Timestamp::from_second(second)
            .ok()?
            .to_zoned_datetime(TimeZone::system()),
    )
}

/// A comparison needs an unambiguous wall time. Skip gaps and folds.
pub fn at_local(time: DateTime) -> Option<ZonedDateTime> {
    TimeZone::system()
        .to_ambiguous_zoned_datetime(time)
        .unambiguous()
        .ok()
}

/// Take the first instant in the local day, even when midnight is skipped or repeated.
pub fn day_start(date: Date) -> anyhow::Result<ZonedDateTime> {
    let start = date.to_zoned_datetime(TimeZone::system())?.start_of_day()?;
    anyhow::ensure!(start.date() == date, "No local day for {date}");
    Ok(start)
}
