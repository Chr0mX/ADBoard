//! Device Management → Information: read-only facts from an unrooted phone, and the last snapshot of each phone.
//!
//! Every adb call is an argument list against one serial with a time limit. Parsers are pure and take whatever
//! they can: a missing or odd line leaves that one field empty.

use crate::adb::output_with_limit;
use crate::device_manager::AppState;
use crate::virtual_display::parse_display_key;
use adboard_protocol::{DeviceCommandRequest, DeviceInfo, DeviceInfoSnapshot, DeviceNetwork, HardwareInfo, ModelCheck, DeviceStatus, InterfaceAddress, ServerEvent};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(10);
const MAX_SAVED: usize = 100;
/// Two asks closer than this get the same answer, unless the person pressed Refresh.
const MIN_INTERVAL: Duration = Duration::from_secs(5);
/// A phone that just connected is left alone this long before its first read, so the stream starts first.
const CONNECT_SETTLE: Duration = Duration::from_secs(8);

/* ------------------------------ parsers ------------------------------ */

fn text(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty() && !value.eq_ignore_ascii_case("unknown")).then(|| value.to_string())
}

/// `[name]: [value]` lines of `getprop`.
pub fn parse_getprop(out: &str) -> HashMap<String, String> {
    out.lines()
        .filter_map(|line| {
            let (name, value) = line.trim().strip_prefix('[')?.split_once("]: [")?;
            Some((name.to_string(), value.strip_suffix(']')?.to_string()))
        })
        .collect()
}

fn apply_static(info: &mut DeviceInfo, props: &HashMap<String, String>) {
    let get = |name: &str| props.get(name).and_then(|v| text(v));
    info.manufacturer = get("ro.product.manufacturer");
    let verdict = crate::hardware_model::verdict(props);
    info.spoofed = verdict.spoofed();
    info.rom_model = verdict.real.as_ref().and_then(|_| get("ro.product.model"));
    info.model = verdict.real.or_else(|| get("ro.product.model"));
    info.vendor_model = verdict.vendor;
    info.android_release = get("ro.build.version.release");
    info.api_level = get("ro.build.version.sdk").and_then(|v| v.parse().ok());
    info.security_patch = get("ro.build.version.security_patch");
    info.cpu_abi = get("ro.product.cpu.abi");
    info.locale = get("persist.sys.locale").or_else(|| get("ro.product.locale"));
    info.timezone = get("persist.sys.timezone");
}

/// The override density when one is set, else the panel's.
pub fn parse_density(out: &str) -> Option<u32> {
    let find = |label: &str| out.lines().find_map(|l| l.trim().strip_prefix(label)?.trim().parse().ok());
    find("Override density:").or_else(|| find("Physical density:"))
}

#[derive(Debug, Default, PartialEq)]
pub struct Battery {
    pub level: Option<u8>,
    pub status: Option<String>,
    pub source: Option<String>,
    pub health: Option<String>,
    pub voltage_mv: Option<u32>,
    pub temperature_c: Option<f32>,
}

pub fn parse_battery(out: &str) -> Battery {
    let mut fields = HashMap::new();
    for line in out.lines() {
        if let Some((key, value)) = line.trim().split_once(':') {
            fields.entry(key.trim().to_ascii_lowercase()).or_insert_with(|| value.trim().to_string());
        }
    }
    let number = |key: &str| fields.get(key).and_then(|v| v.parse::<i64>().ok());
    let on = |key: &str| fields.get(key).is_some_and(|v| v == "true");
    let source = [("ac powered", "AC"), ("usb powered", "USB"), ("wireless powered", "Wireless"), ("dock powered", "Dock")]
        .into_iter()
        .find(|(key, _)| on(key))
        .map(|(_, name)| name.to_string());
    let status = number("status").and_then(|n| match n {
        2 => Some("Charging"),
        3 => Some("Discharging"),
        4 => Some("Not charging"),
        5 => Some("Full"),
        _ => None,
    });
    let health = number("health").and_then(|n| match n {
        2 => Some("Good"),
        3 => Some("Overheat"),
        4 => Some("Dead"),
        5 => Some("Over voltage"),
        6 => Some("Failure"),
        7 => Some("Cold"),
        _ => None,
    });
    Battery {
        level: number("level").filter(|n| (0..=100).contains(n)).map(|n| n as u8),
        status: status.map(str::to_string),
        source,
        health: health.map(str::to_string),
        voltage_mv: number("voltage").filter(|n| *n > 0).map(|n| n as u32),
        temperature_c: number("temperature").map(|n| n as f32 / 10.0),
    }
}

