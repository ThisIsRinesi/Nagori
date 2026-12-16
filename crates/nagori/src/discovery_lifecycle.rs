//! One owner (nagorid), short-lived cancelable workers, metadata in the existing store.
pub mod scheduler;
use crate::{analysis_control, curious, discovery::*};
use anyhow::{Result, ensure};
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};
const FAMILY: &str = "curious-lifecycle";
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Checkpoint {
    pub pending_through: Option<String>,
    pub verification_offset: usize,
    pub pending_original_checks: usize,
    pub run_id: String,
    pub state: String,
    pub through: String,
    pub last_success_through: Option<String>,
    pub last_success_ts: Option<i64>,
    pub method_version: u32,
    pub failures: u32,
    pub next_attempt_ts: i64,
    pub started_at: i64,
}
impl Default for Checkpoint {
    fn default() -> Self {
        Self {
            pending_through: None,
            verification_offset: 0,
            pending_original_checks: 0,
            run_id: String::new(),
            state: "pending".into(),
            through: String::new(),
            last_success_through: None,
            last_success_ts: None,
            method_version: 0,
            failures: 0,
            next_attempt_ts: 0,
            started_at: 0,
        }
    }
}
pub fn checkpoint(reader: &Reader) -> Result<Checkpoint> {
    let Some(d) = reader.find_discovery(FAMILY, "idle-first-v1")? else {
        return Ok(Checkpoint::default());
    };
    let r = reader
        .revision(
            d.current_revision
                .as_ref()
                .ok_or(RepositoryError::NotFound)?,
        )?
        .ok_or(RepositoryError::NotFound)?;
    ensure!(
        r.evidence.method.version == 1,
        "unsupported lifecycle metadata"
    );
    Ok(serde_json::from_value(
        r.evidence
            .supporting
            .get("checkpoint")
            .cloned()
            .unwrap_or(Value::Null),
    )?)
}
pub(crate) fn save(writer: &mut Writer, value: &Checkpoint) -> Result<()> {
    let d = if let Some(d) = writer.read().find_discovery(FAMILY, "idle-first-v1")? {
        d
    } else {
        let id = Id::generate()?;
        writer.apply(&WriteRequest {
            id: Id::generate()?,
            operation: Operation::CreateDiscovery {
                discovery: NewDiscovery {
                    id: id.clone(),
                    analytical_family: FAMILY.into(),
                    semantic_signature: "idle-first-v1".into(),
                    subjects: vec![Subject {
                        activity: ActivityRef {
                            kind: ActivityKind::Activity,
                            key: "analysis-lifecycle".into(),
                        },
                        role: SubjectRole::Subject,
                    }],
                },
            },
        })?;
        writer.read().discovery(&id)?.unwrap()
    };
    let date = if value.through.is_empty() {
        Local::now().date_naive().to_string()
    } else {
        value.through.clone()
    };
    let evidence = Evidence {
        original_bounds: DateBounds {
            from: date.clone(),
            through: date,
            timezone: None,
        },
        method: Method {
            name: FAMILY.into(),
            version: 1,
            parameters_version: 1,
        },
        parameters: serde_json::Map::new(),
        supporting: json!({"checkpoint":value}).as_object().unwrap().clone(),
        denominators: serde_json::Map::new(),
        source: SourceProvenance {
            dataset_id: None,
            telemetry_revision: None,
            cutoff_ts: chrono::Utc::now().timestamp(),
            coverage: serde_json::Map::new(),
            capabilities: serde_json::Map::new(),
            limitations: vec![
                "Lifecycle metadata only; not an activity observation or dataset identity.".into(),
            ],
        },
        activity_references: d.subjects.clone(),
        conclusion: "Idle-first analysis lifecycle checkpoint".into(),
        reason: RevisionReason::UnknownOrigin,
        change_reference: None,
    };
    writer.apply(&WriteRequest {
        id: Id::generate()?,
        operation: Operation::AppendRevision {
            discovery_id: d.id,
            expected_current: d.current_revision,
            revision_id: Id::generate()?,
            state: DiscoveryState::Established,
            evidence: Box::new(evidence),
        },
    })?;
    Ok(())
}
thread_local! {static JOB:std::cell::RefCell<Option<String>>=const{std::cell::RefCell::new(None)};static OFFSET:std::cell::Cell<usize>=const{std::cell::Cell::new(0)};}
pub(crate) fn verification_offset() -> usize {
    OFFSET.with(|v| v.get())
}
pub(crate) fn success_in_transaction(
    writer: &mut Writer,
    through: &str,
    pending: usize,
) -> Result<()> {
    if JOB.with(|v| v.borrow().is_none()) {
        return Ok(());
    }
    let mut cp = checkpoint(writer.read())?;
    ensure!(
        JOB.with(|v| v.borrow().as_ref() == Some(&cp.run_id)),
        RepositoryError::Conflict
    );
    cp.verification_offset = (cp.verification_offset + 4) % 100;
    cp.pending_original_checks = pending;
    cp.state = "succeeded".into();
    cp.through = through.into();
    cp.last_success_through = Some(through.into());
    cp.last_success_ts = Some(chrono::Utc::now().timestamp());
    cp.method_version = curious::METHOD;
    cp.failures = 0;
    cp.next_attempt_ts = chrono::Utc::now().timestamp() + 86400;
    save(writer, &cp)
}
/// No creation/enrollment. EOF or one stdin byte requests cooperative cancellation.
pub fn maintain(
    store: &Path,
    database: &Path,
    config: &Path,
    through: &str,
    source: &str,
    force: bool,
    token: Arc<AtomicBool>,
) -> Result<Checkpoint> {
    let mut writer = Writer::open_existing(store)?;
    let mut cp = checkpoint(writer.read())?;
    let now = chrono::Utc::now().timestamp();
    let (_, requested) = crate::living::window(through)?;
    let bound = writer
        .read()
        .find_discovery(SOURCE_WITNESS_FAMILY, source)?
        .ok_or_else(|| {
            anyhow::anyhow!("source enrollment required before automatic maintenance")
        })?;
    let source_revision = writer
        .read()
        .revision(
            bound
                .current_revision
                .as_ref()
                .ok_or(RepositoryError::NotFound)?,
        )?
        .ok_or(RepositoryError::NotFound)?;
    let source_end = chrono::NaiveDate::parse_from_str(
        &source_revision.evidence.original_bounds.through,
        "%Y-%m-%d",
    )?;
    let mut end = next_window(&cp, requested).max(source_end);
    if cp.method_version != curious::METHOD {
        end = requested.max(source_end);
    }
    ensure!(
        end <= requested,
        "source cutoff is newer than the requested completed period"
    );
    let end = end.to_string();
    if !force && cp.state == "needs_review" && cp.method_version == curious::METHOD {
        return Ok(cp);
    }
    if !force
        && cp.state != "running"
        && cp.method_version == curious::METHOD
        && now < cp.next_attempt_ts
    {
        return Ok(cp);
    }
    cp.run_id = Id::generate()?.as_str().to_owned();
    let run_id = cp.run_id.clone();
    cp.method_version = curious::METHOD;
    cp.state = "running".into();
    cp.pending_through = if end < requested.to_string() {
        Some(requested.to_string())
    } else {
        None
    };
    cp.through = end.clone();
    cp.started_at = now;
    save(&mut writer, &cp)?;
    drop(writer);
    if force {
        let _ = std::fs::remove_file(request_path(store));
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            JOB.with(|v| *v.borrow_mut() = None);
            OFFSET.with(|v| v.set(0));
        }
    }
    JOB.with(|v| *v.borrow_mut() = Some(run_id.clone()));
    OFFSET.with(|v| v.set(cp.verification_offset));
    let _reset = Reset;
    let result = analysis_control::scoped(token.clone(), || {
        curious::evaluate(store, database, config, &end, source, false)
    });
    if let Err(error) = result {
        let mut writer = Writer::open_existing(store)?;
        let mut latest = checkpoint(writer.read())?;
        if latest.run_id == run_id && latest.state == "succeeded" {
            return Ok(latest);
        }
        if latest.run_id == run_id && latest.state == "running" {
            latest.state = if token.load(std::sync::atomic::Ordering::Relaxed)
                || error.is::<analysis_control::Cancelled>()
            {
                "cancelled"
            } else if matches!(
                error.downcast_ref::<curious::ContinuityError>(),
                Some(
                    curious::ContinuityError::AnchorMismatch
                        | curious::ContinuityError::EvidenceChanged
                        | curious::ContinuityError::InterpretationChanged
                        | curious::ContinuityError::NamespaceMismatch
                        | curious::ContinuityError::RangeRegression
                )
            ) {
                "needs_review"
            } else {
                "backoff"
            }
            .into();
            latest.failures = latest.failures.saturating_add(1);
            latest.next_attempt_ts = chrono::Utc::now().timestamp() + backoff(latest.failures);
            save(&mut writer, &latest)?;
        }
        return Err(if token.load(std::sync::atomic::Ordering::Relaxed) {
            analysis_control::Cancelled.into()
        } else {
            error
        });
    }
    checkpoint(&Reader::open(store)?)
}
fn next_window(cp: &Checkpoint, requested: chrono::NaiveDate) -> chrono::NaiveDate {
    if cp.state == "running"
        && let Ok(pending) = chrono::NaiveDate::parse_from_str(&cp.through, "%Y-%m-%d")
    {
        return pending.min(requested);
    }
    cp.last_success_through
        .as_ref()
        .and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        .map_or(requested, |last| {
            if last < requested {
                (last + chrono::Duration::days(7)).min(requested)
            } else {
                requested
            }
        })
}
pub fn backoff(failures: u32) -> i64 {
    (900i64.saturating_mul(1i64 << failures.min(6))).min(86400)
}
pub fn stdin_cancellation() -> Arc<AtomicBool> {
    // Independent hard ceiling if the owning daemon dies or cannot reap us.
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(12));
        std::process::exit(124);
    });
    let token = Arc::new(AtomicBool::new(false));
    let cancel = token.clone();
    std::thread::spawn(move || {
        let _ = std::io::stdin().read(&mut [0u8; 1]);
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    token
}
pub fn request_path(store: &Path) -> PathBuf {
    store.with_extension("analysis-request")
}
pub fn request_now_path(store: &Path) -> PathBuf {
    store.with_extension("analysis-now-request")
}
pub fn status_path(store: &Path) -> Option<PathBuf> {
    use sha2::{Digest, Sha256};
    let directory = std::env::var_os("XDG_RUNTIME_DIR")?;
    let key = format!("{:x}", Sha256::digest(store.as_os_str().as_encoded_bytes()));
    Some(
        PathBuf::from(directory)
            .join("nagori-discovery")
            .join(format!("{key}.json")),
    )
}

pub fn request(store: &Path) -> Result<Value> {
    queue_request(store, false)
}
pub fn request_now(store: &Path) -> Result<Value> {
    queue_request(store, true)
}
fn queue_request(store: &Path, immediate: bool) -> Result<Value> {
    let _reader = Reader::open(store)?;
    use std::os::unix::fs::OpenOptionsExt;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(if immediate {
            request_now_path(store)
        } else {
            request_path(store)
        }) {
        Ok(file) => file.sync_all()?,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    };
    Ok(
        json!({"queued":true,"execution":if immediate {"as_soon_as_game_and_load_limits_allow"}else{"next_safe_idle_session"}}),
    )
}
pub fn status(store: &Path) -> Result<Value> {
    let reader = Reader::open(store)?;
    let checkpoint = checkpoint(&reader)?;
    let runtime = status_path(store)
        .and_then(|p| std::fs::File::open(p).ok())
        .and_then(|f| {
            let mut text = String::new();
            f.take(8193).read_to_string(&mut text).ok()?;
            if text.len() > 8192 {
                return None;
            }
            serde_json::from_str::<Value>(&text).ok()
        });
    let runtime = runtime.filter(|v| {
        v["updated_at"]
            .as_i64()
            .is_some_and(|t| (0..=90).contains(&(chrono::Utc::now().timestamp() - t)))
    });
    Ok(
        json!({"checkpoint":checkpoint,"owner":runtime,"pending":request_path(store).is_file() || request_now_path(store).is_file(),"pending_mode":if request_now_path(store).is_file(){Some("now")}else if request_path(store).is_file(){Some("idle")}else{None},"atomic_analytical_publication":true}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_backoff() {
        assert_eq!(backoff(1), 1800);
        assert_eq!(backoff(99), 57600);
        assert!(backoff(u32::MAX) <= 86400);
    }
    #[test]
    fn absent_read_never_initializes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing.db");
        assert!(status(&path).is_err());
        assert!(request(&path).is_err());
        assert!(request_now(&path).is_err());
        assert!(!request_now_path(&path).exists());
        assert!(!path.exists());
        assert!(!request_path(&path).exists());
    }
    #[test]
    fn immediate_requests_coalesce_without_changing_idle_requests_or_evidence() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("discovery.db");
        drop(Writer::create(&path).unwrap());
        request(&path).unwrap();
        request_now(&path).unwrap();
        request_now(&path).unwrap();
        let v = status(&path).unwrap();
        assert_eq!(v["pending_mode"], "now");
        assert_eq!(v["pending"], true);
        assert!(request_path(&path).exists());
        assert!(
            Reader::open(&path)
                .unwrap()
                .discoveries(None, 100)
                .unwrap()
                .is_empty()
        );
        std::fs::remove_file(request_now_path(&path)).unwrap();
        assert_eq!(status(&path).unwrap()["pending_mode"], "idle");
    }
}
#[cfg(test)]
mod progress_tests {
    use super::*;
    #[test]
    fn pending_windows_resume_and_catch_up_one_week_at_a_time() {
        let end = chrono::NaiveDate::from_ymd_opt(2026, 3, 29).unwrap();
        let mut cp = Checkpoint {
            last_success_through: Some("2026-03-01".into()),
            ..Default::default()
        };
        assert_eq!(next_window(&cp, end).to_string(), "2026-03-08");
        cp.state = "running".into();
        cp.through = "2026-03-15".into();
        assert_eq!(next_window(&cp, end).to_string(), "2026-03-15");
    }
}
