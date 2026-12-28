//! Multi-host mesh: controller registry of remote agents + outbound agent client.

use adboard_protocol::{
    now_ms, ControlMode, ControllerToAgent, Device, DeviceStatus, HostInfo, HostLink, HostStatus, MappedTap, NavActionType,
    NavTargetResult, NormalizedPoint, PointerPhase, Role, SessionAction, SessionStatus,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, Mutex, RwLock};
use tracing::{info, warn};
use uuid::Uuid;

const AGENT_STALE_SECS: u64 = 15;
/// An agent connection silent for this long is closed by the controller (heartbeats come every 5 s).
pub const AGENT_DEAD_AFTER: Duration = Duration::from_secs(45);
const PROXY_TIMEOUT: Duration = Duration::from_secs(8);
/// How a notice about an agent's connection starts.
pub const HOST_NOTICE: &str = "agent ";
/// A host that is gone stays in the list, as offline, for this long.
const LOST_SHOWN_MS: u64 = 24 * 3_600_000;

/// What is remembered about a host's connection, also while it is away.
struct HostRecord {
    name: String,
    os: String,
    connections: u32,
    link: HostLink,
    last_seen_ms: u64,
    silent: bool,
    capabilities: Option<HostCapabilities>,
}

/// What an agent said it can do when it connected.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostCapabilities {
    /// Its ADBoard release (`null` from older agents).
    pub version: Option<String>,
    pub adb: adboard_protocol::AdbAvailability,
    pub scrcpy: adboard_protocol::ScrcpyAvailability,
    pub inject: adboard_protocol::InjectMode,
    /// It gave an address this controller can reach for video and files.
    pub video_proxy: bool,
    /// It sends its events here.
    pub events: bool,
}

/// How a host's connection changed.
#[derive(Debug, PartialEq, Eq)]
pub enum LinkChange {
    WentSilent,
    /// It answers again after this many seconds.
    SpeaksAgain(u64),
}

/// A silent agent's phones: what was online is only "stale" now. Offline and unauthorized phones stay as reported.
fn devices_as_known(devices: &[Device], silent_for: Duration) -> Vec<Device> {
    let stale = silent_for > Duration::from_secs(AGENT_STALE_SECS);
    devices
        .iter()
        .cloned()
        .map(|mut device| {
            if stale && device.status == DeviceStatus::Online {
                device.status = DeviceStatus::Stale;
            }
            device
        })
        .collect()
}

pub type CmdTx = mpsc::UnboundedSender<ControllerToAgent>;

struct PendingTap {
    tx: oneshot::Sender<Result<Vec<MappedTap>, String>>,
}

struct PendingNav {
    tx: oneshot::Sender<Result<Vec<NavTargetResult>, String>>,
}

struct PendingSession {
    tx: oneshot::Sender<Result<SessionStatus, String>>,
}

struct Pending {
    taps: HashMap<String, PendingTap>,
    navs: HashMap<String, PendingNav>,
    sessions: HashMap<String, PendingSession>,
}

pub struct RemoteHost {
    pub host_id: String,
    pub host_name: String,
    pub os: String,
    pub last_seen: Instant,
    pub devices: Vec<Device>,
    pub sessions: HashMap<String, SessionStatus>,
    pub cmd_tx: CmdTx,
    /// Agent HTTP base for video WS proxy (`http://host:port`).
    pub http_base: Option<String>,
    /// Which connection registered this host. A connection that has been replaced must not
    /// remove its successor when it finally ends (`unregister_conn`).
    pub conn_id: u64,
    /// Wakes the connection's socket task so it stops (it was replaced, or went silent).
    pub cancel: Arc<tokio::sync::Notify>,
}

/// Controller-side registry of connected agents.
pub struct MeshRegistry {
    hosts: RwLock<HashMap<String, RemoteHost>>,
    /// Every host seen since this ADBoard started.
    records: std::sync::Mutex<HashMap<String, HostRecord>>,
    pending: Mutex<Pending>,
    local_host_id: String,
    local_host_name: String,
    local_os: String,
}

impl MeshRegistry {
    pub fn new(local_host_id: String, local_host_name: String) -> Arc<Self> {
        Arc::new(Self {
            hosts: RwLock::new(HashMap::new()),
            records: std::sync::Mutex::default(),
            pending: Mutex::new(Pending {
                taps: HashMap::new(),
                navs: HashMap::new(),
                sessions: HashMap::new(),
            }),
            local_host_id,
            local_host_name,
            local_os: detect_os(),
        })
    }