/// `(total, used)` bytes from `/proc/meminfo`.
pub fn parse_meminfo(out: &str) -> Option<(u64, u64)> {
    let kb = |key: &str| out.lines().find_map(|l| l.strip_prefix(key)?.split_whitespace().next()?.parse::<u64>().ok());
    let total = kb("MemTotal:")?;
    let available = kb("MemAvailable:")?;
    Some((total * 1024, total.saturating_sub(available) * 1024))
}

/// `(total, used)` bytes from `df -k /data`. A long device name may wrap onto its own line.
pub fn parse_df(out: &str) -> Option<(u64, u64)> {
    let words: Vec<&str> = out.lines().skip(1).flat_map(str::split_whitespace).collect();
    words.windows(3).find_map(|w| {
        let n: Vec<u64> = w.iter().filter_map(|x| x.parse().ok()).collect();
        (n.len() == 3).then(|| (n[0] * 1024, n[1] * 1024))
    })
}

pub fn parse_proc_uptime(out: &str) -> Option<u64> {
    out.split_whitespace().next()?.parse::<f64>().ok().filter(|n| *n >= 0.0).map(|n| n as u64)
}

/// `… up 2 days, 3:04, …` or `… up 5 min, …`.
pub fn parse_uptime_command(out: &str) -> Option<u64> {
    let rest = out.split_once(" up ")?.1;
    let mut total = 0;
    let mut found = false;
    for part in rest.split(',').map(str::trim) {
        let mut words = part.split_whitespace();
        let first = words.next()?;
        if let Some((h, m)) = first.split_once(':') {
            total += h.parse::<u64>().ok()? * 3600 + m.parse::<u64>().ok()? * 60;
            found = true;
        } else if let (Ok(n), Some(unit)) = (first.parse::<u64>(), words.next()) {
            match unit {
                u if u.starts_with("day") => total += n * 86_400,
                u if u.starts_with("hour") || u.starts_with("hr") => total += n * 3600,
                u if u.starts_with("min") => total += n * 60,
                _ => break,
            }
            found = true;
        } else {
            break;
        }
    }
    found.then_some(total)
}

/// Orientation from the current size, angle from the rotation, out of `dumpsys window displays`.
pub fn parse_rotation(out: &str) -> (Option<String>, Option<u16>) {
    let orientation = out.split_whitespace().find_map(|word| {
        let (w, h) = word.strip_prefix("cur=")?.split_once('x')?;
        let (w, h): (u32, u32) = (w.parse().ok()?, h.parse().ok()?);
        Some(if w > h { "landscape" } else { "portrait" }.to_string())
    });
    let degrees = ["mCurrentRotation=", "mRotation=", "SurfaceOrientation: "].iter().find_map(|key| {
        let value: String = out.split_once(key)?.1.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        let value = value.trim_start_matches("ROTATION_");
        match value {
            "0" => Some(0),
            "1" | "90" => Some(90),
            "2" | "180" => Some(180),
            "3" | "270" => Some(270),
            _ => None,
        }
    });
    (orientation, degrees)
}

/// The exact `mWakefulness=` line; `mWakefulnessChanging` is something else.
pub fn parse_wakefulness(power: &str) -> Option<String> {
    power.lines().find_map(|l| l.trim().strip_prefix("mWakefulness=")).and_then(text)
}

fn keyguard_section(policy: &str) -> Option<&str> {
    Some(policy.split_once("KeyguardServiceDelegate")?.1)
}

pub fn parse_locked(policy: &str) -> Option<bool> {
    keyguard_section(policy)?.lines().find_map(|l| match l.trim().strip_prefix("showing=")? {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    })
}

/// Used only when `dumpsys power` gave nothing. Some OEMs (Huawei) print the number, not the name.
pub fn parse_screen_state(policy: &str) -> Option<String> {
    let value = keyguard_section(policy)?.lines().find_map(|l| l.trim().strip_prefix("screenState="))?;
    match value.trim() {
        "2" | "SCREEN_STATE_ON" => Some("Awake".into()),
        "0" | "SCREEN_STATE_OFF" => Some("Asleep".into()),
        _ => None,
    }
}

/// The rate being rendered, out of `dumpsys display`.
pub fn parse_refresh_rate(out: &str) -> Option<f32> {
    let value = out.split_once("renderFrameRate ")?.1;
    let number: String = value.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    number.parse().ok().filter(|n: &f32| (1.0..=1000.0).contains(n))
}

/// `ip -o -4|-6 addr show`, without loopback, tunnels' link-local noise and Android's dummy interfaces.
pub fn parse_addresses(out: &str) -> Vec<InterfaceAddress> {
    out.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace().skip(1);
            let interface = words.next()?.split('@').next()?.trim_end_matches(':').to_string();
            let family = words.next()?;
            if !family.starts_with("inet") {
                return None;
            }
            let address = words.next()?.split('/').next()?.to_string();
            let skip = interface == "lo" || interface.starts_with("dummy") || address.starts_with("127.") || address.starts_with("fe80:") || address == "::1";
            (!skip).then_some(InterfaceAddress { interface, address })
        })
        .collect()
}

