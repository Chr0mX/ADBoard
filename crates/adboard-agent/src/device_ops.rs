//! Device operations that share one command API: ADB shell, files, and captures.
//! The browser never talks to ADB. The agent runs these on the device host.

use std::path::{Path, PathBuf};
use tokio::process::Command;

pub fn valid_package(package: &str) -> bool {
    !package.is_empty()
        && package.len() < 200
        && package
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
        && package.contains('.')
}

pub fn device_path(path: &str) -> Result<&str, String> {
    if !path.starts_with('/')
        || path.contains('\n')
        || path.contains('\0')
        || path.split('/').any(|part| part == "..")
    {
        return Err("path must be an absolute device path".into());
    }
    Ok(path)
}

pub(crate) fn sh_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// A phone folder that holds everything (`/sdcard`, `/sdcard/`, `/storage/emulated/0`, `//sdcard/.` …): deleting it is
/// never what anyone meant. The path is tidied first, so a trailing slash or a doubled one does not slip past.
pub fn is_storage_root(path: &str) -> bool {
    let tidy: Vec<&str> = path.split('/').filter(|part| !part.is_empty() && *part != ".").collect();
    matches!(
        tidy.as_slice(),
        [] | ["sdcard"] | ["storage"] | ["storage", "emulated"] | ["storage", "emulated", "0"] | ["storage", "self"] | ["storage", "self", "primary"]
            | ["data"] | ["system"] | ["mnt"] | ["mnt", "sdcard"] | ["sdcard0"]
    )
}

pub fn shell_line(command: &str) -> Result<&str, String> {
    let command = command.trim();
    if command.is_empty() || command.len() > 2000 || command.contains('\n') || command.contains('\0')
    {
        return Err("shell command must be a single line".into());
    }
    Ok(command)
}

/// The package listing: `user` is only the apps the user installed (`-3`);
/// anything else (including no argument) is every package, system ones too.
pub fn packages_command(arg: Option<&str>) -> &'static str {
    match arg.map(str::trim) {
        Some("user") => "pm list packages -3",
        _ => "pm list packages",
    }
}

pub fn safe_input_text(text: &str) -> bool {
    !text.is_empty()
        && !text.contains('\n')
        && !text.contains('\0')
        && !text.chars().any(|c| {
            matches!(
                c,
                ';' | '|' | '&' | '`' | '$' | '(' | ')' | '<' | '>' | '\'' | '"' | '\\' | '\r'
            )
        })
}

pub fn files_root() -> PathBuf {
    let base = crate::env::var("FILES")
        .map(PathBuf::from)
        .unwrap_or_else(|_| crate::data_dir::files_dir());
    for name in ["Screenshots", "APKs", "Recordings", "Downloads"] {
        let _ = std::fs::create_dir_all(base.join(name));
    }
    base
}

pub fn host_path(root: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.contains('\0') || rel.split(['/', '\\']).any(|part| part == "..") {
        return Err("invalid path".into());
    }
    let rel = rel.trim_start_matches(['/', '\\']);
    let joined = root.join(rel);
    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    // Walk up until an existing ancestor can be canonicalized (uploads create the leaf).
    let mut probe = joined.clone();
    let mut suffix = Vec::new();
    while !probe.exists() {
        match probe.file_name() {
            Some(name) => {
                suffix.push(name.to_os_string());
                probe = probe
                    .parent()
                    .map(Path::to_path_buf)
                    .ok_or_else(|| "invalid path".to_string())?;
            }
            None => return Err("invalid path".into()),
        }
    }
    let mut canonical = std::fs::canonicalize(&probe).map_err(|e| e.to_string())?;
    if !canonical.starts_with(&canonical_root) {
        return Err("path escapes the file root".into());
    }
    let creating = !suffix.is_empty();
    for part in suffix.into_iter().rev() {
        canonical.push(part);
    }
    if !canonical.starts_with(&canonical_root) {
        return Err("path escapes the file root".into());
    }
    // Keep the logical joined path for create operations after the existing
    // ancestor proved it stays under the root.
    Ok(if creating { joined } else { canonical })
}

pub async fn adb_text(adb: &Path, args: &[String]) -> Result<String, String> {
    let output = crate::adb::output_with_limit(adb, args, crate::adb::limit_for(args)).await?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if output.status.success() {
        Ok(if stdout.is_empty() { stderr } else { stdout })
    } else {
        let detail = [stderr, stdout]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" | ");
        Err(if detail.is_empty() {
            format!("adb exited {}", output.status)
        } else {
            detail
        })
    }
}

