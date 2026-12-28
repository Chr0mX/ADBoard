//! Mock fleets matching the Next.js UI seed data when ADB is unavailable.
//!
//! Profiles let a controller + agent demo share one pooled fleet across two
//! local processes without a second machine:
//! - `all` (default on standalone controller): full seed fleet
//! - `windows`: S24 + S23
//! - `lxc`: Pixel + A52

use adboard_protocol::{ConnectionType, Device, DeviceResolution, DeviceStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MockProfile {
    All,
    Windows,
    Lxc,
}

impl MockProfile {
    pub fn from_env() -> Self {
        match crate::env::var("MOCK_PROFILE")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "windows" | "win" | "controller" => MockProfile::Windows,
            "lxc" | "linux" | "agent" => MockProfile::Lxc,
            _ => MockProfile::All,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            MockProfile::All => "all",
            MockProfile::Windows => "windows",
            MockProfile::Lxc => "lxc",
        }
    }
}

fn tag(mut device: Device, host_id: &str, host_name: &str) -> Device {
    device.host = host_name.into();
    device.host_id = Some(host_id.into());
    device
}

fn s24(host_id: &str, host_name: &str) -> Device {
    tag(
        Device {
            id: "s24".into(),
            name: "S24".into(),
            model: "SM-S921B".into(),
            model_name: None,
            platform: adboard_protocol::Platform::Android,
            android_version: "14".into(),
            serial: "R5CW90ABC1".into(),
            connection: ConnectionType::Usb,
            status: DeviceStatus::Online,
            battery: Some(78),
            temperature_c: Some(34.2),
            cpu_percent: Some(23.0),
            memory_percent: Some(61.0),
            resolution: DeviceResolution {
                width: 1920,
                height: 1080,
            },
            fps: Some(60),
            bitrate_mbps: Some(12.4),
            latency_ms: Some(18),
            host: host_name.into(),
            host_id: Some(host_id.into()),
            wallpaper_hue: 210,
        },
        host_id,
        host_name,
    )
}

fn s23(host_id: &str, host_name: &str) -> Device {
    tag(
        Device {
            id: "s23".into(),
            name: "S23".into(),
            model: "SM-S911B".into(),
            model_name: None,
            platform: adboard_protocol::Platform::Android,
            android_version: "14".into(),
            serial: "R3CT50XYZ9".into(),
            connection: ConnectionType::Usb,
            status: DeviceStatus::Online,
            battery: Some(54),
            temperature_c: Some(36.8),
            cpu_percent: Some(41.0),
            memory_percent: Some(72.0),
            resolution: DeviceResolution {
                width: 2340,
                height: 1080,
            },
            fps: Some(60),
            bitrate_mbps: Some(10.1),
            latency_ms: Some(22),
            host: host_name.into(),
            host_id: Some(host_id.into()),
            wallpaper_hue: 165,
        },
        host_id,
        host_name,
    )
}

fn pixel(host_id: &str, host_name: &str) -> Device {
    tag(
        Device {
            id: "pixel".into(),
            name: "Pixel".into(),
            model: "Pixel 8".into(),
            model_name: None,
            platform: adboard_protocol::Platform::Android,
            android_version: "15".into(),
            serial: "35251FDH2001XY".into(),
            connection: ConnectionType::Network,
            status: DeviceStatus::Online,
            battery: Some(91),
            temperature_c: Some(31.5),
            cpu_percent: Some(12.0),
            memory_percent: Some(48.0),
            resolution: DeviceResolution {
                width: 2400,
                height: 1080,
            },
            fps: Some(60),
            bitrate_mbps: Some(8.7),
            latency_ms: Some(41),
            host: host_name.into(),
            host_id: Some(host_id.into()),
            wallpaper_hue: 28,
        },
        host_id,
        host_name,
    )
}

fn a52(host_id: &str, host_name: &str) -> Device {
    tag(
        Device {
            id: "a52".into(),
            name: "A52".into(),
            model: "SM-A525F".into(),
            model_name: None,
            platform: adboard_protocol::Platform::Android,
            android_version: "13".into(),
            serial: "R58M31DEAD".into(),
            connection: ConnectionType::Usb,
            status: DeviceStatus::Offline,
            battery: None,
            temperature_c: None,
            cpu_percent: None,
            memory_percent: None,
            resolution: DeviceResolution {
                width: 2400,
                height: 1080,
            },
            fps: None,
            bitrate_mbps: None,
            latency_ms: None,
            host: host_name.into(),
            host_id: Some(host_id.into()),
            wallpaper_hue: 300,
        },
        host_id,
        host_name,
    )
}

