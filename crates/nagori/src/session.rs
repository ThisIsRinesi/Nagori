use anyhow::{Context, Result, anyhow};
use futures_util::StreamExt;
use std::{
    env,
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{Arc, Mutex},
    thread,
};
use tokio::{
    process::Command,
    sync::mpsc,
    time::{Duration, timeout},
};
use wayland_client::{
    Connection as WaylandConnection, Dispatch, EventQueue, Proxy as WaylandProxy, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat::WlSeat},
};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{Event as WaylandIdleNotificationEvent, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};
use zbus::{Connection as ZbusConnection, Proxy, proxy::SignalStream, zvariant::OwnedFd};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionStatus {
    pub idle: bool,
    pub idle_since_unix: Option<i64>,
    pub locked: bool,
    pub audio_playing: bool,
    pub audio_sources: Vec<AudioSource>,
    pub source: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioSource {
    pub app_class: String,
    pub pid: Option<i64>,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepEvent {
    Preparing,
    Resumed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleEvent {
    Idled { since_unix: i64 },
    Resumed { at_unix: i64 },
}

pub struct SleepEventMonitor {
    proxy: Proxy<'static>,
    stream: SignalStream<'static>,
    delay_inhibitor: Option<OwnedFd>,
}

pub struct IdleEventMonitor {
    receiver: mpsc::UnboundedReceiver<IdleEvent>,
    worker: IdleWorker,
}

#[derive(Default)]
struct IdleCancellation {
    cancelled: bool,
    socket: Option<UnixStream>,
}

struct IdleWorker {
    cancellation: Arc<Mutex<IdleCancellation>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl IdleWorker {
    fn cancel(&self) {
        let mut state = self.cancellation.lock().unwrap_or_else(|e| e.into_inner());
        state.cancelled = true;
        if let Some(socket) = &state.socket {
            // Shut down the shared socket, waking registry/roundtrip/dispatch reads.
            let _ = socket.shutdown(Shutdown::Both);
        }
    }

    async fn stop(&mut self) {
        self.cancel();
        if let Some(handle) = self.handle.take() {
            let _ = tokio::task::spawn_blocking(move || handle.join()).await;
        }
    }
}

impl Drop for IdleWorker {
    fn drop(&mut self) {
        self.cancel();
        if let Some(handle) = self.handle.take() {
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn_blocking(move || handle.join());
            } else {
                let _ = handle.join();
            }
        }
    }
}

impl Default for SessionStatus {
    fn default() -> Self {
        Self {
            idle: false,
            idle_since_unix: None,
            locked: false,
            audio_playing: false,
            audio_sources: Vec::new(),
            source: "default",
        }
    }
}

impl SessionStatus {
    pub fn should_pause(&self, pause_on_session_idle: bool, pause_on_session_locked: bool) -> bool {
        (pause_on_session_locked && self.locked)
            || (pause_on_session_idle && self.idle && !self.audio_playing)
    }
}

impl SleepEvent {
    fn from_logind_active(active: bool) -> Self {
        if active {
            Self::Preparing
        } else {
            Self::Resumed
        }
    }
}

impl SleepEventMonitor {
    pub async fn connect() -> Result<Self> {
        let connection = ZbusConnection::system()
            .await
            .context("failed to connect to system D-Bus")?;
        let proxy = Proxy::new_owned(
            connection,
            "org.freedesktop.login1",
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
        )
        .await
        .context("failed to create logind manager proxy")?;
        let stream = proxy
            .receive_signal("PrepareForSleep")
            .await
            .context("failed to subscribe to logind PrepareForSleep")?;
        let delay_inhibitor = match take_sleep_delay_inhibitor(&proxy).await {
            Ok(inhibitor) => Some(inhibitor),
            Err(error) => {
                tracing::debug!(
                    "logind sleep delay inhibitor unavailable; monitoring sleep passively: {error:#}"
                );
                None
            }
        };

        Ok(Self {
            proxy,
            stream,
            delay_inhibitor,
        })
    }

    pub async fn next_event(&mut self) -> Result<Option<SleepEvent>> {
        let Some(message) = self.stream.next().await else {
            return Ok(None);
        };
        let active: bool = message
            .body()
            .deserialize()
            .context("failed to parse logind PrepareForSleep signal")?;
        Ok(Some(SleepEvent::from_logind_active(active)))
    }

    pub async fn mark_handled(&mut self, event: SleepEvent) -> Result<()> {
        match event {
            SleepEvent::Preparing => {
                self.delay_inhibitor.take();
            }
            SleepEvent::Resumed => {
                if self.delay_inhibitor.is_none() {
                    match take_sleep_delay_inhibitor(&self.proxy).await {
                        Ok(inhibitor) => self.delay_inhibitor = Some(inhibitor),
                        Err(error) => {
                            tracing::debug!(
                                "failed to reacquire logind sleep delay inhibitor: {error:#}"
                            );
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

impl IdleEventMonitor {
    pub async fn connect(timeout_seconds: u64) -> Result<Self> {
        Self::connect_with(timeout_seconds, Duration::from_secs(2), || {
            WaylandConnection::connect_to_env().context("failed to connect to Wayland display")
        })
        .await
    }

    async fn connect_with(
        timeout_seconds: u64,
        startup_timeout: Duration,
        connect: impl FnOnce() -> Result<WaylandConnection> + Send + 'static,
    ) -> Result<Self> {
        let timeout_seconds = timeout_seconds.max(30);
        let (sender, receiver) = mpsc::unbounded_channel();
        let (ready_sender, ready_receiver) = tokio::sync::oneshot::channel();
        let cancellation = Arc::new(Mutex::new(IdleCancellation::default()));
        let worker_cancellation = cancellation.clone();
        let handle = thread::Builder::new()
            .name("nagori-wayland-idle".to_string())
            .spawn(move || {
                let result = (|| {
                    let connection = connect()?;
                    let socket =
                        UnixStream::from(connection.backend().poll_fd().try_clone_to_owned()?);
                    {
                        let mut state = worker_cancellation
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        if state.cancelled {
                            let _ = socket.shutdown(Shutdown::Both);
                            anyhow::bail!("Wayland idle startup cancelled");
                        }
                        state.socket = Some(socket);
                    }
                    init_wayland_idle_monitor(connection, timeout_seconds, sender)
                })();
                match result {
                    Ok((mut event_queue, mut state)) => {
                        let _ = ready_sender.send(Ok(()));
                        if let Err(error) = run_wayland_idle_monitor(&mut event_queue, &mut state) {
                            tracing::debug!("Wayland idle monitor stopped: {error:#}");
                        }
                    }
                    Err(error) => {
                        let _ = ready_sender.send(Err(error));
                    }
                }
            })
            .context("failed to spawn Wayland idle monitor")?;
        let mut worker = IdleWorker {
            cancellation,
            handle: Some(handle),
        };
        let ready = timeout(startup_timeout, ready_receiver)
            .await
            .context("Wayland idle monitor did not initialize")
            .and_then(|result| result.context("Wayland idle monitor startup wait failed"))
            .and_then(|result| result.context("failed to initialize Wayland idle monitor"));
        if let Err(error) = ready {
            worker.stop().await;
            return Err(error);
        }
        Ok(Self { receiver, worker })
    }

    pub async fn next_event(&mut self) -> Result<Option<IdleEvent>> {
        let event = self.receiver.recv().await;
        if event.is_none() {
            self.worker.stop().await;
        }
        Ok(event)
    }
}

struct WaylandIdleState {
    sender: mpsc::UnboundedSender<IdleEvent>,
    timeout_seconds: u64,
    _connection: WaylandConnection,
    _notifier: Option<ExtIdleNotifierV1>,
    _seat: Option<WlSeat>,
    _notification: Option<ExtIdleNotificationV1>,
}

fn init_wayland_idle_monitor(
    connection: WaylandConnection,
    timeout_seconds: u64,
    sender: mpsc::UnboundedSender<IdleEvent>,
) -> Result<(EventQueue<WaylandIdleState>, WaylandIdleState)> {
    let (globals, mut event_queue) = registry_queue_init::<WaylandIdleState>(&connection)
        .context("failed to read Wayland globals")?;
    let queue_handle = event_queue.handle();
    let notifier: ExtIdleNotifierV1 = globals
        .bind(&queue_handle, 1..=2, ())
        .context("Wayland compositor does not expose ext-idle-notify-v1")?;
    let seat: WlSeat = globals
        .bind(&queue_handle, 1..=9, ())
        .context("Wayland compositor does not expose wl_seat")?;
    let timeout_ms = timeout_seconds.saturating_mul(1_000).min(u32::MAX as u64) as u32;
    let notification = if notifier.version() >= 2 {
        notifier.get_input_idle_notification(timeout_ms, &seat, &queue_handle, ())
    } else {
        notifier.get_idle_notification(timeout_ms, &seat, &queue_handle, ())
    };
    let mut state = WaylandIdleState {
        sender,
        timeout_seconds,
        _connection: connection,
        _notifier: Some(notifier),
        _seat: Some(seat),
        _notification: Some(notification),
    };
    event_queue
        .roundtrip(&mut state)
        .context("failed to initialize Wayland idle notification")?;
    Ok((event_queue, state))
}

fn run_wayland_idle_monitor(
    event_queue: &mut EventQueue<WaylandIdleState>,
    state: &mut WaylandIdleState,
) -> Result<()> {
    loop {
        event_queue
            .blocking_dispatch(state)
            .context("Wayland idle monitor dispatch failed")?;
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for WaylandIdleState {
    fn event(
        _state: &mut Self,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &WaylandConnection,
        _queue_handle: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlSeat, ()> for WaylandIdleState {
    fn event(
        _state: &mut Self,
        _proxy: &WlSeat,
        _event: wayland_client::protocol::wl_seat::Event,
        _data: &(),
        _conn: &WaylandConnection,
        _queue_handle: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotifierV1, ()> for WaylandIdleState {
    fn event(
        _state: &mut Self,
        _proxy: &ExtIdleNotifierV1,
        _event: wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::Event,
        _data: &(),
        _conn: &WaylandConnection,
        _queue_handle: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for WaylandIdleState {
    fn event(
        state: &mut Self,
        _proxy: &ExtIdleNotificationV1,
        event: WaylandIdleNotificationEvent,
        _data: &(),
        _conn: &WaylandConnection,
        _queue_handle: &QueueHandle<Self>,
    ) {
        match event {
            WaylandIdleNotificationEvent::Idled => {
                let since_unix = crate::clock::unix_now() - state.timeout_seconds as i64;
                let _ = state.sender.send(IdleEvent::Idled { since_unix });
            }
            WaylandIdleNotificationEvent::Resumed => {
                let at_unix = crate::clock::unix_now();
                let _ = state.sender.send(IdleEvent::Resumed { at_unix });
            }
            _ => {}
        }
    }
}

async fn take_sleep_delay_inhibitor(proxy: &Proxy<'_>) -> Result<OwnedFd> {
    proxy
        .call(
            "Inhibit",
            &(
                "sleep",
                "Nagori",
                "Record sleep interval boundaries before suspend",
                "delay",
            ),
        )
        .await
        .context("failed to acquire logind sleep delay inhibitor")
}

pub async fn status() -> Result<SessionStatus> {
    // A user service may lack the compositor session's environment.
    let session_id = env::var("XDG_SESSION_ID").unwrap_or_else(|_| "auto".into());
    let properties = [
        "show-session",
        &session_id,
        "-p",
        "IdleHint",
        "-p",
        "LockedHint",
        "-p",
        "IdleSinceHint",
    ];
    let (output, audio) = tokio::join!(
        command_output("loginctl", &properties),
        audio_sources_with_fallback()
    );
    let mut status = parse_loginctl_status(&output?);
    status.audio_sources = audio;
    status.audio_playing = !status.audio_sources.is_empty();
    Ok(status)
}

async fn audio_sources_with_fallback() -> Vec<AudioSource> {
    match command_output("pactl", &["-f", "json", "list", "sink-inputs"])
        .await
        .and_then(|output| parse_audio_sources(&output))
    {
        Ok(sources) => sources,
        Err(error) => {
            tracing::debug!("audio playback status unavailable; assuming silent: {error:#}");
            Vec::new()
        }
    }
}

fn parse_audio_sources(output: &str) -> Result<Vec<AudioSource>> {
    let inputs: Vec<serde_json::Value> = serde_json::from_str(output)?;
    let mut sources = Vec::new();
    for input in inputs {
        if input["corked"].as_bool() != Some(false) || input["mute"].as_bool() != Some(false) {
            continue;
        }
        if let Some(volume) = input["volume"].as_object()
            && !volume.is_empty()
            && volume.values().all(|v| v["value"].as_u64() == Some(0))
        {
            continue;
        }
        let properties = &input["properties"];
        // Mixer routes and loopbacks remain uncorked even when no app is
        // playing. They are transport infrastructure, not listening activity.
        if properties["node.virtual"].as_bool() == Some(true)
            || properties["node.virtual"].as_str() == Some("true")
            || properties["node.passive"].as_bool() == Some(true)
            || properties["node.passive"].as_str() == Some("true")
        {
            continue;
        }
        let binary = properties["application.process.binary"]
            .as_str()
            .map(str::trim)
            .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case("unknown"))
            .or_else(|| {
                properties["application.name"]
                    .as_str()
                    .map(str::trim)
                    .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case("unknown"))
            });
        let Some(binary) = binary else { continue };
        let source = AudioSource {
            app_class: crate::identity::canonical_app_class(
                binary.strip_suffix("-bin").unwrap_or(binary),
            ),
            pid: properties["application.process.id"]
                .as_str()
                .and_then(|v| v.parse().ok()),
            title: properties["media.name"]
                .as_str()
                .filter(|s| !matches!(*s, "AudioStream" | "Playback" | "audio stream"))
                .map(str::to_owned),
        };
        if !sources.contains(&source) {
            sources.push(source);
        }
    }
    Ok(sources)
}

async fn command_output(program: &str, args: &[&str]) -> Result<String> {
    let output = timeout(
        Duration::from_secs(2),
        Command::new(program).args(args).kill_on_drop(true).output(),
    )
    .await
    .with_context(|| format!("timed out running {program} {}", args.join(" ")))?
    .with_context(|| format!("failed to run {program} {}", args.join(" ")))?;

    if !output.status.success() {
        return Err(anyhow!(
            "{program} {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

fn parse_loginctl_status(output: &str) -> SessionStatus {
    let mut status = SessionStatus {
        source: "loginctl",
        ..SessionStatus::default()
    };

    for line in output.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim() {
            "IdleHint" => status.idle = parse_bool_hint(value),
            "LockedHint" => status.locked = parse_bool_hint(value),
            "IdleSinceHint" => status.idle_since_unix = parse_logind_usec_epoch(value),
            _ => {}
        }
    }

    status
}

fn parse_bool_hint(value: &str) -> bool {
    matches!(value.trim(), "yes" | "true" | "1")
}

fn parse_logind_usec_epoch(value: &str) -> Option<i64> {
    let usec = value.trim().parse::<u64>().ok()?;
    if usec == 0 {
        return None;
    }
    i64::try_from(usec / 1_000_000).ok()
}

#[cfg(test)]
mod tests {
    use super::{SessionStatus, SleepEvent, parse_audio_sources, parse_loginctl_status};

    #[tokio::test]
    async fn stalled_wayland_startup_is_cancelled_and_joined_before_retry() {
        use std::io::Read;
        for _ in 0..8 {
            let (client, mut peer) = std::os::unix::net::UnixStream::pair().unwrap();
            peer.set_read_timeout(Some(std::time::Duration::from_secs(1)))
                .unwrap();
            let started = std::time::Instant::now();
            let result = super::IdleEventMonitor::connect_with(
                30,
                std::time::Duration::from_millis(30),
                move || Ok(wayland_client::Connection::from_socket(client)?),
            )
            .await;
            assert!(result.is_err());
            assert!(started.elapsed() < std::time::Duration::from_secs(1));
            // EOF proves the startup connection is gone, rather than left behind
            // blocked in a roundtrip while the next retry starts.
            let mut requests = Vec::new();
            peer.read_to_end(&mut requests).unwrap();
        }
    }

    #[tokio::test]
    async fn dropping_idle_monitor_wakes_blocked_worker() {
        use std::io::Read;
        let (mut client, _peer) = std::os::unix::net::UnixStream::pair().unwrap();
        let socket = client.try_clone().unwrap();
        let (finished, done) = tokio::sync::oneshot::channel();
        let handle = std::thread::spawn(move || {
            let _ = client.read(&mut [0; 8]);
            let _ = finished.send(());
        });
        let cancellation = std::sync::Arc::new(std::sync::Mutex::new(super::IdleCancellation {
            cancelled: false,
            socket: Some(socket),
        }));
        let (_sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        let monitor = super::IdleEventMonitor {
            receiver,
            worker: super::IdleWorker {
                cancellation,
                handle: Some(handle),
            },
        };
        drop(monitor);
        tokio::time::timeout(std::time::Duration::from_secs(1), done)
            .await
            .unwrap()
            .unwrap();
    }

    #[test]
    fn parses_loginctl_session_status() {
        assert_eq!(
            parse_loginctl_status("IdleHint=yes\nLockedHint=no\n"),
            SessionStatus {
                idle: true,
                idle_since_unix: None,
                locked: false,
                audio_playing: false,
                audio_sources: Vec::new(),
                source: "loginctl",
            }
        );
    }

    #[test]
    fn maps_logind_sleep_signal_boolean() {
        assert_eq!(SleepEvent::from_logind_active(true), SleepEvent::Preparing);
        assert_eq!(SleepEvent::from_logind_active(false), SleepEvent::Resumed);
    }

    #[test]
    fn pause_policy_is_configurable() {
        let status = SessionStatus {
            idle: true,
            idle_since_unix: None,
            locked: false,
            audio_playing: false,
            audio_sources: Vec::new(),
            source: "test",
        };
        assert!(status.should_pause(true, true));
        assert!(!status.should_pause(false, true));
    }

    #[test]
    fn active_audio_suppresses_idle_pause_but_not_lock_pause() {
        let mut status = SessionStatus {
            idle: true,
            idle_since_unix: None,
            locked: false,
            audio_playing: true,
            audio_sources: Vec::new(),
            source: "test",
        };
        assert!(!status.should_pause(true, true));

        status.locked = true;
        assert!(status.should_pause(true, true));
    }

    #[test]
    fn audio_sources_exclude_corked_muted_and_zero_volume() {
        let sources = parse_audio_sources(r#"[
            {"corked":false,"mute":false,"properties":{"application.process.binary":"zen-bin","application.process.id":"42","media.name":"Video - YouTube"}},
            {"corked":true,"mute":false},
            {"corked":false,"mute":true},
            {"corked":false,"mute":false,"volume":{"left":{"value":0}}},
            {"properties":{}}
        ]"#).unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].app_class, "zen");
        assert_eq!(sources[0].pid, Some(42));
    }

    #[test]
    fn audio_sources_exclude_always_running_mixer_routes() {
        let sources = parse_audio_sources(r#"[
            {"corked":false,"mute":false,"properties":{"node.virtual":"true","node.passive":"true","media.name":"OpenXLR_ch_sfx output"}},
            {"corked":false,"mute":false,"properties":{"node.virtual":true,"application.name":"Mixer"}},
            {"corked":false,"mute":false,"properties":{"node.passive":"true","application.name":"Loopback"}},
            {"corked":false,"mute":false,"properties":{"media.name":"Playback"}},
            {"corked":false,"mute":false,"properties":{"application.name":""}},
            {"corked":false,"mute":false,"properties":{"application.process.binary":"spotify","application.process.id":"42"}}
        ]"#).unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].app_class, "spotify");
        assert_eq!(sources[0].pid, Some(42));
    }

    #[test]
    fn audio_sources_exclude_virtual_and_unidentified_routes() {
        let sources = parse_audio_sources(r#"[
            {"corked":false,"mute":false,"properties":{"node.virtual":"true","application.name":"Virtual mixer"}},
            {"corked":false,"mute":false,"properties":{"node.virtual":true,"application.process.binary":"mixer"}},
            {"corked":false,"mute":false,"properties":{"media.name":"OpenXLR output"}},
            {"corked":false,"mute":false,"properties":{"application.process.binary":" ","application.name":"Spotify"}},
            {"corked":false,"mute":false,"properties":{"application.process.binary":"unknown"}}
        ]"#).unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].app_class, "Spotify");
    }

    #[test]
    fn parses_loginctl_idle_since_hint() {
        let status =
            parse_loginctl_status("IdleHint=yes\nLockedHint=no\nIdleSinceHint=1783123456000000\n");

        assert!(status.idle);
        assert_eq!(status.idle_since_unix, Some(1_783_123_456));
    }
}
