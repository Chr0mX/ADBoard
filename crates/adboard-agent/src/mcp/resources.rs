//! Read-only context a client can attach without calling a tool. Each is what the matching tool would answer, for
//! the same caller.

use super::errors::ToolError;
use super::read::{devices_value, health_value, macros_value, runs_value};
use super::{Caller, Context};
use rmcp::model::{ReadResourceResult, Resource, ResourceContents};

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
        _ => return Err(ToolError::not_found("No such resource.")),
    };
    Ok(ReadResourceResult::new(vec![ResourceContents::text(
        value.to_string(),
        uri,
    )
    .with_mime_type("application/json")]))
}
