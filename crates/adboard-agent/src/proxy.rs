//! Who is really calling, and under which public address (docs/auth.md).
//!
//! Forwarding headers (`X-Forwarded-For`, `X-Real-IP`, `Forwarded`, `X-Forwarded-Proto`,
//! `X-Forwarded-Host`, `X-Forwarded-Prefix`) are plain text any client can send. They are used
//! only when the TCP peer is a proxy the operator listed in `ADBOARD_TRUST_PROXY`; otherwise they
//! are ignored (but still noted in the audit log, flagged as untrusted). `ADBOARD_PUBLIC_ORIGIN`
//! pins the externally visible address for WebAuthn, cookies and redirects.

use axum::http::{header, HeaderMap};
use std::net::{IpAddr, SocketAddr};

/// Headers whose presence means the request did not come straight from a browser to this
/// listener. A loopback peer that sends any of them is a proxy, never "this computer".
const FORWARDING_HEADERS: [&str; 12] = [
    "x-forwarded-for",
    "x-real-ip",
    "forwarded",
    "cf-connecting-ip",
    "x-client-ip",
    "x-forwarded-proto",
    "x-forwarded-host",
    "x-forwarded-prefix",
    "x-forwarded-port",
    "cf-ray",
    "cf-visitor",
    "via",
];

/// Any header that says a proxy touched the request (believed or not).
pub fn has_forwarding_headers(headers: &HeaderMap) -> bool {
    FORWARDING_HEADERS.iter().any(|name| headers.contains_key(*name))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cidr {
    net: IpAddr,
    prefix: u8,
}

impl Cidr {
    /// `10.0.0.0/8`, `fd00::/8` or a single address.
    pub fn parse(text: &str) -> Option<Cidr> {
        let text = text.trim();
        let (ip, prefix) = match text.split_once('/') {
            Some((ip, prefix)) => (ip, Some(prefix)),
            None => (text, None),
        };
        let ip: IpAddr = ip.trim().parse().ok()?;
        let max = if ip.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            Some(p) => p.trim().parse::<u8>().ok().filter(|p| *p <= max)?,
            None => max,
        };
        Some(Cidr {
            net: ip.to_canonical(),
            prefix,
        })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.net, ip.to_canonical()) {
            (IpAddr::V4(net), IpAddr::V4(ip)) => {
                let mask = if self.prefix == 0 { 0 } else { u32::MAX << (32 - u32::from(self.prefix)) };
                u32::from(net) & mask == u32::from(ip) & mask
            }
            (IpAddr::V6(net), IpAddr::V6(ip)) => {
                let mask = if self.prefix == 0 { 0 } else { u128::MAX << (128 - u32::from(self.prefix)) };
                u128::from(net) & mask == u128::from(ip) & mask
            }
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trust {
    /// Forwarding headers are never believed (the default).
    Off,
    /// Exactly this many proxies sit in front; the peer is the nearest one.
    Hops(usize),
    /// The peer must be one of these addresses to be believed.
    Cidrs(Vec<Cidr>),
}

impl Trust {
    /// `off` | `<hops>` | comma list of IPs/CIDRs (`loopback` = 127.0.0.0/8 and ::1).
    pub fn parse(value: &str) -> Trust {
        let value = value.trim();
        if value.is_empty() || matches!(value.to_ascii_lowercase().as_str(), "off" | "false" | "no" | "0" | "none") {
            return Trust::Off;
        }
        if let Ok(hops) = value.parse::<usize>() {
            return if hops == 0 { Trust::Off } else { Trust::Hops(hops) };
        }
        let mut list = Vec::new();
        for item in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if item.eq_ignore_ascii_case("loopback") {
                list.extend(Cidr::parse("127.0.0.0/8"));
                list.extend(Cidr::parse("::1/128"));
            } else if let Some(cidr) = Cidr::parse(item) {
                list.push(cidr);
            } else {
                tracing::warn!(entry = item, "ADBOARD_TRUST_PROXY: ignoring an entry that is not an IP or CIDR");
            }
        }
        if list.is_empty() {
            tracing::warn!("ADBOARD_TRUST_PROXY has no usable entry: forwarding headers stay untrusted");
            Trust::Off
        } else {
            Trust::Cidrs(list)
        }
    }

    fn peer_is_proxy(&self, peer: IpAddr) -> bool {
        match self {
            Trust::Off => false,
            Trust::Hops(_) => true,
            Trust::Cidrs(list) => list.iter().any(|c| c.contains(peer)),
        }
    }

    fn is_trusted_hop(&self, ip: IpAddr) -> bool {
        match self {
            Trust::Cidrs(list) => list.iter().any(|c| c.contains(ip)),
            _ => false,
        }
    }
}

/// The externally visible address, from `ADBOARD_PUBLIC_ORIGIN`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicOrigin {
    pub https: bool,
    /// `host` or `host:port`.
    pub authority: String,
    pub host: String,
}

