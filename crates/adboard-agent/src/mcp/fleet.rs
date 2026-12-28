//! What is known about a phone, the computers, and this ADBoard itself. All only look.

use super::errors::{ToolError, ToolResult};
use super::read::{caller, reply};
use super::{Caller, Context, Server};
use crate::access::Level;
use adboard_protocol::{DeviceStatus, StreamState};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{tool, tool_router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// A snapshot older than this is called stale.
const STALE_AFTER_MS: u64 = 10 * 60 * 1000;

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeviceInfoArgs {
    /// A phone's id or serial; also one that is unplugged but was read before.
    pub device_id: String,
    /// Read everything from the phone again, as the page's refresh does.
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(deny_unknown_fields)]
pub struct NoArgs {}

/// The information snapshot of one phone: exactly what `GET /api/devices/{serial}/info` gives this account.
pub async fn device_info_value(cx: &Context, caller: &Caller, key: &str, refresh: bool) -> Result<Value, ToolError> {
    let present = cx.state.list_devices().await.iter().any(|d| d.id == key || d.serial == key);
    if present {
        // A phone this account may not see answers like one that does not exist, and the refusal is logged.
        cx.phone(caller, key, Level::View, "mcp get_device_info").await?;
    }
    let snapshot = crate::api::device_info_for(&cx.state, &caller.ctx(&cx.auth), key, refresh)
        .await
        .ok_or_else(|| ToolError::not_found("No such phone."))?;
    let now = adboard_protocol::now_ms();
    let stale = !snapshot.online || snapshot.error.is_some() || snapshot.last_seen_ms.is_none_or(|seen| now.saturating_sub(seen) > STALE_AFTER_MS);
    let offline = !snapshot.online;
    let mut value = serde_json::to_value(snapshot).map_err(|_| ToolError::internal())?;
    value["offline"] = json!(offline);
    value["stale"] = json!(stale);
    Ok(value)
}

async fn hosts(cx: &Context, caller: &Caller) -> ToolResult {
    cx.admin(caller, "mcp list_hosts")?;
    let mesh = cx.state.mesh();
    let mut hosts = Vec::new();
    for host in cx.state.list_hosts().await {
        let capabilities = if host.local {
            Some(json!({
                "version": env!("CARGO_PKG_VERSION"),
                "adb": cx.state.adb_availability(),
                "scrcpy": cx.state.scrcpy_availability(),
                "inject": cx.state.inject_mode(),
            }))
        } else {
            mesh.capabilities_of(&host.host_id).and_then(|c| serde_json::to_value(c).ok())
        };
        let mut value = serde_json::to_value(&host).map_err(|_| ToolError::internal())?;
        value["capabilities"] = capabilities.unwrap_or(Value::Null);
        hosts.push(value);
    }
    Ok(CallToolResult::structured(json!({ "hosts": hosts })))
}

/// Resident memory of this process, where the system says.
fn memory_bytes() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
        line.split_whitespace().nth(1)?.parse::<u64>().ok().map(|kib| kib * 1024)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        // SAFETY: the pseudo handle needs no closing, and the structure is plain data of the size passed.
        unsafe {
            let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            (K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) != 0).then_some(counters.WorkingSetSize as u64)
        }
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        None
    }
}

/// How this ADBoard is doing. Nothing here is a secret: no address, key or error text.
async fn health(cx: &Context, caller: &Caller) -> ToolResult {
    cx.admin(caller, "mcp get_host_health")?;
    let devices = cx.state.list_devices().await;
    let sessions = cx.state.inner.sessions.list_sessions().await;
    let mut streams: BTreeMap<String, usize> = BTreeMap::new();
    for session in &sessions {
        let state = serde_json::to_value(&session.stream).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        *streams.entry(state).or_default() += 1;
    }
    let live = |ios: bool| sessions.iter().filter(|s| s.stream == StreamState::Streaming && crate::ios::is_ios_serial(&s.serial) == ios).count();
    let (converting, converted) = crate::hevc::transcode::conversions();
    let ocr = crate::ocr::status(&cx.state).await;
    let link = (cx.state.role() == adboard_protocol::Role::Agent).then(crate::mesh_client::link_status);
    Ok(CallToolResult::structured(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "role": cx.state.role(),
        "uptimeSecs": crate::api::uptime_secs(),
        "memoryBytes": memory_bytes(),
        "adb": cx.state.adb_availability(),
        "scrcpy": cx.state.scrcpy_availability(),
        "phones": { "total": devices.len(), "online": devices.iter().filter(|d| d.status == DeviceStatus::Online).count() },
        "streams": { "byState": streams, "scrcpyStreaming": live(false), "iosStreaming": live(true) },
        "h265Conversions": { "running": converting, "startedSinceStart": converted },
        "webSockets": { "pages": crate::api::browser_count() },
        "controllerLink": link.map(|l| json!({ "state": l.state, "failures": l.failures, "connections": l.connections, "lastConnectedMs": l.last_connected_ms })),
        "textReading": { "available": ocr.available, "engine": ocr.engine, "confidence": ocr.confidence },
        "queue": crate::macro_automation::queue_progress(),
        "alerts": crate::notify::delivery(),
    })))
}

async fn auto_rules(cx: &Context, caller: &Caller) -> ToolResult {
    cx.admin(caller, "mcp get_auto_rules")?;
    let mut value = crate::auto_rules::public();
    let total = |key: &str| value["status"].as_object().map_or(0, |all| all.values().filter_map(|s| s[key].as_u64()).sum::<u64>());
    let (ran, held_back) = (total("runsHour"), total("capped"));
    value["ranLastHour"] = json!(ran);
    value["stoppedByLimit"] = json!(held_back);
    Ok(CallToolResult::structured(value))
}

#[tool_router(router = fleet_tools, vis = "pub(super)")]
impl Server {
    #[tool(description = "One phone's information: identity, screen, battery and power, temperature, memory, storage, uptime, network, connection and Shizuku, when it was last read, and whether that is stale or the phone offline.")]
    async fn get_device_info(&self, Parameters(args): Parameters<DeviceInfoArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { device_info_value(&self.cx, &caller(&context)?, &args.device_id, args.refresh).await.map(CallToolResult::structured) }.await)
    }

    #[tool(description = "This computer and the agents connected to it: status, versions, phones, capabilities, last heard from and reconnects. Needs a Global Admin.")]
    async fn list_hosts(&self, Parameters(_): Parameters<NoArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { hosts(&self.cx, &caller(&context)?).await }.await)
    }

    #[tool(description = "How this ADBoard is doing: uptime, memory, streams, H.265 conversions, pages connected, text reading, the queue and alert delivery. Needs a Global Admin.")]
    async fn get_host_health(&self, Parameters(_): Parameters<NoArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { health(&self.cx, &caller(&context)?).await }.await)
    }

    #[tool(description = "The automatic actions: the rules, their pauses and hourly limits, and how often each ran or was stopped by its limit. Needs a Global Admin.")]
    async fn get_auto_rules(&self, Parameters(_): Parameters<NoArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { auto_rules(&self.cx, &caller(&context)?).await }.await)
    }
}
