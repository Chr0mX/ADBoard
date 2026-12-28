//! Read-only context a client can attach without calling a tool. Each is what the matching tool would answer, for
//! the same caller.

use super::errors::ToolError;
use super::read::{devices_value, find_tab, health_value, macros_value, runs_value};
use super::{authoring, diagnostics, fleet, Caller, Context};
use crate::access::Level;
use crate::events::Query;
use rmcp::model::{ReadResourceResult, Resource, ResourceContents, ResourceTemplate};
use serde_json::{json, Value};

/// Events one phone's event resource holds.
const RESOURCE_EVENTS: usize = 30;

const RESOURCES: [(&str, &str, &str); 4] = [
    ("adboard://devices", "devices", "The phones you may see"),
    ("adboard://macros", "macros", "The saved macros"),
    ("adboard://runs", "runs", "Running and last macro runs"),
    (
        "adboard://health",
        "health",
        "This ADBoard: version, phones online, whether control is on",
    ),
];

pub fn list() -> Vec<Resource> {
    RESOURCES
        .iter()
        .map(|&(uri, name, description)| {
            Resource::new(uri, name)
                .with_description(description)
                .with_mime_type("application/json")
        })
        .collect()
}

const TEMPLATES: [(&str, &str, &str); 3] = [
    ("adboard://devices/{id}/info", "device-info", "One phone's information, as get_device_info gives it"),
    ("adboard://devices/{id}/events", "device-events", "What happened lately on one phone"),
    ("adboard://macros/{id}", "macro", "One saved macro, as get_macro gives it"),
];

pub fn templates() -> Vec<ResourceTemplate> {
    TEMPLATES
        .iter()
        .map(|&(uri, name, description)| ResourceTemplate::new(uri, name).with_description(description).with_mime_type("application/json"))
        .collect()
}

/// `%23` and the like in one part of a URI (a virtual display's id has a `#`).
fn unescape(part: &str) -> Option<String> {
    let bytes = part.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok())?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok().filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
}

/// What a templated URI names.
#[derive(Debug, PartialEq)]
pub enum Named {
    Info(String),
    Events(String),
    Macro(String),
}

pub fn named(uri: &str) -> Option<Named> {
    let part = |rest: &str| (!rest.contains(['/', '?', '#'])).then(|| unescape(rest)).flatten();
    if let Some(rest) = uri.strip_prefix("adboard://devices/") {
        if let Some(id) = rest.strip_suffix("/info") {
            return part(id).map(Named::Info);
        }
        return part(rest.strip_suffix("/events")?).map(Named::Events);
    }
    part(uri.strip_prefix("adboard://macros/")?).map(Named::Macro)
}

async fn templated(cx: &Context, caller: &Caller, named: Named) -> Result<Value, ToolError> {
    match named {
        Named::Info(id) => fleet::device_info_value(cx, caller, &id, false).await,
        Named::Events(id) => {
            let device = cx.phone(caller, &id, Level::View, "mcp resource").await?.id;
            let query = Query { device: Some(device), limit: Some(RESOURCE_EVENTS), ..Query::default() };
            let (found, total) = diagnostics::events_for(cx, caller, query).await;
            let snapshot = cx.auth.access.snapshot();
            let events: Vec<Value> = found.iter().map(|e| diagnostics::shown(&snapshot, caller, e)).collect();
            Ok(json!({ "events": events, "total": total }))
        }
        // Who may read a macro is who `get_macro` lets: any account, with the phones it cannot see taken out.
        Named::Macro(id) => {
            let (tab, _) = find_tab(cx, caller, &id).await?;
            Ok(json!({ "macro": authoring::without_pictures(tab) }))
        }
    }
}

pub async fn read(
    cx: &Context,
    caller: &Caller,
    uri: &str,
) -> Result<ReadResourceResult, ToolError> {
    let value = match uri {
        "adboard://devices" => devices_value(cx, caller).await,
        "adboard://macros" => macros_value(cx, caller).await,
        "adboard://runs" => runs_value(cx, caller, None).await,
        "adboard://health" => health_value(cx, caller).await,
        other => match named(other) {
            Some(named) => templated(cx, caller, named).await?,
            None => return Err(ToolError::not_found("No such resource.")),
        },
    };
    Ok(ReadResourceResult::new(vec![ResourceContents::text(
        value.to_string(),
        uri,
    )
    .with_mime_type("application/json")]))
}
