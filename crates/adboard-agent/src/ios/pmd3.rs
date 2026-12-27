//! Talking to the iPhone through the pymobiledevice3 command line (installed by "Download tools"
//! into `<tools>/py`). Everything that parses its output is a pure function, tested on fixture text;
//! `Pmd3` is a trait so the bring-up logic can be tested without Python or a phone.

use serde_json::Value;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::Duration;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, Default)]
pub struct Output {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    pub fn ok(&self) -> bool {
        self.code == 0
    }
    /// stderr and stdout together, for matching error text.
    pub fn text(&self) -> String {
        format!("{}\n{}", self.stderr, self.stdout)
    }
}

/// A long-running child (WebDriverAgent runner, a port forward). Dropping it stops it.
pub trait Proc: Send {
    fn alive(&mut self) -> bool;
    /// The exit code once the process has ended (None while it runs, or when it was killed).
    fn exit_code(&mut self) -> Option<i32>;
    fn stop(&mut self);
    /// The last lines of its log, for error messages.
    fn tail(&self) -> String;
}

pub trait Pmd3: Send + Sync + 'static {
    fn run(&self, args: Vec<String>, limit: Duration) -> BoxFuture<'_, Result<Output, String>>;
    fn spawn(&self, name: &str, args: Vec<String>) -> Result<Box<dyn Proc>, String>;
}

/// What is wrong, in the words the person needs. `Other` carries the tool's own last lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    NotTrusted,
    DevModeOff,
    NoImage,
    /// Mounting did not finish in time.
    MountSlow,
    NoWda,
    UntrustedDeveloper,
    NeedsTunnel,
    NoUsbDriver,
    /// pymobiledevice3 cannot be imported (a module such as pywin32 is missing).
    BrokenInstall,
    Other(String),
}

impl Problem {
    pub fn message(&self) -> String {
        match self {
            Problem::NotTrusted => "The iPhone has not trusted this computer. Unlock it and tap Trust.".into(),
            Problem::DevModeOff => "Developer Mode is off. On the iPhone: Settings > Privacy & Security > Developer Mode, turn it on and restart.".into(),
            Problem::NoImage => "Could not mount the Developer Disk Image. This needs internet the first time (Apple servers), and the iPhone must be unlocked.".into(),
            Problem::MountSlow => "Mounting the Developer Disk Image is taking too long. Unlock the iPhone and keep it awake, check the internet connection (the image is downloaded the first time), then press Restart.".into(),
            Problem::NoWda => "WebDriverAgent is not installed on the iPhone. Download it in Settings > iPhone tools, then install it with Sideloadly.".into(),
            Problem::UntrustedDeveloper => "The iPhone does not trust the WebDriverAgent developer. Settings > General > VPN & Device Management > your Apple ID > Trust. A free Apple ID signature lasts 7 days: install it again if it expired.".into(),
            Problem::NeedsTunnel => "This iOS version (17.0 to 17.3) needs administrator rights. Update the iPhone to iOS 17.4 or later.".into(),
            Problem::NoUsbDriver => "Apple's USB driver is not running. Install iTunes from apple.com or the Apple Devices app, then reconnect the iPhone.".into(),
            Problem::BrokenInstall => "The iPhone helper (pymobiledevice3) is not installed correctly. Download it again in Settings > iPhone tools.".into(),
            Problem::Other(text) => text.clone(),
        }
    }

    /// Fixes that wait for the person: retry quietly, never give up.
    pub fn needs_person(&self) -> bool {
        !matches!(self, Problem::Other(_) | Problem::NoImage | Problem::MountSlow)
    }
}

