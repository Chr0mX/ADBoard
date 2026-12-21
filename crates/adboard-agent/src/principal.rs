//! Who is making a request, as the authorization layer sees it.
//!
//! * `Server`: the shared server token. Mesh agents, scripts and installs that have no accounts use it; it can do everything.
//! * `LocalAdmin`: a direct visit from the ADBoard computer (the safe localhost bypass). Same powers as a Global Admin.
//! * `User`: a signed-in account, with the role it has right now (looked up per request, never cached in a token).

use crate::users::Role;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserRef {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub role: Role,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Principal {
    Server,
    LocalAdmin,
    User(Arc<UserRef>),
}

impl Principal {
    /// Global Admin powers: users, groups, the audit log, server-wide settings, and every phone.
    pub fn is_global_admin(&self) -> bool {
        match self {
            Principal::Server | Principal::LocalAdmin => true,
            Principal::User(user) => user.role == Role::GlobalAdmin,
        }
    }

    pub fn user_id(&self) -> Option<&str> {
        match self {
            Principal::User(user) => Some(&user.id),
            _ => None,
        }
    }

    /// For the log and error messages.
    pub fn name(&self) -> String {
        match self {
            Principal::Server => "server".into(),
            Principal::LocalAdmin => "local admin".into(),
            Principal::User(user) => user.username.clone(),
        }
    }
}