/// A mock iPhone (opt-in with `ADBOARD_MOCK_IOS=1`), so the UI and tests can show an iOS phone
/// without hardware. Points are in iOS points, the picture is the test pattern like the others.
fn iphone15(host_id: &str, host_name: &str) -> Device {
    crate::ios::register_serial("00008120-001A2B3C4D5E6F01");
    tag(
        Device {
            id: "iphone15".into(),
            name: "iPhone 15".into(),
            model: "iPhone15,4".into(),
            model_name: Some("iPhone 15".into()),
            platform: adboard_protocol::Platform::Ios,
            android_version: "17.5".into(),
            serial: "00008120-001A2B3C4D5E6F01".into(),
            connection: ConnectionType::Usb,
            status: DeviceStatus::Online,
            battery: Some(64),
            temperature_c: None,
            cpu_percent: None,
            memory_percent: None,
            resolution: DeviceResolution {
                width: 1170,
                height: 2532,
            },
            fps: Some(15),
            bitrate_mbps: Some(2.1),
            latency_ms: Some(140),
            host: host_name.into(),
            host_id: Some(host_id.into()),
            wallpaper_hue: 160,
        },
        host_id,
        host_name,
    )
}

/// `ADBOARD_MOCK_IOS=1` adds the mock iPhone to the mock fleet; `hevc` gives it the video of one on iOS 27
/// (`ios::native::mock_feed`).
pub fn mock_ios_from_env() -> bool {
    crate::env::var("MOCK_IOS")
        .map(|v| matches!(v.trim(), "1" | "true" | "yes" | "on" | "hevc"))
        .unwrap_or(false)
}

/// `ADBOARD_MOCK_COUNT`: a mock fleet of exactly this many phones (1..=64),
/// for benchmarks with 1, 4, 8 or 12 screens. Unset keeps the seed fleet.
pub fn mock_count_from_env() -> Option<usize> {
    crate::env::var("MOCK_COUNT")
        .ok()
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .filter(|n| (1..=64).contains(n))
}

/// `count` phones on one host: the seed phones first, then numbered copies.
pub fn mock_fleet_of(host_id: &str, host_name: &str, count: usize) -> Vec<Device> {
    let seeds = [s24, s23, pixel, a52];
    (0..count)
        .map(|i| {
            let mut device = seeds[i % seeds.len()](host_id, host_name);
            if i >= seeds.len() {
                let n = i + 1;
                device.id = format!("{}-{n}", device.id);
                device.name = format!("{} {n}", device.name);
                device.serial = format!("MOCK{n:04}");
            }
            device
        })
        .collect()
}

/// Build a mock fleet for the given profile, tagged to `host_id` / `host_name`.
pub fn mock_fleet(host_id: &str, host_name: &str, profile: MockProfile) -> Vec<Device> {
    let mut fleet = mock_android_fleet(host_id, host_name, profile);
    if mock_ios_from_env() && profile != MockProfile::Lxc {
        fleet.push(iphone15(host_id, host_name));
    }
    fleet
}

fn mock_android_fleet(host_id: &str, host_name: &str, profile: MockProfile) -> Vec<Device> {
    if let Some(count) = mock_count_from_env() {
        return mock_fleet_of(host_id, host_name, count);
    }
    match profile {
        MockProfile::All => {
            // Standalone controller: keep the seed split labels so the UI can
            // still show HOSTS grouping even without a second process.
            vec![
                s24(host_id, host_name),
                s23(host_id, host_name),
                pixel("lxc-agent-01", "lxc-agent-01"),
                a52("lxc-agent-01", "lxc-agent-01"),
            ]
        }
        MockProfile::Windows => vec![s24(host_id, host_name), s23(host_id, host_name)],
        MockProfile::Lxc => vec![pixel(host_id, host_name), a52(host_id, host_name)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_counted_fleet_has_unique_ids_and_serials() {
        for count in [1, 4, 8, 12] {
            let fleet = mock_fleet_of("h", "h", count);
            assert_eq!(fleet.len(), count);
            let ids: std::collections::HashSet<_> = fleet.iter().map(|d| d.id.clone()).collect();
            let serials: std::collections::HashSet<_> = fleet.iter().map(|d| d.serial.clone()).collect();
            assert_eq!((ids.len(), serials.len()), (count, count));
            assert!(fleet.iter().all(|d| d.host_id.as_deref() == Some("h")));
        }
    }

    #[test]
    fn windows_profile_has_two_online() {
        let fleet = mock_fleet("windows-host", "windows-host", MockProfile::Windows);
        assert_eq!(fleet.len(), 2);
        assert!(fleet.iter().all(|d| d.effective_host_id() == "windows-host"));
        assert!(fleet.iter().all(|d| d.status == DeviceStatus::Online));
    }

    #[test]
    fn the_mock_iphone_is_an_ios_device_and_android_phones_stay_android() {
        let phone = iphone15("h", "h");
        assert_eq!(phone.platform, adboard_protocol::Platform::Ios);
        let json = serde_json::to_value(&phone).unwrap();
        assert_eq!(json["platform"], "ios");
        let android = serde_json::to_value(&s24("h", "h")).unwrap();
        assert!(android.get("platform").is_none(), "Android phones keep the old JSON shape");
        let back: Device = serde_json::from_value(android).unwrap();
        assert_eq!(back.platform, adboard_protocol::Platform::Android);
    }

    #[test]
    fn lxc_profile_includes_offline() {
        let fleet = mock_fleet("lxc-agent-01", "lxc-agent-01", MockProfile::Lxc);
        assert_eq!(fleet.len(), 2);
        assert_eq!(fleet.iter().filter(|d| d.status == DeviceStatus::Online).count(), 1);
    }
}
