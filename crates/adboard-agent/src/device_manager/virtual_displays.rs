//! Virtual displays: independent Android screens on a phone, listed as devices.
//!
//! The computer a phone is plugged into makes its displays and enforces every rule (Android version, scrcpy version, size,
//! the per-phone limit in its own `config/virtual-display.json`). For a phone on another agent the controller asks that
//! agent over the same HTTP routes, with the mesh token, so nothing on the wire is new.

use super::*;
use crate::api::percent_encode;
use crate::virtual_display::VirtualDisplaySpec;

/// What an agent answers when it has added a display.
#[derive(serde::Deserialize)]
struct Added {
    device: Device,
    session: SessionStatus,
}

/// The displays on another agent's phones, for the overview.
pub struct RemoteDisplays {
    pub host_id: String,
    pub host_name: String,
    /// That computer's own per-phone limit.
    pub limit: Option<u32>,
    /// As that agent reports them.
    pub displays: Vec<serde_json::Value>,
    pub error: Option<String>,
}

/// An agent's answer: its body, or why it said no. An agent from before virtual displays has no such route, and answers
/// 404 or 405 with nothing in it.
fn agent_said(host_id: &str, status: u16, body: String) -> Result<String, String> {
    if (200..300).contains(&status) {
        return Ok(body);
    }
    if matches!(status, 404 | 405) && body.trim().is_empty() {
        return Err(format!("the ADBoard agent on {host_id} is too old for virtual displays: agent upgrade required"));
    }
    let told = serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
        .unwrap_or_else(|| body.trim().to_string());
    Err(if told.is_empty() { format!("the agent on {host_id} answered {status}") } else { told })
}

impl AppState {
    /// Send a virtual display request to the agent that owns the phone.
    async fn ask_owner(&self, host_id: &str, method: &str, path: &str, body: Option<serde_json::Value>, wait: Duration) -> Result<String, String> {
        let base = self
            .remote_http_base(host_id)
            .await
            .ok_or_else(|| format!("agent {host_id} did not advertise http_base"))?;
        let url = format!("{}{path}", base.trim_end_matches('/'));
        let bytes = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
        let mut headers = vec![("x-adboard-token", self.api_token())];
        if !bytes.is_empty() {
            headers.push(("Content-Type", "application/json"));
        }
        let quick = Duration::from_secs(5).min(wait);
        let (status, text) = http_limited(method, &url, &headers, &bytes, quick, quick, wait).await?;
        agent_said(host_id, status, text)
    }

    /// A virtual display looks like its phone (same host and model) with its own
    /// key as the serial, so the hub, the grid and the video socket treat it as
    /// one more screen.
    pub(super) async fn virtual_devices_of(&self, phones: &[Device]) -> Vec<Device> {
        let mut out = Vec::new();
        for phone in phones {
            for (index, spec, _id) in self.inner.sessions.virtual_displays_of(&phone.serial).await {
                let mut device = phone.clone();
                device.id = format!("{}#vd{index}", phone.id);
                device.serial = crate::virtual_display::display_key(&phone.serial, index);
                device.name = format!("{} (virtual {index})", phone.name);
                device.resolution = adboard_protocol::DeviceResolution {
                    width: spec.width,
                    height: spec.height,
                };
                device.fps = None;
                device.bitrate_mbps = None;
                device.latency_ms = None;
                out.push(device);
            }
        }
        out
    }

    async fn local_phone(&self, id_or_serial: &str) -> Result<Device, String> {
        self.inner
            .devices
            .read()
            .await
            .iter()
            .find(|d| d.serial == id_or_serial || d.id == id_or_serial)
            .cloned()
            .ok_or_else(|| {
                format!(
                    "{id_or_serial} is not a phone on this computer: use ADBoard on the computer it is plugged into"
                )
            })
    }

    /// The agent that has the phone (or display) `id_or_serial`, with the serial it knows it by. `None`: it is here.
    async fn owner_of(&self, id_or_serial: &str) -> Option<(String, String)> {
        let host_id = self.remote_owner(id_or_serial).await?;
        let serial = self.resolve_serial(id_or_serial).await.ok()?;
        Some((host_id, serial))
    }

