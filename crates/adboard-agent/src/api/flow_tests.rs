//! The flow studio's routes and flow runs over HTTP, on the mock fleet.

use super::*;
use axum::body::Body;
use axum::extract::Request;
use http_body_util::BodyExt;
use tower::ServiceExt;

struct Rig {
    app: Router,
    token: String,
    phone: String,
}

impl Rig {
    async fn new() -> Self {
        let state = AppState::new(Role::Controller, "flow-api".into(), "flow-api".into(), 0, None);
        let token = state.api_token().to_string();
        let phone = state.list_devices().await.into_iter().find(|d| d.status == adboard_protocol::DeviceStatus::Online).unwrap().id;
        Rig { app: router_with_auth(state, WebAuth::new(None, false)), token, phone }
    }

    async fn call(&self, method: &str, path: &str, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header(TOKEN_HEADER, &self.token)
            .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 9999))))
            .body(Body::from(if body.is_null() { String::new() } else { body.to_string() }))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
    }

    /// The phone's run once it has ended.
    async fn finished(&self) -> serde_json::Value {
        for _ in 0..200 {
            let (_, view) = self.call("GET", "/api/macro/runs", serde_json::Value::Null).await;
            let run = view["runs"].as_array().and_then(|runs| runs.iter().find(|r| r["deviceId"] == self.phone.as_str())).cloned();
            if let Some(run) = run.filter(|r| r["finishedAt"].is_u64()) {
                return run;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("the run did not end");
    }
}

fn flow(text: &str, timeout_ms: u64) -> serde_json::Value {
    serde_json::json!({
        "schema": 2, "limits": { "maxSteps": 10, "maxRuntimeMs": 60000 },
        "steps": [{ "id": "a", "kind": "act", "match": { "texts": [text] }, "action": { "type": "tapMatch" }, "timeoutMs": timeout_ms }]
    })
}

fn tab(id: &str, flow: serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "id": id, "name": id, "reference": { "width": 1080, "height": 2400 }, "stop": { "mode": "cycles", "cycles": 1 }, "steps": [], "flow": flow })
}

