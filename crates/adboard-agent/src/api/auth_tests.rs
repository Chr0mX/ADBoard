//! End-to-end checks of the sign-in rules through the real router (docs/auth.md, "Verifying").
//! A peer address is injected the way `axum::serve(...with_connect_info)` provides it.
use super::*;
use crate::access_settings::EnvSettings;
use crate::auth_log::AuthLog;
use crate::proxy::{ProxyConfig, PublicOrigin, Trust};
use axum::body::Body;
use axum::extract::ConnectInfo;
use std::net::SocketAddr;
use std::time::Duration;
use tower::ServiceExt;
use webauthn_authenticator_rs::{softpasskey::SoftPasskey, WebauthnAuthenticator};
use webauthn_rs::prelude::{CreationChallengeResponse, RequestChallengeResponse, Url};

const PASSWORD: &str = "correct horse battery";
const PUBLIC: &str = "https://adboard.example.com";

fn state() -> AppState {
    AppState::new(Role::Controller, "auth-e2e".into(), "auth-e2e".into(), 0, None)
}

fn log_file() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("adboard-auth-e2e-{}.jsonl", uuid::Uuid::new_v4().simple()))
}

struct Rig {
    app: Router,
    token: String,
    log: std::path::PathBuf,
}

fn rig(proxy: ProxyConfig) -> Rig {
    let state = state();
    let token = state.api_token().to_string();
    let log = log_file();
    let auth = WebAuth::new(Some(PASSWORD.into()), false)
        .with_proxy(proxy)
        .with_log(AuthLog::with(Some(log.clone()), 1 << 20, 3, Duration::from_secs(600)));
    Rig { app: router_with_auth(state, auth), token, log }
}

/// A rig whose proxy settings come from the environment values and the saved-settings file, like the real agent.
fn rig_access(env: EnvSettings, file: &std::path::Path) -> Rig {
    let state = state();
    let token = state.api_token().to_string();
    let log = log_file();
    let auth = WebAuth::new(Some(PASSWORD.into()), false)
        .with_access(env, Some(file.to_path_buf()))
        .with_log(AuthLog::with(Some(log.clone()), 1 << 20, 3, Duration::from_secs(600)));
    Rig { app: router_with_auth(state, auth), token, log }
}

fn settings_file() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("adboard-access-e2e-{}.json", uuid::Uuid::new_v4().simple()))
}

impl Rig {
    fn entries(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    fn events(&self, event: &str) -> Vec<serde_json::Value> {
        self.entries().into_iter().filter(|e| e["event"] == event).collect()
    }

    async fn send(&self, request: Request<Body>) -> Response {
        self.app.clone().oneshot(request).await.unwrap()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.log);
    }
}

fn request(method: &str, uri: &str, peer: &str, headers: &[(&str, &str)], body: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let mut request = builder.body(Body::from(body.unwrap_or("").to_string())).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::new(peer.parse().unwrap(), 40000)));
    request
}

async fn text(response: Response) -> String {
    use http_body_util::BodyExt;
    String::from_utf8_lossy(&response.into_body().collect().await.unwrap().to_bytes()).to_string()
}

async fn json(response: Response) -> serde_json::Value {
    serde_json::from_str(&text(response).await).expect("json body")
}

fn cookie_of(response: &Response) -> String {
    response.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string()
}

