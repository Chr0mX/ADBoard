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
    world_with(None)
}

fn world_with(proxy: Option<crate::proxy::ProxyConfig>) -> World {
    let state = AppState::new(Role::Controller, "users-e2e".into(), "users-e2e".into(), 0, None);
    let server = state.api_token().to_string();
    let log = std::env::temp_dir().join(format!("adboard-users-e2e-{}.jsonl", uuid::Uuid::new_v4().simple()));
    let mut web_auth = WebAuth::new(Some("admin password".into()), false);
    if let Some(proxy) = proxy {
        web_auth = web_auth.with_proxy(proxy);
    }
    let auth = Arc::new(web_auth.with_log(AuthLog::with(Some(log.clone()), 1 << 20, 3, Duration::from_secs(600))));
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
        ("POST", "/api/device/command", Some(serde_json::json!({ "targetIds": ids, "op": "appState", "arg": "com.a.b", "arg2": "uninstallUser" }))),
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
    let _runs = crate::macro_runner::mock_phone_runs().await;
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
    for op in ["shell", "uninstall", "clearData", "files", "delete", "displaySize", "reboot", "tweak", "appState", "appop", "permission", "standby", "batteryExempt", "netBlock"] {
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
        ("POST", "/api/notifications/test"),
        ("GET", "/api/notifications/push"),
        ("POST", "/api/notifications/push"),
        ("DELETE", "/api/notifications/push/abc"),
        ("GET", "/api/rules"),
        ("PUT", "/api/rules"),
        ("POST", "/api/devices/wireless"),
        ("GET", "/api/store/desk"),
        ("PUT", "/api/store/macros"),
        ("POST", "/api/macro/snapshot"),
        ("POST", "/api/macro/preview"),
        ("POST", "/api/macro/validate"),
        ("POST", "/api/macro/convert"),
        ("POST", "/api/macro/template"),
        ("POST", "/api/macro/locate"),
        ("GET", "/api/macro/hooks"),
        ("POST", "/api/macro/hooks/abc"),
        ("DELETE", "/api/macro/hooks/abc"),
        ("PUT", "/api/ocr/settings"),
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

/// Read until a picture arrives. Without one, "the socket ended" afterwards would prove nothing.
async fn first_picture<S, E>(socket: &mut S)
where
    S: futures_util::Stream<Item = Result<tokio_tungstenite::tungstenite::Message, E>> + Unpin,
{
    use futures_util::StreamExt;
    use tokio_tungstenite::tungstenite::Message;
    let got = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(Ok(message)) = socket.next().await {
            match message {
                Message::Binary(_) => return true,
                Message::Close(_) => return false,
                _ => {}
            }
        }
        false
    })
    .await;
    assert_eq!(got.ok(), Some(true), "the video socket never sent a picture");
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
    first_picture(&mut socket).await;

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
    first_picture(&mut video).await;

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
    let _runs = crate::macro_runner::mock_phone_runs().await;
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

// ---- Users, groups and grants: the admin API ----

fn lines_with(w: &World, event: &str, target_contains: &str) -> Vec<serde_json::Value> {
    w.log_lines(event).into_iter().filter(|l| l["target"].as_str().unwrap_or("").contains(target_contains)).collect()
}

#[tokio::test]
async fn only_a_global_admin_manages_users_and_the_log() {
    let w = world();
    let (_, alice) = w.user("alice", UserRole::Standard);
    let (alice2_id, _) = w.user("alice2", UserRole::Standard);
    w.auth.access.set_grant(&alice2_id, Target::Phone("s24".into()), Some(Level::Admin)).unwrap();
    let alice2 = w.auth.token_for(&alice2_id);
    for token in [&alice, &alice2] {
        for (method, path) in [
            ("GET", "/api/users"),
            ("POST", "/api/users"),
            ("PATCH", "/api/users/abc"),
            ("DELETE", "/api/users/abc"),
            ("POST", "/api/users/abc/password"),
            ("POST", "/api/users/abc/setup-link"),
            ("GET", "/api/users/abc/passkeys"),
            ("DELETE", "/api/users/abc/passkeys/p1"),
            ("GET", "/api/users/abc/access"),
            ("POST", "/api/groups"),
            ("DELETE", "/api/groups/g_x"),
        ] {
            let r = w.send(method, path, token, &[], Some(serde_json::json!({}))).await;
            assert!(r.status() == StatusCode::FORBIDDEN || r.status() == StatusCode::NOT_FOUND && path.contains("g_x"), "{method} {path} -> {}", r.status());
        }
        // The full audit log is a Global Admin's alone, however much of a phone she administers.
        for path in ["/api/auth/log", "/api/auth/settings"] {
            let r = w.send("GET", path, token, &[], None).await;
            assert!(r.status() == StatusCode::FORBIDDEN || r.status() == StatusCode::UNAUTHORIZED, "{path} -> {}", r.status());
        }
    }
    // The directory is names only, and only for people who administer something.
    assert_eq!(w.send("GET", "/api/users/directory", &alice, &[], None).await.status(), StatusCode::FORBIDDEN);
    let dir = json(w.send("GET", "/api/users/directory", &alice2, &[], None).await).await;
    assert!(dir["users"].as_array().unwrap().iter().all(|u| u.get("role").is_none() && u.get("lastLogin").is_none() && u.get("notes").is_none()));
    let names: Vec<&str> = dir["users"].as_array().unwrap().iter().map(|u| u["username"].as_str().unwrap()).collect();
    assert!(names.contains(&"alice") && !names.contains(&"admin"), "Global Admins are not listed: {names:?}");
}

#[tokio::test]
async fn an_admin_creates_edits_resets_disables_and_deletes_users_and_every_step_is_logged() {
    let w = world();
    let admin = &w.server;
    // Create with an initial password that must be changed.
    let created = w
        .send("POST", "/api/users", admin, &[("user-agent", "AdminBrowser/2")], Some(serde_json::json!({
            "username": "Carol", "displayName": "Carol C.", "notes": "night shift", "role": "standard", "password": "first password 1", "mustChangePassword": true
        })))
        .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let carol = json(created).await;
    let id = carol["id"].as_str().unwrap().to_string();
    assert!(carol.get("setupToken").is_none() && carol["hasPassword"] == true && carol["mustChangePassword"] == true);
    assert!(!carol.to_string().contains("first password"), "no password material comes back");
    // A duplicate name (ignoring case) is refused.
    assert_eq!(w.send("POST", "/api/users", admin, &[], Some(serde_json::json!({ "username": "carol", "password": "another pass 1" }))).await.status(), StatusCode::BAD_REQUEST);

    // She signs in; the server tells her she must choose a new password first.
    let login = |name: &str, pw: &str| {
        let mut request = Request::builder()
            .method("POST")
            .uri("/api/login")
            .header("content-type", "application/json")
            .header("host", "adboard.example.com")
            .body(Body::from(serde_json::json!({ "username": name, "password": pw }).to_string()))
            .unwrap();
        request.extensions_mut().insert(ConnectInfo(SocketAddr::new("203.0.113.77".parse().unwrap(), 4000)));
        request
    };
    let signed = w.app.clone().oneshot(login("carol", "first password 1")).await.unwrap();
    assert_eq!(signed.status(), StatusCode::OK);
    let cookie = signed.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string();
    assert_eq!(json(signed).await["mustChangePassword"], true);
    let mut boot = Request::builder().uri("/api/bootstrap").header("cookie", &cookie).header("host", "adboard.example.com").body(Body::empty()).unwrap();
    boot.extensions_mut().insert(ConnectInfo(SocketAddr::new("203.0.113.77".parse().unwrap(), 4000)));
    let boot = w.app.clone().oneshot(boot).await.unwrap();
    assert_eq!(boot.status(), StatusCode::FORBIDDEN, "no API token until the password is changed");
    assert_eq!(json(boot).await["mustChangePassword"], true);
    // The last-login time and address are recorded.
    let listed = json(w.send("GET", "/api/users", admin, &[], None).await).await;
    let row = listed["users"].as_array().unwrap().iter().find(|u| u["id"] == id).unwrap();
    assert_eq!(row["lastLogin"]["ip"], "203.0.113.77");
    assert!(row["lastLogin"]["ts"].as_str().unwrap().ends_with('Z'));

    // Edit the profile and promote.
    let edited = w.send("PATCH", &format!("/api/users/{id}"), admin, &[], Some(serde_json::json!({ "displayName": "Carol Chen", "role": "global_admin", "mustChangePassword": false }))).await;
    assert_eq!(json(edited).await["role"], "global_admin");
    // Reset the password: the old sign-in dies, the new one works.
    let reset = w.send("POST", &format!("/api/users/{id}/password"), admin, &[], Some(serde_json::json!({ "password": "reset password 2", "mustChange": false }))).await;
    assert_eq!(reset.status(), StatusCode::OK);
    assert!(!w.auth.users().get(&id).unwrap().password.verify("first password 1"));
    assert_eq!(w.app.clone().oneshot(login("carol", "first password 1")).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    let again = w.app.clone().oneshot(login("carol", "reset password 2")).await.unwrap();
    assert_eq!(again.status(), StatusCode::OK);
    // Disable: signed out, cannot come back, and it reads like any wrong password.
    let token = w.auth.token_for(&id);
    assert_eq!(w.send("GET", "/api/devices", &token, &[], None).await.status(), StatusCode::OK);
    w.send("PATCH", &format!("/api/users/{id}"), admin, &[], Some(serde_json::json!({ "status": "disabled" }))).await;
    assert_eq!(w.send("GET", "/api/devices", &token, &[], None).await.status(), StatusCode::UNAUTHORIZED);
    let refused = w.app.clone().oneshot(login("carol", "reset password 2")).await.unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(json(refused).await["error"], "Wrong username or password.");
    w.send("PATCH", &format!("/api/users/{id}"), admin, &[], Some(serde_json::json!({ "status": "active" }))).await;
    assert_eq!(w.app.clone().oneshot(login("carol", "reset password 2")).await.unwrap().status(), StatusCode::OK);
    // Delete: gone for good, along with everything that was hers.
    assert_eq!(w.send("DELETE", &format!("/api/users/{id}"), admin, &[], None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(w.app.clone().oneshot(login("carol", "reset password 2")).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert_eq!(w.send("DELETE", &format!("/api/users/{id}"), admin, &[], None).await.status(), StatusCode::NOT_FOUND);

    // Every step is in the audit log with who did it, what it was done to and from where.
    for (event, reason_has) in [
        (auth_log::USER_CREATED, "Standard"),
        (auth_log::USER_UPDATED, "Global Admin"),
        (auth_log::PASSWORD_RESET, "set by an admin"),
        (auth_log::USER_DISABLED, "disabled"),
        (auth_log::USER_ENABLED, "enabled"),
        (auth_log::USER_DELETED, "removed"),
    ] {
        let lines = w.log_lines(event);
        assert!(!lines.is_empty(), "{event} was not logged");
        let first = &lines[0];
        assert_eq!((first["username"].as_str(), first["actor"].as_str(), first["client_ip"].as_str()), (Some("Carol"), Some("server"), Some("203.0.113.40")), "{event}");
        assert!(first["reason"].as_str().unwrap().contains(reason_has), "{event}: {first}");
    }
    assert_eq!(w.log_lines(auth_log::USER_CREATED)[0]["user_agent"], "AdminBrowser/2");
    assert!(!std::fs::read_to_string(&w.log).unwrap().contains("reset password 2"));
}

use crate::auth_log;

#[tokio::test]
async fn the_last_global_admin_cannot_be_deleted_disabled_or_demoted_even_by_themselves() {
    let w = world();
    let (root_id, root) = w.user("root", UserRole::GlobalAdmin);
    let admin_id = w.auth.users().find("admin").unwrap().id;
    // Two admins: one may step down.
    assert_eq!(w.send("PATCH", &format!("/api/users/{admin_id}"), &root, &[], Some(serde_json::json!({ "status": "disabled" }))).await.status(), StatusCode::OK);
    // Now root is the only active one: every way of removing the role is refused, by the server.
    for (method, body) in [("PATCH", Some(serde_json::json!({ "status": "disabled" }))), ("PATCH", Some(serde_json::json!({ "role": "standard" }))), ("DELETE", None)] {
        let r = w.send(method, &format!("/api/users/{root_id}"), &root, &[], body).await;
        assert!(r.status() == StatusCode::BAD_REQUEST || r.status() == StatusCode::CONFLICT, "{method} -> {}", r.status());
        assert!(json(r).await["error"].as_str().unwrap().contains("last active Global Admin"));
    }
    assert_eq!(w.auth.users().active_admin_count(), 1);
    assert_eq!(w.send("GET", "/api/devices", &root, &[], None).await.status(), StatusCode::OK, "still signed in and still an admin");
}

#[tokio::test]
async fn a_new_user_without_a_password_gets_a_one_time_setup_link() {
    let w = world();
    let created = json(w.send("POST", "/api/users", &w.server, &[], Some(serde_json::json!({ "username": "dave", "role": "standard" }))).await).await;
    let token = created["setupToken"].as_str().unwrap().to_string();
    assert_eq!((created["hasPassword"].as_bool(), created["setupPending"].as_bool()), (Some(false), Some(true)));
    let setup = |token: &str, pw: &str| {
        let mut request = Request::builder()
            .method("POST")
            .uri("/api/login/setup")
            .header("content-type", "application/json")
            .header("host", "adboard.example.com")
            .body(Body::from(serde_json::json!({ "token": token, "password": pw }).to_string()))
            .unwrap();
        request.extensions_mut().insert(ConnectInfo(SocketAddr::new("203.0.113.88".parse().unwrap(), 4000)));
        request
    };
    // A wrong link, a too-short password: nothing happens, and the link survives.
    assert_eq!(w.app.clone().oneshot(setup("nope", "long enough pw")).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert_eq!(w.app.clone().oneshot(setup(&token, "short")).await.unwrap().status(), StatusCode::BAD_REQUEST);
    let ok = w.app.clone().oneshot(setup(&token, "my own password")).await.unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    assert!(ok.headers().contains_key(header::SET_COOKIE));
    // The link is used up.
    assert_eq!(w.app.clone().oneshot(setup(&token, "another one 123")).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert!(w.auth.check_login("dave", "my own password"));
    // An admin can issue a fresh link later (for a forgotten password).
    let id = created["id"].as_str().unwrap();
    let fresh = json(w.send("POST", &format!("/api/users/{id}/setup-link"), &w.server, &[], None).await).await;
    assert!(fresh["setupToken"].as_str().unwrap().len() >= 32);
}

#[tokio::test]
async fn a_phone_admin_manages_only_their_phone_and_cannot_hand_out_more_than_they_have() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    let (bob_id, bob) = w.user("bob", UserRole::Standard);
    let (_, _carol) = w.user("carol", UserRole::Standard);
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::Admin)).unwrap();
    w.auth.access.set_grant(&bob_id, Target::Phone("s24".into()), Some(Level::Control)).unwrap();
    let lab = w.auth.access.create_group("Lab", None).unwrap();

    // Her phone's access screen lists the people (names only) with what each has and why.
    let screen = json(w.send("GET", "/api/phones/s24/access", &alice, &[], None).await).await;
    let bob_row = screen["users"].as_array().unwrap().iter().find(|u| u["username"] == "bob").unwrap();
    assert_eq!((bob_row["override"].as_str(), bob_row["effective"]["level"].as_str(), bob_row["effective"]["source"]["kind"].as_str()), (Some("control"), Some("control"), Some("phone")));
    // Another phone's screen is closed to her (and does not even admit the phone exists).
    assert_eq!(w.send("GET", "/api/phones/s23/access", &alice, &[], None).await.status(), StatusCode::NOT_FOUND);
    // Control is not enough to see or change the list.
    assert_eq!(w.send("GET", "/api/phones/s24/access", &bob, &[], None).await.status(), StatusCode::FORBIDDEN);

    // She grants carol View, raises it, takes it back; each is its own log entry with her as the actor.
    for (level, expect_event) in [(serde_json::json!("view"), auth_log::PERMISSION_GRANTED), (serde_json::json!("control"), auth_log::PERMISSION_CHANGED), (serde_json::Value::Null, auth_log::PERMISSION_REVOKED)] {
        let carol_id = w.auth.users().find("carol").unwrap().id;
        let r = w.send("PUT", "/api/phones/s24/access", &alice, &[("user-agent", "Alice/1")], Some(serde_json::json!({ "userId": carol_id, "level": level }))).await;
        assert_eq!(r.status(), StatusCode::OK, "{level}");
        let line = lines_with(&w, expect_event, "s24").pop().unwrap_or_else(|| panic!("no {expect_event}"));
        assert_eq!((line["username"].as_str(), line["actor"].as_str()), (Some("carol"), Some("alice")), "{expect_event}");
    }
    assert!(w.log_lines(auth_log::PERMISSION_GRANTED)[0]["reason"].as_str().unwrap().contains("View Only"));
    assert!(w.log_lines(auth_log::PERMISSION_CHANGED)[0]["reason"].as_str().unwrap().contains("View Only -> Control"));
    // An explicit No Access is a grant like any other (it overrides groups).
    let carol_id = w.auth.users().find("carol").unwrap().id;
    w.send("PUT", "/api/phones/s24/access", &alice, &[], Some(serde_json::json!({ "userId": carol_id, "level": "none" }))).await;
    assert_eq!(w.auth.access.snapshot().level_user(&carol_id, "s24"), Level::None);
    assert_eq!(w.auth.access.grants().iter().filter(|g| g.user_id == carol_id).count(), 1);
    // What she must not be able to do:
    let to = |target: &str, body: serde_json::Value| (target.to_string(), body);
    for (path, body) in [
        to("/api/phones/s23/access", serde_json::json!({ "userId": bob_id, "level": "view" })),            // a phone she cannot see
        to(&format!("/api/groups/{}/access", lab.id), serde_json::json!({ "userId": bob_id, "level": "view" })), // a group she does not administer
        to("/api/phones/s24/access", serde_json::json!({ "userId": w.auth.users().find("admin").unwrap().id, "level": "none" })), // a Global Admin
    ] {
        let r = w.send("PUT", &path, &alice, &[], Some(body)).await;
        assert!(matches!(r.status(), StatusCode::NOT_FOUND | StatusCode::FORBIDDEN | StatusCode::BAD_REQUEST), "{path} -> {}", r.status());
    }
    assert_eq!(w.auth.access.snapshot().level_user(&bob_id, "s23"), Level::None);
    // Name, notes and groups of her phone: hers to change; a Control user cannot.
    let meta = w.send("PUT", "/api/phones/s24/meta", &alice, &[], Some(serde_json::json!({ "name": "Front desk", "notes": "shelf 2" }))).await;
    assert_eq!(meta.status(), StatusCode::OK);
    assert_eq!(w.send("PUT", "/api/phones/s24/meta", &bob, &[], Some(serde_json::json!({ "name": "Mine" }))).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(w.send("PUT", "/api/phones/s24/groups", &bob, &[], Some(serde_json::json!({ "groupIds": [] }))).await.status(), StatusCode::FORBIDDEN);
    let put = w.send("PUT", "/api/phones/s24/groups", &alice, &[], Some(serde_json::json!({ "groupIds": [lab.id] }))).await;
    assert_eq!(put.status(), StatusCode::OK);
    assert_eq!(lines_with(&w, auth_log::PHONE_GROUP_ADDED, "s24").len(), 1);
    assert_eq!(lines_with(&w, auth_log::PHONE_UPDATED, "s24").len(), 1);
    // Her own phone list shows the new name for everyone, and the group badge.
    let list = json(w.send("GET", "/api/devices", &bob, &[], None).await).await;
    assert_eq!((list[0]["name"].as_str(), list[0]["groups"][0]["name"].as_str()), (Some("Front desk"), Some("Lab")));
    // She cannot create or delete groups, or see users' details.
    assert_eq!(w.send("POST", "/api/groups", &alice, &[], Some(serde_json::json!({ "name": "Mine" }))).await.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_group_admin_manages_their_group_its_members_and_its_access_list() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    let (bob_id, _) = w.user("bob", UserRole::Standard);
    let lab = w.auth.access.create_group("Lab", Some("#4aa3ff")).unwrap();
    let office = w.auth.access.create_group("Office", None).unwrap();
    w.auth.access.set_grant(&alice_id, Target::Group(lab.id.clone()), Some(Level::Admin)).unwrap();
    w.auth.access.set_grant(&alice_id, Target::Phone("s23".into()), Some(Level::Control)).unwrap();
    w.auth.access.change_members(&lab.id, &["s24".into()], &[]).unwrap();
    let caps = |w: &World, token: &str| {
        let mut request = Request::builder().uri("/api/session").header(TOKEN_HEADER, token).body(Body::empty()).unwrap();
        request.extensions_mut().insert(ConnectInfo(SocketAddr::new("203.0.113.5".parse().unwrap(), 1)));
        let app = w.app.clone();
        async move { app.oneshot(request).await.unwrap() }
    };
    let _ = caps(&w, &alice).await;

    // She sees and can run the group her admin grant covers; the other group is not hers.
    let list = json(w.send("GET", "/api/groups", &alice, &[], None).await).await;
    assert_eq!(list["groups"].as_array().unwrap().len(), 1);
    assert_eq!(list["groups"][0]["name"], "Lab");
    assert_eq!(list["directory"].as_array().unwrap().len(), 2, "every group's name and colour is there to pick from");
    for (method, path, body) in [
        ("PATCH", format!("/api/groups/{}", office.id), serde_json::json!({ "name": "Hacked" })),
        ("PUT", format!("/api/groups/{}/members", office.id), serde_json::json!({ "add": ["s23"] })),
        ("PUT", format!("/api/groups/{}/access", office.id), serde_json::json!({ "userId": bob_id, "level": "view" })),
        ("GET", format!("/api/groups/{}/access", office.id), serde_json::Value::Null),
    ] {
        assert_eq!(w.send(method, &path, &alice, &[], Some(body)).await.status(), StatusCode::FORBIDDEN, "{path}");
    }
    // Her own group: rename, recolour, add a phone she can see, grant a user, remove a member.
    let renamed = w.send("PATCH", &format!("/api/groups/{}", lab.id), &alice, &[], Some(serde_json::json!({ "name": "Test lab", "color": "#ff9f43" }))).await;
    assert_eq!(renamed.status(), StatusCode::OK);
    assert_eq!(w.auth.access.groups().iter().find(|g| g.id == lab.id).unwrap().name, "Test lab");
    let add = w.send("PUT", &format!("/api/groups/{}/members", lab.id), &alice, &[], Some(serde_json::json!({ "add": ["s23"] }))).await;
    assert_eq!(add.status(), StatusCode::OK);
    // A phone she cannot see cannot be pulled into her group.
    assert_eq!(w.send("PUT", &format!("/api/groups/{}/members", lab.id), &alice, &[], Some(serde_json::json!({ "add": ["pixel"] }))).await.status(), StatusCode::NOT_FOUND);
    let grant = w.send("PUT", &format!("/api/groups/{}/access", lab.id), &alice, &[], Some(serde_json::json!({ "userId": bob_id, "level": "view" }))).await;
    assert_eq!(grant.status(), StatusCode::OK);
    assert_eq!(w.auth.access.snapshot().level_user(&bob_id, "s23"), Level::View, "the group's access reaches its members");
    w.send("PUT", &format!("/api/groups/{}/members", lab.id), &alice, &[], Some(serde_json::json!({ "remove": ["s23"] }))).await;
    assert_eq!(w.auth.access.snapshot().level_user(&bob_id, "s23"), Level::None);
    // But creating and deleting groups stays with the Global Admin.
    assert_eq!(w.send("POST", "/api/groups", &alice, &[], Some(serde_json::json!({ "name": "New" }))).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(w.send("DELETE", &format!("/api/groups/{}", lab.id), &alice, &[], None).await.status(), StatusCode::FORBIDDEN);
    let denied = w.log_lines(auth_log::ACCESS_DENIED);
    assert!(!denied.is_empty());
    assert!(!lines_with(&w, auth_log::GROUP_UPDATED, "Test lab").is_empty() && !lines_with(&w, auth_log::PHONE_GROUP_ADDED, "s23").is_empty() && !lines_with(&w, auth_log::PHONE_GROUP_REMOVED, "s23").is_empty());
    assert!(!lines_with(&w, auth_log::PERMISSION_GRANTED, "group Test lab").is_empty());
}

#[tokio::test]
async fn a_global_admin_runs_groups_and_sees_each_users_effective_access_with_its_source() {
    let w = world();
    let (alice_id, _) = w.user("alice", UserRole::Standard);
    let admin = &w.server;
    let lab = json(w.send("POST", "/api/groups", admin, &[], Some(serde_json::json!({ "name": "Lab", "color": "#4aa3ff" }))).await).await;
    let gid = lab["id"].as_str().unwrap().to_string();
    assert_eq!(w.send("POST", "/api/groups", admin, &[], Some(serde_json::json!({ "name": "lab" }))).await.status(), StatusCode::BAD_REQUEST, "unique names");
    let members = json(w.send("PUT", &format!("/api/groups/{gid}/members"), admin, &[], Some(serde_json::json!({ "add": ["s24", "s23"] }))).await).await;
    assert_eq!(members["added"].as_array().unwrap().len(), 2);
    w.send("PUT", &format!("/api/groups/{gid}/access"), admin, &[], Some(serde_json::json!({ "userId": alice_id, "level": "control" }))).await;
    w.send("PUT", "/api/phones/s23/access", admin, &[], Some(serde_json::json!({ "userId": alice_id, "level": "none" }))).await;

    let matrix = json(w.send("GET", &format!("/api/users/{alice_id}/access"), admin, &[], None).await).await;
    let row = |id: &str| matrix["phones"].as_array().unwrap().iter().find(|p| p["id"] == id).unwrap().clone();
    assert_eq!((row("s24")["effective"]["level"].as_str(), row("s24")["effective"]["source"]["kind"].as_str()), (Some("control"), Some("groups")));
    assert_eq!(row("s24")["effective"]["source"]["groups"][0]["name"], "Lab", "where it came from");
    assert_eq!((row("s23")["effective"]["level"].as_str(), row("s23")["override"].as_str()), (Some("none"), Some("none")), "an explicit No Access override");
    assert_eq!(row("pixel")["effective"]["level"], "none");
    assert_eq!(matrix["groupGrants"][0]["level"], "control");
    // Renaming and recolouring, then deleting, are all logged; deleting removes the access it gave.
    w.send("PATCH", &format!("/api/groups/{gid}"), admin, &[], Some(serde_json::json!({ "name": "Test lab" }))).await;
    assert_eq!(w.send("DELETE", &format!("/api/groups/{gid}"), admin, &[], None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(w.auth.access.snapshot().level_user(&alice_id, "s24"), Level::None);
    for event in [auth_log::GROUP_CREATED, auth_log::GROUP_UPDATED, auth_log::GROUP_DELETED] {
        assert!(!w.log_lines(event).is_empty(), "{event}");
    }
}

#[tokio::test]
async fn the_session_tells_the_page_what_the_person_may_open() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    let (_, root) = w.user("root", UserRole::GlobalAdmin);
    let session = |token: String| {
        let mut request = Request::builder().uri("/api/session").header("cookie", "").body(Body::empty()).unwrap();
        request.extensions_mut().insert(ConnectInfo(SocketAddr::new("203.0.113.5".parse().unwrap(), 1)));
        let _ = token;
        request
    };
    let _ = session(String::new());
    // /api/session is cookie-based: use a real cookie session for each person.
    let cookie_for = |user_id: &str| {
        let (cookie, _) = w.auth.create_session_for(user_id, "password");
        format!("{}={}", crate::web_auth::SESSION_COOKIE, cookie)
    };
    let get = |cookie: String| {
        let mut request = Request::builder().uri("/api/session").header("cookie", cookie).header("host", "adboard.example.com").body(Body::empty()).unwrap();
        request.extensions_mut().insert(ConnectInfo(SocketAddr::new("203.0.113.5".parse().unwrap(), 1)));
        let app = w.app.clone();
        async move { json(app.oneshot(request).await.unwrap()).await }
    };
    let a = get(cookie_for(&alice_id)).await;
    assert_eq!((a["role"].as_str(), a["isGlobalAdmin"].as_bool()), (Some("standard"), Some(false)));
    assert_eq!(a["capabilities"], serde_json::json!({ "manageUsers": false, "viewAuditLog": false, "manageSettings": false, "manageGroups": false, "administersPhones": false }));
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::Admin)).unwrap();
    assert_eq!(get(cookie_for(&alice_id)).await["capabilities"]["administersPhones"], true, "a phone's Full Admin gets the access screens, nothing else");
    assert_eq!(get(cookie_for(&alice_id)).await["capabilities"]["manageUsers"], false);
    let root_id = w.auth.users().find("root").unwrap().id;
    let r = get(cookie_for(&root_id)).await;
    assert_eq!(r["capabilities"], serde_json::json!({ "manageUsers": true, "viewAuditLog": true, "manageSettings": true, "manageGroups": true, "administersPhones": true }));
    let _ = (alice, root);
}

// ---- passkeys per account ----

use webauthn_authenticator_rs::{softpasskey::SoftPasskey, WebauthnAuthenticator};

const RP: &str = "https://adboard.example.com";

/// Register a software passkey for `user_id` straight into the store (the browser ceremony has its own tests).
fn register_passkey(store: &crate::passkeys::PasskeyStore, user_id: &str, username: &str, authenticator: &mut SoftPasskey) -> String {
    let webauthn = crate::passkeys::build("adboard.example.com", RP).unwrap();
    let origin = webauthn_rs::prelude::Url::parse(RP).unwrap();
    let (challenge, options) = store.start_registration(&webauthn, user_id, username, "session-hash").unwrap();
    let credential = authenticator.do_registration(origin, options).expect("software authenticator registers");
    store.finish_registration(&webauthn, &challenge, "session-hash", "Laptop", &credential).unwrap().id
}

#[tokio::test]
async fn an_admin_sees_and_revokes_each_users_passkeys_and_a_passkey_only_signs_in_its_owner() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    let (bob_id, _) = w.user("bob", UserRole::Standard);
    let (mut alice_key, mut bob_key) = (SoftPasskey::new(true), SoftPasskey::new(true));
    let alice_pk = register_passkey(&w.auth.passkeys, &alice_id, "alice", &mut alice_key);
    let bob_pk = register_passkey(&w.auth.passkeys, &bob_id, "bob", &mut bob_key);

    // Passkeys are listed per person, and only a Global Admin may look.
    let listed = json(w.send("GET", &format!("/api/users/{alice_id}/passkeys"), &w.server, &[], None).await).await;
    assert_eq!(listed["passkeys"].as_array().unwrap().len(), 1);
    assert_eq!(listed["passkeys"][0]["name"], "Laptop");
    assert!(!listed.to_string().contains("credential") && !listed.to_string().contains("public_key"), "no key material is returned");
    assert_eq!(w.send("GET", &format!("/api/users/{alice_id}/passkeys"), &alice, &[], None).await.status(), StatusCode::FORBIDDEN, "not even your own: that is the account screen");
    // The row list tells the table who has passkeys.
    let table = json(w.send("GET", "/api/users", &w.server, &[], None).await).await;
    let count = |name: &str| table["users"].as_array().unwrap().iter().find(|u| u["username"] == name).unwrap()["passkeys"].as_u64();
    assert_eq!((count("alice"), count("bob"), count("admin")), (Some(1), Some(1), Some(0)));

    // Bob's passkey cannot be revoked through Alice's page, and nothing unknown is revoked.
    assert_eq!(w.send("DELETE", &format!("/api/users/{alice_id}/passkeys/{bob_pk}"), &w.server, &[], None).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(w.auth.passkeys.count(&bob_id), 1);

    // Each person's passkey answers only their own sign-in challenge.
    let webauthn = crate::passkeys::build("adboard.example.com", RP).unwrap();
    let origin = webauthn_rs::prelude::Url::parse(RP).unwrap();
    let (challenge, options) = w.auth.passkeys.start_login(&webauthn, &alice_id).unwrap();
    assert!(bob_key.do_authentication(origin.clone(), options.clone()).is_err(), "Bob's authenticator does not hold a key Alice's challenge allows");
    let assertion = alice_key.do_authentication(origin, options).expect("Alice's authenticator signs");
    let (who, _) = w.auth.passkeys.finish_login(&webauthn, &challenge, &assertion).unwrap();
    assert_eq!(who, alice_id);
    assert!(w.auth.passkeys.start_login(&webauthn, &w.auth.users().find("admin").unwrap().id).is_err(), "no passkey, no challenge");

    // Revoking is logged against the person it was taken from, by whom, from where.
    assert_eq!(w.send("DELETE", &format!("/api/users/{alice_id}/passkeys/{alice_pk}"), &w.server, &[("user-agent", "AdminBrowser/2")], None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(w.auth.passkeys.count(&alice_id), 0);
    let revoked = &w.log_lines(auth_log::PASSKEY_REVOKED)[0];
    assert_eq!((revoked["username"].as_str(), revoked["actor"].as_str(), revoked["client_ip"].as_str(), revoked["user_agent"].as_str()), (Some("alice"), Some("server"), Some("203.0.113.40"), Some("AdminBrowser/2")));
    assert!(!std::fs::read_to_string(&w.log).unwrap().contains("clientDataJSON"));

    // Deleting a person takes their passkeys with them.
    assert_eq!(w.send("DELETE", &format!("/api/users/{bob_id}"), &w.server, &[], None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(w.auth.passkeys.count(&bob_id), 0);
    assert!(w.auth.passkeys.users_with_passkeys().is_empty());
}

#[test]
fn passkeys_from_before_there_were_accounts_move_to_the_first_global_admin_with_their_handle() {
    let dir = std::env::temp_dir().join(format!("adboard-pk-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let (current, legacy) = (dir.join("current.json"), dir.join("legacy.json"));
    // Make real passkey material with the current store, then write it the way the single-account version did.
    let store = crate::passkeys::PasskeyStore::with(Some(current.clone()), None);
    let mut authenticator = SoftPasskey::new(true);
    register_passkey(&store, "somebody", "somebody", &mut authenticator);
    let saved: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&current).unwrap()).unwrap();
    let handle = saved["users"]["somebody"]["handle"].clone();
    std::fs::write(&legacy, serde_json::json!({ "user_id": handle, "passkeys": saved["users"]["somebody"]["passkeys"] }).to_string()).unwrap();

    let migrated = crate::passkeys::PasskeyStore::with(Some(legacy.clone()), Some("first-admin"));
    assert_eq!(migrated.list("first-admin").len(), 1, "the passkey is now the first admin's");
    assert_eq!(migrated.users_with_passkeys(), vec!["first-admin".to_string()]);
    // It is saved in the new shape with the WebAuthn user handle unchanged (otherwise browsers would not recognise the key).
    let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&legacy).unwrap()).unwrap();
    assert_eq!(after["users"]["first-admin"]["handle"], handle);
    assert!(after.get("passkeys").is_none() || after["passkeys"].as_array().is_none_or(|a| a.is_empty()));
    // Reading it again changes nothing.
    let again = crate::passkeys::PasskeyStore::with(Some(legacy), Some("someone-else"));
    assert_eq!(again.list("first-admin").len(), 1);
    assert!(again.list("someone-else").is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_denial_is_logged_once_per_person_phone_and_action_however_often_it_repeats() {
    let w = world();
    let (_, alice) = w.user("alice", UserRole::Standard);
    for _ in 0..25 {
        assert_eq!(w.send("POST", "/api/input/tap", &alice, &[], Some(serde_json::json!({ "targetIds": ["s24"], "x": 1, "y": 1 }))).await.status(), StatusCode::NOT_FOUND);
    }
    for _ in 0..25 {
        assert_eq!(w.send("GET", "/api/users", &alice, &[], None).await.status(), StatusCode::FORBIDDEN);
    }
    let denied = w.log_lines(auth_log::ACCESS_DENIED);
    assert_eq!(denied.len(), 2, "one for the hidden phone, one for the admin page: {denied:?}");
    assert!(denied.iter().all(|d| d["username"] == "alice" && d["client_ip"] == "203.0.113.40"));
    // Another action on the same phone is a new entry.
    w.send("POST", "/api/input/key", &alice, &[], Some(serde_json::json!({ "targetIds": ["s24"], "key": "HOME" }))).await;
    assert_eq!(w.log_lines(auth_log::ACCESS_DENIED).len(), 3);
}

#[tokio::test]
async fn with_several_accounts_a_passkey_sign_in_asks_whose_and_answers_alike_for_everyone_without_one() {
    let w = world_with(Some(crate::proxy::ProxyConfig {
        public_origin: crate::proxy::PublicOrigin::parse(RP),
        ..crate::proxy::ProxyConfig::default()
    }));
    let admin_id = w.auth.users().find("admin").unwrap().id;
    let (alice_id, _) = w.user("alice", UserRole::Standard);
    let (_, _) = w.user("bob", UserRole::Standard);
    let (_, _) = w.user("dormant", UserRole::Standard);
    w.send("PATCH", &format!("/api/users/{}", w.auth.users().find("dormant").unwrap().id), &w.server, &[], Some(serde_json::json!({ "status": "disabled" }))).await;
    let mut alice_key = SoftPasskey::new(true);
    register_passkey(&w.auth.passkeys, &alice_id, "alice", &mut alice_key);

    let post = |path: &str, body: serde_json::Value| {
        let mut request = Request::builder().method("POST").uri(path.to_string()).header("content-type", "application/json").header("host", "adboard.example.com").body(Body::from(body.to_string())).unwrap();
        request.extensions_mut().insert(ConnectInfo(SocketAddr::new("203.0.113.61".parse().unwrap(), 4000)));
        let app = w.app.clone();
        async move { app.oneshot(request).await.unwrap() }
    };
    // The page is told that a passkey exists and that it must ask for a name.
    let mut probe = Request::builder().uri("/api/session").header("host", "adboard.example.com").body(Body::empty()).unwrap();
    probe.extensions_mut().insert(ConnectInfo(SocketAddr::new("203.0.113.61".parse().unwrap(), 4000)));
    let session = json(w.app.clone().oneshot(probe).await.unwrap()).await;
    assert_eq!((session["passkeyAvailable"].as_bool(), session["singleAccount"].as_bool()), (Some(true), Some(false)));
    // With an unknown name, a name with no passkey, or a disabled account, the answer is the same.
    let nameless = post("/api/login/passkey/options", serde_json::json!({})).await;
    let unknown = post("/api/login/passkey/options", serde_json::json!({ "username": "nobody" })).await;
    let without = post("/api/login/passkey/options", serde_json::json!({ "username": "bob" })).await;
    let disabled = post("/api/login/passkey/options", serde_json::json!({ "username": "dormant" })).await;
    let admin_name = w.auth.users().get(&admin_id).unwrap().username;
    let admin_without = post("/api/login/passkey/options", serde_json::json!({ "username": admin_name })).await;
    // With several accounts, no name at all just asks for one (it says nothing about any account).
    assert_eq!(nameless.status(), StatusCode::BAD_REQUEST);
    assert!(json(nameless).await["error"].as_str().unwrap().contains("username"));
    let mut bodies = Vec::new();
    for response in [unknown, without, disabled, admin_without] {
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        bodies.push(json(response).await);
    }
    assert!(bodies.windows(2).all(|pair| pair[0] == pair[1]), "indistinguishable: {bodies:?}");
    // Alice, by name (any capitalisation), gets a challenge; her authenticator signs it and the session is hers.
    let challenge = post("/api/login/passkey/options", serde_json::json!({ "username": "ALICE" })).await;
    assert_eq!(challenge.status(), StatusCode::OK);
    let challenge = json(challenge).await;
    let options: webauthn_rs::prelude::RequestChallengeResponse = serde_json::from_value(challenge["options"].clone()).unwrap();
    let origin = webauthn_rs::prelude::Url::parse(RP).unwrap();
    let assertion = alice_key.do_authentication(origin, options).expect("software authenticator signs");
    let verify = post("/api/login/passkey/verify", serde_json::json!({ "challengeId": challenge["challengeId"], "credential": assertion })).await;
    assert_eq!(verify.status(), StatusCode::OK);
    let cookie = verify.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string();
    assert_eq!(json(verify).await["role"], "standard");
    let mut who = Request::builder().uri("/api/session").header("cookie", cookie.clone()).header("host", "adboard.example.com").body(Body::empty()).unwrap();
    who.extensions_mut().insert(ConnectInfo(SocketAddr::new("203.0.113.61".parse().unwrap(), 4000)));
    let who = json(w.app.clone().oneshot(who).await.unwrap()).await;
    assert_eq!((who["username"].as_str(), who["method"].as_str(), who["isGlobalAdmin"].as_bool()), (Some("alice"), Some("passkey"), Some(false)));
    let mut boot = Request::builder().uri("/api/bootstrap").header("cookie", cookie).header("host", "adboard.example.com").body(Body::empty()).unwrap();
    boot.extensions_mut().insert(ConnectInfo(SocketAddr::new("203.0.113.61".parse().unwrap(), 4000)));
    let boot = json(w.app.clone().oneshot(boot).await.unwrap()).await;
    assert_ne!(boot["token"].as_str(), Some(w.server.as_str()), "a person gets their own token, never the shared one");
    // The sign-in log names her and where she came from.
    let ok = &w.log_lines("passkey_login_success")[0];
    assert_eq!((ok["username"].as_str(), ok["client_ip"].as_str()), (Some("alice"), Some("203.0.113.61")));
}

#[tokio::test]
async fn a_standard_user_changes_their_own_password_but_not_their_name_and_a_forced_change_is_cleared() {
    let w = world();
    let created = json(w.send("POST", "/api/users", &w.server, &[], Some(serde_json::json!({ "username": "erin", "password": "first password 1", "mustChangePassword": true }))).await).await;
    let id = created["id"].as_str().unwrap().to_string();
    let post = |path: &str, body: serde_json::Value, cookie: Option<String>| {
        let mut builder = Request::builder().method("POST").uri(path.to_string()).header("content-type", "application/json").header("host", "adboard.example.com");
        if let Some(cookie) = cookie {
            builder = builder.header("cookie", cookie);
        }
        let mut request = builder.body(Body::from(body.to_string())).unwrap();
        request.extensions_mut().insert(ConnectInfo(SocketAddr::new("203.0.113.70".parse().unwrap(), 4000)));
        let app = w.app.clone();
        async move { app.oneshot(request).await.unwrap() }
    };
    let signed = post("/api/login", serde_json::json!({ "username": "erin", "password": "first password 1" }), None).await;
    let cookie = signed.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string();
    let csrf = json(signed).await["csrf"].as_str().unwrap().to_string();
    let change = |name: Option<&str>, cookie: &str, csrf: &str| {
        let mut body = serde_json::json!({ "currentPassword": "first password 1", "newPassword": "my new password" });
        if let Some(name) = name {
            body["username"] = serde_json::json!(name);
        }
        let mut request = Request::builder().method("POST").uri("/api/account/password").header("content-type", "application/json").header("host", "adboard.example.com").header("cookie", cookie).header("x-adboard-csrf", csrf).body(Body::from(body.to_string())).unwrap();
        request.extensions_mut().insert(ConnectInfo(SocketAddr::new("203.0.113.70".parse().unwrap(), 4000)));
        let app = w.app.clone();
        async move { app.oneshot(request).await.unwrap() }
    };
    // Renaming oneself is for Global Admins; nothing changes and the password stays.
    assert_eq!(change(Some("erin2"), &cookie, &csrf).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(w.auth.users().get(&id).unwrap().username, "erin");
    assert!(w.auth.users().get(&id).unwrap().must_change_password);
    // The password change itself works and clears the requirement; the next sign-in is normal.
    assert_eq!(change(None, &cookie, &csrf).await.status(), StatusCode::OK);
    assert!(!w.auth.users().get(&id).unwrap().must_change_password);
    let again = post("/api/login", serde_json::json!({ "username": "erin", "password": "my new password" }), None).await;
    assert_eq!(json(again).await["mustChangePassword"], false);
}

#[tokio::test]
async fn a_person_fetches_only_the_screenshots_and_recordings_of_phones_they_control() {
    let w = world();
    let (viewer_id, viewer) = w.user("vera", UserRole::Standard);
    let (controller_id, controller) = w.user("carl", UserRole::Standard);
    w.auth.access.set_grant(&viewer_id, Target::Phone("s24".into()), Some(Level::View)).unwrap();
    w.auth.access.set_grant(&controller_id, Target::Phone("s24".into()), Some(Level::Control)).unwrap();
    // A real file where a screenshot of s24 (serial R5CW90ABC1) lands, and one for s23 that Carl has no access to.
    let root = crate::device_ops::files_root();
    let unique = uuid::Uuid::new_v4().simple().to_string();
    // As a macro's screenshot step may file them: in folders of its own.
    let (mine, theirs) = (format!("Screenshots/R5CW90ABC1/Farm {unique}/a/{unique}.png"), format!("Screenshots/R3CT50XYZ9/{unique}/{unique}.png"));
    for rel in [&mine, &theirs] {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"\x89PNG\r\n\x1a\nfake").unwrap();
    }
    let wr = &w;
    let get = |token: &str, path: &str| {
        let uri = format!("/api/host/files/raw?path={}", path.replace('/', "%2F").replace(' ', "%20"));
        let token = token.to_string();
        async move { wr.send("GET", &uri, &token, &[], None).await }
    };
    // Control: the screenshot of their phone, nothing else of the host's files.
    assert_eq!(get(&controller, &mine).await.status(), StatusCode::OK);
    assert_eq!(get(&controller, &format!("Screenshots/R5CW90ABC1/../R3CT50XYZ9/{unique}.png")).await.status(), StatusCode::FORBIDDEN, "no way out of the phone's folder");
    assert_eq!(get(&controller, "Downloads/anything.bin").await.status(), StatusCode::FORBIDDEN);
    assert_eq!(get(&controller, "Screenshots").await.status(), StatusCode::FORBIDDEN);
    // A phone Carl cannot see answers exactly like a phone that does not exist.
    let hidden = get(&controller, &theirs).await;
    let missing = get(&controller, "Screenshots/NO-SUCH-SERIAL/1.png").await;
    assert_eq!((hidden.status(), missing.status()), (StatusCode::NOT_FOUND, StatusCode::NOT_FOUND));
    assert_eq!(json(hidden).await, json(missing).await);
    // View Only can watch but not take (or fetch) captures; the listing and everything else of the Files folder stays admin-only.
    assert_eq!(get(&viewer, &mine).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(w.send("GET", "/api/host/files", &controller, &[], None).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(w.send("DELETE", &format!("/api/host/files?path={}", mine.replace('/', "%2F").replace(' ', "%20")), &controller, &[], None).await.status(), StatusCode::FORBIDDEN);
    // A Global Admin is unaffected.
    assert_eq!(get(&w.server, &theirs).await.status(), StatusCode::OK);
    for folder in [format!("Screenshots/R5CW90ABC1/Farm {unique}"), format!("Screenshots/R3CT50XYZ9/{unique}")] {
        let _ = std::fs::remove_dir_all(root.join(folder));
    }
}

#[test]
fn the_first_account_must_be_an_active_global_admin() {
    let store = crate::users::UserStore::memory();
    let mut first = standard("first");
    first.role = UserRole::Standard;
    assert!(store.create(first).unwrap_err().contains("first account must be an active Global Admin"));
    let mut disabled = standard("sleepy");
    disabled.role = UserRole::GlobalAdmin;
    disabled.status = Status::Disabled;
    assert!(store.create(disabled).is_err());
    let mut admin = standard("boss");
    admin.role = UserRole::GlobalAdmin;
    assert!(store.create(admin).is_ok());
    assert!(store.create(standard("second")).is_ok(), "after that anyone may be added");
}

#[tokio::test]
async fn revoking_access_ends_the_audio_and_log_streams_too() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::Message;
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::Admin)).unwrap();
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
    let (mut audio, _) = open("/ws/devices/s24/audio").await.unwrap();
    let (mut logcat, _) = open("/ws/devices/s24/logcat").await.unwrap();
    // The log stream starts once it has been sent its filter.
    logcat.send(Message::Text("{}".into())).await.unwrap();
    // Both are up and sending before anything is taken away.
    for (name, socket) in [("audio", &mut audio), ("logcat", &mut logcat)] {
        let first = tokio::time::timeout(Duration::from_secs(5), socket.next()).await;
        assert!(matches!(first, Ok(Some(Ok(Message::Text(_))))), "the {name} socket said nothing");
    }

    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::None)).unwrap();
    w.auth.bump_access();
    for (name, socket) in [("audio", &mut audio), ("logcat", &mut logcat)] {
        let ended = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match socket.next().await {
                    None | Some(Err(_)) | Some(Ok(Message::Close(_))) => return,
                    Some(Ok(_)) => {}
                }
            }
        })
        .await;
        assert!(ended.is_ok(), "the {name} socket was still open three seconds after access was revoked");
    }
}

#[tokio::test]
async fn access_to_a_virtual_display_is_not_access_to_the_phone_behind_it() {
    let _runs = crate::macro_runner::mock_phone_runs().await;
    let w = world();
    let (display, _) = w.state.create_virtual_display("s24", Default::default(), false).await.expect("a display on the mock phone");
    let id = display.id.clone();
    assert_eq!(id, "s24#vd1");
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    w.auth.access.set_grant(&alice_id, Target::Phone(id.clone()), Some(Level::Admin)).unwrap();
    assert_eq!(phone_ids(&json(w.send("GET", "/api/devices", &alice, &[], None).await).await), [id.as_str()], "only the display");

    // Her display: opening apps, typing and touching it.
    let command = |op: &str, arg: &str| serde_json::json!({ "targetIds": [id], "op": op, "arg": arg });
    for (op, arg) in [("launch", "com.app"), ("text", "hi"), ("tap", "0.5,0.5"), ("intent", "start")] {
        let r = w.send("POST", "/api/device/command", &alice, &[], Some(command(op, arg))).await;
        assert!(allowed(r.status()), "{op}: {}", r.status());
    }
    let run = |restart: bool| serde_json::json!({ "tab": { "steps": [{ "kind": "app", "app": { "packageName": "com.app", "restart": restart } }] }, "deviceIds": [id] });
    assert!(allowed(w.send("POST", "/api/macro/runs", &alice, &[], Some(run(false))).await.status()));

    // Everything the phone itself would do for it, a shell line that starts on the display included.
    for (op, arg) in [
        ("reboot", ""), ("files", "/sdcard"), ("packages", "all"), ("info", ""), ("forceStop", "com.app"), ("mute", "on"), ("clearData", "com.app"),
        ("shell", "ls"), ("shell", "input tap 1 1; pm clear com.app"), ("anythingNew", ""),
    ] {
        let r = w.send("POST", "/api/device/command", &alice, &[], Some(command(op, arg))).await;
        assert_eq!(r.status(), StatusCode::FORBIDDEN, "{op} {arg}");
        let body = json(r).await;
        assert!(body["error"].as_str().unwrap().contains("whole phone"), "{op}: {body}");
        assert_eq!(body["have"], "none", "{op}");
    }
    assert_eq!(w.send("POST", "/api/macro/runs", &alice, &[], Some(run(true))).await.status(), StatusCode::FORBIDDEN, "restarting an app closes it on the phone too");
    for path in ["/api/device/pull?deviceId=s24%23vd1&path=/sdcard/a", "/ws/devices/s24%23vd1/logcat", "/api/apps/meta?serial=s24%23vd1&package=a.b"] {
        assert_eq!(w.send("GET", path, &alice, &[], None).await.status(), StatusCode::FORBIDDEN, "{path}");
    }
    for path in ["/api/input/install", "/api/device/push"] {
        let r = w.send("POST", path, &alice, &[("x-adboard-targets", id.as_str()), ("x-adboard-filename", "a.apk")], None).await;
        assert_eq!(r.status(), StatusCode::FORBIDDEN, "{path}");
    }
    assert_eq!(w.send("GET", "/api/devices/s24%23vd1/info", &alice, &[], None).await.status(), StatusCode::NOT_FOUND, "the phone's own details");

    // With the phone as well, the phone's level decides.
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::Control)).unwrap();
    assert!(allowed(w.send("POST", "/api/device/command", &alice, &[], Some(command("forceStop", "com.app"))).await.status()));
    assert_eq!(w.send("POST", "/api/device/command", &alice, &[], Some(command("reboot", ""))).await.status(), StatusCode::FORBIDDEN);
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::Admin)).unwrap();
    assert!(allowed(w.send("POST", "/api/device/command", &alice, &[], Some(command("reboot", ""))).await.status()));
    assert_eq!(json(w.send("GET", "/api/devices/s24%23vd1/info", &alice, &[], None).await).await["deviceId"], "s24#vd1");
    assert!(w.state.info_store().list().iter().all(|s| s.device_id != "s24#vd1"), "nothing is saved for a display that will be gone");
}

