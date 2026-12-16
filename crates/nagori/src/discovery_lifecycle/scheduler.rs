//! The only scheduler task lives inside nagorid. It never analyzes SQLite itself.
use crate::config::{Config, DiscoveryConfig};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, process::Stdio, time::Instant};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    sync::watch,
    time::{Duration, timeout},
};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Signal {
    pub idle: bool,
    pub available: bool,
    /// Foreground/session observation is live, independent of idle-detector availability.
    pub tracking_available: bool,
    pub gaming: bool,
    pub audio: bool,
    pub shutdown: bool,
}
// Fresh desktop idle/lock evidence can supersede an old Wayland active value.
// Input resumption immediately revokes idle and invalidates stale session hints.
#[derive(Default, Debug)]
pub struct IdleSignals {
    session: Option<bool>,
    wayland: Option<bool>,
    effective: Option<bool>,
    session_was_idle: bool,
}
impl IdleSignals {
    pub fn observe_wayland(&mut self, value: Option<bool>) {
        self.wayland = value;
        if value == Some(false) {
            self.session = Some(false);
            self.session_was_idle = false;
        }
        self.effective = value.or(self.session);
    }
    pub fn observe_session(&mut self, value: Option<bool>) {
        let resumed = self.session_was_idle && value == Some(false);
        if let Some(idle) = value {
            self.session_was_idle = idle;
        }
        self.session = value;
        if resumed {
            // A fresh desktop wake invalidates an older idle notification too.
            self.wayland = Some(false);
            self.effective = Some(false);
        } else {
            self.effective = if value == Some(true) {
                value
            } else {
                self.wayland.or(value)
            };
        }
    }
    pub fn idle(&self) -> bool {
        self.effective == Some(true)
    }
    pub fn available(&self) -> bool {
        self.effective.is_some()
    }
}
#[derive(Default, Debug)]
pub struct Policy {
    pub idle_since: Option<u64>,
    pub used: bool,
    pub next_attempt: u64,
    pub was_idle: bool,
}
impl Policy {
    pub fn observe(&mut self, now: u64, s: Signal) {
        let idle = s.available && s.idle;
        if !idle {
            self.idle_since = None;
            self.used = false;
        } else if !self.was_idle {
            self.idle_since = Some(now);
        }
        self.was_idle = idle;
    }
    pub fn defer(
        &self,
        now: u64,
        s: Signal,
        c: &DiscoveryConfig,
        load: Option<f64>,
        manual: bool,
    ) -> &'static str {
        if !c.valid() {
            "invalid_settings"
        } else if !c.enabled && !manual {
            "disabled"
        } else if c.store.is_none() {
            "needs_setup"
        } else if !s.available {
            "session_unavailable"
        } else if !s.idle {
            "active"
        } else if s.gaming {
            "game_open"
        } else if s.audio {
            "playback_active"
        } else if self.used {
            "idle_session_budget"
        } else if now < self.next_attempt && !manual {
            "backoff_or_not_due"
        } else if self
            .idle_since
            .is_none_or(|t| now.saturating_sub(t) < c.idle_grace_seconds)
        {
            "idle_grace"
        } else if load.is_none_or(|v| v > 0.5) {
            "system_load"
        } else {
            "ready"
        }
    }
    fn defer_immediate(&self, s: Signal, c: &DiscoveryConfig, load: Option<f64>) -> &'static str {
        if !c.valid() {
            "invalid_settings"
        } else if c.store.is_none() {
            "needs_setup"
        } else if !s.tracking_available {
            "session_unavailable"
        } else if s.shutdown {
            "shutting_down"
        } else if s.gaming {
            "game_open"
        } else if load.is_none_or(|v| v > 0.5) {
            "system_load"
        } else {
            "ready"
        }
    }
}
pub fn narration_ready(
    policy: &Policy,
    now: u64,
    signal: Signal,
    config: &DiscoveryConfig,
) -> bool {
    config.valid()
        && signal.available
        && signal.idle
        && !signal.gaming
        && !signal.audio
        && policy
            .idle_since
            .is_some_and(|t| now.saturating_sub(t) >= config.idle_grace_seconds)
}
#[derive(Serialize, Deserialize)]
struct RuntimeStatus {
    schema_version: u32,
    state: String,
    owner_pid: u32,
    updated_at: i64,
    #[serde(default)]
    narration_eligible: bool,
    #[serde(default)]
    owner_start_ticks: Option<u64>,
    #[serde(default)]
    signal: Signal,
    #[serde(default)]
    idle_grace_remaining_seconds: Option<u64>,
}
struct Job {
    narration: Option<crate::narration::queue::Request>,
    manual: bool,
    immediate: bool,
    store: PathBuf,
    child: Child,
    start: Instant,
    cancel_at: Option<Instant>,
}
fn session_blocks_job(signal: Signal, immediate: bool) -> bool {
    !(if immediate {
        signal.tracking_available
    } else {
        signal.available
    }) || signal.gaming
        || signal.shutdown
        || (!immediate && (!signal.idle || signal.audio))
}
async fn cancel(job: &mut Job) {
    if job.cancel_at.is_some() {
        return;
    }
    job.cancel_at = Some(Instant::now());
    if let Some(mut input) = job.child.stdin.take() {
        let _ = timeout(Duration::from_millis(100), input.write_all(b"c")).await;
    }
}
async fn load() -> Option<f64> {
    let text = tokio::fs::read_to_string("/proc/loadavg").await.ok()?;
    Some(
        text.split_whitespace().next()?.parse::<f64>().ok()?
            / std::thread::available_parallelism().ok()?.get() as f64,
    )
}
async fn publish(
    store: &std::path::Path,
    state: &str,
    narration_eligible: bool,
    signal: Signal,
    idle_grace_remaining_seconds: Option<u64>,
) {
    use std::os::unix::fs::OpenOptionsExt;
    let start = tokio::fs::read_to_string("/proc/self/stat")
        .await
        .ok()
        .and_then(|s| {
            s.rsplit_once(") ")?
                .1
                .split_whitespace()
                .nth(19)?
                .parse::<u64>()
                .ok()
        });
    let value = RuntimeStatus {
        owner_start_ticks: start,
        signal,
        idle_grace_remaining_seconds,
        schema_version: 1,
        narration_eligible,
        state: state.into(),
        owner_pid: std::process::id(),
        updated_at: chrono::Utc::now().timestamp(),
    };
    let Some(path) = super::status_path(store) else {
        return;
    };
    let Some(directory) = path.parent() else {
        return;
    };
    if let Err(e) = tokio::fs::create_dir(directory).await
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return;
    }
    if tokio::fs::symlink_metadata(directory)
        .await
        .map_or(true, |m| !m.is_dir() || m.file_type().is_symlink())
    {
        return;
    }
    let Ok(nonce) = crate::discovery::Id::generate() else {
        return;
    };
    let temporary = path.with_extension(format!("tmp-{}-{}", std::process::id(), nonce.as_str()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true).mode(0o600);
    let result = async {
        let file = tokio::fs::OpenOptions::from(options)
            .open(&temporary)
            .await?;
        let mut file = file;
        file.write_all(&serde_json::to_vec(&value)?).await?;
        file.flush().await?;
        tokio::fs::rename(&temporary, &path).await?;
        Ok::<_, anyhow::Error>(())
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(temporary).await;
    }
}
fn completed_cutoff() -> String {
    (crate::clock::local_now().date_naive() - chrono::Duration::days(1)).to_string()
}
pub async fn run(
    mut signals: watch::Receiver<Signal>,
    database: PathBuf,
    config_path: PathBuf,
    initial: DiscoveryConfig,
) {
    let mut config = initial;
    let mut policy = Policy::default();
    let born = Instant::now();
    let mut job: Option<Job> = None;
    let mut last_config = Instant::now();
    let mut last_published = Instant::now() - Duration::from_secs(120);
    let mut last_state = String::new();
    let mut last_narration = false;
    let mut last_signal = Signal::default();
    let mut narration_enabled = false;
    loop {
        let prior = *signals.borrow();
        let wait = if job.is_some() {
            100
        } else if config.store.is_some() {
            if prior.idle && prior.available {
                1000
            } else {
                5000
            }
        } else {
            30000
        };
        tokio::select! {changed=signals.changed()=>{if changed.is_err(){break;}},_=tokio::time::sleep(Duration::from_millis(wait))=>{}}
        let signal = *signals.borrow();
        let now = born.elapsed().as_secs();
        policy.observe(now, signal);
        if last_config.elapsed() >= Duration::from_secs(30) {
            if let Ok(text) = tokio::fs::read_to_string(&config_path).await {
                match toml::from_str::<Config>(&text) {
                    Ok(c) => {
                        config = c.discovery;
                        narration_enabled = c.narration.enabled;
                    }
                    Err(_) => {
                        config.enabled = false;
                        narration_enabled = false;
                    }
                }
            }
            if tokio::fs::metadata(&config_path).await.is_err() {
                config.enabled = false;
                narration_enabled = false;
            }
            last_config = Instant::now();
        }
        if signal.shutdown {
            if let Some(j) = &mut job {
                cancel(j).await;
                let _ = timeout(Duration::from_secs(2), j.child.wait()).await;
                j.child.start_kill().ok();
            }
            break;
        }
        if let Some(j) = &mut job {
            if session_blocks_job(signal, j.immediate)
                || (j.narration.is_some() && !narration_enabled)
                || (!config.enabled && !j.manual)
                || config.store.as_ref() != Some(&j.store)
                || j.start.elapsed() > Duration::from_secs(10)
                || load().await.is_none_or(|v| v > 0.5)
            {
                cancel(j).await;
            }
            if j.cancel_at
                .is_some_and(|t| t.elapsed() > Duration::from_secs(2))
            {
                j.child.start_kill().ok();
            }
            match j.child.try_wait() {
                Ok(Some(exit)) => {
                    let mut output = Vec::new();
                    if let Some(stdout) = j.child.stdout.take() {
                        let _ = stdout.take(16385).read_to_end(&mut output).await;
                    }
                    let next = serde_json::from_slice::<serde_json::Value>(&output)
                        .ok()
                        .and_then(|v| v["data"]["maintenance"]["next_attempt_ts"].as_i64());
                    if j.narration.is_none() {
                        policy.next_attempt = now
                            + if exit.success() {
                                next.map_or(86400, |t| {
                                    (t - chrono::Utc::now().timestamp()).max(30) as u64
                                })
                            } else {
                                3600
                            };
                    }
                    if let Some(request) = j.narration.clone() {
                        let store = j.store.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            crate::narration::queue::finish(&store, &request)
                        })
                        .await;
                    }
                    job = None;
                }
                Err(_) => {
                    j.child.start_kill().ok();
                    policy.next_attempt = now + 3600;
                    if let Some(request) = j.narration.clone() {
                        let selected = j.store.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            crate::narration::queue::finish(&selected, &request)
                        })
                        .await;
                    }
                    job = None;
                }
                _ => {}
            }
        }
        let Some(store) = config.store.as_ref() else {
            continue;
        };
        let immediate = tokio::fs::try_exists(super::request_now_path(store))
            .await
            .unwrap_or(false);
        let narration = if narration_enabled && !immediate {
            let selected = store.clone();
            tokio::task::spawn_blocking(move || crate::narration::queue::peek(&selected))
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        let manual = immediate
            || narration.is_some()
            || tokio::fs::try_exists(super::request_path(store))
                .await
                .unwrap_or(false);
        let state = if job.is_some() {
            "running"
        } else {
            let cheap = if immediate {
                policy.defer_immediate(signal, &config, Some(0.0))
            } else {
                policy.defer(now, signal, &config, Some(0.0), manual)
            };
            let reason = if cheap == "ready" {
                if immediate {
                    policy.defer_immediate(signal, &config, load().await)
                } else {
                    policy.defer(now, signal, &config, load().await, manual)
                }
            } else {
                cheap
            };
            if reason == "ready" {
                if narration.is_some() {
                    publish(
                        store,
                        "narration_ready",
                        narration_ready(&policy, now, signal, &config),
                        signal,
                        policy.idle_since.map(|t| {
                            config
                                .idle_grace_seconds
                                .saturating_sub(now.saturating_sub(t))
                        }),
                    )
                    .await;
                }
                let command = std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|p| p.join("nagori")));
                let claimed = if let Some(request) = narration.clone() {
                    let selected = store.clone();
                    tokio::task::spawn_blocking(move || {
                        crate::narration::queue::claim(&selected, &request)
                    })
                    .await
                    .is_ok_and(|r| r.is_ok())
                } else {
                    true
                };
                let spawned = command.filter(|_| claimed).and_then(|binary| {
                    let mut c = Command::new("/usr/bin/prlimit");
                    c.args([
                        "--cpu=8",
                        "--as=536870912",
                        "--",
                        "/usr/bin/nice",
                        "-n",
                        "15",
                    ])
                    .arg(binary);
                    if let Some(request) = &narration {
                        c.arg("--config")
                            .arg(&config_path)
                            .args(["--json", "narration", "show", "--store"])
                            .arg(store)
                            .args([
                                "--kind",
                                if matches!(request.kind, crate::narration::Kind::Chapter) {
                                    "chapter"
                                } else {
                                    "discovery"
                                },
                                "--id",
                                request.target.as_str(),
                                "--revision",
                                request.revision.as_str(),
                                "--lens",
                                &request.lens,
                                "--generate",
                                "--worker",
                            ]);
                    } else {
                        c.args(["--json", "discovery", "--store"])
                            .arg(store)
                            .arg("maintain")
                            .arg("--activity-database")
                            .arg(&database)
                            .arg("--activity-config")
                            .arg(&config_path)
                            .arg("--through")
                            .arg(completed_cutoff())
                            .arg("--source-label")
                            .arg(&config.source_label);
                        if manual {
                            c.arg("--force");
                        }
                    }
                    c.stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .kill_on_drop(true);
                    c.spawn().ok()
                });
                policy.used = true;
                if immediate {
                    let _ = tokio::fs::remove_file(super::request_now_path(store)).await;
                }
                if let Some(child) = spawned {
                    job = Some(Job {
                        narration: narration.clone(),
                        manual,
                        immediate,
                        store: store.clone(),
                        child,
                        start: Instant::now(),
                        cancel_at: None,
                    });
                    "running"
                } else {
                    if let Some(request) = narration {
                        let selected = store.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            crate::narration::queue::finish(&selected, &request)
                        })
                        .await;
                    }
                    policy.next_attempt = now + 3600;
                    "worker_unavailable"
                }
            } else {
                reason
            }
        };
        let narration_eligible = narration_ready(&policy, now, signal, &config);
        if signal != last_signal
            || state != last_state
            || narration_eligible != last_narration
            || last_published.elapsed() >= Duration::from_secs(60)
        {
            publish(
                store,
                state,
                narration_eligible,
                signal,
                policy.idle_since.map(|t| {
                    config
                        .idle_grace_seconds
                        .saturating_sub(now.saturating_sub(t))
                }),
            )
            .await;
            last_signal = signal;
            last_narration = narration_eligible;
            last_state = state.into();
            last_published = Instant::now();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narration_reuses_idle_grace_even_when_discovery_autorun_is_disabled() {
        let c = DiscoveryConfig::default();
        let mut policy = Policy::default();
        let idle = Signal {
            available: true,
            idle: true,
            ..Default::default()
        };
        policy.observe(0, idle);
        assert!(!narration_ready(&policy, 299, idle, &c));
        assert!(narration_ready(&policy, 300, idle, &c));
        assert!(!narration_ready(
            &policy,
            300,
            Signal {
                gaming: true,
                ..idle
            },
            &c
        ));
        assert!(!narration_ready(
            &policy,
            300,
            Signal {
                audio: true,
                ..idle
            },
            &c
        ));
        assert!(!narration_ready(
            &policy,
            300,
            Signal {
                available: false,
                ..idle
            },
            &c
        ));
        policy.observe(
            301,
            Signal {
                idle: false,
                ..idle
            },
        );
        assert!(!narration_ready(&policy, 302, idle, &c));
    }
    #[test]
    fn worker_requests_a_completed_cutoff() {
        assert!(crate::living::window(&completed_cutoff()).is_ok());
    }
    #[test]
    fn grace_resume_game_load_and_single_budget() {
        let c = DiscoveryConfig {
            enabled: true,
            store: Some("/tmp/fixture.db".into()),
            idle_grace_seconds: 300,
            ..Default::default()
        };
        let mut p = Policy::default();
        let mut s = Signal {
            idle: true,
            available: true,
            ..Default::default()
        };
        p.observe(0, s);
        assert_eq!(p.defer(299, s, &c, Some(0.1), false), "idle_grace");
        assert_eq!(p.defer(300, s, &c, Some(0.1), false), "ready");
        s.gaming = true;
        assert_eq!(p.defer(300, s, &c, Some(0.1), false), "game_open");
        s.gaming = false;
        assert_eq!(p.defer(300, s, &c, Some(0.8), false), "system_load");
        p.used = true;
        assert_eq!(p.defer(300, s, &c, Some(0.1), false), "idle_session_budget");
        s.idle = false;
        p.observe(301, s);
        s.idle = true;
        p.observe(302, s);
        assert_eq!(p.defer(400, s, &c, Some(0.1), false), "idle_grace");
        assert_eq!(p.defer(602, s, &c, Some(0.1), false), "ready");
    }
}
#[cfg(test)]
mod cancellation_tests {
    use super::*;
    #[tokio::test(flavor = "current_thread")]
    async fn cancel_pipe_is_prompt_and_child_is_reaped() {
        let child = Command::new("/bin/sh")
            .args(["-c", "read value"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut job = Job {
            narration: None,
            manual: false,
            immediate: false,
            store: "/tmp/fixture".into(),
            child,
            start: Instant::now(),
            cancel_at: None,
        };
        let start = Instant::now();
        cancel(&mut job).await;
        timeout(Duration::from_millis(500), job.child.wait())
            .await
            .unwrap()
            .unwrap();
        assert!(start.elapsed() < Duration::from_millis(500));
        assert!(job.cancel_at.is_some());
    }
}

#[cfg(test)]
mod immediate_tests {
    use super::*;
    #[test]
    fn explicit_now_bypasses_idle_playback_grace_and_budget_but_not_safety() {
        let config = DiscoveryConfig {
            store: Some("/tmp/synthetic.db".into()),
            ..Default::default()
        };
        let policy = Policy {
            used: true,
            next_attempt: u64::MAX,
            ..Default::default()
        };
        let signal = Signal {
            available: true,
            tracking_available: true,
            idle: false,
            audio: true,
            ..Default::default()
        };
        assert_eq!(policy.defer_immediate(signal, &config, Some(0.1)), "ready");
        assert_eq!(
            policy.defer_immediate(
                Signal {
                    gaming: true,
                    ..signal
                },
                &config,
                Some(0.1)
            ),
            "game_open"
        );
        assert_eq!(
            policy.defer_immediate(signal, &config, Some(0.8)),
            "system_load"
        );
        assert_eq!(policy.defer_immediate(signal, &config, None), "system_load");
        assert_eq!(
            policy.defer_immediate(
                Signal {
                    tracking_available: false,
                    ..signal
                },
                &config,
                Some(0.1)
            ),
            "session_unavailable"
        );
        assert_eq!(
            policy.defer_immediate(
                Signal {
                    shutdown: true,
                    ..signal
                },
                &config,
                Some(0.1)
            ),
            "shutting_down"
        );
        assert_eq!(
            policy.defer(100, signal, &config, Some(0.1), false),
            "disabled"
        );
        assert_eq!(
            policy.defer(100, signal, &config, Some(0.1), true),
            "active"
        );
        assert!(!narration_ready(&policy, 100, signal, &config));
        assert!(!session_blocks_job(signal, true));
        assert_eq!(
            policy.defer_immediate(
                Signal {
                    available: false,
                    ..signal
                },
                &config,
                Some(0.1)
            ),
            "ready"
        );
        assert!(session_blocks_job(signal, false));
        assert!(session_blocks_job(
            Signal {
                gaming: true,
                ..signal
            },
            true
        ));
        assert!(session_blocks_job(
            Signal {
                tracking_available: false,
                ..signal
            },
            true
        ));
        assert!(session_blocks_job(
            Signal {
                shutdown: true,
                ..signal
            },
            true
        ));
    }
}

#[cfg(test)]
mod idle_signal_tests {
    use super::*;
    #[test]
    fn fresh_desktop_idle_supersedes_old_wayland_active_but_resume_revokes_it() {
        let mut s = IdleSignals::default();
        assert!(!s.available());
        s.observe_wayland(Some(false));
        assert!(!s.idle());
        s.observe_session(Some(true));
        assert!(s.idle());
        let mut p = Policy::default();
        let c = DiscoveryConfig::default();
        let signal = Signal {
            idle: s.idle(),
            available: s.available(),
            ..Default::default()
        };
        p.observe(10, signal);
        assert!(!narration_ready(&p, 309, signal, &c));
        assert!(narration_ready(&p, 310, signal, &c));
        s.observe_wayland(Some(false));
        assert!(!s.idle());
        s.observe_wayland(None);
        assert!(!s.idle(), "disconnect must not revive stale session idle");
        p.observe(
            311,
            Signal {
                idle: s.idle(),
                available: s.available(),
                ..Default::default()
            },
        );
        assert!(p.idle_since.is_none());
    }
    #[test]
    fn source_loss_and_inhibited_desktop_remain_honest() {
        let mut s = IdleSignals::default();
        s.observe_wayland(Some(true));
        s.observe_session(None);
        assert!(
            s.idle(),
            "disabled desktop idle cannot suppress genuine input-idle evidence"
        );
        s.observe_wayland(None);
        assert!(!s.idle());
        s.observe_session(None);
        assert!(!s.available());
        s.observe_session(Some(true));
        assert!(s.idle());
        s.observe_session(Some(false));
        assert!(!s.idle());
        s.observe_wayland(Some(false));
        s.observe_session(Some(true));
        s.observe_session(None);
        assert!(!s.idle());
    }
}

#[cfg(test)]
mod desktop_resume_tests {
    use super::*;
    #[test]
    fn desktop_wake_invalidates_stale_wayland_idle_without_reviving_it_on_poll() {
        let mut s = IdleSignals::default();
        s.observe_wayland(Some(true));
        s.observe_session(Some(true));
        s.observe_session(None);
        s.observe_session(Some(false));
        assert!(!s.idle());
        s.observe_session(Some(false));
        assert!(!s.idle());
        s.observe_wayland(Some(true));
        assert!(s.idle());
    }
}
