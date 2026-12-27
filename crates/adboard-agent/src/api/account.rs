//! Passkey sign-in, passkey management, two-step sign-in settings, "sign out other sessions" and the auth log.
use super::auth::*;
use super::*;
use crate::access_settings::{self, AccessSettings, Bypass, FieldError, Source};
use crate::auth_log::{self, Entry};
use crate::passkeys;
use std::time::Duration;
use webauthn_rs::prelude::{PublicKeyCredential, RegisterPublicKeyCredential};

fn webauthn_for(auth: &WebAuth, ra: &RequestAuth) -> Result<webauthn_rs::Webauthn, Response> {
    let proxy = auth.proxy();
    passkeys::build(&proxy.rp_id_for(&ra.client), &proxy.origin_for(&ra.client))
        .map_err(|message| auth_error(StatusCode::BAD_REQUEST, &message))
}

fn options_burst(auth: &WebAuth, ra: &RequestAuth) -> Option<Response> {
    let key = format!("opts:{}", ra.client.ip_text());
    auth.limiter
        .burst(&key, 20, Duration::from_secs(60))
        .retry_after_secs()
        .map(too_many)
}

#[derive(serde::Deserialize, Default)]
pub(super) struct PasskeyOptionsBody {
    #[serde(default)]
    username: Option<String>,
}

