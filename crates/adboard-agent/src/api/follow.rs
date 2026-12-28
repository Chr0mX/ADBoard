//! Leader and followers: the routes, and the engine's way to the phones (see `crate::follow`).

// A refusal is the response that goes to the page.
#![allow(clippy::result_large_err)]

use super::*;
use crate::access::Level;
use crate::flow::adapters::{phone_ports, press_key};
use crate::flow::matching::Found;
use crate::flow::ports::{DeviceAction, FrameError, OcrError};
use crate::flow::schema::TemplateSpec;
use crate::flow::template;
use crate::follow::{Action, Command, Failed, Phones, SessionView, Start, StepRequest};
use crate::auth_log;
use crate::macro_runner::{RunControl, RunDevice, Size};
use crate::ocr::Area;
use adboard_protocol::{Device, DeviceStatus, GestureRequest, InjectStatus, Platform};
use futures_util::future::BoxFuture;
use serde::Deserialize;

type Refused = Response;

fn refused(status: StatusCode, message: impl Into<String>) -> Refused {
    (status, Json(serde_json::json!({ "error": message.into() }))).into_response()
}

fn failed(error: Failed) -> Refused {
    match error {
        Failed::Unknown => refused(StatusCode::NOT_FOUND, "Following has ended."),
        Failed::Invalid(message) => refused(StatusCode::BAD_REQUEST, message),
    }
}

/// The phones of one person's session: every screen read and input is checked against what they may still do.
struct FollowPhones {
    state: AppState,
    ctx: Ctx,
}

impl FollowPhones {
    fn ports(&self, device_id: &str) -> crate::flow::runner::FlowPhone {
        let device = RunDevice { id: device_id.to_string(), name: String::new(), online: true, resolution: Size { width: 0.0, height: 0.0 } };
        (phone_ports(self.state.clone()))(device)
    }

    fn outcome<'a>(device_id: &str, results: impl Iterator<Item = (&'a str, InjectStatus, Option<&'a str>)>) -> Result<(), String> {
        for (id, inject, detail) in results {
            if id == device_id {
                return match inject {
                    InjectStatus::Error => Err(detail.unwrap_or("the input failed").to_string()),
                    _ => Ok(()),
                };
            }
        }
        Err("no result from the phone".into())
    }
}

impl Phones for FollowPhones {
    fn look<'a>(&'a self, device_id: &'a str, area: Area, picture: &'a TemplateSpec) -> BoxFuture<'a, Result<Option<Found>, String>> {
        Box::pin(async move {
            let ports = self.ports(device_id);
            let frame = ports.frames.grab().await.map_err(|e| match e {
                FrameError::Offline => "the phone is not connected".to_string(),
                FrameError::Failed(m) => m,
            })?;
            // A screen read by its own computer has no picture here, and its size does not say which way it is turned.
            let mut shape = (frame.width, frame.height);
            if frame.pixels.is_none() && (shape.0 > shape.1) != (picture.screen_width > picture.screen_height) {
                shape = (shape.1, shape.0);
            }
            // Keys and Back are checked with the whole screen, which may be longer than this phone's. A middle part that
            // is one flat colour cannot be used: the whole picture stays, and is not found.
            let picture = template::for_shape(picture, shape).unwrap_or_else(|_| picture.clone());
            ports.ocr.find_picture(&frame, area, &picture).await.map_err(|e| match e {
                OcrError::Unavailable(m) | OcrError::Failed(m) => m,
            })
        })
    }

    fn perform<'a>(&'a self, device_id: &'a str, action: &'a Action) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let targets = vec![device_id.to_string()];
            match action {
                Action::Gesture { strokes } => {
                    let request = GestureRequest { mode: ControlMode::Selected, target_ids: targets, strokes: strokes.clone() };
                    let result = self.state.handle_gesture(request).await?;
                    Self::outcome(device_id, result.targets.iter().map(|t| (t.device_id.as_str(), t.inject, t.detail.as_deref())))
                }
                Action::Nav { action } => {
                    let result = self.state.handle_nav(ControlMode::Selected, &targets, *action).await?;
                    Self::outcome(device_id, result.targets.iter().map(|t| (t.device_id.as_str(), t.inject, t.detail.as_deref())))
                }
                Action::Text { text } => {
                    let control = Arc::new(RunControl::default());
                    self.ports(device_id).sink.perform(DeviceAction::Text(text.clone()), (0, 0), &control).await
                }
                Action::Key { keycode, metastate } => press_key(self.state.clone(), device_id.to_string(), *keycode, *metastate).await,
            }
        })
    }

    fn allowed<'a>(&'a self, device_id: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move { self.ctx.phones(&self.state, &[device_id.to_string()], Level::Control, "follow").await.is_ok() })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StartBody {
    leader: String,
    /// The leader and every follower: the guard checks that all may be controlled.
    target_ids: Vec<String>,
    #[serde(default)]
    timeout_secs: Option<u32>,
    #[serde(default)]
    similarity: Option<f64>,
}