    pub async fn register(
        &self,
        host_id: String,
        host_name: String,
        os: String,
        cmd_tx: CmdTx,
        http_base: Option<String>,
        cancel: Arc<tokio::sync::Notify>,
    ) -> Result<u64, String> {
        static CONNECTIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let conn_id = CONNECTIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let http_base = http_base.and_then(|raw| {
            let clean = clean_http_base(&raw);
            if clean.is_none() {
                warn!(%host_id, "ignoring the agent's http_base: it is not a plain http(s) address on a network the token may cross");
            }
            clean
        });
        let mut hosts = self.hosts.write().await;
        if let Some(existing) = hosts.get(&host_id) {
            // The same agent connected again (it restarted, or its old connection died silently):
            // the old connection is finished, so stop its tasks instead of leaving them running.
            warn!(
                host_id = %host_id,
                old_connection = existing.conn_id,
                new_connection = conn_id,
                "replacing existing agent connection"
            );
            existing.cancel.notify_one();
        }
        self.note_connected(&host_id, &host_name, &os);
        hosts.insert(
            host_id.clone(),
            RemoteHost {
                host_id: host_id.clone(),
                host_name,
                os,
                last_seen: Instant::now(),
                devices: Vec::new(),
                sessions: HashMap::new(),
                cmd_tx,
                http_base,
                conn_id,
                cancel,
            },
        );
        info!(%host_id, conn_id, "agent registered");
        Ok(conn_id)
    }

    fn records(&self) -> std::sync::MutexGuard<'_, HashMap<String, HostRecord>> {
        self.records.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn note_connected(&self, host_id: &str, name: &str, os: &str) {
        let now = now_ms();
        let mut records = self.records();
        let record = records.entry(host_id.to_string()).or_insert_with(|| HostRecord {
            name: name.into(),
            os: os.into(),
            connections: 0,
            link: HostLink::default(),
            last_seen_ms: now,
            silent: false,
            capabilities: None,
        });
        (record.name, record.os) = (name.into(), os.into());
        record.connections += 1;
        record.link.reconnects = record.connections - 1;
        record.link.connected_ms = now;
        record.link.events = false;
        (record.last_seen_ms, record.silent) = (now, false);
    }

    pub fn note_capabilities(&self, host_id: &str, capabilities: HostCapabilities) {
        if let Some(record) = self.records().get_mut(host_id) {
            record.capabilities = Some(capabilities);
        }
    }

    /// What the agent said when it last connected.
    pub fn capabilities_of(&self, host_id: &str) -> Option<HostCapabilities> {
        self.records().get(host_id).and_then(|record| record.capabilities.clone())
    }

    /// The agent sends its events here.
    pub fn note_events(&self, host_id: &str) {
        if let Some(record) = self.records().get_mut(host_id) {
            record.link.events = true;
        }
    }

    /// When this host was lost, if it is back after being away: milliseconds.
    pub fn away_for(&self, host_id: &str) -> Option<u64> {
        let records = self.records();
        let link = &records.get(host_id)?.link;
        link.lost_ms.filter(|_| link.reconnects > 0).map(|lost| link.connected_ms.saturating_sub(lost))
    }

    /// Look at how long the agent has been quiet. Reports the moment it stops answering and the moment it answers again.
    pub async fn check_silence(&self, host_id: &str, conn_id: u64) -> Option<LinkChange> {
        let quiet = self.silence_of(host_id, conn_id).await?;
        let stale = quiet > Duration::from_secs(AGENT_STALE_SECS);
        let now = now_ms();
        let mut records = self.records();
        let record = records.get_mut(host_id)?;
        record.last_seen_ms = now.saturating_sub(quiet.as_millis() as u64);
        if stale == record.silent {
            return None;
        }
        record.silent = stale;
        if stale {
            record.link.silences += 1;
            record.link.silent_ms = Some(record.last_seen_ms);
            Some(LinkChange::WentSilent)
        } else {
            Some(LinkChange::SpeaksAgain(now.saturating_sub(record.link.silent_ms.unwrap_or(now)) / 1000))
        }
    }

    /// How long since the agent last sent anything (None when it is not registered).
    pub async fn silence_of(&self, host_id: &str, conn_id: u64) -> Option<Duration> {
        let hosts = self.hosts.read().await;
        hosts
            .get(host_id)
            .filter(|h| h.conn_id == conn_id)
            .map(|h| h.last_seen.elapsed())
    }