    async fn virtual_key(&self, id_or_key: &str) -> Result<String, String> {
        self.list_local_devices()
            .await
            .into_iter()
            .find(|d| {
                (d.serial == id_or_key || d.id == id_or_key)
                    && crate::virtual_display::parse_display_key(&d.serial).is_some()
            })
            .map(|d| d.serial)
            .ok_or_else(|| format!("{id_or_key} is not a virtual display on this computer"))
    }

    /// Create a virtual display on a phone and start streaming it. The phone's own computer does it, and with
    /// `recreate` opens it again after a reconnect or a restart.
    pub async fn create_virtual_display(
        &self,
        id_or_serial: &str,
        spec: VirtualDisplaySpec,
        recreate: bool,
    ) -> Result<(Device, SessionStatus), String> {
        if let Some((host_id, serial)) = self.owner_of(id_or_serial).await {
            // What is certain to be refused does not leave this computer.
            if virtual_display::parse_display_key(&serial).is_some() {
                return Err("a virtual display cannot have its own virtual display".into());
            }
            spec.validate().map_err(|e| e.to_string())?;
            let body = serde_json::json!({
                "width": spec.width,
                "height": spec.height,
                "dpi": spec.dpi,
                "startApp": spec.start_app,
                "keepContent": spec.keep_content,
                "recreate": recreate,
            });
            let path = format!("/api/devices/{}/virtual-display", percent_encode(&serial));
            let text = self.ask_owner(&host_id, "POST", &path, Some(body), Duration::from_secs(60)).await?;
            let Added { device, session } =
                serde_json::from_str(&text).map_err(|e| format!("the agent on {host_id} answered something unexpected: {e}"))?;
            self.inner.mesh.note_display(&host_id, Ok(device.clone())).await;
            self.inner.mesh.set_session(&host_id, session.clone()).await;
            self.publish(ServerEvent::SessionUpdated { session: session.clone() });
            self.publish_fleet().await;
            return Ok((device, session));
        }
        let phone = self.local_phone(id_or_serial).await?;
        android_only(&phone, "a virtual display")?;
        if phone.status != DeviceStatus::Online {
            return Err(format!("{} is not online", phone.name));
        }
        let (key, session) = self
            .inner
            .sessions
            .create_virtual_display(&phone.serial, spec.clone())
            .await?;
        if let Some((serial, index)) = virtual_display::parse_display_key(&key) {
            // Without `recreate` too: an older entry for this number is not about this display.
            if let Err(error) = crate::virtual_display_store::keep(serial, index, recreate.then_some(&spec)) {
                tracing::warn!(%key, %error, "cannot note that a virtual display should come back");
            }
        }
        self.publish(ServerEvent::SessionUpdated {
            session: session.clone(),
        });
        self.publish_fleet().await;
        let device = self
            .list_local_devices()
            .await
            .into_iter()
            .find(|d| d.serial == key)
            .ok_or("the virtual display is gone")?;
        Ok((device, session))
    }

    pub async fn close_virtual_display(&self, id_or_key: &str) -> Result<(), String> {
        if let Some((host_id, key)) = self.owner_of(id_or_key).await {
            // Never let a phone's own id through as if it were a display's.
            if virtual_display::parse_display_key(&key).is_none() {
                return Err(format!("{id_or_key} is not a virtual display"));
            }
            let path = format!("/api/virtual-display/{}", percent_encode(&key));
            self.ask_owner(&host_id, "DELETE", &path, None, Duration::from_secs(30)).await?;
            self.inner.mesh.note_display(&host_id, Err(&key)).await;
            self.publish_fleet().await;
            return Ok(());
        }
        let key = self.virtual_key(id_or_key).await?;
        // First, or it would come back.
        if let Some((serial, index)) = virtual_display::parse_display_key(&key) {
            crate::virtual_display_store::keep(serial, index, None)?;
        }
        self.inner.sessions.close_virtual_display(&key).await;
        self.publish_fleet().await;
        Ok(())
    }

    /// Open this display again after a reconnect, or no longer.
    pub async fn keep_virtual_display(&self, id_or_key: &str, recreate: bool) -> Result<(), String> {
        if let Some((host_id, key)) = self.owner_of(id_or_key).await {
            if virtual_display::parse_display_key(&key).is_none() {
                return Err(format!("{id_or_key} is not a virtual display"));
            }
            let path = format!("/api/virtual-display/{}", percent_encode(&key));
            let body = serde_json::json!({ "recreate": recreate });
            return self.ask_owner(&host_id, "PATCH", &path, Some(body), Duration::from_secs(10)).await.map(drop);
        }
        let key = self.virtual_key(id_or_key).await?;
        let (serial, index) = virtual_display::parse_display_key(&key).ok_or("not a virtual display")?;
        let spec = self.inner.sessions.virtual_displays_of(serial).await.into_iter().find(|(i, _, _)| *i == index).map(|(_, spec, _)| spec);
        crate::virtual_display_store::keep(serial, index, spec.as_ref().filter(|_| recreate))
    }