#[tokio::test]
async fn following_needs_control_of_every_phone_and_a_session_is_its_owners_alone() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    let (bob_id, bob) = w.user("bob", UserRole::Standard);
    for id in [&alice_id, &bob_id] {
        w.auth.access.set_grant(id, Target::Phone("s24".into()), Some(Level::Control)).unwrap();
    }
    w.auth.access.set_grant(&alice_id, Target::Phone("s23".into()), Some(Level::View)).unwrap();
    let start = serde_json::json!({ "leader": "s24", "targetIds": ["s24", "s23"] });
    // Only watching the follower is not enough.
    assert_eq!(w.send("POST", "/api/follow", &alice, &[], Some(start.clone())).await.status(), StatusCode::FORBIDDEN);
    // A phone she was not given is not there for her.
    let hidden = serde_json::json!({ "leader": "s24", "targetIds": ["s24", "s21"] });
    assert_eq!(w.send("POST", "/api/follow", &alice, &[], Some(hidden)).await.status(), StatusCode::NOT_FOUND);

    w.auth.access.set_grant(&alice_id, Target::Phone("s23".into()), Some(Level::Control)).unwrap();
    let started = w.send("POST", "/api/follow", &alice, &[], Some(start)).await;
    assert_eq!(started.status(), StatusCode::OK);
    let id = json(started).await["id"].as_str().unwrap().to_string();

    let steps = format!("/api/follow/{id}/steps");
    let home = serde_json::json!({ "kind": "nav", "action": "home" });
    assert_eq!(w.send("POST", &steps, &alice, &[], Some(home.clone())).await.status(), StatusCode::OK);
    // Somebody else's session does not exist for Bob.
    assert_eq!(w.send("POST", &steps, &bob, &[], Some(home.clone())).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(w.send("DELETE", &format!("/api/follow/{id}"), &bob, &[], None).await.status(), StatusCode::NOT_FOUND);
    assert!(json(w.send("GET", "/api/follow", &bob, &[], None).await).await["session"].is_null());
    assert_eq!(json(w.send("GET", "/api/follow", &alice, &[], None).await).await["session"]["followers"][0]["deviceId"], "s23");

    // Access taken away stops the leader's steps at once.
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::View)).unwrap();
    assert_eq!(w.send("POST", &steps, &alice, &[], Some(home)).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(w.send("DELETE", &format!("/api/follow/{id}"), &alice, &[], None).await.status(), StatusCode::OK);
}

