//! The helper tools an iPhone needs, what is missing, and the download that fetches them.
//!
//! `checks()` is the doctor: one row per prerequisite with a plain "what is wrong" text. A row
//! is `download` (the agent can fetch it), `manual` (the person must do it: Apple's driver, a
//! Python install) or `none` (fine). `start_download()` runs one download in the background;
//! `status()` reports its progress. Nothing here touches Android.

use super::fetch::Rules;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The fetch scripts' pins, so a version and its checksum are changed in one place (docs/deployment.md).
const PINNED_VERSIONS: &str = include_str!("../../../../scripts/deps.versions");
const PINNED_SUMS: &str = include_str!("../../../../scripts/deps.sha256");

const WDA_FILE: &str = "WebDriverAgentRunner-Runner.zip";
/// Not pinned: BtbN replaces this build every day and deletes dated ones after a while, so a recorded checksum would soon
/// refuse every download.
pub const FFMPEG_WINDOWS_URL: &str =
    "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip";

/// The address and SHA-256 of the pinned WebDriverAgent.
fn wda_release() -> Option<(String, &'static str)> {
    let version = PINNED_VERSIONS.lines().find_map(|l| l.trim().strip_prefix("WDA_PINNED="))?;
    let sum = PINNED_SUMS.lines().filter_map(|l| l.split_once("  ")).find(|(_, name)| name.trim() == WDA_FILE)?.0;
    Some((format!("https://github.com/appium/WebDriverAgent/releases/download/v{version}/{WDA_FILE}"), sum))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    None,
    Download,
    Manual,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub id: &'static str,
    pub label: &'static str,
    pub ok: bool,
    pub detail: String,
    pub action: Action,
}

pub const TOOL_IDS: [&str; 3] = ["ffmpeg", "pymobiledevice3", "wda"];

fn exe(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

pub fn ffmpeg_path(tools: &Path) -> Option<PathBuf> {
    let own = tools.join("ffmpeg").join(exe("ffmpeg"));
    if own.is_file() {
        return Some(own);
    }
    crate::video::ffmpeg_binary()
}

pub fn wda_ipa_path(tools: &Path) -> PathBuf {
    tools.join("WebDriverAgentRunner.ipa")
}

/// `<tools>/venv`: the virtual environment pymobiledevice3 is installed into. A venv (not
/// `pip install --target`) because pywin32, which pymobiledevice3 needs on Windows, is only importable
/// through a `.pth` file, and Python ignores `.pth` files outside a real site folder.
pub(crate) fn venv_dir(tools: &Path) -> PathBuf {
    tools.join("venv")
}

pub(crate) fn venv_python(tools: &Path) -> PathBuf {
    if cfg!(windows) { venv_dir(tools).join("Scripts").join("python.exe") } else { venv_dir(tools).join("bin").join("python") }
}

/// The Python that runs pymobiledevice3: `ADBOARD_IOS_PYTHON` (one the person set up) or the venv's.
pub(crate) fn helper_python(tools: &Path) -> Option<PathBuf> {
    if let Some(own) = crate::env::var("IOS_PYTHON").ok().map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(own);
    }
    Some(venv_python(tools)).filter(|p| p.is_file())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pmd3State {
    Missing,
    /// The Python is there but `import pymobiledevice3` fails.
    Broken,
    Working,
}

/// Can the helper Python import pymobiledevice3? (A short blocking run: call from `spawn_blocking`.)
pub(crate) fn pmd3_state(tools: &Path) -> Pmd3State {
    let Some(python) = helper_python(tools) else { return Pmd3State::Missing };
    let mut cmd = std::process::Command::new(python);
    cmd.args(["-c", "import pymobiledevice3"]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let Ok(mut child) = cmd.spawn() else { return Pmd3State::Broken };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return if status.success() { Pmd3State::Working } else { Pmd3State::Broken },
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Pmd3State::Broken;
            }
        }
    }
}


