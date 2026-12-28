//! The wallpaper of an Android phone, set without opening any app on it: a small helper (`assets/wallpaper/Wp.java`)
//! is copied there and run as the shell user, which may set wallpapers. The picture and the helper are removed again.

use super::errors::{Code, ToolError, ToolResult};
use super::files::{blocking, plain_file};
use super::read::{caller, reply};
use super::{Caller, Context, Server};
use crate::access::Level;
use crate::device_ops::Conflict;
use adboard_protocol::{Device, DeviceCommandRequest};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{tool, tool_router};
use serde::Deserialize;
use serde_json::{json, Value};

/// Built from `Wp.java` by `scripts/build-wallpaper-helper.sh`.
const HELPER: &[u8] = include_bytes!("../../assets/wallpaper/wp.jar");
/// The shell user's own folder: no other app reads or changes what is put there.
const PHONE_TEMP: &str = "/data/local/tmp/";
const MAX_PICTURE_BYTES: u64 = 30 * 1024 * 1024;

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WallpaperArgs {
    pub device_id: String,
    /// A PNG, JPEG or WebP picture inside the Files folder, such as Downloads/wallpaper.png.
    pub file: String,
    /// home, lock or both; both when left out.
    pub screen: Option<String>,
}

fn is_picture(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(&[0xff, 0xd8, 0xff]) || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
}

/// The id the helper says the new wallpaper has, when it set one.
fn wallpaper_id(said: &str) -> Option<u64> {
    said.lines().find_map(|line| line.trim().strip_prefix("wallpaper id ")).and_then(|id| id.parse().ok()).filter(|id| *id > 0)
}

async fn set(cx: &Context, caller: &Caller, args: WallpaperArgs) -> ToolResult {
    // It sends a file from the Files folder to a phone, as push_file does.
    cx.admin(caller, "mcp set_wallpaper")?;
    let device = cx.online_phone(caller, &args.device_id, Level::Admin, "mcp set_wallpaper").await?;
    super::apps::android_only(&device)?;
    if crate::virtual_display::parse_display_key(&device.serial).is_some() {
        return Err(ToolError::new(Code::Unavailable, "A virtual display has no wallpaper of its own."));
    }
    if !cx.state.local_serial_set().await.contains(&device.serial) {
        return Err(ToolError::new(Code::Unavailable, "A phone on another computer gets its wallpaper there: files cannot be sent to it from here."));
    }
    let (screen, which) = match args.screen.as_deref() {
        None | Some("both") => ("both", 3),
        Some("home") => ("home", 1),
        Some("lock") => ("lock", 2),
        Some(_) => return Err(ToolError::invalid("screen is home, lock or both")),
    };
    let (root, file, max) = (cx.files_root(), args.file, caller.settings.limits.max_file_bytes.min(MAX_PICTURE_BYTES));
    let picture = blocking(move || {
        let path = plain_file(&root, &file)?;
        if std::fs::metadata(&path).map_err(|_| ToolError::internal())?.len() > max {
            return Err(ToolError::invalid(format!("the picture is larger than the {max} byte limit")));
        }
        let bytes = std::fs::read(&path).map_err(|_| ToolError::internal())?;
        is_picture(&bytes).then_some(bytes).ok_or_else(|| ToolError::invalid("that is not a PNG, JPEG or WebP picture"))
    })
    .await?;
    if super::apps::phone_busy(cx, &device).await {
        return Err(super::control::busy(&device));
    }
    cx.throttle(caller, &format!("mcp-wallpaper:{}", device.id), 5)?;
    let done = |id: Option<u64>, simulated: bool| Ok(CallToolResult::structured(json!({ "ok": true, "deviceId": device.id, "screen": screen, "wallpaperId": id, "simulated": simulated })));
    if cx.state.inner.adb_path.is_none() {
        return done(None, true);
    }

    let unique = uuid::Uuid::new_v4().simple().to_string();
    let (helper, image) = (format!("adboard-wp-{unique}.jar"), format!("adboard-wp-{unique}.img"));
    let said = run(cx, &device, (&helper, HELPER), (&image, &picture), which).await;
    // Whatever happened, nothing of this stays on the phone.
    let _ = shell(cx, &device, format!("rm -f {PHONE_TEMP}{helper} {PHONE_TEMP}{image}")).await;
    let (ok, said) = said?;
    match wallpaper_id(&said).filter(|_| ok) {
        Some(id) => done(Some(id), false),
        None => Err(ToolError::new(Code::Unavailable, "The phone did not set the wallpaper.").with("output", Value::String(said.chars().take(2000).collect()))),
    }
}

/// Copy the helper and the picture to the phone and run it; whether the command succeeded, and what it printed.
async fn run(cx: &Context, device: &Device, helper: (&str, &[u8]), image: (&str, &[u8]), which: u8) -> Result<(bool, String), ToolError> {
    for (name, bytes) in [helper, image] {
        let refused = |why: String| ToolError::new(Code::Unavailable, format!("The phone did not take the file: {}", super::errors::short(&why)));
        let pushed = cx.state.push_file(std::slice::from_ref(&device.id), name, PHONE_TEMP, bytes, Conflict::Overwrite).await.map_err(refused)?;
        match pushed.results.into_iter().next() {
            Some(result) if result.ok => {}
            result => return Err(refused(result.and_then(|r| r.error).unwrap_or_else(|| "no answer".into()))),
        }
    }
    shell(cx, device, format!("CLASSPATH={PHONE_TEMP}{} app_process /system/bin Wp {which} {PHONE_TEMP}{}", helper.0, image.0)).await
}

/// One shell line made only of this module's own names and numbers.
async fn shell(cx: &Context, device: &Device, line: String) -> Result<(bool, String), ToolError> {
    let request = DeviceCommandRequest { target_ids: vec![device.id.clone()], op: "shell".into(), arg: Some(line), arg2: None };
    let failed = |why: String| ToolError::new(Code::Unavailable, super::errors::short(&why));
    let response = cx.state.handle_command(request).await.map_err(failed)?;
    let result = response.results.into_iter().find(|r| r.device_id == device.id).ok_or_else(|| failed("The phone did not answer.".into()))?;
    Ok((result.ok, if result.ok { result.output } else { result.error }.unwrap_or_default()))
}

#[tool_router(router = wallpaper_tools, vis = "pub(super)")]
impl Server {
    #[tool(
        description = "Set an Android phone's wallpaper (home, lock or both screens) from a picture in ADBoard's Files folder, without opening any app. A picture of another shape than the screen is cropped to its middle. Needs a Global Admin and control over MCP."
    )]
    async fn set_wallpaper(&self, Parameters(args): Parameters<WallpaperArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { set(&self.cx, &caller(&context)?, args).await }.await)
    }
}
