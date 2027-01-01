//! Authorization for everyone who is not a Global Admin (docs/auth.md, "Users and groups").
//!
//! Global Admins, the local admin and the shared server token skip all of this with one early return, so nothing about
//! their requests changes. For a Standard User three things apply:
//!
//! * [`authorize`] runs in front of every API and WebSocket route and decides from the method and path alone: admin-only,
//!   open to any signed-in user (the handler filters what it returns), tied to a phone named in the path or query, or
//!   tied to phones named in the body (the handler asks [`Ctx`] itself). A route nobody classified is admin-only: a new
//!   route cannot become reachable by accident, and a test fails until it is classified.
//! * [`Ctx`] is what a handler uses for phones named in a request body.
//! * A phone the user may not see answers exactly like a phone that does not exist, so nothing about it leaks.
//!
//! Every check is a few hash lookups on the access snapshot (no disk, no password work), so streams and pointer events pay
//! next to nothing.

use super::*;
use crate::access::{Level, Snapshot};
use crate::auth_log::{self, Entry};
use crate::principal::Principal;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;

/// How a route is protected from a Standard User.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    /// Any signed-in user; the handler filters its answer to what they may see.
    AnyUser,
    /// Global Admin (or local admin) only.
    Admin,
    /// The shared server token only (mesh agents).
    ServerOnly,
    /// A phone named in the path: the segment index (the path split on `/`, so `/api/sessions/x` has it at 3).
    PhonePath(usize, Level),
    /// A phone named in a query parameter.
    PhoneQuery(&'static str, Level),
    /// Phones named in the request body or headers: the handler checks them through [`Ctx`].
    PhoneBody,
    /// Staging area for uploads: someone who administers at least one phone.
    UploadAdmin,
    /// A file in the host Files folder: only the screenshots and recordings of a phone the person may control.
    CaptureFile,
    /// The handler authorizes (the user, group and phone management routes).
    SelfAuthorizing,
    /// Nobody classified it: admin only.
    Unclassified,
}