/// A Python 3.11+ on PATH (`python`, `python3`, `py`), by its command name.
pub(crate) fn find_python() -> Option<String> {
    for name in ["python", "python3", "py"] {
        let Ok(out) = std::process::Command::new(name).arg("--version").output() else { continue };
        let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
        if let Some(v) = text.trim().strip_prefix("Python ") {
            let mut parts = v.split('.').map(|p| p.trim().parse::<u32>().unwrap_or(0));
            let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
            if (major, minor) >= (3, 11) {
                return Some(name.to_string());
            }
        }
    }
    None
}

/// Where Apple's USB service (usbmuxd) listens: Apple Mobile Device Service on Windows, a socket elsewhere.
pub(crate) fn usbmux_reachable() -> bool {
    if let Ok(addr) = crate::env::var("USBMUXD_ADDRESS") {
        if let Some(sock) = addr.strip_prefix("unix:") {
            return Path::new(sock).exists();
        }
        return addr.parse().ok().is_some_and(|a| std::net::TcpStream::connect_timeout(&a, std::time::Duration::from_millis(800)).is_ok());
    }
    if cfg!(windows) {
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 27015));
        std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(800)).is_ok()
    } else {
        Path::new("/var/run/usbmuxd").exists()
    }
}

/// The doctor. Blocking (it runs `python --version` and a short socket connect): call it from
/// `spawn_blocking`.
pub fn checks() -> Vec<Check> {
    checks_in(&crate::paths::ios_tools_dir(), usbmux_reachable(), find_python().is_some())
}

pub fn checks_in(tools: &Path, usbmux: bool, python: bool) -> Vec<Check> {
    let mut rows = Vec::new();
    rows.push(Check {
        id: "usbmux",
        label: "Apple USB driver",
        ok: usbmux,
        detail: if usbmux {
            "Apple Mobile Device Service is running".into()
        } else if cfg!(windows) {
            "Install iTunes from apple.com (not the Microsoft Store version) or the Apple Devices app, then reconnect the iPhone".into()
        } else {
            "usbmuxd is not running. Install usbmuxd (Linux) or connect the iPhone to a Mac host".into()
        },
        action: if usbmux { Action::None } else { Action::Manual },
    });
    let ffmpeg = ffmpeg_path(tools);
    rows.push(Check {
        id: "ffmpeg",
        label: "ffmpeg (turns the iPhone picture into video)",
        ok: ffmpeg.is_some(),
        detail: match &ffmpeg {
            Some(p) => format!("Found {}", p.display()),
            None if cfg!(windows) => "Not found. Download it here".into(),
            None => "Not found. Install ffmpeg with your package manager".into(),
        },
        action: match (&ffmpeg, cfg!(windows)) {
            (Some(_), _) => Action::None,
            (None, true) => Action::Download,
            (None, false) => Action::Manual,
        },
    });
    let state = pmd3_state(tools);
    let pmd3 = state == Pmd3State::Working;
    rows.push(Check {
        id: "pymobiledevice3",
        label: "pymobiledevice3 (starts WebDriverAgent over USB)",
        ok: pmd3,
        detail: if pmd3 {
            format!("Installed in {}", venv_dir(tools).display())
        } else if state == Pmd3State::Broken && python {
            "Installed but not working (a module is missing). Download it again here".into()
        } else if python {
            "Not installed. Download it here (uses the Python on this computer)".into()
        } else {
            "Needs Python 3.11 or newer. Install it from python.org (tick \"Add python.exe to PATH\"), then download this".into()
        },
        action: match (pmd3, python) {
            (true, _) => Action::None,
            (false, true) => Action::Download,
            (false, false) => Action::Manual,
        },
    });
    let ipa = wda_ipa_path(tools);
    rows.push(Check {
        id: "wda",
        label: "WebDriverAgent app for the iPhone",
        ok: ipa.is_file(),
        detail: if ipa.is_file() {
            format!("{} (sign and install it on the phone with Sideloadly; a free Apple ID signature lasts 7 days)", ipa.display())
        } else {
            "Not downloaded. Download it here, then install it on the phone with Sideloadly".into()
        },
        action: if ipa.is_file() { Action::None } else { Action::Download },
    });
    rows
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub tool: String,
    /// "running", "done" or "error"
    pub state: &'static str,
    pub message: String,
    pub done_bytes: u64,
    pub total_bytes: Option<u64>,
}

