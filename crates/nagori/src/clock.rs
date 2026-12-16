use chrono::{DateTime, Local, Utc};
use std::cell::Cell;

thread_local! {
    static REPORT_TIME: Cell<Option<DateTime<Utc>>> = const { Cell::new(None) };
}

/// Pin time for synchronous report construction, restoring it even on failure.
pub(crate) struct ReportTime(Option<DateTime<Utc>>);

impl ReportTime {
    pub(crate) fn pin() -> Self {
        Self(REPORT_TIME.with(|time| time.replace(Some(time.get().unwrap_or_else(Utc::now)))))
    }
}

impl Drop for ReportTime {
    fn drop(&mut self) {
        REPORT_TIME.with(|time| time.set(self.0));
    }
}

pub fn utc_now() -> DateTime<Utc> {
    REPORT_TIME.with(|time| time.get().unwrap_or_else(Utc::now))
}

pub fn local_now() -> DateTime<Local> {
    utc_now().with_timezone(&Local)
}

pub fn unix_now() -> i64 {
    utc_now().timestamp()
}
