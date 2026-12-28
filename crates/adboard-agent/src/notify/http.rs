//! The small HTTP client notifications go out with: one POST per connection on the TLS stack the agent already uses for
//! wss://, with timeouts and bounded retries, through the proxy in `HTTPS_PROXY` when there is one. Certificates are
//! always checked against the built-in roots. Errors name the host only, never the path or a header: both can be secrets.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::events::redact;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_ATTEMPTS: u32 = 4;

#[derive(Debug, Clone, Copy)]
pub struct Backoff {
    pub attempts: u32,
    /// First wait after a failure; doubles each time.
    pub base: Duration,
    /// Longest wait, also when the service names one.
    pub max_wait: Duration,
    pub timeout: Duration,
}

impl Default for Backoff {
    fn default() -> Self {
        Self { attempts: MAX_ATTEMPTS, base: Duration::from_secs(2), max_wait: Duration::from_secs(60), timeout: REQUEST_TIMEOUT }
    }
}

/// One message on its way out.
pub struct Request {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn json(url: impl Into<String>, body: &Value) -> Self {
        Self { url: url.into(), headers: vec![("Content-Type".into(), "application/json".into())], body: serde_json::to_vec(body).unwrap_or_default() }
    }

    /// `multipart/form-data`: the JSON as `payload_json`, and one file. `name` is used as it is: ASCII, no quotes.
    pub fn with_file(url: impl Into<String>, body: &Value, name: &str, mime: &str, file: &[u8]) -> Self {
        let boundary = format!("adboard-{}", uuid::Uuid::new_v4().simple());
        let mut out = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\nContent-Type: application/json\r\n\r\n{body}\r\n").into_bytes();
        out.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"files[0]\"; filename=\"{name}\"\r\nContent-Type: {mime}\r\n\r\n").into_bytes());
        out.extend_from_slice(file);
        out.extend(format!("\r\n--{boundary}--\r\n").into_bytes());
        Self { url: url.into(), headers: vec![("Content-Type".into(), format!("multipart/form-data; boundary={boundary}"))], body: out }
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

/// Why a message did not arrive.
#[derive(Debug, PartialEq)]
pub struct Failure {
    /// The HTTP status that ended it, when there was an answer. Not set when every try failed.
    pub status: Option<u16>,
    pub reason: String,
}

/// Send one message, trying again after rate limits, server errors and network failures, up to `backoff.attempts`
/// times. `service` is the name used in the reasons.
pub async fn deliver(service: &str, request: &Request, backoff: &Backoff) -> Result<(), Failure> {
    let mut last = String::new();
    for attempt in 1..=backoff.attempts.max(1) {
        let wait = match post(request, backoff.timeout).await {
            Ok(reply) if (200..300).contains(&reply.status) => return Ok(()),
            Ok(reply) if reply.status == 429 => {
                last = format!("{service} rate limit");
                Duration::from_millis(reply.retry_after_ms.unwrap_or(2000)).min(backoff.max_wait)
            }
            Ok(reply) if reply.status >= 500 => {
                last = format!("{service} is not answering properly (HTTP {})", reply.status);
                (backoff.base * 2u32.pow(attempt - 1)).min(backoff.max_wait)
            }
            Ok(reply) => {
                let text = super::clip(&redact(reply.body.trim()), 200);
                let reason = match reply.status {
                    401 | 403 => format!("{service} refused the message (HTTP {}){}", reply.status, if text.is_empty() { String::new() } else { format!(": {text}") }),
                    status => format!("{service} rejected the message (HTTP {status}): {text}"),
                };
                return Err(Failure { status: Some(reply.status), reason });
            }
            Err(error) => {
                last = error;
                (backoff.base * 2u32.pow(attempt - 1)).min(backoff.max_wait)
            }
        };
        if attempt < backoff.attempts {
            tokio::time::sleep(wait).await;
        }
    }
    Err(Failure { status: None, reason: format!("{last} (gave up after {} attempts)", backoff.attempts.max(1)) })
}