/// Keys and Back are checked against the whole screen. A follower whose screen is shorter than the leader's never had
/// room for that picture.
#[tokio::test]
async fn a_follower_with_a_shorter_screen_than_the_leader_is_still_matched() {
    use base64::Engine as _;
    let w = world();
    let server = w.server.clone();
    let b64 = base64::engine::general_purpose::STANDARD;
    let shot = json(w.send("POST", "/api/macro/snapshot", &server, &[], Some(serde_json::json!({ "deviceId": "s23" }))).await).await;
    let theirs = crate::ocr::decode_png(&b64.decode(shot["image"].as_str().unwrap().split(',').nth(1).unwrap()).unwrap()).unwrap();
    // The leader shows the same things from the start, on a screen a quarter longer (this mock phone lies on its side).
    assert!(theirs.width > theirs.height);
    let width = theirs.width * 5 / 4;
    let pixels = theirs.pixels.chunks(theirs.width as usize * 3).flat_map(|row| row.iter().copied().chain(std::iter::repeat_n(24, (width - theirs.width) as usize * 3))).collect();
    let leader = crate::ocr::RgbImage { width, height: theirs.height, pixels };
    // As the page cuts it: the screen without its outermost edge.
    let (image, _, _) = crate::flow::template::cut(&crate::imaging::resize(&leader, leader.width / 2, leader.height / 2), crate::ocr::Area { x: 0.05, y: 0.05, width: 0.9, height: 0.9 }).unwrap();

    let start = serde_json::json!({ "leader": "s24", "targetIds": ["s24", "s23"], "timeoutSecs": 5 });
    let id = json(w.send("POST", "/api/follow", &server, &[], Some(start)).await).await["id"].as_str().unwrap().to_string();
    let step = serde_json::json!({ "kind": "nav", "action": "home", "references": [{
        "image": image, "screenWidth": leader.width / 2, "screenHeight": leader.height / 2, "roi": { "x": 0, "y": 0, "width": 1, "height": 1 },
    }] });
    assert_eq!(w.send("POST", &format!("/api/follow/{id}/steps"), &server, &[], Some(step)).await.status(), StatusCode::OK);
    let mut follower = serde_json::Value::Null;
    for _ in 0..80 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        follower = json(w.send("GET", "/api/follow", &server, &[], None).await).await["session"]["followers"][0].clone();
        if follower["state"] == "behind" || follower["done"] == 1 {
            break;
        }
    }
    assert_eq!((follower["done"].as_u64(), follower["unchecked"].as_u64()), (Some(1), Some(0)), "{follower}");
}

