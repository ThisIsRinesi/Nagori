//! A narrow, database-independent configuration interface for the dashboard.
use crate::config::Config;
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    hash::{Hash, Hasher},
    io::{Read, Write},
    path::{Path, PathBuf},
};

fn contents(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(value) => Ok(value),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error.into()),
    }
}
fn revision(text: &str) -> String {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hash);
    format!("{:016x}", hash.finish())
}
fn snapshot(text: &str) -> Result<Value> {
    let config: Config = toml::from_str(text)
        .context("Invalid configuration; fix the TOML before editing settings")?;
    Ok(json!({"ok": true, "revision": revision(text), "values": {
        "idle_timeout_seconds": config.tracking.idle_timeout_seconds,
        "pause_on_session_idle": config.tracking.pause_on_session_idle,
        "browser_domains": config.privacy.browser_domains,
        "discovery_enabled":config.discovery.enabled,"discovery_idle_grace_seconds":config.discovery.idle_grace_seconds,"discovery_store":config.discovery.store,"narration":config.narration
    }}))
}
pub fn read(path: &Path) -> Result<Value> {
    snapshot(&contents(path)?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    revision: String,
    #[serde(default)]
    narration: Option<crate::narration::NarrationConfig>,
    #[serde(default)]
    idle_timeout_seconds: Option<u64>,
    #[serde(default)]
    pause_on_session_idle: Option<bool>,
    #[serde(default)]
    browser_domains: Option<bool>,
    #[serde(default)]
    discovery_enabled: Option<bool>,
    #[serde(default)]
    discovery_idle_grace_seconds: Option<u64>,
}
struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub fn update_stdin(path: &Path) -> Result<Value> {
    let mut input = String::new();
    std::io::stdin().take(16385).read_to_string(&mut input)?;
    if input.len() > 16384 {
        bail!("Settings patch is too large");
    }
    update(path, &input)
}
pub fn update(path: &Path, input: &str) -> Result<Value> {
    let patch: Patch = serde_json::from_str(input).context("Invalid settings patch")?;
    if patch
        .idle_timeout_seconds
        .is_some_and(|v| !(30..=3600).contains(&v))
    {
        bail!("Idle timeout must be between 30 and 3600 seconds");
    }
    if patch
        .discovery_idle_grace_seconds
        .is_some_and(|v| !(60..=3600).contains(&v))
    {
        bail!("Discovery idle grace must be between 60 and 3600 seconds");
    }
    if let Some(n) = &patch.narration {
        n.validate()?;
    }
    let parent = path
        .parent()
        .context("Configuration has no parent directory")?;
    fs::create_dir_all(parent)?;
    let lock_path = path.with_extension("toml.settings-lock");
    // Keep this inode in place. The OS releases the lock even after a crash;
    // unlinking it would let another writer lock a different file concurrently.
    let mut lock_options = fs::OpenOptions::new();
    lock_options
        .read(true)
        .write(true)
        .create(true)
        .truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        lock_options.mode(0o600);
    }
    let lock = lock_options.open(&lock_path)?;
    lock.try_lock()
        .context("Another settings update is in progress")?;
    let original = contents(path)?;
    if revision(&original) != patch.revision {
        bail!("Configuration changed elsewhere. Reload settings and try again.");
    }
    snapshot(&original)?;
    let mut doc = original.parse::<toml_edit::DocumentMut>()?;
    for (table, key, value) in [
        (
            "discovery",
            "enabled",
            patch.discovery_enabled.map(toml_edit::value),
        ),
        (
            "discovery",
            "idle_grace_seconds",
            patch
                .discovery_idle_grace_seconds
                .map(|v| toml_edit::value(v as i64)),
        ),
        (
            "tracking",
            "idle_timeout_seconds",
            patch
                .idle_timeout_seconds
                .map(|v| toml_edit::value(v as i64)),
        ),
        (
            "tracking",
            "pause_on_session_idle",
            patch.pause_on_session_idle.map(toml_edit::value),
        ),
        (
            "privacy",
            "browser_domains",
            patch.browser_domains.map(toml_edit::value),
        ),
    ] {
        if let Some(mut value) = value {
            if let Some(old) = doc
                .get(table)
                .and_then(|t| t.get(key))
                .and_then(|v| v.as_value())
            {
                *value.as_value_mut().unwrap().decor_mut() = old.decor().clone();
            }
            doc[table][key] = value;
        }
    }
    if let Some(n) = &patch.narration {
        let encoded = toml::to_string(n)?;
        let section = encoded.parse::<toml_edit::DocumentMut>()?;
        doc["narration"] = toml_edit::Item::Table(section.as_table().clone());
    }
    let updated = doc.to_string();
    let result = snapshot(&updated)?;
    let temporary = path.with_extension(format!("toml.settings-{}", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temporary)?;
    let _temporary_guard = Cleanup(temporary.clone());
    if let Ok(metadata) = fs::metadata(path) {
        file.set_permissions(metadata.permissions())?;
    }
    file.write_all(updated.as_bytes())?;
    file.sync_all()?;
    if contents(path)? != original {
        bail!("Configuration changed elsewhere. Reload settings and try again.");
    }
    fs::rename(&temporary, path)?;
    fs::File::open(parent)?.sync_all()?;
    if patch.narration.as_ref().is_some_and(|n| !n.enabled) {
        let config: Config = toml::from_str(&updated)?;
        if let Some(store) = config.discovery.store
            && crate::discovery::Reader::open(&store).is_ok()
        {
            let _ = crate::narration::queue::cancel_all(&store);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_comments_and_unrelated_settings_and_rejects_stale_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "# personal\n[tracking]\nidle_timeout_seconds = 180 # idle\n[apps.editor]\nalias = 'My editor'\n").unwrap();
        let before = read(&path).unwrap();
        let patch = json!({"revision": before["revision"], "idle_timeout_seconds": 300, "browser_domains": false}).to_string();
        let after = update(&path, &patch).unwrap();
        assert_eq!(after["values"]["idle_timeout_seconds"], 300);
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("# personal") && text.contains("# idle") && text.contains("'My editor'")
        );
        assert!(update(&path, &patch).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }
    #[test]
    fn validates_without_writing_or_opening_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let rev = read(&path).unwrap()["revision"].clone();
        for patch in [
            json!({"revision":rev,"idle_timeout_seconds":0}),
            json!({"revision":rev,"unknown":true}),
        ] {
            assert!(update(&path, &patch.to_string()).is_err());
            assert!(!path.exists());
        }
        update(
            &path,
            &json!({"revision":rev,"pause_on_session_idle":false}).to_string(),
        )
        .unwrap();
        assert_eq!(
            read(&path).unwrap()["values"]["pause_on_session_idle"],
            false
        );
    }
    #[test]
    fn legacy_settings_lock_does_not_block_a_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(path.with_extension("toml.settings-lock"), "").unwrap();
        let rev = read(&path).unwrap()["revision"].clone();
        update(
            &path,
            &json!({"revision":rev,"idle_timeout_seconds":300}).to_string(),
        )
        .unwrap();
        assert_eq!(read(&path).unwrap()["values"]["idle_timeout_seconds"], 300);
    }
}

#[cfg(test)]
mod narration_tests {
    use super::*;
    #[test]
    fn optional_local_narration_settings_preserve_atomic_revision_guards() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("settings.toml");
        fs::write(&p, "# keep\n[privacy]\nbrowser_domains = false\n").unwrap();
        let s = read(&p).unwrap();
        assert_eq!(s["values"]["narration"]["enabled"], false);
        let cfg = crate::narration::NarrationConfig {
            enabled: true,
            model: "fixture".into(),
            ..Default::default()
        };
        let patch = json!({"revision":s["revision"],"narration":cfg}).to_string();
        let result = update(&p, &patch).unwrap();
        assert_eq!(result["values"]["browser_domains"], false);
        assert!(fs::read_to_string(&p).unwrap().contains("# keep"));
        assert!(update(&p, &patch).is_err());
        let before = fs::read(&p).unwrap();
        let mut cfg = cfg;
        cfg.endpoint = "http://cloud.example:80".into();
        assert!(
            update(
                &p,
                &json!({"revision":result["revision"],"narration":cfg}).to_string()
            )
            .is_err()
        );
        assert_eq!(fs::read(&p).unwrap(), before);
    }
}