/// The one table that says how every route is protected. See the module docs.
pub(crate) fn classify(method: &Method, path: &str) -> Class {
    use Class::*;
    let seg: Vec<&str> = path.split('/').collect();
    let get = method == Method::GET;
    match seg.as_slice() {
        ["", "ws"] | ["", "ws", "events"] => AnyUser,
        ["", "ws", "agent"] => ServerOnly,
        ["", "ws", "devices", _, "video" | "audio"] => PhonePath(3, Level::View),
        ["", "ws", "devices", _, "logcat"] => PhonePath(3, Level::Admin),

        ["", "api", "devices"] | ["", "api", "hosts"] | ["", "api", "sessions"] => AnyUser,
        ["", "api", "devices", "wireless", ..] => Admin,
        // The handler answers only for phones this person may see (an unplugged one is not in the fleet).
        ["", "api", "devices", _, "info"] | ["", "api", "device-info"] => AnyUser,
        ["", "api", "devices", _, "virtual-display"] => PhonePath(3, Level::Admin),
        ["", "api", "virtual-display", ..] => Admin,
        ["", "api", "sessions", _] => PhonePath(3, Level::View),
        ["", "api", "sessions", _, "start"] => PhonePath(3, Level::View),
        ["", "api", "sessions", _, "stop" | "restart"] => PhonePath(3, Level::Control),

        ["", "api", "input", "tap" | "pointer" | "gesture" | "nav" | "text" | "key" | "refresh" | "install" | "clipboard"] => PhoneBody,
        ["", "api", "input", "clipboard", "pull"] => PhoneBody,
        // Starting names every phone in the body; the rest acts on the caller's own session, checked by the handler.
        ["", "api", "follow"] => if get { AnyUser } else { PhoneBody },
        ["", "api", "follow", _] | ["", "api", "follow", _, "steps"] | ["", "api", "follow", _, "followers", _] => SelfAuthorizing,
        ["", "api", "device", "command" | "push"] => PhoneBody,
        ["", "api", "device", "pull"] => PhoneQuery("deviceId", Level::Admin),
        ["", "api", "uploads", _] => UploadAdmin,
        ["", "api", "shizuku", "release"] => UploadAdmin,
        ["", "api", "node"] => if get { AnyUser } else { Admin },
        ["", "api", "controllers", ..] => Admin,
        ["", "api", "scrcpy", "options"] => if get { AnyUser } else { PhoneBody },

        ["", "api", "macro", "runs"] => if get { AnyUser } else { PhoneBody },
        ["", "api", "macro", "runs", _, _] => Admin,
        ["", "api", "macro", "devices", _, _] => PhonePath(4, Level::Control),
        ["", "api", "macro", "queue", _] | ["", "api", "macro", "cron"] => Admin,
        // The flow studio reads phone screens and prepares macro writes: admins only, like saving macros.
        ["", "api", "macro", "hooks", ..] => Admin,
        ["", "api", "macro", "validate" | "convert" | "snapshot" | "preview" | "template" | "locate"] => Admin,
        ["", "api", "ocr", "status"] => AnyUser,
        ["", "api", "ocr", "read"] => PhoneBody,
        ["", "api", "ocr", "settings"] => Admin,
        ["", "api", "diagnostics", "video"] => AnyUser,
        ["", "api", "diagnostics", "video-snapshot"] => Admin,

        ["", "api", "ios", "devices"] => AnyUser,
        ["", "api", "ios", "devices", _, "restart" | "home"] => PhonePath(4, Level::Control),
        ["", "api", "ios", "tools", ..] => Admin,

        ["", "api", "apps", "icon" | "meta"] => PhoneQuery("serial", Level::View),

        ["", "api", "events", ..] | ["", "api", "notifications", ..] | ["", "api", "rules", ..] | ["", "api", "quiet-cycle", ..] => Admin,
        ["", "api", "host", "files", "raw"] if get => CaptureFile,
        ["", "api", "host", ..] | ["", "api", "system", ..] => Admin,

        // Shared stores hold server-wide state. Standard users may read the macro library (with phones they cannot see
        // removed) so they can run macros; everything else, and every write, is admin only.
        ["", "api", "store", "macros"] => if get { AnyUser } else { Admin },
        ["", "api", "store", ..] => Admin,

        // Account management is the Global Admin's alone. Refusing here, before a body is read, means a Standard User
        // always gets the same clean 403 (and the denial is logged) whatever they send.
        ["", "api", "users", "directory"] => SelfAuthorizing,
        ["", "api", "users", ..] => Admin,
        ["", "api", "groups"] if !get => Admin,
        ["", "api", "groups", _] if method == Method::DELETE => Admin,
        ["", "api", "groups", ..] | ["", "api", "phones", ..] | ["", "api", "access", ..] => SelfAuthorizing,
        _ => Unclassified,
    }
}

/// Operations of `/api/device/command` that only read: they are not written to the audit log (the Files panel lists a
/// folder with one of them on every click).
pub(crate) fn op_is_read_only(op: &str) -> bool {
    matches!(op, "info" | "packages" | "packageList" | "appDetail" | "activities" | "status" | "files" | "filesDetail" | "diag" | "deviceInfo")
}

/// What a Standard User may do with each operation of `/api/device/command`. Unknown operations need Full Admin.
pub(crate) fn op_level(op: &str) -> Level {
    match op {
        "info" | "deviceInfo" | "packages" | "packageList" | "appDetail" | "activities" | "status" => Level::View,
        "screenshot" | "recordStart" | "recordStop" | "launch" | "forceStop" | "text" | "mute" | "rotate" | "tap" | "swipe" | "longPress"
        | "assistLaunch" => Level::Control,
        _ => Level::Admin,
    }
}

fn forbidden_json(message: &str, extra: serde_json::Value) -> Response {
    let mut body = serde_json::json!({ "error": message });
    if let (Some(map), Some(more)) = (body.as_object_mut(), extra.as_object()) {
        map.extend(more.clone());
    }
    (StatusCode::FORBIDDEN, Json(body)).into_response()
}