/// Public: the browser asks for a challenge before it shows the passkey prompt. With several accounts the person names
/// theirs first; with a single account no name is needed (as it always was).
pub(super) async fn passkey_login_options(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Json(body): Json<PasskeyOptionsBody>,
) -> Response {
    if !same_origin_ok(&auth, &ra, &headers) {
        return auth_error(StatusCode::FORBIDDEN, "This page's origin may not use ADBoard.");
    }
    let not_registered = || auth_error(StatusCode::NOT_FOUND, "No passkey is registered for this account. Use your password.");
    if !auth.password_required() {
        return not_registered();
    }
    let account = match body.username.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => auth.users().find(name),
        None => {
            let all = auth.users().list();
            if all.len() == 1 {
                all.into_iter().next()
            } else {
                return auth_error(StatusCode::BAD_REQUEST, "Enter your username first, then use the passkey.");
            }
        }
    };
    // An unknown, disabled or passkey-less name all answer the same.
    let Some(account) = account.filter(|u| u.is_active() && auth.passkeys.count(&u.id) > 0) else {
        return not_registered();
    };
    if let Some(limited) = options_burst(&auth, &ra) {
        return limited;
    }
    let webauthn = match webauthn_for(&auth, &ra) {
        Ok(w) => w,
        Err(response) => return response,
    };
    match auth.passkeys.start_login(&webauthn, &account.id) {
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
    let expected = auth.passkeys.pending_login_user(&body.challenge_id).and_then(|id| auth.users().get(&id));
    let username = expected.as_ref().map(|u| u.username.clone()).unwrap_or_default();
    let ip_key = ip_key(&ra);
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
    let outcome = auth
        .passkeys
        .finish_login(&webauthn, &body.challenge_id, &body.credential)
        .and_then(|(user_id, name)| match auth.users().get(&user_id) {
            Some(user) if user.is_active() => Ok((user, name)),
            _ => Err("This account is not available.".to_string()),
        });
    match outcome {
        Ok((user, name)) => {
            auth.log.record(
                Entry::new(auth_log::PASSKEY_LOGIN_SUCCESS, "passkey", &user.username, &ra.client)
                    .agent(&headers)
                    .why(&format!("passkey \"{name}\"")),
            );
            super::auth::signed_in_response(&auth, &ra, &user, "passkey", serde_json::Value::Null)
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
    let actor = match require_actor(&auth, &ra, &headers, false) {
        Ok(actor) => actor,
        Err(denied) => return denied,
    };
    let Some(account) = acting_user(&auth, &actor) else {
        return auth_error(StatusCode::UNAUTHORIZED, "Sign in to ADBoard.");
    };
    Json(serde_json::json!({
        "passkeys": auth.passkeys.list(&account.id),
        "max": passkeys::MAX_PASSKEYS,
        "sessions": auth.session_count_of(&account.id),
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
    let Some(account) = acting_user(&auth, &actor) else {
        return auth_error(StatusCode::BAD_REQUEST, "Set a password first; passkeys belong to an account.");
    };
    if let Some(limited) = options_burst(&auth, &ra) {
        return limited;
    }
    let webauthn = match webauthn_for(&auth, &ra) {
        Ok(w) => w,
        Err(response) => return response,
    };
    match auth.passkeys.start_registration(&webauthn, &account.id, &account.username, &actor.owner()) {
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
    let username = acting_user(&auth, &actor).map(|u| u.username).unwrap_or_default();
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
    let actor = match require_actor(&auth, &ra, &headers, true) {
        Ok(actor) => actor,
        Err(denied) => return denied,
    };
    let Some(account) = acting_user(&auth, &actor) else {
        return auth_error(StatusCode::UNAUTHORIZED, "Sign in to ADBoard.");
    };
    match auth.passkeys.rename(&account.id, &id, &body.name) {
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
    let actor = match require_actor(&auth, &ra, &headers, true) {
        Ok(actor) => actor,
        Err(denied) => return denied,
    };
    let Some(account) = acting_user(&auth, &actor) else {
        return auth_error(StatusCode::UNAUTHORIZED, "Sign in to ADBoard.");
    };
    match auth.passkeys.remove(&account.id, &id) {
        Ok(name) => {
            auth.log.record(
                Entry::new(auth_log::PASSKEY_REMOVED, "passkey", &account.username, &ra.client)
                    .agent(&headers)
                    .why(&format!("passkey \"{name}\"")),
            );
            StatusCode::NO_CONTENT.into_response()
        }
        Err(message) => auth_error(StatusCode::NOT_FOUND, &message),
    }
}

// ---- two-step sign-in (the sign-in itself is in `auth.rs`) ----

pub(super) async fn two_step_status(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
) -> Response {
    let actor = match require_actor(&auth, &ra, &headers, false) {
        Ok(actor) => actor,
        Err(denied) => return denied,
    };
    let Some(account) = acting_user(&auth, &actor) else {
        return auth_error(StatusCode::UNAUTHORIZED, "Sign in to ADBoard.");
    };
    let mut view = auth.totp.view(&account.id);
    // On in the account but not in its file: codes cannot work any more, and only turning it off helps.
    let damaged = account.two_step && !view.enabled;
    view.enabled |= damaged;
    let mut body = serde_json::json!(view);
    body["damaged"] = serde_json::json!(damaged);
    Json(body).into_response()
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PasswordBody {
    #[serde(default)]
    current_password: String,
}

/// Signed in, same origin, CSRF header, and the account's password again.
async fn proven_account(auth: &Arc<WebAuth>, ra: &RequestAuth, headers: &HeaderMap, password: &str, what: &str) -> Result<(Actor, crate::users::User), Response> {
    let actor = require_actor(auth, ra, headers, true)?;
    let account = acting_user(auth, &actor).ok_or_else(|| auth_error(StatusCode::BAD_REQUEST, "Set a password first; two-step sign-in belongs to an account."))?;
    verify_current_password(auth, ra, headers, &account, password, what).await?;
    Ok((actor, account))
}

pub(super) async fn two_step_setup(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Json(body): Json<PasswordBody>,
) -> Response {
    let (actor, account) = match proven_account(&auth, &ra, &headers, &body.current_password, "two-step sign-in").await {
        Ok(proven) => proven,
        Err(denied) => return denied,
    };
    if auth.needs_code(&account) {
        return auth_error(StatusCode::CONFLICT, "Two-step sign-in is already on. Turn it off first to set it up again.");
    }
    let (setup_id, secret) = auth.totp.start_setup(&account.id, &actor.owner());
    let uri = crate::totp::setup_uri(&account.username, &secret);
    match crate::adb::qr_svg(&uri) {
        Ok(svg) => no_store(Json(serde_json::json!({ "setupId": setup_id, "secret": secret, "uri": uri, "svg": svg })).into_response()),
        Err(message) => auth_error(StatusCode::INTERNAL_SERVER_ERROR, &message),
    }
}

/// A secret or a set of recovery codes, shown this once.
fn no_store(mut response: Response) -> Response {
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TwoStepEnableBody {
    setup_id: String,
    code: String,
}

/// The set-up was started with the password, in this session, a few minutes ago; a code from the app finishes it.
pub(super) async fn two_step_enable(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Json(body): Json<TwoStepEnableBody>,
) -> Response {
    let actor = match require_actor(&auth, &ra, &headers, true) {
        Ok(actor) => actor,
        Err(denied) => return denied,
    };
    let (user_id, codes) = match auth.totp.enable(&body.setup_id, &actor.owner(), &body.code) {
        Ok(done) => done,
        Err(message) => return auth_error(StatusCode::BAD_REQUEST, &message),
    };
    let user = match auth.users().set_two_step(&user_id, true) {
        Ok(user) => user,
        Err(message) => {
            let _ = auth.totp.remove(&user_id);
            return auth_error(StatusCode::INTERNAL_SERVER_ERROR, &message);
        }
    };
    auth.log.record(Entry::new(auth_log::TWO_STEP_ENABLED, "code", &user.username, &ra.client).agent(&headers));
    no_store(Json(serde_json::json!({ "recoveryCodes": codes })).into_response())
}

pub(super) async fn two_step_disable(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Json(body): Json<PasswordBody>,
) -> Response {
    let (_, account) = match proven_account(&auth, &ra, &headers, &body.current_password, "two-step sign-in").await {
        Ok(proven) => proven,
        Err(denied) => return denied,
    };
    match auth.end_two_step(&account.id) {
        Ok(on) => {
            if on {
                auth.log.record(Entry::new(auth_log::TWO_STEP_DISABLED, "password", &account.username, &ra.client).agent(&headers));
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Err(message) => auth_error(StatusCode::INTERNAL_SERVER_ERROR, &message),
    }
}

pub(super) async fn two_step_recovery_codes(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Json(body): Json<PasswordBody>,
) -> Response {
    let (_, account) = match proven_account(&auth, &ra, &headers, &body.current_password, "recovery codes").await {
        Ok(proven) => proven,
        Err(denied) => return denied,
    };
    match auth.totp.renew_recovery(&account.id) {
        Ok(codes) => {
            auth.log.record(Entry::new(auth_log::RECOVERY_CODES_RENEWED, "password", &account.username, &ra.client).agent(&headers));
            no_store(Json(serde_json::json!({ "recoveryCodes": codes })).into_response())
        }
        Err(message) => auth_error(StatusCode::BAD_REQUEST, &message),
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
    let Some(account) = acting_user(&auth, &actor) else {
        return auth_error(StatusCode::UNAUTHORIZED, "Sign in to ADBoard.");
    };
    // A direct local visit has no session of its own, so every cookie session of the account ends.
    let keep = if matches!(actor, Actor::Local) { String::new() } else { actor.owner() };
    let revoked = auth.revoke_others(&account.id, &keep);
    auth.bump_access();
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
    if let Err(denied) = require_admin(&auth, &ra, &headers, false) {
        return denied;
    }
    let page = auth.log.query(&auth_log::Query {
        event: query.event,
        user: query.user,
        ip: query.ip,
        page: query.page,
        size: query.size,
    });
    Json(serde_json::json!({ "events": &auth_log::EVENTS[..], "page": page })).into_response()
}

// ---- Access and proxy settings ----

fn warning(code: &str, level: &str, message: &str, suggest: serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "code": code, "level": level, "message": message, "suggest": suggest })
}

/// Everything the settings page shows: the saved and effective values, where each comes from, what ADBoard sees for this
/// very request, and advice about combinations that are risky or will not work.
fn access_state(auth: &WebAuth, ra: &RequestAuth, extra: Vec<serde_json::Value>) -> serde_json::Value {
    let resolved = auth.resolved_access();
    let proxy = auth.proxy();
    let client = &ra.client;
    let mut warnings = extra;
    if client.forwarded_present && !client.proxy_trusted {
        let socket = client.socket_text();
        let suggest = if client.socket_ip.is_some_and(|ip| ip.is_loopback()) { "loopback".to_string() } else { socket.clone() };
        warnings.push(warning(
            "proxy_not_trusted",
            "warn",
            &format!("This page came through a proxy ({socket}) that ADBoard does not trust, so the sign-in log shows the proxy's address, not the visitor's. Add the proxy under Trusted proxy."),
            serde_json::json!({ "trustProxy": suggest }),
        ));
    }
    if client.forwarded_present && proxy.bypass_localhost {
        warnings.push(warning(
            "bypass_behind_proxy",
            "warn",
            "Sign-in is skipped for visits from this computer, and ADBoard is reached through a proxy. A proxy on this computer that sends no X-Forwarded-For or X-Real-IP header would look like a local visit and let anyone in. Make the proxy send one, or turn this off.",
            serde_json::json!({ "bypassLocalhost": "off" }),
        ));
    }
    if client.forwarded_present && proxy.public_origin.is_none() {
        warnings.push(warning(
            "no_public_address",
            "info",
            "Set the public address so passkeys, secure cookies and sign-in links use the address people type.",
            serde_json::Value::Null,
        ));
    }
    serde_json::json!({
        "saved": auth.saved_access(),
        "effective": resolved.values,
        "sources": resolved.sources,
        "detected": {
            "clientIp": client.ip_text(),
            "socketIp": client.socket_text(),
            "forwardedPresent": client.forwarded_present,
            "forwarded": client.forwarded_raw,
            "proxyTrusted": client.proxy_trusted,
            "https": client.https,
            "origin": proxy.origin_for(client),
            "rpId": proxy.rp_id_for(client),
            "viaBypass": ra.bypass,
        },
        "passkeys": auth.passkeys.total(),
        "warnings": warnings,
    })
}

pub(super) async fn access_settings_get(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
) -> Response {
    if let Err(denied) = require_admin(&auth, &ra, &headers, false) {
        return denied;
    }
    Json(access_state(&auth, &ra, Vec::new())).into_response()
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AccessBody {
    #[serde(default)]
    current_password: String,
    public_origin: Option<String>,
    trust_proxy: Option<String>,
    rp_id: Option<String>,
    bypass_localhost: Option<Bypass>,
}

fn field_errors(errors: Vec<FieldError>) -> Response {
    let message = errors.first().map(|e| e.message.clone()).unwrap_or_default();
    (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": message, "fields": errors }))).into_response()
}

/// Save the settings. Needs a signed-in (or local) visitor, a same-origin request with the CSRF header, and the current
/// password again, because these decide who is let in. Applies to the next request; no restart.
pub(super) async fn access_settings_put(
    Extension(auth): Extension<Arc<WebAuth>>,
    Extension(ra): Extension<RequestAuth>,
    headers: HeaderMap,
    Json(body): Json<AccessBody>,
) -> Response {
    let actor = match require_admin(&auth, &ra, &headers, true) {
        Ok(actor) => actor,
        Err(denied) => return denied,
    };
    let Some(account) = acting_user(&auth, &actor) else {
        return auth_error(StatusCode::BAD_REQUEST, "Set a password first; these settings protect the account.");
    };
    let user = account.username.clone();
    if let Err(denied) = verify_current_password(&auth, &ra, &headers, &account, &body.current_password, "access settings").await {
        return denied;
    }
    let before = auth.resolved_access();
    let old_rp_id = auth.proxy().rp_id_for(&ra.client);

    // Fields the environment pins cannot be changed here.
    let locked = |source: Source| match source {
        Source::Env(variable) => Some(variable),
        _ => None,
    };
    let attempts = [
        ("publicOrigin", body.public_origin.is_some(), locked(before.sources.public_origin)),
        ("trustProxy", body.trust_proxy.is_some(), locked(before.sources.trust_proxy)),
        ("rpId", body.rp_id.is_some(), locked(before.sources.rp_id)),
        ("bypassLocalhost", body.bypass_localhost.is_some(), locked(before.sources.bypass_localhost)),
    ];
    if let Some((field, _, Some(variable))) = attempts.iter().find(|(_, sent, var)| *sent && var.is_some()) {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "error": format!("This is set by the {variable} environment variable on the ADBoard computer. Change it there."),
                "field": field,
                "variable": variable,
            })),
        )
            .into_response();
    }

    let mut next: AccessSettings = auth.saved_access();
    if let Some(value) = body.public_origin {
        next.public_origin = value;
    }
    if let Some(value) = body.trust_proxy {
        next.trust_proxy = value;
    }
    if let Some(value) = body.rp_id {
        next.rp_id = value;
    }
    if let Some(value) = body.bypass_localhost {
        next.bypass_localhost = value;
    }
    let env_public_host = auth.proxy().public_origin.as_ref().map(|o| o.host.clone());
    let normalized = match access_settings::validate(&next, env_public_host.as_deref().filter(|_| next.public_origin.trim().is_empty())) {
        Ok(settings) => settings,
        Err(errors) => return field_errors(errors),
    };
    let after = match auth.save_access(normalized) {
        Ok(resolved) => resolved,
        Err(message) => return auth_error(StatusCode::INTERNAL_SERVER_ERROR, &message),
    };

    let changes = access_settings::describe_changes(&before.values, &after.values);
    if !changes.is_empty() {
        auth.log.record(
            Entry::new(auth_log::SETTINGS_CHANGED, "password", &user, &ra.client)
                .agent(&headers)
                .why(&changes.join("; ")),
        );
    }
    let mut warnings = Vec::new();
    if auth.passkeys.total() > 0 && auth.proxy().rp_id_for(&ra.client) != old_rp_id {
        warnings.push(warning(
            "passkeys_domain_changed",
            "warn",
            "The passkey domain changed. Passkeys made for the old domain will not work until you add them again on the new address. Your password still works.",
            serde_json::Value::Null,
        ));
    }
    let mut state = access_state(&auth, &ra, warnings);
    state["changed"] = serde_json::json!(changes);

    // A local visit that just turned the skip-sign-in switch off is kept signed in: the password was just proven.
    if matches!(actor, Actor::Local) {
        let (id, csrf) = auth.create_session_for(&account.id, "password");
        state["csrf"] = serde_json::json!(csrf);
        return with_session_cookie(&auth, &ra, &id, Json(state).into_response());
    }
    Json(state).into_response()
}