pub fn parse_default_route(out: &str) -> Option<(String, String)> {
    out.lines().find_map(|line| {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.first() != Some(&"default") {
            return None;
        }
        let after = |key: &str| words.iter().position(|w| *w == key).and_then(|i| words.get(i + 1)).map(|s| s.to_string());
        Some((after("via")?, after("dev")?))
    })
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Link {
    pub id: String,
    pub transports: Vec<String>,
    pub interface: String,
    pub dns: Vec<String>,
    pub gateway: Option<String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Connectivity {
    pub default: Option<Link>,
    pub vpn: Option<Link>,
}

fn after<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    Some(text.split_once(key)?.1)
}

fn word(text: &str) -> String {
    text.chars().take_while(|c| !c.is_whitespace() && !matches!(c, ']' | '}' | ',')).collect()
}

fn parse_link(chunk: &str) -> Option<Link> {
    let interface = word(after(chunk, "InterfaceName: ")?);
    let id = after(chunk, "network{").map(|t| t.chars().take_while(char::is_ascii_digit).collect()).unwrap_or_default();
    let transports = after(chunk, "Transports: ").map(|t| word(t).split('|').map(str::to_string).collect()).unwrap_or_default();
    let dns = after(chunk, "DnsAddresses: [")
        .and_then(|t| t.split_once(']'))
        .map(|(list, _)| list.split(',').filter_map(|d| text(d.trim().trim_start_matches('/'))).collect())
        .unwrap_or_default();
    let gateway = after(chunk, "0.0.0.0/0 -> ").map(word).filter(|g| g != "0.0.0.0" && !g.is_empty());
    Some(Link { id, transports, interface, dns, gateway })
}

/// `dumpsys connectivity`: the network in use underneath any VPN, and the VPN if one is up.
pub fn parse_connectivity(out: &str) -> Connectivity {
    let default_id: Option<String> = ["Active default network: ", "Default network: "]
        .iter()
        .find_map(|key| after(out, key))
        .map(|t| t.chars().take_while(char::is_ascii_digit).collect())
        .filter(|id: &String| !id.is_empty());
    let mut links: Vec<Link> = Vec::new();
    for chunk in out.split("NetworkAgentInfo").skip(1) {
        if chunk.contains("DISCONNECTED") {
            continue;
        }
        if let Some(link) = parse_link(chunk) {
            if !links.iter().any(|l| l.interface == link.interface) {
                links.push(link);
            }
        }
    }
    let is_vpn = |l: &Link| l.transports.iter().any(|t| t == "VPN");
    let physical = |l: &&Link| !is_vpn(l) && l.transports.iter().any(|t| matches!(t.as_str(), "WIFI" | "ETHERNET" | "CELLULAR"));
    let default = links
        .iter()
        .filter(physical)
        .find(|l| Some(&l.id) == default_id.as_ref())
        // A VPN is the default: the first real network under it (Wi-Fi and Ethernet before cellular).
        .or_else(|| links.iter().filter(physical).find(|l| !l.transports.iter().any(|t| t == "CELLULAR")))
        .or_else(|| links.iter().find(physical))
        .cloned();
    Connectivity { default, vpn: links.iter().find(|l| is_vpn(l)).cloned() }
}

#[derive(Debug, Default, PartialEq)]
pub struct Wifi {
    pub ssid: Option<String>,
    pub rssi_dbm: Option<i32>,
    pub frequency_mhz: Option<u32>,
    pub tx_mbps: Option<u32>,
    pub rx_mbps: Option<u32>,
    pub mac: Option<String>,
}

/// The `WifiInfo:` line of `cmd wifi status`, or `mWifiInfo` of `dumpsys wifi`. `None` when not connected.
pub fn parse_wifi(out: &str) -> Option<Wifi> {
    let line = out.lines().map(str::trim).find(|l| (l.starts_with("WifiInfo:") || l.starts_with("mWifiInfo")) && l.contains("SSID: "))?;
    if line.contains("Supplicant state: ") && !line.contains("Supplicant state: COMPLETED") {
        return None;
    }
    // A network name may itself hold commas, so it is cut out by its quotes.
    let ssid = after(line, "SSID: ").and_then(|t| match t.strip_prefix('"') {
        Some(quoted) => quoted.split_once("\", ").map(|(s, _)| s.to_string()).or_else(|| quoted.strip_suffix('"').map(str::to_string)),
        None => t.split(',').next().map(str::to_string),
    });
    let ssid = ssid.filter(|s| !s.is_empty() && s != "<unknown ssid>");
    let field = |key: &str| line.split(", ").find_map(|part| part.trim().strip_prefix(key)).map(str::trim);
    let speed = |key: &str| field(key).and_then(|v| v.trim_end_matches("Mbps").trim().parse::<i64>().ok()).filter(|n| *n > 0).map(|n| n as u32);
    Some(Wifi {
        ssid,
        rssi_dbm: field("RSSI: ").and_then(|v| v.parse().ok()).filter(|n| (-126..0).contains(n)),
        frequency_mhz: field("Frequency: ").and_then(|v| v.trim_end_matches("MHz").parse().ok()).filter(|n| *n > 0),
        tx_mbps: speed("Tx Link speed: ").or_else(|| speed("Link speed: ")),
        rx_mbps: speed("Rx Link speed: "),
        // Android answers 02:00:00:00:00:00 when it will not say.
        mac: field("MAC: ").filter(|m| m.len() == 17 && *m != "02:00:00:00:00:00").map(str::to_ascii_lowercase),
    })
}

/// A locally administered address is one the phone made up (MAC randomization).
pub fn is_randomized(mac: &str) -> Option<bool> {
    let first = u8::from_str_radix(mac.get(..2)?, 16).ok()?;
    Some(first & 0x02 != 0)
}

/// `gsm.operator.alpha` holds one name per SIM, often empty.
pub fn parse_carrier(value: &str) -> Option<String> {
    let names: Vec<&str> = value.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    (!names.is_empty()).then(|| names.join(", "))
}

fn family_of(interface: &str) -> Option<&'static str> {
    let is = |p: &str| interface.starts_with(p);
    if is("wlan") {
        Some("wifi")
    } else if is("eth") {
        Some("ethernet")
    } else if is("rmnet") || is("ccmni") || is("pdp") {
        Some("cellular")
    } else {
        None
    }
}

