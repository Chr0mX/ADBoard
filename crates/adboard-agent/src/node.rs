//! This node's mode (Controller or Agent), saved in `config/node.json`, and the agent's link to its controller.
//! Both change while ADBoard runs; `--role` and `ADBOARD_ROLE` pin the mode.

use crate::controllers::Store;
use crate::device_manager::AppState;
use crate::mesh_client::{LinkTiming, Uplink};
use adboard_protocol::Role;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tokio::sync::watch;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Cli,
    Env,
    Saved,
    Default,
}

impl Source {
    pub fn locked(self) -> bool {
        matches!(self, Source::Cli | Source::Env)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    pub mode: Option<Role>,
    /// The address a controller can reach this agent at (video is proxied through it).
    pub http_base: String,
}

pub struct Node {
    agent: AtomicBool,
    source: Mutex<Source>,
    file: Option<PathBuf>,
    saved: Mutex<Saved>,
    pub controllers: Store,
    /// Bumped whenever the mode or the controllers change.
    changed: watch::Sender<u64>,
    /// The token of the controller being followed: it may call this agent (commands are proxied with it).
    uplink: Mutex<Option<(String, String)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Node {
    /// `dir: None` keeps everything in memory (tests).
    pub fn new(role: Role, dir: Option<PathBuf>) -> Self {
        let file = dir.as_ref().map(|d| d.join("node.json"));
        Node {
            agent: AtomicBool::new(role == Role::Agent),
            source: Mutex::new(Source::Default),
            saved: Mutex::new(read_saved(file.as_deref())),
            file,
            controllers: Store::load(dir.map(|d| d.join("controllers.json"))),
            changed: watch::channel(0).0,
            uplink: Mutex::new(None),
        }
    }

    pub fn role(&self) -> Role {
        if self.agent.load(Ordering::SeqCst) {
            Role::Agent
        } else {
            Role::Controller
        }
    }

    pub fn source(&self) -> Source {
        *lock(&self.source)
    }

    pub fn set_source(&self, source: Source) {
        *lock(&self.source) = source;
    }

    pub fn saved(&self) -> Saved {
        lock(&self.saved).clone()
    }

    pub fn save(&self, change: impl FnOnce(&mut Saved)) -> Result<(), String> {
        let mut saved = lock(&self.saved);
        let mut next = saved.clone();
        change(&mut next);
        if let Some(path) = &self.file {
            crate::access_settings::save(path, &next).map_err(|e| format!("cannot save the node settings: {e}"))?;
        }
        *saved = next;
        Ok(())
    }

    pub fn set_role(&self, role: Role) {
        self.agent.store(role == Role::Agent, Ordering::SeqCst);
        self.notify();
    }

    pub fn notify(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    pub fn uplink(&self) -> Option<String> {
        lock(&self.uplink).as_ref().map(|(url, _)| url.clone())
    }

    /// Is `presented` the token of the controller this agent follows?
    pub fn is_uplink_token(&self, presented: &str) -> bool {
        self.role() == Role::Agent && lock(&self.uplink).as_ref().is_some_and(|(_, token)| !token.is_empty() && crate::api::tokens_match(presented, token))
    }
}

fn read_saved(file: Option<&std::path::Path>) -> Saved {
    file.and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// The mode at start: `--role`, else `ADBOARD_ROLE`, else what Settings saved, else controller.
pub fn resolve(cli: Option<Role>, env: Option<Role>, saved: Option<Role>) -> (Role, Source) {
    match (cli, env, saved) {
        (Some(role), _, _) => (role, Source::Cli),
        (None, Some(role), _) => (role, Source::Env),
        (None, None, Some(role)) => (role, Source::Saved),
        (None, None, None) => (Role::Controller, Source::Default),
    }
}

/// The saved settings, before the app state exists.
pub fn saved_at_startup() -> Saved {
    read_saved(Some(&crate::data_dir::config_dir().join("node.json")))
}

/// Which controller to follow: `ADBOARD_CONTROLLER_URL` with this node's token, else the first enabled saved
/// controller, else (an agent started with `--role`/`ADBOARD_ROLE`) the one on this computer.
pub fn target(state: &AppState) -> Option<Uplink> {
    if let Some(url) = crate::mesh::controller_ws_url() {
        return Some(Uplink { url, token: state.api_token().to_string(), tls_verify: true });
    }
    let node = state.node();
    if let Some(entry) = node.controllers.list().into_iter().find(|e| e.enabled) {
        let token = if entry.token.is_empty() { state.api_token().to_string() } else { entry.token.clone() };
        return Some(Uplink { url: crate::controllers::ws_url(&entry.url), token, tls_verify: entry.tls_verify });
    }
    node.source().locked().then(|| Uplink { url: "ws://127.0.0.1:3848/ws/agent".into(), token: state.api_token().to_string(), tls_verify: true })
}

/// Start, stop and restart the controller link as the mode and the saved controllers change.
pub fn spawn_supervisor(state: AppState) {
    let mut changed = state.node().changed.subscribe();
    tokio::spawn(async move {
        let mut running: Option<(Uplink, tokio::task::JoinHandle<()>)> = None;
        loop {
            let want = (state.role() == Role::Agent).then(|| target(&state)).flatten();
            if running.as_ref().map(|(u, _)| u) != want.as_ref() {
                if let Some((_, task)) = running.take() {
                    task.abort();
                    // Wait until it is gone, so the single-worker claim is free.
                    let _ = task.await;
                    crate::mesh_client::link_stopped();
                }
                *lock(&state.node().uplink) = want.as_ref().map(|u| (u.url.clone(), u.token.clone()));
                if let Some(uplink) = want {
                    let task = tokio::spawn(crate::mesh_client::run_uplink(state.clone(), uplink.clone(), LinkTiming::default()));
                    running = Some((uplink, task));
                }
            }
            if changed.changed().await.is_err() {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_and_environment_win_over_the_saved_mode() {
        use Role::{Agent, Controller};
        assert_eq!(resolve(Some(Controller), Some(Agent), Some(Agent)), (Controller, Source::Cli));
        assert_eq!(resolve(None, Some(Agent), Some(Controller)), (Agent, Source::Env));
        assert_eq!(resolve(None, None, Some(Agent)), (Agent, Source::Saved));
        assert_eq!(resolve(None, None, None), (Controller, Source::Default));
        assert!(!Source::Saved.locked() && Source::Env.locked());
    }
}