/// Map the tool's error text to a problem. None when nothing matches.
pub fn explain(text: &str) -> Option<Problem> {
    let t = text.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|n| t.contains(n));
    if has(&["modulenotfounderror", "no module named", "importerror"]) {
        return Some(Problem::BrokenInstall);
    }
    if has(&["pairingdialogresponsepending", "passwordprotected", "invalidhostid", "not trusted", "trust dialog", "pair"]) && has(&["pairing", "trust", "passwordprotected", "invalidhostid"]) {
        return Some(Problem::NotTrusted);
    }
    if has(&["developer mode"]) && has(&["not enabled", "disabled", "off", "turn on", "enable", "not turned on"]) {
        return Some(Problem::DevModeOff);
    }
    if has(&["tunneld", "remote tunnel", "requires admin", "must be run as admin"]) {
        return Some(Problem::NeedsTunnel);
    }
    if has(&["invalid code signature", "profile has not been explicitly trusted", "untrusted developer", "no code signature", "not been trusted", "could not be verified"]) {
        return Some(Problem::UntrustedDeveloper);
    }
    if has(&["developerdiskimage", "developer disk image", "personalized image", "ddi"]) {
        return Some(Problem::NoImage);
    }
    if has(&["failed to connect to usbmuxd", "usbmuxd is not running", "could not connect to usbmux"]) {
        return Some(Problem::NoUsbDriver);
    }
    None
}

