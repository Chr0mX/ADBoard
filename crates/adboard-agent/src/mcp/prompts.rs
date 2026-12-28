//! Ready-made ways to go about common jobs. A prompt is only text: it grants nothing, and every tool it names checks
//! the caller itself. Steps this account cannot take are left out, and named as left out.

use super::errors::{short, ToolError};
use super::{Caller, Context};
use crate::access::Level;
use rmcp::model::{GetPromptResult, JsonObject, Prompt, PromptArgument, PromptMessage, Role};
use serde_json::Value;

const MAX_GOAL: usize = 500;

/// Name, what it is for, and its arguments as (name, required, description).
type Described = (&'static str, &'static str, &'static [(&'static str, bool, &'static str)]);

const PROMPTS: [Described; 4] = [
    (
        "triage_crash",
        "Look into an app crash on a phone and say what to check next.",
        &[("deviceId", true, "A phone's id, from list_devices."), ("package", false, "The app that crashed, such as com.example.game.")],
    ),
    ("check_offline_phones", "Find out why phones are offline.", &[("hostId", false, "Only the phones of this computer (a Global Admin's list_hosts).")]),
    (
        "build_flow_macro",
        "Build a flow macro for a goal on a phone, check it, try it dry, then save it.",
        &[("deviceId", true, "The phone to build it on."), ("goal", true, "What the macro should achieve.")],
    ),
    (
        "verify_apk",
        "Install an APK from the Files folder on a phone and check that it runs.",
        &[("deviceId", true, "The phone to install on."), ("apkPath", true, "Such as APKs/app.apk (see list_files).")],
    ),
];

pub fn list() -> Vec<Prompt> {
    PROMPTS
        .iter()
        .map(|&(name, description, arguments)| {
            let arguments = arguments.iter().map(|&(name, required, description)| PromptArgument::new(name).with_required(required).with_description(description)).collect();
            Prompt::new(name, Some(description), Some(arguments))
        })
        .collect()
}

/// The argument `name`: a short single line, or nothing.
fn argument(arguments: Option<&JsonObject>, name: &str, max: usize) -> Result<Option<String>, ToolError> {
    let Some(value) = arguments.and_then(|a| a.get(name)).filter(|v| !v.is_null()) else { return Ok(None) };
    let text = value.as_str().map(str::trim).ok_or_else(|| ToolError::invalid(format!("{name} is a text")))?;
    if text.is_empty() {
        return Ok(None);
    }
    if text.chars().count() > max || text.chars().any(char::is_control) {
        return Err(ToolError::invalid(format!("{name} is one line of at most {max} characters")));
    }
    Ok(Some(text.to_string()))
}

fn required(arguments: Option<&JsonObject>, name: &str, max: usize) -> Result<String, ToolError> {
    argument(arguments, name, max)?.ok_or_else(|| ToolError::invalid(format!("{name} is needed")))
}

/// The steps of a prompt: those this account may take, and the names of the tools it may not.
struct Steps {
    steps: Vec<String>,
    left_out: Vec<&'static str>,
}

impl Steps {
    fn add(&mut self, may: bool, tool: &'static str, step: String) {
        if may {
            self.steps.push(step);
        } else {
            self.left_out.push(tool);
        }
    }

    fn text(self, heading: String) -> String {
        let mut text = heading;
        for (i, step) in self.steps.iter().enumerate() {
            text.push_str(&format!("\n{}. {step}", i + 1));
        }
        if !self.left_out.is_empty() {
            text.push_str(&format!("\n\nLeft out, because this account may not use them: {}.", self.left_out.join(", ")));
        }
        text
    }
}

/// Does this caller have `need` on the phone, and on the whole of it?
async fn may(cx: &Context, caller: &Caller, device_id: &str, need: Level) -> bool {
    caller.ctx(&cx.auth).whole_phones(&cx.state, &[device_id.to_string()], need, "mcp prompt").await.is_ok()
}

pub async fn get(cx: &Context, caller: &Caller, name: &str, arguments: Option<&JsonObject>) -> Result<GetPromptResult, ToolError> {
    let (_, description, known) = PROMPTS.iter().find(|(n, ..)| *n == name).ok_or_else(|| ToolError::invalid(format!("there is no prompt {}", short(name))))?;
    if let Some(unknown) = arguments.and_then(|a| a.keys().find(|k| !known.iter().any(|(n, ..)| n == k))) {
        return Err(ToolError::invalid(format!("{name} has no argument {}", short(unknown))));
    }
    let admin = caller.principal.is_global_admin();
    let control = caller.settings.control;
    // A phone named in a prompt has to be one the caller may see.
    let device = match known.iter().any(|(n, ..)| *n == "deviceId") {
        true => {
            let id = required(arguments, "deviceId", 200)?;
            Some(cx.phone(caller, &id, Level::View, "mcp prompt").await?)
        }
        false => None,
    };
    let id = device.as_ref().map(|d| d.id.clone()).unwrap_or_default();
    let phone = serde_json::to_string(&Value::String(id.clone())).unwrap_or_default();
    let full = may(cx, caller, &id, Level::Admin).await;
    let whole = may(cx, caller, &id, Level::View).await;
    let drive = may(cx, caller, &id, Level::Control).await && control;
    let mut steps = Steps { steps: Vec::new(), left_out: Vec::new() };
    let heading = match name {
        "triage_crash" => {
            let package = argument(arguments, "package", 200)?;
            if package.as_deref().is_some_and(|p| !crate::device_ops::valid_package(p)) {
                return Err(ToolError::invalid("that is not a package name"));
            }
            let app = package.as_deref().map(|p| format!(", packageName \"{p}\"")).unwrap_or_default();
            steps.add(true, "get_device_info", format!("get_device_info (deviceId {phone}): Android version, free storage, memory, temperature and battery."));
            steps.add(true, "get_crashes", format!("get_crashes (deviceId {phone}{app}): how often it crashed, when, and the top of the trace."));
            steps.add(full, "get_logcat", format!("get_logcat (deviceId {phone}{app}, level \"W\"): what the log says around the last crash."));
            steps.add(true, "get_events", format!("get_events (deviceId {phone}): installs, updates, health warnings and macro runs just before."));
            steps.add(whole, "get_app_controls", format!("get_app_controls (deviceId {phone}, packageName of the crashing app): permissions, restrictions and version."));
            steps.add(true, "", "Say what most likely happened, what the evidence is, and the next checks in order. Change nothing on the phone.".into());
            format!("An app crashed on phone {phone}. Find out why, step by step:")
        }
        "check_offline_phones" => {
            let host = argument(arguments, "hostId", 100)?;
            let only = host.as_ref().map(|h| format!(" of the computer with hostId {}", serde_json::to_string(h).unwrap_or_default())).unwrap_or_default();
            steps.add(true, "list_devices", format!("list_devices: which phones{only} are not online."));
            steps.add(admin, "list_hosts", "list_hosts: whether the computer a phone is on is connected, when it was last heard from and how often it reconnected.".into());
            steps.add(admin, "get_host_health", "get_host_health: whether adb works here and how this ADBoard is doing.".into());
            steps.add(true, "get_events", "get_events (category \"device,adb,system\"): when each phone left and what happened just before.".into());
            steps.add(true, "get_device_info", "get_device_info for each offline phone: lastSeenMs, its last network (IP, Wi-Fi name, signal) and connection.".into());
            steps.add(true, "", "Group the phones by likely cause and say what to check on each. Change nothing.".into());
            format!("Some phones{only} are offline. Find out why:")
        }
        "build_flow_macro" => {
            let goal = required(arguments, "goal", MAX_GOAL)?;
            steps.add(true, "dump_ui_hierarchy", format!("Look at phone {phone}: dump_ui_hierarchy (compact), read_screen, and screenshot where you need to see it."));
            steps.add(true, "", "Prefer steps that find a uiNode element, else text (locate_text to check it), else a picture (match_template). Avoid fixed positions and fixed waits.".into());
            steps.add(drive, "tap_text", "Walk through the goal on the phone once with tap_element or tap_text, noting each screen; wait with wait_for_element or wait_for_text.".into());
            steps.add(true, "", "To keep a picture at a point that matters, use the action {\"type\":\"screenshot\"}. tag names the file and may use {model}, {device}, {macro}, {step}, {date}, {ts} and values saved by saveText steps, such as \"{model}_{level}_{ts}\"; subfolder puts it in folders inside the phone's own. Values are made safe for file names. sendToDiscord, with discordCaption and discordCooldownSecs, sends it to the Discord webhook set in ADBoard's settings: never put an address or a token in a macro.".into());
            steps.add(admin, "validate_flow", "Write the flow (schema v2, see get_macro on an existing one) and check it with validate_flow.".into());
            steps.add(admin && control, "save_macro", "Save it with save_macro (saving starts nothing), then start_macro with dryRun true and follow it with get_runs. A dry run writes no file and sends nothing to Discord: it says what each picture would be called.".into());
            steps.add(true, "", "Say what the macro does, what it could get wrong, and ask before any live run.".into());
            steps.add(true, "get_events", "After a live run with screenshots, get_events (category \"macro\") lists each as macro.screenshot with its path and discordStatus.".into());
            steps.add(admin, "read_file", "read_file (encoding base64) reads one from the Files folder.".into());
            format!("Build a flow macro on phone {phone} for this goal, as given by the user: {}", serde_json::to_string(&goal).unwrap_or_default())
        }
        _ => {
            let apk = required(arguments, "apkPath", 200)?;
            if !apk.starts_with("APKs/") || apk.contains("..") || !apk.to_ascii_lowercase().ends_with(".apk") {
                return Err(ToolError::invalid("apkPath is an .apk under APKs/, such as APKs/app.apk"));
            }
            let file = serde_json::to_string(&apk).unwrap_or_default();
            steps.add(true, "get_device_info", format!("get_device_info (deviceId {phone}): CPU ABI, Android version and free storage, to judge whether the APK can run."));
            steps.add(admin && full && control, "install_apk", format!("install_apk (deviceId {phone}, file {file})."));
            steps.add(drive, "open_app", "open_app with the installed package (list_packages shows it).".into());
            steps.add(true, "get_crashes", format!("get_crashes (deviceId {phone}) for crashes since the install."));
            steps.add(whole, "read_screen", "read_screen: what the app shows.".into());
            steps.add(true, "", "Say whether it installed and starts, with the evidence.".into());
            format!("Verify the APK {file} on phone {phone}:")
        }
    };
    Ok(GetPromptResult::new(vec![PromptMessage::new_text(Role::User, steps.text(heading))]).with_description(*description))
}