impl PublicOrigin {
    pub fn parse(value: &str) -> Option<PublicOrigin> {
        let url = url::Url::parse(value.trim()).ok()?;
        let https = match url.scheme() {
            "https" => true,
            "http" => false,
            _ => return None,
        };
        let host = url.host_str()?.to_string();
        let authority = match url.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.clone(),
        };
        Some(PublicOrigin { https, authority, host })
    }

    pub fn origin(&self) -> String {
        format!("{}://{}", if self.https { "https" } else { "http" }, self.authority)
    }
}

#[derive(Clone, Debug)]
pub struct ProxyConfig {
    pub trust: Trust,
    pub public_origin: Option<PublicOrigin>,
    pub rp_id: Option<String>,
    pub base_path: String,
    pub bypass_localhost: bool,
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            trust: Trust::Off,
            public_origin: None,
            rp_id: None,
            base_path: String::new(),
            bypass_localhost: true,
        }
    }
}

fn truthy(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")
}

fn clean_base_path(value: &str) -> String {
    let trimmed = value.trim().trim_matches('/');
    if trimmed.is_empty() || trimmed.contains(['\\', '?', '#', ' ']) || trimmed.split('/').any(|p| p == "..") {
        String::new()
    } else {
        format!("/{trimmed}")
    }
}