    pub async fn http_base(&self, host_id: &str) -> Option<String> {
        self.hosts
            .read()
            .await
            .get(host_id)
            .and_then(|h| h.http_base.clone())
    }

    /// Remove `host_id` only if it is still registered by connection `conn_id`. A connection that
    /// was replaced by a newer one (the agent reconnected) ends later and must not remove it.
    pub async fn unregister_conn(&self, host_id: &str, conn_id: u64) -> bool {
        let mut hosts = self.hosts.write().await;
        match hosts.get(host_id) {
            Some(host) if host.conn_id == conn_id => {
                let gone = hosts.remove(host_id);
                if let (Some(record), Some(host)) = (self.records().get_mut(host_id), gone) {
                    record.last_seen_ms = now_ms().saturating_sub(host.last_seen.elapsed().as_millis() as u64);
                    record.link.lost_ms = Some(now_ms());
                }
                info!(%host_id, conn_id, "agent unregistered");
                true
            }
            Some(host) => {
                info!(%host_id, conn_id, current = host.conn_id, "an old agent connection ended; the newer one stays");
                false
            }
            None => false,
        }
    }

    /// Drop every agent (this node stopped being a controller).
    pub async fn disconnect_all(&self) {
        for (_, host) in self.hosts.write().await.drain() {
            host.cancel.notify_one();
        }
    }

    pub async fn touch(&self, host_id: &str) {
        if let Some(h) = self.hosts.write().await.get_mut(host_id) {
            h.last_seen = Instant::now();
        }
    }

    pub async fn set_devices(&self, host_id: &str, devices: Vec<Device>) -> bool {
        let mut hosts = self.hosts.write().await;
        let Some(h) = hosts.get_mut(host_id) else {
            return false;
        };
        h.last_seen = Instant::now();
        let changed = !devices_shallow_eq(&h.devices, &devices);
        h.devices = devices;
        // A closed virtual display leaves nothing behind.
        let RemoteHost { devices, sessions, .. } = h;
        sessions.retain(|serial, _| {
            crate::virtual_display::parse_display_key(serial).is_none() || devices.iter().any(|d| d.serial == *serial)
        });
        changed
    }

    /// An agent said it added (`Ok`) or closed (`Err(serial)`) a virtual display. Its next device list says the same; this
    /// only spares the page the moment until then.
    pub async fn note_display(&self, host_id: &str, change: Result<Device, &str>) {
        let mut hosts = self.hosts.write().await;
        let Some(host) = hosts.get_mut(host_id) else { return };
        match change {
            Ok(mut device) => {
                device.host_id.get_or_insert_with(|| host_id.to_string());
                if !host.devices.iter().any(|d| d.serial == device.serial) {
                    host.devices.push(device);
                }
            }
            Err(serial) => {
                host.devices.retain(|d| d.serial != serial);
                host.sessions.remove(serial);
            }
        }
    }

    pub async fn set_session(&self, host_id: &str, session: SessionStatus) {
        if let Some(h) = self.hosts.write().await.get_mut(host_id) {
            h.last_seen = Instant::now();
            h.sessions.insert(session.serial.clone(), session);
        }
    }

    /// The phones of every registered agent. While an agent is silent its last report is old, so its
    /// "online" phones are reported `stale` (nothing may treat them as ready) until it answers again
    /// or its connection is dropped.
    pub async fn remote_devices(&self) -> Vec<Device> {
        let hosts = self.hosts.read().await;
        let mut out = Vec::new();
        for h in hosts.values() {
            out.extend(devices_as_known(&h.devices, h.last_seen.elapsed()));
        }
        out
    }

    pub async fn remote_sessions(&self) -> Vec<SessionStatus> {
        let hosts = self.hosts.read().await;
        let mut out = Vec::new();
        for h in hosts.values() {
            out.extend(h.sessions.values().cloned());
        }
        out
    }

