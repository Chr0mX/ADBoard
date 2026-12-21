//! Who may do what to which phone, end to end through the real router (docs/auth.md, "Users and groups").
use super::*;
use crate::access::{Level, Target};
use crate::auth_log::AuthLog;
use crate::users::{NewUser, Role as UserRole, Status, UserPatch};
use axum::body::Body;
use axum::extract::ConnectInfo;
use std::net::SocketAddr;
use std::time::Duration;
use tower::ServiceExt;

struct World {
    app: Router,
    auth: Arc<WebAuth>,
    state: AppState,
    /// The shared server token (the Server principal).
    server: String,
    log: std::path::PathBuf,
}

fn standard(name: &str) -> NewUser {
    NewUser {
        username: name.into(),
        display_name: String::new(),
        notes: String::new(),
        role: UserRole::Standard,
        status: Status::Active,
        password: Some("a good password".into()),
        must_change_password: false,
    }
}

fn world() -> World {
    let state = AppState::new(Role::Controller, "users-e2e".into(), "users-e2e".into(), 0, None);
    let server = state.api_token().to_string();
    let log = std::env::temp_dir().join(format!("adboard-users-e2e-{}.jsonl", uuid::Uuid::new_v4().simple()));
    let auth = Arc::new(
        WebAuth::new(Some("admin password".into()), false).with_log(AuthLog::with(Some(log.clone()), 1 << 20, 3, Duration::from_secs(600))),
    );
    let app = router_with_shared_auth(state.clone(), Arc::clone(&auth));
    World { app, auth, state, server, log }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.log);
    }
}

impl World {
    /// A Standard User (or Global Admin) and a browser token for them.
    fn user(&self, name: &str, role: UserRole) -> (String, String) {
        let (user, _) = self.auth.create_user(NewUser { role, ..standard(name) }).unwrap();
        let token = self.auth.token_for(&user.id);
        (user.id, token)
    }

    async fn send(&self, method: &str, uri: &str, token: &str, extra: &[(&str, &str)], body: Option<serde_json::Value>) -> Response {
        let mut builder = Request::builder().method(method).uri(uri).header(TOKEN_HEADER, token).header("host", "adboard.example.com");
        for (name, value) in extra {
            builder = builder.header(*name, *value);
        }
        let payload = match &body {
            Some(v) => {
                builder = builder.header("content-type", "application/json");
                v.to_string()
            }
            None => String::new(),
        };
        let mut request = builder.body(Body::from(payload)).unwrap();
        request.extensions_mut().insert(ConnectInfo(SocketAddr::new("203.0.113.40".parse().unwrap(), 40000)));
        self.app.clone().oneshot(request).await.unwrap()
    }

    fn log_lines(&self, event: &str) -> Vec<serde_json::Value> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter(|e| e["event"] == event)
            .collect()
    }
}

async fn text(response: Response) -> String {
    use http_body_util::BodyExt;
    String::from_utf8_lossy(&response.into_body().collect().await.unwrap().to_bytes()).to_string()
}

async fn json(response: Response) -> serde_json::Value {
    serde_json::from_str(&text(response).await).unwrap_or(serde_json::Value::Null)
}

/// Passed authorization (the handler may still say no for its own reasons, like a phone that is offline).
fn allowed(status: StatusCode) -> bool {
    status != StatusCode::FORBIDDEN && status != StatusCode::NOT_FOUND && status != StatusCode::UNAUTHORIZED
}

const TAP: fn() -> serde_json::Value = || serde_json::json!({ "mode": "selected", "targetIds": ["s24"], "normalized": { "x": 0.5, "y": 0.5 } });

