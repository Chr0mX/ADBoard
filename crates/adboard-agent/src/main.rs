mod access;
mod access_settings;
mod adb;
mod api;
mod app_controls;
mod app_icon;
mod audio;
mod backoff;
mod cron;
mod device_manager;
mod controller_sync;
mod controllers;
mod device_info;
mod device_models;
mod node;
mod diagnostics;
mod shizuku_release;
mod data_dir;
mod device_ops;
mod env;
mod events;
mod flow;
mod follow;
mod force_portrait;
mod logcat;
mod gesture;
mod hardware_model;
mod health;
mod hevc;
mod auth_log;
mod host_files;
mod ios;
mod mesh;
mod migrate;
mod mesh_client;
mod mock;
mod notify;
mod ocr;
mod imaging;
mod instance;
mod passkeys;
mod phone_db;
mod paths;
mod principal;
mod private_file;
mod proxy;
mod quiet_cycle;
mod remote_events;
mod auto_rules;
mod script_runner;
mod rate_limit;
mod screen_recording;
mod scrcpy_control;
mod scrcpy_video;
mod session;
mod stream_watch;
mod macro_automation;
mod macro_resume;
mod macro_triggers;
mod macro_runner;
mod mcp;
mod shared_store;
mod session_file;
mod system_api;
mod totp;
mod uploads;
mod video;
// Virtual displays: see docs/virtual-display.md. Some helpers are not used yet.
#[allow(dead_code)]
mod virtual_display;
mod virtual_display_store;
mod users;
mod web_auth;

use crate::adb::adb_binary;
use crate::device_manager::AppState;
use crate::mesh::parse_role;
use adboard_protocol::Role;
use std::net::SocketAddr;
use tracing::info;
use tracing_subscriber::EnvFilter;

/// Uncommon port — UI uses 3847; avoid 3000/5173/8080.
const DEFAULT_PORT: u16 = 3848;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // TLS for wss:// controller URLs (mesh agents behind https proxies).
    let _ = rustls::crypto::ring::default_provider().install_default();
    let filter = || EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,tower_http=info,rmcp=warn"));
    // Log to the console and to logs/adboard.log in the ADBoard data folder.
    match data_dir::open_log_file() {
        Ok(file) => {
            use tracing_subscriber::fmt::writer::MakeWriterExt;
            tracing_subscriber::fmt()
                .with_env_filter(filter())
                .with_ansi(false)
                .with_writer(std::io::stdout.and(std::sync::Arc::new(file)))
                .init();
        }
        Err(error) => {
            tracing_subscriber::fmt().with_env_filter(filter()).init();
            tracing::warn!(%error, "no log file; logging to the console only");
        }
    }
    let data = data_dir::root();
    info!(path = %data.path.display(), source = ?data.source, "ADBoard data folder");
    if let Err(error) = data_dir::ensure_layout() {
        tracing::error!(%error, "cannot create the ADBoard data folder");
    }
    // Before anything reads the store or the account: bring older data over.
    migrate::run_at_startup();
    // Event history (logs/events.jsonl) and notification settings (config/monitoring.json).
    let monitoring = notify::init();
    events::init(monitoring.history);
    auto_rules::init();
    ocr::init();

    let (cli_role, env_role) = parse_role();
    let (role, role_source) = node::resolve(cli_role, env_role, node::saved_at_startup().mode);
    // The port follows only the flag or variable: switching the mode in Settings must not move the page.
    let port: u16 = crate::env::var("PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(match cli_role.or(env_role) {
            Some(Role::Agent) => DEFAULT_PORT + 1,
            _ => DEFAULT_PORT,
        });

    let host_name = crate::env::var("HOST").unwrap_or_else(|_| hostname_fallback());
    let host_id = crate::env::var("HOST_ID").unwrap_or_else(|_| host_name.clone());
    let bind_ip = parse_bind_ip();

    api::note_process_start();
    let adb = adb_binary();
    let state = AppState::new(role, host_id.clone(), host_name.clone(), port, adb);
    state.node().set_source(role_source);
    state.spawn_adb_watcher();
    ios::manager::spawn(state.clone());
    state.spawn_session_reaper();
    stream_watch::spawn(state.clone());
    api::spawn_video_history(state.clone());

    device_info::spawn_on_connect(state.clone());
    // Follows a controller whenever the node is in Agent mode.
    node::spawn_supervisor(state.clone());

    // Macro schedules run on the agent, with or without a browser open.
    macro_automation::spawn_scheduler(state.clone());
    macro_triggers::spawn(state.clone());
    // Before anything can start a run: what the last restart cut off is read first.
    macro_resume::spawn(state.clone());
    virtual_display_store::spawn(state.clone());
    // The repeating Quiet / normal cycle also runs here, and survives a restart.
    quiet_cycle::init();
    force_portrait::store().open(data_dir::config_dir().join("portrait-state.json"));
    quiet_cycle::spawn(state.clone());
    // Record phone and stream changes; send chosen events to Discord.
    notify::start(host_name.clone());
    events::spawn_watch(state.clone());
    logcat::spawn_crash_watch(state.clone());
    health::spawn(state.clone());
    auto_rules::spawn(state.clone());
    // Every data folder exists from the start, even when empty.
    data_dir::ensure_folders(&data_dir::root().path);
    // The virtual display limit chosen in Settings.
    virtual_display_store::load();
    // Phone model names: cached in the data folder, refreshed in the background.
    device_models::start(data_dir::root().path.clone());
    phone_db::start(data_dir::root().path.clone());
    let app = api::router(state);
    let addr = SocketAddr::from((bind_ip, port));
    let listener = tokio::net::TcpListener::bind(addr).await?;

    info!(
        %addr,
        role = role.as_str(),
        host_id = %host_id,
        host = %host_name,
        "adboard-agent listening (HTTP + WS)"
    );
    info!("  GET  /          (control UI)");
    info!("  GET  /health");
    info!("  GET  /api/bootstrap");
    info!("  GET  /api/devices");
    info!("  POST /api/devices/wireless");
    info!("  POST /api/devices/wireless/qr");
    info!("  GET  /api/hosts");
    info!("  GET  /api/sessions");
    info!("  POST /api/sessions/{{serial}}/start|stop|restart");
    info!("  POST /api/input/tap");
    info!("  POST /api/input/pointer");
    info!("  POST /api/input/nav");
    info!("  POST /api/input/install");
    info!("  GET  /api/scrcpy/options");
    info!("  POST /api/scrcpy/options");
    info!("  POST /api/input/clipboard");
    info!("  POST /api/input/clipboard/pull");
    info!("  POST /api/input/text");
    info!("  POST /api/input/key");
    info!("  WS   /ws/devices/{{serial}}/audio");
    info!("  POST /api/device/command");
    info!("  POST /api/device/push");
    info!("  GET  /api/device/pull");
    info!("  GET  /api/host/files");
    info!("  POST /api/host/files/op");
    info!("  WS   /ws");
    info!("  WS   /ws/agent   (controller: agent registration)");
    info!("  WS   /ws/devices/{{serial}}/video");

    // Ctrl+C, closing the window (Windows) or SIGTERM (Linux service) is a
    // clean stop: the history notes it, so the next start can tell a crash
    // from a normal exit.
    tokio::select! {
        served = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()) => served?,
        _ = stop_signal() => info!("stopping"),
    }
    macro_resume::closing();
    mcp::shutdown();
    web_auth::shutdown();
    events::shutdown();
    Ok(())
}