    pub async fn host_infos(&self, local_device_count: usize) -> Vec<HostInfo> {
        let mut list = vec![HostInfo {
            host_id: self.local_host_id.clone(),
            name: self.local_host_name.clone(),
            os: self.local_os.clone(),
            status: HostStatus::Online,
            device_count: local_device_count,
            local: true,
            last_seen_ms: Some(now_ms()),
            link: None,
        }];
        let hosts = self.hosts.read().await;
        for h in hosts.values() {
            let age = h.last_seen.elapsed();
            let status = if age > Duration::from_secs(AGENT_STALE_SECS) {
                HostStatus::Stale
            } else {
                HostStatus::Online
            };
            list.push(HostInfo {
                host_id: h.host_id.clone(),
                name: h.host_name.clone(),
                os: h.os.clone(),
                status,
                device_count: h.devices.len(),
                local: false,
                last_seen_ms: Some(now_ms().saturating_sub(age.as_millis() as u64)),
                link: self.records().get(&h.host_id).map(|r| r.link.clone()),
            });
        }
        // Hosts that were here and are not any more: seeing them offline is better than wondering.
        let now = now_ms();
        for (id, record) in self.records().iter() {
            if hosts.contains_key(id) || *id == self.local_host_id || record.link.lost_ms.is_none_or(|lost| now.saturating_sub(lost) > LOST_SHOWN_MS) {
                continue;
            }
            list.push(HostInfo {
                host_id: id.clone(),
                name: record.name.clone(),
                os: record.os.clone(),
                status: HostStatus::Offline,
                device_count: 0,
                local: false,
                last_seen_ms: Some(record.last_seen_ms),
                link: Some(record.link.clone()),
            });
        }
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }

    pub async fn registered_count(&self) -> usize {
        self.hosts.read().await.len()
    }

    pub async fn owner_of_serial(&self, serial_or_id: &str) -> Option<String> {
        let hosts = self.hosts.read().await;
        for h in hosts.values() {
            if h.devices
                .iter()
                .any(|d| d.serial == serial_or_id || d.id == serial_or_id)
            {
                return Some(h.host_id.clone());
            }
        }
        None
    }

    /// Proxy a tap to a remote agent and wait for MappedTap results.
    pub async fn proxy_tap(
        &self,
        host_id: &str,
        mode: ControlMode,
        target_ids: Vec<String>,
        normalized: NormalizedPoint,
    ) -> Result<Vec<MappedTap>, String> {
        let request_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().await;
            pending.taps.insert(request_id.clone(), PendingTap { tx });
        }
        self.send(
            host_id,
            ControllerToAgent::Tap {
                request_id: request_id.clone(),
                mode,
                target_ids,
                normalized,
            },
        )
        .await?;
        match tokio::time::timeout(PROXY_TIMEOUT, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("agent dropped tap response".into()),
            Err(_) => {
                self.pending.lock().await.taps.remove(&request_id);
                Err(format!("tap proxy timeout for host {host_id}"))
            }
        }
    }

    pub async fn proxy_pointer(
        &self,
        host_id: &str,
        mode: ControlMode,
        target_ids: Vec<String>,
        phase: PointerPhase,
        tool: adboard_protocol::PointerTool,
        normalized: NormalizedPoint,
        frame_width: u32,
        frame_height: u32,
    ) -> Result<Vec<MappedTap>, String> {
        let request_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().await;
            pending.taps.insert(request_id.clone(), PendingTap { tx });
        }
        self.send(
            host_id,
            ControllerToAgent::Pointer {
                request_id: request_id.clone(),
                mode,
                target_ids,
                phase,
                tool,
                normalized,
                frame_width,
                frame_height,
            },
        )
        .await?;
        match tokio::time::timeout(PROXY_TIMEOUT, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("agent dropped pointer response".into()),
            Err(_) => {
                self.pending.lock().await.taps.remove(&request_id);
                Err(format!("pointer proxy timeout for host {host_id}"))
            }
        }
    }

    pub async fn proxy_nav(
        &self,
        host_id: &str,
        mode: ControlMode,
        target_ids: Vec<String>,
        action: NavActionType,
    ) -> Result<Vec<NavTargetResult>, String> {
        let request_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().await;
            pending.navs.insert(request_id.clone(), PendingNav { tx });
        }
        self.send(
            host_id,
            ControllerToAgent::Nav {
                request_id: request_id.clone(),
                mode,
                target_ids,
                action,
            },
        )
        .await?;
        match tokio::time::timeout(PROXY_TIMEOUT, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("agent dropped nav response".into()),
            Err(_) => {
                self.pending.lock().await.navs.remove(&request_id);
                Err(format!("nav proxy timeout for host {host_id}"))
            }
        }
    }

    pub async fn proxy_session(
        &self,
        host_id: &str,
        serial: &str,
        action: SessionAction,
    ) -> Result<SessionStatus, String> {
        let request_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().await;
            pending
                .sessions
                .insert(request_id.clone(), PendingSession { tx });
        }
        let msg = match action {
            SessionAction::Start => ControllerToAgent::SessionStart {
                request_id: request_id.clone(),
                serial: serial.into(),
            },
            SessionAction::Stop => ControllerToAgent::SessionStop {
                request_id: request_id.clone(),
                serial: serial.into(),
            },
            SessionAction::Restart => ControllerToAgent::SessionRestart {
                request_id: request_id.clone(),
                serial: serial.into(),
            },
        };
        self.send(host_id, msg).await?;
        match tokio::time::timeout(PROXY_TIMEOUT, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("agent dropped session response".into()),
            Err(_) => {
                self.pending.lock().await.sessions.remove(&request_id);
                Err(format!("session proxy timeout for host {host_id}"))
            }
        }
    }

    async fn send(&self, host_id: &str, msg: ControllerToAgent) -> Result<(), String> {
        let hosts = self.hosts.read().await;
        let h = hosts
            .get(host_id)
            .ok_or_else(|| format!("unknown remote host: {host_id}"))?;
        h.cmd_tx
            .send(msg)
            .map_err(|_| format!("agent {host_id} command channel closed"))
    }

    pub async fn complete_tap(
        &self,
        request_id: &str,
        result: Result<Vec<MappedTap>, String>,
    ) {
        if let Some(p) = self.pending.lock().await.taps.remove(request_id) {
            let _ = p.tx.send(result);
        }
    }

    pub async fn complete_nav(
        &self,
        request_id: &str,
        result: Result<Vec<NavTargetResult>, String>,
    ) {
        if let Some(p) = self.pending.lock().await.navs.remove(request_id) {
            let _ = p.tx.send(result);
        }
    }

    pub async fn complete_session(
        &self,
        request_id: &str,
        result: Result<SessionStatus, String>,
    ) {
        if let Some(p) = self.pending.lock().await.sessions.remove(request_id) {
            let _ = p.tx.send(result);
        }
    }
}