pub struct NetworkOutputs<'a> {
    pub ipv4: Option<&'a str>,
    pub ipv6: Option<&'a str>,
    pub route: Option<&'a str>,
    pub connectivity: Option<&'a str>,
    pub wifi: Option<&'a str>,
    pub carrier: Option<&'a str>,
}

/// `None` when nothing at all could be read (so a failed poll does not claim the phone is offline).
pub fn build_network(out: &NetworkOutputs<'_>) -> Option<DeviceNetwork> {
    if out.ipv4.is_none() && out.connectivity.is_none() {
        return None;
    }
    let connectivity = out.connectivity.map(parse_connectivity).unwrap_or_default();
    let tunnel = |name: &str| name.starts_with("tun") || name.starts_with("ppp") || name.starts_with("wg");
    let mut ipv4 = out.ipv4.map(parse_addresses).unwrap_or_default();
    let primary = connectivity.default.as_ref().map(|l| l.interface.clone());
    let rank = |a: &InterfaceAddress| {
        if Some(&a.interface) == primary.as_ref() {
            0
        } else {
            match family_of(&a.interface) {
                Some("wifi") => 1,
                Some("ethernet") => 2,
                Some("cellular") => 3,
                _ => 4,
            }
        }
    };
    ipv4.sort_by_key(rank);
    ipv4.retain(|a| !tunnel(&a.interface));
    let mut ipv6 = out.ipv6.map(parse_addresses).unwrap_or_default();
    ipv6.retain(|a| !tunnel(&a.interface));
    ipv6.sort_by_key(rank);

    let interface = primary.clone().or_else(|| ipv4.first().filter(|a| family_of(&a.interface).is_some()).map(|a| a.interface.clone()));
    let kind = connectivity
        .default
        .as_ref()
        .and_then(|l| l.transports.iter().find_map(|t| match t.as_str() {
            "WIFI" => Some("wifi"),
            "ETHERNET" => Some("ethernet"),
            "CELLULAR" => Some("cellular"),
            _ => None,
        }))
        .or_else(|| interface.as_deref().and_then(family_of))
        .unwrap_or("offline");
    let route = out.route.and_then(parse_default_route);
    let gateway = connectivity.default.as_ref().and_then(|l| l.gateway.clone()).or_else(|| route.filter(|(_, dev)| !tunnel(dev)).map(|(via, _)| via));
    // The VPN's DNS is the active one; a VPN that names none leaves the network's own in use.
    let dns = connectivity
        .vpn
        .as_ref()
        .filter(|l| !l.dns.is_empty())
        .or(connectivity.default.as_ref())
        .map(|l| l.dns.clone())
        .unwrap_or_default();
    let vpn_interface = connectivity
        .vpn
        .as_ref()
        .map(|l| l.interface.clone())
        .or_else(|| out.ipv4.map(parse_addresses).unwrap_or_default().into_iter().find(|a| tunnel(&a.interface)).map(|a| a.interface));
    let wifi = out.wifi.and_then(parse_wifi).unwrap_or_default();
    let mac_randomized = wifi.mac.as_deref().and_then(is_randomized);
    Some(DeviceNetwork {
        ipv4,
        ipv6,
        kind: Some(kind.to_string()),
        interface,
        ssid: wifi.ssid,
        rssi_dbm: wifi.rssi_dbm,
        frequency_mhz: wifi.frequency_mhz,
        tx_mbps: wifi.tx_mbps,
        rx_mbps: wifi.rx_mbps,
        gateway,
        dns,
        mac: wifi.mac,
        mac_randomized,
        vpn_active: Some(vpn_interface.is_some()),
        vpn_interface,
        carrier: out.carrier.and_then(parse_carrier),
    })
}

