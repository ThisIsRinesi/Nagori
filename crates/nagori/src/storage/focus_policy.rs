//! Foreground policy provenance belongs to individual newly written records.
//! Migration time and daemon version are never used to relabel old history.
use super::*;
pub const EVENT_FOCUS_POLICY: &str = "event-focus-v1";

#[derive(Debug, Clone, Serialize)]
pub struct PolicyDuration {
    pub version: Option<String>,
    /// Raw recorded foreground seconds, before observation/pause masking.
    pub recorded_focus_seconds: i64,
}
#[derive(Debug, Clone, Serialize)]
pub struct FocusPolicySummary {
    pub versions: Vec<PolicyDuration>,
    pub recorded_focus_seconds: i64,
    pub unknown_policy_seconds: i64,
}
impl FocusPolicySummary {
    pub fn homogeneous_event_policy(&self) -> bool {
        self.recorded_focus_seconds > 0
            && self.versions.len() == 1
            && self.versions[0].version.as_deref() == Some(EVENT_FOCUS_POLICY)
    }
    pub fn mixed(&self) -> bool {
        self.versions.len() > 1
    }
}
pub(super) fn migrate(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch("ALTER TABLE intervals ADD COLUMN focus_policy_version TEXT
        CHECK(focus_policy_version IS NULL OR (kind='focused' AND length(focus_policy_version) BETWEEN 1 AND 128));")
}
impl Storage {
    pub(crate) fn enable_event_focus_policy(&mut self) {
        self.focus_policy_version = Some(EVENT_FOCUS_POLICY);
    }
    /// Optional migration 13 is not required to read schema-12 history.
    pub fn focus_policy_between(&self, start: i64, end: i64) -> Result<FocusPolicySummary> {
        anyhow::ensure!(end >= start, "invalid policy summary bounds");
        let supported: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM schema_migrations WHERE version=13)",
            [],
            |r| r.get(0),
        )?;
        let version = if supported {
            "raw.focus_policy_version"
        } else {
            "NULL"
        };
        let sql = format!(
            "SELECT {version}, SUM(MIN(COALESCE(i.ended_at,?2),?2)-MAX(i.started_at,?1))
            FROM report_intervals i JOIN main.intervals raw ON raw.id=i.id
            WHERE ?2>?1 AND i.kind='focused' AND i.started_at<?2 AND COALESCE(i.ended_at,?2)>?1
            AND COALESCE(i.ended_at,?2)>i.started_at GROUP BY {version} ORDER BY {version}"
        );
        let versions = self
            .conn
            .prepare(&sql)?
            .query_map(params![start, end], |r| {
                Ok(PolicyDuration {
                    version: r.get(0)?,
                    recorded_focus_seconds: r.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let recorded_focus_seconds = versions.iter().map(|v| v.recorded_focus_seconds).sum();
        let unknown_policy_seconds = versions
            .iter()
            .filter(|v| v.version.is_none())
            .map(|v| v.recorded_focus_seconds)
            .sum();
        Ok(FocusPolicySummary {
            versions,
            recorded_focus_seconds,
            unknown_policy_seconds,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn legacy(path: &Path) {
        let mut conn = Connection::open(path).unwrap();
        conn.execute_batch("CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY,applied_at INTEGER NOT NULL)").unwrap();
        for migration in MIGRATIONS.iter().filter(|m| m.version <= 12) {
            let tx = conn.transaction().unwrap();
            (migration.up)(&tx).unwrap();
            tx.execute(
                "INSERT INTO schema_migrations VALUES(?1,100)",
                [migration.version],
            )
            .unwrap();
            tx.commit().unwrap();
        }
        conn.execute_batch("INSERT INTO intervals(kind,app_class,started_at,ended_at) VALUES('focused','old-app',100,200)").unwrap();
    }
    #[test]
    fn old_schema_reads_without_migration_and_old_rows_stay_unknown_after_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.db");
        legacy(&path);
        let before = fs::read(&path).unwrap();
        let config = Config::default();
        let reader = Storage::open_read_only(Some(&path), &config).unwrap();
        let old = reader.focus_policy_between(100, 200).unwrap();
        assert_eq!(old.recorded_focus_seconds, 100);
        assert_eq!(old.unknown_policy_seconds, 100);
        assert!(!old.homogeneous_event_policy());
        assert_eq!(
            reader.totals_between(100, 200).unwrap()[0].focused_seconds,
            100
        );
        drop(reader);
        assert_eq!(before, fs::read(&path).unwrap());
        let mut writer = Storage::open(Some(&path), &config).unwrap();
        assert_eq!(
            writer
                .conn
                .query_row(
                    "SELECT focus_policy_version FROM intervals WHERE app_class='old-app'",
                    [],
                    |r| r.get::<_, Option<String>>(0)
                )
                .unwrap(),
            None
        );
        writer.enable_event_focus_policy();
        let new = writer
            .start_interval(IntervalKind::Focused, "new-app", None, None, 200)
            .unwrap();
        writer.close_interval(new, 210).unwrap();
        let mixed = writer.focus_policy_between(100, 210).unwrap();
        assert!(mixed.mixed());
        assert_eq!(mixed.unknown_policy_seconds, 100);
        assert_eq!(mixed.recorded_focus_seconds, 110);
        assert!(
            writer
                .focus_policy_between(200, 210)
                .unwrap()
                .homogeneous_event_policy()
        );
        assert_eq!(
            writer
                .focus_policy_between(200, 205)
                .unwrap()
                .recorded_focus_seconds,
            5
        );
        assert_eq!(
            writer
                .focus_policy_between(205, 210)
                .unwrap()
                .recorded_focus_seconds,
            5
        );
        drop(writer);
        let conn = Connection::open(&path).unwrap();
        conn.execute("INSERT INTO schema_migrations VALUES(14,300)", [])
            .unwrap();
        drop(conn);
        let before = fs::read(&path).unwrap();
        assert!(Storage::open_read_only(Some(&path), &config).is_err());
        assert_eq!(before, fs::read(&path).unwrap());
    }
    #[test]
    fn stale_open_focus_uses_the_existing_report_heartbeat_cutoff() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stale.db");
        let mut store = Storage::open(Some(&path), &Config::default()).unwrap();
        let run = store.start_daemon_run(100).unwrap();
        store.enable_event_focus_policy();
        store
            .start_interval(IntervalKind::Focused, "fixture-app", None, None, 100)
            .unwrap();
        store.record_daemon_heartbeat(run.run_id, 150).unwrap();
        let policy = store.focus_policy_between(100, 300).unwrap();
        assert_eq!(policy.recorded_focus_seconds, 50);
        assert_eq!(
            policy.recorded_focus_seconds,
            store.totals_between(100, 300).unwrap()[0].focused_seconds
        );
        assert_eq!(
            store
                .focus_policy_between(150, 300)
                .unwrap()
                .recorded_focus_seconds,
            0
        );
    }

    #[test]
    fn policy_migration_and_ledger_roll_back_together() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.db");
        legacy(&path);
        let mut conn = Connection::open(&path).unwrap();
        let tx = conn.transaction().unwrap();
        migrate(&tx).unwrap();
        tx.execute("INSERT INTO schema_migrations VALUES(13,300)", [])
            .unwrap();
        tx.rollback().unwrap();
        assert!(
            conn.prepare("SELECT focus_policy_version FROM intervals")
                .is_err()
        );
        assert_eq!(
            conn.query_row(
                "SELECT COUNT(*) FROM schema_migrations WHERE version=13",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
    }
}