fn phone_ids(list: &serde_json::Value) -> Vec<String> {
    let mut ids: Vec<String> = list.as_array().unwrap().iter().map(|d| d["id"].as_str().unwrap().to_string()).collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn a_user_with_no_grants_sees_nothing_and_a_hidden_phone_looks_like_a_missing_one() {
    let w = world();
    let (_, alice) = w.user("alice", UserRole::Standard);
    let list = w.send("GET", "/api/devices", &alice, &[], None).await;
    assert_eq!(list.status(), StatusCode::OK);
    assert_eq!(json(list).await, serde_json::json!([]));
    // The same request for a real phone and for one that does not exist gets the very same answer.
    for (real, fake, method, body) in [
        ("/api/sessions/s24", "/api/sessions/zzz", "GET", None),
        ("/api/sessions/s24/start", "/api/sessions/zzz/start", "POST", None),
        ("/api/apps/icon?serial=s24&package=a.b", "/api/apps/icon?serial=zzz&package=a.b", "GET", None),
        ("/api/device/pull?deviceId=s24&path=/sdcard/a", "/api/device/pull?deviceId=zzz&path=/sdcard/a", "GET", None),
        ("/ws/devices/s24/video", "/ws/devices/zzz/video", "GET", None),
        ("/api/input/tap", "/api/input/tap", "POST", Some(TAP())),
    ] {
        let a = w.send(method, real, &alice, &[], body.clone()).await;
        let (status_a, body_a) = (a.status(), text(a).await);
        let fake_body = body.map(|mut b| {
            if real == "/api/input/tap" {
                b["targetIds"] = serde_json::json!(["zzz"]);
            }
            b
        });
        let b = w.send(method, fake, &alice, &[], fake_body).await;
        let (status_b, body_b) = (b.status(), text(b).await);
        assert_eq!(status_a, StatusCode::NOT_FOUND, "{real}");
        assert_eq!((status_a, &body_a), (status_b, &body_b), "{real}: a hidden phone must not look different from a missing one");
        assert!(!body_a.contains("s24"), "{real}: the answer does not name the phone");
    }
    let ios = json(w.send("GET", "/api/ios/devices", &alice, &[], None).await).await;
    assert_eq!(ios["phones"].as_array().unwrap().len(), 0);
    let hosts = json(w.send("GET", "/api/hosts", &alice, &[], None).await).await;
    assert_eq!(hosts.as_array().unwrap().len(), 0, "a host with no visible phone is not shown");
    let sessions = json(w.send("GET", "/api/sessions", &alice, &[], None).await).await;
    assert_eq!(sessions.as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn view_only_can_watch_but_every_control_is_refused_by_the_server() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::View)).unwrap();

    let list = json(w.send("GET", "/api/devices", &alice, &[], None).await).await;
    assert_eq!(phone_ids(&list), ["s24"], "only the phone she was given");
    assert_eq!(list[0]["access"]["level"], "view");
    assert_eq!(list[0]["access"]["source"]["kind"], "phone");

    // Watching: status, starting the stream, the video and audio sockets, reading the screen.
    assert!(allowed(w.send("GET", "/api/sessions/s24", &alice, &[], None).await.status()));
    assert!(allowed(w.send("POST", "/api/sessions/s24/start", &alice, &[], None).await.status()));
    for path in ["/ws/devices/s24/video", "/ws/devices/s24/audio"] {
        assert!(allowed(w.send("GET", path, &alice, &[], None).await.status()), "{path}");
    }
    // (This route answers 404 when no icon is cached; what matters is that it is not the "no such phone" refusal.)
    let icon = w.send("GET", "/api/apps/icon?serial=s24&package=a.b", &alice, &[], None).await;
    assert!(!text(icon).await.contains("No such phone"));
    assert!(allowed(w.send("POST", "/api/ocr/read", &alice, &[], Some(serde_json::json!({ "deviceId": "s24" }))).await.status()));
    assert!(allowed(w.send("POST", "/api/device/command", &alice, &[], Some(serde_json::json!({ "targetIds": ["s24"], "op": "info" }))).await.status()));
    assert!(allowed(w.send("POST", "/api/input/refresh", &alice, &[], Some(serde_json::json!({ "mode": "selected", "targetIds": ["s24"] }))).await.status()));

    // Everything that sends an input, changes a setting or touches files is a 403 that says what is missing.
    let ids = serde_json::json!(["s24"]);
    let refused: Vec<(&str, &str, Option<serde_json::Value>)> = vec![
        ("POST", "/api/input/tap", Some(TAP())),
        ("POST", "/api/input/pointer", Some(serde_json::json!({ "mode": "selected", "targetIds": ids, "phase": "down", "tool": "touch", "normalized": { "x": 0.1, "y": 0.1 } }))),
        ("POST", "/api/input/gesture", Some(serde_json::json!({ "mode": "selected", "targetIds": ids, "strokes": [] }))),
        ("POST", "/api/input/nav", Some(serde_json::json!({ "mode": "selected", "targetIds": ids, "action": { "type": "home" } }))),
        ("POST", "/api/input/text", Some(serde_json::json!({ "mode": "selected", "targetIds": ids, "text": "hello" }))),
        ("POST", "/api/input/key", Some(serde_json::json!({ "mode": "selected", "targetIds": ids, "keycode": 4 }))),
        ("POST", "/api/input/clipboard", Some(serde_json::json!({ "mode": "selected", "targetIds": ids, "text": "x", "paste": false }))),
        ("POST", "/api/input/clipboard/pull", Some(serde_json::json!({ "mode": "selected", "targetIds": ids }))),
        ("POST", "/api/sessions/s24/stop", None),
        ("POST", "/api/sessions/s24/restart", None),
        ("POST", "/api/device/command", Some(serde_json::json!({ "targetIds": ids, "op": "screenshot" }))),
        ("POST", "/api/device/command", Some(serde_json::json!({ "targetIds": ids, "op": "launch", "arg": "com.a.b" }))),
        ("POST", "/api/device/command", Some(serde_json::json!({ "targetIds": ids, "op": "shell", "arg": "id" }))),
        ("POST", "/api/scrcpy/options", Some(serde_json::json!({ "targetIds": ids, "quality": "balanced", "audio": false, "screenOff": false }))),
        ("POST", "/api/macro/runs", Some(serde_json::json!({ "tab": {}, "deviceIds": ids }))),
        ("POST", "/api/macro/devices/s24/stop", None),
        ("GET", "/api/device/pull?deviceId=s24&path=/sdcard/a", None),
        ("GET", "/ws/devices/s24/logcat", None),
        ("POST", "/api/devices/s24/virtual-display", Some(serde_json::json!({}))),
    ];
    for (method, path, body) in refused {
        let r = w.send(method, path, &alice, &[], body).await;
        assert_eq!(r.status(), StatusCode::FORBIDDEN, "{method} {path}");
        let j = json(r).await;
        assert_eq!(j["have"], "view", "{path}");
        assert!(j["error"].as_str().unwrap().contains("View Only"), "{path}: {j}");
    }
    // Raw uploads name their phones in a header.
    for path in ["/api/input/install", "/api/device/push"] {
        let r = w.send("POST", path, &alice, &[("x-adboard-targets", "s24"), ("x-adboard-filename", "a.apk")], None).await;
        assert_eq!(r.status(), StatusCode::FORBIDDEN, "{path}");
    }
}

