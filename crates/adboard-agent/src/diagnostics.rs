//! Developer → Diagnostics: read-only facts about one phone, its ADB transport, its stream and Shizuku.
//! Served as the `diag` device operation, so a controller forwards it to the agent that has the phone.

use crate::adb::{output_with_limit, LIMIT_INPUT, LIMIT_OTHER};
use crate::app_controls::{parse_package_dump, SHIZUKU_PACKAGE};
use crate::device_ops::adb_text;
use serde_json::{json, Value};
use std::path::Path;

/// Developer settings shown read-only (`settings get global <name>`).
pub const FLAGS: [&str; 4] = ["development_settings_enabled", "adb_enabled", "adb_wifi_enabled", "stay_on_while_plugged_in"];
const MAX_GETPROP: usize = 256 * 1024;
const LOGCAT_LINES: u32 = 400;
const MAX_LOGCAT: usize = 128 * 1024;

async fn adb(adb: &Path, args: &[&str]) -> Result<String, String> {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    adb_text(adb, &args).await
}

/// USB, or network: `TLS` for the wireless-debugging service name, else plain TCP.
pub fn transport_of(serial: &str, devices_line: &str) -> &'static str {
    if serial.contains("_adb-tls-connect") {
        "TCP (TLS, wireless debugging)"
    } else if devices_line.split_whitespace().any(|w| w.starts_with("usb:")) {
        "USB"
    } else if serial.starts_with("emulator-") {
        "Emulator"
    } else if serial.rsplit_once(':').is_some_and(|(_, port)| port.parse::<u16>().is_ok()) {
        "TCP (network; adb does not say whether it is TLS)"
    } else {
        "USB"
    }
}

/// `uid=` of the Shizuku server: 2000 is the shell, 0 is root.
pub fn privilege_of(uid: Option<u32>) -> &'static str {
    match uid {
        Some(0) => "root",
        Some(2000) => "shell",
        Some(_) => "other",
        None => "unknown",
    }
}

async fn adb_facts(path: &Path, serial: &str) -> Value {
    let version = adb(path, &["version"]).await.ok().map(|v| v.lines().take(2).collect::<Vec<_>>().join(" · "));
    let listed = adb(path, &["devices", "-l"]).await.unwrap_or_default();
    let line = listed.lines().find(|l| l.split_whitespace().next() == Some(serial)).unwrap_or("");
    let state = adb(path, &["-s", serial, "get-state"]).await.unwrap_or_else(|e| e);
    json!({
        "version": version,
        "serial": serial,
        "state": line.split_whitespace().nth(1).map(str::to_string).unwrap_or(state),
        "transport": transport_of(serial, line),
        "details": line.split_whitespace().skip(2).collect::<Vec<_>>().join(" "),
    })
}

async fn shell(path: &Path, serial: &str, command: &str) -> String {
    adb(path, &["-s", serial, "shell", command]).await.unwrap_or_default().trim().to_string()
}

async fn shizuku_facts(path: &Path, serial: &str) -> Value {
    let pid = shell(path, serial, "pidof shizuku_server 2>/dev/null; true").await;
    let pid = pid.split_whitespace().next().and_then(|p| p.parse::<u32>().ok());
    let uid = match pid {
        Some(pid) => shell(path, serial, &format!("stat -c %u /proc/{pid} 2>/dev/null; true")).await.parse::<u32>().ok(),
        None => None,
    };
    let dump = shell(path, serial, &format!("dumpsys package {SHIZUKU_PACKAGE}")).await;
    let package = parse_package_dump(&dump, SHIZUKU_PACKAGE).filter(|p| p.installed);
    // The forks share the package name, so the one sure sign is that the installed file is the release we downloaded.
    let mut fork = "unknown";
    if package.is_some() {
        if let Some(cached) = crate::shizuku_release::read_cache(&crate::shizuku_release::apk_dir()) {
            let sum = shell(path, serial, &format!("p=$(pm path {SHIZUKU_PACKAGE} | head -n 1); sha256sum \"${{p#package:}}\" 2>/dev/null; true")).await;
            if sum.split_whitespace().next() == Some(cached.sha256.as_str()) {
                fork = "Shizuku-Next (same file as the cached release)";
            }
        }
    }
    json!({
        "package": SHIZUKU_PACKAGE,
        "installed": package.is_some(),
        "version": package.as_ref().and_then(|p| p.version_name.clone()),
        "fork": fork,
        "running": pid.is_some(),
        "pid": pid,
        "uid": uid,
        "privilege": privilege_of(uid),
        // The server is reachable over binder only while its process lives; nothing outside an app can call it.
        "binder": if pid.is_some() { "server process is up (binder calls not tested)" } else { "not ready" },
    })
}

