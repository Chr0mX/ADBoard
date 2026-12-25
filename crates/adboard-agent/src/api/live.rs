//! Live connections (events, video, audio, logcat) for people who are not Global Admins.
//!
//! A socket keeps a [`Live`] handle: who it was opened for, the token it came with, and a receiver that fires whenever
//! anybody's access may have changed (a user disabled or deleted, a role, grant or group edited, sessions ended). The
//! stream sockets race their work against [`Live::until_revoked`], so the moment the user's level on the phone drops below
//! what the stream needs the socket is dropped and the browser's reconnect is refused at the door. The events socket
//! rebuilds its filtered snapshot instead. Nothing is checked per frame or per chunk: the cost of a stream is the cost it
//! always had.

use super::guard::{device_json, visible_ids, visible_devices};
use super::*;
use crate::access::{Level, Snapshot};
use crate::principal::Principal;
use std::future::Future;

#[derive(Clone)]
pub(super) struct Live {
    auth: Arc<WebAuth>,
    principal: Principal,
    token: Option<String>,
    rx: tokio::sync::watch::Receiver<u64>,
}

impl Live {
    pub fn new(ctx: &Ctx, token: Option<String>) -> Self {
        Self { auth: Arc::clone(&ctx.auth), principal: ctx.principal.clone(), token, rx: ctx.auth.watch_access() }
    }

    /// Who this connection is for right now. `None`: the account is gone, disabled or signed out.
    pub fn current(&self) -> Option<Principal> {
        match &self.principal {
            Principal::User(user) => {
                let token = self.token.as_deref()?;
                self.auth.token_principal(token).filter(|p| p.user_id() == Some(user.id.as_str()))
            }
            other => Some(other.clone()),
        }
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.auth.access.snapshot()
    }

    /// Wait for the next access change. `false` once the server is shutting down.
    pub async fn changed(&mut self) -> bool {
        self.rx.changed().await.is_ok()
    }

    /// Are all these phones visible and at least at `need`?
    pub async fn allowed(&self, state: &AppState, keys: &[String], need: Level) -> bool {
        let Some(principal) = self.current() else { return false };
        if principal.is_global_admin() {
            return true;
        }
        let snap = self.snapshot();
        for key in keys {
            let Some(id) = state.phone_id(key).await else { return false };
            if snap.level(&principal, &id) < need.max(Level::View) {
                return false;
            }
        }
        !keys.is_empty()
    }

    /// Returns when this connection may no longer have `need` on the phone.
    pub async fn until_revoked(mut self, state: AppState, key: String, need: Level) {
        loop {
            if !self.changed().await {
                std::future::pending::<()>().await;
            }
            if !self.allowed(&state, std::slice::from_ref(&key), need).await {
                return;
            }
        }
    }
}

/// Run a stream socket's work until it ends or the user's access to the phone drops below `need`.
pub(super) async fn watched<F: Future<Output = ()>>(live: Live, state: AppState, key: String, need: Level, work: F) {
    // Global admins, the local admin and the server are never revoked by an edit to somebody's grants; their streams
    // run exactly as they did.
    if live.principal.is_global_admin() && !matches!(live.principal, Principal::User(_)) {
        return work.await;
    }
    tokio::select! {
        _ = work => {}
        _ = live.until_revoked(state, key.clone(), need) => {
            tracing::info!(phone = %key, "closing a live stream: this user's access changed");
        }
    }
}

fn frame(value: serde_json::Value) -> String {
    value.to_string()
}

/// The frames a connection receives when it opens, and again after any access change: the phones it may see, the hosts
/// they are on, and their stream sessions.
pub(super) async fn snapshot_frames(state: &AppState, live: &Live) -> Vec<String> {
    let Some(principal) = live.current() else { return Vec::new() };
    let snap = live.snapshot();
    let devices = state.list_devices().await;
    let mut frames = vec![frame(serde_json::json!({ "type": "devices", "devices": visible_devices(&snap, &principal, &devices) }))];
    let hosts = super::guard::visible_hosts(state, &snap, &principal, &devices).await;
    frames.push(frame(serde_json::json!({ "type": "hosts", "hosts": hosts })));
    for session in super::guard::visible_sessions(state, &snap, &principal, &devices).await {
        frames.push(frame(serde_json::json!({ "type": "session_updated", "session": session })));
    }
    frames
}

/// One live event as this connection may see it (`None`: not for this user).
pub(super) async fn event_frame(state: &AppState, live: &Live, event: &ServerEvent) -> Option<String> {
    let principal = live.current()?;
    let snap = live.snapshot();
    let admin = principal.is_global_admin();
    match event {
        ServerEvent::Devices { devices } => Some(frame(serde_json::json!({ "type": "devices", "devices": visible_devices(&snap, &principal, devices) }))),
        ServerEvent::DeviceUpdated { device } => device_json(&snap, &principal, device).map(|d| frame(serde_json::json!({ "type": "device_updated", "device": d }))),
        ServerEvent::SessionUpdated { session } => {
            if admin {
                return serde_json::to_string(event).ok();
            }
            let id = state.phone_id(&session.serial).await?;
            (snap.level(&principal, &id) >= Level::View).then(|| serde_json::to_string(event).ok()).flatten()
        }
        ServerEvent::Clipboard { serial, .. } => {
            if admin {
                return serde_json::to_string(event).ok();
            }
            let id = state.phone_id(serial).await?;
            (snap.level(&principal, &id) >= Level::Control).then(|| serde_json::to_string(event).ok()).flatten()
        }
        ServerEvent::Hosts { .. } => {
            if admin {
                return serde_json::to_string(event).ok();
            }
            let devices = state.list_devices().await;
            let hosts = super::guard::visible_hosts(state, &snap, &principal, &devices).await;
            Some(frame(serde_json::json!({ "type": "hosts", "hosts": hosts })))
        }
        // Flow telemetry carries screen text: only for phones this user may see.
        ServerEvent::MacroFlow { event: flow } => {
            if admin {
                return serde_json::to_string(event).ok();
            }
            let id = state.phone_id(&flow.device_id).await?;
            (snap.level(&principal, &id) >= Level::View).then(|| serde_json::to_string(event).ok()).flatten()
        }
        // Echoes of what somebody tapped, and server notices, are for admins.
        ServerEvent::TapResult { .. } | ServerEvent::NavResult { .. } | ServerEvent::Notice { .. } => admin.then(|| serde_json::to_string(event).ok()).flatten(),
    }
}

#[allow(dead_code)]
fn _uses(_: &std::collections::HashSet<String>) {
    let _ = visible_ids;
}
