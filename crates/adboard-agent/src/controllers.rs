//! Saved ADBoard controllers (Settings, "Controllers"): `config/controllers.json`, readable by this computer only.
//! A controller's token is kept here to sign in to it and is never sent back to a browser or written to a log.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MAX_ENTRIES: usize = 32;
const MAX_REPLY: u64 = 1024 * 1024;
const DEFAULT_TIMEOUT: u64 = 8;
/// A library can be some megabytes.
const CALL_TIMEOUT: u64 = 30;

fn yes() -> bool {
    true
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub url: String,
    pub token: String,
    pub enabled: bool,
    pub tls_verify: bool,
    pub timeout_secs: u64,
    pub notes: String,
    pub tags: Vec<String>,
}

// No `Debug`: a token must not reach a log through a `{:?}`.

/// What a browser sees.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub id: String,
    pub name: String,
    pub url: String,
    pub has_token: bool,
    pub enabled: bool,
    pub tls_verify: bool,
    pub timeout_secs: u64,
    pub notes: String,
    pub tags: Vec<String>,
}

impl Entry {
    pub fn view(&self) -> View {
        View {
            id: self.id.clone(),
            name: self.name.clone(),
            url: self.url.clone(),
            has_token: !self.token.is_empty(),
            enabled: self.enabled,
            tls_verify: self.tls_verify,
            timeout_secs: self.timeout_secs,
            notes: self.notes.clone(),
            tags: self.tags.clone(),
        }
    }
}

/// A new or changed entry. An absent field keeps what is saved; `token: ""` removes the token.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Input {
    pub name: Option<String>,
    pub url: Option<String>,
    pub token: Option<String>,
    pub enabled: Option<bool>,
    pub tls_verify: Option<bool>,
    pub timeout_secs: Option<u64>,
    pub notes: Option<String>,
    pub tags: Option<Vec<String>>,
}

/// http(s), a host, no user name, query or fragment; trailing slashes dropped. A sub-path (a reverse proxy) is kept.
pub fn clean_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.len() > 500 {
        return Err("The address is too long.".into());
    }
    let url = url::Url::parse(raw).map_err(|_| "Enter a full address, such as https://adboard.example.com.".to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("The address must start with http:// or https://.".into());
    }
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        return Err("The address must not contain a user name, password, query or #.".into());
    }
    let host = url.host_str().ok_or("The address has no host.")?;
    let bad = match host.trim_matches(|c| c == '[' || c == ']').parse::<std::net::IpAddr>() {
        Ok(ip) => match ip.to_canonical() {
            std::net::IpAddr::V4(v4) => v4.is_link_local() || v4.is_unspecified() || v4.is_broadcast() || v4.is_multicast(),
            std::net::IpAddr::V6(v6) => v6.is_unspecified() || v6.is_multicast() || (v6.segments()[0] & 0xffc0) == 0xfe80,
        },
        Err(_) => host.eq_ignore_ascii_case("metadata.google.internal"),
    };
    if bad {
        return Err("That address cannot be used.".into());
    }
    Ok(url.as_str().trim_end_matches('/').to_string())
}

/// The agent socket of a controller at `base` (already cleaned).
pub fn ws_url(base: &str) -> String {
    let rest = base.strip_prefix("https://").map(|r| format!("wss://{r}"));
    let rest = rest.or_else(|| base.strip_prefix("http://").map(|r| format!("ws://{r}")));
    format!("{}/ws/agent", rest.unwrap_or_else(|| base.to_string()))
}

fn origin(url: &str) -> Option<String> {
    url::Url::parse(url).ok().map(|u| u.origin().ascii_serialization())
}