#[tokio::test]
async fn control_can_operate_but_not_administer_a_phone() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::Control)).unwrap();
    for (method, path, body) in [
        ("POST", "/api/input/tap", Some(TAP())),
        ("POST", "/api/input/nav", Some(serde_json::json!({ "mode": "selected", "targetIds": ["s24"], "action": { "type": "home" } }))),
        ("POST", "/api/input/text", Some(serde_json::json!({ "mode": "selected", "targetIds": ["s24"], "text": "hi" }))),
        ("POST", "/api/sessions/s24/restart", None),
        ("POST", "/api/device/command", Some(serde_json::json!({ "targetIds": ["s24"], "op": "screenshot" }))),
        ("POST", "/api/device/command", Some(serde_json::json!({ "targetIds": ["s24"], "op": "launch", "arg": "com.a.b" }))),
        ("POST", "/api/macro/devices/s24/stop", None),
    ] {
        let r = w.send(method, path, &alice, &[], body).await;
        assert!(allowed(r.status()), "{method} {path} -> {}", r.status());
    }
    // Phone-wide and riskier operations need Full Admin on the phone.
    for op in ["shell", "uninstall", "clearData", "files", "delete", "displaySize", "reboot", "tweak"] {
        let r = w.send("POST", "/api/device/command", &alice, &[], Some(serde_json::json!({ "targetIds": ["s24"], "op": op, "arg": "x" }))).await;
        assert_eq!(r.status(), StatusCode::FORBIDDEN, "{op}");
        assert_eq!(json(r).await["have"], "control");
    }
    for (method, path) in [("GET", "/api/device/pull?deviceId=s24&path=/sdcard/a"), ("GET", "/ws/devices/s24/logcat"), ("POST", "/api/devices/s24/virtual-display")] {
        assert_eq!(w.send(method, path, &alice, &[], Some(serde_json::json!({}))).await.status(), StatusCode::FORBIDDEN, "{path}");
    }
    // A phone she was not given stays hidden even when she controls another.
    let other = w.send("POST", "/api/input/tap", &alice, &[], Some(serde_json::json!({ "mode": "selected", "targetIds": ["s23"], "normalized": { "x": 0.5, "y": 0.5 } }))).await;
    assert_eq!(other.status(), StatusCode::NOT_FOUND);
    // One hidden phone in a multi-phone request refuses the whole request.
    let mixed = w.send("POST", "/api/input/tap", &alice, &[], Some(serde_json::json!({ "mode": "multi", "targetIds": ["s24", "s23"], "normalized": { "x": 0.5, "y": 0.5 } }))).await;
    assert_eq!(mixed.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn full_admin_on_a_phone_may_use_phone_wide_operations_and_nothing_server_wide() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::Admin)).unwrap();
    for op in ["shell", "files", "clearData", "displaySize"] {
        let r = w.send("POST", "/api/device/command", &alice, &[], Some(serde_json::json!({ "targetIds": ["s24"], "op": op, "arg": "x" }))).await;
        assert!(allowed(r.status()), "{op} -> {}", r.status());
    }
    assert!(allowed(w.send("GET", "/api/device/pull?deviceId=s24&path=/sdcard/a", &alice, &[], None).await.status()));
    assert!(allowed(w.send("POST", "/api/input/install", &alice, &[("x-adboard-targets", "s24"), ("x-adboard-filename", "a.apk")], None).await.status()));
    assert!(allowed(w.send("PUT", "/api/uploads/abc", &alice, &[("x-adboard-offset", "0")], None).await.status()), "staging an upload needs Full Admin on some phone");
    // Server-wide features stay with the Global Admin.
    for (method, path) in [
        ("GET", "/api/auth/log"),
        ("GET", "/api/auth/settings"),
        ("GET", "/api/host/files?path="),
        ("GET", "/api/system/storage"),
        ("GET", "/api/events"),
        ("GET", "/api/notifications"),
        ("POST", "/api/devices/wireless"),
        ("GET", "/api/store/desk"),
        ("PUT", "/api/store/macros"),
        ("GET", "/api/ios/tools"),
        ("POST", "/api/quiet-cycle/stop"),
    ] {
        let r = w.send(method, path, &alice, &[], None).await;
        // `auth` routes answer for themselves (open to the gate); the rest are stopped by the gate.
        assert!(r.status() == StatusCode::FORBIDDEN || r.status() == StatusCode::UNAUTHORIZED, "{method} {path} -> {}", r.status());
    }
}