async fn stop_signal() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async { match term.as_mut() { Some(t) => { t.recv().await; } None => std::future::pending().await } } => {}
        }
    }
    #[cfg(windows)]
    {
        let mut close = tokio::signal::windows::ctrl_close().ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async { match close.as_mut() { Some(c) => { c.recv().await; } None => std::future::pending().await } } => {}
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// `ADBOARD_BIND` — IP to listen on.
/// - `127.0.0.1` — local UI / loopback only (safer default on a Windows USB host)
/// - `0.0.0.0` — all interfaces (needed so a remote Linux LXC agent can reach `/ws/agent`)
fn parse_bind_ip() -> [u8; 4] {
    match crate::env::var("BIND")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .as_deref()
    {
        None | Some("0.0.0.0") | Some("*") => [0, 0, 0, 0],
        Some("127.0.0.1") | Some("localhost") => [127, 0, 0, 1],
        Some(other) => {
            if let Ok(ip) = other.parse::<std::net::Ipv4Addr>() {
                ip.octets()
            } else {
                tracing::warn!(bind = other, "invalid ADBOARD_BIND — using 0.0.0.0");
                [0, 0, 0, 0]
            }
        }
    }
}

fn hostname_fallback() -> String {
    hostname::get_os_hostname().unwrap_or_else(|| {
        if cfg!(windows) {
            "windows-host".into()
        } else {
            "linux-agent".into()
        }
    })
}

mod hostname {
    pub fn get_os_hostname() -> Option<String> {
        std::env::var("COMPUTERNAME")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| std::env::var("HOSTNAME").ok().filter(|s| !s.is_empty()))
            .or_else(|| {
                #[cfg(unix)]
                {
                    std::fs::read_to_string("/etc/hostname")
                        .ok()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                }
                #[cfg(not(unix))]
                {
                    None
                }
            })
    }
}