pub async fn adb_bytes(adb: &Path, args: &[String]) -> Result<Vec<u8>, String> {
    let output = crate::adb::output_with_limit(adb, args, crate::adb::limit_for(args)).await?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

fn adb_args(serial: &str, rest: &[&str]) -> Vec<String> {
    let mut args = vec!["-s".into(), serial.into()];
    args.extend(rest.iter().map(|s| (*s).to_string()));
    args
}

/// `mute` argument: `on` mutes, `off` restores, `status` (or none) only reads.
pub fn mute_arg(arg: Option<&str>) -> Result<Option<bool>, String> {
    match arg.map(str::trim).unwrap_or("status") {
        "on" => Ok(Some(true)),
        "off" => Ok(Some(false)),
        "status" | "" => Ok(None),
        _ => Err("mute takes on, off or status".into()),
    }
}

/// `cmd media_session volume --get` → (volume, max), from a line like
/// `[V] volume is 7 in range [0..15]`.
pub fn parse_media_volume(raw: &str) -> Option<(u32, u32)> {
    let at = raw.find("volume is ")?;
    let rest = &raw[at + "volume is ".len()..];
    let volume: u32 = rest.split_whitespace().next()?.parse().ok()?;
    let range = rest.split('[').nth(1)?.split(']').next()?;
    let max: u32 = range.split("..").nth(1)?.trim().parse().ok()?;
    Some((volume, max))
}

/// Media volume before Quiet mode muted each phone, to put back afterwards.
/// Kept in a file in the config folder (set by `init_saved_volumes`), so a phone
/// muted before the agent restarted still gets its own volume back.
fn saved_volumes() -> &'static std::sync::Mutex<std::collections::HashMap<String, u32>> {
    static SAVED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, u32>>> =
        std::sync::OnceLock::new();
    SAVED.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

static VOLUMES_FILE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Read the saved volumes from `path` and keep writing there (the real process
/// only; tests keep them in memory).
pub fn init_saved_volumes(path: PathBuf) {
    let loaded = load_volumes(&path);
    if VOLUMES_FILE.set(path).is_ok() {
        *saved_volumes().lock().unwrap_or_else(|e| e.into_inner()) = loaded;
    }
}

pub fn load_volumes(path: &Path) -> std::collections::HashMap<String, u32> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn store_volumes(path: &Path, volumes: &std::collections::HashMap<String, u32>) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_vec_pretty(volumes).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn remember_volume(serial: &str, volume: Option<u32>) -> Option<u32> {
    let mut map = saved_volumes().lock().unwrap_or_else(|e| e.into_inner());
    let previous = match volume {
        Some(level) => map.insert(serial.to_string(), level),
        None => map.remove(serial),
    };
    if let Some(path) = VOLUMES_FILE.get() {
        if let Err(error) = store_volumes(path, &map) {
            tracing::warn!(%error, "cannot save the phone volumes");
        }
    }
    match volume {
        Some(_) => None,
        None => previous,
    }
}

/// Mute / restore the phone's media sound (music stream 3), which is what
/// games and videos play on. Answers `on` when muted.
async fn mute_media(adb: &Path, serial: &str, arg: Option<&str>) -> Result<String, String> {
    let want = mute_arg(arg)?;
    let read = || async {
        let raw = adb_text(
            adb,
            &adb_args(serial, &["shell", "cmd", "media_session", "volume", "--stream", "3", "--get"]),
        )
        .await?;
        parse_media_volume(&raw).ok_or_else(|| "phone did not report its media volume".to_string())
    };
    let set = |level: u32| async move {
        let level = level.to_string();
        adb_text(
            adb,
            &adb_args(serial, &["shell", "cmd", "media_session", "volume", "--stream", "3", "--set", &level]),
        )
        .await
        .map(|_| ())
    };
    let (volume, max) = read().await?;
    match want {
        Some(true) => {
            if volume > 0 {
                remember_volume(serial, Some(volume));
            }
            set(0).await?;
        }
        Some(false) => {
            let saved = remember_volume(serial, None);
            // Unknown (e.g. the agent restarted while muted): half volume.
            let level = saved.unwrap_or((max / 2).max(1)).min(max.max(1));
            if volume == 0 {
                set(level).await?;
            }
        }
        None => {}
    }
    let (now, _) = read().await?;
    Ok(if now == 0 { "on".into() } else { "off".into() })
}

/// Wake the screen (the key event Android uses for "turn the screen on").
pub async fn wake_screen(adb: &Path, serial: &str) -> Result<(), String> {
    adb_text(adb, &adb_args(serial, &["shell", "input", "keyevent", "KEYCODE_WAKEUP"]))
        .await
        .map(|_| ())
}

/// `stayAwake` argument: `on` / `off` set it, `status` (or none) only reads.
pub fn stay_awake_arg(arg: Option<&str>) -> Result<Option<bool>, String> {
    match arg.map(str::trim).unwrap_or("status") {
        "on" => Ok(Some(true)),
        "off" => Ok(Some(false)),
        "status" | "" => Ok(None),
        _ => Err("stayAwake takes on, off or status".into()),
    }
}

/// `stay_on_while_plugged_in` is a bit mask (AC/USB/wireless); any bit means on.
pub fn stay_awake_is_on(raw: &str) -> bool {
    raw.trim().parse::<u32>().map(|n| n != 0).unwrap_or(false)
}

/// Run one non-gesture operation. `reconnect` is handled by the session manager. `display`: the virtual display it was
/// asked of (only operations routed there have one); `serial` is always the phone's own.
pub async fn run_adb_op(
    adb: &Path,
    serial: &str,
    display: Option<u32>,
    op: &str,
    arg: Option<&str>,
    arg2: Option<&str>,
    files_root: &Path,
) -> Result<String, String> {
    match op {
        "restartAdb" => {
            adb_text(adb, &adb_args(serial, &["reconnect"])).await?;
            Ok("adb reconnect sent".into())
        }
        "reboot" => {
            adb_text(adb, &adb_args(serial, &["reboot"])).await?;
            Ok("rebooting".into())
        }
        "shutdown" => {
            adb_text(adb, &adb_args(serial, &["shell", "reboot", "-p"])).await?;
            Ok("shutting down".into())
        }
        "mute" => mute_media(adb, serial, arg).await,
        "forcePortrait" => {
            let phone = crate::force_portrait::AdbShell { adb, serial };
            crate::force_portrait::run(&phone, crate::force_portrait::store(), serial, arg, arg2).await
        }
        "stayAwake" => {
            // `svc power stayon` keeps the phone awake; it does not touch the
            // screen-off (display power) state used by "Screen off".
            if let Some(on) = stay_awake_arg(arg)? {
                let value = if on { "true" } else { "false" };
                adb_text(adb, &adb_args(serial, &["shell", "svc", "power", "stayon", value])).await?;
            }
            let raw = adb_text(
                adb,
                &adb_args(serial, &["shell", "settings", "get", "global", "stay_on_while_plugged_in"]),
            )
            .await?;
            Ok(if stay_awake_is_on(&raw) { "on".into() } else { "off".into() })
        }
        "screenshot" => capture_screenshot(adb, serial, arg, files_root).await,
        "recordStart" => start_record(adb, serial, arg, arg2).await,
        "copy" => {
            let from = device_path(arg.unwrap_or(""))?;
            let to = device_path(arg2.unwrap_or(""))?;
            let command = format!("cp -r {} {}", sh_quote(from), sh_quote(to));
            adb_text(adb, &adb_args(serial, &["shell", &command])).await?;
            Ok(format!("copied to {to}"))
        }
        "recordStop" => {
            adb_text(adb, &adb_args(serial, &["shell", "pkill -2 screenrecord"])).await?;
            Ok("recording stopped".into())
        }
        "shell" => {
            let line = shell_line(arg.unwrap_or(""))?;
            let command = on_display(line, display)?;
            adb_text(adb, &adb_args(serial, &["shell", &command])).await
        }
        "uninstall" => {
            let package = arg.unwrap_or("");
            if !valid_package(package) {
                return Err("package name is not valid".into());
            }
            adb_text(
                adb,
                &adb_args(serial, &["shell", &format!("pm uninstall --user 0 {package}")]),
            )
            .await
        }
        "launch" => launch_app(adb, serial, display, arg, arg2).await,
        "forceStop" => {
            let package = arg.unwrap_or("");
            if !valid_package(package) {
                return Err("package name is not valid".into());
            }
            adb_text(
                adb,
                &adb_args(serial, &["shell", &format!("am force-stop {package}")]),
            )
            .await?;
            Ok(format!("stopped {package}"))
        }
        "clearData" => {
            let package = arg.unwrap_or("");
            if !valid_package(package) {
                return Err("package name is not valid".into());
            }
            adb_text(
                adb,
                &adb_args(serial, &["shell", &format!("pm clear {package}")]),
            )
            .await
        }
        "packages" => adb_text(adb, &adb_args(serial, &["shell", packages_command(arg)])).await,
        "files" => {
            let path = device_path(arg.unwrap_or("/sdcard"))?;
            let command = format!("ls -1p {}", sh_quote(path));
            adb_text(adb, &adb_args(serial, &["shell", &command])).await
        }
        "filesDetail" => {
            let path = device_path(arg.unwrap_or("/sdcard"))?;
            // A trailing slash makes `ls -l` open symlinked roots such as /sdcard
            // instead of listing the link itself.
            let dir = if path.ends_with('/') { path.to_string() } else { format!("{path}/") };
            let command = format!("ls -lAp {}", sh_quote(&dir));
            let out = adb_text(adb, &adb_args(serial, &["shell", &command])).await?;
            Ok(parse_ls_detail(&out))
        }
        "mkdir" => {
            let path = device_path(arg.unwrap_or(""))?;
            let command = format!("mkdir -p {}", sh_quote(path));
            adb_text(adb, &adb_args(serial, &["shell", &command])).await?;
            Ok(path.into())
        }
        "delete" => {
            let path = device_path(arg.unwrap_or(""))?;
            if is_storage_root(path) {
                return Err("refusing to delete a storage root".into());
            }
            let command = format!("rm -rf {}", sh_quote(path));
            adb_text(adb, &adb_args(serial, &["shell", &command])).await?;
            let _ = media_scan(adb, serial, path).await; // drops stale Gallery rows
            Ok(format!("deleted {path}"))
        }
        "rename" => {
            let from = device_path(arg.unwrap_or(""))?;
            let to = device_path(arg2.unwrap_or(""))?;
            let command = format!("mv {} {}", sh_quote(from), sh_quote(to));
            adb_text(adb, &adb_args(serial, &["shell", &command])).await?;
            let _ = media_scan(adb, serial, from).await;
            let _ = media_scan(adb, serial, to).await;
            Ok(format!("renamed to {to}"))
        }
        "text" => {
            let text = arg.unwrap_or("").replace(' ', "%s");
            if !safe_input_text(&text) {
                return Err("text has characters that input text cannot type safely".into());
            }
            let command = on_display(&format!("input text {}", sh_quote(&text)), display)?;
            adb_text(adb, &adb_args(serial, &["shell", &command])).await?;
            Ok("typed".into())
        }
        "info" => device_info(adb, serial).await,
        "displaySize" => set_display_size(adb, serial, arg.unwrap_or("")).await,
        // Only `am start` has a display to go to; the rest of `intent` is in app_controls.
        "intent" if display.is_some() => {
            let line = format!("am start {}", crate::app_controls::intent_args(arg2.unwrap_or(""))?);
            am_start(adb, serial, &on_display(&line, display)?).await
        }
        other => match crate::app_controls::run(adb, serial, other, arg, arg2).await {
            Some(result) => result,
            None => Err(format!("unknown device operation: {other}")),
        },
    }
}

pub async fn set_display_size(adb: &Path, serial: &str, spec: &str) -> Result<String, String> {
    let wm = crate::adb::display_size_command(spec)?;
    let mut rest = vec!["shell".to_string()];
    rest.extend(wm);
    let refs: Vec<&str> = rest.iter().map(String::as_str).collect();
    adb_text(adb, &adb_args(serial, &refs)).await?;
    // Games lay out in dp: matching the density too keeps their buttons where
    // a macro recorded at that size and dpi expects them.
    if let Some(density) = crate::adb::display_density_command(spec)? {
        let mut rest = vec!["shell".to_string()];
        rest.extend(density);
        let refs: Vec<&str> = rest.iter().map(String::as_str).collect();
        adb_text(adb, &adb_args(serial, &refs)).await?;
    }
    if spec.trim() == "reset" || spec.trim() == "native" {
        Ok("display size and density reset to the panel".into())
    } else {
        Ok(format!("display {}", spec.trim().replace('@', " @ ") + if spec.contains('@') { " dpi" } else { "" }))
    }
}

async fn capture_screenshot(
    adb: &Path,
    serial: &str,
    arg: Option<&str>,
    files_root: &Path,
) -> Result<String, String> {
    if arg == Some("device") {
        let remote = format!("/sdcard/Pictures/adboard-{}.png", now_ms());
        let command = format!("screencap -p {}", sh_quote(&remote));
        adb_text(adb, &adb_args(serial, &["shell", &command])).await?;
        return Ok(remote);
    }
    let bytes = adb_bytes(adb, &adb_args(serial, &["exec-out", "screencap", "-p"])).await?;
    if bytes.len() < 8 || &bytes[..4] != b"\x89PNG" {
        return Err("screencap did not return a PNG".into());
    }
    let rel = format!("Screenshots/{serial}/{}.png", now_ms());
    let path = host_path(files_root, &rel)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    tokio::fs::write(&path, &bytes)
        .await
        .map_err(|e| e.to_string())?;
    Ok(rel)
}

/// `arg2` is `1280x720`, `/sdcard/Movies`, or `1280x720|/sdcard/Movies`.
pub fn split_record_arg(raw: Option<&str>) -> Result<(Option<&str>, Option<&str>), String> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok((None, None));
    };
    if let Some((size, dest)) = raw.split_once('|') {
        let size = if size.is_empty() { None } else { Some(size) };
        let dest = if dest.is_empty() { None } else { Some(dest) };
        return Ok((size, dest));
    }
    if raw.starts_with('/') {
        return Ok((None, Some(raw)));
    }
    Ok((Some(raw), None))
}

