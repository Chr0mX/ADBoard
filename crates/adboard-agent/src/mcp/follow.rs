//! Leader and followers. The sessions are the web page's own: one per account, stopped or resolved by its owner or a
//! Global Admin.
//!
//! Followers only get the steps somebody hands the session. The web page does that for what it sends to the leader;
//! this server does the same for its own input ([`watch`], then [`Mirror::commit`] once the leader took it), with the
//! same pictures of the leader's screen as the page cuts (`src/lib/follow/geometry.ts`).

use super::errors::{short, Code, ToolError, ToolResult};
use super::read::{caller, reply};
use super::{Caller, Context, Server};
use crate::access::Level;
use crate::api::visible_ids;
use crate::flow::ports::DeviceAction;
use crate::flow::schema::Point;
use crate::follow::{Action, Command, Failed, FollowerState, Reference, SessionView, StepRequest};
use crate::imaging::resize;
use crate::macro_runner::{RunDevice, Size};
use crate::ocr::{self, Area, RgbImage};
use adboard_protocol::{Device, GestureStroke, NormalizedPoint};
use axum::http::StatusCode;
use base64::Engine as _;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::JsonSchema;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{tool, tool_router};
use serde::Deserialize;
use serde_json::{json, Value};

/// The sides of the square around a touch, as a part of the screen's short side: a small one, then a wider one.
const TOUCH_SIDES: [f64; 2] = [0.18, 0.36];
/// A follower may show the same thing this far away, on each side.
const SEARCH_MARGIN: f64 = 0.08;
/// The longest side of a picture around a touch, and of the whole screen.
const PART_SIDE: u32 = 200;
const SCREEN_SIDE: u32 = 160;
const MAX_BASE64: usize = 60_000;

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartFollowArgs {
    /// The phone that is driven.
    pub leader_id: String,
    /// The phones that repeat it, 1 to 32.
    pub follower_ids: Vec<String>,
    /// How long a follower looks for the leader's picture before it pauses, 3 to 120 seconds; 15 when left out.
    pub timeout_secs: Option<u32>,
    /// How alike its screen has to be, 0.5 to 0.95; 0.8 when left out.
    pub similarity: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StopFollowArgs {
    /// From get_follow_sessions; your own session when left out.
    pub session_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResolveArgs {
    /// Your own session when left out.
    pub session_id: Option<String>,
    /// The follower.
    pub device_id: String,
    /// retry, send_anyway, skip or remove.
    pub action: String,
    /// The step it is paused at (`pausedAtStep`): nothing is done if it has moved on.
    pub step: Option<u64>,
}

/* ------------------------------ the leader's steps ------------------------------ */

struct Cut {
    crop: Area,
    roi: Area,
    anchor: Option<Point>,
}

/// The screen without its outermost edge, looked for anywhere: for input that has no place (a key, text).
fn screen_cut() -> Cut {
    Cut { crop: Area { x: 0.05, y: 0.05, width: 0.9, height: 0.9 }, roi: Area::FULL, anchor: None }
}

/// The pictures for a touch at `point`, best first: around the finger, wider around it, and the whole screen.
fn touch_cuts(point: NormalizedPoint, width: u32, height: u32) -> Vec<Cut> {
    let short_side = f64::from(width.min(height));
    let mut cuts: Vec<Cut> = TOUCH_SIDES
        .iter()
        .map(|side| {
            let (w, h) = (short_side * side / f64::from(width), short_side * side / f64::from(height));
            // At an edge the square moves inwards, so the finger is not in its middle there.
            let crop = Area { x: (point.x - w / 2.0).clamp(0.0, 1.0 - w), y: (point.y - h / 2.0).clamp(0.0, 1.0 - h), width: w, height: h };
            let wide = Area { x: crop.x - SEARCH_MARGIN, y: crop.y - SEARCH_MARGIN, width: w + 2.0 * SEARCH_MARGIN, height: h + 2.0 * SEARCH_MARGIN };
            let anchor = Point { x: ((point.x - crop.x) / w).clamp(0.0, 1.0), y: ((point.y - crop.y) / h).clamp(0.0, 1.0) };
            Cut { crop, roi: wide.clamped().unwrap_or(Area::FULL), anchor: Some(anchor) }
        })
        .collect();
    cuts.push(screen_cut());
    cuts
}

/// One cut as the follow engine takes it: a small PNG, and the screen's size at the same scale.
fn reference(screen: &RgbImage, cut: &Cut) -> Option<Reference> {
    let (part, _) = ocr::crop(screen, cut.crop).ok()?;
    if part.width < 12 || part.height < 12 {
        return None;
    }
    let side = if cut.anchor.is_some() { PART_SIDE } else { SCREEN_SIDE };
    let mut scale = (f64::from(side) / f64::from(part.width.max(part.height))).min(1.0);
    for _ in 0..4 {
        let to = |n: u32| ((f64::from(n) * scale).round() as u32).max(12);
        let small = resize(&part, to(part.width), to(part.height));
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, small.width, small.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::High);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&small.pixels).ok()?;
        writer.finish().ok()?;
        let image = base64::engine::general_purpose::STANDARD.encode(&png);
        if image.len() <= MAX_BASE64 {
            let applied = f64::from(small.width) / f64::from(part.width);
            let at_scale = |n: u32| ((f64::from(n) * applied).round() as u32).max(1);
            return Some(Reference { image, screen_width: at_scale(screen.width), screen_height: at_scale(screen.height), roi: cut.roi, anchor: cut.anchor });
        }
        scale *= 0.7;
    }
    None
}