impl ProxyConfig {
    pub fn from_env() -> Self {
        let trust = crate::env::var("TRUST_PROXY").map(|v| Trust::parse(&v)).unwrap_or(Trust::Off);
        let public_origin = crate::env::var("PUBLIC_ORIGIN").ok().filter(|v| !v.trim().is_empty()).and_then(|v| {
            let parsed = PublicOrigin::parse(&v);
            if parsed.is_none() {
                tracing::warn!("ADBOARD_PUBLIC_ORIGIN is not an http(s) URL; ignoring it");
            }
            parsed
        });
        let explicit = crate::env::var("AUTH_BYPASS_LOCALHOST").ok().filter(|v| !v.trim().is_empty());
        let proxy_deployment = public_origin.is_some() || trust != Trust::Off;
        // Default on for a plain local install; off as soon as a proxy deployment is configured,
        // because a same-machine proxy that forwards no headers looks exactly like a local visitor.
        let bypass_localhost = match explicit {
            Some(value) => truthy(&value),
            None => !proxy_deployment,
        };
        let config = Self {
            trust,
            public_origin,
            rp_id: crate::env::var("WEBAUTHN_RP_ID").ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()),
            base_path: crate::env::var("BASE_PATH").map(|v| clean_base_path(&v)).unwrap_or_default(),
            bypass_localhost,
        };
        if config.bypass_localhost {
            tracing::info!(
                "sign-in is skipped for direct visits from this computer (ADBOARD_AUTH_BYPASS_LOCALHOST). Do not put a reverse proxy on this computer that forwards no X-Forwarded-For/X-Real-IP header, or set ADBOARD_AUTH_BYPASS_LOCALHOST=0"
            );
        }
        config
    }

    pub fn resolve(&self, peer: Option<SocketAddr>, headers: &HeaderMap) -> ClientInfo {
        let socket_ip = peer.map(|p| p.ip().to_canonical());
        let forwarded_present = has_forwarding_headers(headers);
        let forwarded_raw = header_text(headers, "x-forwarded-for")
            .or_else(|| header_text(headers, "forwarded"))
            .or_else(|| header_text(headers, "x-real-ip"))
            .map(|v| v.chars().take(256).collect::<String>());
        let peer_is_proxy = socket_ip.is_some_and(|ip| self.trust.peer_is_proxy(ip));
        let believe = peer_is_proxy && forwarded_present;

        let client_ip = match (socket_ip, believe) {
            (Some(peer_ip), true) => Some(self.client_from_chain(peer_ip, headers).unwrap_or(peer_ip)),
            (ip, _) => ip,
        };
        let forwarded_proto = if believe { forwarded_proto(headers) } else { None };
        let https = match &self.public_origin {
            Some(origin) => origin.https,
            None => forwarded_proto.as_deref() == Some("https"),
        };
        let host = match &self.public_origin {
            Some(origin) => origin.authority.clone(),
            None => {
                let trusted_host = if believe { forwarded_host(headers) } else { None };
                trusted_host
                    .or_else(|| header_text(headers, header::HOST.as_str()))
                    .unwrap_or_default()
            }
        };
        let base_path = if !self.base_path.is_empty() {
            self.base_path.clone()
        } else if believe {
            header_text(headers, "x-forwarded-prefix").map(|v| clean_base_path(&v)).unwrap_or_default()
        } else {
            String::new()
        };
        ClientInfo {
            socket_ip,
            client_ip,
            https,
            host,
            forwarded_raw,
            forwarded_present,
            proxy_trusted: believe,
            base_path,
        }
    }

    /// The address the proxy says it received the request from (right-to-left walk).
    fn client_from_chain(&self, peer: IpAddr, headers: &HeaderMap) -> Option<IpAddr> {
        let mut chain = forwarded_chain(headers)?;
        chain.push(peer.to_canonical());
        match &self.trust {
            Trust::Off => None,
            Trust::Hops(n) => {
                let index = chain.len().saturating_sub(1 + *n);
                chain.get(index).copied()
            }
            Trust::Cidrs(_) => {
                let mut candidate = *chain.last()?;
                for ip in chain.iter().rev() {
                    candidate = *ip;
                    if !self.trust.is_trusted_hop(*ip) {
                        break;
                    }
                }
                Some(candidate)
            }
        }
    }

    /// RP ID for WebAuthn: explicit setting, else the public host, else the request host.
    pub fn rp_id_for(&self, info: &ClientInfo) -> String {
        if let Some(id) = &self.rp_id {
            return id.clone();
        }
        if let Some(origin) = &self.public_origin {
            return origin.host.clone();
        }
        crate::api::host_name(&info.host).to_string()
    }

    /// Expected WebAuthn origin and the origin cookies/redirects belong to.
    pub fn origin_for(&self, info: &ClientInfo) -> String {
        match &self.public_origin {
            Some(origin) => origin.origin(),
            None => info.origin(),
        }
    }

    /// Direct visit from this computer: raw peer is loopback and nothing says a proxy was involved.
    pub fn is_direct_loopback(&self, peer: Option<SocketAddr>, headers: &HeaderMap) -> bool {
        self.bypass_localhost
            && peer.is_some_and(|p| p.ip().to_canonical().is_loopback())
            && !has_forwarding_headers(headers)
            && crate::api::host_is_direct(headers)
    }
}

#[derive(Clone, Debug)]
pub struct ClientInfo {
    pub socket_ip: Option<IpAddr>,
    /// The visitor's address: the socket peer, or the forwarded one when the proxy is trusted.
    pub client_ip: Option<IpAddr>,
    pub https: bool,
    /// `host` or `host:port` the visitor used.
    pub host: String,
    pub forwarded_raw: Option<String>,
    pub forwarded_present: bool,
    /// A forwarding header was present **and** the peer is a configured proxy, so it was believed.
    pub proxy_trusted: bool,
    pub base_path: String,
}