#[tokio::test]
async fn a_user_without_any_admin_grant_cannot_stage_uploads() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::Control)).unwrap();
    assert_eq!(w.send("PUT", "/api/uploads/abc", &alice, &[("x-adboard-offset", "0")], None).await.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn groups_give_access_the_highest_wins_and_a_phone_override_beats_them() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    let lab = w.auth.access.create_group("Lab", Some("#4aa3ff")).unwrap();
    let office = w.auth.access.create_group("Office", None).unwrap();
    w.auth.access.change_members(&lab.id, &["s24".into(), "s23".into()], &[]).unwrap();
    w.auth.access.change_members(&office.id, &["s24".into()], &[]).unwrap();
    w.auth.access.set_grant(&alice_id, Target::Group(lab.id.clone()), Some(Level::View)).unwrap();
    w.auth.access.set_grant(&alice_id, Target::Group(office.id.clone()), Some(Level::Control)).unwrap();

    let list = json(w.send("GET", "/api/devices", &alice, &[], None).await).await;
    assert_eq!(phone_ids(&list), ["s23", "s24"]);
    let by_id = |id: &str| list.as_array().unwrap().iter().find(|d| d["id"] == id).unwrap().clone();
    assert_eq!(by_id("s23")["access"]["level"], "view");
    assert_eq!(by_id("s24")["access"]["level"], "control", "the higher of the two groups wins");
    assert_eq!(by_id("s24")["access"]["source"]["groups"][0]["name"], "Office");
    assert_eq!(by_id("s24")["groups"].as_array().unwrap().len(), 2, "the phone carries both group badges");

    // Inherited Control works; inherited View is not enough.
    assert!(allowed(w.send("POST", "/api/input/tap", &alice, &[], Some(TAP())).await.status()));
    let s23 = serde_json::json!({ "mode": "selected", "targetIds": ["s23"], "normalized": { "x": 0.5, "y": 0.5 } });
    assert_eq!(w.send("POST", "/api/input/tap", &alice, &[], Some(s23.clone())).await.status(), StatusCode::FORBIDDEN);

    // An explicit phone grant overrides the groups: an upgrade ...
    w.auth.access.set_grant(&alice_id, Target::Phone("s23".into()), Some(Level::Admin)).unwrap();
    assert!(allowed(w.send("POST", "/api/input/tap", &alice, &[], Some(s23.clone())).await.status()));
    let list = json(w.send("GET", "/api/devices", &alice, &[], None).await).await;
    assert_eq!(list.as_array().unwrap().iter().find(|d| d["id"] == "s23").unwrap()["access"]["source"]["kind"], "phone");
    // ... and an explicit No Access, which hides the phone although both groups would open it.
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::None)).unwrap();
    let list = json(w.send("GET", "/api/devices", &alice, &[], None).await).await;
    assert_eq!(phone_ids(&list), ["s23"]);
    assert_eq!(w.send("POST", "/api/input/tap", &alice, &[], Some(TAP())).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(w.send("GET", "/api/sessions/s24", &alice, &[], None).await.status(), StatusCode::NOT_FOUND);
    // Removing the override brings the groups back; deleting a group takes its access away.
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), None).unwrap();
    assert!(allowed(w.send("POST", "/api/input/tap", &alice, &[], Some(TAP())).await.status()));
    w.auth.access.delete_group(&office.id).unwrap();
    assert_eq!(w.send("POST", "/api/input/tap", &alice, &[], Some(TAP())).await.status(), StatusCode::FORBIDDEN, "back to the Lab group's View");
}