fn level_word(level: Level) -> &'static str {
    match level {
        Level::None => "none",
        Level::View => "view",
        Level::Control => "control",
        Level::Admin => "admin",
    }
}

/// Who is asking, and what is needed to answer for them.
pub(crate) struct Ctx {
    pub auth: Arc<WebAuth>,
    pub principal: Principal,
    pub client: crate::proxy::ClientInfo,
    pub(super) agent: Option<HeaderValue>,
}

impl<S: Send + Sync> FromRequestParts<S> for Ctx {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ctx::from_request_data(&parts.extensions, &parts.headers).ok_or_else(|| auth_error(StatusCode::UNAUTHORIZED, "Sign in to ADBoard."))
    }
}

impl Ctx {
    /// For a caller signed in some other way than a web request (the MCP server).
    pub(crate) fn new(auth: Arc<WebAuth>, principal: Principal, client: crate::proxy::ClientInfo, agent: Option<HeaderValue>) -> Self {
        Ctx { auth, principal, client, agent }
    }

    pub(crate) fn from_request_data(extensions: &axum::http::Extensions, headers: &HeaderMap) -> Option<Self> {
        let auth = extensions.get::<Arc<WebAuth>>()?.clone();
        let principal = extensions.get::<Principal>()?.clone();
        let ra = extensions.get::<RequestAuth>()?;
        Some(Ctx { auth, principal, client: ra.client.clone(), agent: headers.get(header::USER_AGENT).cloned() })
    }

    pub fn is_admin(&self) -> bool {
        self.principal.is_global_admin()
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.auth.access.snapshot()
    }

    fn log_denied(&self, target: &str, action: &str, reason: &str) {
        self.auth.log.record_denied(
            Entry::new(auth_log::ACCESS_DENIED, "token", &self.principal.name(), &self.client)
                .agent_value(self.agent.as_ref())
                .on(target)
                .doing(action)
                .why(reason),
        );
    }

    /// 404, exactly what a phone that does not exist gets.
    fn hidden(&self, key: &str, action: &str) -> Response {
        self.log_denied(key, action, "no access to this phone");
        (StatusCode::NOT_FOUND, Json(serde_json::json!({ "error": "No such phone." }))).into_response()
    }

    fn short(&self, id: &str, have: Level, need: Level, action: &str) -> Response {
        self.log_denied(id, action, &format!("has {}, needs {}", have.label(), need.label()));
        forbidden_json(
            &format!("You have {} access to this phone; this needs {}.", have.label(), need.label()),
            serde_json::json!({ "have": level_word(have), "need": level_word(need) }),
        )
    }

    /// Who owns this person's staged uploads: `server`, `local`, or the account id.
    pub fn owner_key(&self) -> String {
        match &self.principal {
            Principal::Server => "server".into(),
            Principal::LocalAdmin => "local".into(),
            Principal::User(user) => user.id.clone(),
        }
    }

    /// Note who did something that changes a phone or a file, and to what. Never the content: no typed text, shell
    /// command, clipboard or file bytes, only the kind of action, the phone or path, and whether it worked.
    pub fn audit(&self, event: &str, target: &str, action: &str, detail: &str) {
        let mut entry = Entry::new(event, "token", &self.principal.name(), &self.client)
            .agent_value(self.agent.as_ref())
            .on(target)
            .doing(action);
        if !detail.is_empty() {
            entry = entry.why(detail);
        }
        self.auth.log.record(entry);
    }

    /// Global Admin only.
    pub fn require_admin(&self, action: &str) -> Result<(), Response> {
        if self.is_admin() {
            return Ok(());
        }
        self.log_denied("", action, "needs a Global Admin");
        Err(forbidden_json("This needs a Global Admin.", serde_json::Value::Null))
    }