fn references(screen: &RgbImage, touch: Option<NormalizedPoint>) -> Vec<Reference> {
    let cuts = match touch {
        Some(point) => touch_cuts(point, screen.width, screen.height),
        None => vec![screen_cut()],
    };
    cuts.iter().filter_map(|cut| reference(screen, cut)).collect()
}

/// One input to a leader, waiting for the phone to take it.
pub(super) struct Mirror {
    cx: Context,
    owner: String,
    session: String,
    action: Action,
    references: Vec<Reference>,
}

impl Mirror {
    /// Hand the step to the followers. `None`: the session ended meanwhile.
    pub(super) fn commit(self) -> Option<u64> {
        let request = StepRequest { action: self.action, references: self.references };
        self.cx.state.inner.follows.step(&self.owner, &self.session, request).ok()
    }
}

/// An input of this server as a follow step. Opening an app is not repeated, as on the page.
pub(super) fn step_of(action: &DeviceAction) -> Option<Action> {
    let touch = |points: Vec<NormalizedPoint>, duration_ms: u64| Action::Gesture {
        strokes: vec![GestureStroke { pointer: 0, start_ms: 0, duration_ms: duration_ms.min(60_000) as u32, points }],
    };
    let at = |p: &Point| NormalizedPoint { x: p.x, y: p.y };
    Some(match action {
        DeviceAction::Press { point, duration_ms } => touch(vec![at(point)], *duration_ms),
        DeviceAction::Swipe { from, to, duration_ms } => touch(vec![at(from), at(to)], *duration_ms),
        DeviceAction::Text(text) => Action::Text { text: text.clone() },
        DeviceAction::Key { code, .. } => Action::Key { keycode: *code, metastate: 0 },
        DeviceAction::OpenApp { .. } => return None,
    })
}

/// Before `action` is sent to `device`: when this account's session follows that phone, the leader's screen as it is
/// now. A leader whose screen cannot be pictured here gives a step without one, which pauses the followers.
pub(super) async fn watch(cx: &Context, caller: &Caller, device: &Device, action: Action) -> Option<Mirror> {
    let owner = caller.ctx(&cx.auth).owner_key();
    let session = cx.state.inner.follows.leading(&owner, &device.id)?;
    let touch = match &action {
        Action::Gesture { strokes } => strokes.first().and_then(|s| s.points.first()).copied(),
        _ => None,
    };
    let phone = RunDevice {
        id: device.id.clone(),
        name: device.name.clone(),
        online: true,
        resolution: Size { width: f64::from(device.resolution.width), height: f64::from(device.resolution.height) },
    };
    let frame = (crate::flow::adapters::phone_ports(cx.state.clone()))(phone).frames.grab().await.ok();
    let pictures = match frame.and_then(|f| f.pixels) {
        Some(screen) => tokio::task::spawn_blocking(move || references(&screen, touch)).await.unwrap_or_default(),
        None => Vec::new(),
    };
    Some(Mirror { cx: cx.clone(), owner, session, action, references: pictures })
}