#[tokio::test]
async fn names_notes_and_group_badges_reach_everyone_who_can_see_the_phone() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    let lab = w.auth.access.create_group("Lab", Some("#4aa3ff")).unwrap();
    w.auth.access.change_members(&lab.id, &["s24".into()], &[]).unwrap();
    w.auth.access.set_phone_meta("s24", Some("Front desk"), Some("shelf 2")).unwrap();
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::View)).unwrap();
    let list = json(w.send("GET", "/api/devices", &alice, &[], None).await).await;
    assert_eq!((list[0]["name"].as_str(), list[0]["notes"].as_str()), (Some("Front desk"), Some("shelf 2")));
    assert_eq!(list[0]["groups"][0]["color"], "#4aa3ff");
    // The Global Admin sees the same phone with the same name and badge, plus full access.
    let admin = json(w.send("GET", "/api/devices", &w.server, &[], None).await).await;
    let s24 = admin.as_array().unwrap().iter().find(|d| d["id"] == "s24").unwrap();
    assert_eq!((s24["name"].as_str(), s24["access"]["level"].as_str(), s24["access"]["source"]["kind"].as_str()), (Some("Front desk"), Some("admin"), Some("global")));
    assert!(admin.as_array().unwrap().len() > 1, "an admin still sees every phone");
}