impl ClientInfo {
    pub fn ip_text(&self) -> String {
        self.client_ip.map(|ip| ip.to_string()).unwrap_or_else(|| "unknown".into())
    }

    pub fn socket_text(&self) -> String {
        self.socket_ip.map(|ip| ip.to_string()).unwrap_or_else(|| "unknown".into())
    }

    pub fn origin(&self) -> String {
        format!("{}://{}", if self.https { "https" } else { "http" }, self.host)
    }
}

fn header_text(headers: &HeaderMap, name: &str) -> Option<String> {
    let values: Vec<&str> = headers
        .get_all(name)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .collect();
    (!values.is_empty()).then(|| values.join(", "))
}

fn parse_ip(text: &str) -> Option<IpAddr> {
    let text = text.trim().trim_matches('"');
    if let Ok(ip) = text.parse::<IpAddr>() {
        return Some(ip.to_canonical());
    }
    if let Ok(addr) = text.parse::<SocketAddr>() {
        return Some(addr.ip().to_canonical());
    }
    let inner = text.strip_prefix('[')?.split(']').next()?;
    inner.parse::<IpAddr>().ok().map(|ip| ip.to_canonical())
}

/// Client chain, leftmost first. `None` when a hop is unreadable: believing part of a chain is worse than none.
fn forwarded_chain(headers: &HeaderMap) -> Option<Vec<IpAddr>> {
    if let Some(text) = header_text(headers, "x-forwarded-for") {
        return text.split(',').map(parse_ip).collect();
    }
    if let Some(text) = header_text(headers, "forwarded") {
        let hops: Option<Vec<IpAddr>> = text
            .split(',')
            .filter_map(|element| {
                element.split(';').find_map(|pair| {
                    let (key, value) = pair.split_once('=')?;
                    key.trim().eq_ignore_ascii_case("for").then(|| parse_ip(value))
                })
            })
            .collect();
        return hops.filter(|h| !h.is_empty());
    }
    header_text(headers, "x-real-ip").and_then(|v| parse_ip(&v)).map(|ip| vec![ip])
}

fn forwarded_proto(headers: &HeaderMap) -> Option<String> {
    let from_x = header_text(headers, "x-forwarded-proto")
        .map(|v| v.split(',').next().unwrap_or("").trim().to_ascii_lowercase());
    let from_forwarded = header_text(headers, "forwarded").and_then(|text| {
        text.split(',').next()?.split(';').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            key.trim().eq_ignore_ascii_case("proto").then(|| value.trim().trim_matches('"').to_ascii_lowercase())
        })
    });
    let from_cf = header_text(headers, "cf-visitor").and_then(|v| v.contains("\"https\"").then(|| "https".to_string()));
    from_x.or(from_forwarded).or(from_cf).filter(|v| v == "http" || v == "https")
}

fn forwarded_host(headers: &HeaderMap) -> Option<String> {
    let value = header_text(headers, "x-forwarded-host")
        .map(|v| v.split(',').next().unwrap_or("").trim().to_string())
        .or_else(|| {
            header_text(headers, "forwarded").and_then(|text| {
                text.split(',').next()?.split(';').find_map(|pair| {
                    let (key, value) = pair.split_once('=')?;
                    key.trim().eq_ignore_ascii_case("host").then(|| value.trim().trim_matches('"').to_string())
                })
            })
        })?;
    let ok = !value.is_empty() && value.len() <= 255 && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.:[]".contains(&b));
    ok.then_some(value)
}

