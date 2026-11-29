//! The helper tools an iPhone needs, what is missing, and the download that fetches them.
//!
//! `checks()` is the doctor: one row per prerequisite with a plain "what is wrong" text. A row
//! is `download` (the agent can fetch it), `manual` (the person must do it: Apple's driver, a
//! Python install) or `none` (fine). `start_download()` runs one download in the background;
//! `status()` reports its progress. Nothing here touches Android.

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub const WDA_URL: &str = "https://github.com/appium/WebDriverAgent/releases/latest/download/WebDriverAgentRunner-Runner.zip";
pub const FFMPEG_WINDOWS_URL: &str =
    "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip";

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

/// `<tools>/py`: where `pip install --target` puts pymobiledevice3.
pub(crate) fn pmd3_dir(tools: &Path) -> PathBuf {
    tools.join("py")
}

pub(crate) fn pmd3_installed(tools: &Path) -> bool {
    pmd3_dir(tools).join("pymobiledevice3").is_dir()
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
    let pmd3 = pmd3_installed(tools);
    rows.push(Check {
        id: "pymobiledevice3",
        label: "pymobiledevice3 (starts WebDriverAgent over USB)",
        ok: pmd3,
        detail: if pmd3 {
            format!("Installed in {}", pmd3_dir(tools).display())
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
    let allow_http = url_override.is_some();
    match tool {
        "wda" => {
            let zip = tools.join("wda-download.zip");
            fetch_with_progress(url_override.unwrap_or(WDA_URL), &zip, allow_http).await?;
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
            fetch_with_progress(url_override.unwrap_or(FFMPEG_WINDOWS_URL), &zip, allow_http).await?;
            set_job(|j| j.message = "Unpacking".into());
            let dest = tools.join("ffmpeg");
            let (zip2, dest2) = (zip.clone(), dest.clone());
            let unpacked = tokio::task::spawn_blocking(move || extract_ffmpeg(&zip2, &dest2)).await.map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&zip);
            let path = unpacked?;
            Ok(format!("Saved {}", path.display()))
        }
        "pymobiledevice3" => {
            let python = tokio::task::spawn_blocking(find_python).await.map_err(|e| e.to_string())?;
            let python = python.ok_or_else(|| "Python 3.11 or newer was not found. Install it from python.org first".to_string())?;
            set_job(|j| j.message = "Installing with pip (this takes a minute)".into());
            let target = pmd3_dir(tools);
            let out = tokio::process::Command::new(&python)
                .args(["-m", "pip", "install", "--disable-pip-version-check", "--upgrade", "--target"])
                .arg(&target)
                .arg("pymobiledevice3>=11.50")
                .stdin(std::process::Stdio::null())
                .output()
                .await
                .map_err(|e| format!("cannot run {python}: {e}"))?;
            if !out.status.success() {
                let text = String::from_utf8_lossy(&out.stderr);
                let tail: Vec<&str> = text.trim().lines().rev().take(4).collect();
                return Err(format!("pip failed: {}", tail.into_iter().rev().collect::<Vec<_>>().join(" ")));
            }
            Ok(format!("Installed in {}", target.display()))
        }
        _ => Err("unknown tool".into()),
    }
}

async fn fetch_with_progress(url: &str, dest: &Path, allow_http: bool) -> Result<(), String> {
    super::fetch::download(url, dest, allow_http, |done, total| {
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
        std::fs::create_dir_all(pmd3_dir(&tools).join("pymobiledevice3")).unwrap();
        let rows = checks_in(&tools, true, true);
        assert!(rows.iter().filter(|r| r.id == "wda" || r.id == "pymobiledevice3").all(|r| r.ok && r.action == Action::None));
    }

    #[tokio::test]
    async fn downloads_follow_redirects_and_chunked_bodies() {
        let dir = temp("fetch");
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        for (chunked, hops) in [(false, 0), (false, 2), (true, 1)] {
            let port = serve(data.clone(), chunked, hops).await;
            let dest = dir.join(format!("f-{chunked}-{hops}.bin"));
            let mut last = (0, None);
            let n = super::super::fetch::download(&format!("http://127.0.0.1:{port}/start"), &dest, true, |d, t| last = (d, t)).await.unwrap();
            assert_eq!(n, data.len() as u64);
            assert_eq!(std::fs::read(&dest).unwrap(), data);
            assert_eq!(last.0, data.len() as u64);
            assert!(!dest.with_extension("bin.part").exists(), "no leftover .part file");
        }
    }

    #[tokio::test]
    async fn plain_http_is_refused_in_production() {
        let err = super::super::fetch::download("http://example.com/x", &temp("http").join("x"), false, |_, _| {}).await.unwrap_err();
        assert!(err.contains("https"), "{err}");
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