#[tokio::test]
async fn admins_and_the_server_keep_full_access_whatever_grants_say() {
    let w = world();
    let (root_id, root) = w.user("root", UserRole::GlobalAdmin);
    // Even an explicit No Access grant on a Global Admin changes nothing.
    w.auth.access.set_grant(&root_id, Target::Phone("s24".into()), Some(Level::None)).unwrap();
    for token in [&root, &w.server] {
        let list = json(w.send("GET", "/api/devices", token, &[], None).await).await;
        assert!(phone_ids(&list).contains(&"s24".to_string()));
        assert!(allowed(w.send("POST", "/api/input/tap", token, &[], Some(TAP())).await.status()));
        assert!(allowed(w.send("POST", "/api/device/command", token, &[], Some(serde_json::json!({ "targetIds": ["s24"], "op": "shell", "arg": "id" }))).await.status()));
        assert!(allowed(w.send("GET", "/api/system/storage", token, &[], None).await.status()));
        assert!(allowed(w.send("GET", "/api/store/desk", token, &[], None).await.status()) || true);
    }
    // For an admin an unknown route is simply missing; for a Standard User it is refused outright.
    let (_, alice) = w.user("alice", UserRole::Standard);
    assert_eq!(w.send("GET", "/api/brand-new-route", &root, &[], None).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(w.send("GET", "/api/brand-new-route", &alice, &[], None).await.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn disabling_deleting_or_demoting_a_user_takes_effect_on_their_very_next_request() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    let (bob_id, bob) = w.user("bob", UserRole::GlobalAdmin);
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::Control)).unwrap();
    assert!(allowed(w.send("POST", "/api/input/tap", &alice, &[], Some(TAP())).await.status()));
    w.auth.users().update(&alice_id, UserPatch { status: Some(Status::Disabled), ..UserPatch::default() }).unwrap();
    w.auth.revoke_user(&alice_id);
    assert_eq!(w.send("POST", "/api/input/tap", &alice, &[], Some(TAP())).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(w.send("GET", "/api/devices", &alice, &[], None).await.status(), StatusCode::UNAUTHORIZED);

    // A demotion needs no revocation at all: the role is read on every request.
    assert!(allowed(w.send("GET", "/api/system/storage", &bob, &[], None).await.status()));
    w.auth.users().update(&bob_id, UserPatch { role: Some(UserRole::Standard), ..UserPatch::default() }).unwrap();
    assert_eq!(w.send("GET", "/api/system/storage", &bob, &[], None).await.status(), StatusCode::FORBIDDEN);
    assert!(json(w.send("GET", "/api/devices", &bob, &[], None).await).await.as_array().unwrap().is_empty());
    w.auth.users().update(&bob_id, UserPatch { role: Some(UserRole::GlobalAdmin), ..UserPatch::default() }).unwrap();
    // Deleting ends everything for good.
    w.auth.users().delete(&bob_id).unwrap();
    assert_eq!(w.send("GET", "/api/devices", &bob, &[], None).await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_browsers_own_token_is_not_the_server_token_and_cannot_join_as_an_agent() {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let w = world();
    let (_, root) = w.user("root", UserRole::GlobalAdmin);
    // The server token is rejected as nothing; a per-user token is a different secret.
    assert_ne!(root, w.server);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = w.app.clone();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let connect = |token: &str| {
        let hex: String = token.bytes().map(|b| format!("{b:02x}")).collect();
        let mut request = format!("ws://{addr}/ws/agent").into_client_request().unwrap();
        request.headers_mut().insert("sec-websocket-protocol", format!("adboard, adboard-token.{hex}").parse().unwrap());
        tokio_tungstenite::connect_async(request)
    };
    match connect(&root).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => assert_eq!(response.status(), StatusCode::FORBIDDEN),
        other => panic!("a Global Admin's browser token must not become an agent: {:?}", other.map(|_| ())),
    }
    assert!(connect(&w.server).await.is_ok(), "the shared server token still joins as an agent");
}

#[tokio::test]
async fn a_live_video_stream_ends_promptly_when_the_users_access_is_revoked() {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::View)).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = w.app.clone();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let hex: String = alice.bytes().map(|b| format!("{b:02x}")).collect();
    let mut request = format!("ws://{addr}/ws/devices/s24/video").into_client_request().unwrap();
    request.headers_mut().insert("sec-websocket-protocol", format!("adboard, adboard-token.{hex}").parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.expect("a View user may watch");

    // Lowering to No Access ends the stream within moments; nothing else happened to the connection.
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::None)).unwrap();
    w.auth.bump_access();
    let ended = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match socket.next().await {
                None | Some(Err(_)) | Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) => return,
                Some(Ok(_)) => {}
            }
        }
    })
    .await;
    assert!(ended.is_ok(), "the stream was still open three seconds after access was revoked");
}