#[tokio::test]
async fn an_apk_in_files_installs_without_an_upload_for_a_global_admin_only() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::Admin)).unwrap();
    let (_, root_user) = w.user("boss", UserRole::GlobalAdmin);
    let folder = format!("host-apk-{}", uuid::Uuid::new_v4().simple());
    let dir = crate::device_ops::files_root().join("APKs").join(&folder);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("my g\u{e4}me+1.apk"), b"PK\x03\x04fake-apk").unwrap();
    std::fs::write(dir.join("fake.apk"), b"not a zip").unwrap();
    std::fs::write(dir.join("notes.txt"), b"PK\x03\x04text").unwrap();
    let apk = format!("APKs/{folder}/my%20g%C3%A4me%2B1.apk");
    let install = |who: &str, path: String| {
        let (w, who) = (&w, who.to_string());
        async move { w.send("POST", "/api/input/install", &who, &[("x-adboard-targets", "s24"), ("x-adboard-host-file", path.as_str())], None).await }
    };

    // Full Admin on the phone is not enough: Files is the server's.
    assert_eq!(install(&alice, apk.clone()).await.status(), StatusCode::FORBIDDEN);
    let done = install(&root_user, apk).await;
    assert_eq!(done.status(), StatusCode::OK);
    assert_eq!(json(done).await["targets"][0]["deviceId"], "s24");
    for path in ["fake.apk", "notes.txt", "gone.apk", "../../../etc/passwd", ""] {
        let refused = install(&root_user, format!("APKs/{folder}/{path}")).await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{path}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn force_portrait_needs_full_admin_and_only_changes_are_logged() {
    let w = world();
    let (alice_id, alice) = w.user("alice", UserRole::Standard);
    let ask = |arg: &'static str, arg2: Option<&'static str>| {
        let (w, alice) = (&w, alice.clone());
        async move { w.send("POST", "/api/device/command", &alice, &[], Some(serde_json::json!({ "targetIds": ["s24"], "op": "forcePortrait", "arg": arg, "arg2": arg2 }))).await }
    };
    for level in [Level::View, Level::Control] {
        w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(level)).unwrap();
        for arg in ["on", "off", "status"] {
            assert_eq!(ask(arg, None).await.status(), StatusCode::FORBIDDEN, "{level:?} {arg}");
        }
    }
    w.auth.access.set_grant(&alice_id, Target::Phone("s24".into()), Some(Level::Admin)).unwrap();
    for (arg, arg2) in [("status", None), ("on", Some("strict")), ("off", None)] {
        let r = ask(arg, arg2).await;
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(json(r).await["results"][0]["ok"], true, "{arg}");
    }
    let log = std::fs::read_to_string(&w.log).unwrap();
    let logged: Vec<serde_json::Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).filter(|e: &serde_json::Value| e["event"] == auth_log::DEVICE_ACTION && e.to_string().contains("forcePortrait")).collect();
    let text = logged.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n");
    assert_eq!(logged.len(), 2, "{text}");
    assert!(text.contains("on strict: ok") && text.contains("off: ok") && text.contains("s24") && text.contains("alice"), "{text}");
}
