use super::{
    model::{subjects, text},
    schema, *,
};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};
use std::os::unix::fs::OpenOptionsExt;
use std::{fs, io::Read, path::Path, time::Duration};

pub struct Reader {
    pub(super) conn: Connection,
}
pub struct Writer {
    pub(super) reader: Reader,
}
const DISCOVERY: &str = "SELECT json_object('id',id,'analytical_family',analytical_family,'semantic_signature',semantic_signature,'subjects',json(subjects_json),'state',state,'current_revision',current_revision,'version',version,'created_at_ts',created_at) FROM discoveries WHERE id=?1";
const REVISION: &str = "SELECT json_object('id',id,'discovery_id',discovery_id,'sequence',sequence,'state',state,'evidence',json(evidence_json),'created_at_ts',created_at) FROM evidence_revisions WHERE id=?1";

pub(super) fn encode<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}
pub(super) fn name<T: Serialize>(value: &T) -> Result<String> {
    let v = serde_json::to_value(value)?;
    Ok(v.as_str().context("expected enum string")?.to_owned())
}
fn decode<T: DeserializeOwned>(value: String) -> Result<T> {
    Ok(serde_json::from_str(&value)?)
}
fn one<T: DeserializeOwned>(conn: &Connection, sql: &str, id: &Id) -> Result<Option<T>> {
    conn.query_row(sql, [id.as_str()], |r| r.get::<_, String>(0))
        .optional()?
        .map(decode)
        .transpose()
}
fn need<T>(value: Option<T>) -> Result<T> {
    value.ok_or_else(|| RepositoryError::NotFound.into())
}
fn check_version(actual: i64, expected: i64) -> Result<i64> {
    ensure!(actual == expected, RepositoryError::Conflict);
    let next = actual.checked_add(1).context("version overflow")?;
    Ok(next)
}
fn page(limit: usize) -> Result<i64> {
    ensure!((1..=MAX_PAGE_SIZE).contains(&limit), "invalid page size");
    Ok(limit as i64)
}
fn ids(conn: &Connection, sql: &str, after: &str, limit: usize) -> Result<Vec<Id>> {
    conn.prepare(sql)?
        .query_map(params![after, page(limit)?], |r| r.get::<_, String>(0))?
        .map(|r| Id::try_from(r?).map_err(anyhow::Error::msg))
        .collect()
}

