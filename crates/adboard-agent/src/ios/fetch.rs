//! A small streaming HTTPS download to a file, with redirects and a progress callback.
//! Uses the TLS stack the agent already has (rustls + ring) so no HTTP client crate is added.
//!
//! What it fetches runs on this computer or on the phone, so it only asks the hosts in `HOSTS`, whatever a redirect says, and
//! compares the file with its recorded SHA-256 where there is one. The file has its final name only when all of that passed.

use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

/// Larger than any tool we fetch (the ffmpeg zip is ~100 MB).
pub const MAX_BYTES: u64 = 600 * 1024 * 1024;
const MAX_REDIRECTS: u8 = 6;
/// GitHub, and where it redirects its release files and raw files to.
const HOSTS: [&str; 4] = ["github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com", "raw.githubusercontent.com"];

/// What a download is held to.
#[derive(Debug, Default, Clone, Copy)]
pub struct Rules<'a> {
    /// The SHA-256 the file must have. None: its publisher replaces the file under the same address.
    pub sha256: Option<&'a str>,
    /// Tests only: any host, also over plain http.
    pub local: bool,
}

struct Target {
    tls: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse(url: &str, local: bool) -> Result<Target, String> {
    let (tls, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let (true, Some(r)) = (local, url.strip_prefix("http://")) {
        (false, r)
    } else {
        return Err("only https downloads are allowed".into());
    };
    let (authority, path) = match rest.split_once('/') {
        Some((a, p)) => (a, format!("/{p}")),
        None => (rest, "/".to_string()),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().map_err(|_| "bad port in the URL".to_string())?),
        None => (authority.to_string(), if tls { 443 } else { 80 }),
    };
    if !local && (port != 443 || !HOSTS.contains(&host.to_ascii_lowercase().as_str())) {
        return Err(format!("downloads from {authority} are not allowed"));
    }
    Ok(Target { tls, host, port, path })
}

/// Download `url` to `dest` (written as `dest.part`, then renamed). `progress(done, total)` is called as
/// bytes arrive. Returns the number of bytes written.
pub async fn download(
    url: &str,
    dest: &Path,
    rules: Rules<'_>,
    mut progress: impl FnMut(u64, Option<u64>) + Send,
) -> Result<u64, String> {
    let mut url = url.to_string();
    for _ in 0..=MAX_REDIRECTS {
        let target = parse(&url, rules.local)?;
        match fetch_once(&target, dest, rules.sha256, &mut progress).await? {
            Outcome::Done(n) => return Ok(n),
            Outcome::Redirect(next) => {
                url = if next.starts_with("http") {
                    next
                } else {
                    format!("{}://{}:{}{}", if target.tls { "https" } else { "http" }, target.host, target.port, next)
                };
            }
        }
    }
    Err("too many redirects".into())
}

enum Outcome {
    Done(u64),
    Redirect(String),
}

async fn fetch_once(
    t: &Target,
    dest: &Path,
    sha256: Option<&str>,
    progress: &mut (impl FnMut(u64, Option<u64>) + Send),
) -> Result<Outcome, String> {
    let tcp = tokio::time::timeout(Duration::from_secs(20), tokio::net::TcpStream::connect((t.host.as_str(), t.port)))
        .await
        .map_err(|_| format!("{} did not answer", t.host))?
        .map_err(|e| format!("cannot reach {}: {e}", t.host))?;
    if t.tls {
        let name = rustls::pki_types::ServerName::try_from(t.host.clone()).map_err(|_| format!("bad host name {}", t.host))?;
        let stream = tokio_rustls::TlsConnector::from(crate::notify::tls_config())
            .connect(name, tcp)
            .await
            .map_err(|e| format!("TLS with {} failed: {e}", t.host))?;
        exchange(stream, t, dest, sha256, progress).await
    } else {
        exchange(tcp, t, dest, sha256, progress).await
    }
}

async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    t: &Target,
    dest: &Path,
    sha256: Option<&str>,
    progress: &mut (impl FnMut(u64, Option<u64>) + Send),
) -> Result<Outcome, String> {
    let mut reader = BufReader::new(stream);
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: ADBoard/{}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
        t.path,
        t.host,
        env!("CARGO_PKG_VERSION")
    );
    reader.get_mut().write_all(req.as_bytes()).await.map_err(|e| format!("{}: {e}", t.host))?;

    let mut line = String::new();
    reader.read_line(&mut line).await.map_err(|e| format!("{}: {e}", t.host))?;
    let status: u16 = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or_else(|| format!("{} sent an unreadable answer", t.host))?;
    let (mut length, mut chunked, mut location) = (None::<u64>, false, None::<String>);
    loop {
        line.clear();
        if reader.read_line(&mut line).await.map_err(|e| format!("{}: {e}", t.host))? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            let value = value.trim();
            match name.trim().to_ascii_lowercase().as_str() {
                "content-length" => length = value.parse().ok(),
                "transfer-encoding" => chunked = value.to_ascii_lowercase().contains("chunked"),
                "location" => location = Some(value.to_string()),
                _ => {}
            }
        }
    }
    if matches!(status, 301 | 302 | 303 | 307 | 308) {
        return location.map(Outcome::Redirect).ok_or_else(|| format!("{} redirected without a location", t.host));
    }
    if status != 200 {
        return Err(format!("{} answered HTTP {status}", t.host));
    }
    if length.is_some_and(|n| n > MAX_BYTES) {
        return Err("the download is larger than allowed".into());
    }
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let part = dest.with_extension(format!("{}part", dest.extension().map(|e| format!("{}.", e.to_string_lossy())).unwrap_or_default()));
    let result = copy_body(&mut reader, &part, length, chunked, progress).await;
    match result {
        Ok((n, got)) => {
            let wrong = match (length, sha256) {
                (Some(expected), _) if n != expected => Some(format!("the download stopped at {n} of {expected} bytes")),
                (_, Some(want)) if !got.eq_ignore_ascii_case(want) => {
                    Some(format!("the download is not the file ADBoard expects (its SHA-256 is {got}, not {want}). It was deleted"))
                }
                _ => None,
            };
            if let Some(wrong) = wrong {
                let _ = std::fs::remove_file(&part);
                return Err(wrong);
            }
            std::fs::rename(&part, dest).map_err(|e| format!("cannot save {}: {e}", dest.display()))?;
            Ok(Outcome::Done(n))
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

/// Write the body to `part`. Returns its size and SHA-256 (hex).
async fn copy_body<R: AsyncBufReadExt + AsyncRead + Unpin>(
    reader: &mut R,
    part: &Path,
    length: Option<u64>,
    chunked: bool,
    progress: &mut (impl FnMut(u64, Option<u64>) + Send),
) -> Result<(u64, String), String> {
    let mut file = tokio::fs::File::create(part).await.map_err(|e| format!("cannot write {}: {e}", part.display()))?;
    let mut done = 0u64;
    let mut sum = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut take = |data: &[u8], done: &mut u64| -> Result<(), String> {
        *done += data.len() as u64;
        if *done > MAX_BYTES {
            return Err("the download is larger than allowed".into());
        }
        sum.update(data);
        Ok(())
    };
    if chunked {
        let mut size_line = String::new();
        loop {
            size_line.clear();
            reader.read_line(&mut size_line).await.map_err(|e| e.to_string())?;
            let size = usize::from_str_radix(size_line.split(';').next().unwrap_or("").trim(), 16).map_err(|_| "bad chunked download".to_string())?;
            if size == 0 {
                break;
            }
            let mut left = size;
            while left > 0 {
                let want = left.min(buf.len());
                let n = reader.read(&mut buf[..want]).await.map_err(|e| e.to_string())?;
                if n == 0 {
                    return Err("the download stopped early".into());
                }
                take(&buf[..n], &mut done)?;
                file.write_all(&buf[..n]).await.map_err(|e| e.to_string())?;
                left -= n;
                progress(done, None);
            }
            let mut crlf = [0u8; 2];
            reader.read_exact(&mut crlf).await.map_err(|e| e.to_string())?;
        }
    } else {
        loop {
            let n = match reader.read(&mut buf).await {
                Ok(n) => n,
                // TLS servers often close without close_notify once the body is complete.
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof && length.is_none_or(|l| l == done) => 0,
                Err(e) => return Err(e.to_string()),
            };
            if n == 0 {
                break;
            }
            take(&buf[..n], &mut done)?;
            file.write_all(&buf[..n]).await.map_err(|e| e.to_string())?;
            progress(done, length);
        }
    }
    file.flush().await.map_err(|e| e.to_string())?;
    // On the disk before it gets its final name: a power cut must not leave an empty file that looks complete.
    file.sync_all().await.map_err(|e| e.to_string())?;
    Ok((done, sum.finalize().iter().map(|b| format!("{b:02x}")).collect()))
}

