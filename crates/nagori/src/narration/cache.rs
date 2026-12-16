use super::*;
use std::{
    fs,
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
};
const OWNER: &str = "nagori-local-narration-v1";
pub fn directory() -> Result<PathBuf> {
    Ok(dirs::cache_dir()
        .ok_or_else(|| anyhow::anyhow!("cache unavailable"))?
        .join("nagori/narration-v1"))
}
pub fn key(c: &NarrationConfig, i: &Input) -> Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(
            &json!({"contract":CONTRACT,"vocabulary":super::composition::VERSION,"config":c,"evidence":i})
        )?)
    ))
}
fn regular(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_file() && !m.file_type().is_symlink() && m.len() <= 8192)
}
pub fn get(dir: &Path, key: &str, i: &Input) -> Result<Option<Framing>> {
    let p = dir.join(format!("{key}.json"));
    if !regular(&p) {
        return Ok(None);
    }
    let data: Value = match serde_json::from_reader(fs::File::open(p)?) {
        Ok(v) => v,
        Err(_) => return Ok(None),
    };
    if data["owner"] != OWNER {
        return Ok(None);
    }
    Ok(serde_json::to_string(&data["framing"])
        .ok()
        .and_then(|s| super::validated(&s, i).ok()))
}
pub fn lock(dir: &Path) -> Result<fs::File> {
    fs::create_dir_all(dir)?;
    ensure!(
        fs::symlink_metadata(dir)?.is_dir() && !fs::symlink_metadata(dir)?.file_type().is_symlink(),
        "invalid cache directory"
    );
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    let p = dir.join(".lock");
    ensure!(
        !fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()),
        "invalid cache lock"
    );
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(p)?;
    file.try_lock()?;
    Ok(file)
}
fn entries(dir: &Path) -> Result<Vec<PathBuf>> {
    if !dir.exists() {
        return Ok(vec![]);
    }
    ensure!(
        !fs::symlink_metadata(dir)?.file_type().is_symlink(),
        "invalid cache directory"
    );
    let mut out = Vec::new();
    for e in fs::read_dir(dir)?.take(130) {
        let p = e?.path();
        let name = p.file_name().and_then(|v| v.to_str()).unwrap_or("");
        let named = name
            .strip_suffix(".json")
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            || name
                .strip_prefix(".tmp-")
                .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        if named && regular(&p) {
            let Ok(v) = serde_json::from_reader::<_, Value>(fs::File::open(&p)?) else {
                continue;
            };
            if v["owner"] == OWNER {
                out.push(p)
            }
        }
    }
    Ok(out)
}
pub fn put(dir: &Path, key: &str, f: &Framing) -> Result<()> {
    ensure!(
        fs::read_dir(dir)?.take(130).count() < 130,
        "cache directory needs explicit cleanup"
    );
    let mut paths = entries(dir)?;
    paths.sort_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok());
    while paths.len() >= 64 {
        fs::remove_file(paths.remove(0))?;
    }
    let temporary = dir.join(format!(".tmp-{}", Id::generate()?.as_str()));
    let outcome = (|| -> Result<()> {
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&temporary)?;
        file.write_all(&serde_json::to_vec(&json!({"owner":OWNER,"framing":f}))?)?;
        file.sync_all()?;
        fs::rename(&temporary, dir.join(format!("{key}.json")))?;
        fs::File::open(dir)?.sync_all()?;
        Ok(())
    })();
    if outcome.is_err() {
        let _ = fs::remove_file(temporary);
    }
    outcome
}
pub fn clear(dir: &Path) -> Result<usize> {
    if !dir.exists() {
        return Ok(0);
    }
    let _guard = lock(dir)?;
    let files = entries(dir)?;
    let count = files.len();
    for p in files {
        fs::remove_file(p)?;
    }
    Ok(count)
}