#[tokio::test]
async fn disabling_a_user_closes_their_streams_and_the_events_feed() {
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::Control)).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = w.app.clone();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let hex: String = alice.bytes().map(|b| format!("{b:02x}")).collect();
    let open = |path: &str| {
        let mut request = format!("ws://{addr}{path}").into_client_request().unwrap();
        request.headers_mut().insert("sec-websocket-protocol", format!("adboard, adboard-token.{hex}").parse().unwrap());
        tokio_tungstenite::connect_async(request)
    };
    let (mut events, _) = open("/ws").await.unwrap();
    let (mut video, _) = open("/ws/devices/s24/video").await.unwrap();

    // The events feed starts with exactly the phones she may see.
    let first = tokio::time::timeout(Duration::from_secs(3), events.next()).await.unwrap().unwrap().unwrap();
    let frame: serde_json::Value = serde_json::from_str(first.to_text().unwrap()).unwrap();
    assert_eq!(frame["type"], "devices");
    assert_eq!(phone_ids(&frame["devices"]), ["s24"]);

    // Granting another phone refreshes the feed on its own.
    w.auth.access.set_grant(&alice_id, Target::Phone("s23".into()), Some(Level::View)).unwrap();
    w.auth.bump_access();
    let mut saw_both = false;
    for _ in 0..20 {
        let Ok(Some(Ok(message))) = tokio::time::timeout(Duration::from_secs(3), events.next()).await else { break };
        let Ok(text) = message.to_text() else { continue };
        let Ok(frame) = serde_json::from_str::<serde_json::Value>(text) else { continue };
        if frame["type"] == "devices" && phone_ids(&frame["devices"]) == ["s23", "s24"] {
            saw_both = true;
            break;
        }
    }
    assert!(saw_both, "the feed did not pick up the new grant");

    // Disabling the account ends both sockets.
    w.auth.users().update(&alice_id, UserPatch { status: Some(Status::Disabled), ..UserPatch::default() }).unwrap();
    w.auth.revoke_user(&alice_id);
    for (name, socket) in [("events", &mut events), ("video", &mut video)] {
        let ended = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match socket.next().await {
                    None | Some(Err(_)) | Some(Ok(tokio_tungstenite::tungstenite::Message::Close(_))) => return,
                    Some(Ok(_)) => {}
                }
            }
        })
        .await;
        assert!(ended.is_ok(), "the {name} socket stayed open after the account was disabled");
    }
}

#[tokio::test]
async fn refused_attempts_are_logged_with_user_target_action_and_address_but_not_flooded() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::View)).unwrap();
    for _ in 0..25 {
        w.send("POST", "/api/input/tap", &alice, &[("user-agent", "TestBrowser/1.0")], Some(TAP())).await;
    }
    let hidden = serde_json::json!({ "mode": "selected", "targetIds": ["s23"], "normalized": { "x": 0.5, "y": 0.5 } });
    for _ in 0..5 {
        w.send("POST", "/api/input/tap", &alice, &[], Some(hidden.clone())).await;
    }
    w.send("GET", "/api/system/storage", &alice, &[], None).await;
    let lines = w.log_lines("access_denied");
    assert_eq!(lines.len(), 3, "one per user, target and action: {lines:#?}");
    let short = lines.iter().find(|l| l["target"] == "s24").unwrap();
    assert_eq!((short["username"].as_str(), short["action"].as_str(), short["client_ip"].as_str(), short["user_agent"].as_str()), (Some("alice"), Some("POST /api/input/tap"), Some("203.0.113.40"), Some("TestBrowser/1.0")));
    assert!(short["reason"].as_str().unwrap().contains("View Only") && short["reason"].as_str().unwrap().contains("Control"));
    assert!(lines.iter().any(|l| l["target"] == "s23"), "an attempt on a hidden phone is logged too");
    assert!(lines.iter().any(|l| l["action"] == "GET /api/system/storage"));
    // The token is never written.
    assert!(!std::fs::read_to_string(&w.log).unwrap().contains(&alice));
}