impl Reader {
    /// Existing owned storage only. No CREATE flag, path discovery or migration.
    pub fn open(path: &Path) -> Result<Self> {
        // SQLite READONLY alone may create missing WAL/SHM sidecars. Our only
        // writers persist them. Refuse incomplete WAL sets before opening SQLite.
        // Concurrent external file deletion/replacement is outside this ownership
        // contract, just as replacing an owned database with a different file is.
        let mut header = [0u8; 100];
        fs::File::open(path)?.read_exact(&mut header)?;
        ensure!(
            &header[..16] == b"SQLite format 3\0",
            RepositoryError::ForeignStore
        );
        ensure!(
            i32::from_be_bytes(header[68..72].try_into()?) as i64 == schema::APPLICATION_ID,
            RepositoryError::ForeignStore
        );
        ensure!(
            schema::supported(i32::from_be_bytes(header[60..64].try_into()?) as i64),
            RepositoryError::IncompatibleSchema
        );
        if header[18] == 2 || header[19] == 2 {
            for suffix in ["-wal", "-shm"] {
                let mut sidecar = path.as_os_str().to_os_string();
                sidecar.push(suffix);
                ensure!(
                    Path::new(&sidecar).is_file(),
                    RepositoryError::RecoveryRequired
                );
            }
        }
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(Duration::from_millis(250))?;
        conn.pragma_update(None, "foreign_keys", true)?;
        schema::validate(&conn)?;
        Ok(Self { conn })
    }
    pub fn discovery(&self, id: &Id) -> Result<Option<Discovery>> {
        let out: Option<Discovery> = one(&self.conn, DISCOVERY, id)?;
        if let Some(d) = &out {
            subjects(&d.subjects)?;
        }
        Ok(out)
    }
    pub fn find_discovery(&self, family: &str, signature: &str) -> Result<Option<Discovery>> {
        let id = self
            .conn
            .query_row(
                "SELECT id FROM discoveries WHERE analytical_family=?1 AND semantic_signature=?2",
                params![family, signature],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        id.map(|id| self.discovery(&Id::try_from(id).map_err(anyhow::Error::msg)?))
            .transpose()
            .map(Option::flatten)
    }
    pub fn revision(&self, id: &Id) -> Result<Option<EvidenceRevision>> {
        let out: Option<EvidenceRevision> = one(&self.conn, REVISION, id)?;
        if let Some(r) = &out {
            r.evidence.validate()?;
        }
        Ok(out)
    }
    pub fn schema_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?)
    }
    pub fn user_state(&self, id: &Id) -> Result<Option<DiscoveryUserState>> {
        one(
            &self.conn,
            "SELECT json_object('discovery_id',discovery_id,'seen_revision',seen_revision,'hidden',json(CASE hidden WHEN 1 THEN 'true' ELSE 'false' END),'dismissed',json(CASE dismissed WHEN 1 THEN 'true' ELSE 'false' END),'version',version) FROM discovery_user_state WHERE discovery_id=?1",
            id,
        )
    }
    pub fn discoveries(&self, after: Option<&Id>, limit: usize) -> Result<Vec<Discovery>> {
        ids(
            &self.conn,
            "SELECT id FROM discoveries WHERE id>?1 ORDER BY id LIMIT ?2",
            after.map_or("", Id::as_str),
            limit,
        )?
        .iter()
        .map(|id| need(self.discovery(id)?))
        .collect()
    }
    pub fn revisions(
        &self,
        discovery_id: &Id,
        after_sequence: i64,
        limit: usize,
    ) -> Result<Vec<EvidenceRevision>> {
        ensure!(after_sequence >= 0, "invalid revision cursor");
        let mut stmt=self.conn.prepare("SELECT id FROM evidence_revisions WHERE discovery_id=?1 AND sequence>?2 ORDER BY sequence LIMIT ?3")?;
        let rows = stmt
            .query_map(
                params![discovery_id.as_str(), after_sequence, page(limit)?],
                |r| r.get::<_, String>(0),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|id| need(self.revision(&Id::try_from(id).map_err(anyhow::Error::msg)?)?))
            .collect()
    }
    /// Filter retired v1 operations before pagination so cursors keep advancing.
    pub fn actions(&self, after_sequence: i64, limit: usize) -> Result<Vec<Action>> {
        ensure!(after_sequence >= 0, "invalid action cursor");
        let mut stmt=self.conn.prepare("SELECT json_object('sequence',sequence,'request_id',id,'operation',json(operation_json),'created_at_ts',created_at) FROM write_requests WHERE sequence>?1
         AND json_extract(operation_json, '$.kind') IN ('create_discovery','append_revision','set_discovery_user_state')
         ORDER BY sequence LIMIT ?2")?;
        stmt.query_map(params![after_sequence, page(limit)?], |r| {
            r.get::<_, String>(0)
        })?
        .map(|r| decode(r?))
        .collect()
    }
    /// One operation's read snapshot; never retained across UI interactions.
    pub fn snapshot<T>(&self, read: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        let tx = self.conn.unchecked_transaction()?;
        let result = read(self)?;
        tx.commit()?;
        Ok(result)
    }
    pub fn verify_integrity(&self) -> Result<()> {
        verify_integrity(&self.conn)
    }
}
pub(super) fn verify_integrity(conn: &Connection) -> Result<()> {
    schema::validate(conn)?;
    let status: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    ensure!(status == "ok", "discovery integrity check failed");
    let mut stmt = conn.prepare("PRAGMA foreign_key_check")?;
    ensure!(
        stmt.query([])?.next()?.is_none(),
        "discovery foreign-key check failed"
    );
    Ok(())
}
pub(super) fn create_private(path: &Path) -> Result<fs::File> {
    // Do not attach an unrelated/orphan WAL to an explicitly new destination.
    for suffix in ["-wal", "-shm"] {
        let mut sibling = path.as_os_str().to_os_string();
        sibling.push(suffix);
        match fs::symlink_metadata(&sibling) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
            Ok(_) => anyhow::bail!(RepositoryError::RecoveryRequired),
        }
    }
    Ok(fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?)
}

