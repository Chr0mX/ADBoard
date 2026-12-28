//! `subscriptions/listen` (protocol 2026-07-28): while the request stays open, a client is told that a resource it
//! asked about changed, and reads it again. Changes come from the event history: a phone connecting or leaving, a
//! macro run ending, an app crashing.
//!
//! Only phones the account may see are spoken of, and that is looked at again for every round, as is whether the token
//! and account still stand. Nothing is queued for a slow client: the history is read by position, and a client that
//! does not take a notice in time is dropped.

use super::resources::{named, Named};
use super::{Caller, Context};
use crate::api::visible_ids;
use crate::events::Event;
use crate::principal::Principal;
use rmcp::model::{ErrorData, SubscriptionFilter};
use rmcp::service::SubscriptionContext;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Streams open at once: in all, and for one account.
const MAX_STREAMS: usize = 16;
const MAX_PER_ACCOUNT: usize = 4;
/// Resources one stream may name.
const MAX_URIS: usize = 64;
const LOOK_EVERY: Duration = Duration::from_millis(500);
const SEND_WITHIN: Duration = Duration::from_secs(5);
/// Events looked at in one round; after more than that everything asked about is called changed.
const BATCH: usize = 200;

/// Open streams per account.
#[derive(Default)]
pub struct Streams(Mutex<HashMap<String, usize>>);

pub struct Stream {
    streams: Arc<Streams>,
    account: String,
}

impl Streams {
    pub fn open(self: &Arc<Self>, account: &str) -> Result<Stream, ErrorData> {
        let mut open = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if open.values().sum::<usize>() >= MAX_STREAMS || open.get(account).copied().unwrap_or(0) >= MAX_PER_ACCOUNT {
            return Err(ErrorData::invalid_request("Too many subscriptions are open. End one first.", None));
        }
        *open.entry(account.to_string()).or_default() += 1;
        Ok(Stream { streams: Arc::clone(self), account: account.to_string() })
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let mut open = self.streams.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = open.get_mut(&self.account) {
            *count -= 1;
            if *count == 0 {
                open.remove(&self.account);
            }
        }
    }
}

fn subscribable(uri: &str) -> bool {
    matches!(uri, "adboard://devices" | "adboard://runs") || matches!(named(uri), Some(Named::Info(_) | Named::Events(_)))
}

/// The part of a request this server serves. It says nothing about which phones exist: a well-formed name is accepted,
/// and only ever heard of when its phone may be seen.
pub fn accepted(requested: &SubscriptionFilter) -> SubscriptionFilter {
    let mut filter = SubscriptionFilter::new();
    let uris: Vec<String> = requested.resource_subscriptions.iter().flatten().filter(|u| subscribable(u)).take(MAX_URIS).cloned().collect();
    filter.resource_subscriptions = Some(uris).filter(|u| !u.is_empty());
    filter
}

/// The account as it is now, or `None` when the token or the account no longer stands.
fn still(cx: &Context, caller: &Caller) -> Option<Principal> {
    // A replaced token or changed settings end the stream: the client asks again.
    if !cx.auth.mcp.current().is_some_and(|now| Arc::ptr_eq(&now, &caller.settings)) {
        return None;
    }
    match &caller.principal {
        Principal::User(user) => cx.auth.user_ref(&user.id).map(Principal::User),
        Principal::LocalAdmin => (!cx.auth.password_required()).then_some(Principal::LocalAdmin),
        Principal::Server => None,
    }
}

/// The URIs an event touches, as `asked` names them.
fn touched(event: &Event, asked: &[String], into: &mut BTreeSet<String>) {
    let Some(device) = event.device_id.as_deref() else { return };
    let (list, runs, info) = match event.kind.as_str() {
        "device.connected" | "device.reconnected" | "device.disconnected" | "device.offline_long" => (true, false, true),
        "macro.completed" | "macro.failed" => (false, true, false),
        "app.crashed" | "macro.screenshot" => (false, false, false),
        _ => return,
    };
    for uri in asked {
        let hit = match uri.as_str() {
            "adboard://devices" => list,
            "adboard://runs" => runs,
            other => match named(other) {
                Some(Named::Info(id)) => info && id == device,
                Some(Named::Events(id)) => id == device,
                _ => false,
            },
        };
        if hit {
            into.insert(uri.clone());
        }
    }
}

pub async fn listen(cx: &Context, caller: &Caller, context: SubscriptionContext) -> Result<(), ErrorData> {
    let _stream = cx.streams.open(&caller.principal.name())?;
    let asked: Vec<String> = context.accepted().resource_subscriptions.clone().unwrap_or_default();
    let mut after = cx.event_log().latest_id();
    loop {
        tokio::select! {
            _ = context.cancelled() => return Ok(()),
            _ = super::stopping().cancelled() => return Ok(()),
            _ = tokio::time::sleep(LOOK_EVERY) => {}
        }
        let Some(principal) = still(cx, caller) else { return Ok(()) };
        let (events, newest) = cx.event_log().after(after, BATCH, |e| e.device_id.is_some());
        after = newest;
        if events.is_empty() {
            continue;
        }
        let visible = if principal.is_global_admin() {
            None
        } else {
            let devices = cx.state.list_devices().await;
            Some(visible_ids(&cx.auth.access.snapshot(), &principal, &devices))
        };
        let may = |e: &Event| visible.as_ref().is_none_or(|all| e.device_id.as_ref().is_some_and(|id| all.contains(id)));
        let mut changed = BTreeSet::new();
        for event in events.iter().filter(|e| may(e)) {
            touched(event, &asked, &mut changed);
        }
        // Too many at once to have seen them all: say that everything asked about changed. The client reads it again,
        // and what it may not read it is refused.
        if events.len() == BATCH {
            changed.extend(asked.iter().filter(|u| matches!(u.as_str(), "adboard://devices" | "adboard://runs")).cloned());
        }
        for uri in changed {
            let sent = tokio::time::timeout(SEND_WITHIN, context.sink().notify_resource_updated(uri)).await;
            if !matches!(sent, Ok(Ok(()))) {
                return Ok(());
            }
        }
    }
}