fn devices_shallow_eq(a: &[Device], b: &[Device]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b.iter()).all(|(x, y)| {
        x.serial == y.serial
            && x.status == y.status
            && x.model == y.model
            && x.host == y.host
            && x.host_id == y.host_id
            && x.resolution.width == y.resolution.width
            && x.resolution.height == y.resolution.height
    })
}

pub fn detect_os() -> String {
    std::env::consts::OS.to_string()
}

/// `--role` and `ADBOARD_ROLE`, each if given.
pub fn parse_role() -> (Option<Role>, Option<Role>) {
    let env = crate::env::var("ROLE").ok().filter(|v| !v.trim().is_empty()).map(|v| parse_role_str(&v));
    (cli_role(), env)
}

fn cli_role() -> Option<Role> {
    // Prefer CLI: --role controller|agent
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--role" {
            if let Some(v) = args.next() {
                return Some(parse_role_str(&v));
            }
        } else if let Some(v) = arg.strip_prefix("--role=") {
            return Some(parse_role_str(v));
        }
    }
    None
}

fn parse_role_str(v: &str) -> Role {
    match v.trim().to_ascii_lowercase().as_str() {
        "agent" => Role::Agent,
        _ => Role::Controller,
    }
}

pub fn controller_ws_url() -> Option<String> {
    crate::env::var("CONTROLLER_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|s| {
            // Accept http(s) base or full ws path.
            if s.contains("/ws/agent") {
                s.replace("http://", "ws://")
                    .replace("https://", "wss://")
            } else if let Some(rest) = s.strip_prefix("http://") {
                format!("ws://{rest}/ws/agent")
            } else if let Some(rest) = s.strip_prefix("https://") {
                format!("wss://{rest}/ws/agent")
            } else if let Some(rest) = s.strip_prefix("ws://") {
                if rest.contains("/ws/agent") {
                    s
                } else {
                    format!("ws://{}/ws/agent", rest.trim_end_matches('/'))
                }
            } else if let Some(rest) = s.strip_prefix("wss://") {
                if rest.contains("/ws/agent") {
                    s
                } else {
                    format!("wss://{}/ws/agent", rest.trim_end_matches('/'))
                }
            } else {
                format!("ws://{}/ws/agent", s.trim_end_matches('/'))
            }
        })
}