/// `ip:port` of an `adb connect` serial.
pub fn endpoint_of(serial: &str) -> Option<String> {
    let (host, port) = serial.rsplit_once(':')?;
    (port.parse::<u16>().is_ok() && host.parse::<std::net::Ipv4Addr>().is_ok()).then(|| serial.to_string())
}

pub fn shizuku_word(status: &str) -> Option<String> {
    let word = if status.starts_with("running") {
        "running"
    } else if status == "not installed" {
        "notInstalled"
    } else if status == "not running" {
        "stopped"
    } else {
        return None;
    };
    Some(word.into())
}

/* ------------------------------ collector ------------------------------ */

async fn run(adb: &Path, serial: &str, rest: &[&str]) -> Option<String> {
    let mut args = vec!["-s", serial];
    args.extend_from_slice(rest);
    let output = output_with_limit(adb, &args, LIMIT).await.ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Holds the model the ROM names against the specification database, when it has that model.
fn check_model(info: &mut DeviceInfo) {
    info.model_check = None;
    let Some(claimed) = info.rom_model.clone().or_else(|| info.model.clone()) else { return };
    let phones = crate::phone_db::by_model(&claimed);
    let Some(first) = phones.first() else { return };
    let chip = info.hardware.as_ref().and_then(|h| h.chip.as_deref());
    let mismatches = crate::phone_db::mismatches(&phones, chip, info.ram_total_bytes);
    info.spoofed |= !mismatches.is_empty();
    info.model_check = Some(ModelCheck { name: first.names.first().cloned(), chip: first.chip.last().cloned().or_else(|| first.soc.clone()), model: claimed, mismatches });
}

/// Prints `name=value` for each hardware fact the kernel and drivers show.
const HARDWARE_SCRIPT: &str = "for f in soc=/sys/devices/soc0/soc_id machine=/sys/devices/soc0/machine \
rear=/sys/class/camera/rear/rear_camtype front=/sys/class/camera/front/front_camtype \
charge=/sys/class/power_supply/battery/charge_full; do echo \"${f%%=*}=$(cat ${f#*=} 2>/dev/null)\"; done; \
for f in /sys/devices/system/cpu/cpu[0-9]*/cpufreq/cpuinfo_max_freq; do echo \"khz=$(cat $f 2>/dev/null)\"; done";

/// `4 × 1.69 GHz + 4 × 2.50 GHz` from each core's highest clock in kHz.
fn cpu_clusters(khz: &[u64]) -> Option<String> {
    let mut clusters = std::collections::BTreeMap::new();
    for clock in khz {
        *clusters.entry(*clock).or_insert(0) += 1;
    }
    let shown: Vec<String> = clusters.iter().map(|(clock, cores)| format!("{cores} × {:.2} GHz", *clock as f64 / 1e6)).collect();
    (!shown.is_empty()).then(|| shown.join(" + "))
}

/// The answers of [`HARDWARE_SCRIPT`], `wm size`, `wm density` and the properties.
fn hardware(script: &str, size: &str, density: &str, props: &HashMap<String, String>) -> Option<HardwareInfo> {
    let value = |name: &str| script.lines().find_map(|l| l.trim().strip_prefix(name)?.strip_prefix('=')).and_then(text);
    let prop = |name: &str| props.get(name).and_then(|v| text(v));
    let clocks: Vec<u64> = script.lines().filter_map(|l| l.trim().strip_prefix("khz=")?.parse().ok()).collect();
    let panel = size.lines().find_map(|l| l.trim().strip_prefix("Physical size:")?.trim().split_once('x'));
    let found = HardwareInfo {
        product_code: prop("ril.product_code"),
        // Some makers put only a number in soc_id and the chip's name in machine.
        chip: value("soc").filter(|v| v.parse::<u64>().is_err()).or_else(|| value("machine")).or_else(|| prop("ro.hardware")),
        cpu: cpu_clusters(&clocks),
        panel_width: panel.and_then(|(w, _)| w.parse().ok()),
        panel_height: panel.and_then(|(_, h)| h.parse().ok()),
        panel_density: density.lines().find_map(|l| l.trim().strip_prefix("Physical density:")?.trim().parse().ok()),
        rear_camera: value("rear"),
        front_camera: value("front"),
        // Micro-amp-hours on most phones, milliamp-hours on some.
        battery_full_mah: value("charge").and_then(|v| v.parse::<u64>().ok()).map(|v| if v > 100_000 { v / 1000 } else { v }).filter(|v| (500..=100_000).contains(v)).map(|v| v as u32),
    };
    (found != HardwareInfo::default()).then_some(found)
}

fn static_cache() -> &'static Mutex<HashMap<String, DeviceInfo>> {
    static CACHE: OnceLock<Mutex<HashMap<String, DeviceInfo>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Read the static facts again next time (the phone reconnected, or its display size was changed).
pub fn forget(serial: &str) {
    lock(static_cache()).remove(serial);
}

async fn collect_static(adb: &Path, serial: &str) -> DeviceInfo {
    let mut info = DeviceInfo::default();
    let props = run(adb, serial, &["shell", "getprop"]).await;
    let parsed = props.as_deref().map(parse_getprop).unwrap_or_default();
    if props.is_some() {
        apply_static(&mut info, &parsed);
    }
    let density = run(adb, serial, &["shell", "wm", "density"]).await;
    info.density_dpi = density.as_deref().and_then(parse_density);
    let size = run(adb, serial, &["shell", "wm", "size"]).await;
    let script = run(adb, serial, &["shell", HARDWARE_SCRIPT]).await;
    info.hardware = hardware(script.as_deref().unwrap_or(""), size.as_deref().unwrap_or(""), density.as_deref().unwrap_or(""), &parsed);
    // Kept only when the phone answered, so a failed first read is tried again.
    if props.is_some() {
        lock(static_cache()).insert(serial.to_string(), info.clone());
    }
    info
}

/// One phone's facts. The static part is read once per connection unless `full`.
pub async fn collect(adb: &Path, serial: &str, full: bool) -> DeviceInfo {
    let cached = lock(static_cache()).get(serial).cloned();
    let mut info = match cached {
        Some(info) if !full => info,
        _ => collect_static(adb, serial).await,
    };
    // Three short chains, so the phone never runs a dozen commands at once beside a video stream.
    let power = async {
        (
            run(adb, serial, &["shell", "dumpsys", "-t", "5", "battery"]).await,
            run(adb, serial, &["shell", "dumpsys", "-t", "5", "power"]).await,
            run(adb, serial, &["shell", "dumpsys", "-t", "5", "window", "policy"]).await,
            run(adb, serial, &["shell", "dumpsys", "-t", "5", "window", "displays"]).await,
            run(adb, serial, &["shell", "dumpsys", "-t", "5", "display"]).await,
        )
    };
    let system = async {
        let meminfo = run(adb, serial, &["shell", "cat", "/proc/meminfo"]).await;
        let df = run(adb, serial, &["shell", "df", "-k", "/data"]).await;
        let mut uptime = run(adb, serial, &["shell", "cat", "/proc/uptime"]).await.as_deref().and_then(parse_proc_uptime);
        if uptime.is_none() {
            uptime = run(adb, serial, &["shell", "uptime"]).await.as_deref().and_then(parse_uptime_command);
        }
        let shizuku = match crate::app_controls::run(adb, serial, "shizuku", Some("status"), None).await {
            Some(Ok(status)) => shizuku_word(&status),
            _ => None,
        };
        (meminfo, df, uptime, shizuku)
    };
    let network = async {
        let ipv4 = run(adb, serial, &["shell", "ip", "-o", "-4", "addr", "show"]).await;
        let ipv6 = run(adb, serial, &["shell", "ip", "-o", "-6", "addr", "show", "scope", "global"]).await;
        let route = run(adb, serial, &["shell", "ip", "route"]).await;
        let connectivity = run(adb, serial, &["shell", "dumpsys", "-t", "5", "connectivity"]).await;
        let mut wifi = run(adb, serial, &["shell", "cmd", "wifi", "status"]).await;
        if wifi.as_deref().and_then(parse_wifi).is_none() {
            wifi = run(adb, serial, &["shell", "dumpsys", "-t", "5", "wifi"]).await;
        }
        let carrier = run(adb, serial, &["shell", "getprop", "gsm.operator.alpha"]).await;
        build_network(&NetworkOutputs {
            ipv4: ipv4.as_deref(),
            ipv6: ipv6.as_deref(),
            route: route.as_deref(),
            connectivity: connectivity.as_deref(),
            wifi: wifi.as_deref(),
            carrier: carrier.as_deref(),
        })
    };
    let ((battery, power_dump, policy, windows, display), (meminfo, df, uptime, shizuku), network) = tokio::join!(power, system, network);

    let battery = battery.as_deref().map(parse_battery).unwrap_or_default();
    info.battery_level = battery.level;
    info.charging_status = battery.status;
    info.power_source = battery.source;
    info.battery_health = battery.health;
    info.voltage_mv = battery.voltage_mv;
    info.temperature_c = battery.temperature_c;
    info.wakefulness = power_dump.as_deref().and_then(parse_wakefulness).or_else(|| policy.as_deref().and_then(parse_screen_state));
    info.locked = policy.as_deref().and_then(parse_locked);
    (info.orientation, info.rotation_deg) = windows.as_deref().map(parse_rotation).unwrap_or_default();
    info.refresh_rate_hz = display.as_deref().and_then(parse_refresh_rate);
    if let Some((total, used)) = meminfo.as_deref().and_then(parse_meminfo) {
        (info.ram_total_bytes, info.ram_used_bytes) = (Some(total), Some(used));
    }
    if let Some((total, used)) = df.as_deref().and_then(parse_df) {
        (info.storage_total_bytes, info.storage_used_bytes) = (Some(total), Some(used));
    }
    info.uptime_secs = uptime;
    info.shizuku = shizuku;
    info.network = network;
    check_model(&mut info);
    info.wireless_endpoint = endpoint_of(serial);
    info
}

/// The mock fleet has no adb: fixed sample values so the page can be used and tested.
pub fn mock_info(device: &adboard_protocol::Device) -> DeviceInfo {
    DeviceInfo {
        manufacturer: Some("samsung".into()),
        model: Some(device.model.clone()),
        android_release: Some(device.android_version.clone()),
        api_level: Some(34),
        security_patch: Some("2026-01-01".into()),
        cpu_abi: Some("arm64-v8a".into()),
        density_dpi: Some(420),
        locale: Some("en-US".into()),
        timezone: Some("Europe/Berlin".into()),
        orientation: Some("portrait".into()),
        rotation_deg: Some(0),
        wakefulness: Some("Awake".into()),
        locked: Some(false),
        battery_level: device.battery,
        charging_status: Some("Charging".into()),
        power_source: Some("USB".into()),
        battery_health: Some("Good".into()),
        voltage_mv: Some(4100),
        temperature_c: device.temperature_c,
        ram_total_bytes: Some(8 << 30),
        ram_used_bytes: Some(5 << 30),
        storage_total_bytes: Some(128 << 30),
        storage_used_bytes: Some(64 << 30),
        uptime_secs: Some(93_600),
        shizuku: Some("stopped".into()),
        network: Some(DeviceNetwork {
            ipv4: vec![InterfaceAddress { interface: "wlan0".into(), address: "192.168.100.123".into() }],
            ipv6: vec![InterfaceAddress { interface: "wlan0".into(), address: "2001:db8:85a3:1234:5678:8a2e:370:7334".into() }],
            kind: Some("wifi".into()),
            interface: Some("wlan0".into()),
            ssid: Some("Mock network with a rather long name 5G".into()),
            rssi_dbm: Some(-58),
            frequency_mhz: Some(5180),
            tx_mbps: Some(433),
            rx_mbps: Some(6),
            gateway: Some("192.168.100.1".into()),
            dns: vec!["192.168.100.1".into(), "1.1.1.1".into()],
            mac: Some("9a:11:22:33:44:55".into()),
            mac_randomized: Some(true),
            vpn_active: Some(true),
            vpn_interface: Some("tun0".into()),
            carrier: None,
        }),
        ..DeviceInfo::default()
    }
}

/* ------------------------------ saved snapshots ------------------------------ */

struct Saved {
    file: Option<PathBuf>,
    by_id: BTreeMap<String, DeviceInfoSnapshot>,
    read_at: HashMap<String, Instant>,
}

/// The last snapshot of each phone, `device/device-info.json`. Kept in memory in tests.
pub struct Store(Mutex<Saved>);

impl Store {
    pub fn new(file: Option<PathBuf>) -> Self {
        let mut by_id: BTreeMap<String, DeviceInfoSnapshot> = file
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        // Earlier versions saved closed virtual displays here, and listed them as unplugged phones.
        by_id.retain(|id, _| parse_display_key(id).is_none());
        Store(Mutex::new(Saved { file, by_id, read_at: HashMap::new() }))
    }

    pub fn get(&self, id: &str) -> Option<DeviceInfoSnapshot> {
        lock(&self.0).by_id.get(id).cloned()
    }

    pub fn list(&self) -> Vec<DeviceInfoSnapshot> {
        lock(&self.0).by_id.values().cloned().collect()
    }

    fn is_recent(&self, id: &str) -> bool {
        lock(&self.0).read_at.get(id).is_some_and(|at| at.elapsed() < MIN_INTERVAL)
    }

    pub fn put(&self, snapshot: DeviceInfoSnapshot) {
        let mut saved = lock(&self.0);
        saved.read_at.insert(snapshot.device_id.clone(), Instant::now());
        saved.by_id.insert(snapshot.device_id.clone(), snapshot);
        while saved.by_id.len() > MAX_SAVED {
            let oldest = saved.by_id.values().min_by_key(|s| s.last_seen_ms).map(|s| s.device_id.clone());
            let Some(oldest) = oldest else { break };
            saved.by_id.remove(&oldest);
        }
        saved.write();
    }

    /// The phone stopped answering now.
    fn left(&self, id: &str, at: u64) {
        let mut saved = lock(&self.0);
        saved.read_at.remove(id);
        if let Some(entry) = saved.by_id.get_mut(id) {
            entry.last_seen_ms = Some(at);
            entry.online = false;
            saved.write();
        }
    }
}

impl Saved {
    fn write(&self) {
        let Some(path) = &self.file else { return };
        if let Err(error) = crate::access_settings::save(path, &self.by_id) {
            tracing::warn!(%error, "cannot save the device information cache");
        }
    }
}

/// What the device list and the last saved snapshot say, before the phone is asked.
fn known(device: &adboard_protocol::Device, saved: Option<&DeviceInfoSnapshot>) -> DeviceInfoSnapshot {
    DeviceInfoSnapshot {
        device_id: device.id.clone(),
        name: device.name.clone(),
        model: device.model.clone(),
        serial: device.serial.clone(),
        host: device.host.clone(),
        online: device.status == DeviceStatus::Online,
        last_seen_ms: saved.and_then(|s| s.last_seen_ms),
        info: saved.map(|s| s.info.clone()).unwrap_or_default(),
        error: None,
    }
}

/// The newest snapshot of a phone in the fleet: read it (through its agent when remote), else what was saved.
pub async fn snapshot(state: &AppState, device: &adboard_protocol::Device, refresh: bool) -> DeviceInfoSnapshot {
    // A virtual display has no hardware or network of its own: this is its phone's page, under the display's name, and
    // nothing is saved for the display (it is gone when it closes).
    if let Some((phone, _)) = parse_display_key(&device.id) {
        let phone = state.list_devices().await.into_iter().find(|d| d.id == phone);
        let shown = match phone {
            Some(phone) => Box::pin(snapshot(state, &phone, refresh)).await,
            None => known(device, None),
        };
        return DeviceInfoSnapshot { device_id: device.id.clone(), name: device.name.clone(), ..shown };
    }
    let store = state.info_store();
    let saved = store.get(&device.id);
    let online = device.status == DeviceStatus::Online;
    let mut out = known(device, saved.as_ref());
    // An iPhone has no adb: the page shows what the device list already knows.
    if !online || device.platform == adboard_protocol::Platform::Ios || (!refresh && saved.is_some() && store.is_recent(&device.id)) {
        return out;
    }
    let request = DeviceCommandRequest {
        target_ids: vec![device.id.clone()],
        op: "deviceInfo".into(),
        arg: Some(if refresh { "full" } else { "dynamic" }.into()),
        arg2: None,
    };
    let answer = state.run_command(request).await.and_then(|response| {
        let result = response.results.into_iter().next().ok_or("no answer")?;
        if !result.ok {
            return Err(result.error.unwrap_or_else(|| "the phone did not answer".into()));
        }
        serde_json::from_str::<DeviceInfo>(&result.output.unwrap_or_default()).map_err(|e| format!("unreadable answer: {e}"))
    });
    match answer {
        Ok(info) => {
            out.info = info;
            out.last_seen_ms = Some(adboard_protocol::now_ms());
            store.put(out.clone());
        }
        // An agent from before this page does not know the operation.
        Err(error) if error.contains("unknown device operation") => out.error = Some("The agent this phone is on is older and cannot report details.".into()),
        Err(error) => out.error = Some(error),
    }
    out
}

/// Once per connection, read each phone so that its address and details are there after it is unplugged.
pub fn spawn_on_connect(state: AppState) {
    let mut events = state.subscribe();
    tokio::spawn(async move {
        let mut online: HashSet<String> = HashSet::new();
        loop {
            let devices = match events.recv().await {
                Ok(ServerEvent::Devices { devices }) => devices,
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            };
            let now: HashSet<String> = devices
                .iter()
                .filter(|d| d.status == DeviceStatus::Online && parse_display_key(&d.id).is_none())
                .map(|d| d.id.clone())
                .collect();
            for gone in online.difference(&now) {
                state.info_store().left(gone, adboard_protocol::now_ms());
                forget(gone);
            }
            for device in devices.into_iter().filter(|d| now.contains(&d.id) && !online.contains(&d.id)) {
                let state = state.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(CONNECT_SETTLE).await;
                    snapshot(&state, &device, false).await;
                });
            }
            online = now;
        }
    });
}

#[cfg(test)]
mod tests;
