//! One explicit, coalesced request per existing discovery store. No automatic writer.
use super::*;
use std::{fs, io::Write, os::unix::fs::OpenOptionsExt};
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub contract: u32,
    pub nonce: Id,
    pub target: Id,
    pub revision: Id,
    pub kind: Kind,
    pub lens: String,
    pub created_at: i64,
    pub settings_hash: String,
}
fn path(store: &Path, suffix: &str) -> PathBuf {
    store.with_extension(format!("narration-{suffix}"))
}
fn read(p: &Path) -> Option<Request> {
    let meta = std::fs::symlink_metadata(p).ok()?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 4096 {
        return None;
    }
    let r: Request = serde_json::from_reader(fs::File::open(p).ok()?).ok()?;
    if r.contract != CONTRACT
        || !matches!(r.lens.as_str(), "day" | "week" | "month" | "year" | "life")
        || !(0..=86400).contains(&(jiff::Timestamp::now().as_second() - r.created_at))
    {
        return None;
    }
    Some(r)
}
fn lock(store: &Path) -> Result<fs::File> {
    let p = path(store, "lock");
    ensure!(
        !fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()),
        "invalid queue lock"
    );
    let f = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(p)?;
    f.try_lock()?;
    Ok(f)
}
fn atomic(p: &Path, data: &[u8]) -> Result<()> {
    let temp = p.with_extension(format!("tmp-{}", Id::generate()?.as_str()));
    let result = (|| -> Result<()> {
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&temp)?;
        f.write_all(data)?;
        f.sync_all()?;
        fs::rename(&temp, p)?;
        fs::File::open(
            p.parent()
                .ok_or_else(|| anyhow::anyhow!("queue parent missing"))?,
        )?
        .sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
pub fn fingerprint(config: &NarrationConfig) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(config)?)))
}
pub fn enqueue(
    store: &Path,
    kind: Kind,
    target: &Id,
    revision: &Id,
    lens: &str,
    config: &NarrationConfig,
) -> Result<Request> {
    let _reader = Reader::open(store)?;
    let _guard = lock(store)?;
    let r = Request {
        settings_hash: fingerprint(config)?,
        contract: CONTRACT,
        nonce: Id::generate()?,
        target: target.clone(),
        revision: revision.clone(),
        kind,
        lens: lens.into(),
        created_at: jiff::Timestamp::now().as_second(),
    };
    atomic(&path(store, "request"), &serde_json::to_vec(&r)?)?;
    Ok(r)
}
pub fn peek(store: &Path) -> Option<Request> {
    read(&path(store, "request"))
        .or_else(|| read(&path(store, "running")))
        .filter(|r| !cancelled(store, r))
}
pub fn running(store: &Path) -> Option<Request> {
    read(&path(store, "running"))
}
pub fn cancel_all(store: &Path) -> Result<()> {
    let _reader = Reader::open(store)?;
    let _guard = lock(store)?;
    if read(&path(store, "request")).is_some() {
        fs::remove_file(path(store, "request"))?;
    }
    if let Some(r) = read(&path(store, "running")) {
        atomic(&path(store, "cancel"), r.nonce.as_str().as_bytes())?;
    }
    Ok(())
}
pub fn claim(store: &Path, r: &Request) -> Result<()> {
    let _guard = lock(store)?;
    let pending = read(&path(store, "request"));
    if let Some(p) = pending {
        ensure!(p.nonce == r.nonce, "queue changed");
        fs::rename(path(store, "request"), path(store, "running"))?;
    } else {
        ensure!(
            read(&path(store, "running")).is_some_and(|p| p.nonce == r.nonce),
            "request unavailable"
        );
    }
    Ok(())
}
pub fn cancelled(store: &Path, r: &Request) -> bool {
    fs::read_to_string(path(store, "cancel")).is_ok_and(|s| s == r.nonce.as_str())
}
pub fn finish(store: &Path, r: &Request) {
    if let Ok(_guard) = lock(store) {
        if read(&path(store, "running")).is_some_and(|p| p.nonce == r.nonce) {
            let _ = fs::remove_file(path(store, "running"));
        }
        if cancelled(store, r) {
            let _ = fs::remove_file(path(store, "cancel"));
        }
    }
}
pub fn cancel(store: &Path, target: &Id, revision: &Id) -> Result<()> {
    let _reader = Reader::open(store)?;
    let _guard = lock(store)?;
    if let Some(r) = read(&path(store, "request"))
        && r.target == *target
        && r.revision == *revision
    {
        fs::remove_file(path(store, "request"))?;
    }
    if let Some(r) = read(&path(store, "running"))
        && r.target == *target
        && r.revision == *revision
    {
        atomic(&path(store, "cancel"), r.nonce.as_str().as_bytes())?;
    }
    Ok(())
}