/* ------------------------- where the shared token may travel ------------------------- */

/// True for addresses and names on a private network: loopback, RFC 1918, link-local, CGNAT (Tailscale), unique-local
/// IPv6, single-label names and `.local`/`.lan`/`.internal`/`.home.arpa`/`.ts.net`.
fn host_is_local_network(host: &str) -> bool {
    use std::net::IpAddr;
    let host = host.trim_matches(|c| c == '[' || c == ']');
    if let Ok(ip) = host.parse::<IpAddr>() {
        return match ip.to_canonical() {
            IpAddr::V4(v4) => {
                let o = v4.octets();
                v4.is_loopback() || v4.is_private() || v4.is_link_local() || (o[0] == 100 && (64..128).contains(&o[1]))
            }
            IpAddr::V6(v6) => {
                let first = v6.segments()[0];
                v6.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
            }
        };
    }
    let lower = host.to_ascii_lowercase();
    !lower.contains('.')
        || [".local", ".lan", ".internal", ".home.arpa", ".ts.net"].iter().any(|suffix| lower.ends_with(suffix))
}

fn allow_plaintext_mesh() -> bool {
    matches!(crate::env::var("ALLOW_PLAINTEXT_MESH").as_deref(), Ok("1") | Ok("true") | Ok("yes"))
}

/// The mesh sends the shared token (full control of every phone) in a header. Over `ws://` or `http://` that is
/// readable on the wire, which is fine on a private network and not across the internet: refuse unless the other end is
/// on a private network, the address is `wss://`/`https://`, or `ADBOARD_ALLOW_PLAINTEXT_MESH=1` says otherwise.
pub fn check_mesh_transport(raw: &str) -> Result<(), String> {
    let url = url::Url::parse(raw.trim()).map_err(|e| format!("{raw}: {e}"))?;
    match url.scheme() {
        "wss" | "https" => Ok(()),
        "ws" | "http" => {
            let host = url.host_str().ok_or_else(|| "the address has no host".to_string())?;
            if host_is_local_network(host) || allow_plaintext_mesh() {
                Ok(())
            } else {
                Err(format!(
                    "{host} is not on a private network, so the agent token would cross the internet unencrypted. Use wss:// / https:// (a reverse proxy with TLS), or set ADBOARD_ALLOW_PLAINTEXT_MESH=1 if you accept that"
                ))
            }
        }
        other => Err(format!("unsupported scheme \"{other}\"")),
    }
}

/// The base address an agent says its HTTP API has, cleaned: http(s) only, a host, no credentials, query or path, and
/// never a link-local or unspecified address (the cloud metadata service is `169.254.169.254`). The controller will
/// POST commands, with the token, to whatever this names.
pub fn clean_http_base(raw: &str) -> Option<String> {
    let url = url::Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    if url.query().is_some() || url.fragment().is_some() || !matches!(url.path(), "" | "/") {
        return None;
    }
    let host = url.host_str()?;
    if let Ok(ip) = host.trim_matches(|c| c == '[' || c == ']').parse::<std::net::IpAddr>() {
        let bad = match ip.to_canonical() {
            std::net::IpAddr::V4(v4) => v4.is_link_local() || v4.is_unspecified() || v4.is_broadcast() || v4.is_multicast(),
            std::net::IpAddr::V6(v6) => v6.is_unspecified() || v6.is_multicast() || (v6.segments()[0] & 0xffc0) == 0xfe80,
        };
        if bad {
            return None;
        }
    } else if host.eq_ignore_ascii_case("metadata.google.internal") {
        return None;
    }
    check_mesh_transport(url.as_str()).ok()?;
    Some(url.as_str().trim_end_matches('/').to_string())
}

#[cfg(test)]
mod transport_tests {
    use super::*;