pub struct Reply {
    pub status: u16,
    /// From `Retry-After`, `X-RateLimit-Reset-After`, or the JSON of Discord and Telegram.
    pub retry_after_ms: Option<u64>,
    pub body: String,
}

/* ------------------------------ proxy ------------------------------ */

#[derive(Debug, PartialEq)]
struct Proxy {
    host: String,
    port: u16,
    /// `user:password` from the address, in base64.
    auth: Option<String>,
}

/// The proxy for an https request to `host`, from the values of `HTTPS_PROXY` and `NO_PROXY`.
fn proxy_for(host: &str, https_proxy: Option<&str>, no_proxy: Option<&str>) -> Result<Option<Proxy>, String> {
    let Some(raw) = https_proxy.map(str::trim).filter(|p| !p.is_empty()) else { return Ok(None) };
    if no_proxy.is_some_and(|list| list.split(',').any(|entry| excluded(host, entry.trim()))) {
        return Ok(None);
    }
    let text = if raw.contains("://") { raw.to_string() } else { format!("http://{raw}") };
    // Not repeated in the error: it can hold a password.
    let url = url::Url::parse(&text).map_err(|_| "HTTPS_PROXY is not a proxy address".to_string())?;
    if url.scheme() != "http" {
        return Err(format!("HTTPS_PROXY names a {}:// proxy; only http:// proxies are supported", url.scheme()));
    }
    let auth = (!url.username().is_empty()).then(|| {
        use base64::Engine;
        let decode = |text: &str| String::from_utf8_lossy(&percent_decode(text)).into_owned();
        base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", decode(url.username()), decode(url.password().unwrap_or(""))))
    });
    let host = url.host_str().ok_or("HTTPS_PROXY has no host")?.trim_matches(['[', ']']).to_string();
    Ok(Some(Proxy { host, port: url.port_or_known_default().unwrap_or(80), auth }))
}

fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).filter(|_| bytes[i] == b'%').and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(bytes[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    out
}

/// Does a `NO_PROXY` entry cover `host`? `*`, a name (and everything under it), an address, or an IPv4 range.
fn excluded(host: &str, entry: &str) -> bool {
    let entry = entry.trim_start_matches("*.").trim_start_matches('.').to_ascii_lowercase();
    let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if entry.is_empty() {
        return false;
    }
    if let Some((net, bits)) = entry.split_once('/') {
        let (Ok(net), Ok(ip), Ok(bits)) = (net.parse::<std::net::Ipv4Addr>(), host.parse::<std::net::Ipv4Addr>(), bits.parse::<u32>()) else { return false };
        let mask = u32::MAX.checked_shl(32 - bits.min(32)).unwrap_or(0);
        return u32::from(net) & mask == u32::from(ip) & mask;
    }
    entry == "*" || host == entry || host.ends_with(&format!(".{entry}"))
}

fn env_proxy(host: &str) -> Result<Option<Proxy>, String> {
    let var = |name: &str| std::env::var(name).or_else(|_| std::env::var(name.to_ascii_lowercase())).ok();
    proxy_for(host, var("HTTPS_PROXY").as_deref(), var("NO_PROXY").as_deref())
}

/// A connection to `host:port`, through the proxy when one is set for https.
async fn connect(host: &str, port: u16, proxy: Option<&Proxy>) -> Result<TcpStream, String> {
    let Some(proxy) = proxy else {
        return TcpStream::connect((host, port)).await.map_err(|e| format!("cannot reach {host}: {e}"));
    };
    let mut tcp = TcpStream::connect((proxy.host.as_str(), proxy.port)).await.map_err(|e| format!("cannot reach the proxy {}: {e}", proxy.host))?;
    let target = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
    let auth = proxy.auth.as_ref().map(|a| format!("Proxy-Authorization: Basic {a}\r\n")).unwrap_or_default();
    let failed = |e: std::io::Error| format!("the proxy {} dropped the connection: {e}", proxy.host);
    tcp.write_all(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{auth}\r\n").as_bytes()).await.map_err(failed)?;
    // Byte by byte up to the blank line: what follows belongs to the TLS session.
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(tcp.read_u8().await.map_err(failed)?);
        if head.len() > 16 * 1024 {
            return Err(format!("the proxy {} sent an unreadable answer", proxy.host));
        }
    }
    let status = String::from_utf8_lossy(&head).split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok());
    match status {
        Some(200..=299) => Ok(tcp),
        Some(407) => Err(format!("the proxy {} asks for a name and password (put them in HTTPS_PROXY)", proxy.host)),
        status => Err(format!("the proxy {} refused the connection to {host} (HTTP {})", proxy.host, status.unwrap_or(0))),
    }
}

