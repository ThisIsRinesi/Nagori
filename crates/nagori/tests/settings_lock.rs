use nagori::settings;
use serde_json::json;
use std::{
    fs,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
};

struct LockHolder(Child);
impl Drop for LockHolder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn concurrent_settings_save_is_rejected_and_killed_holder_releases_lock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(
        &path,
        "# preserved\n[tracking]\nidle_timeout_seconds = 180\n",
    )
    .unwrap();
    let original = fs::read_to_string(&path).unwrap();
    let revision = settings::read(&path).unwrap()["revision"].clone();
    let patch = json!({"revision":revision,"idle_timeout_seconds":300}).to_string();
    let child = Command::new("python3")
        .args([
            "-c",
            "import fcntl,sys,time\nf=open(sys.argv[1],'a')\nfcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)\nprint('locked',flush=True)\ntime.sleep(30)",
        ])
        .arg(path.with_extension("toml.settings-lock"))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut holder = LockHolder(child);
    let mut ready = String::new();
    BufReader::new(holder.0.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert_eq!(ready.trim(), "locked");
    assert!(settings::update(&path, &patch).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    holder.0.kill().unwrap();
    holder.0.wait().unwrap();
    settings::update(&path, &patch).unwrap();
    assert_eq!(
        settings::read(&path).unwrap()["values"]["idle_timeout_seconds"],
        300
    );
    assert!(fs::read_to_string(&path).unwrap().contains("# preserved"));
    assert!(path.with_extension("toml.settings-lock").exists());
    assert!(settings::update(&path, &patch).is_err());
}