    /// Every phone named must be visible and at least at `need`. Global admins and the server pass untouched.
    pub async fn phones(&self, state: &AppState, keys: &[String], need: Level, action: &str) -> Result<(), Response> {
        if self.is_admin() {
            return Ok(());
        }
        let snap = self.snapshot();
        for key in keys {
            let Some(id) = state.phone_id(key).await else { return Err(self.hidden(key, action)) };
            let have = snap.level(&self.principal, &id);
            if have == Level::None {
                return Err(self.hidden(key, action));
            }
            if have < need {
                return Err(self.short(&id, have, need, action));
            }
        }
        Ok(())
    }

    pub async fn phone(&self, state: &AppState, key: &str, need: Level, action: &str) -> Result<(), Response> {
        self.phones(state, std::slice::from_ref(&key.to_string()), need, action).await
    }

    /// [`Ctx::phones`], for something that reaches the whole phone (its files, apps, settings or power) even when a
    /// virtual display was named. Access to the display alone is not access to the phone behind it.
    pub async fn whole_phones(&self, state: &AppState, keys: &[String], need: Level, action: &str) -> Result<(), Response> {
        self.phones(state, keys, need, action).await?;
        if self.is_admin() {
            return Ok(());
        }
        let snap = self.snapshot();
        for (phone, _) in keys.iter().filter_map(|key| crate::virtual_display::parse_display_key(key)) {
            let id = state.phone_id(phone).await.unwrap_or_default();
            let have = snap.level(&self.principal, &id);
            if have < need {
                self.log_denied(&id, action, &format!("has {} on the phone behind the display, needs {}", have.label(), need.label()));
                return Err(forbidden_json(
                    &format!("This acts on the whole phone, not only on its virtual display, and needs {} on the phone.", need.label()),
                    serde_json::json!({ "have": level_word(have), "need": level_word(need) }),
                ));
            }
        }
        Ok(())
    }
}

/// The folder of the phone a capture file belongs to: `Screenshots/<serial>/<file>`, with the few folders a macro may
/// put in between, or `Recordings/<serial>/<file>`, with no way to wander out of that folder. Anything else is not a
/// capture.
fn capture_serial(path: &str) -> Option<String> {
    if path.contains(['\\', '\0']) {
        return None;
    }
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        [kind @ ("Screenshots" | "Recordings"), serial, folders @ .., _]
            if folders.len() <= if *kind == "Screenshots" { crate::flow::schema::MAX_SUBFOLDERS } else { 0 }
                && !parts[1..].iter().any(|p| p.is_empty() || *p == "." || *p == "..") =>
        {
            Some((*serial).to_string())
        }
        _ => None,
    }
}

/// The serial a capture folder stands for: the same, unless this computer cannot have a folder of that name.
async fn phone_of_folder(state: &AppState, folder: String) -> String {
    if state.phone_id(&folder).await.is_some() {
        return folder;
    }
    state.list_devices().await.into_iter().map(|d| d.serial).find(|serial| crate::flow::shots::serial_folder(serial) == folder).unwrap_or(folder)
}

fn query_param(uri: &axum::http::Uri, name: &str) -> Option<String> {
    uri.query()?.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == name).then(|| percent_decode(value))
    })
}