async fn display_facts(path: &Path, serial: &str) -> Value {
    let size = shell(path, serial, "wm size").await.replace('\n', " · ");
    let density = shell(path, serial, "wm density").await.replace('\n', " · ");
    let orientation = shell(path, serial, "dumpsys input | grep -m1 -E 'SurfaceOrientation|orientation='; true").await;
    json!({ "size": size, "density": density, "orientation": orientation })
}

async fn flags(path: &Path, serial: &str) -> Value {
    let mut out = serde_json::Map::new();
    for name in FLAGS {
        out.insert(name.into(), json!(shell(path, serial, &format!("settings get global {name}")).await));
    }
    Value::Object(out)
}

/// ADB, display, Shizuku and developer flags of one phone.
pub async fn runtime(path: &Path, serial: &str) -> Value {
    let (adb, display, shizuku, flags) =
        tokio::join!(adb_facts(path, serial), display_facts(path, serial), shizuku_facts(path, serial), flags(path, serial));
    json!({ "adb": adb, "display": display, "shizuku": shizuku, "flags": flags })
}

/// Cut at a character boundary, keeping the start (`getprop`) or the end (a log).
pub fn cap(text: String, max: usize, keep_end: bool) -> String {
    if text.len() <= max {
        return text;
    }
    if keep_end {
        let mut from = text.len() - max;
        while !text.is_char_boundary(from) {
            from += 1;
        }
        format!("[cut]\n{}", &text[from..])
    } else {
        let mut to = max;
        while !text.is_char_boundary(to) {
            to -= 1;
        }
        format!("{}\n[cut]", &text[..to])
    }
}

pub async fn getprop(path: &Path, serial: &str) -> Result<String, String> {
    let out = adb(path, &["-s", serial, "shell", "getprop"]).await?;
    Ok(cap(out, MAX_GETPROP, false))
}

/// The newest log lines at `level` or above. The text filter is applied here, never on the phone, so nothing the
/// caller types reaches a shell.
pub async fn logcat(path: &Path, serial: &str, filter: &str) -> Result<String, String> {
    let (level, needle) = filter.split_once('|').unwrap_or((filter, ""));
    let level = match level {
        "V" | "D" | "I" | "W" | "E" | "F" => level,
        _ => "I",
    };
    let spec = format!("*:{level}");
    let lines = LOGCAT_LINES.to_string();
    let args = ["-s", serial, "logcat", "-d", "-v", "threadtime", "-t", &lines, &spec];
    let output = output_with_limit(path, &args, LIMIT_OTHER.min(LIMIT_INPUT * 2)).await?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let needle = needle.trim().to_lowercase();
    let text = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| needle.is_empty() || line.to_lowercase().contains(&needle))
        .collect::<Vec<_>>()
        .join("\n");
    Ok(cap(text, MAX_LOGCAT, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_privilege_and_caps() {
        assert_eq!(transport_of("R5CX", "R5CX device usb:1-2 product:x"), "USB");
        assert!(transport_of("adb-R5._adb-tls-connect._tcp", "").contains("TLS"));
        assert!(transport_of("192.168.1.5:5555", "192.168.1.5:5555 device product:x").starts_with("TCP"));
        assert_eq!(privilege_of(Some(2000)), "shell");
        assert_eq!(privilege_of(Some(0)), "root");
        assert_eq!(privilege_of(None), "unknown");
        assert_eq!(cap("héllo".into(), 2, false), "h\n[cut]");
        assert_eq!(cap("abcdef".into(), 2, true), "[cut]\nef");
    }
}