/// A same-site path for `?next=`: starts with one `/`, no scheme, no `//`, no backslash or control byte.
pub fn safe_next(next: &str) -> Option<String> {
    let next = next.trim();
    if !next.starts_with('/')
        || next.starts_with("//")
        || next.contains('\\')
        || next.bytes().any(|b| b < 0x20 || b == 0x7f)
        || next.len() > 1024
    {
        return None;
    }
    let path = next.split(['?', '#']).next().unwrap_or("");
    if path.trim_end_matches('/') == "/login" || path.starts_with("/api/") || path.starts_with("/ws") {
        return None;
    }
    Some(next.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.append(*name, value.parse().unwrap());
        }
        headers
    }

    fn peer(ip: &str) -> Option<SocketAddr> {
        Some(SocketAddr::new(ip.parse().unwrap(), 5555))
    }

    fn config(trust: &str) -> ProxyConfig {
        ProxyConfig { trust: Trust::parse(trust), ..ProxyConfig::default() }
    }

    #[test]
    fn trust_setting_parses() {
        assert_eq!(Trust::parse("off"), Trust::Off);
        assert_eq!(Trust::parse(""), Trust::Off);
        assert_eq!(Trust::parse("0"), Trust::Off);
        assert_eq!(Trust::parse("2"), Trust::Hops(2));
        assert_eq!(Trust::parse("garbage"), Trust::Off);
        let Trust::Cidrs(list) = Trust::parse("10.0.0.0/8, 192.168.1.5 ,loopback") else { panic!("list") };
        assert_eq!(list.len(), 4);
        assert!(list[0].contains("10.9.9.9".parse().unwrap()));
        assert!(!list[0].contains("11.0.0.1".parse().unwrap()));
        assert!(list[1].contains("192.168.1.5".parse().unwrap()));
        assert!(list[2].contains("127.0.0.1".parse().unwrap()) && list[3].contains("::1".parse().unwrap()));
        assert!(Cidr::parse("10.0.0.0/33").is_none());
    }

    #[test]
    fn forwarding_headers_are_ignored_unless_the_peer_is_a_trusted_proxy() {
        let headers = map(&[("x-forwarded-for", "203.0.113.9"), ("x-forwarded-proto", "https"), ("host", "adboard.example.com")]);
        // Off: a stranger could have written those headers.
        let off = config("off").resolve(peer("198.51.100.7"), &headers);
        assert_eq!(off.ip_text(), "198.51.100.7");
        assert!(!off.https && !off.proxy_trusted && off.forwarded_present);
        assert_eq!(off.forwarded_raw.as_deref(), Some("203.0.113.9"));
        // Listed proxy: believed.
        let on = config("198.51.100.0/24").resolve(peer("198.51.100.7"), &headers);
        assert_eq!(on.ip_text(), "203.0.113.9");
        assert!(on.https && on.proxy_trusted);
        // Not the listed proxy: spoofing ignored.
        let other = config("198.51.100.0/24").resolve(peer("192.0.2.50"), &headers);
        assert_eq!(other.ip_text(), "192.0.2.50");
        assert!(!other.proxy_trusted && !other.https);
    }

    #[test]
    fn the_forwarded_chain_is_walked_from_the_right() {
        let headers = map(&[("x-forwarded-for", "1.1.1.1, 203.0.113.9, 10.0.0.2")]);
        // Hops: peer is proxy 1, 10.0.0.2 is proxy 2 → client is the entry before the two trusted hops.
        assert_eq!(config("2").resolve(peer("10.0.0.1"), &headers).ip_text(), "203.0.113.9");
        assert_eq!(config("1").resolve(peer("10.0.0.1"), &headers).ip_text(), "10.0.0.2");
        // CIDR: skip every trusted address, stop at the first stranger. 1.1.1.1 is a client-supplied lie further left.
        assert_eq!(config("10.0.0.0/8").resolve(peer("10.0.0.1"), &headers).ip_text(), "203.0.113.9");
        // Garbage in the chain: fall back to the socket peer rather than trust half of it.
        let bad = map(&[("x-forwarded-for", "not-an-ip, 10.0.0.2")]);
        assert_eq!(config("10.0.0.0/8").resolve(peer("10.0.0.1"), &bad).ip_text(), "10.0.0.1");
    }

    #[test]
    fn forwarded_header_and_real_ip_are_understood() {
        let fwd = map(&[("forwarded", "for=203.0.113.9;proto=https;host=adboard.example.com")]);
        let info = config("loopback").resolve(peer("127.0.0.1"), &fwd);
        assert_eq!((info.ip_text().as_str(), info.https, info.host.as_str()), ("203.0.113.9", true, "adboard.example.com"));
        let real = map(&[("x-real-ip", "203.0.113.10")]);
        assert_eq!(config("loopback").resolve(peer("::1"), &real).ip_text(), "203.0.113.10");
    }

    #[test]
    fn public_origin_wins_over_headers() {
        let mut cfg = config("loopback");
        cfg.public_origin = PublicOrigin::parse("https://adboard.example.com");
        let headers = map(&[("host", "127.0.0.1:3848"), ("x-forwarded-proto", "http"), ("x-forwarded-host", "evil.test")]);
        let info = cfg.resolve(peer("127.0.0.1"), &headers);
        assert!(info.https);
        assert_eq!(cfg.origin_for(&info), "https://adboard.example.com");
        assert_eq!(cfg.rp_id_for(&info), "adboard.example.com");
        cfg.rp_id = Some("example.com".into());
        assert_eq!(cfg.rp_id_for(&info), "example.com");
        // No public origin: trusted forwarded host and proto build the origin.
        let derived = config("loopback").resolve(peer("127.0.0.1"), &map(&[("host", "127.0.0.1:3848"), ("x-forwarded-proto", "https"), ("x-forwarded-host", "adboard.example.com")]));
        assert_eq!(derived.origin(), "https://adboard.example.com");
    }

    #[test]
    fn loopback_bypass_needs_a_raw_loopback_peer_and_no_forwarding_headers() {
        let cfg = ProxyConfig::default();
        let plain = map(&[("host", "127.0.0.1:3848")]);
        assert!(cfg.is_direct_loopback(peer("127.0.0.1"), &plain));
        assert!(cfg.is_direct_loopback(peer("::1"), &plain));
        assert!(cfg.is_direct_loopback(peer("::ffff:127.0.0.1"), &map(&[("host", "localhost:3848")])));
        assert!(!cfg.is_direct_loopback(peer("192.168.1.20"), &plain));
        assert!(!cfg.is_direct_loopback(None, &plain));
        for name in ["x-forwarded-for", "x-real-ip", "forwarded", "cf-connecting-ip", "x-client-ip", "x-forwarded-proto", "cf-ray", "via"] {
            let headers = map(&[("host", "127.0.0.1:3848"), (name, "203.0.113.9")]);
            assert!(!cfg.is_direct_loopback(peer("127.0.0.1"), &headers), "{name}");
        }
        // A proxy that rewrites Host to a public name is not "this computer" either.
        assert!(!cfg.is_direct_loopback(peer("127.0.0.1"), &map(&[("host", "adboard.example.com")])));
        // Trusting the proxy does not turn it into a local visitor.
        let trusted = config("loopback");
        assert!(!trusted.is_direct_loopback(peer("127.0.0.1"), &map(&[("host", "127.0.0.1"), ("x-forwarded-for", "1.2.3.4")])));
        // Switched off.
        let off = ProxyConfig { bypass_localhost: false, ..ProxyConfig::default() };
        assert!(!off.is_direct_loopback(peer("127.0.0.1"), &plain));
    }

    #[test]
    fn next_must_be_a_same_site_path() {
        assert_eq!(safe_next("/m/more/files/?a=1").as_deref(), Some("/m/more/files/?a=1"));
        for bad in ["", "files", "//evil.test", "/\\evil.test", "https://evil.test", "/a\nb", "/login/", "/api/devices", "/ws"] {
            assert!(safe_next(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn base_path_is_cleaned() {
        assert_eq!(clean_base_path("/adboard/"), "/adboard");
        assert_eq!(clean_base_path("adboard"), "/adboard");
        assert_eq!(clean_base_path("/"), "");
        assert_eq!(clean_base_path("/../x"), "");
    }
}