    #[test]
    fn private_networks_may_use_plain_http_and_the_internet_may_not() {
        for ok in ["ws://127.0.0.1:3848/ws/agent", "ws://192.168.1.20:3848", "http://10.0.0.5:3848", "http://172.20.1.2:3848", "ws://100.100.1.2:3848", "http://[fd00::1]:3848", "ws://adboard-pc:3848", "ws://pc.local:3848", "http://box.ts.net:3848", "wss://adboard.example.com/ws/agent", "https://203.0.113.9"] {
            assert!(check_mesh_transport(ok).is_ok(), "{ok}");
        }
        for bad in ["ws://203.0.113.9:3848/ws/agent", "http://adboard.example.com:3848", "ws://8.8.8.8", "ftp://10.0.0.1"] {
            assert!(check_mesh_transport(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_advertised_http_base_is_cleaned_or_dropped() {
        assert_eq!(clean_http_base("http://192.168.1.20:3848/").as_deref(), Some("http://192.168.1.20:3848"));
        assert_eq!(clean_http_base(" https://adboard.example.com ").as_deref(), Some("https://adboard.example.com"));
        for bad in [
            "http://169.254.169.254",
            "http://user:pass@10.0.0.1:3848",
            "http://10.0.0.1:3848/x?y=1",
            "http://10.0.0.1:3848/prefix",
            "http://0.0.0.0:3848",
            "http://metadata.google.internal",
            "file:///etc/passwd",
            "not a url",
            "http://203.0.113.9:3848",
        ] {
            assert_eq!(clean_http_base(bad), None, "{bad}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> Arc<MeshRegistry> {
        MeshRegistry::new("ctl".into(), "controller".into())
    }

    async fn register(mesh: &MeshRegistry, id: &str) -> (u64, Arc<tokio::sync::Notify>) {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let cancel = Arc::new(tokio::sync::Notify::new());
        let conn = mesh
            .register(id.into(), id.into(), "linux".into(), tx, None, cancel.clone())
            .await
            .unwrap();
        (conn, cancel)
    }

    fn phone(serial: &str, status: DeviceStatus) -> Device {
        let mut device = crate::mock::mock_fleet_of("test", "test", 1).remove(0);
        device.id = serial.into();
        device.serial = serial.into();
        device.status = status;
        device
    }

    #[test]
    fn a_silent_agents_online_phones_are_stale_and_the_rest_are_unchanged() {
        let phones = vec![
            phone("on", DeviceStatus::Online),
            phone("off", DeviceStatus::Offline),
            phone("auth", DeviceStatus::Unauthorized),
        ];
        let fresh = devices_as_known(&phones, Duration::from_secs(AGENT_STALE_SECS));
        assert_eq!(fresh[0].status, DeviceStatus::Online, "an agent heard from just now");
        let silent = devices_as_known(&phones, Duration::from_secs(AGENT_STALE_SECS + 1));
        assert_eq!(silent[0].status, DeviceStatus::Stale);
        assert_eq!(silent[1].status, DeviceStatus::Offline);
        assert_eq!(silent[2].status, DeviceStatus::Unauthorized);
    }

    #[tokio::test]
    async fn remote_phones_are_stale_while_the_agent_is_silent_and_online_again_when_it_speaks() {
        let mesh = registry();
        register(&mesh, "lxc").await;
        mesh.set_devices("lxc", vec![phone("remote-1", DeviceStatus::Online)]).await;
        assert_eq!(mesh.remote_devices().await[0].status, DeviceStatus::Online);

        // The agent has not been heard from for longer than the stale limit.
        mesh.hosts.write().await.get_mut("lxc").unwrap().last_seen = Instant::now() - Duration::from_secs(AGENT_STALE_SECS + 5);
        assert_eq!(mesh.remote_devices().await[0].status, DeviceStatus::Stale);
        assert_eq!(mesh.host_infos(0).await[1].status, HostStatus::Stale, "the host list says the same");

        mesh.touch("lxc").await;
        assert_eq!(mesh.remote_devices().await[0].status, DeviceStatus::Online);
    }

    #[tokio::test]
    async fn a_hosts_connection_is_remembered_through_silence_loss_and_return() {
        let mesh = registry();
        let (first, _) = register(&mesh, "lxc").await;
        assert_eq!(mesh.away_for("lxc"), None, "the first time is not a return");
        assert_eq!(mesh.check_silence("lxc", first).await, None);
        let quiet = |secs: u64| {
            let mesh = mesh.clone();
            async move { mesh.hosts.write().await.get_mut("lxc").unwrap().last_seen = Instant::now() - Duration::from_secs(secs) }
        };
        quiet(AGENT_STALE_SECS + 5).await;
        assert_eq!(mesh.check_silence("lxc", first).await, Some(LinkChange::WentSilent));
        assert_eq!(mesh.check_silence("lxc", first).await, None, "said once");
        quiet(0).await;
        assert!(matches!(mesh.check_silence("lxc", first).await, Some(LinkChange::SpeaksAgain(secs)) if secs >= AGENT_STALE_SECS));

        mesh.note_events("lxc");
        assert!(mesh.unregister_conn("lxc", first).await);
        let infos = mesh.host_infos(0).await;
        let gone = infos.iter().find(|h| h.host_id == "lxc").expect("still listed");
        let link = gone.link.clone().unwrap();
        assert_eq!((gone.status, gone.device_count, link.silences, link.reconnects), (HostStatus::Offline, 0, 1, 0));
        assert!(link.lost_ms.is_some() && link.silent_ms.is_some() && link.events);
        assert_eq!(mesh.registered_count().await, 0);

        register(&mesh, "lxc").await;
        assert!(mesh.away_for("lxc").is_some());
        let infos = mesh.host_infos(0).await;
        let back: Vec<_> = infos.iter().filter(|h| h.host_id == "lxc").collect();
        assert_eq!((back.len(), back[0].status, back[0].link.as_ref().unwrap().reconnects), (1, HostStatus::Online, 1));
        assert!(infos.iter().find(|h| h.local).unwrap().link.is_none());
    }

    #[tokio::test]
    async fn an_old_connection_ending_does_not_remove_the_newer_one() {
        let mesh = registry();
        let (old, old_cancel) = register(&mesh, "lxc").await;
        let (new, _new_cancel) = register(&mesh, "lxc").await; // the agent reconnected
        assert_ne!(old, new);
        // The old connection is told to stop...
        tokio::time::timeout(Duration::from_secs(1), old_cancel.notified()).await.expect("the old connection is cancelled");
        // ...and when it finally ends it must not take the new registration with it.
        assert!(!mesh.unregister_conn("lxc", old).await);
        assert!(mesh.silence_of("lxc", new).await.is_some(), "the host is still registered");
        assert!(mesh.unregister_conn("lxc", new).await);
        assert!(mesh.silence_of("lxc", new).await.is_none());
        assert!(!mesh.unregister_conn("lxc", new).await, "removing twice is harmless");
    }

    #[tokio::test]
    async fn several_agents_disconnecting_together_do_not_affect_each_other() {
        let mesh = registry();
        let mut conns = Vec::new();
        for id in ["a", "b", "c"] {
            conns.push((id, register(&mesh, id).await.0));
        }
        // a and b drop at the same moment; c keeps running.
        let (ra, rb) = tokio::join!(mesh.unregister_conn("a", conns[0].1), mesh.unregister_conn("b", conns[1].1));
        assert!(ra && rb);
        assert!(mesh.silence_of("c", conns[2].1).await.is_some());
        assert_eq!(mesh.registered_count().await, 1);
    }

    #[tokio::test]
    async fn the_silence_of_a_connection_resets_when_the_agent_is_heard() {
        let mesh = registry();
        let (conn, _) = register(&mesh, "lxc").await;
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(mesh.silence_of("lxc", conn).await.unwrap() >= Duration::from_millis(80));
        mesh.touch("lxc").await;
        assert!(mesh.silence_of("lxc", conn).await.unwrap() < Duration::from_millis(80));
        assert!(mesh.silence_of("lxc", conn + 1).await.is_none(), "another connection's number is not this host's");
    }

    #[test]
    fn parses_controller_url_variants() {
        assert_eq!(
            {
                std::env::set_var("ADBOARD_CONTROLLER_URL", "http://127.0.0.1:3848");
                let u = controller_ws_url();
                std::env::remove_var("ADBOARD_CONTROLLER_URL");
                u
            },
            Some("ws://127.0.0.1:3848/ws/agent".into())
        );
        assert_eq!(
            {
                std::env::set_var(
                    "ADBOARD_CONTROLLER_URL",
                    "ws://127.0.0.1:3848/ws/agent",
                );
                let u = controller_ws_url();
                std::env::remove_var("ADBOARD_CONTROLLER_URL");
                u
            },
            Some("ws://127.0.0.1:3848/ws/agent".into())
        );
    }

    #[test]
    fn parse_role_defaults_controller() {
        // Don't rely on env pollution — exercise the string parser via public API path.
        assert_eq!(parse_role_str("agent"), Role::Agent);
        assert_eq!(parse_role_str("CONTROLLER"), Role::Controller);
        assert_eq!(parse_role_str(""), Role::Controller);
    }
}