fn apply(entry: &mut Entry, input: Input) -> Result<(), String> {
    if let Some(name) = input.name {
        entry.name = name.trim().chars().take(80).collect();
    }
    if let Some(url) = input.url {
        let url = clean_url(&url)?;
        // A token saved for one server is not sent to another because the address was edited.
        if input.token.is_none() && origin(&url) != origin(&entry.url) {
            entry.token.clear();
        }
        entry.url = url;
    }
    if let Some(token) = input.token {
        let token = token.trim();
        if token.len() > 512 || !token.chars().all(|c| c.is_ascii_graphic()) {
            return Err("The token must be plain characters without spaces.".into());
        }
        entry.token = token.to_string();
    }
    entry.enabled = input.enabled.unwrap_or(entry.enabled);
    entry.tls_verify = input.tls_verify.unwrap_or(entry.tls_verify);
    if let Some(secs) = input.timeout_secs {
        entry.timeout_secs = secs.clamp(2, 60);
    }
    if let Some(notes) = input.notes {
        entry.notes = notes.chars().take(500).collect();
    }
    if let Some(tags) = input.tags {
        entry.tags = tags.iter().map(|t| t.trim().chars().take(32).collect::<String>()).filter(|t| !t.is_empty()).take(12).collect();
    }
    if entry.name.is_empty() {
        return Err("Give the controller a name.".into());
    }
    if entry.url.is_empty() {
        return Err("Give the controller's address.".into());
    }
    Ok(())
}

pub struct Store {
    file: Option<PathBuf>,
    entries: Mutex<Vec<Entry>>,
}

impl Store {
    /// `file: None` keeps the list in memory (tests).
    pub fn load(file: Option<PathBuf>) -> Self {
        let entries = file
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<Vec<Entry>>(&bytes).ok())
            .unwrap_or_default();
        Store { file, entries: Mutex::new(entries) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Entry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn list(&self) -> Vec<Entry> {
        self.lock().clone()
    }

    pub fn get(&self, id: &str) -> Option<Entry> {
        self.lock().iter().find(|e| e.id == id).cloned()
    }

    fn change<T>(&self, f: impl FnOnce(&mut Vec<Entry>) -> Result<T, String>) -> Result<T, String> {
        let mut entries = self.lock();
        let mut next = entries.clone();
        let out = f(&mut next)?;
        if let Some(path) = &self.file {
            crate::access_settings::save(path, &next).map_err(|e| format!("cannot save the controllers: {e}"))?;
        }
        *entries = next;
        Ok(out)
    }

    pub fn add(&self, input: Input) -> Result<View, String> {
        self.change(|entries| {
            if entries.len() >= MAX_ENTRIES {
                return Err(format!("No more than {MAX_ENTRIES} controllers."));
            }
            let mut entry = Entry { id: uuid::Uuid::new_v4().simple().to_string(), enabled: yes(), tls_verify: yes(), timeout_secs: DEFAULT_TIMEOUT, ..Entry::default() };
            apply(&mut entry, input)?;
            entries.push(entry);
            Ok(entries[entries.len() - 1].view())
        })
    }

    pub fn update(&self, id: &str, input: Input) -> Result<Option<View>, String> {
        self.change(|entries| {
            let Some(entry) = entries.iter_mut().find(|e| e.id == id) else { return Ok(None) };
            apply(entry, input)?;
            Ok(Some(entry.view()))
        })
    }

    pub fn remove(&self, id: &str) -> Result<bool, String> {
        self.change(|entries| {
            let before = entries.len();
            entries.retain(|e| e.id != id);
            Ok(entries.len() != before)
        })
    }
}

/* ------------------------------ test connection ------------------------------ */

mod no_verify {
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::{DigitallySignedStruct, SignatureScheme};

    /// Only for an entry whose "Verify TLS certificate" the person switched off (a self-signed LAN proxy).
    #[derive(Debug)]
    pub struct AcceptAny(pub std::sync::Arc<rustls::crypto::CryptoProvider>);

    impl ServerCertVerifier for AcceptAny {
        fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
            Ok(ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
        }
        fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
        }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.0.signature_verification_algorithms.supported_schemes()
        }
    }
}

