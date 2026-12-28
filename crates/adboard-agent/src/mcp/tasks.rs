//! The Tasks extension (`io.modelcontextprotocol/tasks`), through `rmcp`'s task manager: for a client that declares it,
//! a call that can take long answers at once with a task, which is then polled with `tasks/get` and ended with
//! `tasks/cancel`. Other clients wait for the answer as before.
//!
//! A task belongs to the account that made it, and every look at it asks again whether that account still has the
//! phone.

use super::errors::{Code, ToolError};
use super::{Caller, Context};
use crate::access::Level;
use rmcp::model::ErrorData;
use rmcp::task_manager::TaskManager;
use std::collections::HashMap;
use std::sync::Mutex;

/// The calls that may become tasks.
pub const TASKABLE: [&str; 5] = ["wait_for_text", "wait_until_gone", "wait_for_element", "install_apk", "start_recording"];
/// Unfinished tasks of one account.
const MAX_RUNNING: usize = 8;
/// Longer than the longest of them (a ten minute recording, and saving it).
pub const TTL_MS: u64 = 20 * 60 * 1000;

/// Whose a task is, and what it was made with access to.
#[derive(Clone)]
struct Owned {
    owner: String,
    device_id: String,
    need: Level,
}

#[derive(Default)]
pub struct Tasks {
    pub manager: TaskManager,
    owned: Mutex<HashMap<String, Owned>>,
}

/// What a task's tool needed of its phone.
pub fn needs(tool: &str) -> Level {
    match tool {
        "install_apk" => Level::Admin,
        "start_recording" => Level::Control,
        _ => Level::View,
    }
}

impl Tasks {
    fn owned(&self) -> std::sync::MutexGuard<'_, HashMap<String, Owned>> {
        self.owned.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Room for one more of this account's? Forgets the tasks the manager dropped.
    pub fn room(&self, owner: &str) -> Result<(), ToolError> {
        let mut owned = self.owned();
        let mut running = 0;
        owned.retain(|id, task| match self.manager.get_task(id) {
            Ok(state) => {
                running += usize::from(task.owner == owner && !state.status().is_terminal());
                true
            }
            Err(_) => false,
        });
        if running >= MAX_RUNNING {
            return Err(ToolError::new(Code::RateLimited, "Too many tasks are running. Wait for one to end, or cancel one."));
        }
        Ok(())
    }

    pub fn record(&self, task_id: &str, owner: String, device_id: String, need: Level) {
        self.owned().insert(task_id.to_string(), Owned { owner, device_id, need });
    }

    /// May this caller see task `task_id`? Another account's answers like one that does not exist.
    pub async fn check(&self, cx: &Context, caller: &Caller, task_id: &str) -> Result<(), ErrorData> {
        let unknown = || ErrorData::invalid_params("No such task.", None);
        let owner = caller.ctx(&cx.auth).owner_key();
        let task = self.owned().get(task_id).filter(|t| t.owner == owner).cloned().ok_or_else(unknown)?;
        cx.phone(caller, &task.device_id, task.need, "mcp task").await.map_err(|_| unknown())?;
        Ok(())
    }
}
