//! WebSockets: the UI event socket, the agent registration socket, and the video, audio and logcat streams.
use super::*;
use super::live::{event_frame, snapshot_frames, watched, Live};
use crate::access::Level;
use crate::video::Lane;

/// Largest message a browser may send on a socket (commands, a logcat filter, a keyframe request).
const CLIENT_FRAME_LIMIT: usize = 256 * 1024;
/// A page whose HEVC decoder lost the thread gets the pictures since the last keyframe again when they are this few
/// (1.5 s at 60 pictures a second); otherwise the phone is asked for a new keyframe first, and given this long.
const SHORT_CATCH_UP: usize = 90;
const KEYFRAME_PATIENCE: std::time::Duration = std::time::Duration::from_millis(1200);
/// Largest message an agent may send (its phone list and stream sessions).
const AGENT_FRAME_LIMIT: usize = 8 * 1024 * 1024;

/// Stops a spawned task when its socket handler is dropped. [`watched`] ends a stream the user may no longer see by
/// dropping the handler, and dropping a `JoinHandle` alone leaves the task running with the socket in its hands.
struct AbortOnDrop(tokio::task::AbortHandle);

impl AbortOnDrop {
    fn new<T>(task: &tokio::task::JoinHandle<T>) -> Self {
        Self(task.abort_handle())
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The browser's token, from the same places the gate reads it (it is held to re-check the user while the socket lives).
fn live_for(ctx: &Ctx, headers: &HeaderMap, uri: &axum::http::Uri) -> Live {
    Live::new(ctx, token_from_request(headers, uri))
}

pub(super) async fn ws_upgrade(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    ctx: Ctx,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> impl IntoResponse {
    let live = live_for(&ctx, &headers, &uri);
    ws.protocols([WS_PROTOCOL, LEGACY_WS_PROTOCOL])
        // Browsers send small JSON commands here; nothing legitimate needs more.
        .max_message_size(CLIENT_FRAME_LIMIT)
        .max_frame_size(CLIENT_FRAME_LIMIT)
        .on_upgrade(move |socket| handle_socket(socket, state, live))
}

pub(super) async fn ws_agent_upgrade(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    ctx: Ctx,
) -> Response {
    // Agents join with the shared server token. A browser's own token (even a Global Admin's) is not an agent.
    if ctx.principal != crate::principal::Principal::Server {
        return auth_error(StatusCode::FORBIDDEN, "This is for ADBoard's own agents.");
    }
    if state.role() != Role::Controller {
        // Still upgrade so the peer gets a clean close rather than HTTP 404 mid-handshake.
        return ws
            .protocols([WS_PROTOCOL, LEGACY_WS_PROTOCOL])
            .max_message_size(AGENT_FRAME_LIMIT)
            .max_frame_size(AGENT_FRAME_LIMIT)
            .on_upgrade(|mut socket| async move {
                let _ = socket
                    .send(Message::Text(
                        r#"{"type":"notice","message":"not a controller"}"#.into(),
                    ))
                    .await;
                let _ = socket.close().await;
            })
            .into_response();
    }
    ws.protocols([WS_PROTOCOL, LEGACY_WS_PROTOCOL])
        .max_message_size(AGENT_FRAME_LIMIT)
        .max_frame_size(AGENT_FRAME_LIMIT)
        .on_upgrade(move |socket| handle_agent_socket(socket, state))
        .into_response()
}

pub(super) async fn ws_video_upgrade(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(serial): Path<String>,
    ctx: Ctx,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> impl IntoResponse {
    let live = live_for(&ctx, &headers, &uri);
    let hevc = wants_hevc(uri.query());
    ws.protocols([WS_PROTOCOL, LEGACY_WS_PROTOCOL]).max_message_size(CLIENT_FRAME_LIMIT).max_frame_size(CLIENT_FRAME_LIMIT).on_upgrade(move |socket| {
        let (watch_state, key) = (state.clone(), serial.clone());
        watched(live, watch_state, key, Level::View, handle_video_socket(socket, state, serial, hevc))
    })
}

pub(super) async fn ws_audio_upgrade(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(serial): Path<String>,
    ctx: Ctx,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> impl IntoResponse {
    let live = live_for(&ctx, &headers, &uri);
    ws.protocols([WS_PROTOCOL, LEGACY_WS_PROTOCOL]).max_message_size(CLIENT_FRAME_LIMIT).max_frame_size(CLIENT_FRAME_LIMIT).on_upgrade(move |socket| {
        let (watch_state, key) = (state.clone(), serial.clone());
        watched(live, watch_state, key, Level::View, handle_audio_socket(socket, state, serial))
    })
}

pub(super) async fn ws_logcat_upgrade(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Path(serial): Path<String>,
    ctx: Ctx,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> impl IntoResponse {
    let live = live_for(&ctx, &headers, &uri);
    ws.protocols([WS_PROTOCOL, LEGACY_WS_PROTOCOL]).max_message_size(CLIENT_FRAME_LIMIT).max_frame_size(CLIENT_FRAME_LIMIT).on_upgrade(move |socket| {
        let (watch_state, key) = (state.clone(), serial.clone());
        watched(live, watch_state, key, Level::Admin, handle_logcat_socket(socket, state, serial))
    })
}

/// Live logcat: the first client message is the filter (`{package, level}`).
pub(super) async fn handle_logcat_socket(socket: WebSocket, state: AppState, serial: String) {
    let (mut sender, mut receiver) = socket.split();
    let note = |text: String| Message::Text(serde_json::json!({ "note": text }).to_string().into());
    let serial = match state.resolve_serial(&serial).await {
        Ok(serial) => serial,
        Err(e) => {
            let _ = sender.send(note(e)).await;
            return;
        }
    };
    if let Some(host_id) = state.remote_owner(&serial).await {
        match state.remote_http_base(&host_id).await {
            // The filter message is relayed like any other client message.
            Some(base) => {
                proxy_remote_stream(
                    sender,
                    receiver,
                    &base,
                    &serial,
                    "logcat",
                    state.api_token(),
                )
                .await
            }
            None => {
                let _ = sender
                    .send(note(format!(
                        "agent {host_id} did not advertise http_base — cannot proxy logcat"
                    )))
                    .await;
            }
        }
        return;
    }
    if crate::ios::is_ios_serial(&serial) {
        let _ = sender.send(note("logcat is not available for iPhones".into())).await;
        return;
    }
    let filter =
        match tokio::time::timeout(std::time::Duration::from_secs(5), receiver.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => {
                serde_json::from_str(text.as_str()).unwrap_or_default()
            }
            _ => crate::logcat::Filter::default(),
        };
    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(64);
    let producer = tokio::spawn(crate::logcat::stream(
        state.inner.adb_path.clone(),
        // The log is the phone's, also when a virtual display of it was asked.
        crate::virtual_display::phone_serial(&serial).to_string(),
        filter,
        tx,
    ));
    let _producer_guard = AbortOnDrop::new(&producer);
    let mut send_task = tokio::spawn(async move {
        let mut keepalive = ws_keepalive();
        loop {
            tokio::select! {
                frame = rx.recv() => match frame {
                    Some(text) => {
                        if sender.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                },
                _ = keepalive.tick() => {
                    if sender.send(ws_ping()).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(msg)) = receiver.next().await {
            if matches!(msg, Message::Close(_)) {
                break;
            }
        }
    });
    let _guards = (AbortOnDrop::new(&send_task), AbortOnDrop::new(&recv_task));
    tokio::select! {
        _ = &mut send_task => recv_task.abort(),
        _ = &mut recv_task => send_task.abort(),
    }
    // Dropping the producer kills its adb logcat process.
    producer.abort();
    info!(%serial, "logcat websocket disconnected");
}

static BROWSERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Pages holding a live event socket right now.
pub(crate) fn browser_count() -> usize {
    BROWSERS.load(std::sync::atomic::Ordering::Relaxed)
}

struct Counted;

impl Counted {
    fn new() -> Self {
        BROWSERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Counted
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        BROWSERS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

pub(super) async fn handle_socket(socket: WebSocket, state: AppState, live: Live) {
    let _counted = Counted::new();
    let (mut sender, mut receiver) = socket.split();
    let mut events = state.subscribe();

    // The fleet as this user may see it: phones (with their groups and access), hosts, stream sessions.
    for text in snapshot_frames(&state, &live).await {
        if sender.send(Message::Text(text.into())).await.is_err() {
            return;
        }
    }

    let state_out = state.clone();
    let mut live_out = live.clone();
    let mut send_task = tokio::spawn(async move {
        let mut keepalive = ws_keepalive();
        loop {
            enum Wake {
                Event(Result<ServerEvent, tokio::sync::broadcast::error::RecvError>),
                Tick,
                Access(bool),
            }
            let wake = tokio::select! {
                received = events.recv() => Wake::Event(received),
                _ = keepalive.tick() => Wake::Tick,
                changed = live_out.changed() => Wake::Access(changed),
            };
            match wake {
                Wake::Tick => {
                    if sender.send(ws_ping()).await.is_err() {
                        break;
                    }
                }
                Wake::Access(still_running) => {
                    // Somebody's access changed. If it was this user's account, end the socket; otherwise send what
                    // they may see now.
                    if !still_running || live_out.current().is_none() {
                        break;
                    }
                    for text in snapshot_frames(&state_out, &live_out).await {
                        if sender.send(Message::Text(text.into())).await.is_err() {
                            return;
                        }
                    }
                }
                Wake::Event(Ok(event)) => {
                    if let Some(text) = event_frame(&state_out, &live_out, &event).await {
                        if sender.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                }
                Wake::Event(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {
                    if let Some(text) = snapshot_frames(&state_out, &live_out).await.into_iter().next() {
                        if sender.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                }
                Wake::Event(Err(tokio::sync::broadcast::error::RecvError::Closed)) => break,
            }
        }
    });

    let state_in = state.clone();
    let live_in = live.clone();
    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(msg)) = receiver.next().await {
            match msg {
                Message::Text(text) => {
                    if let Ok(cmd) = serde_json::from_str::<ClientCommand>(&text) {
                        match cmd {
                            ClientCommand::Subscribe | ClientCommand::Ping => {
                                state_in.publish_fleet().await;
                            }
                            ClientCommand::Tap(req) => {
                                if !live_in.allowed(&state_in, &req.target_ids, Level::Control).await {
                                    warn!("ws tap refused: no Control access");
                                    continue;
                                }
                                if let Err(e) = state_in
                                    .handle_tap(req.mode, &req.target_ids, req.normalized)
                                    .await
                                {
                                    warn!(error = %e, "ws tap failed");
                                }
                            }
                            ClientCommand::Nav(req) => {
                                if !live_in.allowed(&state_in, &req.target_ids, Level::Control).await {
                                    warn!("ws nav refused: no Control access");
                                    continue;
                                }
                                if let Err(e) = state_in
                                    .handle_nav(req.mode, &req.target_ids, req.action.action_type)
                                    .await
                                {
                                    warn!(error = %e, "ws nav failed");
                                }
                            }
                            ClientCommand::Pointer(req) => {
                                if !live_in.allowed(&state_in, &req.target_ids, Level::Control).await {
                                    warn!("ws pointer refused: no Control access");
                                    continue;
                                }
                                if let Err(e) = state_in
                                    .handle_pointer(
                                        req.mode,
                                        &req.target_ids,
                                        req.phase,
                                        req.tool,
                                        req.normalized,
                                        req.frame_width,
                                        req.frame_height,
                                    )
                                    .await
                                {
                                    warn!(error = %e, "ws pointer failed");
                                }
                            }
                        }
                    } else {
                        debug!(%text, "ignored non-command ws text");
                    }
                }
                Message::Close(_) => break,
                Message::Ping(_) | Message::Pong(_) | Message::Binary(_) => {}
            }
        }
    });

    tokio::select! {
        _ = &mut send_task => recv_task.abort(),
        _ = &mut recv_task => send_task.abort(),
    }
    info!("websocket client disconnected");
}

/// Agent mesh socket on the controller.
pub(super) async fn handle_agent_socket(socket: WebSocket, state: AppState) {
    let (mut sender, mut receiver) = socket.split();
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<ControllerToAgent>();
    let mesh = state.mesh();

    let welcome = ControllerToAgent::Welcome {
        controller_host_id: state.host_id().into(),
        message: "adboard mesh v1".into(),
    };
    if send_json(&mut sender, &welcome).await.is_err() {
        return;
    }

    let registered_host = std::sync::Arc::new(tokio::sync::Mutex::new(None::<(String, u64)>));
    // Wakes this connection's tasks when it is replaced by a newer one or goes silent.
    let cancel = std::sync::Arc::new(tokio::sync::Notify::new());

    // Forward controller→agent commands.
    let mut send_task = tokio::spawn(async move {
        while let Some(cmd) = cmd_rx.recv().await {
            if send_json(&mut sender, &cmd).await.is_err() {
                break;
            }
        }
    });

    let state_in = state.clone();
    let registered_in = registered_host.clone();
    let cancel_in = cancel.clone();
    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(msg)) = receiver.next().await {
            match msg {
                Message::Text(text) => match serde_json::from_str::<AgentToController>(&text) {
                    Ok(frame) => {
                        if let Err(e) = handle_agent_frame(
                            &state_in,
                            &mesh,
                            &cmd_tx,
                            &cancel_in,
                            &registered_in,
                            frame,
                        )
                        .await
                        {
                            warn!(error = %e, "agent frame handling failed");
                        }
                    }
                    Err(e) => {
                        debug!(error = %e, %text, "ignored non-mesh agent text");
                    }
                },
                Message::Close(_) => break,
                Message::Ping(_) | Message::Pong(_) | Message::Binary(_) => {}
            }
        }
    });

    // An agent sends a heartbeat every few seconds; a connection that has gone silent for this
    // long (a half-open TCP connection after a network change or a crash) is closed, so the host
    // does not linger as connected and the agent's next attempt registers cleanly.
    let silent = async {
        let mut check = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            check.tick().await;
            let registered = registered_host.lock().await.clone();
            if let Some((id, conn)) = registered {
                match state.mesh().check_silence(&id, conn).await {
                    Some(crate::mesh::LinkChange::WentSilent) => {
                        crate::remote_events::host_event("system.host_silent", &id, &host_label(&state, &id).await, "Its phones are shown as stale until it answers.".into());
                        state.publish_fleet().await;
                    }
                    Some(crate::mesh::LinkChange::SpeaksAgain(secs)) => {
                        crate::remote_events::host_event("system.host_back", &id, &host_label(&state, &id).await, format!("It did not answer for {}.", crate::events::duration_label(secs)));
                        state.publish_fleet().await;
                    }
                    None => {}
                }
                if let Some(age) = state.mesh().silence_of(&id, conn).await {
                    if age > crate::mesh::AGENT_DEAD_AFTER {
                        warn!(host_id = %id, silent_secs = age.as_secs(), "agent went silent; closing its connection");
                        return;
                    }
                }
            }
        }
    };
    tokio::select! {
        _ = &mut send_task => recv_task.abort(),
        _ = &mut recv_task => send_task.abort(),
        _ = cancel.notified() => { send_task.abort(); recv_task.abort(); }
        _ = silent => { send_task.abort(); recv_task.abort(); }
    }

    let registered = registered_host.lock().await.clone();
    if let Some((id, conn)) = registered {
        // Only the connection that is still the registered one removes the host.
        let name = host_label(&state, &id).await;
        if state.mesh().unregister_conn(&id, conn).await {
            crate::remote_events::host_event("system.host_lost", &id, &name, "Its phones cannot be used until it connects again. It tries by itself.".into());
            state.publish_fleet().await;
            state.publish(ServerEvent::Notice {
                message: format!("{}{id} disconnected", crate::mesh::HOST_NOTICE),
            });
        }
    }
    info!("agent websocket disconnected");
}

async fn host_label(state: &AppState, host_id: &str) -> String {
    state.list_hosts().await.into_iter().find(|h| h.host_id == host_id).map(|h| h.name).unwrap_or_else(|| host_id.to_string())
}

pub(super) async fn handle_agent_frame(
    state: &AppState,
    mesh: &std::sync::Arc<crate::mesh::MeshRegistry>,
    cmd_tx: &mpsc::UnboundedSender<ControllerToAgent>,
    cancel: &std::sync::Arc<tokio::sync::Notify>,
    registered_host: &std::sync::Arc<tokio::sync::Mutex<Option<(String, u64)>>>,
    frame: AgentToController,
) -> Result<(), String> {
    match frame {
        AgentToController::Hello(hello) => {
            let conn_id = mesh
                .register(
                    hello.host_id.clone(),
                    hello.host_name.clone(),
                    hello.os.clone(),
                    cmd_tx.clone(),
                    hello.http_base.clone(),
                    cancel.clone(),
                )
                .await?;
            *registered_host.lock().await = Some((hello.host_id.clone(), conn_id));
            mesh.note_capabilities(
                &hello.host_id,
                crate::mesh::HostCapabilities {
                    version: hello.version.clone(),
                    adb: hello.adb,
                    scrcpy: hello.scrcpy,
                    inject: hello.inject,
                    video_proxy: hello.http_base.is_some(),
                    events: hello.latest_event.is_some(),
                },
            );
            if let Some(away) = mesh.away_for(&hello.host_id) {
                crate::remote_events::host_event("system.host_back", &hello.host_id, &hello.host_name, format!("It was away for {}.", crate::events::duration_label(away / 1000)));
            }
            if let Some(latest) = hello.latest_event {
                mesh.note_events(&hello.host_id);
                let _ = cmd_tx.send(ControllerToAgent::SendEvents { after: crate::remote_events::ask_after(&hello.host_id, latest) });
            }
            state.publish(ServerEvent::Notice {
                message: format!(
                    "{}registered: {} ({}){}",
                    crate::mesh::HOST_NOTICE,
                    hello.host_name,
                    hello.host_id,
                    hello
                        .http_base
                        .as_ref()
                        .map(|u| format!(" video@{u}"))
                        .unwrap_or_default()
                ),
            });
            let hosts = state.list_hosts().await;
            state.publish(ServerEvent::Hosts { hosts });
        }
        AgentToController::Heartbeat { host_id: id, .. } => {
            mesh.touch(&id).await;
        }
        AgentToController::Devices {
            host_id: id,
            devices,
        } => {
            // Ensure host tags are consistent.
            let tagged: Vec<_> = devices
                .into_iter()
                .map(|mut d| {
                    if d.host_id.is_none() {
                        d.host_id = Some(id.clone());
                    }
                    d
                })
                .collect();
            let changed = mesh.set_devices(&id, tagged).await;
            if changed {
                state.publish_fleet().await;
            }
        }
        AgentToController::SessionUpdated {
            host_id: id,
            session,
        } => {
            mesh.set_session(&id, session.clone()).await;
            state.publish(ServerEvent::SessionUpdated { session });
        }
        AgentToController::Events { events, .. } => {
            // Under the name this connection registered with, whatever the frame says.
            let host = registered_host.lock().await.clone();
            if let Some((id, _)) = host {
                let name = host_label(state, &id).await;
                let count = crate::remote_events::receive(&id, &name, events);
                debug!(host_id = %id, count, "events received from an agent");
            }
        }
        AgentToController::TapResult {
            request_id,
            error,
            targets,
        } => {
            let result = match error {
                Some(e) => Err(e),
                None => Ok(targets),
            };
            mesh.complete_tap(&request_id, result).await;
        }
        AgentToController::NavResult {
            request_id,
            error,
            targets,
        } => {
            let result = match error {
                Some(e) => Err(e),
                None => Ok(targets),
            };
            mesh.complete_nav(&request_id, result).await;
        }
        AgentToController::SessionResult {
            request_id,
            error,
            session,
        } => {
            let result = match (error, session) {
                (Some(e), _) => Err(e),
                (None, Some(s)) => Ok(s),
                (None, None) => Err("agent returned empty session result".into()),
            };
            mesh.complete_session(&request_id, result).await;
        }
    }
    Ok(())
}

/// Video WS: text = VideoStatusFrame JSON; binary = Annex-B access units, H264 unless the status says `hevc`.
/// Local serials pump from the video hub; remote serials are proxied via the agent's http_base.
/// `hevc`: the page can decode HEVC, which an iPhone's stream and an Android phone asked for H.265 send (see
/// `hevc::passthrough`).
pub(super) async fn handle_video_socket(socket: WebSocket, state: AppState, id_or_serial: String, hevc: bool) {
    let (mut sender, mut receiver) = socket.split();

    let serial = match state.resolve_serial(&id_or_serial).await {
        Ok(s) => s,
        Err(e) => {
            let frame = VideoStatusFrame {
                serial: id_or_serial,
                stream: adboard_protocol::StreamState::Error,
                note: e,
                backend: "stub".into(),
                codec: None,
                codec_string: None,
                width: None,
                height: None,
                framing: None,
            };
            let _ = send_json(&mut sender, &frame).await;
            let _ = write_within(&mut sender, CloseReason::UnknownDevice.frame(), CLOSE_WRITE_LIMIT).await;
            return;
        }
    };

    // Remote device → proxy agent video WS.
    if let Some(host_id) = state.remote_owner(&serial).await {
        match state.remote_http_base(&host_id).await {
            Some(base) => {
                info!(%serial, %host_id, %base, "proxying video WS to agent");
                // An agent from before HEVC ignores what is behind the `?` and sends H.264.
                let channel = if hevc { "video?codecs=hevc" } else { "video" };
                proxy_remote_stream(sender, receiver, &base, &serial, channel, state.api_token())
                    .await;
            }
            None => {
                let frame = VideoStatusFrame {
                    serial: serial.clone(),
                    stream: adboard_protocol::StreamState::Error,
                    note: format!(
                        "agent {host_id} did not advertise http_base — cannot proxy video"
                    ),
                    backend: "stub".into(),
                    codec: None,
                    codec_string: None,
                    width: None,
                    height: None,
                    framing: None,
                };
                let _ = send_json(&mut sender, &frame).await;
                let _ = write_within(&mut sender, CloseReason::AgentUnreachable.frame(), CLOSE_WRITE_LIMIT).await;
            }
        }
        return;
    }

    // Was a stream already running before this socket? Only then can the
    // cached IDR be stale enough to need a fresh keyframe.
    let was_streaming = state
        .inner
        .sessions
        .get_session(&serial)
        .await
        .is_some_and(|session| session.stream == adboard_protocol::StreamState::Streaming);

    // Local: ensure pump is running (subscribe does not tear down on disconnect).
    if let Err(e) = state.ensure_local_streaming(&serial).await {
        let frame = VideoStatusFrame {
            serial: serial.clone(),
            stream: adboard_protocol::StreamState::Error,
            note: e,
            backend: "stub".into(),
            codec: None,
            codec_string: None,
            width: None,
            height: None,
            framing: None,
        };
        let _ = send_json(&mut sender, &frame).await;
        let _ = write_within(&mut sender, CloseReason::StartFailed.frame(), CLOSE_WRITE_LIMIT).await;
        return;
    }

    // A page that can decode HEVC follows the stream to whichever lane it is on: an iPhone's becomes ready, or the codec
    // setting changes. Before an iPhone's stream exists it is expected to be HEVC.
    let early = if crate::ios::is_ios_serial(&serial) { Lane::Hevc } else { Lane::H264 };
    let mut lane = if hevc { state.inner.sessions.video_lane(&serial).await.unwrap_or(early) } else { Lane::H264 };
    let frame = state.inner.sessions.video_status_frame_on(&serial, lane).await;
    if sender
        .send(Message::Text(status_with_heartbeat(&frame).into()))
        .await
        .is_err()
    {
        return;
    }

    let hub = state.video_hub();
    let (replay, mut video_rx) = hub.join(&serial, lane).await;
    // A cached IDR is from earlier in the GOP. Predicted frames after it were
    // not encoded from that IDR, and the browser paints them solid green until
    // Refresh (`RESET_VIDEO`). Hold this socket on the next IDR and ask for one.
    // A passed-through stream (HEVC, or H.264 converted from it) keeps its own recent pictures: there is no need to ask
    // the phone for a keyframe for a new viewer.
    let passed = hub.passed_through(&serial).await;
    let scrcpy_live = frame.backend == "scrcpy" && !passed;
    if scrcpy_live {
        let sessions = state.inner.sessions.clone();
        let serial_reset = serial.clone();
        // On a stream this socket just started, wait for scrcpy's first frame
        // before the reset (see FIRST_FRAME_WAIT).
        let mut first = if was_streaming {
            None
        } else {
            Some(hub.subscribe(&serial).await)
        };
        tokio::spawn(async move {
            if let Some(rx) = first.as_mut() {
                if !first_access_unit(rx, FIRST_FRAME_WAIT).await {
                    debug!(%serial_reset, "no first frame yet; asking for a keyframe anyway");
                }
            }
            drop(first);
            for attempt in 0..8 {
                match sessions.reset_video_for(&serial_reset, "connect").await {
                    Ok(()) => {
                        debug!(%serial_reset, "requested a fresh video keyframe");
                        break;
                    }
                    Err(e) => {
                        if attempt == 7 {
                            debug!(%serial_reset, error = %e, "fresh keyframe request failed");
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                    }
                }
            }
        });
    }
    let hub_lag = hub.clone();
    let sessions_lag = state.inner.sessions.clone();
    let mut events = state.subscribe();
    let serial_filter = serial.clone();
    let serial_lag = serial.clone();
    let serial_log = serial.clone();

    // Anything the browser sends, pongs included, proves it is alive.
    let connected_at = std::time::Instant::now();
    let last_heard_ms = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let heard = last_heard_ms.clone();
    // Transport health and video activity are separate: what was sent, and when, for the closing log.
    let link = Arc::new(LinkStats::default());
    link.waiting.store(scrcpy_live, std::sync::atomic::Ordering::Relaxed);
    // Listed for the video diagnostics snapshot while it is open (the guard removes it).
    let _diag = super::video_diag::register(&serial, "local", None, link.clone(), connected_at);
    let link_send = link.clone();
    // The page says whether this viewer wants pictures (it went idle: hidden, or out of sight). The socket,
    // its pings and its heartbeats are unaffected; only the pictures stop, and start again with a keyframe.
    let (viewer_tx, mut viewer_rx) = tokio::sync::watch::channel(true);
    let resync = Arc::new(tokio::sync::Notify::new());
    let resync_asked = resync.clone();

    let mut send_task = tokio::spawn(async move {
        // A write that cannot finish (the browser froze or the connection is half open) ends this
        // socket with a reason, instead of holding a subscriber until the OS gives up on the peer.
        macro_rules! put {
            ($label:lifetime, $message:expr) => {
                if let Err(failure) = write_within(&mut sender, $message, SEND_TIMEOUT).await {
                    break $label failure.reason();
                }
            };
        }
        let outcome: Option<CloseReason> = 'session: {
            let mut passed = passed;
            let mut scrcpy_live = scrcpy_live;
            // Nothing to start from: the first picture has to be a keyframe, and the phone is asked for one.
            let mut wait_for_key = scrcpy_live || (passed && replay.is_empty());
            if passed || lane == Lane::Hevc {
                if replay.is_empty() {
                    ask_keyframe(&sessions_lag, &serial_lag, "connect");
                } else {
                    let frame = sessions_lag.video_status_frame_on(&serial_lag, lane).await;
                    put!('session, Message::Text(super::status_with_catch_up(&frame, replay.len()).into()));
                }
            }
            for au in replay {
                put!('session, Message::Binary(au));
                link_send.note_frame(connected_at);
            }
            // Scrcpy sockets always wait: the replayed IDR must not be followed by
            // later P-frames. The keyframe requested above ends the wait.
            // While the socket holds back delta frames it shows nothing new: how long, and how many it dropped.
            let mut waiting_since = wait_for_key.then(std::time::Instant::now);
            let mut held_back = 0u32;
            let mut stall_asked_at: Option<std::time::Instant> = None;
            let mut viewer_active = true;
            let mut viewer_open = true;
            let mut stall_watch = tokio::time::interval(std::time::Duration::from_secs(1));
            stall_watch.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut keepalive = ws_keepalive();
            let mut heartbeat = video_heartbeat();
            let mut last_lag_reset: Option<std::time::Instant> = None;
            // Start over on a lane: its status, the pictures since the last keyframe, then the live ones.
            macro_rules! enter {
                ($next:expr, $why:literal) => {{
                    lane = $next;
                    let frame = sessions_lag.video_status_frame_on(&serial_lag, lane).await;
                    let (replay, rx) = hub_lag.join(&serial_lag, lane).await;
                    video_rx = rx;
                    passed = hub_lag.passed_through(&serial_lag).await;
                    scrcpy_live = frame.backend == "scrcpy" && !passed;
                    put!('session, Message::Text(super::status_with_catch_up(&frame, if passed { replay.len() } else { 0 }).into()));
                    // A new stream's plain H.264 starts at its keyframe, like a new socket.
                    wait_for_key = if passed { replay.is_empty() } else { scrcpy_live };
                    waiting_since = wait_for_key.then(std::time::Instant::now);
                    stall_asked_at = None;
                    held_back = 0;
                    link_send.waiting.store(wait_for_key, std::sync::atomic::Ordering::Relaxed);
                    debug!(serial = %serial_log, ?lane, pictures = replay.len(), why = $why, "video socket starts over");
                    if wait_for_key {
                        ask_keyframe(&sessions_lag, &serial_lag, $why);
                    }
                    for au in replay {
                        put!('session, Message::Binary(au));
                        link_send.note_frame(connected_at);
                    }
                }};
            }
            loop {
                tokio::select! {
                    _ = resync_asked.notified(), if lane == Lane::Hevc && viewer_active => {
                        // A short way back is given at once. A long one costs the decoder that just fell behind more than
                        // a new keyframe does; if the phone sends none, the long way is taken after all (below).
                        if (1..=SHORT_CATCH_UP).contains(&hub_lag.hevc_group_len(&serial_lag).await) {
                            enter!(Lane::Hevc, "resync");
                        } else {
                            wait_for_key = true;
                            waiting_since = Some(std::time::Instant::now());
                            link_send.waiting.store(true, std::sync::atomic::Ordering::Relaxed);
                            ask_keyframe(&sessions_lag, &serial_lag, "resync");
                        }
                    }
                    _ = keepalive.tick() => {
                        put!('session, ws_ping());
                    }
                    _ = stall_watch.tick() => {
                        // The keyframe this socket is waiting for can be missed (it came out before the socket
                        // subscribed, or the request was folded into another). Ask again rather than showing
                        // nothing until the encoder's next natural one, which can be seconds away.
                        if lane == Lane::Hevc && waiting_since.is_some_and(|since| since.elapsed() >= KEYFRAME_PATIENCE) && hub_lag.hevc_group_len(&serial_lag).await > 0 {
                            enter!(Lane::Hevc, "no keyframe came");
                        } else if let Some(since) = waiting_since {
                            let session = sessions_lag.get_session(&serial_lag).await;
                            let streaming = session.as_ref().is_some_and(|s| s.stream == adboard_protocol::StreamState::Streaming);
                            match stall_step(streaming, since.elapsed(), stall_asked_at.map(|t| t.elapsed())) {
                                StallStep::Nothing => {}
                                StallStep::AskKeyframe => {
                                    stall_asked_at = Some(std::time::Instant::now());
                                    warn!(serial = %serial_log, waited_ms = since.elapsed().as_millis() as u64, held_back, "video socket is still waiting for a keyframe; asking again");
                                    let sessions = sessions_lag.clone();
                                    let serial = serial_lag.clone();
                                    tokio::spawn(async move {
                                        let _ = sessions.reset_video_for(&serial, "stall").await;
                                    });
                                }
                                StallStep::Explain => {
                                    stall_asked_at = Some(std::time::Instant::now());
                                    let note = session.map(|s| s.note).unwrap_or_default();
                                    info!(serial = %serial_log, waited_ms = since.elapsed().as_millis() as u64, "waiting for the stream to start: {note}");
                                }
                            }
                        }
                    }
                    _ = heartbeat.tick() => {
                        let last = connected_at + std::time::Duration::from_millis(heard.load(std::sync::atomic::Ordering::Relaxed));
                        if peer_is_silent(last, std::time::Instant::now(), PEER_SILENT_AFTER) {
                            break 'session Some(CloseReason::ClientSilent);
                        }
                        // Browsers cannot see WebSocket pings. A still screen sends no
                        // video, so the page needs this to tell "quiet" from "dead".
                        let frame = sessions_lag.video_status_frame_on(&serial_lag, lane).await;
                        let report = super::LinkReport {
                            source: hub_lag.lane_stats(&serial_lag, lane).await,
                            sent_frames: link_send.frames.load(std::sync::atomic::Ordering::Relaxed),
                            held_back,
                            waiting_for_keyframe: wait_for_key && viewer_active,
                            resets: sessions_lag.reset_stats(&serial_lag),
                        };
                        put!('session, Message::Text(super::status_with_link(&frame, Some(report)).into()));
                        link_send.note_heartbeat(connected_at);
                    }
                    changed = viewer_rx.changed(), if viewer_open => {
                        if changed.is_err() {
                            // The reading half is gone; the select below ends this task.
                            viewer_open = false;
                            continue;
                        }
                        let wants = *viewer_rx.borrow_and_update();
                        if wants == viewer_active {
                            continue;
                        }
                        viewer_active = wants;
                        link_send.idle.store(!wants, std::sync::atomic::Ordering::Relaxed);
                        if !wants {
                            info!(serial = %serial_log, "viewer idle: pictures paused, heartbeats continue");
                            waiting_since = None;
                            stall_asked_at = None;
                            held_back = 0;
                        } else if passed || lane == Lane::Hevc {
                            enter!(lane, "resume");
                        } else {
                            info!(serial = %serial_log, "viewer active again: sending the SPS/PPS and a keyframe");
                            // Frames went by unsent, so the next picture must be a keyframe, as on a new socket.
                            wait_for_key = scrcpy_live;
                            link_send.waiting.store(scrcpy_live, std::sync::atomic::Ordering::Relaxed);
                            waiting_since = scrcpy_live.then(std::time::Instant::now);
                            stall_asked_at = None;
                            for au in hub_lag.replay_access_units(&serial_lag).await {
                                put!('session, Message::Binary(au));
                                link_send.note_frame(connected_at);
                            }
                            if scrcpy_live {
                                let sessions = sessions_lag.clone();
                                let serial = serial_lag.clone();
                                tokio::spawn(async move {
                                    let _ = sessions.reset_video_for(&serial, "resume").await;
                                });
                            }
                        }
                    }
                    packet = video_rx.recv() => {
                        match packet {
                            Ok(crate::video::VideoPacket::Status(frame)) => {
                                match hevc_lane(hevc, &sessions_lag, &serial_lag).await {
                                    Some(next) if next != lane => enter!(next, "lane"),
                                    _ => put!('session, Message::Text(serde_json::to_string(&frame).unwrap_or_default().into())),
                                }
                            }
                            Ok(packet @ (crate::video::VideoPacket::AnnexB(_) | crate::video::VideoPacket::Hevc { .. })) => {
                                if !viewer_active {
                                    // An idle viewer is not sent pictures. The packet is dropped here, not queued.
                                    continue;
                                }
                                let was_waiting = wait_for_key;
                                let (bytes, kept) = match packet {
                                    crate::video::VideoPacket::Hevc { au, key } => {
                                        wait_for_key &= !key;
                                        (au, !wait_for_key)
                                    }
                                    crate::video::VideoPacket::AnnexB(au) => {
                                        let kept = crate::video::keep_after_gap(&mut wait_for_key, &au);
                                        (au, kept)
                                    }
                                    crate::video::VideoPacket::Status(_) => continue,
                                };
                                if !kept {
                                    held_back += 1;
                                    link_send.held_back.store(held_back, std::sync::atomic::Ordering::Relaxed);
                                    continue;
                                }
                                if was_waiting && !wait_for_key {
                                    if let Some(since) = waiting_since.take() {
                                        info!(serial = %serial_log, waited_ms = since.elapsed().as_millis() as u64, held_back, "video socket released at a keyframe");
                                    }
                                    held_back = 0;
                                    stall_asked_at = None;
                                    link_send.held_back.store(0, std::sync::atomic::Ordering::Relaxed);
                                    link_send.waiting.store(false, std::sync::atomic::Ordering::Relaxed);
                                }
                                put!('session, Message::Binary(bytes));
                                link_send.note_frame(connected_at);
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                                debug!(lagged = n, "video subscriber lagged");
                                link_send.lagged.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
                                if !viewer_active {
                                    continue;
                                }
                                if passed || lane == Lane::Hevc {
                                    enter!(lane, "lag");
                                    continue;
                                }
                                // This viewer fell behind: ask the phone for a keyframe now
                                // instead of leaving it on the cached one until the next
                                // natural keyframe, which can be seconds away.
                                if scrcpy_live && last_lag_reset.is_none_or(|at: std::time::Instant| at.elapsed() >= LAG_KEYFRAME_EVERY) {
                                    last_lag_reset = Some(std::time::Instant::now());
                                    let sessions = sessions_lag.clone();
                                    let serial = serial_lag.clone();
                                    tokio::spawn(async move {
                                        let _ = sessions.reset_video_for(&serial, "lag").await;
                                    });
                                }
                                for au in hub_lag.replay_access_units(&serial_lag).await {
                                    put!('session, Message::Binary(au));
                                }
                                wait_for_key = true;
                                link_send.waiting.store(true, std::sync::atomic::Ordering::Relaxed);
                                waiting_since.get_or_insert_with(std::time::Instant::now);
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                                break 'session Some(CloseReason::StreamShutDown);
                            }
                        }
                    }
                    event = events.recv() => {
                        match event {
                            Ok(ServerEvent::SessionUpdated { session })
                                if session.serial == serial_filter =>
                            {
                                match hevc_lane(hevc, &sessions_lag, &serial_lag).await {
                                    Some(next) if next != lane => enter!(next, "lane"),
                                    _ => {
                                        // Status also arrives via video hub; this covers peers that
                                        // only publish ServerEvent.
                                        let frame = if hevc { sessions_lag.enrich_video_status(&session, lane).await } else { VideoStatusFrame::from_session(&session) };
                                        put!('session, Message::Text(serde_json::to_string(&frame).unwrap_or_default().into()));
                                    }
                                }
                            }
                            Ok(_) => {}
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                                break 'session Some(CloseReason::StreamShutDown);
                            }
                        }
                    }
                }
            }
        };
        match outcome {
            Some(reason) => {
                info!(
                    serial = %serial_log,
                    code = reason.code(),
                    reason = reason.text(),
                    initiator = "agent",
                    intentional = false,
                    open_secs = connected_at.elapsed().as_secs(),
                    frames_sent = link_send.frames.load(std::sync::atomic::Ordering::Relaxed),
                    last_frame_ago_ms = link_send.ago_ms(&link_send.last_frame_ms, connected_at),
                    last_heartbeat_ago_ms = link_send.ago_ms(&link_send.last_heartbeat_ms, connected_at),
                    viewer_idle = link_send.idle.load(std::sync::atomic::Ordering::Relaxed),
                    "video websocket closed by the agent"
                );
                // Best effort: a peer that stopped reading will not take the close frame either.
                let _ = write_within(&mut sender, reason.frame(), CLOSE_WRITE_LIMIT).await;
            }
            None => debug!(serial = %serial_log, "video websocket ended: the browser went away"),
        }
    });

    // The code the browser closed with (0: it sent none, or the connection just ended).
    let browser_close = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let browser_close_set = browser_close.clone();
    let mut recv_task = tokio::spawn(async move {
        while let Some(Ok(message)) = receiver.next().await {
            last_heard_ms.store(
                connected_at.elapsed().as_millis() as u64,
                std::sync::atomic::Ordering::Relaxed,
            );
            match message {
                Message::Close(frame) => {
                    browser_close_set.store(frame.map(|f| u32::from(f.code)).unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
                    break;
                }
                Message::Text(text) => match parse_viewer_message(&text) {
                    Some(ViewerMessage::Active(active)) => {
                        let _ = viewer_tx.send(active);
                    }
                    Some(ViewerMessage::Resync) => resync.notify_one(),
                    None => {}
                },
                _ => {}
            }
        }
    });

    let _guards = (AbortOnDrop::new(&send_task), AbortOnDrop::new(&recv_task));
    tokio::select! {
        _ = &mut send_task => recv_task.abort(),
        _ = &mut recv_task => send_task.abort(),
    }
    info!(
        %serial,
        browser_close_code = browser_close.load(std::sync::atomic::Ordering::Relaxed),
        open_secs = connected_at.elapsed().as_secs(),
        frames_sent = link.frames.load(std::sync::atomic::Ordering::Relaxed),
        last_frame_ago_ms = link.ago_ms(&link.last_frame_ms, connected_at),
        last_heartbeat_ago_ms = link.ago_ms(&link.last_heartbeat_ms, connected_at),
        viewer_idle = link.idle.load(std::sync::atomic::Ordering::Relaxed),
        "video websocket disconnected (session left running)"
    );
}

pub(super) async fn handle_audio_socket(socket: WebSocket, state: AppState, serial: String) {
    let (mut sender, receiver) = socket.split();
    let serial = match state.resolve_serial(&serial).await {
        Ok(serial) => serial,
        Err(e) => {
            let frame = state.inner.sessions.audio_status(&serial).await;
            let mut frame = frame;
            frame.stream = adboard_protocol::StreamState::Error;
            frame.note = e;
            let _ = send_json(&mut sender, &frame).await;
            return;
        }
    };

    if let Some(host_id) = state.remote_owner(&serial).await {
        match state.remote_http_base(&host_id).await {
            Some(base) => {
                info!(%serial, %host_id, "proxying audio WS to agent");
                proxy_remote_stream(sender, receiver, &base, &serial, "audio", state.api_token())
                    .await;
            }
            None => {
                let mut frame = state.inner.sessions.audio_status(&serial).await;
                frame.stream = adboard_protocol::StreamState::Error;
                frame.note =
                    format!("agent {host_id} did not advertise http_base — cannot proxy audio");
                let _ = send_json(&mut sender, &frame).await;
            }
        }
        return;
    }

    let frame = state.inner.sessions.audio_status(&serial).await;
    if send_json(&mut sender, &frame).await.is_err() {
        return;
    }
    let hub = state.inner.sessions.audio_hub();
    let (mut audio_rx, _) = hub.subscribe(&serial).await;
    let mut send_task = tokio::spawn(async move {
        let mut keepalive = ws_keepalive();
        loop {
            let received = tokio::select! {
                received = audio_rx.recv() => received,
                _ = keepalive.tick() => {
                    if sender.send(ws_ping()).await.is_err() {
                        break;
                    }
                    continue;
                }
            };
            match received {
                Ok(crate::audio::AudioFrame::Status(frame)) => {
                    if send_json(&mut sender, &frame).await.is_err() {
                        break;
                    }
                }
                Ok(crate::audio::AudioFrame::Packet(bytes)) => {
                    if sender.send(Message::Binary(bytes.into())).await.is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    let mut recv_task = tokio::spawn(async move {
        let mut receiver = receiver;
        while let Some(Ok(msg)) = receiver.next().await {
            if matches!(msg, Message::Close(_)) {
                break;
            }
        }
    });
    let _guards = (AbortOnDrop::new(&send_task), AbortOnDrop::new(&recv_task));
    tokio::select! {
        _ = &mut send_task => recv_task.abort(),
        _ = &mut recv_task => send_task.abort(),
    }
    info!(%serial, "audio websocket disconnected");
}

/// Relay an agent device websocket (video or audio) to the browser.
/// The lane a page that can decode HEVC belongs on, or `None` when there is nothing to decide.
async fn hevc_lane(hevc: bool, sessions: &Arc<crate::session::SessionManager>, serial: &str) -> Option<Lane> {
    if hevc {
        sessions.video_lane(serial).await
    } else {
        None
    }
}

/// Ask the phone for a keyframe without waiting for the answer. Whether an iPhone follows it is up to the phone.
fn ask_keyframe(sessions: &Arc<crate::session::SessionManager>, serial: &str, reason: &'static str) {
    let (sessions, serial) = (sessions.clone(), serial.to_string());
    tokio::spawn(async move {
        let _ = sessions.reset_video_for(&serial, reason).await;
    });
}

pub(super) async fn proxy_remote_stream(
    mut client_out: futures_util::stream::SplitSink<WebSocket, Message>,
    mut client_in: futures_util::stream::SplitStream<WebSocket>,
    agent_http_base: &str,
    serial: &str,
    channel: &str,
    token: &str,
) {
    let ws_url = http_to_ws_device_url(agent_http_base, serial, channel);
    // Agents share ADBOARD_TOKEN with the controller; send it as a header.
    // A host that is gone or unreachable must not hold the browser's socket for the OS's own timeout.
    let connected = match crate::mesh_client::ws_request_with_token(&ws_url, token) {
        Ok(request) => {
            match tokio::time::timeout(PROXY_CONNECT_TIMEOUT, tokio_tungstenite::connect_async(request)).await {
                Ok(result) => result.map_err(|e| e.to_string()),
                Err(_) => Err(format!("no answer within {} s", PROXY_CONNECT_TIMEOUT.as_secs())),
            }
        }
        Err(e) => Err(e.to_string()),
    };
    let (agent_ws, _) = match connected {
        Ok(pair) => pair,
        Err(e) => {
            warn!(%serial, %channel, error = %e, "video proxy: could not open the agent's socket");
            let frame = VideoStatusFrame {
                serial: serial.into(),
                stream: adboard_protocol::StreamState::Error,
                note: format!("video proxy connect failed: {e}"),
                backend: "stub".into(),
                codec: None,
                codec_string: None,
                width: None,
                height: None,
                framing: None,
            };
            let _ = send_json(&mut client_out, &frame).await;
            let _ = write_within(&mut client_out, CloseReason::AgentUnreachable.frame(), CLOSE_WRITE_LIMIT).await;
            return;
        }
    };

    let (mut agent_out, mut agent_in) = agent_ws.split();
    let serial_log = serial.to_string();
    let channel_log = channel.to_string();
    // Listed for the video diagnostics snapshot: what this relay forwarded, and when.
    let relay = Arc::new(LinkStats::default());
    let relay_opened = std::time::Instant::now();
    let _diag = channel.starts_with("video").then(|| super::video_diag::register(serial, "proxy", Some(agent_http_base.to_string()), relay.clone(), relay_opened));
    let relay_count = relay.clone();

    let mut to_client = tokio::spawn(async move {
        // Why the agent's side ended: it said so (a close frame), the stream failed, or it just ended.
        let mut ended = String::from("the agent's socket ended");
        let mut browser_gone = false;
        while let Some(next) = agent_in.next().await {
            let msg = match next {
                Ok(msg) => msg,
                Err(e) => {
                    ended = format!("the agent's socket failed: {e}");
                    break;
                }
            };
            let mapped = match msg {
                tokio_tungstenite::tungstenite::Message::Text(t) => {
                    relay_count.note_heartbeat(relay_opened);
                    Message::Text(t.as_str().to_string().into())
                }
                tokio_tungstenite::tungstenite::Message::Binary(b) => {
                    relay_count.note_frame(relay_opened);
                    Message::Binary(b.to_vec().into())
                }
                tokio_tungstenite::tungstenite::Message::Ping(p) => {
                    Message::Ping(p.to_vec().into())
                }
                tokio_tungstenite::tungstenite::Message::Pong(p) => {
                    Message::Pong(p.to_vec().into())
                }
                tokio_tungstenite::tungstenite::Message::Close(frame) => {
                    ended = match frame {
                        Some(f) => format!("the agent closed its socket ({} {})", u16::from(f.code), f.reason),
                        None => "the agent closed its socket".into(),
                    };
                    break;
                }
                tokio_tungstenite::tungstenite::Message::Frame(_) => continue,
            };
            // A browser that stopped reading must not hold the agent's stream open for the OS's sake.
            if write_within(&mut client_out, mapped, SEND_TIMEOUT).await.is_err() {
                browser_gone = true;
                break;
            }
        }
        if browser_gone {
            debug!(serial = %serial_log, channel = %channel_log, "video proxy: the browser stopped reading");
        } else {
            info!(serial = %serial_log, channel = %channel_log, %ended, "video proxy: the agent link ended");
            // Tell the browser which side failed: the agent, not this controller or the phone.
            let _ = write_within(&mut client_out, CloseReason::AgentLinkLost.frame(), CLOSE_WRITE_LIMIT).await;
        }
    });

    let mut to_agent = tokio::spawn(async move {
        while let Some(Ok(msg)) = client_in.next().await {
            let mapped = match msg {
                Message::Text(t) => {
                    tokio_tungstenite::tungstenite::Message::Text(t.as_str().into())
                }
                Message::Binary(b) => {
                    tokio_tungstenite::tungstenite::Message::Binary(b.to_vec().into())
                }
                Message::Ping(p) => {
                    tokio_tungstenite::tungstenite::Message::Ping(p.to_vec().into())
                }
                Message::Pong(p) => {
                    tokio_tungstenite::tungstenite::Message::Pong(p.to_vec().into())
                }
                Message::Close(_) => break,
            };
            if agent_out.send(mapped).await.is_err() {
                break;
            }
        }
    });

    let _guards = (AbortOnDrop::new(&to_client), AbortOnDrop::new(&to_agent));
    tokio::select! {
        _ = &mut to_client => to_agent.abort(),
        _ = &mut to_agent => to_client.abort(),
    }
}

pub(crate) fn http_to_ws_device_url(http_base: &str, serial: &str, channel: &str) -> String {
    let base = http_base.trim_end_matches('/');
    let ws = if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if base.starts_with("ws://") || base.starts_with("wss://") {
        base.to_string()
    } else {
        format!("ws://{base}")
    };
    // Escaped: a virtual display's key has a `#`, which would end the address there.
    format!("{ws}/ws/devices/{}/{channel}", percent_encode(serial))
}

pub(super) async fn send_json<T: serde::Serialize>(
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    value: &T,
) -> Result<(), ()> {
    let text = serde_json::to_string(value).map_err(|_| ())?;
    sender
        .send(Message::Text(text.into()))
        .await
        .map_err(|_| ())
}