fn valid_record_size(size: &str) -> bool {
    let Some((w, h)) = size.split_once('x') else {
        return false;
    };
    !w.is_empty()
        && !h.is_empty()
        && w.chars().all(|c| c.is_ascii_digit())
        && h.chars().all(|c| c.is_ascii_digit())
}

async fn start_record(
    adb: &Path,
    serial: &str,
    bitrate: Option<&str>,
    size: Option<&str>,
) -> Result<String, String> {
    let bitrate = bitrate.unwrap_or("8000000");
    if !bitrate.chars().all(|c| c.is_ascii_digit()) {
        return Err("bitrate must be a number".into());
    }
    let (size, dest) = split_record_arg(size)?;
    if let Some(size) = size {
        if !valid_record_size(size) {
            return Err("size must look like 1280x720".into());
        }
    }
    let remote = match dest {
        Some(dir) => {
            let dir = device_path(dir)?;
            format!(
                "{}/adboard-{}.mp4",
                dir.trim_end_matches('/'),
                now_ms()
            )
        }
        None => format!("/sdcard/Movies/adboard-{}.mp4", now_ms()),
    };
    let mut command = format!("screenrecord --bit-rate {bitrate} --time-limit 180");
    if let Some(size) = size {
        command.push_str(" --size ");
        command.push_str(size);
    }
    command.push(' ');
    command.push_str(&sh_quote(&remote));
    let mut child = Command::new(adb)
        .args(["-s", serial, "shell", command.as_str()])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to start screenrecord: {e}"))?;
    // screenrecord runs for the whole recording. If it dies right away the
    // phone refused (no storage permission, unsupported size): say so instead
    // of reporting a recording that does not exist.
    match tokio::time::timeout(std::time::Duration::from_millis(1500), child.wait()).await {
        Ok(Ok(status)) if !status.success() => {
            let mut detail = String::new();
            if let Some(mut err) = child.stderr.take() {
                use tokio::io::AsyncReadExt;
                let _ = tokio::time::timeout(
                    std::time::Duration::from_millis(500),
                    err.read_to_string(&mut detail),
                )
                .await;
            }
            return Err(format!("screenrecord did not start ({status}): {}", detail.trim()));
        }
        Ok(Err(e)) => return Err(format!("screenrecord failed: {e}")),
        Ok(Ok(_)) => {}
        // Still running after 1.5 s: it is recording. Reap it when it finishes.
        Err(_) => {
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
        }
    }
    Ok(format!(
        "{remote} (screenrecord has no audio; the device picks the frame rate)"
    ))
}

