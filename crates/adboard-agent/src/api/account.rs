//! Passkey sign-in, passkey management, "sign out other sessions" and the auth log.
use super::auth::*;
use super::*;
use crate::auth_log::{self, Entry};
use crate::passkeys;
use std::time::Duration;
use webauthn_rs::prelude::{PublicKeyCredential, RegisterPublicKeyCredential};

fn webauthn_for(auth: &WebAuth, ra: &RequestAuth) -> Result<webauthn_rs::Webauthn, Response> {
    passkeys::build(&auth.proxy.rp_id_for(&ra.client), &auth.proxy.origin_for(&ra.client))
        .map_err(|message| auth_error(StatusCode::BAD_REQUEST, &message))
}

fn options_burst(auth: &WebAuth, ra: &RequestAuth) -> Option<Response> {
    let key = format!("opts:{}", ra.client.ip_text());
    auth.limiter
        .burst(&key, 20, Duration::from_secs(60))
        .retry_after_secs()
        .map(too_many)
}

/// Public: the browser asks for a challenge before it shows the passkey prompt.
pub(super) async fn passkey_login_options(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
) -> Response {
    if !same_origin_ok(&auth, &ra, &headers) {
        return auth_error(StatusCode::FORBIDDEN, "This page's origin may not use ADBoard.");
    }
    if !auth.password_required() || auth.passkeys.count() == 0 {
        return auth_error(StatusCode::NOT_FOUND, "No passkey is registered. Use your password.");
    }
    if let Some(limited) = options_burst(&auth, &ra) {
        return limited;
    }
    let webauthn = match webauthn_for(&auth, &ra) {
        Ok(w) => w,
        Err(response) => return response,
    };
    match auth.passkeys.start_login(&webauthn) {
        Ok((challenge_id, options)) => Json(serde_json::json!({ "challengeId": challenge_id, "options": options })).into_response(),
        Err(message) => auth_error(StatusCode::BAD_REQUEST, &message),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PasskeyLoginBody {
    challenge_id: String,
    credential: PublicKeyCredential,
}

pub(super) async fn passkey_login_verify(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Json(body): Json<PasskeyLoginBody>,
) -> Response {
    if !same_origin_ok(&auth, &ra, &headers) {
        return auth_error(StatusCode::FORBIDDEN, "This page's origin may not use ADBoard.");
    }
    let username = auth.username().unwrap_or_default();
    let ip_key = format!("ip:{}", ra.client.ip_text());
    if let Some(wait) = blocked(&auth, std::slice::from_ref(&ip_key)) {
        auth.log.record(
            Entry::new(auth_log::RATE_LIMITED, "passkey", &username, &ra.client)
                .agent(&headers)
                .why(&format!("blocked for another {wait} s")),
        );
        return too_many(wait);
    }
    let webauthn = match webauthn_for(&auth, &ra) {
        Ok(w) => w,
        Err(response) => return response,
    };
    match auth.passkeys.finish_login(&webauthn, &body.challenge_id, &body.credential) {
        Ok(name) => {
            auth.log.record(
                Entry::new(auth_log::PASSKEY_LOGIN_SUCCESS, "passkey", &username, &ra.client)
                    .agent(&headers)
                    .why(&format!("passkey \"{name}\"")),
            );
            let (id, csrf) = auth.create_session_for("passkey");
            with_session_cookie(&auth, &ra, &id, Json(serde_json::json!({ "ok": true, "csrf": csrf })).into_response())
        }
        Err(reason) => {
            auth.limiter.failure(&ip_key);
            auth.log.record(
                Entry::new(auth_log::PASSKEY_LOGIN_FAILED, "passkey", &username, &ra.client)
                    .agent(&headers)
                    .why(&reason),
            );
            auth_error(StatusCode::UNAUTHORIZED, "The passkey did not work. Sign in with your password instead.")
        }
    }
}

pub(super) async fn passkeys_list(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
) -> Response {
    if let Err(denied) = require_actor(&auth, &ra, &headers, false) {
        return denied;
    }
    Json(serde_json::json!({
        "passkeys": auth.passkeys.list(),
        "max": passkeys::MAX_PASSKEYS,
        "sessions": auth.session_count(),
    }))
    .into_response()
}

pub(super) async fn passkey_register_options(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
) -> Response {
    let actor = match require_actor(&auth, &ra, &headers, true) {
        Ok(actor) => actor,
        Err(denied) => return denied,
    };
    let Some(username) = auth.username() else {
        return auth_error(StatusCode::BAD_REQUEST, "Set a password first; passkeys belong to the account.");
    };
    if let Some(limited) = options_burst(&auth, &ra) {
        return limited;
    }
    let webauthn = match webauthn_for(&auth, &ra) {
        Ok(w) => w,
        Err(response) => return response,
    };
    match auth.passkeys.start_registration(&webauthn, &username, &actor.owner()) {
        Ok((challenge_id, options)) => Json(serde_json::json!({ "challengeId": challenge_id, "options": options })).into_response(),
        Err(message) => auth_error(StatusCode::BAD_REQUEST, &message),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PasskeyRegisterBody {
    challenge_id: String,
    #[serde(default)]
    name: String,
    credential: RegisterPublicKeyCredential,
}

pub(super) async fn passkey_register_finish(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Json(body): Json<PasskeyRegisterBody>,
) -> Response {
    let actor = match require_actor(&auth, &ra, &headers, true) {
        Ok(actor) => actor,
        Err(denied) => return denied,
    };
    let webauthn = match webauthn_for(&auth, &ra) {
        Ok(w) => w,
        Err(response) => return response,
    };
    let username = auth.username().unwrap_or_default();
    match auth.passkeys.finish_registration(&webauthn, &body.challenge_id, &actor.owner(), &body.name, &body.credential) {
        Ok(view) => {
            auth.log.record(
                Entry::new(auth_log::PASSKEY_REGISTERED, "passkey", &username, &ra.client)
                    .agent(&headers)
                    .why(&format!("passkey \"{}\"", view.name)),
            );
            Json(view).into_response()
        }
        Err(message) => auth_error(StatusCode::BAD_REQUEST, &message),
    }
}

#[derive(serde::Deserialize)]
pub(super) struct RenameBody {
    name: String,
}

pub(super) async fn passkey_rename(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<RenameBody>,
) -> Response {
    if let Err(denied) = require_actor(&auth, &ra, &headers, true) {
        return denied;
    }
    match auth.passkeys.rename(&id, &body.name) {
        Ok(view) => Json(view).into_response(),
        Err(message) => auth_error(StatusCode::BAD_REQUEST, &message),
    }
}

pub(super) async fn passkey_remove(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(denied) = require_actor(&auth, &ra, &headers, true) {
        return denied;
    }
    match auth.passkeys.remove(&id) {
        Ok(name) => {
            auth.log.record(
                Entry::new(auth_log::PASSKEY_REMOVED, "passkey", &auth.username().unwrap_or_default(), &ra.client)
                    .agent(&headers)
                    .why(&format!("passkey \"{name}\"")),
            );
            StatusCode::NO_CONTENT.into_response()
        }
        Err(message) => auth_error(StatusCode::NOT_FOUND, &message),
    }
}

pub(super) async fn revoke_other_sessions(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
) -> Response {
    let actor = match require_actor(&auth, &ra, &headers, true) {
        Ok(actor) => actor,
        Err(denied) => return denied,
    };
    // A direct local visit has no session of its own, so every cookie session ends.
    let keep = if matches!(actor, Actor::Local) { String::new() } else { actor.owner() };
    let revoked = auth.revoke_others(&keep);
    Json(serde_json::json!({ "revoked": revoked })).into_response()
}

#[derive(serde::Deserialize, Default)]
pub(super) struct LogQuery {
    #[serde(default)]
    event: Option<String>,
    #[serde(default)]
    user: Option<String>,
    #[serde(default)]
    ip: Option<String>,
    #[serde(default)]
    page: usize,
    #[serde(default)]
    size: usize,
}

pub(super) async fn auth_log_list(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Query(query): Query<LogQuery>,
) -> Response {
    if let Err(denied) = require_actor(&auth, &ra, &headers, false) {
        return denied;
    }
    let page = auth.log.query(&auth_log::Query {
        event: query.event,
        user: query.user,
        ip: query.ip,
        page: query.page,
        size: query.size,
    });
    Json(serde_json::json!({ "events": auth_log::EVENTS, "page": page })).into_response()
}