/// The gate in front of every API and WebSocket route. See the module docs.
pub(super) async fn authorize(State(state): State<AppState>, request: Request, next: Next) -> Response {
    // Pages, open sign-in routes and anything without a principal are not handled here.
    let Some(principal) = request.extensions().get::<Principal>() else {
        return next.run(request).await;
    };
    if principal.is_global_admin() {
        return next.run(request).await;
    }
    let Some(ctx) = Ctx::from_request_data(request.extensions(), request.headers()) else {
        return auth_error(StatusCode::UNAUTHORIZED, "Sign in to ADBoard.");
    };
    let path = request.uri().path().to_string();
    let action = format!("{} {path}", request.method());
    let class = classify(request.method(), &path);
    if class == Class::PhoneBody {
        return body_guarded(&state, ctx, &path, &action, request, next).await;
    }
    let verdict: Result<(), Response> = match class {
        Class::AnyUser | Class::SelfAuthorizing | Class::PhoneBody => Ok(()),
        Class::Admin | Class::Unclassified => ctx.require_admin(&action),
        Class::ServerOnly => {
            ctx.log_denied("", &action, "server token only");
            Err(forbidden_json("This is for ADBoard's own agents.", serde_json::Value::Null))
        }
        // The Full Admin routes (the phone's log, adding a display) and the ones that read a phone's files and apps are
        // about the whole phone; the others are about one screen.
        Class::PhonePath(index, need) => match path.split('/').nth(index) {
            Some(key) if !key.is_empty() => {
                let key = percent_decode(key);
                if need == Level::Admin {
                    ctx.whole_phones(&state, &[key], need, &action).await
                } else {
                    ctx.phone(&state, &key, need, &action).await
                }
            }
            _ => Err(ctx.hidden("", &action)),
        },
        Class::PhoneQuery(name, need) => match query_param(request.uri(), name) {
            Some(key) if !key.is_empty() => ctx.whole_phones(&state, &[key], need, &action).await,
            _ => Err(ctx.hidden("", &action)),
        },
        Class::CaptureFile => match capture_serial(&query_param(request.uri(), "path").unwrap_or_default()) {
            // Taking a screenshot or recording needs Control, and so does fetching what it produced.
            Some(folder) => ctx.phone(&state, &phone_of_folder(&state, folder).await, Level::Control, &action).await,
            None => ctx.require_admin(&action),
        },
        Class::UploadAdmin => match &ctx.principal {
            Principal::User(user) if ctx.snapshot().admins_any(&user.id) => Ok(()),
            _ => ctx.require_admin(&action),
        },
    };
    match verdict {
        Ok(()) => next.run(request).await,
        Err(response) => response,
    }
}

/// How a route that names its phones in the body or headers is checked.
enum BodyRule {
    /// `targetIds` in the JSON body.
    Targets(Level),
    /// `targetIds` plus an `op` that decides the level.
    Command,
    /// `deviceIds` (a macro run).
    MacroRun,
    /// `deviceId` (read the screen).
    Ocr,
    /// The `x-adboard-targets` header (raw uploads: no body to read).
    HeaderTargets(Level),
}

fn body_rule(path: &str) -> BodyRule {
    match path {
        "/api/input/install" | "/api/device/push" => BodyRule::HeaderTargets(Level::Admin),
        "/api/device/command" => BodyRule::Command,
        "/api/scrcpy/options" => BodyRule::Targets(Level::Admin),
        "/api/macro/runs" => BodyRule::MacroRun,
        "/api/ocr/read" => BodyRule::Ocr,
        "/api/input/refresh" => BodyRule::Targets(Level::View),
        _ => BodyRule::Targets(Level::Control),
    }
}

/// Largest JSON body read to find the phones in it (a long macro is a few hundred KiB).
const MAX_GUARDED_BODY: usize = 8 * 1024 * 1024;

/// Does a macro force-stop an app before opening it (`restart` in an app step)? That closes it on every screen of the phone.
pub(crate) fn stops_an_app(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(map) => map.iter().any(|(key, inner)| (key == "restart" && *inner == true) || stops_an_app(inner)),
        serde_json::Value::Array(items) => items.iter().any(stops_an_app),
        _ => false,
    }
}

fn string_list(value: Option<&serde_json::Value>) -> Option<Vec<String>> {
    value?.as_array()?.iter().map(|v| v.as_str().map(str::to_string)).collect()
}