/* ------------------------------ sessions ------------------------------ */

/// A session as this caller may see it: followers on phones they may not see are left out.
fn shown(view: &SessionView, mine: bool, visible: Option<&std::collections::HashSet<String>>) -> Value {
    let may = |id: &str| visible.is_none_or(|all| all.contains(id));
    let followers: Vec<Value> = view
        .followers
        .iter()
        .filter(|f| may(&f.device_id))
        .map(|f| {
            let mut value = serde_json::to_value(f).unwrap_or(Value::Null);
            if f.state == FollowerState::Behind {
                value["pausedAtStep"] = json!(f.done + 1);
            }
            value
        })
        .collect();
    let mut value = serde_json::to_value(view).unwrap_or(Value::Null);
    value["followers"] = Value::Array(followers);
    value["mine"] = json!(mine);
    value
}

async fn visible_to(cx: &Context, caller: &Caller) -> Option<std::collections::HashSet<String>> {
    if caller.principal.is_global_admin() {
        return None;
    }
    let devices = cx.state.list_devices().await;
    Some(visible_ids(&cx.auth.access.snapshot(), &caller.principal, &devices))
}

/// The session a call means, if this caller owns it or is a Global Admin.
fn session_for(cx: &Context, caller: &Caller, session_id: Option<&str>) -> Result<(String, SessionView), ToolError> {
    let me = caller.ctx(&cx.auth).owner_key();
    cx.state
        .inner
        .follows
        .sessions()
        .into_iter()
        .find(|(owner, view)| match session_id {
            Some(id) => view.id == id && (*owner == me || caller.principal.is_global_admin()),
            None => *owner == me,
        })
        .ok_or_else(|| ToolError::not_found("No such follow session."))
}

fn failed(error: Failed) -> ToolError {
    match error {
        Failed::Unknown => ToolError::not_found("Following has ended."),
        Failed::Invalid(message) => ToolError::new(Code::ValidationFailed, short(&message)),
    }
}

async fn sessions(cx: &Context, caller: &Caller) -> ToolResult {
    let me = caller.ctx(&cx.auth).owner_key();
    // Asking is a sign of life for one's own session, as the page's polling is.
    cx.state.inner.follows.current(&me);
    let visible = visible_to(cx, caller).await;
    let listed: Vec<Value> = cx
        .state
        .inner
        .follows
        .sessions()
        .iter()
        .filter(|(owner, _)| *owner == me || caller.principal.is_global_admin())
        .filter(|(_, view)| visible.as_ref().is_none_or(|all| all.contains(&view.leader_id)))
        .map(|(owner, view)| shown(view, *owner == me, visible.as_ref()))
        .collect();
    Ok(CallToolResult::structured(json!({ "sessions": listed })))
}

async fn start(cx: &Context, caller: &Caller, args: StartFollowArgs) -> ToolResult {
    // Control on every phone named, the leader first.
    let leader = cx.phone(caller, &args.leader_id, Level::Control, "mcp start_follow").await?.id;
    let mut all = vec![leader.clone()];
    for follower in args.follower_ids.iter().take(crate::follow::MAX_FOLLOWERS + 1) {
        all.push(cx.phone(caller, follower, Level::Control, "mcp start_follow").await?.id);
    }
    cx.throttle(caller, "mcp-follow", 10)?;
    let view = crate::api::begin_follow(&cx.state, &caller.ctx(&cx.auth), &leader, &all, args.timeout_secs, args.similarity)
        .await
        .map_err(|(status, message)| match status {
            StatusCode::NOT_FOUND => ToolError::not_found(short(&message)),
            _ => ToolError::new(Code::ValidationFailed, short(&message)),
        })?;
    Ok(CallToolResult::structured(json!({ "session": shown(&view, true, None) })))
}

async fn stop(cx: &Context, caller: &Caller, args: StopFollowArgs) -> ToolResult {
    let (owner, view) = session_for(cx, caller, args.session_id.as_deref())?;
    cx.state.inner.follows.stop(&owner, &view.id).map_err(failed)?;
    Ok(CallToolResult::structured(json!({ "stopped": true, "sessionId": view.id })))
}