/// What to do when the destination file already exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Conflict {
    Overwrite,
    #[default]
    Rename,
    Skip,
}

impl Conflict {
    pub fn parse(value: &str) -> Self {
        match value.trim() {
            "overwrite" => Self::Overwrite,
            "skip" => Self::Skip,
            _ => Self::Rename,
        }
    }
}

/// `name.ext` -> `name (n).ext` (a leading dot is not an extension).
pub fn numbered_name(name: &str, n: u32) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 => format!("{} ({n}){}", &name[..i], &name[i..]),
        _ => format!("{name} ({n})"),
    }
}

async fn device_exists(adb: &Path, serial: &str, path: &str) -> bool {
    let command = format!("test -e {} && echo yes", sh_quote(path));
    adb_text(adb, &adb_args(serial, &["shell", &command]))
        .await
        .map(|out| out.trim() == "yes")
        .unwrap_or(false)
}

/// Ask Android's MediaStore to index (or drop) `path`, so Gallery sees it.
/// Returns what happened; callers treat a failure as a warning, never an error.
pub async fn media_scan(adb: &Path, serial: &str, path: &str) -> Result<&'static str, String> {
    let quoted = sh_quote(path);
    // Android 10+ (including Samsung One UI): MediaProvider scan_file.
    let first = format!(
        "content call --uri content://media/external_primary --method scan_file --arg {quoted}"
    );
    if let Ok(out) = adb_text(adb, &adb_args(serial, &["shell", &first])).await {
        if !out.contains("Exception") && !out.contains("Error") {
            return Ok("indexed");
        }
    }
    // Older Android: the media scanner broadcast.
    let second = format!(
        "am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d {}",
        sh_quote(&format!("file://{path}"))
    );
    adb_text(adb, &adb_args(serial, &["shell", &second]))
        .await
        .map(|_| "indexed")
}