    pub async fn launch_on_virtual_display(
        &self,
        id_or_key: &str,
        component: &str,
    ) -> Result<(), String> {
        if let Some((host_id, key)) = self.owner_of(id_or_key).await {
            if virtual_display::parse_display_key(&key).is_none() {
                return Err(format!("{id_or_key} is not a virtual display"));
            }
            if !virtual_display::valid_component(component) {
                return Err(virtual_display::SpecError::StartApp(component.to_string()).to_string());
            }
            let path = format!("/api/virtual-display/{}/launch", percent_encode(&key));
            let body = serde_json::json!({ "component": component });
            return self.ask_owner(&host_id, "POST", &path, Some(body), Duration::from_secs(60)).await.map(drop);
        }
        let key = self.virtual_key(id_or_key).await?;
        self.inner
            .sessions
            .launch_on_virtual_display(&key, component)
            .await
    }

    /// Every virtual display on this computer: its phone, index, settings, display id.
    pub async fn all_virtual_displays(
        &self,
    ) -> Vec<(Device, u32, VirtualDisplaySpec, Option<u32>)> {
        let phones = self.inner.devices.read().await.clone();
        let mut out = Vec::new();
        for phone in phones {
            for (index, spec, id) in self.inner.sessions.virtual_displays_of(&phone.serial).await {
                out.push((phone.clone(), index, spec, id));
            }
        }
        out
    }

    /// The displays on the phones of every agent that answers. A slow or older agent never holds up the page: it is listed
    /// with the reason instead.
    pub async fn remote_virtual_displays(&self) -> Vec<RemoteDisplays> {
        if self.role() != Role::Controller {
            return Vec::new();
        }
        let hosts: Vec<HostInfo> = self
            .list_hosts()
            .await
            .into_iter()
            .filter(|h| !h.local && h.status == adboard_protocol::HostStatus::Online)
            .collect();
        fanout::fan_out(hosts, fanout::DEFAULT_LIMIT, |host| async move {
            let asked = self.ask_owner(&host.host_id, "GET", "/api/virtual-display", None, Duration::from_secs(4)).await;
            let answer = asked.and_then(|text| {
                serde_json::from_str::<serde_json::Value>(&text).map_err(|_| format!("the agent on {} answered something unexpected", host.host_id))
            });
            let (limit, displays, error) = match answer {
                Ok(v) => (
                    v.get("limit").and_then(serde_json::Value::as_u64).and_then(|n| u32::try_from(n).ok()),
                    v.get("displays").and_then(|d| d.as_array()).cloned().unwrap_or_default(),
                    None,
                ),
                Err(error) => (None, Vec::new(), Some(error)),
            };
            RemoteDisplays { host_id: host.host_id, host_name: host.name, limit, displays, error }
        })
        .await
    }

    /// `(index, settings, display id)` of a local phone's virtual displays.
    pub async fn virtual_displays(
        &self,
        id_or_serial: &str,
    ) -> Result<Vec<(u32, VirtualDisplaySpec, Option<u32>)>, String> {
        let phone = self.local_phone(id_or_serial).await?;
        Ok(self.inner.sessions.virtual_displays_of(&phone.serial).await)
    }

    /// The same for a phone on another agent, as that agent answers it (`None`: the phone is on this computer).
    pub async fn remote_phone_displays(&self, id_or_serial: &str) -> Option<Result<serde_json::Value, String>> {
        let (host_id, serial) = self.owner_of(id_or_serial).await?;
        let path = format!("/api/devices/{}/virtual-display", percent_encode(&serial));
        let asked = self.ask_owner(&host_id, "GET", &path, None, Duration::from_secs(10)).await;
        Some(asked.and_then(|text| serde_json::from_str(&text).map_err(|e| format!("the agent on {host_id} answered something unexpected: {e}"))))
    }
}