/// Check the phones a request names, then pass the request on with its body untouched.
async fn body_guarded(state: &AppState, ctx: Ctx, path: &str, action: &str, request: Request, next: Next) -> Response {
    let need_target = || (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "Name the phone this applies to." }))).into_response();
    match body_rule(path) {
        BodyRule::HeaderTargets(need) => {
            let ids: Vec<String> = request
                .headers()
                .get("x-adboard-targets")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if ids.is_empty() {
                return need_target();
            }
            // Installing an app and sending a file.
            if let Err(denied) = ctx.whole_phones(state, &ids, need, action).await {
                return denied;
            }
            next.run(request).await
        }
        rule => {
            let (parts, body) = request.into_parts();
            let Ok(bytes) = axum::body::to_bytes(body, MAX_GUARDED_BODY).await else {
                return (StatusCode::PAYLOAD_TOO_LARGE, Json(serde_json::json!({ "error": "The request is too large." }))).into_response();
            };
            let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
                return (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "The request is not valid JSON." }))).into_response();
            };
            // What the phone does for its virtual display (restart, files, apps, any shell line) needs access to the phone.
            let text = |name: &str| json.get(name).and_then(|v| v.as_str());
            let whole_phone = match rule {
                BodyRule::Command => crate::virtual_display::needs_the_phone(text("op").unwrap_or("").trim(), text("arg")),
                BodyRule::MacroRun => stops_an_app(&json),
                _ => false,
            };
            let (ids, need) = match rule {
                BodyRule::Targets(need) => (string_list(json.get("targetIds")), need),
                BodyRule::Command => (string_list(json.get("targetIds")), op_level(json.get("op").and_then(|v| v.as_str()).unwrap_or(""))),
                BodyRule::MacroRun => (string_list(json.get("deviceIds")), Level::Control),
                BodyRule::Ocr => (json.get("deviceId").and_then(|v| v.as_str()).map(|s| vec![s.to_string()]), Level::View),
                BodyRule::HeaderTargets(_) => unreachable!("handled above"),
            };
            let Some(ids) = ids.filter(|ids| !ids.is_empty()) else {
                return need_target();
            };
            let verdict = if whole_phone {
                ctx.whole_phones(state, &ids, need, action).await
            } else {
                ctx.phones(state, &ids, need, action).await
            };
            if let Err(denied) = verdict {
                return denied;
            }
            next.run(Request::from_parts(parts, axum::body::Body::from(bytes))).await
        }
    }
}

/// A phone as one user sees it: renamed if it was renamed, with its groups, notes and that user's access level and where
/// it comes from. `None` when the user may not see it at all.
pub(crate) fn device_json(snap: &Snapshot, principal: &Principal, device: &adboard_protocol::Device) -> Option<serde_json::Value> {
    let effective = snap.effective(principal, &device.id);
    if effective.level == Level::None {
        return None;
    }
    let mut value = serde_json::to_value(device).ok()?;
    let object = value.as_object_mut()?;
    if let Some(meta) = snap.meta(&device.id) {
        if !meta.name.is_empty() {
            object.insert("name".into(), serde_json::json!(meta.name));
        }
        if !meta.notes.is_empty() {
            object.insert("notes".into(), serde_json::json!(meta.notes));
        }
        if !meta.tags.is_empty() {
            object.insert("tags".into(), serde_json::json!(meta.tags));
        }
    }
    let groups = snap.groups_of(&device.id);
    if !groups.is_empty() {
        object.insert("groups".into(), serde_json::json!(groups));
    }
    object.insert("access".into(), serde_json::json!(effective));
    Some(value)
}

/// The phones this principal may see, as JSON (see [`device_json`]).
pub(crate) fn visible_devices(snap: &Snapshot, principal: &Principal, devices: &[adboard_protocol::Device]) -> Vec<serde_json::Value> {
    devices.iter().filter_map(|d| device_json(snap, principal, d)).collect()
}

/// Hosts that have at least one phone the principal may see, counting only those phones. Admins see them all.
pub(crate) async fn visible_hosts(state: &AppState, snap: &Snapshot, principal: &Principal, devices: &[adboard_protocol::Device]) -> Vec<adboard_protocol::HostInfo> {
    let hosts = state.list_hosts().await;
    if principal.is_global_admin() {
        return hosts;
    }
    let visible = visible_ids(snap, principal, devices);
    let mut counts: HashMap<String, usize> = HashMap::new();
    for device in devices.iter().filter(|d| visible.contains(&d.id)) {
        *counts.entry(device.effective_host_id().to_string()).or_default() += 1;
    }
    hosts
        .into_iter()
        .filter_map(|mut host| {
            let n = counts.get(&host.host_id).copied().unwrap_or(0);
            host.device_count = n;
            (n > 0).then_some(host)
        })
        .collect()
}