/// Push `local` to `dest` through a temporary name, then move it into place and
/// index it. Returns a human message ending in the final path.
pub async fn adb_push(
    adb: &Path,
    serial: &str,
    local: &Path,
    dest: &str,
    conflict: Conflict,
) -> Result<String, String> {
    let dest = device_path(dest)?;
    let local = local.to_string_lossy().to_string();
    let mut target = dest.to_string();
    if device_exists(adb, serial, &target).await {
        match conflict {
            Conflict::Skip => return Ok(format!("skipped, {target} already exists")),
            Conflict::Overwrite => {}
            Conflict::Rename => {
                let (dir, name) = target.rsplit_once('/').unwrap_or(("", &target));
                let mut n = 1;
                loop {
                    let candidate = format!("{dir}/{}", numbered_name(name, n));
                    if !device_exists(adb, serial, &candidate).await {
                        target = candidate;
                        break;
                    }
                    n += 1;
                    if n > 999 {
                        return Err("too many files with this name".into());
                    }
                }
            }
        }
    }
    let part = format!("{target}.adboard-part");
    if let Some((dir, _)) = target.rsplit_once('/') {
        if !dir.is_empty() {
            let _ = adb_text(
                adb,
                &adb_args(serial, &["shell", &format!("mkdir -p {}", sh_quote(dir))]),
            )
            .await;
        }
    }
    if let Err(error) = adb_text(adb, &adb_args(serial, &["push", &local, &part])).await {
        let _ = adb_text(
            adb,
            &adb_args(serial, &["shell", &format!("rm -f {}", sh_quote(&part))]),
        )
        .await;
        return Err(format!("transfer failed: {error}"));
    }
    let finish = format!("mv -f {} {}", sh_quote(&part), sh_quote(&target));
    if let Err(error) = adb_text(adb, &adb_args(serial, &["shell", &finish])).await {
        let _ = adb_text(
            adb,
            &adb_args(serial, &["shell", &format!("rm -f {}", sh_quote(&part))]),
        )
        .await;
        return Err(format!("could not finish the transfer: {error}"));
    }
    Ok(match media_scan(adb, serial, &target).await {
        Ok(_) => format!("{target} (indexed for Gallery)"),
        Err(error) => format!("{target} (saved; Gallery index skipped: {error})"),
    })
}

/// Days since 1970-01-01 for a civil date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// `2026-09-28` + `14:08` (the phone's clock, read as UTC) -> seconds; 0 if unreadable.
fn listing_time(date: &str, time: &str) -> i64 {
    let d: Vec<i64> = date.split('-').filter_map(|v| v.parse().ok()).collect();
    let t: Vec<i64> = time.split(':').filter_map(|v| v.parse().ok()).collect();
    if d.len() != 3 || t.len() < 2 {
        return 0;
    }
    days_from_civil(d[0], d[1], d[2]) * 86400 + t[0] * 3600 + t[1] * 60 + t.get(2).copied().unwrap_or(0)
}

/// Rows of plain `ls -lAp` (Android toybox/toolbox) as `name\tdir\tsize\tmtime\tpermissions`.
/// Handles `perms links owner group size YYYY-MM-DD HH:MM name` and the same
/// with a single epoch field instead of date and time.
pub fn parse_ls_detail(output: &str) -> String {
    let mut rows = Vec::new();
    for line in output.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if line.starts_with("total") || parts.len() < 7 || parts[0].len() < 10 {
            continue;
        }
        let (mtime, skip) = if parts[5].contains('-') && parts[6].contains(':') {
            (listing_time(parts[5], parts[6]), 7)
        } else {
            (parts[5].parse().unwrap_or(0), 6)
        };
        let mut rest = line.trim_start();
        for _ in 0..skip {
            rest = rest.trim_start_matches(|c: char| !c.is_whitespace()).trim_start();
        }
        let name = rest.split(" -> ").next().unwrap_or(rest);
        let dir = parts[0].starts_with('d') || name.ends_with('/');
        let name = name.trim_end_matches('/');
        if name.is_empty() {
            continue;
        }
        // The permissions come last: a reader of the four columns before them is not disturbed.
        rows.push(format!("{name}\t{}\t{}\t{mtime}\t{}", u8::from(dir), parts[4], parts[0]));
    }
    rows.join("\n")
}

pub async fn adb_pull(adb: &Path, serial: &str, remote: &str, local: &Path) -> Result<(), String> {
    let remote = device_path(remote)?;
    if let Some(parent) = local.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let local = local.to_string_lossy().to_string();
    adb_text(adb, &adb_args(serial, &["pull", remote, &local])).await?;
    Ok(())
}

pub fn split_activity(raw: &str) -> (&str, &str) {
    match raw.split_once(' ') {
        Some((activity, extra)) => (activity, extra.trim()),
        None => (raw, ""),
    }
}

fn safe_am_extra(extra: &str) -> bool {
    !extra.is_empty()
        && extra.len() < 300
        && extra
            .chars()
            .all(|c| c.is_ascii_graphic() || c == ' ')
        && !extra
            .chars()
            .any(|c| matches!(c, ';' | '|' | '&' | '$' | '`' | '\\' | '\'' | '"' | '\n'))
}

