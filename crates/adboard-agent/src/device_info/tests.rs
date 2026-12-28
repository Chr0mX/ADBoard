use super::*;

const WIFI: &str = r#"Wifi is enabled
==== Primary ClientModeManager instance ====
Wifi is connected to "Lab, 2nd floor"
WifiInfo: SSID: "Lab, 2nd floor", BSSID: aa:bb:cc:dd:ee:ff, MAC: 9a:11:22:33:44:55, IP: /192.168.1.23, Security type: 2, Supplicant state: COMPLETED, Wi-Fi standard: 5, RSSI: -58, Link speed: 433Mbps, Tx Link speed: 433Mbps, Max Supported Tx Link speed: 866Mbps, Rx Link speed: 6Mbps, Frequency: 5180MHz, Net ID: 0
"#;

const ADDR_WIFI: &str = "1: lo    inet 127.0.0.1/8 scope host lo\\       valid_lft forever
2: dummy0    inet6 fe80::1/64 scope link
30: wlan0    inet 192.168.1.23/24 brd 192.168.1.255 scope global wlan0\\       valid_lft forever";

fn agent(id: u32, transports: &str, iface: &str, dns: &str, gateway: &str) -> String {
    format!(
        "  NetworkAgentInfo{{network{{{id}}}  handle{{1}}  ni{{X CONNECTED extra: }} lp{{InterfaceName: {iface} LinkAddresses: [ 192.168.1.23/24 ] DnsAddresses: [ {dns} ] Domains: null Routes: [ 0.0.0.0/0 -> {gateway} {iface} ]}} nc{{[ Transports: {transports} Capabilities: NOT_VPN&INTERNET ]}}}}\n"
    )
}

fn network(ipv4: &str, connectivity: &str, wifi: Option<&str>, carrier: &str) -> DeviceNetwork {
    build_network(&NetworkOutputs { ipv4: Some(ipv4), ipv6: None, route: None, connectivity: Some(connectivity), wifi, carrier: Some(carrier) }).unwrap()
}

#[test]
fn wifi_connected() {
    let dump = format!("Active default network: 101\n{}", agent(101, "WIFI", "wlan0", "/192.168.1.1,/1.1.1.1", "192.168.1.1"));
    let net = network(ADDR_WIFI, &dump, Some(WIFI), ",");
    assert_eq!((net.kind.as_deref(), net.interface.as_deref()), (Some("wifi"), Some("wlan0")));
    assert_eq!(net.ipv4[0].address, "192.168.1.23");
    assert_eq!(net.ssid.as_deref(), Some("Lab, 2nd floor"));
    assert_eq!((net.rssi_dbm, net.frequency_mhz, net.tx_mbps, net.rx_mbps), (Some(-58), Some(5180), Some(433), Some(6)));
    assert_eq!(net.dns, ["192.168.1.1", "1.1.1.1"]);
    assert_eq!(net.gateway.as_deref(), Some("192.168.1.1"));
    assert_eq!((net.mac.as_deref(), net.mac_randomized), (Some("9a:11:22:33:44:55"), Some(true)));
    assert_eq!((net.vpn_active, net.carrier), (Some(false), None));
}