fn job_slot() -> &'static Mutex<Option<Job>> {
    static SLOT: OnceLock<Mutex<Option<Job>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

pub fn status() -> Option<Job> {
    job_slot().lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn set_job(update: impl FnOnce(&mut Job)) {
    if let Some(job) = job_slot().lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        update(job);
    }
}

/// Start downloading one tool in the background. Only one download runs at a time.
pub fn start_download(tool: &str) -> Result<(), String> {
    let tool = TOOL_IDS.iter().find(|t| **t == tool).copied().ok_or_else(|| "unknown tool".to_string())?;
    let mut slot = job_slot().lock().unwrap_or_else(|e| e.into_inner());
    if slot.as_ref().is_some_and(|j| j.state == "running") {
        return Err("a download is already running".into());
    }
    *slot = Some(Job { tool: tool.into(), state: "running", message: "Starting".into(), done_bytes: 0, total_bytes: None });
    drop(slot);
    let tools = crate::paths::ios_tools_dir();
    tokio::spawn(async move {
        let result = run(tool, &tools, None).await;
        set_job(|j| match result {
            Ok(msg) => {
                j.state = "done";
                j.message = msg;
            }
            Err(msg) => {
                j.state = "error";
                j.message = msg;
            }
        });
    });
    Ok(())
}

/// `url_override` is for tests (a local http server); production always uses the fixed URLs.
pub async fn run(tool: &str, tools: &Path, url_override: Option<&str>) -> Result<String, String> {
    std::fs::create_dir_all(tools).map_err(|e| format!("cannot create {}: {e}", tools.display()))?;
    let local = url_override.is_some();
    match tool {
        "wda" => {
            let zip = tools.join("wda-download.zip");
            let (url, sum) = wda_release().ok_or("no WebDriverAgent version is recorded in scripts/deps.versions")?;
            let rules = Rules { sha256: (!local).then_some(sum), local };
            fetch_with_progress(url_override.unwrap_or(&url), &zip, rules).await?;
            set_job(|j| j.message = "Building the .ipa".into());
            let dest = wda_ipa_path(tools);
            let (zip2, dest2) = (zip.clone(), dest.clone());
            let built = tokio::task::spawn_blocking(move || build_ipa(&zip2, &dest2)).await.map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&zip);
            built?;
            Ok(format!("Saved {}", dest.display()))
        }
        "ffmpeg" => {
            if !cfg!(windows) && url_override.is_none() {
                return Err("ffmpeg is downloaded on Windows only. Install it with your package manager".into());
            }
            let zip = tools.join("ffmpeg-download.zip");
            fetch_with_progress(url_override.unwrap_or(FFMPEG_WINDOWS_URL), &zip, Rules { sha256: None, local }).await?;
            set_job(|j| j.message = "Unpacking".into());
            let dest = tools.join("ffmpeg");
            let (zip2, dest2) = (zip.clone(), dest.clone());
            let unpacked = tokio::task::spawn_blocking(move || extract_ffmpeg(&zip2, &dest2)).await.map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&zip);
            let path = unpacked?;
            Ok(format!("Saved {}", path.display()))
        }
        "pymobiledevice3" => {
            if crate::env::var("IOS_PYTHON").is_ok_and(|p| std::path::Path::new(&p).is_file()) {
                return Err("ADBOARD_IOS_PYTHON is set: ADBoard uses that Python. Install pymobiledevice3 into it yourself".into());
            }
            let python = tokio::task::spawn_blocking(find_python).await.map_err(|e| e.to_string())?;
            let python = python.ok_or_else(|| "Python 3.11 or newer was not found. Install it from python.org first".to_string())?;
            let venv = venv_dir(tools);
            set_job(|j| j.message = "Creating a Python environment".into());
            let mut make = tokio::process::Command::new(&python);
            make.args(["-m", "venv", "--clear"]).arg(&venv).stdin(std::process::Stdio::null());
            run_tool(make, "cannot create the Python environment").await?;
            let venv_py = venv_python(tools);
            set_job(|j| j.message = "Installing pymobiledevice3 with pip (this takes a minute)".into());
            // Not pinned: pip checks each package against the index, but a full hash list would differ per system and Python.
            let mut pip = tokio::process::Command::new(&venv_py);
            pip.args(["-m", "pip", "install", "--disable-pip-version-check", "--upgrade", "pymobiledevice3>=11.50"]).stdin(std::process::Stdio::null());
            run_tool(pip, "pip failed").await?;
            let tools2 = tools.to_path_buf();
            let state = tokio::task::spawn_blocking(move || pmd3_state(&tools2)).await.map_err(|e| e.to_string())?;
            if state != Pmd3State::Working {
                return Err("pymobiledevice3 was installed but cannot be imported. See the ADBoard log".into());
            }
            // The first version installed into <tools>/py, which cannot work on Windows.
            let _ = std::fs::remove_dir_all(tools.join("py"));
            Ok(format!("Installed in {}", venv.display()))
        }
        _ => Err("unknown tool".into()),
    }
}