fn login(peer: &str, headers: &[(&str, &str)], password: &str) -> Request<Body> {
    request(
        "POST",
        "/api/login",
        peer,
        headers,
        Some(&format!(r#"{{"username":"admin","password":"{password}"}}"#)),
    )
}

fn location(response: &Response) -> String {
    response.headers()[header::LOCATION].to_str().unwrap().to_string()
}

// ---- 1. an unauthenticated remote request is redirected (pages) or refused (everything else) ----

#[tokio::test]
async fn a_remote_visitor_without_a_session_gets_the_login_page_or_a_401() {
    let rig = rig(ProxyConfig::default());
    let remote = "203.0.113.5";
    let host = [("host", "adboard.example.com")];

    // Pages redirect, whatever the Accept header says (a plain curl asks for */*).
    for accept in ["text/html,application/xhtml+xml", "*/*"] {
        let page = rig.send(request("GET", "/", remote, &[("host", "adboard.example.com"), ("accept", accept)], None)).await;
        assert_eq!(page.status(), StatusCode::FOUND, "{accept}");
        assert_eq!(location(&page), "/login/?next=%2F");
    }
    let deep = rig.send(request("GET", "/m/more/files/?x=1", remote, &host, None)).await;
    assert_eq!(location(&deep), "/login/?next=%2Fm%2Fmore%2Ffiles%2F%3Fx%3D1");
    let head = rig.send(request("HEAD", "/m/", remote, &host, None)).await;
    assert_eq!(head.status(), StatusCode::FOUND);

    // The login page and the assets it needs are public, and never redirect to themselves.
    for path in ["/login/", "/login", "/_next/static/chunks/app.js", "/sw.js", "/icons/icon-192.png"] {
        let open = rig.send(request("GET", path, remote, &host, None)).await;
        assert_ne!(open.status(), StatusCode::FOUND, "{path}");
    }

    // Data routes answer 401, never a redirect: media, API, WebSocket upgrades.
    for path in [
        "/api/devices",
        "/api/host/files/raw?path=Recordings/a.mp4",
        "/api/device/pull?deviceId=x&path=/sdcard/a.mp4",
        "/api/apps/icon?package=a.b",
        "/ws/devices/s24/video",
        "/ws",
    ] {
        let denied = rig.send(request("GET", path, remote, &host, None)).await;
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED, "{path}");
        assert!(denied.headers().get(header::LOCATION).is_none(), "{path}");
    }
    let bootstrap = rig.send(request("GET", "/api/bootstrap", remote, &host, None)).await;
    assert_eq!(bootstrap.status(), StatusCode::UNAUTHORIZED);
    assert!(!text(bootstrap).await.contains(&rig.token));

    // What the login page asks first is public and says what to show.
    let session = json(rig.send(request("GET", "/api/session", remote, &host, None)).await).await;
    assert_eq!((session["authRequired"].as_bool(), session["authenticated"].as_bool()), (Some(true), Some(false)));
    assert!(session["csrf"].is_null());
}

#[tokio::test]
async fn without_an_account_nothing_is_gated_as_before() {
    let state = state();
    let app = router_with_auth(state, WebAuth::new(None, false));
    let page = app.clone().oneshot(request("GET", "/", "198.51.100.8", &[("host", "192.168.1.5:3848")], None)).await.unwrap();
    assert_ne!(page.status(), StatusCode::FOUND);
}

#[tokio::test]
async fn with_no_account_only_this_computer_gets_the_token_or_sets_the_first_password() {
    let app = router_with_auth(state(), WebAuth::new(None, false));
    let lan = [("host", "192.168.1.5:3848")];

    // Another computer on the network: no token, a clear reason, and no "Set password" offer.
    let boot = app.clone().oneshot(request("GET", "/api/bootstrap", "192.168.1.77", &lan, None)).await.unwrap();
    assert_eq!(boot.status(), StatusCode::FORBIDDEN);
    let body = json(boot).await;
    assert_eq!(body["localSetupRequired"], true, "{body}");
    assert!(!body.to_string().contains("adbt_"), "no token in the refusal");
    let session = json(app.clone().oneshot(request("GET", "/api/session", "192.168.1.77", &lan, None)).await.unwrap()).await;
    assert_eq!(session["localSetupRequired"], true);
    assert_eq!(session["canSetPassword"], false);

    // It cannot claim the first account either.
    let claim = r#"{"newPassword":"a long passphrase"}"#;
    let refused = app.clone().oneshot(request("POST", "/api/account/password", "192.168.1.77", &lan, Some(claim))).await.unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert!(text(refused).await.contains("only the computer it runs on"));

    // This computer (loopback) works as before.
    let local = [("host", "127.0.0.1:3848")];
    let boot = app.clone().oneshot(request("GET", "/api/bootstrap", "127.0.0.1", &local, None)).await.unwrap();
    assert_eq!(boot.status(), StatusCode::OK);
    let session = json(app.clone().oneshot(request("GET", "/api/session", "127.0.0.1", &local, None)).await.unwrap()).await;
    assert_eq!(session["localSetupRequired"], false);
    assert_eq!(session["canSetPassword"], true);
}

#[tokio::test]
async fn allow_open_lan_keeps_the_old_open_network_behaviour() {
    let app = router_with_auth(state(), WebAuth::new(None, false).with_open_lan(true));
    let boot = app
        .oneshot(request("GET", "/api/bootstrap", "192.168.1.77", &[("host", "192.168.1.5:3848")], None))
        .await
        .unwrap();
    assert_eq!(boot.status(), StatusCode::OK);
}

#[tokio::test]
async fn once_an_account_exists_the_open_network_rule_no_longer_applies() {
    let rig = rig(ProxyConfig::default());
    let boot = rig.send(request("GET", "/api/bootstrap", "192.168.1.77", &[("host", "192.168.1.5:3848")], None)).await;
    // Signed out: the usual 401, not the "set a password on this computer" refusal.
    assert_eq!(boot.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn state_changing_operations_are_logged_with_who_did_them_and_never_their_content() {
    let rig = rig(ProxyConfig::default());
    let host = [("host", "192.168.1.5:3848")];
    let call = |body: &str| {
        let mut headers = vec![("x-adboard-token", rig.token.as_str()), ("origin", "http://192.168.1.5:3848")];
        headers.extend_from_slice(&host);
        request("POST", "/api/device/command", "192.168.1.77", &headers, Some(body))
    };
    // A shell command and typed text: logged as the kind of action only.
    let _ = rig.send(call(r#"{"targetIds":["nope"],"op":"shell","arg":"echo hunter2-secret"}"#)).await;
    let _ = rig.send(call(r#"{"targetIds":["nope"],"op":"delete","arg":"/sdcard/Download/old.zip"}"#)).await;
    let _ = rig.send(call(r#"{"targetIds":["nope"],"op":"appState","arg":"com.game","arg2":"disable"}"#)).await;
    // Reading is not logged (the Files panel lists a folder with one on every click).
    let _ = rig.send(call(r#"{"targetIds":["nope"],"op":"filesDetail","arg":"/sdcard"}"#)).await;

    let entries = rig.events("device_action");
    assert_eq!(entries.len(), 3, "{entries:?}");
    assert!(entries.iter().all(|e| e["username"] == "server"), "{entries:?}");
    let shell = entries.iter().find(|e| e["action"] == "shell").expect("shell logged");
    assert!(!shell.to_string().contains("hunter2"), "the command text stays out of the log: {shell}");
    let delete = entries.iter().find(|e| e["action"] == "delete").expect("delete logged");
    assert!(delete["reason"].as_str().unwrap().contains("/sdcard/Download/old.zip"), "{delete}");
    let state = entries.iter().find(|e| e["action"] == "appState").expect("a change to an app's state is logged");
    assert!(state["reason"].as_str().unwrap().starts_with("disable com.game: "), "{state}");
}

#[tokio::test]
async fn five_bad_passwords_through_an_untrusted_proxy_do_not_lock_everyone_out() {
    let rig = rig(ProxyConfig::default());
    let proxied = [("x-forwarded-for", "198.51.100.7"), ("host", "adboard.example.com")];
    // Anyone can type wrong names; they all count against one shared "not an account" key.
    for i in 0..7 {
        let body = format!(r#"{{"username":"nobody{i}","password":"wrong password"}}"#);
        let _ = rig.send(request("POST", "/api/login", "10.0.0.2", &proxied, Some(&body))).await;
    }
    // The real account still signs in, from the same proxy address.
    let ok = format!(r#"{{"username":"admin","password":"{PASSWORD}"}}"#);
    let response = rig.send(request("POST", "/api/login", "10.0.0.2", &proxied, Some(&ok))).await;
    assert_eq!(response.status(), StatusCode::OK, "{}", text(response).await);
}

#[tokio::test]
async fn a_token_in_the_query_string_works_on_websocket_paths_only() {
    let rig = rig(ProxyConfig::default());
    let host = ("host", "192.168.1.5:3848");
    let in_url = format!("/api/devices?token={}", rig.token);
    let refused = rig.send(request("GET", &in_url, "192.168.1.77", &[host], None)).await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED, "REST routes want the header");
    let header = rig.send(request("GET", "/api/devices", "192.168.1.77", &[host, ("x-adboard-token", rig.token.as_str())], None)).await;
    assert_eq!(header.status(), StatusCode::OK);
    // A WebSocket path still reads it (the upgrade itself then fails: this is not a real socket).
    let ws = rig.send(request("GET", &format!("/ws?token={}", rig.token), "192.168.1.77", &[host], None)).await;
    assert_ne!(ws.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_websocket_from_another_site_is_refused_before_anything_else() {
    let rig = rig(ProxyConfig::default());
    let token = ("x-adboard-token", rig.token.as_str());
    let host = ("host", "192.168.1.5:3848");
    let foreign = rig.send(request("GET", "/ws", "192.168.1.77", &[host, token, ("origin", "https://evil.example")], None)).await;
    assert_eq!(foreign.status(), StatusCode::FORBIDDEN);
    let own = rig.send(request("GET", "/ws", "192.168.1.77", &[host, token, ("origin", "http://192.168.1.5:3848")], None)).await;
    assert_ne!(own.status(), StatusCode::FORBIDDEN, "the page's own origin gets as far as the upgrade");
    // A script or agent sends no Origin at all.
    let script = rig.send(request("GET", "/ws", "192.168.1.77", &[host, token], None)).await;
    assert_ne!(script.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn media_links_do_not_work_for_a_page_on_another_site() {
    let rig = rig(https_proxy());
    let (cookie, _) = signed_in_cookie(&rig).await;
    let uri = "/api/apps/icon?serial=nope&package=com.example.app";
    let mut cross = with_cookie_headers(&PROXIED, &cookie);
    cross.push(("sec-fetch-site", "cross-site"));
    assert_eq!(rig.send(request("GET", uri, "127.0.0.1", &cross, None)).await.status(), StatusCode::UNAUTHORIZED);
    let mut same = with_cookie_headers(&PROXIED, &cookie);
    same.push(("sec-fetch-site", "same-origin"));
    assert_ne!(rig.send(request("GET", uri, "127.0.0.1", &same, None)).await.status(), StatusCode::UNAUTHORIZED, "the page's own request still works");
}

#[tokio::test]
async fn reading_the_screen_text_is_limited_per_person_and_phone() {
    let rig = rig(ProxyConfig::default());
    let headers = [("host", "192.168.1.5:3848"), ("x-adboard-token", rig.token.as_str())];
    let mut limited = 0;
    for _ in 0..16 {
        let response = rig.send(request("POST", "/api/ocr/read", "192.168.1.77", &headers, Some(r#"{"deviceId":"nope"}"#))).await;
        if response.status() == StatusCode::TOO_MANY_REQUESTS {
            limited += 1;
        }
    }
    assert!(limited >= 3, "{limited} of 16 reads were refused");
}

#[tokio::test]
async fn the_redirect_follows_the_trusted_base_path_only() {
    let trusted = rig(ProxyConfig { trust: Trust::parse("loopback"), bypass_localhost: false, ..ProxyConfig::default() });
    let proxied = [("host", "adboard.example.com"), ("x-forwarded-for", "203.0.113.5"), ("x-forwarded-prefix", "/adboard")];
    let page = trusted.send(request("GET", "/m/", "127.0.0.1", &proxied, None)).await;
    assert_eq!(location(&page), "/adboard/login/?next=%2Fm%2F");
    // From a stranger the prefix header is just text.
    let stranger = trusted.send(request("GET", "/m/", "198.51.100.9", &proxied, None)).await;
    assert_eq!(location(&stranger), "/login/?next=%2Fm%2F");
}

// ---- 2 + 3. the localhost bypass is for genuinely direct loopback requests only ----

#[tokio::test]
async fn a_direct_loopback_request_bypasses_the_sign_in() {
    let rig = rig(ProxyConfig::default());
    for peer in ["127.0.0.1", "::1", "::ffff:127.0.0.1"] {
        let local = [("host", "127.0.0.1:3848")];
        let boot = rig.send(request("GET", "/api/bootstrap", peer, &local, None)).await;
        assert_eq!(boot.status(), StatusCode::OK, "{peer}");
        let body = text(boot).await;
        assert!(!body.contains(&rig.token), "a local visit gets its own token, not the shared one");
        let own = serde_json::from_str::<serde_json::Value>(&body).unwrap()["token"].as_str().unwrap().to_string();
        let listed = rig.send(request("GET", "/api/devices", peer, &[("host", "127.0.0.1:3848"), (TOKEN_HEADER, own.as_str())], None)).await;
        assert_eq!(listed.status(), StatusCode::OK, "{peer}");
        let session = json(rig.send(request("GET", "/api/session", peer, &local, None)).await).await;
        assert_eq!(session["authenticated"], true, "{peer}");
        assert_eq!((session["viaBypass"].as_bool(), session["method"].as_str(), session["csrf"].as_str()), (Some(true), Some("localhost_bypass"), Some("local")));
        let page = rig.send(request("GET", "/", peer, &local, None)).await;
        assert_ne!(page.status(), StatusCode::FOUND, "no redirect loop for {peer}");
    }
    // Many requests (a page of media) make one log line per address, not hundreds.
    for _ in 0..40 {
        rig.send(request("GET", "/api/session", "127.0.0.1", &[("host", "localhost:3848")], None)).await;
    }
    let lines = rig.events("localhost_bypass");
    // 127.0.0.1 and ::ffff:127.0.0.1 are the same address.
    assert_eq!(lines.len(), 2, "one per address: {lines:?}");
    assert_eq!(lines[0]["method"], "localhost_bypass");
    assert_eq!(lines[0]["socket_ip"], "127.0.0.1");
    // The local admin can use the account pages and the log.
    let log = rig.send(request("GET", "/api/auth/log", "127.0.0.1", &[("host", "127.0.0.1:3848")], None)).await;
    assert_eq!(log.status(), StatusCode::OK);
    let list = rig.send(request("GET", "/api/account/passkeys", "127.0.0.1", &[("host", "127.0.0.1:3848")], None)).await;
    assert_eq!(list.status(), StatusCode::OK);
}

#[tokio::test]
async fn loopback_with_forwarding_headers_still_needs_a_login() {
    let rig = rig(ProxyConfig::default());
    for name in ["x-forwarded-for", "x-real-ip", "forwarded", "cf-connecting-ip", "x-client-ip", "x-forwarded-proto", "cf-ray"] {
        let headers = [("host", "127.0.0.1:3848"), (name, "203.0.113.9")];
        let boot = rig.send(request("GET", "/api/bootstrap", "127.0.0.1", &headers, None)).await;
        assert_eq!(boot.status(), StatusCode::UNAUTHORIZED, "{name}");
        let page = rig.send(request("GET", "/", "127.0.0.1", &headers, None)).await;
        assert_eq!(page.status(), StatusCode::FOUND, "{name}");
        let session = json(rig.send(request("GET", "/api/session", "127.0.0.1", &headers, None)).await).await;
        assert_eq!(session["authenticated"], false, "{name}");
        let log = rig.send(request("GET", "/api/auth/log", "127.0.0.1", &headers, None)).await;
        assert_eq!(log.status(), StatusCode::UNAUTHORIZED, "{name}");
    }
    assert!(rig.events("localhost_bypass").is_empty());
    // A proxy that rewrites Host to the public name is not this computer either.
    let host = rig.send(request("GET", "/api/bootstrap", "127.0.0.1", &[("host", "adboard.example.com")], None)).await;
    assert_eq!(host.status(), StatusCode::UNAUTHORIZED);
    // Neither is a LAN address, nor a request with no known peer.
    let lan = rig.send(request("GET", "/api/bootstrap", "192.168.1.20", &[("host", "192.168.1.5:3848")], None)).await;
    assert_eq!(lan.status(), StatusCode::UNAUTHORIZED);
    let mut unknown = request("GET", "/api/bootstrap", "127.0.0.1", &[("host", "127.0.0.1")], None);
    unknown.extensions_mut().remove::<ConnectInfo<SocketAddr>>();
    assert_eq!(rig.send(unknown).await.status(), StatusCode::UNAUTHORIZED);

    // Trusting the proxy does not make it local, and the toggle can be switched off.
    let proxied = rig_with_proxy_trust();
    let boot = proxied.send(request("GET", "/api/bootstrap", "127.0.0.1", &[("host", "127.0.0.1"), ("x-forwarded-for", "203.0.113.9")], None)).await;
    assert_eq!(boot.status(), StatusCode::UNAUTHORIZED);
    let off = self::rig(ProxyConfig { bypass_localhost: false, ..ProxyConfig::default() });
    let boot = off.send(request("GET", "/api/bootstrap", "127.0.0.1", &[("host", "127.0.0.1")], None)).await;
    assert_eq!(boot.status(), StatusCode::UNAUTHORIZED);
}

fn rig_with_proxy_trust() -> Rig {
    rig(ProxyConfig { trust: Trust::parse("loopback"), ..ProxyConfig::default() })
}

// ---- 4. password sign-in, the log, and the brute-force limit ----

#[tokio::test]
async fn sign_ins_are_logged_with_the_socket_address_and_the_forwarded_one_only_when_trusted() {
    // A proxy on this machine (loopback) is trusted; its client is whatever it saw.
    let rig = rig(ProxyConfig { trust: Trust::parse("loopback"), bypass_localhost: false, ..ProxyConfig::default() });
    let via_proxy = [("host", "adboard.example.com"), ("origin", "http://adboard.example.com"), ("x-forwarded-for", "203.0.113.9"), ("user-agent", "TestBrowser/1.0")];
    let bad = rig.send(login("127.0.0.1", &via_proxy, "wrong password")).await;
    assert_eq!(bad.status(), StatusCode::UNAUTHORIZED);
    assert!(bad.headers().get(header::SET_COOKIE).is_none());
    let good = rig.send(login("127.0.0.1", &via_proxy, PASSWORD)).await;
    assert_eq!(good.status(), StatusCode::OK);

    // A stranger who types a forwarded header is not believed.
    let spoof = [("host", "adboard.example.com"), ("origin", "http://adboard.example.com"), ("x-forwarded-for", "10.9.9.9")];
    assert_eq!(rig.send(login("198.51.100.4", &spoof, "wrong password")).await.status(), StatusCode::UNAUTHORIZED);

    let entries = rig.entries();
    assert_eq!(entries.len(), 3, "{entries:?}");
    let (failed, ok, spoofed) = (&entries[0], &entries[1], &entries[2]);
    assert_eq!((failed["event"].as_str(), failed["method"].as_str(), failed["username"].as_str()), (Some("login_failed"), Some("password"), Some("admin")));
    assert_eq!((failed["client_ip"].as_str(), failed["socket_ip"].as_str(), failed["proxy_trusted"].as_bool()), (Some("203.0.113.9"), Some("127.0.0.1"), Some(true)));
    assert_eq!((failed["forwarded"].as_str(), failed["user_agent"].as_str()), (Some("203.0.113.9"), Some("TestBrowser/1.0")));
    assert!(failed["reason"].as_str().unwrap().contains("wrong"));
    assert_eq!((ok["event"].as_str(), ok["client_ip"].as_str()), (Some("login_success"), Some("203.0.113.9")));
    assert_eq!((spoofed["client_ip"].as_str(), spoofed["socket_ip"].as_str(), spoofed["forwarded"].as_str(), spoofed["proxy_trusted"].as_bool()), (Some("198.51.100.4"), Some("198.51.100.4"), Some("10.9.9.9"), Some(false)));
    assert!(chrono::DateTime::parse_from_rfc3339(failed["ts"].as_str().unwrap()).is_ok());
    // Nothing secret reaches the file.
    let raw = std::fs::read_to_string(&rig.log).unwrap();
    assert!(!raw.contains(PASSWORD) && !raw.contains("wrong password") && !raw.contains("adboard_session"), "{raw}");
}

#[tokio::test]
async fn repeated_failures_are_slowed_down_and_logged() {
    let rig = rig(ProxyConfig { bypass_localhost: false, ..ProxyConfig::default() });
    let headers = [("host", "adboard.example.com"), ("origin", "http://adboard.example.com")];
    for _ in 0..5 {
        assert_eq!(rig.send(login("198.51.100.4", &headers, "nope nope nope")).await.status(), StatusCode::UNAUTHORIZED);
    }
    // Now even the right password waits, for this address and for this user name.
    let blocked = rig.send(login("198.51.100.4", &headers, PASSWORD)).await;
    assert_eq!(blocked.status(), StatusCode::TOO_MANY_REQUESTS);
    let wait: u64 = blocked.headers()[header::RETRY_AFTER].to_str().unwrap().parse().unwrap();
    assert!((1..=30).contains(&wait), "{wait}");
    let elsewhere = rig.send(login("198.51.100.77", &headers, PASSWORD)).await;
    assert_eq!(elsewhere.status(), StatusCode::TOO_MANY_REQUESTS, "the user name is locked too");
    let limited = rig.events("rate_limited");
    assert_eq!(limited.len(), 2);
    assert_eq!(limited[0]["client_ip"], "198.51.100.4");
    assert_eq!(rig.events("login_failed").len(), 5);
}

#[tokio::test]
async fn a_cross_site_sign_in_is_refused() {
    let rig = rig(ProxyConfig { bypass_localhost: false, ..ProxyConfig::default() });
    let evil = rig.send(login("198.51.100.4", &[("host", "adboard.example.com"), ("origin", "https://evil.example")], PASSWORD)).await;
    assert_eq!(evil.status(), StatusCode::FORBIDDEN);
    assert!(evil.headers().get(header::SET_COOKIE).is_none());
    let site = rig.send(login("198.51.100.4", &[("host", "adboard.example.com"), ("sec-fetch-site", "cross-site")], PASSWORD)).await;
    assert_eq!(site.status(), StatusCode::FORBIDDEN);
    // A form post is not JSON.
    let mut form = request("POST", "/api/login", "198.51.100.4", &[("host", "adboard.example.com")], None);
    *form.body_mut() = Body::from("username=admin&password=x");
    form.headers_mut().insert("content-type", "application/x-www-form-urlencoded".parse().unwrap());
    assert_eq!(rig.send(form).await.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

// ---- 5. passkeys behind an https proxy ----

fn https_proxy() -> ProxyConfig {
    ProxyConfig {
        trust: Trust::parse("loopback"),
        public_origin: PublicOrigin::parse(PUBLIC),
        bypass_localhost: true,
        ..ProxyConfig::default()
    }
}

const PROXIED: [(&str, &str); 4] = [
    ("host", "127.0.0.1:3848"),
    ("origin", PUBLIC),
    ("x-forwarded-for", "203.0.113.9"),
    ("x-forwarded-proto", "https"),
];

fn with<'a>(extra: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    let mut all = PROXIED.to_vec();
    all.extend_from_slice(extra);
    all
}

#[tokio::test]
async fn passkeys_register_sign_in_rename_and_remove_behind_an_https_proxy() {
    let rig = rig(https_proxy());
    let origin = Url::parse(PUBLIC).unwrap();
    let mut authenticator = SoftPasskey::new(true);

    // Password first (the bypass does not apply: the proxy sends forwarding headers).
    let signed_in = rig.send(login("127.0.0.1", &PROXIED, PASSWORD)).await;
    assert_eq!(signed_in.status(), StatusCode::OK);
    let set_cookie = signed_in.headers()[header::SET_COOKIE].to_str().unwrap().to_string();
    assert!(set_cookie.contains("Secure") && set_cookie.contains("HttpOnly") && set_cookie.contains("SameSite=Lax"), "{set_cookie}");
    let cookie = set_cookie.split(';').next().unwrap().to_string();
    let csrf = json(signed_in).await["csrf"].as_str().unwrap().to_string();
    let authed = |extra: &[(&'static str, &str)]| {
        let mut all = with(&[("cookie", cookie.as_str())]);
        all.extend_from_slice(extra);
        all.into_iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>()
    };
    let as_refs = |owned: &[(String, String)]| owned.iter().map(|(a, b)| (a.clone(), b.clone())).collect::<Vec<_>>();
    let send = |method: &'static str, uri: &str, headers: Vec<(String, String)>, body: Option<String>| {
        let borrowed: Vec<(&str, &str)> = headers.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        request(method, uri, "127.0.0.1", &borrowed, body.as_deref())
    };

    // Registering needs the CSRF header.
    let missing = rig.send(send("POST", "/api/account/passkeys/options", authed(&[]), Some("{}".into()))).await;
    assert_eq!(missing.status(), StatusCode::FORBIDDEN);

    let options = rig.send(send("POST", "/api/account/passkeys/options", authed(&[("x-adboard-csrf", &csrf)]), Some("{}".into()))).await;
    assert_eq!(options.status(), StatusCode::OK);
    let options = json(options).await;
    // rpID and origin come from the public address, not from 127.0.0.1:3848.
    assert_eq!(options["options"]["publicKey"]["rp"]["id"], "adboard.example.com");
    let creation: CreationChallengeResponse = serde_json::from_value(options["options"].clone()).unwrap();
    let credential = authenticator.do_registration(origin.clone(), creation).expect("software authenticator registers");
    let body = serde_json::json!({ "challengeId": options["challengeId"], "name": "  Work laptop ", "credential": credential }).to_string();
    let registered = rig.send(send("POST", "/api/account/passkeys", authed(&[("x-adboard-csrf", &csrf)]), Some(body.clone()))).await;
    assert_eq!(registered.status(), StatusCode::OK, "registered");
    let view = json(registered).await;
    assert_eq!(view["name"], "Work laptop");
    let id = view["id"].as_str().unwrap().to_string();
    // The same challenge cannot be used twice.
    let again = rig.send(send("POST", "/api/account/passkeys", authed(&[("x-adboard-csrf", &csrf)]), Some(body))).await;
    assert_eq!(again.status(), StatusCode::BAD_REQUEST);

    let list = json(rig.send(send("GET", "/api/account/passkeys", authed(&[]), None)).await).await;
    assert_eq!(list["passkeys"].as_array().unwrap().len(), 1);

    // Signed out: the login page learns a passkey exists, asks for a challenge, signs in.
    let anonymous = rig.send(request("GET", "/api/session", "127.0.0.1", &PROXIED, None)).await;
    assert_eq!(json(anonymous).await["passkeyAvailable"], true);
    let challenge = rig.send(request("POST", "/api/login/passkey/options", "127.0.0.1", &PROXIED, Some("{}"))).await;
    assert_eq!(challenge.status(), StatusCode::OK);
    let challenge = json(challenge).await;
    assert_eq!(challenge["options"]["publicKey"]["rpId"], "adboard.example.com");
    let request_options: RequestChallengeResponse = serde_json::from_value(challenge["options"].clone()).unwrap();
    let assertion = authenticator.do_authentication(origin.clone(), request_options).expect("software authenticator signs");
    let verify = serde_json::json!({ "challengeId": challenge["challengeId"], "credential": assertion }).to_string();
    let ok = rig.send(request("POST", "/api/login/passkey/verify", "127.0.0.1", &PROXIED, Some(&verify))).await;
    assert_eq!(ok.status(), StatusCode::OK);
    assert!(ok.headers()[header::SET_COOKIE].to_str().unwrap().contains("Secure"));
    let passkey_cookie = cookie_of(&ok);
    let session = json(rig.send(request("GET", "/api/session", "127.0.0.1", &with(&[("cookie", &passkey_cookie)]), None)).await).await;
    assert_eq!((session["authenticated"].as_bool(), session["method"].as_str()), (Some(true), Some("passkey")));
    // The assertion is single-use.
    let replay = rig.send(request("POST", "/api/login/passkey/verify", "127.0.0.1", &PROXIED, Some(&verify))).await;
    assert_eq!(replay.status(), StatusCode::UNAUTHORIZED);
    assert!(json(replay).await["error"].as_str().unwrap().contains("password"), "tells the user to fall back to the password");

    // Rename and remove; afterwards the passkey option disappears and the password still works.
    let renamed = rig.send(send("PATCH", &format!("/api/account/passkeys/{id}"), authed(&[("x-adboard-csrf", &csrf)]), Some(r#"{"name":"Desk"}"#.into()))).await;
    assert_eq!(json(renamed).await["name"], "Desk");
    let removed = rig.send(send("DELETE", &format!("/api/account/passkeys/{id}"), authed(&[("x-adboard-csrf", &csrf)]), None)).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let none = rig.send(request("POST", "/api/login/passkey/options", "127.0.0.1", &PROXIED, Some("{}"))).await;
    assert_eq!(none.status(), StatusCode::NOT_FOUND);
    assert_eq!(rig.send(login("127.0.0.1", &PROXIED, PASSWORD)).await.status(), StatusCode::OK);
    let _ = as_refs;

    let events: Vec<String> = rig.entries().iter().map(|e| e["event"].as_str().unwrap().to_string()).collect();
    for expected in ["login_success", "passkey_registered", "passkey_login_success", "passkey_login_failed", "passkey_removed"] {
        assert!(events.iter().any(|e| e == expected), "{expected} in {events:?}");
    }
    let registered = rig.events("passkey_registered");
    assert_eq!((registered[0]["client_ip"].as_str(), registered[0]["proxy_trusted"].as_bool()), (Some("203.0.113.9"), Some(true)));
    let raw = std::fs::read_to_string(&rig.log).unwrap();
    assert!(!raw.contains("attestation") && !raw.contains("clientDataJSON"), "no WebAuthn payloads in the log");
}

#[tokio::test]
async fn the_rp_id_can_be_set_and_an_ip_address_gets_a_clear_message() {
    let mut config = https_proxy();
    config.rp_id = Some("example.com".into());
    let custom = rig(config);
    let cookie = signed_in_cookie(&custom).await;
    let options = custom.send(request("POST", "/api/account/passkeys/options", "127.0.0.1", &with(&[("cookie", &cookie.0), ("x-adboard-csrf", &cookie.1)]), Some("{}"))).await;
    assert_eq!(json(options).await["options"]["publicKey"]["rp"]["id"], "example.com");

    // Plain http on a LAN address: browsers do not offer passkeys there; say why.
    let lan = rig(ProxyConfig { bypass_localhost: false, ..ProxyConfig::default() });
    let headers = [("host", "192.168.1.5:3848"), ("origin", "http://192.168.1.5:3848")];
    let login = lan.send(login("192.168.1.20", &headers, PASSWORD)).await;
    let (cookie, csrf) = (cookie_of(&login), json(login).await["csrf"].as_str().unwrap().to_string());
    let mut all = headers.to_vec();
    all.extend([("cookie", cookie.as_str()), ("x-adboard-csrf", csrf.as_str())]);
    let refused = lan.send(request("POST", "/api/account/passkeys/options", "192.168.1.20", &all, Some("{}"))).await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    let message = json(refused).await["error"].as_str().unwrap().to_string();
    assert!(message.contains("https") && message.contains("ADBOARD_PUBLIC_ORIGIN"), "{message}");
}

async fn signed_in_cookie(rig: &Rig) -> (String, String) {
    let response = rig.send(login("127.0.0.1", &PROXIED, PASSWORD)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = cookie_of(&response);
    (cookie, json(response).await["csrf"].as_str().unwrap().to_string())
}

#[tokio::test]
async fn account_changes_need_a_same_origin_request_and_the_csrf_header() {
    let rig = rig(https_proxy());
    let (cookie, csrf) = signed_in_cookie(&rig).await;
    let cross = rig
        .send(request("POST", "/api/account/sessions/revoke-others", "127.0.0.1", &[("host", "127.0.0.1:3848"), ("x-forwarded-for", "203.0.113.9"), ("origin", "https://evil.example"), ("cookie", &cookie), ("x-adboard-csrf", &csrf)], None))
        .await;
    assert_eq!(cross.status(), StatusCode::FORBIDDEN);
    let wrong = rig.send(request("POST", "/api/account/sessions/revoke-others", "127.0.0.1", &with(&[("cookie", &cookie), ("x-adboard-csrf", "nope")]), None)).await;
    assert_eq!(wrong.status(), StatusCode::FORBIDDEN);
    // A second browser signs in, then the first signs it out.
    let other = signed_in_cookie(&rig).await.0;
    let revoked = rig.send(request("POST", "/api/account/sessions/revoke-others", "127.0.0.1", &with(&[("cookie", &cookie), ("x-adboard-csrf", &csrf)]), None)).await;
    assert_eq!(json(revoked).await["revoked"], 1);
    let gone = rig.send(request("GET", "/api/session", "127.0.0.1", &with(&[("cookie", &other)]), None)).await;
    assert_eq!(json(gone).await["authenticated"], false);
    let kept = rig.send(request("GET", "/api/session", "127.0.0.1", &with(&[("cookie", &cookie)]), None)).await;
    assert_eq!(json(kept).await["authenticated"], true);
    // Logout is logged and clears the cookie.
    let out = rig.send(request("POST", "/api/logout", "127.0.0.1", &with(&[("cookie", &cookie)]), None)).await;
    assert_eq!(out.status(), StatusCode::NO_CONTENT);
    assert!(out.headers()[header::SET_COOKIE].to_str().unwrap().contains("Max-Age=0"));
    assert_eq!(rig.events("logout").len(), 1);
}

#[tokio::test]
async fn the_auth_log_is_filterable_and_paged_for_signed_in_users_only() {
    let rig = rig(https_proxy());
    for _ in 0..3 {
        rig.send(login("127.0.0.1", &PROXIED, "wrong password")).await;
    }
    let (cookie, _) = signed_in_cookie(&rig).await;
    let denied = rig.send(request("GET", "/api/auth/log", "127.0.0.1", &PROXIED, None)).await;
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
    let headers = with(&[("cookie", &cookie)]);
    let all = json(rig.send(request("GET", "/api/auth/log?size=2&page=1", "127.0.0.1", &headers, None)).await).await;
    assert_eq!((all["page"]["total"].as_u64(), all["page"]["entries"].as_array().unwrap().len()), (Some(4), 2));
    assert!(all["events"].as_array().unwrap().iter().any(|e| e == "passkey_login_failed"));
    let failed = json(rig.send(request("GET", "/api/auth/log?event=login_failed&ip=203.0.113", "127.0.0.1", &headers, None)).await).await;
    assert_eq!(failed["page"]["total"], 3);
    let nobody = json(rig.send(request("GET", "/api/auth/log?user=nobody", "127.0.0.1", &headers, None)).await).await;
    assert_eq!(nobody["page"]["total"], 0);
}

// ---- 6. media: Range requests pass through untouched, with the cookie or the token ----

#[tokio::test]
async fn range_requests_on_the_file_route_return_206_with_exact_bytes() {
    let rig = rig(https_proxy());
    let name = format!("auth-range-test-{}.bin", uuid::Uuid::new_v4().simple());
    let dir = crate::device_ops::files_root();
    std::fs::create_dir_all(&dir).unwrap();
    let data: Vec<u8> = (0..=255u8).cycle().take(100_000).collect();
    std::fs::write(dir.join(&name), &data).unwrap();
    let uri = format!("/api/host/files/raw?path={name}");

    let denied = rig.send(request("GET", &uri, "203.0.113.5", &[("host", "adboard.example.com"), ("range", "bytes=10-19")], None)).await;
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);

    let (cookie, _) = signed_in_cookie(&rig).await;
    // By cookie alone, the way a <video> element asks.
    let part = rig.send(request("GET", &uri, "127.0.0.1", &with(&[("cookie", &cookie), ("range", "bytes=1000-1999")]), None)).await;
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.headers()[header::CONTENT_RANGE], "bytes 1000-1999/100000");
    assert_eq!(part.headers()[header::ACCEPT_RANGES], "bytes");
    assert_eq!(part.headers()[header::CONTENT_LENGTH], "1000");
    assert!(part.headers().contains_key(header::LAST_MODIFIED));
    assert!(part.headers()[header::CONTENT_DISPOSITION].to_str().unwrap().starts_with("attachment"));
    use http_body_util::BodyExt;
    let bytes = part.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&bytes[..], &data[1000..2000]);

    // By token, open-ended and suffix ranges, then the whole file.
    let token_headers = [("host", "adboard.example.com"), (TOKEN_HEADER, rig.token.as_str())];
    let mut tail = token_headers.to_vec();
    tail.push(("range", "bytes=99990-"));
    let open = rig.send(request("GET", &uri, "203.0.113.5", &tail, None)).await;
    assert_eq!((open.status(), open.headers()[header::CONTENT_RANGE].to_str().unwrap().to_string()), (StatusCode::PARTIAL_CONTENT, "bytes 99990-99999/100000".to_string()));
    let mut suffix = token_headers.to_vec();
    suffix.push(("range", "bytes=-5"));
    let last = rig.send(request("GET", &uri, "203.0.113.5", &suffix, None)).await;
    assert_eq!(&last.into_body().collect().await.unwrap().to_bytes()[..], &data[99_995..]);
    let mut beyond = token_headers.to_vec();
    beyond.push(("range", "bytes=200000-"));
    assert_eq!(rig.send(request("GET", &uri, "203.0.113.5", &beyond, None)).await.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    let whole = rig.send(request("GET", &uri, "203.0.113.5", &token_headers, None)).await;
    assert_eq!((whole.status(), whole.headers()[header::CONTENT_LENGTH].to_str().unwrap().to_string()), (StatusCode::OK, "100000".to_string()));
    assert_eq!(whole.headers()[header::ACCEPT_RANGES], "bytes");
    assert_eq!(whole.into_body().collect().await.unwrap().to_bytes().len(), 100_000);

    // A direct local visit needs neither.
    let local = rig.send(request("GET", &uri, "127.0.0.1", &[("host", "127.0.0.1:3848"), ("range", "bytes=0-3")], None)).await;
    assert_eq!(local.status(), StatusCode::PARTIAL_CONTENT);
    // Only reads: a cookie does not open a state-changing route.
    let post = rig.send(request("POST", "/api/input/tap", "127.0.0.1", &with(&[("cookie", &cookie)]), Some("{}"))).await;
    assert_eq!(post.status(), StatusCode::UNAUTHORIZED);
    let _ = std::fs::remove_file(dir.join(&name));
}

#[tokio::test]
async fn the_csrf_header_is_allowed_by_the_cors_preflight() {
    let rig = rig(ProxyConfig::default());
    let preflight = request(
        "OPTIONS",
        "/api/account/passkeys/abc",
        "127.0.0.1",
        &[("origin", "http://localhost:3847"), ("access-control-request-method", "PATCH"), ("access-control-request-headers", "x-adboard-csrf,content-type")],
        None,
    );
    let response = rig.send(preflight).await;
    let allowed = response.headers()["access-control-allow-headers"].to_str().unwrap().to_string();
    assert!(allowed.contains("x-adboard-csrf"), "{allowed}");
    assert!(response.headers()["access-control-allow-methods"].to_str().unwrap().contains("PATCH"));
}

// ---- Settings page: the bypass switch and the reverse-proxy address ----

const LOCAL: [(&str, &str); 1] = [("host", "127.0.0.1:3848")];

fn local_put(rig_peer: &str, extra: &[(&str, &str)], body: serde_json::Value) -> Request<Body> {
    let mut headers = vec![("host", "127.0.0.1:3848"), ("x-adboard-csrf", "local")];
    headers.extend_from_slice(extra);
    request("PUT", "/api/auth/settings", rig_peer, &headers, Some(&body.to_string()))
}

#[tokio::test]
async fn settings_need_a_signed_in_visitor_the_csrf_header_and_the_password() {
    let file = settings_file();
    let rig = rig_access(EnvSettings::default(), &file);
    // Not signed in (a remote visitor): refused.
    let remote = rig.send(request("GET", "/api/auth/settings", "203.0.113.5", &[("host", "adboard.example.com")], None)).await;
    assert_eq!(remote.status(), StatusCode::UNAUTHORIZED);
    // A local visit can read them: defaults, nothing pinned.
    let state = json(rig.send(request("GET", "/api/auth/settings", "127.0.0.1", &LOCAL, None)).await).await;
    assert_eq!(state["effective"]["bypassMode"], "auto");
    assert_eq!(state["effective"]["bypassEffective"], true);
    assert_eq!(state["sources"]["trustProxy"]["kind"], "default");
    assert_eq!(state["detected"]["viaBypass"], true);
    // A change needs the CSRF header ...
    let no_csrf = rig.send(request("PUT", "/api/auth/settings", "127.0.0.1", &LOCAL, Some(r#"{"currentPassword":"x","bypassLocalhost":"off"}"#))).await;
    assert_eq!(no_csrf.status(), StatusCode::FORBIDDEN);
    // ... a same-origin request ...
    let cross = rig.send(local_put("127.0.0.1", &[("origin", "https://evil.example")], serde_json::json!({ "currentPassword": PASSWORD, "bypassLocalhost": "off" }))).await;
    assert_eq!(cross.status(), StatusCode::FORBIDDEN);
    // ... and the current password, even for the local admin.
    let wrong = rig.send(local_put("127.0.0.1", &[], serde_json::json!({ "currentPassword": "wrong password", "bypassLocalhost": "off" }))).await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    let missing = rig.send(local_put("127.0.0.1", &[], serde_json::json!({ "bypassLocalhost": "off" }))).await;
    assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);
    assert!(!file.exists(), "nothing was saved");
    let failed = rig.events("login_failed");
    assert_eq!(failed.len(), 2);
    assert!(failed[0]["reason"].as_str().unwrap().contains("access settings"));
    let still = rig.send(request("GET", "/api/bootstrap", "127.0.0.1", &LOCAL, None)).await;
    assert_eq!(still.status(), StatusCode::OK, "the bypass is unchanged");
}

#[tokio::test]
async fn a_saved_change_applies_to_the_next_request_and_survives_a_restart() {
    let file = settings_file();
    let rig = rig_access(EnvSettings::default(), &file);
    let saved = rig
        .send(local_put(
            "127.0.0.1",
            &[],
            serde_json::json!({ "currentPassword": PASSWORD, "bypassLocalhost": "off", "trustProxy": "loopback", "publicOrigin": "https://adboard.example.com/" }),
        ))
        .await;
    assert_eq!(saved.status(), StatusCode::OK);
    // The local admin who just proved the password stays signed in.
    let cookie = cookie_of(&saved);
    let state = json(saved).await;
    assert_eq!(state["effective"]["bypassEffective"], false);
    assert_eq!(state["effective"]["publicOrigin"], "https://adboard.example.com");
    assert_eq!(state["sources"]["publicOrigin"]["kind"], "saved");
    assert_eq!(state["changed"].as_array().unwrap().len(), 3);
    assert!(state["csrf"].as_str().unwrap() != "local");

    // The very next local request needs a sign-in; the cookie from the save still works.
    assert_eq!(rig.send(request("GET", "/api/bootstrap", "127.0.0.1", &LOCAL, None)).await.status(), StatusCode::UNAUTHORIZED);
    let with_cookie = rig.send(request("GET", "/api/bootstrap", "127.0.0.1", &[("host", "127.0.0.1:3848"), ("cookie", &cookie)], None)).await;
    assert_eq!(with_cookie.status(), StatusCode::OK);

    // The proxy on this computer is now believed, and cookies follow the https public address.
    let proxied = [("host", "127.0.0.1:3848"), ("origin", "https://adboard.example.com"), ("x-forwarded-for", "203.0.113.9"), ("x-forwarded-proto", "https")];
    let signed = rig.send(login("127.0.0.1", &proxied, PASSWORD)).await;
    assert!(signed.headers()[header::SET_COOKIE].to_str().unwrap().contains("Secure"));
    assert_eq!(rig.events("login_success").last().unwrap()["client_ip"], "203.0.113.9");
    // A direct visit over plain http from the LAN still gets a cookie it can keep.
    let lan = rig.send(login("192.168.1.20", &[("host", "192.168.1.5:3848"), ("origin", "http://192.168.1.5:3848")], PASSWORD)).await;
    assert_eq!(lan.status(), StatusCode::OK);
    assert!(!lan.headers()[header::SET_COOKIE].to_str().unwrap().contains("Secure"));

    // What changed is in the log, without the password.
    let log = rig.events("settings_changed");
    assert_eq!(log.len(), 1);
    let reason = log[0]["reason"].as_str().unwrap();
    assert!(reason.contains("public address: (not set) -> https://adboard.example.com") && reason.contains("trusted proxy: (not set) -> loopback"), "{reason}");
    assert!(!std::fs::read_to_string(&rig.log).unwrap().contains(PASSWORD));

    // A restart reads the file.
    let again = rig_access(EnvSettings::default(), &file);
    let boot = json(again.send(request("GET", "/api/auth/settings", "127.0.0.1", &[("host", "127.0.0.1:3848"), ("cookie", "")], None)).await).await;
    assert_eq!(boot["error"], "Sign in to ADBoard.", "the bypass is off after the restart too");
    let sessioned = signed_in_via(&again, &proxied).await;
    let state = json(again.send(request("GET", "/api/auth/settings", "127.0.0.1", &with_cookie_headers(&proxied, &sessioned), None)).await).await;
    assert_eq!((state["effective"]["trustProxy"].as_str(), state["effective"]["bypassMode"].as_str()), (Some("loopback"), Some("off")));
    let _ = std::fs::remove_file(&file);
}

async fn signed_in_via(rig: &Rig, headers: &[(&str, &str)]) -> String {
    let response = rig.send(login("127.0.0.1", headers, PASSWORD)).await;
    assert_eq!(response.status(), StatusCode::OK);
    cookie_of(&response)
}

fn with_cookie_headers<'a>(headers: &[(&'a str, &'a str)], cookie: &'a str) -> Vec<(&'a str, &'a str)> {
    let mut all = headers.to_vec();
    all.push(("cookie", cookie));
    all
}

#[tokio::test]
async fn a_setting_pinned_by_the_environment_cannot_be_changed_here() {
    let file = settings_file();
    let env = EnvSettings { trust_proxy: Some("2".into()), ..EnvSettings::default() };
    let rig = rig_access(env, &file);
    let state = json(rig.send(request("GET", "/api/auth/settings", "127.0.0.1", &[("host", "127.0.0.1")], None)).await).await;
    // The environment configured a proxy, so the automatic bypass is already off: this visit needs a sign-in.
    assert_eq!(state["error"], "Sign in to ADBoard.");
    let cookie = signed_in_via(&rig, &[("host", "127.0.0.1:3848"), ("origin", "http://127.0.0.1:3848")]).await;
    let csrf = json(rig.send(request("GET", "/api/session", "127.0.0.1", &with_cookie_headers(&LOCAL, &cookie), None)).await).await["csrf"].as_str().unwrap().to_string();
    let headers = [("host", "127.0.0.1:3848"), ("cookie", cookie.as_str()), ("x-adboard-csrf", csrf.as_str())];
    let state = json(rig.send(request("GET", "/api/auth/settings", "127.0.0.1", &headers, None)).await).await;
    assert_eq!(state["sources"]["trustProxy"], serde_json::json!({ "kind": "env", "name": "ADBOARD_TRUST_PROXY" }));
    assert_eq!(state["effective"]["trustProxy"], "2");
    assert_eq!(state["sources"]["publicOrigin"]["kind"], "default");

    let locked = rig.send(request("PUT", "/api/auth/settings", "127.0.0.1", &headers, Some(&serde_json::json!({ "currentPassword": PASSWORD, "trustProxy": "loopback" }).to_string()))).await;
    assert_eq!(locked.status(), StatusCode::CONFLICT);
    let message = json(locked).await;
    assert_eq!((message["variable"].as_str(), message["field"].as_str()), (Some("ADBOARD_TRUST_PROXY"), Some("trustProxy")));
    assert!(!file.exists());
    // The fields the environment leaves alone still work.
    let ok = rig.send(request("PUT", "/api/auth/settings", "127.0.0.1", &headers, Some(&serde_json::json!({ "currentPassword": PASSWORD, "publicOrigin": "https://adboard.example.com" }).to_string()))).await;
    assert_eq!(ok.status(), StatusCode::OK);
    assert!(std::fs::read_to_string(&file).unwrap().contains("adboard.example.com"));
    let _ = std::fs::remove_file(&file);
}

#[tokio::test]
async fn bad_values_are_reported_field_by_field_and_nothing_is_saved() {
    let file = settings_file();
    let rig = rig_access(EnvSettings::default(), &file);
    let bad = rig
        .send(local_put("127.0.0.1", &[], serde_json::json!({ "currentPassword": PASSWORD, "publicOrigin": "adboard.example.com", "trustProxy": "10.0.0.0/99", "rpId": "https://example.com" })))
        .await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let body = json(bad).await;
    let fields: Vec<&str> = body["fields"].as_array().unwrap().iter().map(|f| f["field"].as_str().unwrap()).collect();
    assert_eq!(fields, ["publicOrigin", "trustProxy", "rpId"]);
    assert!(body["error"].as_str().unwrap().contains("https://adboard.example.com"));
    assert!(!file.exists());
    let state = json(rig.send(request("GET", "/api/auth/settings", "127.0.0.1", &LOCAL, None)).await).await;
    assert_eq!(state["effective"]["publicOrigin"], "");
}

#[tokio::test]
async fn the_page_says_what_it_sees_and_warns_about_an_untrusted_proxy() {
    let file = settings_file();
    let rig = rig_access(EnvSettings::default(), &file);
    // Reached through a proxy on this computer that ADBoard has not been told to trust.
    let proxied = [("host", "127.0.0.1:3848"), ("origin", "http://127.0.0.1:3848"), ("x-forwarded-for", "203.0.113.9")];
    let cookie = signed_in_via(&rig, &proxied).await;
    let state = json(rig.send(request("GET", "/api/auth/settings", "127.0.0.1", &with_cookie_headers(&proxied, &cookie), None)).await).await;
    assert_eq!(state["detected"]["clientIp"], "127.0.0.1", "the forwarded address is not believed");
    assert_eq!((state["detected"]["forwardedPresent"].as_bool(), state["detected"]["proxyTrusted"].as_bool()), (Some(true), Some(false)));
    assert_eq!(state["detected"]["viaBypass"], false);
    let codes: Vec<&str> = state["warnings"].as_array().unwrap().iter().map(|w| w["code"].as_str().unwrap()).collect();
    assert!(codes.contains(&"proxy_not_trusted") && codes.contains(&"bypass_behind_proxy") && codes.contains(&"no_public_address"), "{codes:?}");
    let untrusted = state["warnings"].as_array().unwrap().iter().find(|w| w["code"] == "proxy_not_trusted").unwrap();
    assert_eq!(untrusted["suggest"]["trustProxy"], "loopback");
}

#[tokio::test]
async fn changing_the_passkey_domain_warns_that_existing_passkeys_stop_working() {
    let file = settings_file();
    let rig = rig_access(EnvSettings::default(), &file);
    let proxied = [("host", "127.0.0.1:3848"), ("origin", PUBLIC), ("x-forwarded-for", "203.0.113.9"), ("x-forwarded-proto", "https")];
    // Public address first (needs the proxy trusted so the forwarded headers apply; local visit still allowed).
    let saved = rig.send(local_put("127.0.0.1", &[], serde_json::json!({ "currentPassword": PASSWORD, "publicOrigin": PUBLIC, "trustProxy": "loopback", "bypassLocalhost": "on" }))).await;
    assert_eq!(saved.status(), StatusCode::OK);
    let cookie = signed_in_via(&rig, &proxied).await;
    let csrf = json(rig.send(request("GET", "/api/session", "127.0.0.1", &with_cookie_headers(&proxied, &cookie), None)).await).await["csrf"].as_str().unwrap().to_string();
    let authed = [("host", "127.0.0.1:3848"), ("origin", PUBLIC), ("x-forwarded-for", "203.0.113.9"), ("x-forwarded-proto", "https"), ("cookie", cookie.as_str()), ("x-adboard-csrf", csrf.as_str())];

    // Register a passkey for adboard.example.com.
    let options = json(rig.send(request("POST", "/api/account/passkeys/options", "127.0.0.1", &authed, Some("{}"))).await).await;
    let creation: CreationChallengeResponse = serde_json::from_value(options["options"].clone()).unwrap();
    let credential = SoftPasskey::new(true).do_registration(Url::parse(PUBLIC).unwrap(), creation).unwrap();
    let body = serde_json::json!({ "challengeId": options["challengeId"], "name": "key", "credential": credential }).to_string();
    assert_eq!(rig.send(request("POST", "/api/account/passkeys", "127.0.0.1", &authed, Some(&body))).await.status(), StatusCode::OK);

    // Moving to the parent domain invalidates it, and the page says so.
    let moved = rig
        .send(request("PUT", "/api/auth/settings", "127.0.0.1", &authed, Some(&serde_json::json!({ "currentPassword": PASSWORD, "rpId": "example.com" }).to_string())))
        .await;
    assert_eq!(moved.status(), StatusCode::OK);
    let state = json(moved).await;
    let codes: Vec<&str> = state["warnings"].as_array().unwrap().iter().map(|w| w["code"].as_str().unwrap()).collect();
    assert!(codes.contains(&"passkeys_domain_changed"), "{codes:?}");
    assert_eq!(state["detected"]["rpId"], "example.com");
    // An unrelated domain is refused before saving.
    let wrong = rig.send(request("PUT", "/api/auth/settings", "127.0.0.1", &authed, Some(&serde_json::json!({ "currentPassword": PASSWORD, "rpId": "other.org" }).to_string()))).await;
    assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
    let _ = std::fs::remove_file(&file);
}

// ---- Settings page: the MCP server ----

fn rig_mcp(env: crate::mcp::Env) -> (Rig, Arc<WebAuth>) {
    let state = state();
    let token = state.api_token().to_string();
    let log = log_file();
    let auth = WebAuth::new(Some(PASSWORD.into()), false)
        .with_mcp(crate::mcp::McpConfig::new(env, None))
        .with_log(AuthLog::with(Some(log.clone()), 1 << 20, 3, Duration::from_secs(600)));
    let auth = Arc::new(auth);
    let app = router_with_shared_auth(state, Arc::clone(&auth));
    (Rig { app, token, log }, auth)
}

fn mcp_send(method: &str, path: &str, body: serde_json::Value) -> Request<Body> {
    let headers = [("host", "127.0.0.1:3848"), ("x-adboard-csrf", "local")];
    request(method, path, "127.0.0.1", &headers, Some(&body.to_string()))
}

/// `tools/list` as an MCP client sends it.
async fn mcp_status(rig: &Rig, token: &str) -> StatusCode {
    let bearer = format!("Bearer {token}");
    let headers = [("host", "127.0.0.1:3848"), ("authorization", bearer.as_str()), ("content-type", "application/json"), ("accept", "application/json, text/event-stream"), ("mcp-protocol-version", "2025-11-25")];
    rig.send(request("POST", "/mcp", "127.0.0.1", &headers, Some(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#))).await.status()
}

#[tokio::test]
async fn the_mcp_server_is_switched_on_from_the_page_and_answers_at_once() {
    let (rig, auth) = rig_mcp(crate::mcp::Env::default());
    let admin = auth.users().primary_admin().unwrap().id;
    let remote = rig.send(request("GET", "/api/auth/mcp", "203.0.113.5", &[("host", "adboard.example.com")], None)).await;
    assert_eq!(remote.status(), StatusCode::UNAUTHORIZED);
    let state = json(rig.send(request("GET", "/api/auth/mcp", "127.0.0.1", &LOCAL, None)).await).await;
    assert_eq!((state["enabled"].as_bool(), state["control"].as_bool(), state["token"]["set"].as_bool()), (Some(false), Some(false), Some(false)), "{state}");
    assert_eq!(state["url"], "http://127.0.0.1:0/mcp");
    assert!(state["account"].is_null() && state["accounts"][0]["role"] == "global_admin", "{state}");
    assert_eq!(mcp_status(&rig, "anything-at-all-here").await, StatusCode::NOT_FOUND);

    // A change needs the CSRF header and the password, like the other sign-in settings.
    let on = serde_json::json!({ "currentPassword": PASSWORD, "enabled": true, "userId": admin });
    let no_csrf = rig.send(request("PUT", "/api/auth/mcp", "127.0.0.1", &LOCAL, Some(&on.to_string()))).await;
    assert_eq!(no_csrf.status(), StatusCode::FORBIDDEN);
    for (path, method) in [("/api/auth/mcp", "PUT"), ("/api/auth/mcp/token", "POST")] {
        let wrong = rig.send(mcp_send(method, path, serde_json::json!({ "currentPassword": "not it", "enabled": true }))).await;
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED, "{path}");
    }
    // It cannot be switched on with nothing for a client to use.
    let early = rig.send(mcp_send("PUT", "/api/auth/mcp", on.clone())).await;
    assert_eq!(early.status(), StatusCode::BAD_REQUEST);
    assert_eq!(json(early).await["fields"][0]["field"], "enabled");

    let made = rig.send(mcp_send("POST", "/api/auth/mcp/token", serde_json::json!({ "currentPassword": PASSWORD }))).await;
    assert_eq!(made.status(), StatusCode::OK);
    assert_eq!(made.headers()[header::CACHE_CONTROL], "no-store");
    let token = json(made).await["newToken"].as_str().unwrap().to_string();
    assert_eq!(token.len(), 64);
    let nobody = rig.send(mcp_send("PUT", "/api/auth/mcp", serde_json::json!({ "currentPassword": PASSWORD, "enabled": true }))).await;
    assert_eq!(json(nobody).await["fields"][0]["field"], "userId");
    assert_eq!(mcp_status(&rig, &token).await, StatusCode::NOT_FOUND, "still off");

    let saved = json(rig.send(mcp_send("PUT", "/api/auth/mcp", on)).await).await;
    assert_eq!((saved["enabled"].as_bool(), saved["account"]["username"].as_str()), (Some(true), Some("admin")), "{saved}");
    assert!(saved["problem"].is_null() && saved["changed"].as_array().unwrap().len() == 2, "{saved}");
    assert!(!saved.to_string().contains(&token), "the token is shown only once");
    assert_eq!(mcp_status(&rig, &token).await, StatusCode::OK);
    // Only `/mcp` goes through the MCP gate: every other address is answered as it was.
    let page = rig.send(request("GET", "/no-such-page", "127.0.0.1", &LOCAL, None)).await;
    assert_eq!(page.status(), StatusCode::NOT_FOUND);
    assert!(!text(page).await.contains("MCP"));

    // With other computers allowed, the address is the one this page was reached by.
    let open = json(rig.send(mcp_send("PUT", "/api/auth/mcp", serde_json::json!({ "currentPassword": PASSWORD, "remote": true }))).await).await;
    assert_eq!(open["url"], "http://127.0.0.1:3848/mcp");

    let next = json(rig.send(mcp_send("POST", "/api/auth/mcp/token", serde_json::json!({ "currentPassword": PASSWORD }))).await).await;
    assert_eq!(mcp_status(&rig, &token).await, StatusCode::UNAUTHORIZED, "the old token stopped working");
    assert_eq!(mcp_status(&rig, next["newToken"].as_str().unwrap()).await, StatusCode::OK);

    let log = std::fs::read_to_string(&rig.log).unwrap();
    assert!(log.contains("MCP: MCP server turned on") && log.contains("MCP: new token"), "{log}");
    assert!(!log.contains(&token) && !log.contains(PASSWORD));
}

#[tokio::test]
async fn mcp_settings_are_for_global_admins_and_the_environment_wins() {
    let env = crate::mcp::Env { control: Some(false), token: Some("from-the-environment-0123".into()), ..crate::mcp::Env::default() };
    let (rig, auth) = rig_mcp(env);
    let state = json(rig.send(request("GET", "/api/auth/mcp", "127.0.0.1", &LOCAL, None)).await).await;
    assert_eq!(state["sources"]["control"], serde_json::json!({ "kind": "env", "name": "ADBOARD_MCP_CONTROL" }));
    assert_eq!(state["token"]["set"], true);
    for (path, method, body, variable) in [
        ("/api/auth/mcp", "PUT", serde_json::json!({ "currentPassword": PASSWORD, "control": true }), "ADBOARD_MCP_CONTROL"),
        ("/api/auth/mcp/token", "POST", serde_json::json!({ "currentPassword": PASSWORD }), "ADBOARD_MCP_TOKEN"),
    ] {
        let locked = rig.send(mcp_send(method, path, body)).await;
        assert_eq!(locked.status(), StatusCode::CONFLICT, "{path}");
        assert_eq!(json(locked).await["variable"], variable);
    }

    let (standard, _) = auth
        .create_user(crate::users::NewUser {
            username: "sam".into(),
            display_name: String::new(),
            notes: String::new(),
            role: crate::users::Role::Standard,
            status: crate::users::Status::Active,
            password: Some(PASSWORD.into()),
            must_change_password: false,
        })
        .unwrap();
    let (session, csrf) = auth.create_session_for(&standard.id, "password");
    let cookie = format!("adboard_session={session}");
    let headers = [("host", "192.168.1.5:3848"), ("cookie", cookie.as_str()), ("x-adboard-csrf", csrf.as_str())];
    let read = rig.send(request("GET", "/api/auth/mcp", "192.168.1.9", &headers, None)).await;
    assert_eq!(read.status(), StatusCode::FORBIDDEN);
    let write = rig.send(request("POST", "/api/auth/mcp/token", "192.168.1.9", &headers, Some(&serde_json::json!({ "currentPassword": PASSWORD }).to_string()))).await;
    assert_eq!(write.status(), StatusCode::FORBIDDEN);
}

// ---- two-step sign-in ----

/// Accounts in a folder of their own, so the same ones can be opened again as after a restart.
struct TwoStepRig {
    dir: std::path::PathBuf,
    auth: Arc<WebAuth>,
    app: Router,
}

const LAN: &str = "192.168.1.20";
const LAN_HEADERS: [(&str, &str); 2] = [("host", "192.168.1.5:3848"), ("origin", "http://192.168.1.5:3848")];

impl TwoStepRig {
    fn open(dir: std::path::PathBuf) -> Self {
        let file = dir.join("auth.json");
        let auth = Arc::new(
            WebAuth::with_file(file.clone(), None, Some(PASSWORD.into()), false, false)
                .with_saved_sessions(file.with_extension("sessions.json"))
                .with_log(AuthLog::with(Some(dir.join("auth.jsonl")), 1 << 20, 3, Duration::from_secs(600))),
        );
        let app = router_with_shared_auth(state(), Arc::clone(&auth));
        Self { dir, auth, app }
    }

    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("adboard-two-step-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        Self::open(dir)
    }

    fn admin(&self) -> crate::users::User {
        self.auth.users().primary_admin().unwrap()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("auth.jsonl")).unwrap_or_default()
    }

    async fn post(&self, path: &str, extra: &[(&str, &str)], body: serde_json::Value) -> Response {
        let mut headers = LAN_HEADERS.to_vec();
        headers.extend_from_slice(extra);
        self.app.clone().oneshot(request("POST", path, LAN, &headers, Some(&body.to_string()))).await.unwrap()
    }

    async fn password(&self) -> Response {
        self.post("/api/login", &[], serde_json::json!({ "username": "admin", "password": PASSWORD })).await
    }

    /// Password accepted, code wanted: the challenge.
    async fn challenge(&self) -> String {
        let response = self.password().await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(response.headers().get(header::SET_COOKIE).is_none(), "no session before the code");
        let body = json(response).await;
        assert_eq!(body["codeRequired"], true);
        body["challenge"].as_str().unwrap().to_string()
    }

    async fn code(&self, challenge: &str, code: &str) -> Response {
        self.post("/api/login/code", &[], serde_json::json!({ "challenge": challenge, "code": code })).await
    }

    /// Turn it on through the routes. Returns the session it was done in (cookie, csrf) and the recovery codes.
    async fn turn_on(&self) -> (String, String, Vec<String>) {
        let response = self.password().await;
        assert_eq!(response.status(), StatusCode::OK);
        let cookie = cookie_of(&response);
        let csrf = json(response).await["csrf"].as_str().unwrap().to_string();
        let mine = [("cookie", cookie.as_str()), ("x-adboard-csrf", csrf.as_str())];
        let started = self.post("/api/account/two-step/setup", &mine, serde_json::json!({ "currentPassword": PASSWORD })).await;
        assert_eq!(started.status(), StatusCode::OK);
        assert_eq!(started.headers()[header::CACHE_CONTROL], "no-store");
        let started = json(started).await;
        assert!(started["svg"].as_str().unwrap().contains("<svg") && started["uri"].as_str().unwrap().starts_with("otpauth://totp/ADBoard:admin?secret="));
        assert!(!self.auth.needs_code(&self.admin()), "nothing is on before a code proves it");
        let secret = base32_decode(started["secret"].as_str().unwrap());
        let code = crate::totp::code_at(&secret, chrono::Utc::now().timestamp() as u64);
        let enabled = self.post("/api/account/two-step/enable", &mine, serde_json::json!({ "setupId": started["setupId"], "code": code })).await;
        assert_eq!(enabled.status(), StatusCode::OK);
        let codes = json(enabled).await["recoveryCodes"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect();
        (cookie, csrf, codes)
    }
}

impl Drop for TwoStepRig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn base32_decode(text: &str) -> Vec<u8> {
    let (mut out, mut buffer, mut bits) = (Vec::new(), 0u32, 0);
    for c in text.bytes() {
        let value = if c.is_ascii_uppercase() { c - b'A' } else { c - b'2' + 26 };
        buffer = (buffer << 5) | u32::from(value);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    out
}

#[tokio::test]
async fn with_two_step_sign_in_the_password_alone_opens_nothing() {
    let rig = TwoStepRig::new();
    let (cookie, _, codes) = rig.turn_on().await;
    assert_eq!(codes.len(), 10);
    let admin = rig.admin().id;

    let challenge = rig.challenge().await;
    // The code that finished the set-up is used up, and so is one that signed somebody in.
    rig.auth.totp.forget_last_step(&admin);
    let code = rig.auth.totp.code_now(&admin, 0);
    let wrong = if code == "000000" { "000001" } else { "000000" };
    let refused = rig.code(&challenge, wrong).await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert!(refused.headers().get(header::SET_COOKIE).is_none());
    assert_eq!(rig.code("made-up", &code).await.status(), StatusCode::UNAUTHORIZED);
    let good = rig.code(&challenge, &code).await;
    assert_eq!(good.status(), StatusCode::OK, "a typing mistake does not end the sign-in");
    let session = cookie_of(&good);
    let status = json(rig.app.clone().oneshot(request("GET", "/api/session", LAN, &[("cookie", &session)], None)).await.unwrap()).await;
    assert_eq!(status["authenticated"], true);

    // The same challenge and the same code do not work twice.
    let again = rig.code(&challenge, &code).await;
    assert_eq!((again.status(), json(again).await["expired"].clone()), (StatusCode::UNAUTHORIZED, serde_json::json!(true)));
    let second = rig.challenge().await;
    let replayed = rig.code(&second, &code).await;
    assert_eq!(replayed.status(), StatusCode::UNAUTHORIZED);
    assert!(text(replayed).await.contains("already used"));

    // A recovery code gets in once.
    let recovered = rig.code(&second, &codes[0].to_uppercase()).await;
    assert_eq!(json(recovered).await["recoveryCodesLeft"], 9);
    let third = rig.challenge().await;
    assert_eq!(rig.code(&third, &codes[0]).await.status(), StatusCode::UNAUTHORIZED);

    // What the page may know, and what never leaves: no secret, no code, no hash.
    let view = text(rig.app.clone().oneshot(request("GET", "/api/account/two-step", LAN, &[("cookie", &cookie)], None)).await.unwrap()).await;
    assert!(view.contains(r#""enabled":true"#) && view.contains(r#""recoveryCodesLeft":9"#) && !view.contains("secret"), "{view}");
    let log = rig.log();
    for event in ["two_step_enabled", "code_asked", "code_failed", "recovery_code_used", "login_success"] {
        assert!(log.contains(event), "{event}");
    }
    for private in [code.as_str(), codes[0].as_str(), codes[1].as_str(), PASSWORD, challenge.as_str()] {
        assert!(!log.contains(private), "the log holds no {private}");
    }
}

#[tokio::test]
async fn guessing_codes_is_held_back_like_guessing_passwords() {
    let rig = TwoStepRig::new();
    rig.turn_on().await;
    let admin = rig.admin().id;
    let challenge = rig.challenge().await;
    let real: Vec<String> = (0..2).map(|n| rig.auth.totp.code_now(&admin, n)).collect();
    let guesses = (0..).map(|n| format!("{n:06}")).filter(|g| !real.contains(g));
    let mut statuses = Vec::new();
    for guess in guesses.take(6) {
        // Knowing the password must not wipe the count between guesses.
        if statuses.len() == 3 {
            rig.challenge().await;
        }
        statuses.push(rig.code(&challenge, &guess).await.status().as_u16());
    }
    assert_eq!(statuses, [401, 401, 401, 401, 401, 429]);
    let blocked = rig.password().await;
    assert_eq!(blocked.status(), StatusCode::TOO_MANY_REQUESTS, "the account waits, whichever step is tried");
    assert!(rig.log().contains("rate_limited"));
}

#[tokio::test]
async fn turning_two_step_sign_in_on_or_off_needs_the_password_the_token_and_this_site() {
    let rig = TwoStepRig::new();
    let (cookie, csrf, _) = rig.turn_on().await;
    let password = || serde_json::json!({ "currentPassword": PASSWORD });
    for path in ["/api/account/two-step/setup", "/api/account/two-step/disable", "/api/account/two-step/recovery-codes"] {
        assert_eq!(rig.post(path, &[], password()).await.status(), StatusCode::UNAUTHORIZED, "{path} signed out");
        assert_eq!(rig.post(path, &[("cookie", &cookie)], password()).await.status(), StatusCode::FORBIDDEN, "{path} without the token");
        let foreign = [("host", "192.168.1.5:3848"), ("origin", "https://evil.example"), ("cookie", cookie.as_str()), ("x-adboard-csrf", csrf.as_str())];
        let sent = rig.app.clone().oneshot(request("POST", path, LAN, &foreign, Some(&password().to_string()))).await.unwrap();
        assert_eq!(sent.status(), StatusCode::FORBIDDEN, "{path} from another site");
        let mine = [("cookie", cookie.as_str()), ("x-adboard-csrf", csrf.as_str())];
        assert_eq!(rig.post(path, &mine, serde_json::json!({ "currentPassword": "not it" })).await.status(), StatusCode::UNAUTHORIZED, "{path} with a wrong password");
        rig.auth.limiter.success("user:admin");
        rig.auth.limiter.success(&format!("ip:{LAN}"));
    }
    let mine = [("cookie", cookie.as_str()), ("x-adboard-csrf", csrf.as_str())];
    assert_eq!(rig.post("/api/account/two-step/setup", &mine, password()).await.status(), StatusCode::CONFLICT, "already on");
    let renewed = json(rig.post("/api/account/two-step/recovery-codes", &mine, password()).await).await;
    assert_eq!(renewed["recoveryCodes"].as_array().unwrap().len(), 10);
    assert_eq!(rig.post("/api/account/two-step/disable", &mine, password()).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(rig.password().await.status(), StatusCode::OK, "the password is enough again");
}

#[tokio::test]
async fn sessions_and_two_step_sign_in_survive_a_restart_and_an_admin_can_let_somebody_back_in() {
    let rig = TwoStepRig::new();
    let (cookie, _, _) = rig.turn_on().await;
    let dir = rig.dir.clone();
    let restarted = TwoStepRig::open(dir.clone());
    std::mem::forget(rig); // its folder is still in use
    let session = |app: Router, cookie: String| async move {
        json(app.oneshot(request("GET", "/api/session", LAN, &[("cookie", &cookie)], None)).await.unwrap()).await["authenticated"].clone()
    };
    assert_eq!(session(restarted.app.clone(), cookie.clone()).await, true, "still signed in");
    let bootstrap = restarted.app.clone().oneshot(request("GET", "/api/bootstrap", LAN, &[("cookie", &cookie)], None)).await.unwrap();
    assert_eq!(bootstrap.status(), StatusCode::OK, "and the page gets a new API token");
    let token = json(bootstrap).await["token"].as_str().unwrap().to_string();

    // Somebody with two-step sign-in who lost the phone.
    let (ana, _) = restarted.auth.create_user(crate::users::NewUser {
        username: "ana".into(), display_name: String::new(), notes: String::new(), role: crate::users::Role::Standard,
        status: crate::users::Status::Active, password: Some(PASSWORD.into()), must_change_password: false,
    }).unwrap();
    restarted.auth.users().set_two_step(&ana.id, true).unwrap();
    let as_ana = serde_json::json!({ "username": "ana", "password": PASSWORD });
    assert_eq!(restarted.post("/api/login", &[], as_ana.clone()).await.status(), StatusCode::UNAUTHORIZED);
    let path = format!("/api/users/{}/two-step", ana.id);
    let reset = |token: String| {
        let (app, path) = (restarted.app.clone(), path.clone());
        async move { app.oneshot(request("DELETE", &path, LAN, &[("x-adboard-token", &token)], None)).await.unwrap().status() }
    };
    assert_eq!(reset(restarted.auth.token_for(&ana.id)).await, StatusCode::FORBIDDEN, "not by a Standard User");
    let listed = json(restarted.app.clone().oneshot(request("GET", "/api/users", LAN, &[("x-adboard-token", &token)], None)).await.unwrap()).await;
    assert!(listed["users"].as_array().unwrap().iter().all(|u| u["twoStep"] == true), "{listed}");
    assert_eq!(reset(token).await, StatusCode::NO_CONTENT);
    assert_eq!(restarted.post("/api/login", &[], as_ana).await.status(), StatusCode::OK);
    assert!(restarted.log().contains("two_step_reset"));

    // Disabling ends the saved session too.
    let admin = restarted.admin();
    restarted.auth.revoke_user(&admin.id);
    let last = TwoStepRig::open(dir);
    assert_eq!(session(last.app.clone(), cookie).await, false);
    drop(restarted);
}

#[tokio::test]
async fn a_setup_link_does_not_get_around_the_code_and_ends_older_sessions() {
    let rig = TwoStepRig::new();
    let (cookie, _, codes) = rig.turn_on().await;
    let link = rig.auth.users().issue_setup_token(&rig.admin().id).unwrap();
    let response = rig.post("/api/login/setup", &[], serde_json::json!({ "token": link, "password": "a brand new password" })).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(response.headers().get(header::SET_COOKIE).is_none());
    let challenge = json(response).await["challenge"].as_str().unwrap().to_string();
    let status = json(rig.app.clone().oneshot(request("GET", "/api/session", LAN, &[("cookie", &cookie)], None)).await.unwrap()).await;
    assert_eq!(status["authenticated"], false, "a browser signed in with the old password is out");
    assert_eq!(rig.code(&challenge, &codes[4]).await.status(), StatusCode::OK);

    // A password change while a sign-in waits for its code ends that sign-in.
    let waiting = json(rig.post("/api/login", &[], serde_json::json!({ "username": "admin", "password": "a brand new password" })).await).await;
    rig.auth.users().set_password(&rig.admin().id, "yet another password", false).unwrap();
    let late = rig.code(waiting["challenge"].as_str().unwrap(), &codes[5]).await;
    assert_eq!(json(late).await["expired"], true);
}