/// Only after exclusive creation established that these siblings did not exist,
/// and all connections to this failed new destination have closed.
pub(super) fn remove_new_store(path: &Path) {
    let _ = fs::remove_file(path);
    for suffix in ["-wal", "-shm"] {
        let mut sibling = path.as_os_str().to_os_string();
        sibling.push(suffix);
        let _ = fs::remove_file(sibling);
    }
}
fn configure(conn: &Connection) -> Result<()> {
    conn.busy_timeout(Duration::from_millis(250))?;
    conn.pragma_update(None, "foreign_keys", true)?;
    let mode: String = conn.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
    if mode != "wal" {
        conn.pragma_update(None, "journal_mode", "WAL")?;
    }
    conn.pragma_update(None, "synchronous", "FULL")?;
    // Retain WAL/SHM after the last writer closes, so read commands never need
    // to create them. SQLite owns their initialization within explicit writes.
    let mut persist: std::ffi::c_int = 1;
    // SAFETY: the live connection handle and writable c_int remain valid for this
    // synchronous SQLite call; null selects the main database.
    let result = unsafe {
        rusqlite::ffi::sqlite3_file_control(
            conn.handle(),
            std::ptr::null(),
            rusqlite::ffi::SQLITE_FCNTL_PERSIST_WAL,
            (&mut persist as *mut std::ffi::c_int).cast(),
        )
    };
    ensure!(
        result == rusqlite::ffi::SQLITE_OK,
        "persistent WAL unavailable"
    );
    Ok(())
}
impl Writer {
    /// Explicit initialization, exclusive file creation; refuses any existing file.
    /// The parent directory must already exist. Never call with an activity path.
    pub fn create(path: &Path) -> Result<Self> {
        let file = create_private(path)?;
        let result = (|| {
            let mut conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
            configure(&conn)?;
            schema::migrate_initial(&mut conn, schema::V2)?;
            // Publish the immutable ownership/version header in the new main
            // file before any reader preflight. Only explicit initialization.
            conn.execute_batch("PRAGMA wal_checkpoint(FULL)")?;
            schema::validate(&conn)?;
            file.sync_all()?;
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            fs::File::open(parent)?.sync_all()?;
            Ok(Self {
                reader: Reader { conn },
            })
        })();
        if result.is_err() {
            drop(file);
            remove_new_store(path);
        }
        result
    }
    /// Validate ownership/version before any persistent pragma. No creation or migration.
    pub fn open_existing(path: &Path) -> Result<Self> {
        Reader::open(path)?.verify_integrity()?;
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        verify_integrity(&conn)?;
        configure(&conn)?;
        Ok(Self {
            reader: Reader { conn },
        })
    }
    pub fn read(&self) -> &Reader {
        &self.reader
    }
    /// Every mutation is explicit, idempotent by request ID and checked payload.
    /// SQLite serializes concurrent writers with a bounded 250ms busy timeout.
    pub fn apply(&mut self, request: &WriteRequest) -> Result<Receipt> {
        if self.reader.conn.is_autocommit() {
            let tx = self
                .reader
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let result = apply_request(&tx, request, None)?;
            tx.commit()?;
            Ok(result)
        } else {
            let sp = self.reader.conn.savepoint()?;
            let result = apply_request(&sp, request, None)?;
            sp.commit()?;
            Ok(result)
        }
    }
    /// Only the verified historical importer may publish against an archived witness.
    /// Must be inside its atomic publication; ordinary writers retain the live-cursor guard.
    pub(crate) fn apply_historical_revision(
        &mut self,
        request: &WriteRequest,
        live_guard: &Id,
    ) -> Result<Receipt> {
        ensure!(
            !self.reader.conn.is_autocommit(),
            "historical import requires atomic publication"
        );
        ensure!(
            matches!(request.operation, Operation::AppendRevision { .. }),
            "historical append only"
        );
        let sp = self.reader.conn.savepoint()?;
        let result = apply_request(&sp, request, Some(live_guard))?;
        sp.commit()?;
        Ok(result)
    }
    /// One analytical publication, including receipts/checkpoint. Heavy telemetry
    /// reads finish first. Rollback is also performed on unwinding in debug tests.
    pub(crate) fn atomic<T>(&mut self, build: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        ensure!(
            self.reader.conn.is_autocommit(),
            "nested analytical publication"
        );
        self.reader.conn.execute_batch("BEGIN IMMEDIATE")?;
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let result = build(self)?;
            crate::analysis_control::checkpoint()?;
            self.reader.conn.execute_batch("COMMIT")?;
            Ok(result)
        }));
        match outcome {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => {
                let _ = self.reader.conn.execute_batch("ROLLBACK");
                Err(e)
            }
            Err(e) => {
                let _ = self.reader.conn.execute_batch("ROLLBACK");
                std::panic::resume_unwind(e)
            }
        }
    }
}
fn apply_request(
    conn: &Connection,
    request: &WriteRequest,
    historical_guard: Option<&Id>,
) -> Result<Receipt> {
    let payload = encode(&request.operation)?;
    ensure!(payload.len() <= MAX_REQUEST_BYTES, "request too large");
    let action = Action {
        sequence: 0,
        request_id: request.id.clone(),
        operation: request.operation.clone(),
        created_at_ts: 0,
    };
    let _: Action = serde_json::from_str(&encode(&action)?)?;
    let prior: Option<(String, String)> = conn
        .query_row(
            "SELECT operation_json,receipt_json FROM write_requests WHERE id=?1",
            [request.id.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((original, result)) = prior {
        ensure!(original == payload, RepositoryError::IdempotencyConflict);
        let mut receipt: Receipt = decode(result)?;
        receipt.replayed = true;
        return Ok(receipt);
    }
    let now = jiff::Timestamp::now().as_second();
    let receipt = apply_operation(conn, &request.operation, now, historical_guard)?;
    conn.execute(
        "INSERT INTO write_requests(id,operation_json,receipt_json,created_at) VALUES(?1,?2,?3,?4)",
        params![request.id.as_str(), payload, encode(&receipt)?, now],
    )?;
    Ok(receipt)
}

fn receipt(id: &Id, version: i64, revision: Option<&Id>) -> Receipt {
    Receipt {
        entity_id: id.clone(),
        version,
        revision_id: revision.cloned(),
        replayed: false,
    }
}
fn apply_operation(
    tx: &Connection,
    op: &Operation,
    now: i64,
    historical_guard: Option<&Id>,
) -> Result<Receipt> {
    match op {
        Operation::CreateDiscovery { discovery: d } => {
            // Enforce the reserved single-source binding under this same write lock.
            // Existing operation/receipt serialization stays backward-readable.
            if d.analytical_family == SOURCE_WITNESS_FAMILY {
                let bound: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM discoveries WHERE analytical_family=?1)",
                    [SOURCE_WITNESS_FAMILY],
                    |r| r.get(0),
                )?;
                ensure!(!bound, RepositoryError::Conflict);
            }
            text(&d.analytical_family, 256)?;
            text(&d.semantic_signature, 4096)?;
            subjects(&d.subjects)?;
            tx.execute("INSERT INTO discoveries(id,analytical_family,semantic_signature,subjects_json,state,created_at) VALUES(?1,?2,?3,?4,'tentative',?5)",params![d.id.as_str(),d.analytical_family,d.semantic_signature,encode(&d.subjects)?,now])?;
            for (i, s) in d.subjects.iter().enumerate() {
                tx.execute(
                    "INSERT INTO discovery_subjects VALUES(?1,?2,?3,?4,?5)",
                    params![
                        d.id.as_str(),
                        i as i64,
                        name(&s.activity.kind)?,
                        s.activity.key,
                        name(&s.role)?
                    ],
                )?;
            }
            tx.execute(
                "INSERT INTO discovery_user_state(discovery_id) VALUES(?1)",
                [d.id.as_str()],
            )?;
            Ok(receipt(&d.id, 0, None))
        }
        Operation::AppendRevision {
            discovery_id,
            expected_current,
            revision_id,
            state,
            evidence,
        } => {
            evidence.validate()?;
            if let Some(witness) = evidence
                .source
                .coverage
                .get("source_witness_revision")
                .and_then(serde_json::Value::as_str)
            {
                let source = evidence
                    .parameters
                    .get("source_label")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                let current:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM discoveries WHERE analytical_family=?1 AND semantic_signature=?2 AND current_revision=?3)",params![SOURCE_WITNESS_FAMILY,source,witness],|r|r.get(0))?;
                if !current {
                    let guard = historical_guard.ok_or(RepositoryError::Conflict)?;
                    let live:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM discoveries WHERE analytical_family=?1 AND semantic_signature=?2 AND current_revision=?3)",params![SOURCE_WITNESS_FAMILY,source,guard.as_str()],|r|r.get(0))?;
                    let archived:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM discoveries d JOIN evidence_revisions r ON r.discovery_id=d.id WHERE d.analytical_family=?1 AND r.id=?2 AND d.semantic_signature=?3)",params![HISTORY_WITNESS_FAMILY,witness,format!("{source}|{}", evidence.source.coverage["historical_import"]["original_witness"].as_str().unwrap_or(""))],|r|r.get(0))?;
                    ensure!(live && archived, RepositoryError::Conflict);
                }
            }
            let d: Discovery = need(one(tx, DISCOVERY, discovery_id)?)?;
            ensure!(
                d.current_revision == *expected_current,
                RepositoryError::Conflict
            );
            let sequence = check_version(d.version, d.version)?;
            tx.execute("INSERT INTO evidence_revisions(id,discovery_id,sequence,state,evidence_json,created_at) VALUES(?1,?2,?3,?4,?5,?6)",params![revision_id.as_str(),discovery_id.as_str(),sequence,name(state)?,encode(evidence)?,now])?;
            tx.execute(
                "UPDATE discoveries SET current_revision=?1,version=?2,state=?3 WHERE id=?4",
                params![
                    revision_id.as_str(),
                    sequence,
                    name(state)?,
                    discovery_id.as_str()
                ],
            )?;
            Ok(receipt(discovery_id, sequence, Some(revision_id)))
        }
        Operation::SetDiscoveryUserState {
            discovery_id,
            expected_version,
            seen_revision,
            hidden,
            dismissed,
        } => {
            let version: i64 = tx
                .query_row(
                    "SELECT version FROM discovery_user_state WHERE discovery_id=?1",
                    [discovery_id.as_str()],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(RepositoryError::NotFound)?;
            let next = check_version(version, *expected_version)?;
            tx.execute("UPDATE discovery_user_state SET seen_revision=?1,hidden=?2,dismissed=?3,version=?4 WHERE discovery_id=?5",params![seen_revision.as_ref().map(Id::as_str),hidden,dismissed,next,discovery_id.as_str()])?;
            Ok(receipt(discovery_id, next, seen_revision.as_ref()))
        }
    }
}