#[test]
fn redacted_wifi_values_are_left_out() {
    let line = r#"mWifiInfo SSID: <unknown ssid>, BSSID: <none>, MAC: 02:00:00:00:00:00, Supplicant state: COMPLETED, RSSI: -127, Link speed: -1Mbps, Frequency: -1MHz"#;
    assert_eq!(parse_wifi(line), Some(Wifi::default()));
    assert_eq!(parse_wifi(r#"mWifiInfo SSID: "x", Supplicant state: DISCONNECTED"#), None);
    assert_eq!(is_randomized("3c:5a:b4:00:00:01"), Some(false));
}

#[test]
fn ethernet() {
    let ipv4 = "4: eth0    inet 10.0.0.9/24 brd 10.0.0.255 scope global eth0";
    let net = network(ipv4, &format!("Active default network: 7\n{}", agent(7, "ETHERNET", "eth0", "/10.0.0.1", "10.0.0.1")), None, "");
    assert_eq!((net.kind.as_deref(), net.interface.as_deref(), net.ssid), (Some("ethernet"), Some("eth0"), None));
}

#[test]
fn an_active_vpn_with_no_dns_of_its_own() {
    let dump = format!(
        "Active default network: 105\n{}{}",
        agent(105, "WIFI|VPN", "tun1", " ", "0.0.0.0"),
        agent(101, "WIFI", "wlan0", "/192.168.1.1", "192.168.1.1")
    );
    let ipv4 = format!("{ADDR_WIFI}\n40: tun1    inet 10.8.0.2/32 scope global tun1");
    let net = network(&ipv4, &dump, Some(WIFI), "");
    assert_eq!((net.vpn_active, net.vpn_interface.as_deref()), (Some(true), Some("tun1")));
    assert_eq!((net.kind.as_deref(), net.interface.as_deref()), (Some("wifi"), Some("wlan0")));
    assert_eq!(net.dns, ["192.168.1.1"]);
    assert!(net.ipv4.iter().all(|a| a.interface != "tun1"));
}

#[test]
fn cellular_only() {
    let ipv4 = "12: rmnet_data0    inet 100.70.1.2/30 scope global rmnet_data0";
    let dump = format!("Active default network: 3\n{}", agent(3, "CELLULAR", "rmnet_data0", "/100.70.0.1", "100.70.1.1"));
    let net = network(ipv4, &dump, None, "Vodafone,");
    assert_eq!((net.kind.as_deref(), net.carrier.as_deref()), (Some("cellular"), Some("Vodafone")));
}

#[test]
fn offline_and_unread() {
    let net = network("1: lo    inet 127.0.0.1/8 scope host lo", "Active default network: none", Some("Wifi is disabled"), "");
    assert_eq!((net.kind.as_deref(), net.interface, net.ipv4.len()), (Some("offline"), None, 0));
    // Nothing answered at all: unknown, not offline.
    assert_eq!(build_network(&NetworkOutputs { ipv4: None, ipv6: None, route: None, connectivity: None, wifi: None, carrier: None }), None);
    assert_eq!(parse_battery(""), Battery::default());
    assert_eq!((parse_meminfo(""), parse_df(""), parse_density(""), parse_locked("")), (None, None, None, None));
    assert_eq!(parse_rotation(""), (None, None));
}

#[test]
fn charging_states() {
    let dump = |ac: bool, usb: bool, wireless: bool, status: u8| {
        format!("Current Battery Service state:\n  AC powered: {ac}\n  USB powered: {usb}\n  Wireless powered: {wireless}\n  status: {status}\n  health: 2\n  level: 81\n  voltage: 4213\n  temperature: 327\n")
    };
    let ac = parse_battery(&dump(true, false, false, 2));
    assert_eq!((ac.status.as_deref(), ac.source.as_deref(), ac.health.as_deref()), (Some("Charging"), Some("AC"), Some("Good")));
    assert_eq!((ac.level, ac.voltage_mv, ac.temperature_c), (Some(81), Some(4213), Some(32.7)));
    assert_eq!(parse_battery(&dump(false, true, false, 2)).source.as_deref(), Some("USB"));
    assert_eq!(parse_battery(&dump(false, false, true, 5)).source.as_deref(), Some("Wireless"));
    let out = parse_battery(&dump(false, false, false, 3));
    assert_eq!((out.status.as_deref(), out.source), (Some("Discharging"), None));
    assert_eq!(parse_battery(&dump(false, true, false, 4)).status.as_deref(), Some("Not charging"));
}

#[test]
fn locked_unlocked_and_huawei_screen_state() {
    let policy = |showing: bool, state: &str| format!("  KeyguardServiceDelegate\n    showing={showing}\n    secure=true\n    screenState={state}\n");
    assert_eq!(parse_locked(&policy(true, "SCREEN_STATE_OFF")), Some(true));
    assert_eq!(parse_locked(&policy(false, "2")), Some(false));
    assert_eq!(parse_screen_state(&policy(false, "2")).as_deref(), Some("Awake"));
    assert_eq!(parse_screen_state(&policy(true, "0")).as_deref(), Some("Asleep"));
    assert_eq!(parse_wakefulness("  mWakefulnessChanging=false\n  mWakefulness=Dozing\n").as_deref(), Some("Dozing"));
    assert_eq!(parse_wakefulness("  mWakefulnessChanging=true\n"), None);
}

#[test]
fn the_rest_of_the_parsers() {
    assert_eq!(parse_density("Physical density: 480\nOverride density: 420\n"), Some(420));
    assert_eq!(parse_density("Physical density: 480\n"), Some(480));
    assert_eq!(parse_meminfo("MemTotal:        8000 kB\nMemFree: 1 kB\nMemAvailable:    3000 kB\n"), Some((8000 * 1024, 5000 * 1024)));
    assert_eq!(parse_df("Filesystem 1K-blocks Used Available Use% Mounted on\n/dev/block/by-name/very-long\n 1000 400 600 40% /data\n"), Some((1000 * 1024, 400 * 1024)));
    assert_eq!(parse_proc_uptime("93600.51 12.0"), Some(93_600));
    assert_eq!(parse_uptime_command(" 10:00:00 up 2 days,  3:04, 0 users, load average: 0"), Some(2 * 86_400 + 3 * 3600 + 240));
    assert_eq!(parse_uptime_command(" 10:00:00 up 5 min,  0 users"), Some(300));
    assert_eq!(parse_rotation("  init=1080x2340 cur=2340x1080 app=1\n  mCurrentRotation=ROTATION_90\n"), (Some("landscape".into()), Some(90)));
    assert_eq!(parse_rotation("cur=1080x2340 mRotation=0"), (Some("portrait".into()), Some(0)));
    assert_eq!(parse_refresh_rate("DisplayDeviceInfo{ modeId 2, renderFrameRate 120.00001, "), Some(120.00001));
    let props = parse_getprop("[ro.product.manufacturer]: [HUAWEI]\n[ro.build.version.sdk]: [29]\n[persist.sys.locale]: []\n[ro.product.locale]: [de-DE]\n");
    let mut info = DeviceInfo::default();
    apply_static(&mut info, &props);
    assert_eq!((info.manufacturer.as_deref(), info.api_level, info.locale.as_deref()), (Some("HUAWEI"), Some(29), Some("de-DE")));
    assert_eq!(parse_default_route("default via 192.168.1.1 dev wlan0 proto static"), Some(("192.168.1.1".into(), "wlan0".into())));
    assert_eq!(endpoint_of("192.168.1.5:5555").as_deref(), Some("192.168.1.5:5555"));
    assert_eq!(endpoint_of("R5CW90ABC1"), None);
    assert_eq!(shizuku_word("running (pid 4)").as_deref(), Some("running"));
}

#[test]
fn an_older_snapshot_still_reads() {
    let saved: DeviceInfoSnapshot = serde_json::from_str(r#"{"deviceId":"a","info":{"cpuAbi":"arm64-v8a","somethingNew":1}}"#).unwrap();
    assert_eq!((saved.info.cpu_abi.as_deref(), saved.info.network), (Some("arm64-v8a"), None));
}

#[test]
fn hardware_facts_are_read_from_what_a_note_8_printed() {
    let script = "soc=EXYNOS8895\nmachine=\nrear=SLSI_S5K2L2_FIMC_IS\nfront=SLSI_S5K3H1_FIMC_IS\ncharge=3300000\nkhz=1690000\nkhz=1690000\nkhz=2496000\nkhz=2496000\n";
    let props = parse_getprop("[ril.product_code]: [SM-N950FZDDMM1]\n[ro.hardware]: [samsungexynos8895]");
    let found = super::hardware(script, "Physical size: 1440x2960\nOverride size: 900x1600", "Physical density: 420\nOverride density: 320", &props).unwrap();
    assert_eq!(found.chip.as_deref(), Some("EXYNOS8895"));
    assert_eq!(found.cpu.as_deref(), Some("2 × 1.69 GHz + 2 × 2.50 GHz"));
    assert_eq!((found.panel_width, found.panel_height, found.panel_density), (Some(1440), Some(2960), Some(420)));
    assert_eq!((found.battery_full_mah, found.product_code.as_deref()), (Some(3300), Some("SM-N950FZDDMM1")));
    // A number for a chip gives way to the property, and a phone that shows nothing has no card.
    assert_eq!(super::hardware("soc=457\n", "", "", &parse_getprop("[ro.hardware]: [qcom]")).unwrap().chip.as_deref(), Some("qcom"));
    assert_eq!(super::hardware("", "", "", &Default::default()), None);
}