async fn device_info(adb: &Path, serial: &str) -> Result<String, String> {
    let model = match crate::hardware_model::of(serial) {
        Some(model) => model,
        None => adb_text(adb, &adb_args(serial, &["shell", "getprop ro.product.model"]))
            .await
            .unwrap_or_default(),
    };
    let release = adb_text(
        adb,
        &adb_args(serial, &["shell", "getprop ro.build.version.release"]),
    )
    .await
    .unwrap_or_default();
    let battery = adb_text(adb, &adb_args(serial, &["shell", "dumpsys battery"]))
        .await
        .unwrap_or_default();
    let ram = adb_text(
        adb,
        &adb_args(serial, &["shell", "grep MemTotal /proc/meminfo"]),
    )
    .await
    .unwrap_or_default();
    let storage = adb_text(adb, &adb_args(serial, &["shell", "df /data"]))
        .await
        .unwrap_or_default();
    let storage_line = storage.lines().last().unwrap_or("").trim();
    Ok(format!(
        "model: {model}\nandroid: {release}\nram: {ram}\nstorage: {storage_line}\n{battery}"
    ))
}

const PLACEHOLDER_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x08, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x50,
    0x0f, 0x00, 0x04, 0x85, 0x01, 0x80, 0x84, 0xa9, 0x8c, 0x21, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// PC-side capture used when ADB cannot read the framebuffer.
pub fn write_placeholder_screenshot(root: &Path, serial: &str) -> Result<String, String> {
    let rel = format!("Screenshots/{serial}/{}.png", now_ms());
    let path = host_path(root, &rel)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, PLACEHOLDER_PNG).map_err(|e| e.to_string())?;
    Ok(rel)
}

pub fn apply_host_op(root: &Path, op: &str, path: &str, dest: &str) -> Result<String, String> {
    match op {
        "mkdir" => {
            let dir = require_child(root, path)?;
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            Ok(path.trim_matches('/').to_string())
        }
        "rename" | "move" => {
            if inside_itself(path, dest) {
                return Err("cannot move a folder into itself".into());
            }
            let from = require_child(root, path)?;
            let to = require_child(root, dest)?;
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::rename(&from, &to).map_err(|e| e.to_string())?;
            Ok(dest.trim_matches('/').to_string())
        }
        "copy" => {
            if inside_itself(path, dest) {
                return Err("cannot copy a folder into itself".into());
            }
            let from = require_child(root, path)?;
            let to = require_child(root, dest)?;
            copy_path(&from, &to)?;
            Ok(dest.trim_matches('/').to_string())
        }
        other => Err(format!("unknown file operation: {other}")),
    }
}

/// Is `dest` the same place as `src`, or somewhere inside it? (Copying a folder into itself would recurse until the
/// path gets too long.) Compared as tidy, lower-case segment lists, so `a/b` and `A\\b\\` count as the same.
pub fn inside_itself(src: &str, dest: &str) -> bool {
    let tidy = |p: &str| -> Vec<String> {
        p.split(['/', '\\']).filter(|s| !s.is_empty() && *s != ".").map(str::to_lowercase).collect()
    };
    let (s, d) = (tidy(src), tidy(dest));
    !s.is_empty() && d.len() >= s.len() && d[..s.len()] == s[..]
}

/// True when a relative path names the file root itself ("", "/", ".", "\\").
/// Checked on the text, not with `==` on the resolved path: on Windows the
/// canonical root carries a `\\?\` prefix and never equals the plain root.
pub fn is_root_rel(rel: &str) -> bool {
    rel.trim()
        .trim_matches(|c| c == '/' || c == '\\' || c == '.')
        .is_empty()
}

fn require_child(root: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.trim().is_empty() {
        return Err("path is required".into());
    }
    if is_root_rel(rel) {
        return Err("refusing to change the file root".into());
    }
    let path = host_path(root, rel)?;
    if path == root {
        return Err("refusing to change the file root".into());
    }
    Ok(path)
}