#[tokio::test]
async fn validate_convert_snapshot_and_preview() {
    let rig = Rig::new().await;
    let (status, out) = rig.call("POST", "/api/macro/validate", serde_json::json!({ "flow": flow("Sign in", 1000) })).await;
    assert_eq!((status, out["ok"].as_bool()), (StatusCode::OK, Some(true)), "{out}");
    let (_, out) = rig.call("POST", "/api/macro/validate", serde_json::json!({ "flow": { "schema": 2, "steps": [] } })).await;
    assert_eq!(out["ok"], false);
    assert!(out["issues"].as_array().unwrap().iter().any(|i| i["field"] == "limits.maxSteps"), "{out}");

    let old = serde_json::json!({ "id": "o", "name": "Old", "reference": { "width": 1000, "height": 2000 }, "stop": { "mode": "cycles", "cycles": 1 },
        "steps": [{ "id": "s", "fingers": [{ "x": 500, "y": 1000 }] }] });
    let (status, out) = rig.call("POST", "/api/macro/convert", serde_json::json!({ "tab": old })).await;
    assert_eq!((status, out["flow"]["steps"][0]["action"]["point"]["x"].as_f64()), (StatusCode::OK, Some(0.5)), "{out}");
    let two_fingers = serde_json::json!({ "id": "o", "reference": { "width": 1000, "height": 2000 }, "stop": { "mode": "cycles" },
        "steps": [{ "id": "s", "fingers": [{ "x": 1, "y": 1 }, { "x": 2, "y": 2 }] }] });
    let (status, out) = rig.call("POST", "/api/macro/convert", serde_json::json!({ "tab": two_fingers })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(out["refused"][0].as_str().unwrap().contains("multi-touch"), "{out}");

    let (status, shot) = rig.call("POST", "/api/macro/snapshot", serde_json::json!({ "deviceId": rig.phone })).await;
    assert_eq!(status, StatusCode::OK, "{shot}");
    assert!(shot["image"].as_str().unwrap().starts_with("data:image/png;base64,"));
    let roi = serde_json::json!({ "x": 0, "y": 0.5, "width": 1, "height": 0.5 });
    let body = serde_json::json!({ "snapshotId": shot["snapshotId"], "roi": roi, "match": { "texts": ["sign 1n"], "mode": "fuzzy" } });
    let (status, out) = rig.call("POST", "/api/macro/preview", body).await;
    assert_eq!(status, StatusCode::OK, "{out}");
    assert_eq!(out["lines"].as_array().unwrap().len(), 3, "only the lines in the area: {out}");
    assert_eq!(out["matches"][0]["text"], "Sign in");
    assert!(out["matches"][0]["box"]["width"].as_f64().unwrap() > 0.0 && out["matches"][0]["confidence"].is_null());
    let (status, _) = rig.call("POST", "/api/macro/preview", serde_json::json!({ "snapshotId": "shot-nope" })).await;
    assert_eq!(status, StatusCode::GONE);
    let bad = serde_json::json!({ "snapshotId": shot["snapshotId"], "match": { "texts": ["("], "mode": "regex" } });
    assert_eq!(rig.call("POST", "/api/macro/preview", bad).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(rig.call("POST", "/api/macro/snapshot", serde_json::json!({ "deviceId": "nope" })).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn flow_runs_start_dry_live_and_stop_over_http() {
    let rig = Rig::new().await;
    let start = format!("/api/macro/devices/{}/start", rig.phone);

    let (status, out) = rig.call("POST", &start, serde_json::json!({ "tab": tab("dry", flow("Sign in", 1000)), "dryRun": true })).await;
    assert_eq!(status, StatusCode::OK, "{out}");
    let run = rig.finished().await;
    assert_eq!((run["status"].as_str(), run["dryRun"].as_bool()), (Some("done"), Some(true)), "{run}");

    let (status, _) = rig.call("POST", &start, serde_json::json!({ "tab": tab("live", flow("Sign in", 1000)) })).await;
    assert_eq!(status, StatusCode::OK);
    let run = rig.finished().await;
    assert_eq!((run["status"].as_str(), run["touches"].as_u64(), run["flow"]["reason"].as_str()), (Some("done"), Some(1), Some("completed")), "{run}");
    assert!(run.get("dryRun").is_none());

    // An invalid flow and a dry run of an original macro are refused outright.
    let (status, out) = rig.call("POST", &start, serde_json::json!({ "tab": tab("bad", serde_json::json!({ "schema": 2, "steps": [] })) })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(out["error"].as_str().unwrap().contains("not valid"), "{out}");
    let mut original = tab("old", serde_json::Value::Null);
    original["steps"] = serde_json::json!([{ "id": "s", "fingers": [{ "x": 1, "y": 1 }] }]);
    let (status, out) = rig.call("POST", &start, serde_json::json!({ "tab": original, "dryRun": true })).await;
    assert_eq!((status, out["error"].as_str()), (StatusCode::BAD_REQUEST, Some("Only flow macros have a dry run")));
    let (status, out) = rig.call("POST", "/api/macro/runs", serde_json::json!({ "tab": original, "deviceIds": [rig.phone], "dryRun": true })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{out}");

    let long = tab("long", flow("Never shown", 60_000));
    assert_eq!(rig.call("POST", &start, serde_json::json!({ "tab": long.clone() })).await.0, StatusCode::OK);
    let (status, out) = rig.call("POST", &start, serde_json::json!({ "tab": long })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{out}");
    let (status, out) = rig.call("POST", &format!("/api/macro/devices/{}/stop", rig.phone), serde_json::Value::Null).await;
    assert_eq!((status, out["ok"].as_bool()), (StatusCode::OK, Some(true)));
    assert_eq!(rig.finished().await["status"], "stopped");
}