/* ------------------------------ one request ------------------------------ */

pub(crate) fn tls_config() -> Arc<rustls::ClientConfig> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
            let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .expect("TLS versions")
                .with_root_certificates(roots)
                .with_no_client_auth();
            Arc::new(config)
        })
        .clone()
}

/// POST once and read the answer.
pub async fn post(request: &Request, timeout: Duration) -> Result<Reply, String> {
    let url = url::Url::parse(&request.url).map_err(|_| "unsupported URL".to_string())?;
    let tls = match url.scheme() {
        "https" => true,
        "http" => false,
        _ => return Err("unsupported URL".into()),
    };
    let host = url.host_str().ok_or("the address has no host")?.trim_matches(['[', ']']).to_string();
    let port = url.port_or_known_default().unwrap_or(443);
    let authority = url.port().map_or_else(|| url.host_str().unwrap_or_default().to_string(), |p| format!("{}:{p}", url.host_str().unwrap_or_default()));
    let target = url.query().map_or_else(|| url.path().to_string(), |q| format!("{}?{q}", url.path()));
    let mut head = format!("POST {target} HTTP/1.1\r\nHost: {authority}\r\nUser-Agent: ADBoard/{}\r\n", env!("CARGO_PKG_VERSION"));
    for (name, value) in &request.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n", request.body.len()));
    let proxy = if tls { env_proxy(&host)? } else { None };
    let exchange = async {
        let tcp = connect(&host, port, proxy.as_ref()).await?;
        let raw = if tls {
            let name = rustls::pki_types::ServerName::try_from(host.clone()).map_err(|_| format!("bad host name {host}"))?;
            let mut stream = tokio_rustls::TlsConnector::from(tls_config()).connect(name, tcp).await.map_err(|e| format!("TLS with {host} failed: {e}"))?;
            talk(&mut stream, head.as_bytes(), &request.body).await
        } else {
            let mut stream = tcp;
            talk(&mut stream, head.as_bytes(), &request.body).await
        }
        .map_err(|e| format!("{host}: {e}"))?;
        parse_reply(&raw).ok_or_else(|| format!("{host} sent an unreadable answer"))
    };
    tokio::time::timeout(timeout, exchange).await.map_err(|_| format!("{host} did not answer within {} s", timeout.as_secs()))?
}

async fn talk<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut S, head: &[u8], body: &[u8]) -> std::io::Result<Vec<u8>> {
    stream.write_all(head).await?;
    stream.write_all(body).await?;
    stream.flush().await?;
    let mut raw = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match stream.read(&mut chunk).await {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&chunk[..n]);
                if raw.len() > 1 << 20 {
                    break;
                }
            }
            // Servers often close TLS without close_notify after the answer.
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof && !raw.is_empty() => break,
            Err(error) => return Err(error),
        }
    }
    Ok(raw)
}