fn copy_path(from: &Path, to: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(from).map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() {
        return Err("refusing to copy a symlink".into());
    }
    if meta.is_dir() {
        std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
        for entry in std::fs::read_dir(from).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            copy_path(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(from, to)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// The `am start …` line for an activity with optional arguments. Every argument is single-quoted for the phone's
/// shell, so `>` `*` `?` `(` and friends reach `am` as plain text and cannot redirect output or expand anything.
pub fn am_start_command(package: &str, raw_activity: &str) -> Result<(String, String), String> {
    let (activity, extra) = split_activity(raw_activity);
    if !activity
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '/')
    {
        return Err("activity name is not valid".into());
    }
    if !extra.is_empty() && !safe_am_extra(extra) {
        return Err("activity arguments are not valid".into());
    }
    let component = if activity.contains('/') {
        activity.to_string()
    } else {
        format!("{package}/{activity}")
    };
    let mut command = format!("am start -n {component}");
    for token in extra.split_whitespace() {
        command.push(' ');
        command.push_str(&sh_quote(token));
    }
    Ok((command, component))
}

/// The line as it is for the phone's own screen, or with `display` named in it.
fn on_display(line: &str, display: Option<u32>) -> Result<String, String> {
    match display {
        Some(id) => crate::virtual_display::shell_on_display(line, id),
        None => Ok(line.to_string()),
    }
}

/// `am start` on a virtual display. Some Android versions print the reason and still end with success.
async fn am_start(adb: &Path, serial: &str, command: &str) -> Result<String, String> {
    let said = adb_text(adb, &adb_args(serial, &["shell", command])).await?;
    match said.lines().map(str::trim).find(|l| l.starts_with("Error") || l.contains("Exception")) {
        Some(refusal) => Err(refusal.to_string()),
        None => Ok(said),
    }
}

async fn launch_app(
    adb: &Path,
    serial: &str,
    display: Option<u32>,
    package: Option<&str>,
    activity: Option<&str>,
) -> Result<String, String> {
    let package = package.unwrap_or("");
    if !valid_package(package) {
        return Err("package name is not valid".into());
    }
    if display.is_some() {
        let raw = match activity.filter(|a| !a.is_empty()) {
            Some(raw) => raw.to_string(),
            // `monkey`, used below, only opens apps on the phone's own screen, so the app's first screen is looked up.
            None => {
                let ask = format!("cmd package resolve-activity --brief {package}");
                let listed = adb_text(adb, &adb_args(serial, &["shell", &ask])).await?;
                crate::virtual_display::launcher_component(&listed, package)
                    .ok_or_else(|| format!("{package} has no screen to open. Is it installed on this phone?"))?
                    .to_string()
            }
        };
        let (command, component) = am_start_command(package, &raw)?;
        am_start(adb, serial, &on_display(&command, display)?).await?;
        return Ok(format!("launched {component} on the virtual display"));
    }
    if let Some(raw) = activity.filter(|a| !a.is_empty()) {
        let (command, component) = am_start_command(package, raw)?;
        adb_text(adb, &adb_args(serial, &["shell", &command])).await?;
        Ok(format!("launched {component}"))
    } else {
        adb_text(
            adb,
            &adb_args(
                serial,
                &[
                    "shell",
                    &format!("monkey -p {package} -c android.intent.category.LAUNCHER 1"),
                ],
            ),
        )
        .await?;
        Ok(format!("launched {package}"))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbered_names_keep_the_extension() {
        assert_eq!(super::numbered_name("a.jpg", 1), "a (1).jpg");
        assert_eq!(super::numbered_name("a.tar.gz", 2), "a.tar (2).gz");
        assert_eq!(super::numbered_name(".hidden", 1), ".hidden (1)");
        assert_eq!(super::numbered_name("README", 3), "README (3)");
    }

    #[test]
    fn conflict_policy_parses_with_rename_default() {
        use super::Conflict;
        assert_eq!(Conflict::parse("overwrite"), Conflict::Overwrite);
        assert_eq!(Conflict::parse("skip"), Conflict::Skip);
        assert_eq!(Conflict::parse(""), Conflict::Rename);
    }

    #[test]
    fn ls_detail_rows_have_name_kind_size_time() {
        let out = "total 8\ndrwxrwx--x 2 u0_a1 media_rw 4096 1790000000 My Photos/\n-rw-rw---- 1 u0_a1 media_rw 482113 1790000100 IMG 1.jpg\nlrwxrwxrwx 1 root root 4 1790000100 link -> /x\n";
        let toybox = "-rw-rw---- 1 u0_a1 media_rw 482113 2026-09-28 14:08 My Photo.jpg\ndrwxrwx--x 2 u0_a1 media_rw 4096 2026-09-28 14:08 DCIM/";
        assert_eq!(
            super::parse_ls_detail(toybox),
            "My Photo.jpg\t0\t482113\t1790604480\t-rw-rw----\nDCIM\t1\t4096\t1790604480\tdrwxrwx--x"
        );
        assert_eq!(
            super::parse_ls_detail(out),
            "My Photos\t1\t4096\t1790000000\tdrwxrwx--x\nIMG 1.jpg\t0\t482113\t1790000100\t-rw-rw----\nlink\t0\t4\t1790000100\tlrwxrwxrwx"
        );
    }
    #[test]
    fn media_volume_and_mute_args() {
        let raw = "[V] will get volume\n[V] Connecting to AudioService\n[V] volume is 7 in range [0..15]\n";
        assert_eq!(super::parse_media_volume(raw), Some((7, 15)));
        assert_eq!(super::parse_media_volume("volume is 0 in range [0..25]"), Some((0, 25)));
        assert_eq!(super::parse_media_volume("Error: unknown command"), None);
        assert_eq!(super::mute_arg(Some("on")), Ok(Some(true)));
        assert_eq!(super::mute_arg(Some("off")), Ok(Some(false)));
        assert_eq!(super::mute_arg(None), Ok(None));
        assert!(super::mute_arg(Some("loud")).is_err());
    }

    #[test]
    fn stay_awake_args_and_status() {
        assert_eq!(super::stay_awake_arg(Some("on")), Ok(Some(true)));
        assert_eq!(super::stay_awake_arg(Some("off")), Ok(Some(false)));
        assert_eq!(super::stay_awake_arg(None), Ok(None));
        assert!(super::stay_awake_arg(Some("maybe")).is_err());
        assert!(super::stay_awake_is_on("7\n"));
        assert!(!super::stay_awake_is_on("0"));
        assert!(!super::stay_awake_is_on("null"));
    }

    use super::*;

    #[test]
    fn activity_arguments_are_quoted_for_the_phones_shell() {
        let (plain, component) = am_start_command("com.game", ".Main --es user bob").unwrap();
        assert_eq!(plain, "am start -n com.game/.Main '--es' 'user' 'bob'");
        assert_eq!(component, "com.game/.Main");
        // Shell syntax that the old check let through reaches `am` as plain text.
        let (redirect, _) = am_start_command("com.game", ".Main --es k v > /sdcard/DCIM/x").unwrap();
        assert_eq!(redirect, "am start -n com.game/.Main '--es' 'k' 'v' '>' '/sdcard/DCIM/x'");
        let (glob, _) = am_start_command("com.game", ".Main -d https://x.example/a?b=*").unwrap();
        assert!(glob.ends_with("'-d' 'https://x.example/a?b=*'"), "{glob}");
        // What was refused stays refused.
        assert!(am_start_command("com.game", ".Main --es k v; reboot").is_err());
        assert!(am_start_command("com.game", ".Main $(id)").is_err());
        assert!(am_start_command("com.game", "bad;name").is_err());
    }

    #[test]
    fn a_folder_cannot_be_copied_into_itself() {
        let root = std::env::temp_dir().join(format!("pc-self-{}", now_ms()));
        std::fs::create_dir_all(root.join("Downloads/a")).unwrap();
        assert!(inside_itself("Downloads/a", "Downloads/a/b"));
        assert!(inside_itself("Downloads/a/", "downloads\\A"));
        assert!(!inside_itself("Downloads/a", "Downloads/ab"));
        assert!(!inside_itself("Downloads/a", "Downloads"));
        assert!(apply_host_op(&root, "copy", "Downloads/a", "Downloads/a/b").is_err());
        assert!(apply_host_op(&root, "move", "Downloads/a", "Downloads/a/b").is_err());
        assert!(apply_host_op(&root, "copy", "Downloads/a", "Downloads/c").is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn storage_roots_are_recognised_however_they_are_spelled() {
        for root in ["/", "/sdcard", "/sdcard/", "//sdcard//", "/sdcard/.", "/storage/emulated/0", "/storage/emulated/0/", "/storage/self/primary", "/data", "/system/"] {
            assert!(is_storage_root(root), "{root}");
        }
        for fine in ["/sdcard/Download", "/sdcard/Download/", "/storage/emulated/0/DCIM", "/data/local/tmp/x", "/sdcard/.hidden"] {
            assert!(!is_storage_root(fine), "{fine}");
        }
    }

    #[test]
    fn typed_text_is_one_quoted_word() {
        assert_eq!(sh_quote("hello%sworld"), "'hello%sworld'");
        assert_eq!(sh_quote("a>b*c?"), "'a>b*c?'");
        assert_eq!(sh_quote("it's"), "'it'\\''s'");
    }

    #[test]
    fn package_and_path_rules() {
        assert!(valid_package("com.example.game"));
        assert!(!valid_package("rm -rf"));
        assert!(!valid_package("com example"));
        assert!(device_path("/sdcard/Download").is_ok());
        assert!(device_path("/sdcard/../data").is_err());
        assert!(shell_line("pm list packages").is_ok());
        assert_eq!(packages_command(Some("user")), "pm list packages -3");
        assert_eq!(packages_command(Some("all")), "pm list packages");
        assert_eq!(packages_command(None), "pm list packages");
        assert!(shell_line("one\ntwo").is_err());
        assert!(safe_input_text("hello%sworld"));
        assert!(!safe_input_text("hello;reboot"));
        assert_eq!(
            split_activity("com.example.game.MainActivity --es user bob"),
            ("com.example.game.MainActivity", "--es user bob")
        );
        assert!(safe_am_extra("--es user bob"));
        assert!(!safe_am_extra("x; rm"));
        let (size, dest) = split_record_arg(Some("1280x720|/sdcard/Movies")).unwrap();
        assert_eq!(size, Some("1280x720"));
        assert_eq!(dest, Some("/sdcard/Movies"));
    }

    #[test]
    fn host_file_ops_stay_inside_the_root() {
        let root = std::env::temp_dir().join(format!("pc-files-{}", now_ms()));
        std::fs::create_dir_all(&root).unwrap();
        assert!(apply_host_op(&root, "mkdir", "Downloads/APKs", "").is_ok());
        assert!(root.join("Downloads/APKs").is_dir());
        std::fs::write(root.join("Downloads/APKs/app.txt"), b"apk").unwrap();
        assert!(apply_host_op(&root, "copy", "Downloads/APKs/app.txt", "Downloads/app.txt").is_ok());
        assert_eq!(std::fs::read(root.join("Downloads/app.txt")).unwrap(), b"apk");
        assert!(apply_host_op(&root, "mkdir", "../escape", "").is_err());
        assert!(apply_host_op(&root, "rename", "", "Downloads/x").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn host_path_rejects_a_symlink_escape() {
        let root = std::env::temp_dir().join(format!("pc-link-{}", now_ms()));
        let outside = std::env::temp_dir().join(format!("pc-out-{}", now_ms()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), b"nope").unwrap();
        let link = root.join("leak");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert!(host_path(&root, "leak/secret.txt").is_err());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }
}

#[cfg(test)]
mod root_request_tests {
    use super::is_root_rel;

    #[test]
    fn root_spellings_are_recognised() {
        for rel in ["", " ", "/", "\\", ".", "/./", "\\/."] {
            assert!(is_root_rel(rel), "{rel:?} should name the root");
        }
        for rel in ["Downloads", "/Downloads/", "a/../b", "./x"] {
            assert!(!is_root_rel(rel), "{rel:?} should not name the root");
        }
    }
}

#[cfg(all(test, unix))]
mod record_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn fake_adb(body: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("adboard-rec-adb-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("adb");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[tokio::test]
    async fn a_recording_that_fails_to_start_says_so() {
        let adb = fake_adb("echo 'screenrecord: no permission' >&2\nexit 1");
        let error = start_record(&adb, "SERIAL", None, None).await.expect_err("must fail");
        assert!(error.contains("did not start"), "{error}");
        assert!(error.contains("no permission"), "{error}");
    }

    #[tokio::test]
    async fn a_recording_that_keeps_running_counts_as_started() {
        let adb = fake_adb("sleep 3");
        let started = std::time::Instant::now();
        let message = start_record(&adb, "SERIAL", None, None).await.expect("recording starts");
        assert!(message.contains("/sdcard/Movies/adboard-"), "{message}");
        // It answered after the 1.5 s check, not after the whole recording.
        assert!(started.elapsed() < std::time::Duration::from_millis(2800));
    }
}