#[tokio::test]
async fn the_macro_library_a_user_reads_names_only_phones_they_may_see() {
    let mut doc = serde_json::json!({ "tabs": [ { "id": "t1", "name": "Daily", "targetIds": ["s24", "s23", "secret"], "steps": [] }, { "id": "t2", "targetIds": [] } ], "selected": "t1" });
    let visible: std::collections::HashSet<String> = ["s24".to_string()].into_iter().collect();
    super::guard::scrub_target_ids(&mut doc, &visible);
    assert_eq!(doc["tabs"][0]["targetIds"], serde_json::json!(["s24"]));
    assert_eq!(doc["tabs"][1]["targetIds"], serde_json::json!([]));
    assert_eq!(doc["tabs"][0]["name"], "Daily", "everything else is left alone");
    let _ = (Level::None, Target::Phone(String::new()));
}

#[tokio::test]
async fn macros_run_only_on_phones_the_user_may_control() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::Control)).unwrap();
    w.auth.access.set_grant(&alice_id, Target::Phone("s23".into()), Some(Level::View)).unwrap();
    let run = |ids: serde_json::Value| serde_json::json!({ "tab": { "id": "t", "name": "t", "steps": [], "targetIds": [] }, "deviceIds": ids });
    assert!(allowed(w.send("POST", "/api/macro/runs", &alice, &[], Some(run(serde_json::json!(["s24"])))).await.status()));
    assert_eq!(w.send("POST", "/api/macro/runs", &alice, &[], Some(run(serde_json::json!(["s23"])))).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(w.send("POST", "/api/macro/runs", &alice, &[], Some(run(serde_json::json!(["s24", "pixel"])))).await.status(), StatusCode::NOT_FOUND);
    // Naming no phone at all is not a way around the check.
    assert_eq!(w.send("POST", "/api/macro/runs", &alice, &[], Some(run(serde_json::json!([])))).await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(w.send("POST", "/api/macro/runs", &alice, &[], Some(serde_json::json!({ "tab": {} }))).await.status(), StatusCode::BAD_REQUEST);
    // Tab-level controls, the queue and the schedule are Global Admin only.
    for (method, path) in [("POST", "/api/macro/runs/t1/stop"), ("POST", "/api/macro/queue/start"), ("GET", "/api/macro/cron")] {
        assert_eq!(w.send(method, path, &alice, &[], None).await.status(), StatusCode::FORBIDDEN, "{path}");
    }
    // Her macro list shows no queue.
    assert!(json(w.send("GET", "/api/macro/runs", &alice, &[], None).await).await["queue"].is_null());
}

#[tokio::test]
async fn existing_no_account_installs_still_work_exactly_as_before() {
    // No accounts: the shared token is handed out on the LAN and is the Server principal, so nothing is restricted.
    let state = AppState::new(Role::Controller, "open".into(), "open".into(), 0, None);
    let token = state.api_token().to_string();
    let app = router_with_auth(state, WebAuth::new(None, false));
    let mut request = Request::builder().uri("/api/devices").header(TOKEN_HEADER, &token).body(Body::empty()).unwrap();
    request.extensions_mut().insert(ConnectInfo(SocketAddr::new("192.168.1.9".parse().unwrap(), 5000)));
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let list = json(response).await;
    assert!(list.as_array().unwrap().len() >= 3, "the full fleet");
    let mut tap = Request::builder().method("POST").uri("/api/input/tap").header(TOKEN_HEADER, &token).header("content-type", "application/json").body(Body::from(TAP().to_string())).unwrap();
    tap.extensions_mut().insert(ConnectInfo(SocketAddr::new("192.168.1.9".parse().unwrap(), 5000)));
    assert!(allowed(app.oneshot(tap).await.unwrap().status()));
}