pub fn tls(verify: bool) -> Arc<rustls::ClientConfig> {
    if verify {
        return crate::notify::tls_config();
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .expect("TLS versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(no_verify::AcceptAny(provider)))
        .with_no_client_auth();
    Arc::new(config)
}

async fn get(base: &str, path: &str, token: Option<&str>, verify: bool) -> Result<crate::notify::Reply, String> {
    send(base, "GET", path, token, verify, None, MAX_REPLY).await
}

/// One request with the entry's own token, for the libraries of two controllers. Not sent when the token would cross
/// the internet unencrypted.
pub async fn call(entry: &Entry, method: &str, path: &str, body: Option<&str>, max_reply: u64) -> Result<crate::notify::Reply, String> {
    crate::mesh::check_mesh_transport(&entry.url)?;
    let limit = Duration::from_secs(entry.timeout_secs.max(CALL_TIMEOUT));
    let request = send(&entry.url, method, path, Some(&entry.token), entry.tls_verify, body, max_reply);
    tokio::time::timeout(limit, request).await.unwrap_or_else(|_| Err(format!("{} did not answer within {} s.", entry.name, limit.as_secs())))
}

/// Redirects are not followed, so a token never travels anywhere but the saved address.
async fn send(base: &str, method: &str, path: &str, token: Option<&str>, verify: bool, body: Option<&str>, max_reply: u64) -> Result<crate::notify::Reply, String> {
    let url = url::Url::parse(&format!("{base}{path}")).map_err(|e| e.to_string())?;
    let host = url.host_str().ok_or("the address has no host")?.to_string();
    let port = url.port_or_known_default().ok_or("the address has no port")?;
    let authority = match url.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.clone(),
    };
    let bare = host.trim_matches(|c| c == '[' || c == ']').to_string();
    let tcp = tokio::net::TcpStream::connect((bare.as_str(), port)).await.map_err(|e| format!("cannot reach {host}: {e}"))?;
    let mut request = format!(
        "{method} {} HTTP/1.1\r\nHost: {authority}\r\nUser-Agent: ADBoard/{}\r\nAccept: application/json\r\nConnection: close\r\n",
        url.path(),
        env!("CARGO_PKG_VERSION")
    );
    if let Some(token) = token {
        request.push_str(&format!("x-adboard-token: {token}\r\nAuthorization: Bearer {token}\r\n"));
    }
    if let Some(body) = body {
        request.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", body.len()));
    }
    request.push_str("\r\n");
    request.push_str(body.unwrap_or_default());

    async fn exchange<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(mut stream: S, request: &str, max_reply: u64) -> Result<Vec<u8>, String> {
        stream.write_all(request.as_bytes()).await.map_err(|e| e.to_string())?;
        let mut raw = Vec::new();
        match (&mut stream).take(max_reply).read_to_end(&mut raw).await {
            // TLS servers often close without close_notify once the reply is complete.
            Err(e) if raw.is_empty() || e.kind() != std::io::ErrorKind::UnexpectedEof => Err(e.to_string()),
            _ => Ok(raw),
        }
    }

    let raw = if url.scheme() == "https" {
        let name = rustls::pki_types::ServerName::try_from(bare.clone()).map_err(|_| format!("bad host name {host}"))?;
        let stream = tokio_rustls::TlsConnector::from(tls(verify)).connect(name, tcp).await.map_err(|e| format!("TLS with {host} failed: {e}"))?;
        exchange(stream, &request, max_reply).await?
    } else {
        exchange(tcp, &request, max_reply).await?
    };
    crate::notify::parse_reply(&raw).ok_or_else(|| format!("{host} sent an unreadable answer"))
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    pub reachable: bool,
    pub latency_ms: Option<u64>,
    pub mode: Option<String>,
    pub version: Option<String>,
    pub protocol: Option<u64>,
    /// `yes`, `no`, or `unknown` (an older ADBoard that does not say).
    pub compatible: String,
    /// `ok`, `rejected`, `none` (no token saved) or `notSent` (it would cross the internet unencrypted).
    pub auth: String,
    pub error: Option<String>,
}

async fn probe_inner(entry: &Entry) -> Probe {
    let mut out = Probe { compatible: "unknown".into(), auth: "none".into(), ..Probe::default() };
    let started = Instant::now();
    let health = match get(&entry.url, "/api/health", None, entry.tls_verify).await {
        Ok(reply) => reply,
        Err(error) => {
            out.error = Some(error);
            return out;
        }
    };
    out.latency_ms = Some(started.elapsed().as_millis() as u64);
    let body: Value = serde_json::from_str(&health.body).unwrap_or(Value::Null);
    if health.status != 200 || body.get("agent").and_then(Value::as_str) != Some("adboard-agent") {
        out.error = Some(format!("The server answered HTTP {}, not ADBoard's health check.", health.status));
        return out;
    }
    out.reachable = true;
    out.mode = body.get("role").and_then(Value::as_str).map(str::to_string);
    out.version = body.get("version").and_then(Value::as_str).map(str::to_string);
    out.protocol = body.get("protocol").and_then(Value::as_u64);
    if let Some(protocol) = out.protocol {
        out.compatible = if protocol == u64::from(adboard_protocol::PROTOCOL_VERSION) { "yes" } else { "no" }.into();
    }
    if !entry.token.is_empty() {
        out.auth = match crate::mesh::check_mesh_transport(&entry.url) {
            Err(_) => "notSent".into(),
            Ok(()) => match get(&entry.url, "/api/hosts", Some(&entry.token), entry.tls_verify).await {
                Ok(reply) if reply.status == 200 => "ok".into(),
                _ => "rejected".into(),
            },
        };
    }
    out
}

/// Reachability, latency, mode, version and whether the token is accepted. Bounded by the entry's timeout.
pub async fn probe(entry: &Entry) -> Probe {
    let limit = Duration::from_secs(if entry.timeout_secs == 0 { DEFAULT_TIMEOUT } else { entry.timeout_secs });
    tokio::time::timeout(limit, probe_inner(entry)).await.unwrap_or_else(|_| Probe {
        compatible: "unknown".into(),
        auth: "none".into(),
        error: Some(format!("No answer within {} s.", limit.as_secs())),
        ..Probe::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str, url: &str, token: Option<&str>) -> Input {
        Input { name: Some(name.into()), url: Some(url.into()), token: token.map(str::to_string), ..Input::default() }
    }

    #[test]
    fn addresses_are_cleaned_and_bad_ones_refused() {
        assert_eq!(clean_url(" https://a.example.com/adboard// ").unwrap(), "https://a.example.com/adboard");
        assert_eq!(clean_url("http://192.168.1.5:3848/").unwrap(), "http://192.168.1.5:3848");
        for bad in ["ftp://x", "a.example.com", "http://u:p@x", "http://x/?a=1", "http://169.254.169.254", "file:///etc/passwd", "http://x/#y"] {
            assert!(clean_url(bad).is_err(), "{bad}");
        }
        assert_eq!(ws_url("https://a.example.com/adboard"), "wss://a.example.com/adboard/ws/agent");
    }

    #[test]
    fn a_token_is_never_shown_and_does_not_follow_a_new_server() {
        let file = std::env::temp_dir().join(format!("adboard-controllers-{}.json", uuid::Uuid::new_v4()));
        let store = Store::load(Some(file.clone()));
        let added = store.add(input("Desk", "http://10.0.0.2:3848", Some("s3cret"))).unwrap();
        assert!(added.has_token && !serde_json::to_string(&added).unwrap().contains("s3cret"));
        // Same server, new path: kept. Another server: dropped.
        store.update(&added.id, Input { url: Some("http://10.0.0.2:3848/x".into()), ..Input::default() }).unwrap();
        assert_eq!(Store::load(Some(file.clone())).get(&added.id).unwrap().token, "s3cret");
        store.update(&added.id, Input { url: Some("http://10.0.0.3:3848".into()), ..Input::default() }).unwrap();
        assert_eq!(store.get(&added.id).unwrap().token, "");
        assert!(store.remove(&added.id).unwrap() && store.list().is_empty());
        let _ = std::fs::remove_file(file);
    }

    #[tokio::test]
    async fn an_unreachable_controller_is_reported_not_fatal() {
        let entry = Entry { url: "http://127.0.0.1:1".into(), timeout_secs: 2, ..Entry::default() };
        let probe = probe(&entry).await;
        assert!(!probe.reachable && probe.error.is_some());
    }
}
