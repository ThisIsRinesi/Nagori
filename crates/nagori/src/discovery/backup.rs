use super::{
    repository::{create_private, remove_new_store, verify_integrity},
    *,
};
use anyhow::{Result, ensure};
use rusqlite::{
    Connection, OpenFlags,
    backup::{Backup, StepResult},
};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

impl Reader {
    /// Explicit SQLite online backup into a NEW private standalone file. Includes
    /// committed WAL content; never copies only the source main file.
    /// Snapshot lifetime is bounded to this operation, not later UI interactions.
    pub fn backup_to(&self, destination: &Path) -> Result<()> {
        let file = create_private(destination)?;
        let result = (|| {
            let mut target =
                Connection::open_with_flags(destination, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            target.busy_timeout(Duration::from_millis(250))?;
            target.pragma_update(None, "synchronous", "FULL")?;
            let snapshot = self.conn.unchecked_transaction()?;
            // Establish the source read snapshot before stepping; writers may continue in WAL.
            self.conn
                .query_row("SELECT COUNT(*) FROM discoveries", [], |r| {
                    r.get::<_, i64>(0)
                })?;
            {
                let backup = Backup::new(&self.conn, &mut target)?;
                let deadline = Instant::now() + Duration::from_secs(5);
                loop {
                    ensure!(Instant::now() < deadline, RepositoryError::BackupDeadline);
                    match backup.step(64)? {
                        StepResult::Done => break,
                        StepResult::More => std::thread::yield_now(),
                        StepResult::Busy | StepResult::Locked => {
                            std::thread::sleep(Duration::from_millis(5))
                        }
                        _ => anyhow::bail!("unsupported backup step"),
                    }
                }
            }
            snapshot.commit()?;
            // Only the newly created archive is converted to a self-contained file.
            target.pragma_update(None, "journal_mode", "DELETE")?;
            target.pragma_update(None, "foreign_keys", true)?;
            verify_integrity(&target)?;
            drop(target);
            file.sync_all()?;
            let parent = destination
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            fs::File::open(parent)?.sync_all()?;
            Ok(())
        })();
        if result.is_err() {
            drop(file);
            remove_new_store(destination);
        }
        result
    }
}
pub struct RestoreOutcome {
    pub writer: Writer,
    pub source_checks: Vec<SourceCheck>,
}
/// Restore into a NEW path, then report compatibility using an explicit source
/// inventory. Missing evidence never deletes chapters or rewrites telemetry.
pub fn restore(
    backup: &Path,
    destination: &Path,
    context: &SourceContext,
) -> Result<RestoreOutcome> {
    let source = Reader::open(backup)?;
    source.verify_integrity()?;
    source.backup_to(destination)?;
    let writer = Writer::open_existing(destination)?;
    let mut checks = Vec::new();
    let mut after = None;
    loop {
        let page = writer.read().discoveries(after.as_ref(), MAX_PAGE_SIZE)?;
        if page.is_empty() {
            break;
        }
        for d in &page {
            let mut after_sequence = 0;
            loop {
                let revisions = writer
                    .read()
                    .revisions(&d.id, after_sequence, MAX_PAGE_SIZE)?;
                if revisions.is_empty() {
                    break;
                }
                for revision in &revisions {
                    checks.push(check_source(revision, context));
                }
                after_sequence = revisions.last().map_or(after_sequence, |r| r.sequence);
            }
        }
        after = page.last().map(|d| d.id.clone());
    }
    Ok(RestoreOutcome {
        writer,
        source_checks: checks,
    })
}