/// Stream sessions of the phones the principal may see.
pub(crate) async fn visible_sessions(state: &AppState, snap: &Snapshot, principal: &Principal, devices: &[adboard_protocol::Device]) -> Vec<SessionStatus> {
    let sessions = state.list_sessions().await;
    if principal.is_global_admin() {
        return sessions;
    }
    let visible = visible_ids(snap, principal, devices);
    let serials: std::collections::HashSet<&str> = devices.iter().filter(|d| visible.contains(&d.id)).map(|d| d.serial.as_str()).collect();
    sessions.into_iter().filter(|s| serials.contains(s.serial.as_str())).collect()
}

/// Ids of the phones this principal may see.
pub(crate) fn visible_ids(snap: &Snapshot, principal: &Principal, devices: &[adboard_protocol::Device]) -> std::collections::HashSet<String> {
    devices.iter().filter(|d| snap.level(principal, &d.id) > Level::None).map(|d| d.id.clone()).collect()
}

/// Drop the ids of phones the user cannot see from every `targetIds` list inside a stored document (the macro library
/// names the phones each macro runs on).
pub(crate) fn scrub_target_ids(value: &mut serde_json::Value, visible: &std::collections::HashSet<String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, inner) in map.iter_mut() {
                if key == "targetIds" {
                    if let Some(list) = inner.as_array_mut() {
                        list.retain(|id| id.as_str().is_some_and(|id| visible.contains(id)));
                    }
                } else {
                    scrub_target_ids(inner, visible);
                }
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(|item| scrub_target_ids(item, visible)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_route_registered_in_the_router_is_classified() {
        // Read the router's own source: a route added without a class fails here instead of shipping admin-only by
        // accident (or open, if someone changes the default).
        let source = include_str!("mod.rs");
        let mut checked = 0;
        for line in source.lines() {
            let Some(start) = line.find(".route(\"") else { continue };
            let rest = &line[start + 8..];
            let Some(end) = rest.find('"') else { continue };
            let pattern = &rest[..end];
            let sample = pattern.replace("{serial}", "s24").replace("{id}", "a1").replace("{key}", "k1").replace("{name}", "macros")
                .replace("{tab_id}", "t1").replace("{action}", "stop").replace("{device_id}", "s24").replace("{tool}", "adb");
            if !pattern.starts_with("/api/") && !pattern.starts_with("/ws") {
                continue; // pages and /health are public or gated by the page gate, not by this table
            }
            if matches!(pattern, "/health" | "/api/health" | "/api/bootstrap" | "/api/session" | "/api/login" | "/api/logout" | "/api/account/password") {
                continue; // open routes are handled before authorization
            }
            if pattern.starts_with("/api/login/") || pattern.starts_with("/api/account/") || pattern.starts_with("/api/auth/") {
                continue;
            }
            for method in [Method::GET, Method::POST, Method::PUT, Method::DELETE, Method::PATCH] {
                assert_ne!(classify(&method, &sample), Class::Unclassified, "{method} {pattern} has no class in api/guard.rs");
            }
            checked += 1;
        }
        assert!(checked > 40, "the scan found only {checked} routes");
    }

    #[test]
    fn classes_are_what_the_policy_says() {
        use Class::*;
        let c = |m: Method, p: &str| classify(&m, p);
        assert_eq!(c(Method::GET, "/api/devices"), AnyUser);
        assert_eq!(c(Method::GET, "/ws/devices/s24/video"), PhonePath(3, Level::View));
        assert_eq!(c(Method::GET, "/ws/devices/s24/logcat"), PhonePath(3, Level::Admin));
        assert_eq!(c(Method::POST, "/api/sessions/s24/start"), PhonePath(3, Level::View));
        assert_eq!(c(Method::POST, "/api/sessions/s24/restart"), PhonePath(3, Level::Control));
        assert_eq!(c(Method::POST, "/api/input/tap"), PhoneBody);
        assert_eq!(c(Method::GET, "/api/device/pull"), PhoneQuery("deviceId", Level::Admin));
        assert_eq!(c(Method::GET, "/api/host/files/raw"), CaptureFile);
        assert_eq!(c(Method::GET, "/api/host/files"), Admin);
        assert_eq!(c(Method::DELETE, "/api/host/files/raw"), Admin);
        assert_eq!(c(Method::GET, "/api/store/macros"), AnyUser);
        assert_eq!(c(Method::PUT, "/api/store/macros"), Admin);
        assert_eq!(c(Method::GET, "/api/store/desk"), Admin);
        assert_eq!(c(Method::GET, "/ws/agent"), ServerOnly);
        assert_eq!(c(Method::POST, "/api/devices/wireless"), Admin);
        assert_eq!(c(Method::GET, "/api/does-not-exist"), Unclassified);
        for path in ["/api/macro/validate", "/api/macro/convert", "/api/macro/snapshot", "/api/macro/preview"] {
            assert_eq!(c(Method::POST, path), Admin, "{path}");
        }
        assert_eq!(c(Method::GET, "/api/macro/devices/s24/stop"), PhonePath(4, Level::Control));
    }

    #[test]
    fn device_operations_map_to_levels() {
        for op in ["info", "packages", "appDetail"] {
            assert_eq!(op_level(op), Level::View, "{op}");
        }
        for op in ["screenshot", "recordStart", "recordStop", "launch", "forceStop", "text", "mute", "tap", "swipe", "longPress"] {
            assert_eq!(op_level(op), Level::Control, "{op}");
        }
        for op in ["shell", "uninstall", "clearData", "files", "mkdir", "delete", "rename", "displaySize", "push", "reboot", "shutdown", "restartAdb", "tweak", "intent", "stayAwake", "forcePortrait", "anythingNew"] {
            assert_eq!(op_level(op), Level::Admin, "{op}");
        }
        // Apps, Controls: each of these changes an app on the phone. `appState` reads like a question and is not one: it
        // suspends, disables and uninstalls.
        for op in ["appState", "appop", "permission", "standby", "batteryExempt", "netBlock"] {
            assert_eq!(op_level(op), Level::Admin, "{op}");
            assert!(!op_is_read_only(op), "{op} belongs in the log");
        }
    }

    #[test]
    fn only_a_phones_own_capture_files_name_a_phone() {
        assert_eq!(capture_serial("Screenshots/R5CW90ABC1/1700000000.png").as_deref(), Some("R5CW90ABC1"));
        assert_eq!(capture_serial("Recordings/R5CW90ABC1/1.mp4").as_deref(), Some("R5CW90ABC1"));
        assert_eq!(capture_serial("Screenshots/R5CW90ABC1/Farm/2026-01-02/a.png").as_deref(), Some("R5CW90ABC1"), "folders of a screenshot step");
        for bad in [
            "", "Screenshots", "Screenshots/R5", "Screenshots/R5/", "Screenshots//a.png", "Screenshots/R5/a/b/c/d/e.png", "Screenshots/R5/a/../b.png", "Screenshots/R5/../S2/b.png", "Screenshots/R5//b.png", "Recordings/R5/a/b.mp4",
            "Downloads/R5/a.png", "screenshots/R5/a.png", "/Screenshots/R5/a.png", "Screenshots/../x.png", "Screenshots/R5/..",
            "Screenshots/./a.png", "Screenshots\\R5\\a.png", "Screenshots/R5/a\0.png", "APKs/x.apk",
        ] {
            assert_eq!(capture_serial(bad), None, "{bad:?}");
        }
    }
}
