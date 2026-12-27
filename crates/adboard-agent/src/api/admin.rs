//! Managing users, groups and who may do what (docs/auth.md, "Users and groups").
//!
//! Users and group creation/deletion are for Global Admins. A Full Admin on one phone or one group manages exactly that
//! phone's or group's details and access list, and nothing else; nobody can grant access to a phone they cannot administer
//! themselves. Every change tells live connections (so access follows at once) and is written to the audit log with who
//! did it, to what, and from which address.
use super::guard::Ctx;
use super::*;
use crate::access::{Level, Snapshot, Target};
use crate::auth_log::{self, Entry};
use crate::principal::Principal;
use crate::users::{NewUser, Role as UserRole, Status, User, UserPatch};

fn err(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

fn ok_empty() -> Response {
    StatusCode::NO_CONTENT.into_response()
}

fn log(ctx: &Ctx, event: &str, subject: &str, target: &str, reason: &str) {
    ctx.auth.log.record(
        Entry::new(event, "admin", subject, &ctx.client)
            .agent_value(ctx.agent.as_ref())
            .by(&ctx.principal.name())
            .on(target)
            .why(reason),
    );
}

// ---- users ----

fn user_json(auth: &WebAuth, user: &User) -> serde_json::Value {
    let setup_pending = user.setup.as_ref().is_some_and(|s| chrono::DateTime::parse_from_rfc3339(&s.expires).is_ok_and(|t| t.with_timezone(&chrono::Utc) > chrono::Utc::now()));
    serde_json::json!({
        "id": user.id,
        "username": user.username,
        "displayName": user.display_name,
        "notes": user.notes,
        "role": user.role,
        "status": user.status,
        "mustChangePassword": user.must_change_password,
        "created": user.created,
        "lastLogin": user.last_login,
        "passkeys": auth.passkeys.count(&user.id),
        "twoStep": auth.needs_code(user),
        "sessions": auth.session_count_of(&user.id),
        "hasPassword": user.password.has_password(),
        "setupPending": setup_pending,
    })
}

pub(super) async fn users_list(ctx: Ctx) -> Response {
    if let Err(denied) = ctx.require_admin("list users") {
        return denied;
    }
    let users: Vec<serde_json::Value> = ctx.auth.users().list().iter().map(|u| user_json(&ctx.auth, u)).collect();
    Json(serde_json::json!({ "users": users })).into_response()
}

/// Names only, for the pickers a phone or group administrator uses to build an access list.
pub(super) async fn users_directory(ctx: Ctx) -> Response {
    let snap = ctx.snapshot();
    let allowed = ctx.is_admin()
        || matches!(&ctx.principal, Principal::User(u) if snap.admins_any(&u.id) || snap.manages_any_group(&u.id));
    if !allowed {
        return err(StatusCode::FORBIDDEN, "This needs Full Admin on a phone or group.");
    }
    let users: Vec<serde_json::Value> = ctx
        .auth
        .users()
        .list()
        .iter()
        .filter(|u| u.is_active() && !u.is_global_admin())
        .map(|u| serde_json::json!({ "id": u.id, "username": u.username, "displayName": u.display_name }))
        .collect();
    Json(serde_json::json!({ "users": users })).into_response()
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CreateUserBody {
    username: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    role: Option<UserRole>,
    #[serde(default)]
    status: Option<Status>,
    /// Omit it to give the person a one-time setup link instead.
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    must_change_password: bool,
}

pub(super) async fn user_create(ctx: Ctx, Json(body): Json<CreateUserBody>) -> Response {
    if let Err(denied) = ctx.require_admin("create user") {
        return denied;
    }
    let role = body.role.unwrap_or_default();
    let new = NewUser {
        username: body.username,
        display_name: body.display_name,
        notes: body.notes,
        role,
        status: body.status.unwrap_or_default(),
        password: body.password.filter(|p| !p.is_empty()),
        must_change_password: body.must_change_password,
    };
    match ctx.auth.users().create(new) {
        Ok((user, setup_token)) => {
            log(&ctx, auth_log::USER_CREATED, &user.username, &user.username, &format!("role {}, {}", role_word(user.role), if setup_token.is_some() { "setup link issued" } else { "password set" }));
            let mut value = user_json(&ctx.auth, &user);
            if let (Some(map), Some(token)) = (value.as_object_mut(), setup_token) {
                // Shown once; only a hash is kept.
                map.insert("setupToken".into(), serde_json::json!(token));
                map.insert("setupHours".into(), serde_json::json!(crate::users::SETUP_LINK_HOURS));
            }
            (StatusCode::CREATED, Json(value)).into_response()
        }
        Err(message) => err(StatusCode::BAD_REQUEST, &message),
    }
}

fn role_word(role: UserRole) -> &'static str {
    match role {
        UserRole::GlobalAdmin => "Global Admin",
        UserRole::Standard => "Standard",
    }
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct UpdateUserBody {
    username: Option<String>,
    display_name: Option<String>,
    notes: Option<String>,
    role: Option<UserRole>,
    status: Option<Status>,
    must_change_password: Option<bool>,
}

pub(super) async fn user_update(ctx: Ctx, Path(id): Path<String>, Json(body): Json<UpdateUserBody>) -> Response {
    if let Err(denied) = ctx.require_admin("update user") {
        return denied;
    }
    let Some(before) = ctx.auth.users().get(&id) else {
        return err(StatusCode::NOT_FOUND, "No such user.");
    };
    let patch = UserPatch {
        username: body.username,
        display_name: body.display_name,
        notes: body.notes,
        role: body.role,
        status: body.status,
        must_change_password: body.must_change_password,
    };
    let after = match ctx.auth.users().update(&id, patch) {
        Ok(user) => user,
        Err(message) => return err(StatusCode::BAD_REQUEST, &message),
    };
    let mut changes = Vec::new();
    if before.username != after.username {
        changes.push(format!("username: {} -> {}", before.username, after.username));
    }
    if before.display_name != after.display_name {
        changes.push("display name changed".to_string());
    }
    if before.notes != after.notes {
        changes.push("notes changed".to_string());
    }
    if before.role != after.role {
        changes.push(format!("role: {} -> {}", role_word(before.role), role_word(after.role)));
    }
    if before.must_change_password != after.must_change_password {
        changes.push(format!("must change password: {}", after.must_change_password));
    }
    if !changes.is_empty() {
        log(&ctx, auth_log::USER_UPDATED, &after.username, &after.username, &changes.join("; "));
    }
    if before.status != after.status {
        let (event, text) = if after.status == Status::Disabled { (auth_log::USER_DISABLED, "disabled") } else { (auth_log::USER_ENABLED, "enabled") };
        log(&ctx, event, &after.username, &after.username, text);
    }
    // Disabling ends their sessions, tokens and live connections now; a role change only needs live sockets to look again.
    if after.status == Status::Disabled && before.status != Status::Disabled {
        ctx.auth.revoke_user(&id);
    } else {
        ctx.auth.bump_access();
    }
    Json(user_json(&ctx.auth, &after)).into_response()
}

pub(super) async fn user_delete(ctx: Ctx, Path(id): Path<String>) -> Response {
    if let Err(denied) = ctx.require_admin("delete user") {
        return denied;
    }
    match ctx.auth.users().delete(&id) {
        Ok(user) => {
            ctx.auth.forget_user(&id);
            log(&ctx, auth_log::USER_DELETED, &user.username, &user.username, "account, passkeys and access removed");
            ok_empty()
        }
        Err(message) => err(if message == "No such user." { StatusCode::NOT_FOUND } else { StatusCode::CONFLICT }, &message),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ResetPasswordBody {
    password: String,
    #[serde(default)]
    must_change: bool,
}

pub(super) async fn user_reset_password(ctx: Ctx, Path(id): Path<String>, Json(body): Json<ResetPasswordBody>) -> Response {
    if let Err(denied) = ctx.require_admin("reset password") {
        return denied;
    }
    match ctx.auth.users().set_password(&id, &body.password, body.must_change) {
        Ok(user) => {
            // Whoever was signed in with the old password is signed out.
            ctx.auth.revoke_user(&id);
            log(&ctx, auth_log::PASSWORD_RESET, &user.username, &user.username, if body.must_change { "must choose a new one at next sign-in" } else { "set by an admin" });
            Json(user_json(&ctx.auth, &user)).into_response()
        }
        Err(message) => err(if message == "No such user." { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST }, &message),
    }
}

/// A fresh one-time link for a person who has no password yet, or who forgot theirs.
pub(super) async fn user_setup_link(ctx: Ctx, Path(id): Path<String>) -> Response {
    if let Err(denied) = ctx.require_admin("issue setup link") {
        return denied;
    }
    match ctx.auth.users().issue_setup_token(&id) {
        Ok(token) => {
            let name = ctx.auth.users().get(&id).map(|u| u.username).unwrap_or_default();
            log(&ctx, auth_log::PASSWORD_RESET, &name, &name, "one-time setup link issued");
            Json(serde_json::json!({ "setupToken": token, "hours": crate::users::SETUP_LINK_HOURS })).into_response()
        }
        Err(message) => err(StatusCode::NOT_FOUND, &message),
    }
}

pub(super) async fn user_passkeys(ctx: Ctx, Path(id): Path<String>) -> Response {
    if let Err(denied) = ctx.require_admin("list passkeys") {
        return denied;
    }
    if ctx.auth.users().get(&id).is_none() {
        return err(StatusCode::NOT_FOUND, "No such user.");
    }
    Json(serde_json::json!({ "passkeys": ctx.auth.passkeys.list(&id) })).into_response()
}

pub(super) async fn user_passkey_revoke(ctx: Ctx, Path((id, passkey)): Path<(String, String)>) -> Response {
    if let Err(denied) = ctx.require_admin("revoke passkey") {
        return denied;
    }
    let Some(user) = ctx.auth.users().get(&id) else {
        return err(StatusCode::NOT_FOUND, "No such user.");
    };
    match ctx.auth.passkeys.remove(&id, &passkey) {
        Ok(name) => {
            log(&ctx, auth_log::PASSKEY_REVOKED, &user.username, &user.username, &format!("passkey \"{name}\""));
            ok_empty()
        }
        Err(message) => err(StatusCode::NOT_FOUND, &message),
    }
}

/// For somebody who lost the phone and the recovery codes: the password alone signs them in again.
pub(super) async fn user_two_step_reset(ctx: Ctx, Path(id): Path<String>) -> Response {
    if let Err(denied) = ctx.require_admin("turn off two-step sign-in") {
        return denied;
    }
    let Some(user) = ctx.auth.users().get(&id) else {
        return err(StatusCode::NOT_FOUND, "No such user.");
    };
    match ctx.auth.end_two_step(&id) {
        Ok(true) => {
            log(&ctx, auth_log::TWO_STEP_RESET, &user.username, &user.username, "two-step sign-in turned off");
            ok_empty()
        }
        Ok(false) => ok_empty(),
        Err(message) => err(StatusCode::INTERNAL_SERVER_ERROR, &message),
    }
}

/// Every phone with what this user may do on it and where that comes from, plus the grants behind it.
pub(super) async fn user_access(State(state): State<AppState>, ctx: Ctx, Path(id): Path<String>) -> Response {
    if let Err(denied) = ctx.require_admin("view user access") {
        return denied;
    }
    let Some(user) = ctx.auth.users().get(&id) else {
        return err(StatusCode::NOT_FOUND, "No such user.");
    };
    let snap = ctx.snapshot();
    let grants = ctx.auth.access.grants();
    let devices = state.list_devices().await;
    let phones: Vec<serde_json::Value> = devices
        .iter()
        .map(|d| {
            let effective = if user.is_global_admin() { crate::access::Effective { level: Level::Admin, source: crate::access::Source::Global } } else { snap.effective_user(&id, &d.id) };
            let direct = grants.iter().find(|g| g.user_id == id && g.target == Target::Phone(d.id.clone())).map(|g| g.level);
            serde_json::json!({
                "id": d.id,
                "name": snap.meta(&d.id).filter(|m| !m.name.is_empty()).map(|m| m.name.clone()).unwrap_or_else(|| d.name.clone()),
                "model": d.model,
                "groups": snap.groups_of(&d.id),
                "effective": effective,
                "override": direct,
            })
        })
        .collect();
    let group_grants: Vec<serde_json::Value> = grants
        .iter()
        .filter(|g| g.user_id == id)
        .filter_map(|g| match &g.target {
            Target::Group(gid) => Some(serde_json::json!({ "groupId": gid, "level": g.level })),
            _ => None,
        })
        .collect();
    Json(serde_json::json!({ "user": user_json(&ctx.auth, &user), "phones": phones, "groupGrants": group_grants })).into_response()
}

// ---- grants (shared by phones and groups) ----

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GrantBody {
    user_id: String,
    /// `none`, `view`, `control`, `admin`; `null` removes the grant (a phone then follows its groups again).
    level: Option<Level>,
}

fn target_label(snap: &Snapshot, target: &Target, phone_name: Option<&str>) -> String {
    match target {
        Target::Phone(id) => match phone_name.or_else(|| snap.meta(id).map(|m| m.name.as_str()).filter(|n| !n.is_empty())) {
            Some(name) => format!("phone {name} ({id})"),
            None => format!("phone {id}"),
        },
        Target::Group(id) => format!("group {}", snap.group(id).map(|g| g.name.as_str()).unwrap_or(id)),
    }
}

/// The caller must administer exactly this phone or group. Returns the label to log.
async fn authorize_target(ctx: &Ctx, state: &AppState, target: &mut Target, action: &str) -> Result<(), Response> {
    match target {
        Target::Phone(key) => {
            ctx.phone(state, key, Level::Admin, action).await?;
            *key = state.phone_id(key).await.ok_or_else(|| err(StatusCode::NOT_FOUND, "No such phone."))?;
            Ok(())
        }
        Target::Group(id) => {
            let snap = ctx.snapshot();
            if snap.group(id).is_none() {
                return Err(err(StatusCode::NOT_FOUND, "No such group."));
            }
            if !snap.manages_group(&ctx.principal, id) {
                return Err(err(StatusCode::FORBIDDEN, "This needs Full Admin on the group."));
            }
            Ok(())
        }
    }
}

async fn apply_grant(ctx: &Ctx, state: &AppState, mut target: Target, body: GrantBody) -> Response {
    let action = "change access";
    if let Err(denied) = authorize_target(ctx, state, &mut target, action).await {
        return denied;
    }
    let Some(user) = ctx.auth.users().get(&body.user_id) else {
        return err(StatusCode::NOT_FOUND, "No such user.");
    };
    if user.is_global_admin() {
        return err(StatusCode::BAD_REQUEST, "Global Admins already have full access to everything.");
    }
    // A group grant of No Access means nothing (the highest level wins), so it is a removal.
    let new = match (&target, body.level) {
        (Target::Group(_), Some(Level::None)) => None,
        (_, other) => other,
    };
    let previous = match ctx.auth.access.set_grant(&user.id, target.clone(), new) {
        Ok(previous) => previous,
        Err(message) => return err(StatusCode::BAD_REQUEST, &message),
    };
    let snap = ctx.snapshot();
    let label = target_label(&snap, &target, None);
    let word = |l: Option<Level>| l.map(Level::label).unwrap_or("inherited / none");
    let event = match (previous, new) {
        (None, Some(_)) => Some(auth_log::PERMISSION_GRANTED),
        (Some(a), Some(b)) if a != b => Some(auth_log::PERMISSION_CHANGED),
        (Some(_), None) => Some(auth_log::PERMISSION_REVOKED),
        _ => None,
    };
    if let Some(event) = event {
        log(ctx, event, &user.username, &label, &format!("{} -> {}", word(previous), word(new)));
    }
    ctx.auth.bump_access();
    Json(serde_json::json!({ "userId": user.id, "level": new, "previous": previous })).into_response()
}

// ---- groups ----

fn group_json(snap: &Snapshot, group: &crate::access::Group, visible: Option<&std::collections::HashSet<String>>) -> serde_json::Value {
    let members: Vec<&String> = group.members.iter().filter(|m| visible.is_none_or(|v| v.contains(*m))).collect();
    serde_json::json!({ "id": group.id, "name": group.name, "color": group.color, "members": members, "memberCount": members.len(), "managed": snap.group(&group.id).is_some() })
}

pub(super) async fn groups_list(State(state): State<AppState>, ctx: Ctx) -> Response {
    let snap = ctx.snapshot();
    let all = ctx.auth.access.groups();
    // Everyone who administers something may pick from every group's name and colour (to put their phone in it).
    let may_list = ctx.is_admin() || matches!(&ctx.principal, Principal::User(u) if snap.admins_any(&u.id) || snap.manages_any_group(&u.id));
    if !may_list {
        return Json(serde_json::json!({ "groups": [], "directory": [] })).into_response();
    }
    let directory: Vec<serde_json::Value> = all.iter().map(|g| serde_json::json!({ "id": g.id, "name": g.name, "color": g.color })).collect();
    let devices = state.list_devices().await;
    let visible = super::guard::visible_ids(&snap, &ctx.principal, &devices);
    let groups: Vec<serde_json::Value> = all
        .iter()
        .filter(|g| snap.manages_group(&ctx.principal, &g.id))
        .map(|g| group_json(&snap, g, if ctx.is_admin() { None } else { Some(&visible) }))
        .collect();
    Json(serde_json::json!({ "groups": groups, "directory": directory })).into_response()
}

#[derive(serde::Deserialize)]
pub(super) struct GroupBody {
    name: Option<String>,
    color: Option<String>,
}

pub(super) async fn group_create(ctx: Ctx, Json(body): Json<GroupBody>) -> Response {
    if let Err(denied) = ctx.require_admin("create group") {
        return denied;
    }
    match ctx.auth.access.create_group(body.name.as_deref().unwrap_or(""), body.color.as_deref()) {
        Ok(group) => {
            log(&ctx, auth_log::GROUP_CREATED, "", &format!("group {}", group.name), &format!("colour {}", group.color));
            ctx.auth.bump_access();
            (StatusCode::CREATED, Json(serde_json::json!({ "id": group.id, "name": group.name, "color": group.color, "members": group.members }))).into_response()
        }
        Err(message) => err(StatusCode::BAD_REQUEST, &message),
    }
}

pub(super) async fn group_update(ctx: Ctx, Path(id): Path<String>, Json(body): Json<GroupBody>) -> Response {
    let snap = ctx.snapshot();
    if snap.group(&id).is_none() {
        return err(StatusCode::NOT_FOUND, "No such group.");
    }
    if !snap.manages_group(&ctx.principal, &id) {
        return err(StatusCode::FORBIDDEN, "This needs Full Admin on the group.");
    }
    match ctx.auth.access.update_group(&id, body.name.as_deref(), body.color.as_deref()) {
        Ok((group, changes)) => {
            if !changes.is_empty() {
                log(&ctx, auth_log::GROUP_UPDATED, "", &format!("group {}", group.name), &changes.join("; "));
            }
            ctx.auth.bump_access();
            Json(serde_json::json!({ "id": group.id, "name": group.name, "color": group.color })).into_response()
        }
        Err(message) => err(StatusCode::BAD_REQUEST, &message),
    }
}

pub(super) async fn group_delete(ctx: Ctx, Path(id): Path<String>) -> Response {
    if let Err(denied) = ctx.require_admin("delete group") {
        return denied;
    }
    match ctx.auth.access.delete_group(&id) {
        Ok(group) => {
            log(&ctx, auth_log::GROUP_DELETED, "", &format!("group {}", group.name), &format!("{} phones left it; its grants were removed", group.members.len()));
            ctx.auth.bump_access();
            ok_empty()
        }
        Err(message) => err(StatusCode::NOT_FOUND, &message),
    }
}

#[derive(serde::Deserialize)]
pub(super) struct MembersBody {
    #[serde(default)]
    add: Vec<String>,
    #[serde(default)]
    remove: Vec<String>,
}

pub(super) async fn group_members(State(state): State<AppState>, ctx: Ctx, Path(id): Path<String>, Json(body): Json<MembersBody>) -> Response {
    let snap = ctx.snapshot();
    let Some(group) = snap.group(&id).cloned() else {
        return err(StatusCode::NOT_FOUND, "No such group.");
    };
    if !snap.manages_group(&ctx.principal, &id) {
        return err(StatusCode::FORBIDDEN, "This needs Full Admin on the group.");
    }
    // Resolve the phones named (an id or a serial). A group administrator may only move phones they can see.
    let mut add = Vec::new();
    for key in &body.add {
        if let Err(denied) = ctx.phone(&state, key, Level::View, "add phone to group").await {
            return denied;
        }
        match state.phone_id(key).await {
            Some(phone) => add.push(phone),
            None => return err(StatusCode::NOT_FOUND, "No such phone."),
        }
    }
    let mut remove = Vec::new();
    for key in &body.remove {
        remove.push(state.phone_id(key).await.unwrap_or_else(|| key.clone()));
    }
    match ctx.auth.access.change_members(&id, &add, &remove) {
        Ok(change) => {
            let devices = state.list_devices().await;
            let name_of = |phone: &str| devices.iter().find(|d| d.id == phone).map(|d| d.name.clone()).unwrap_or_else(|| phone.to_string());
            for phone in &change.added {
                log(&ctx, auth_log::PHONE_GROUP_ADDED, "", &format!("phone {} ({phone})", name_of(phone)), &format!("added to group {}", group.name));
            }
            for phone in &change.removed {
                log(&ctx, auth_log::PHONE_GROUP_REMOVED, "", &format!("phone {} ({phone})", name_of(phone)), &format!("removed from group {}", group.name));
            }
            ctx.auth.bump_access();
            Json(serde_json::json!({ "added": change.added, "removed": change.removed })).into_response()
        }
        Err(message) => err(StatusCode::BAD_REQUEST, &message),
    }
}

/// Who has access through this group (for the group's access screen).
pub(super) async fn group_access(State(state): State<AppState>, ctx: Ctx, Path(id): Path<String>) -> Response {
    let mut target = Target::Group(id.clone());
    if let Err(denied) = authorize_target(&ctx, &state, &mut target, "view group access").await {
        return denied;
    }
    let grants = ctx.auth.access.grants();
    let users: Vec<serde_json::Value> = ctx
        .auth
        .users()
        .list()
        .iter()
        .filter(|u| !u.is_global_admin())
        .map(|u| {
            let level = grants.iter().find(|g| g.user_id == u.id && g.target == target).map(|g| g.level);
            serde_json::json!({ "id": u.id, "username": u.username, "displayName": u.display_name, "level": level })
        })
        .collect();
    Json(serde_json::json!({ "users": users })).into_response()
}

pub(super) async fn group_grant(State(state): State<AppState>, ctx: Ctx, Path(id): Path<String>, Json(body): Json<GrantBody>) -> Response {
    apply_grant(&ctx, &state, Target::Group(id), body).await
}

// ---- phones ----

/// Who has access to this phone, directly or through its groups (the phone's Access screen).
pub(super) async fn phone_access(State(state): State<AppState>, ctx: Ctx, Path(key): Path<String>) -> Response {
    let mut target = Target::Phone(key);
    if let Err(denied) = authorize_target(&ctx, &state, &mut target, "view phone access").await {
        return denied;
    }
    let Target::Phone(id) = &target else { unreachable!() };
    let snap = ctx.snapshot();
    let grants = ctx.auth.access.grants();
    let users: Vec<serde_json::Value> = ctx
        .auth
        .users()
        .list()
        .iter()
        .filter(|u| !u.is_global_admin())
        .map(|u| {
            let direct = grants.iter().find(|g| g.user_id == u.id && g.target == target).map(|g| g.level);
            serde_json::json!({
                "id": u.id, "username": u.username, "displayName": u.display_name,
                "override": direct, "effective": snap.effective_user(&u.id, id),
            })
        })
        .collect();
    let meta = snap.meta(id).cloned().unwrap_or_default();
    Json(serde_json::json!({ "phone": id, "users": users, "groups": snap.groups_of(id), "name": meta.name, "notes": meta.notes, "tags": meta.tags })).into_response()
}

pub(super) async fn phone_grant(State(state): State<AppState>, ctx: Ctx, Path(key): Path<String>, Json(body): Json<GrantBody>) -> Response {
    apply_grant(&ctx, &state, Target::Phone(key), body).await
}

#[derive(serde::Deserialize)]
pub(super) struct PhoneMetaBody {
    name: Option<String>,
    notes: Option<String>,
    tags: Option<Vec<String>>,
}

pub(super) async fn phone_meta(State(state): State<AppState>, ctx: Ctx, Path(key): Path<String>, Json(body): Json<PhoneMetaBody>) -> Response {
    if let Err(denied) = ctx.phone(&state, &key, Level::Admin, "edit phone details").await {
        return denied;
    }
    let Some(id) = state.phone_id(&key).await else { return err(StatusCode::NOT_FOUND, "No such phone.") };
    let saved = ctx.auth.access.set_phone_meta(&id, body.name.as_deref(), body.notes.as_deref()).and_then(|(meta, mut changes)| match &body.tags {
        Some(tags) => {
            let (meta, more) = ctx.auth.access.set_phone_tags(&id, tags)?;
            changes.extend(more);
            Ok((meta, changes))
        }
        None => Ok((meta, changes)),
    });
    match saved {
        Ok((meta, changes)) => {
            if !changes.is_empty() {
                log(&ctx, auth_log::PHONE_UPDATED, "", &format!("phone {id}"), &changes.join("; "));
            }
            ctx.auth.bump_access();
            Json(serde_json::json!({ "id": id, "name": meta.name, "notes": meta.notes, "tags": meta.tags })).into_response()
        }
        Err(message) => err(StatusCode::BAD_REQUEST, &message),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PhoneGroupsBody {
    group_ids: Vec<String>,
}

/// Replace the groups a phone is in. A phone's Full Admin may do this for their phone; the groups' own grants then apply.
pub(super) async fn phone_groups(State(state): State<AppState>, ctx: Ctx, Path(key): Path<String>, Json(body): Json<PhoneGroupsBody>) -> Response {
    if let Err(denied) = ctx.phone(&state, &key, Level::Admin, "change phone groups").await {
        return denied;
    }
    let Some(id) = state.phone_id(&key).await else { return err(StatusCode::NOT_FOUND, "No such phone.") };
    match ctx.auth.access.set_phone_groups(&id, &body.group_ids) {
        Ok((added, removed)) => {
            let snap = ctx.snapshot();
            let name = |g: &String| snap.group(g).map(|g| g.name.clone()).unwrap_or_else(|| g.clone());
            for g in &added {
                log(&ctx, auth_log::PHONE_GROUP_ADDED, "", &format!("phone {id}"), &format!("added to group {}", name(g)));
            }
            for g in &removed {
                log(&ctx, auth_log::PHONE_GROUP_REMOVED, "", &format!("phone {id}"), &format!("removed from group {}", name(g)));
            }
            ctx.auth.bump_access();
            Json(serde_json::json!({ "groups": ctx.snapshot().groups_of(&id) })).into_response()
        }
        Err(message) => err(StatusCode::BAD_REQUEST, &message),
    }
}