pub(crate) fn parse_reply(raw: &[u8]) -> Option<Reply> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let mut body = raw[split + 4..].to_vec();
    let mut lines = head.lines();
    let status: u16 = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let mut retry_after_ms = None;
    let mut chunked = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { continue };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "retry-after" | "x-ratelimit-reset-after" if retry_after_ms.is_none() || name.eq_ignore_ascii_case("retry-after") => {
                if let Ok(secs) = value.parse::<f64>() {
                    retry_after_ms = Some((secs * 1000.0).ceil() as u64);
                }
            }
            "transfer-encoding" if value.to_ascii_lowercase().contains("chunked") => chunked = true,
            _ => {}
        }
    }
    if chunked {
        body = dechunk(&body);
    }
    let body = String::from_utf8_lossy(&body).into_owned();
    if status == 429 {
        if let Some(secs) = serde_json::from_str::<Value>(&body).ok().and_then(|v| v.get("retry_after").or_else(|| v.pointer("/parameters/retry_after")).and_then(Value::as_f64)) {
            retry_after_ms = Some((secs * 1000.0).ceil() as u64);
        }
    }
    Some(Reply { status, retry_after_ms, body })
}

fn dechunk(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(end) = data.windows(2).position(|w| w == b"\r\n") {
        let size_text = String::from_utf8_lossy(&data[..end]);
        let Ok(size) = usize::from_str_radix(size_text.split(';').next().unwrap_or("").trim(), 16) else { break };
        data = &data[end + 2..];
        if size == 0 || data.len() < size {
            out.extend_from_slice(&data[..size.min(data.len())]);
            break;
        }
        out.extend_from_slice(&data[..size]);
        data = data.get(size + 2..).unwrap_or(&[]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_proxy_comes_from_the_environment_and_no_proxy_is_respected() {
        let proxy = |host: &str, no: &str| proxy_for(host, Some("http://user:p%40ss@10.0.0.9:3128"), Some(no)).unwrap();
        let used = proxy("discord.com", "").unwrap();
        assert_eq!((used.host.as_str(), used.port, used.auth.as_deref()), ("10.0.0.9", 3128, Some("dXNlcjpwQHNz")));
        for (host, no) in [("ntfy.lan", "localhost, .lan"), ("ntfy.lan", "lan"), ("a.b.example.com", "*.example.com"), ("example.com", "example.com"), ("192.168.1.7", "192.168.0.0/16"), ("anything", "*")] {
            assert_eq!(proxy(host, no), None, "{host} with {no}");
        }
        for (host, no) in [("badexample.com", "example.com"), ("10.1.2.3", "192.168.0.0/16"), ("discord.com", ",,")] {
            assert!(proxy(host, no).is_some(), "{host} with {no}");
        }
        assert_eq!(proxy_for("x", None, None), Ok(None));
        assert_eq!(proxy_for("x", Some("proxy.lan:8080"), None).unwrap().unwrap().port, 8080);
        let error = proxy_for("x", Some("socks5://me:secret@proxy"), None).unwrap_err();
        assert!(error.contains("socks5") && !error.contains("secret"));
    }

    #[tokio::test]
    async fn a_proxy_is_asked_for_a_tunnel_before_anything_else_is_sent() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = tokio::spawn(async move {
            let mut asked = Vec::new();
            for answer in ["HTTP/1.1 200 Connection established\r\n\r\nTLS", "HTTP/1.1 407 Proxy Authentication Required\r\n\r\n", "HTTP/1.1 403 Forbidden\r\n\r\n"] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 1024];
                let n = socket.read(&mut buf).await.unwrap();
                asked.push(String::from_utf8_lossy(&buf[..n]).into_owned());
                socket.write_all(answer.as_bytes()).await.unwrap();
            }
            asked
        });
        let proxy = Proxy { host: "127.0.0.1".into(), port, auth: Some("dTpw".into()) };
        let mut tunnel = connect("discord.com", 443, Some(&proxy)).await.unwrap();
        let mut first = [0u8; 3];
        tunnel.read_exact(&mut first).await.unwrap();
        assert_eq!(&first, b"TLS", "nothing of the tunnel is swallowed");
        assert!(connect("discord.com", 443, Some(&proxy)).await.unwrap_err().contains("name and password"));
        assert!(connect("discord.com", 443, Some(&proxy)).await.unwrap_err().contains("HTTP 403"));
        let asked = seen.await.unwrap();
        assert_eq!(asked[0], "CONNECT discord.com:443 HTTP/1.1\r\nHost: discord.com:443\r\nProxy-Authorization: Basic dTpw\r\n\r\n");
    }
}