/// `explain`, else the last few lines of the output.
pub fn problem_from(text: &str, what: &str) -> Problem {
    explain(text).unwrap_or_else(|| {
        let tail: Vec<&str> = text.trim().lines().rev().filter(|l| !l.trim().is_empty()).take(3).collect();
        let tail = tail.into_iter().rev().collect::<Vec<_>>().join(" ");
        Problem::Other(if tail.is_empty() { what.to_string() } else { format!("{what}: {tail}") })
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbPhone {
    pub udid: String,
    pub name: String,
    pub product_type: String,
    pub version: String,
    /// False when usbmux lists the phone but its details need a Trust first.
    pub trusted: bool,
}

impl UsbPhone {
    /// (major, minor) of the iOS version; (0, 0) if unknown.
    pub fn ios(&self) -> (u32, u32) {
        let mut p = self.version.split('.').map(|s| s.trim().parse::<u32>().unwrap_or(0));
        (p.next().unwrap_or(0), p.next().unwrap_or(0))
    }
}

/// The JSON part of the output: the tool may print log lines before it.
fn json_in(text: &str) -> Option<Value> {
    let start = text.find(['[', '{'])?;
    serde_json::from_str(text[start..].trim()).ok().or_else(|| {
        // Trailing log lines: cut at the last closing bracket.
        let end = text.rfind([']', '}'])?;
        serde_json::from_str(&text[start..=end]).ok()
    })
}

fn s(v: &Value, keys: &[&str]) -> String {
    keys.iter().find_map(|k| v.get(*k).and_then(Value::as_str)).unwrap_or("").to_string()
}

/// `usbmux list --usb` (JSON array of device dictionaries).
pub fn parse_usbmux_list(stdout: &str) -> Vec<UsbPhone> {
    let Some(Value::Array(items)) = json_in(stdout) else { return Vec::new() };
    items
        .iter()
        .filter(|d| d.is_object())
        .filter_map(|d| {
            let udid = s(d, &["Identifier", "UniqueDeviceID", "SerialNumber"]);
            if udid.is_empty() {
                return None;
            }
            let conn = s(d, &["ConnectionType"]);
            if !conn.is_empty() && !conn.eq_ignore_ascii_case("usb") {
                return None;
            }
            Some(UsbPhone {
                udid,
                name: { let n = s(d, &["DeviceName"]); if n.is_empty() { "iPhone".into() } else { n } },
                product_type: s(d, &["ProductType"]),
                version: s(d, &["ProductVersion"]),
                trusted: true,
            })
        })
        .collect()
}

/// `usbmux list --usb --simple`: one UDID per entry (JSON array of strings).
pub fn parse_simple_list(stdout: &str) -> Vec<String> {
    match json_in(stdout) {
        Some(Value::Array(items)) => items.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
        _ => Vec::new(),
    }
}

/// `amfi developer-mode-status`: "true" or "false".
pub fn parse_dev_mode(stdout: &str) -> bool {
    stdout.trim().to_ascii_lowercase().starts_with("true")
}

/// `apps list --type User` (JSON object keyed by bundle id, or a list): the installed WebDriverAgent runner.
pub fn find_wda_bundle(stdout: &str) -> Option<String> {
    let apps: Vec<(String, Value)> = match json_in(stdout)? {
        Value::Object(map) => map.into_iter().collect(),
        Value::Array(list) => list
            .into_iter()
            .filter_map(|a| Some((a.get("CFBundleIdentifier")?.as_str()?.to_string(), a)))
            .collect(),
        _ => return None,
    };
    let is_wda = |bundle: &str, info: &Value| {
        // Re-signing tools may rename the bundle id: look at the names too.
        let mut names = vec![bundle.to_string()];
        for k in ["CFBundleName", "CFBundleExecutable", "CFBundleDisplayName"] {
            names.push(s(info, &[k]));
        }
        names.iter().any(|n| n.to_ascii_lowercase().contains("webdriveragent"))
    };
    let mut candidates: Vec<String> = apps.iter().filter(|(b, i)| !b.is_empty() && is_wda(b, i)).map(|(b, _)| b.clone()).collect();
    candidates.sort_by_key(|b| (!b.to_ascii_lowercase().contains("xctrunner"), b.len()));
    candidates.into_iter().next()
}

/// The last line of a tool's output as one short readable phrase for the status text: progress bars rewrite a
/// line with `\r`, and log lines carry a time stamp, host and level that mean nothing to the person.
pub fn clean_line(raw: &str) -> String {
    let line = raw.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
    let line = line.rsplit('\r').find(|p| !p.trim().is_empty()).unwrap_or(line).trim();
    let line = match line.find("] ") {
        Some(i) if line[..i].contains('[') => &line[i + 2..],
        _ => line,
    };
    let line = ["INFO ", "WARNING ", "ERROR ", "DEBUG "].iter().fold(line, |l, level| l.strip_prefix(level).unwrap_or(l));
    line.chars().take(90).collect()
}

/// A free local TCP port.
pub fn free_port() -> Option<u16> {
    std::net::TcpListener::bind(("127.0.0.1", 0)).ok().and_then(|l| l.local_addr().ok()).map(|a| a.port())
}

pub const WDA_PORT: u16 = 8100;
pub const MJPEG_PORT: u16 = 9100;

pub fn xcuitest_args(bundle: &str, udid: &str, ios: (u32, u32)) -> Vec<String> {
    let mut a: Vec<String> = ["developer", "dvt", "xcuitest", bundle, "--udid", udid].map(String::from).into();
    // iOS 17.4+: an in-process userspace tunnel, no administrator rights.
    if ios >= (17, 4) {
        a.push("--userspace".into());
    }
    a
}

pub fn forward_args(local: u16, remote: u16, udid: &str) -> Vec<String> {
    ["usbmux", "forward", &local.to_string(), &remote.to_string(), "--udid", udid].map(String::from).into()
}

/// The real thing: `python -m pymobiledevice3 ...` from the tools folder.
pub struct RealPmd3 {
    pub tools: PathBuf,
    pub logs: PathBuf,
}

impl RealPmd3 {
    fn command(&self, module: [&str; 2], args: &[String]) -> Result<tokio::process::Command, String> {
        let python = super::tools::helper_python(&self.tools).ok_or_else(|| Problem::BrokenInstall.message())?;
        let mut cmd = tokio::process::Command::new(python);
        cmd.args(module).args(args);
        cmd.env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8").env("NO_COLOR", "1").env("PYTHONUNBUFFERED", "1");
        cmd.stdin(std::process::Stdio::null()).kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        Ok(cmd)
    }
}

/// Runs the helper as its documentation does.
const MODULE: [&str; 2] = ["-m", "pymobiledevice3"];

struct RealProc {
    /// Holds the write end of the helper's input too, which is what ties it to the agent outside Windows (`tie`).
    child: tokio::process::Child,
    log: PathBuf,
}

impl Proc for RealProc {
    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
    fn exit_code(&mut self) -> Option<i32> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(status.code().unwrap_or(-1)),
            _ => None,
        }
    }
    fn stop(&mut self) {
        let _ = self.child.start_kill();
    }
    fn tail(&self) -> String {
        let text = std::fs::read_to_string(&self.log).unwrap_or_default();
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        lines[lines.len().saturating_sub(6)..].join("\n")
    }
}

impl RealPmd3 {
    /// One line per command plus the end of its output, in `<logs>/commands.log`: the first place to look when
    /// "it does not work".
    fn log_command(&self, args: &[String], out: &Output) {
        use std::io::Write;
        if std::fs::create_dir_all(&self.logs).is_err() {
            return;
        }
        let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(self.logs.join("commands.log")) else { return };
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let text = out.text();
        let tail: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        let tail = tail[tail.len().saturating_sub(6)..].join("\n  ");
        let _ = writeln!(file, "[{at}] pymobiledevice3 {} -> exit {}\n  {tail}", args.join(" "), out.code);
    }
}

impl Pmd3 for RealPmd3 {
    fn run(&self, args: Vec<String>, limit: Duration) -> BoxFuture<'_, Result<Output, String>> {
        Box::pin(async move {
            let mut cmd = self.command(MODULE, &args)?;
            cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
            let out = tokio::time::timeout(limit, cmd.output())
                .await
                .map_err(|_| format!("pymobiledevice3 {} did not finish within {} s", args.first().map(String::as_str).unwrap_or(""), limit.as_secs()))?
                .map_err(|e| format!("cannot run pymobiledevice3: {e}"))?;
            let output = Output {
                code: out.status.code().unwrap_or(-1),
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            };
            self.log_command(&args, &output);
            Ok(output)
        })
    }

    fn spawn(&self, name: &str, args: Vec<String>) -> Result<Box<dyn Proc>, String> {
        std::fs::create_dir_all(&self.logs).map_err(|e| format!("cannot create {}: {e}", self.logs.display()))?;
        let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        let log = self.logs.join(format!("{safe}.log"));
        let file = std::fs::File::create(&log).map_err(|e| format!("cannot write {}: {e}", log.display()))?;
        let err = file.try_clone().map_err(|e| e.to_string())?;
        #[cfg(windows)]
        let mut cmd = self.command(MODULE, &args)?;
        #[cfg(not(windows))]
        let mut cmd = self.command(["-c", super::tie::TETHERED], &args)?;
        #[cfg(not(windows))]
        cmd.stdin(std::process::Stdio::piped());
        cmd.stdout(file).stderr(err);
        let child = cmd.spawn().map_err(|e| format!("cannot start pymobiledevice3: {e}"))?;
        super::tie::to_agent(&child);
        Ok(Box::new(RealProc { child, log }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"[{"Identifier":"00008120-001A2B3C4D5E6F01","DeviceName":"Alex's iPhone","ProductType":"iPhone15,4","ProductVersion":"17.5.1","ConnectionType":"USB"},
        {"Identifier":"WIFI-1","DeviceName":"Wireless","ProductVersion":"16.0","ConnectionType":"Network"}]"#;

    #[test]
    fn lists_usb_phones_only_and_skips_log_lines() {
        let phones = parse_usbmux_list(&format!("2026 INFO starting\n{LIST}"));
        assert_eq!(phones.len(), 1);
        assert_eq!(phones[0].udid, "00008120-001A2B3C4D5E6F01");
        assert_eq!(phones[0].name, "Alex's iPhone");
        assert_eq!(phones[0].ios(), (17, 5));
        assert!(phones[0].trusted);
        assert!(parse_usbmux_list("not json").is_empty());
        assert!(parse_usbmux_list("[]").is_empty());
    }

    #[test]
    fn simple_list_gives_udids() {
        assert_eq!(parse_simple_list(r#"["A","B"]"#), vec!["A", "B"]);
    }

    #[test]
    fn developer_mode_text() {
        assert!(parse_dev_mode("true\n"));
        assert!(!parse_dev_mode("False"));
    }

    #[test]
    fn finds_the_wda_runner_by_bundle_or_by_name() {
        let by_bundle = r#"{"com.facebook.WebDriverAgentRunner.xctrunner":{"CFBundleName":"WebDriverAgentRunner-Runner"},"com.apple.Maps":{}}"#;
        assert_eq!(find_wda_bundle(by_bundle).as_deref(), Some("com.facebook.WebDriverAgentRunner.xctrunner"));
        let renamed = r#"{"com.me.abc123":{"CFBundleDisplayName":"WebDriverAgentRunner-Runner"},"com.me.other":{"CFBundleName":"Notes"}}"#;
        assert_eq!(find_wda_bundle(renamed).as_deref(), Some("com.me.abc123"));
        let list = r#"[{"CFBundleIdentifier":"x.y","CFBundleExecutable":"WebDriverAgentRunner-Runner"}]"#;
        assert_eq!(find_wda_bundle(list).as_deref(), Some("x.y"));
        assert_eq!(find_wda_bundle(r#"{"com.apple.Maps":{}}"#), None);
        // The xctrunner one wins over another match.
        let two = r#"{"a.WebDriverAgentLib":{"CFBundleName":"WebDriverAgentLib"},"b.WebDriverAgentRunner.xctrunner":{}}"#;
        assert_eq!(find_wda_bundle(two).as_deref(), Some("b.WebDriverAgentRunner.xctrunner"));
    }

    #[test]
    fn explains_common_failures() {
        assert_eq!(explain("lockdownd: PairingDialogResponsePending"), Some(Problem::NotTrusted));
        assert_eq!(explain("DeviceHasPasswordProtected: PasswordProtected pairing"), Some(Problem::NotTrusted));
        assert_eq!(explain("Developer mode is not enabled on this device"), Some(Problem::DevModeOff));
        assert_eq!(explain("Error: could not start tunneld, run as admin"), Some(Problem::NeedsTunnel));
        assert_eq!(explain("The application's profile has not been explicitly trusted by the user"), Some(Problem::UntrustedDeveloper));
        assert_eq!(explain("Failed to mount DeveloperDiskImage"), Some(Problem::NoImage));
        // The log line from a Windows machine whose pywin32 could not be imported.
        let log = "Could not list the iPhones on USB:     import win32security  # pyright: ignore\n    ^^^^\nModuleNotFoundError: No module named 'win32security'";
        assert_eq!(explain(log), Some(Problem::BrokenInstall));
        assert!(Problem::BrokenInstall.message().contains("Download it again"));
        // The real text pymobiledevice3 prints when Apple's USB service is not running.
        assert_eq!(explain("ERROR Failed to connect to usbmuxd socket. Make sure it's running."), Some(Problem::NoUsbDriver));
        assert_eq!(explain("something else entirely"), None);
        assert!(matches!(problem_from("boom\nlast line", "Launch failed"), Problem::Other(t) if t.contains("Launch failed") && t.contains("last line")));
    }

    #[test]
    fn progress_lines_are_cleaned_for_the_status_text() {
        assert_eq!(clean_line("2026-11-29 06:57:27 vm __main__[1060] INFO Downloading image 45%"), "Downloading image 45%");
        assert_eq!(clean_line("a\n\n  b  \n"), "b");
        assert_eq!(clean_line(" 10%|##   |\r 20%|####  |\r 30%|######|"), "30%|######|");
        assert_eq!(clean_line(""), "");
        assert_eq!(clean_line(&"x".repeat(300)).len(), 90);
        assert!(Problem::MountSlow.message().contains("Restart") && !Problem::MountSlow.needs_person());
    }

    #[test]
    fn arguments_match_the_cli() {
        assert_eq!(xcuitest_args("b", "U", (17, 5)), ["developer", "dvt", "xcuitest", "b", "--udid", "U", "--userspace"]);
        assert!(!xcuitest_args("b", "U", (17, 3)).contains(&"--userspace".to_string()));
        assert!(!xcuitest_args("b", "U", (16, 7)).contains(&"--userspace".to_string()));
        assert_eq!(forward_args(5000, 8100, "U"), ["usbmux", "forward", "5000", "8100", "--udid", "U"]);
    }
}