/// Run a command to the end; on failure return `what` plus the last lines of its error output.
async fn run_tool(mut cmd: tokio::process::Command, what: &str) -> Result<(), String> {
    // An install does not go on after ADBoard was stopped. The next one starts with a clean environment.
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let out = cmd.output().await.map_err(|e| format!("{what}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr);
    let tail: Vec<&str> = text.trim().lines().rev().take(4).collect();
    Err(format!("{what}: {}", tail.into_iter().rev().collect::<Vec<_>>().join(" ")))
}

async fn fetch_with_progress(url: &str, dest: &Path, rules: Rules<'_>) -> Result<(), String> {
    super::fetch::download(url, dest, rules, |done, total| {
        set_job(|j| {
            j.done_bytes = done;
            j.total_bytes = total;
            j.message = "Downloading".into();
        })
    })
    .await
    .map(|_| ())
}

fn safe_member(name: &str) -> bool {
    let parts: Vec<&str> = name.split('/').collect();
    !(name.ends_with('/')
        || name.starts_with('/')
        || name.starts_with("__MACOSX/")
        || parts.contains(&"..")
        || parts.last().is_some_and(|p| p.starts_with("._") || *p == ".DS_Store"))
}

/// Appium's unsigned WDA zip -> `.ipa` (`Payload/<name>.app/...`), ready for Sideloadly.
pub fn build_ipa(zip_path: &Path, dest: &Path) -> Result<(), String> {
    use std::io::{Read, Write};
    let mut src = zip::ZipArchive::new(std::fs::File::open(zip_path).map_err(|e| e.to_string())?)
        .map_err(|_| "The download is not a zip archive".to_string())?;
    let names: Vec<String> = src.file_names().filter(|n| safe_member(n)).map(str::to_owned).collect();
    let app_root = names
        .iter()
        .filter_map(|n| n.find(".app/").map(|i| n[..i + 5].to_string()))
        .min_by_key(String::len)
        .ok_or_else(|| "Unexpected archive layout: no .app bundle inside".to_string())?;
    let prefix = app_root.trim_end_matches('/').rfind('/').map(|i| &app_root[..=i]).unwrap_or("").to_string();
    let tmp = dest.with_extension("ipa.part");
    let result = (|| -> Result<(), String> {
        let mut out = zip::ZipWriter::new(std::fs::File::create(&tmp).map_err(|e| e.to_string())?);
        for name in names.iter().filter(|n| n.starts_with(&app_root)) {
            let mut entry = src.by_name(name).map_err(|e| e.to_string())?;
            let mut options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            if let Some(mode) = entry.unix_mode() {
                options = options.unix_permissions(mode & 0o7777);
            }
            let mut data = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut data).map_err(|e| e.to_string())?;
            out.start_file(format!("Payload/{}", &name[prefix.len()..]), options).map_err(|e| e.to_string())?;
            out.write_all(&data).map_err(|e| e.to_string())?;
        }
        out.finish().map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, dest).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Pull `ffmpeg.exe` out of the BtbN archive (`<root>/bin/ffmpeg.exe`) into `dest_dir`.
pub fn extract_ffmpeg(zip_path: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(zip_path).map_err(|e| e.to_string())?)
        .map_err(|_| "The download is not a zip archive".to_string())?;
    let wanted = exe("ffmpeg");
    let name = zip
        .file_names()
        .filter(|n| safe_member(n))
        .find(|n| n.rsplit('/').next() == Some(wanted.as_str()) && n.contains("bin/"))
        .map(str::to_owned)
        .ok_or_else(|| format!("{wanted} is not in the archive"))?;
    std::fs::create_dir_all(dest_dir).map_err(|e| e.to_string())?;
    let dest = dest_dir.join(&wanted);
    let tmp = dest.with_extension("part");
    let mut entry = zip.by_name(&name).map_err(|e| e.to_string())?;
    let mut file = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    std::io::copy(&mut entry, &mut file).map_err(|e| e.to_string())?;
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
    }
    std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("adboard-ios-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const LOCAL: Rules = Rules { sha256: None, local: true };

    fn zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, data) in files {
            out.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            out.write_all(data).unwrap();
        }
        out.finish().unwrap().into_inner()
    }

    /// Serves `body` for any GET: first `redirect_hops` requests answer 302 to `/real`.
    async fn serve(body: Vec<u8>, chunked: bool, redirect_hops: usize) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hops = std::sync::Arc::new(Mutex::new(redirect_hops));
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else { return };
                let (body, hops) = (body.clone(), hops.clone());
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = s.read(&mut buf).await;
                    let redirect = {
                        let mut h = hops.lock().unwrap();
                        if *h > 0 { *h -= 1; true } else { false }
                    };
                    if redirect {
                        let _ = s.write_all(b"HTTP/1.1 302 Found\r\nLocation: /real\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                    } else if chunked {
                        let mut resp = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec();
                        for part in body.chunks(7) {
                            resp.extend_from_slice(format!("{:x}\r\n", part.len()).as_bytes());
                            resp.extend_from_slice(part);
                            resp.extend_from_slice(b"\r\n");
                        }
                        resp.extend_from_slice(b"0\r\n\r\n");
                        let _ = s.write_all(&resp).await;
                    } else {
                        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                        let _ = s.write_all(head.as_bytes()).await;
                        let _ = s.write_all(&body).await;
                    }
                });
            }
        });
        port
    }

    /// A stand-in for the venv's Python: a script that exits with `code` whatever it is asked.
    #[cfg(unix)]
    fn fake_venv_python(tools: &Path, code: i32) {
        use std::os::unix::fs::PermissionsExt;
        let py = venv_python(tools);
        std::fs::create_dir_all(py.parent().unwrap()).unwrap();
        std::fs::write(&py, format!("#!/bin/sh\nexit {code}\n")).unwrap();
        std::fs::set_permissions(&py, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn the_venv_layout_is_per_os() {
        let tools = Path::new("T");
        let py = venv_python(tools);
        assert!(py.starts_with("T/venv") || py.starts_with("T\\venv"));
        assert!(if cfg!(windows) { py.ends_with("Scripts/python.exe") } else { py.ends_with("bin/python") }, "{py:?}");
    }

    #[test]
    fn the_doctor_says_what_to_do_for_each_missing_tool() {
        let tools = temp("doctor");
        let rows = checks_in(&tools, false, false);
        let by = |id: &str| rows.iter().find(|r| r.id == id).unwrap();
        assert_eq!(by("usbmux").action, Action::Manual);
        assert_eq!(by("wda").action, Action::Download);
        assert!(!by("pymobiledevice3").ok && by("pymobiledevice3").action == Action::Manual, "no python: manual");
        assert_eq!(checks_in(&tools, true, true).iter().find(|r| r.id == "pymobiledevice3").unwrap().action, Action::Download);
        std::fs::write(wda_ipa_path(&tools), b"x").unwrap();
        // The old --target install is not an install any more.
        std::fs::create_dir_all(tools.join("py").join("pymobiledevice3")).unwrap();
        assert!(!checks_in(&tools, true, true).iter().find(|r| r.id == "pymobiledevice3").unwrap().ok);
    }

    #[cfg(unix)]
    #[test]
    fn a_python_that_cannot_import_the_helper_is_broken_not_installed() {
        let tools = temp("broken");
        fake_venv_python(&tools, 1);
        assert_eq!(pmd3_state(&tools), Pmd3State::Broken);
        let row = checks_in(&tools, true, true).into_iter().find(|r| r.id == "pymobiledevice3").unwrap();
        assert!(!row.ok && row.action == Action::Download && row.detail.contains("not working"), "{row:?}");
        fake_venv_python(&tools, 0);
        assert_eq!(pmd3_state(&tools), Pmd3State::Working);
        let row = checks_in(&tools, true, true).into_iter().find(|r| r.id == "pymobiledevice3").unwrap();
        assert!(row.ok && row.action == Action::None);
        assert_eq!(pmd3_state(&temp("none")), Pmd3State::Missing);
    }

    #[tokio::test]
    async fn downloads_follow_redirects_and_chunked_bodies() {
        let dir = temp("fetch");
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        for (chunked, hops) in [(false, 0), (false, 2), (true, 1)] {
            let port = serve(data.clone(), chunked, hops).await;
            let dest = dir.join(format!("f-{chunked}-{hops}.bin"));
            let mut last = (0, None);
            let n = super::super::fetch::download(&format!("http://127.0.0.1:{port}/start"), &dest, LOCAL, |d, t| last = (d, t)).await.unwrap();
            assert_eq!(n, data.len() as u64);
            assert_eq!(std::fs::read(&dest).unwrap(), data);
            assert_eq!(last.0, data.len() as u64);
            assert!(!dest.with_extension("bin.part").exists(), "no leftover .part file");
        }
    }

    /// Refused before anything is asked over the network.
    #[tokio::test]
    async fn only_https_from_the_hosts_the_tools_are_published_on() {
        let dest = temp("hosts").join("x");
        let ask = |url: &'static str| super::super::fetch::download(url, &dest, Rules::default(), |_, _| {});
        assert!(ask("http://github.com/x").await.unwrap_err().contains("https"));
        for url in ["https://example.com/x", "https://github.com.evil.test/x", "https://github.com@evil.test/x", "https://github.com:8443/x", "https://127.0.0.1/x"] {
            let err = ask(url).await.unwrap_err();
            assert!(err.contains("are not allowed"), "{url}: {err}");
        }
    }

    #[tokio::test]
    async fn a_file_with_another_checksum_is_deleted() {
        let dir = temp("sum");
        let port = serve(b"tampered".to_vec(), false, 1).await;
        let url = format!("http://127.0.0.1:{port}/x");
        // Of "tampered", from sha256sum.
        let right = "d121be3103007b41edf96f8262925f8c7d61894afe9a041843b631f69445bc57";
        let wrong = "0".repeat(64);
        let err = super::super::fetch::download(&url, &dir.join("a.zip"), Rules { sha256: Some(&wrong), local: true }, |_, _| {}).await.unwrap_err();
        assert!(err.contains(right) && err.contains("deleted"), "{err}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "neither the file nor its .part is left");
        super::super::fetch::download(&url, &dir.join("a.zip"), Rules { sha256: Some(right), local: true }, |_, _| {}).await.unwrap();
        assert_eq!(std::fs::read(dir.join("a.zip")).unwrap(), b"tampered");
    }

    #[test]
    fn webdriveragent_is_pinned_with_its_checksum() {
        let (url, sum) = wda_release().expect("a version and a sum in scripts/deps.versions and scripts/deps.sha256");
        assert!(url.starts_with("https://github.com/appium/WebDriverAgent/releases/download/v") && url.ends_with(WDA_FILE) && !url.contains("latest"), "{url}");
        assert!(sum.len() == 64 && sum.chars().all(|c| c.is_ascii_hexdigit()), "{sum}");
    }

    /// For whoever moves the pin: set `ADBOARD_TEST_WDA_ZIP` to the file of the new release.
    #[test]
    fn the_pinned_file_has_the_recorded_checksum_and_becomes_an_ipa() {
        use sha2::Digest;
        let Some(file) = std::env::var_os("ADBOARD_TEST_WDA_ZIP").map(PathBuf::from) else { return };
        let got: String = sha2::Sha256::digest(std::fs::read(&file).unwrap()).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(got, wda_release().unwrap().1);
        let ipa = temp("real-wda").join("w.ipa");
        build_ipa(&file, &ipa).unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&ipa).unwrap()).unwrap();
        assert!(zip.by_name("Payload/WebDriverAgentRunner-Runner.app/Info.plist").is_ok());
    }

    #[tokio::test]
    async fn wda_download_becomes_an_ipa_with_a_payload_folder() {
        let zip = zip_bytes(&[
            ("WebDriverAgentRunner-Runner.app/Info.plist", b"plist"),
            ("WebDriverAgentRunner-Runner.app/WebDriverAgentRunner-Runner", b"bin"),
            ("__MACOSX/._junk", b"x"),
            ("WebDriverAgentRunner-Runner.app/._skip", b"x"),
        ]);
        let port = serve(zip, false, 1).await;
        let tools = temp("wda");
        let msg = run("wda", &tools, Some(&format!("http://127.0.0.1:{port}/w.zip"))).await.unwrap();
        assert!(msg.contains("WebDriverAgentRunner.ipa"));
        let mut ipa = zip::ZipArchive::new(std::fs::File::open(wda_ipa_path(&tools)).unwrap()).unwrap();
        let mut names: Vec<String> = ipa.file_names().map(str::to_owned).collect();
        names.sort();
        assert_eq!(names, vec![
            "Payload/WebDriverAgentRunner-Runner.app/Info.plist",
            "Payload/WebDriverAgentRunner-Runner.app/WebDriverAgentRunner-Runner",
        ]);
        assert!(ipa.by_name("Payload/WebDriverAgentRunner-Runner.app/Info.plist").is_ok());
        assert!(!tools.join("wda-download.zip").exists(), "the temporary zip is removed");
    }

    #[test]
    fn a_bad_archive_is_a_clear_error_and_leaves_nothing() {
        let dir = temp("bad");
        std::fs::write(dir.join("a.zip"), b"not a zip").unwrap();
        assert!(build_ipa(&dir.join("a.zip"), &dir.join("a.ipa")).unwrap_err().contains("not a zip"));
        std::fs::write(dir.join("b.zip"), zip_bytes(&[("readme.txt", b"x")])).unwrap();
        assert!(build_ipa(&dir.join("b.zip"), &dir.join("b.ipa")).unwrap_err().contains("no .app"));
        assert!(!dir.join("b.ipa").exists() && !dir.join("b.ipa.part").exists());
    }

    #[test]
    fn ffmpeg_is_taken_from_the_bin_folder_only() {
        let dir = temp("ffm");
        let name = exe("ffmpeg");
        let zip = zip_bytes(&[("ffmpeg-x/doc/ffmpeg.txt", b"d"), (&format!("ffmpeg-x/bin/{name}"), b"EXE"), ("ffmpeg-x/bin/ffplay.exe", b"P")]);
        std::fs::write(dir.join("f.zip"), zip).unwrap();
        let path = extract_ffmpeg(&dir.join("f.zip"), &dir.join("out")).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"EXE");
        assert_eq!(std::fs::read_dir(dir.join("out")).unwrap().count(), 1);
    }

    #[test]
    fn archive_paths_that_escape_are_ignored() {
        assert!(!safe_member("../evil"));
        assert!(!safe_member("a/../../evil"));
        assert!(!safe_member("/abs"));
        assert!(safe_member("Payload/x.app/Info.plist"));
    }
}