async fn resolve(cx: &Context, caller: &Caller, args: ResolveArgs) -> ToolResult {
    let command = match args.action.as_str() {
        "retry" => Command::Retry,
        "send_anyway" => Command::Send,
        "skip" => Command::Skip,
        "remove" => Command::Remove,
        _ => return Err(ToolError::invalid("action is retry, send_anyway, skip or remove")),
    };
    let (owner, view) = session_for(cx, caller, args.session_id.as_deref())?;
    // Everything but removing sends input to the phone, or lets it be sent.
    let need = if command == Command::Remove { Level::View } else { Level::Control };
    let device = cx.phone(caller, &args.device_id, need, "mcp resolve_follow_pause").await?;
    let follower = view.followers.iter().find(|f| f.device_id == device.id).ok_or_else(|| ToolError::not_found("That phone is not following in this session."))?;
    if command != Command::Remove && follower.state != FollowerState::Behind {
        let state = serde_json::to_value(follower.state).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        return Err(ToolError::new(Code::ValidationFailed, format!("{} is not paused: it is {state}.", follower.name)));
    }
    if args.step.is_some_and(|step| step != follower.done + 1) {
        return Err(ToolError::new(Code::Conflict, format!("{} is at step {} now.", follower.name, follower.done + 1)));
    }
    let after = cx.state.inner.follows.command(&owner, &view.id, &device.id, command).map_err(failed)?;
    let visible = visible_to(cx, caller).await;
    let mine = owner == caller.ctx(&cx.auth).owner_key();
    Ok(CallToolResult::structured(json!({ "session": shown(&after, mine, visible.as_ref()) })))
}

#[tool_router(router = follow_tools, vis = "pub(super)")]
impl Server {
    #[tool(description = "Leader-and-followers sessions and where each follower stands. A Global Admin sees every session, others their own.")]
    async fn get_follow_sessions(&self, Parameters(_): Parameters<super::fleet::NoArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { sessions(&self.cx, &caller(&context)?).await }.await)
    }

    #[tool(description = "Start following: input to the leader (through this server, or the web page of the same account) is repeated on each follower once its screen looks like the leader's did. Replaces your earlier session. Needs Control on every phone named.")]
    async fn start_follow(&self, Parameters(args): Parameters<StartFollowArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { start(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(description = "End a follow session: your own, or any as a Global Admin.")]
    async fn stop_follow(&self, Parameters(args): Parameters<StopFollowArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { stop(&self.cx, &caller(&context)?, args).await }.await)
    }

    #[tool(description = "Decide for a paused follower: retry (look again), send_anyway (send the step without the picture), skip it, or remove the phone.")]
    async fn resolve_follow_pause(&self, Parameters(args): Parameters<ResolveArgs>, context: RequestContext<RoleServer>) -> CallToolResult {
        reply(async { resolve(&self.cx, &caller(&context)?, args).await }.await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_touch_is_pictured_like_the_page_does_it() {
        // A screen with something to see everywhere.
        let (width, height) = (1080u32, 2400u32);
        let pixels = (0..width * height).flat_map(|i| [(i % 251) as u8, (i % 7) as u8 * 30, (i / width % 241) as u8]).collect();
        let screen = RgbImage { width, height, pixels };
        let all = references(&screen, Some(NormalizedPoint { x: 0.01, y: 0.5 }));
        assert_eq!(all.len(), 3);
        let near = &all[0];
        let anchor = near.anchor.unwrap();
        // At the left edge the square moved inwards: the finger is left of its middle.
        assert!(anchor.x < 0.2 && (anchor.y - 0.5).abs() < 0.01, "{anchor:?}");
        // The near cut is small enough to stay as it is; the wider one is scaled down, and the screen's size with it.
        assert!(near.image.len() <= MAX_BASE64 && near.screen_width == width);
        assert!(all[1].screen_width < width, "{}", all[1].screen_width);
        assert!(all[2].anchor.is_none() && all[2].roi == Area::FULL);
        assert_eq!(references(&screen, None).len(), 1);
    }
}