/// A follower is read with screenshots, which only a whole Android phone gives.
fn cannot_follow(device: &Device) -> Option<&'static str> {
    if device.status != DeviceStatus::Online {
        Some("is not online")
    } else if device.platform != Platform::Android {
        Some("is an iPhone, whose screen cannot be checked")
    } else if crate::virtual_display::parse_display_key(&device.serial).is_some() {
        Some("is a virtual display, whose screen cannot be checked")
    } else {
        None
    }
}

/// Start following for the person behind `ctx`, who the caller of this has checked may control every phone named.
/// `target_ids` is the leader and every follower. Ends that person's earlier session.
pub(crate) async fn begin(state: &AppState, ctx: &Ctx, leader: &str, target_ids: &[String], timeout_secs: Option<u32>, similarity: Option<f64>) -> Result<SessionView, (StatusCode, String)> {
    let devices = state.list_devices().await;
    let find = |id: &str| devices.iter().find(|d| d.id == id).ok_or_else(|| (StatusCode::NOT_FOUND, "No such phone.".to_string()));
    let leader = find(leader)?;
    let mut followers: Vec<(String, String)> = Vec::new();
    for id in target_ids {
        if *id == leader.id || followers.iter().any(|(f, _)| f == id) {
            continue;
        }
        let device = find(id)?;
        if let Some(why) = cannot_follow(device) {
            return Err((StatusCode::BAD_REQUEST, format!("{} {why}.", device.name)));
        }
        followers.push((device.id.clone(), device.name.clone()));
    }
    let start = Start {
        owner: ctx.owner_key(),
        leader: (leader.id.clone(), leader.name.clone()),
        followers,
        timeout_secs,
        similarity,
    };
    let phones = Arc::new(FollowPhones { state: state.clone(), ctx: Ctx::new(ctx.auth.clone(), ctx.principal.clone(), ctx.client.clone(), ctx.agent.clone()) });
    state.inner.follows.start(start, phones).map_err(|error| match error {
        Failed::Unknown => (StatusCode::NOT_FOUND, "Following has ended.".to_string()),
        Failed::Invalid(message) => (StatusCode::BAD_REQUEST, message),
    })
}

pub(super) async fn follow_start(State(state): State<AppState>, ctx: Ctx, Json(body): Json<StartBody>) -> Result<Json<SessionView>, Refused> {
    // The guard checked `targetIds`; the leader has to be one of them.
    if !body.target_ids.contains(&body.leader) {
        return Err(refused(StatusCode::BAD_REQUEST, "The leader must be one of the phones."));
    }
    let view = begin(&state, &ctx, &body.leader, &body.target_ids, body.timeout_secs, body.similarity).await.map_err(|(status, message)| refused(status, message))?;
    let ids = view.followers.iter().map(|f| f.device_id.as_str()).collect::<Vec<_>>().join(",");
    ctx.audit(auth_log::FILE_ACTION, &ids, "follow", &format!("following {}", body.leader));
    Ok(Json(view))
}

pub(super) async fn follow_get(State(state): State<AppState>, ctx: Ctx) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "session": state.inner.follows.current(&ctx.owner_key()) }))
}

pub(super) async fn follow_step(State(state): State<AppState>, ctx: Ctx, Path(id): Path<String>, Json(body): Json<StepRequest>) -> Result<Json<serde_json::Value>, Refused> {
    let owner = ctx.owner_key();
    let leader = state.inner.follows.leader(&owner, &id).map_err(failed)?;
    ctx.phones(&state, &[leader], Level::Control, "follow").await?;
    let step = state.inner.follows.step(&owner, &id, body).map_err(failed)?;
    Ok(Json(serde_json::json!({ "step": step })))
}

#[derive(Debug, Deserialize)]
pub(super) struct CommandBody {
    action: Command,
}

pub(super) async fn follow_command(
    State(state): State<AppState>,
    ctx: Ctx,
    Path((id, device_id)): Path<(String, String)>,
    Json(body): Json<CommandBody>,
) -> Result<Json<SessionView>, Refused> {
    // Sending a step by hand is input to that phone.
    if body.action != Command::Remove {
        ctx.phones(&state, std::slice::from_ref(&device_id), Level::Control, "follow").await?;
    }
    state.inner.follows.command(&ctx.owner_key(), &id, &device_id, body.action).map(Json).map_err(failed)
}

pub(super) async fn follow_stop(State(state): State<AppState>, ctx: Ctx, Path(id): Path<String>) -> Result<Json<serde_json::Value>, Refused> {
    state.inner.follows.stop(&ctx.owner_key(), &id).map_err(failed)?;
    Ok(Json(serde_json::json!({ "ok": true })))
}
