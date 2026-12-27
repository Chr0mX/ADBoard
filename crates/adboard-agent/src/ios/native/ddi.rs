//! The Developer Disk Image (DDI) cryptex for the native backend.
//!
//! Newer iPhones (the iPhone 18 series included) can only take the *Cryptex* variant of the DDI, which is
//! installed through `cryptexd` over the CoreDevice tunnel, personalised by Apple's signing server (TSS).
//! The signed Xcode payloads are published, with fixed file names, by
//! <https://github.com/doronz88/DeveloperDiskImage> (MIT): `PersonalizedImages/Xcode_iOS_DDI_Cryptex/`.
//! This module downloads those five files once into the tools folder and hands them to `idevice`'s
//! `cryptexd::install_ddi`. Nothing is installed when the phone already has the DDI.

use idevice::{
    cryptexd::{install_ddi, installed_ddi, Cryptex1Assets},
    rsd::RsdHandshake,
    tcp::handle::AdapterHandle,
};
use std::path::{Path, PathBuf};

/// Where the five files are (fixed names, whatever Xcode build they came from).
pub const BASE_URL: &str =
    "https://raw.githubusercontent.com/doronz88/DeveloperDiskImage/main/PersonalizedImages/Xcode_iOS_DDI_Cryptex";

pub const FILES: [&str; 5] = [
    "BuildManifest.plist",
    "Image.dmg",
    "Image.dmg.trustcache",
    "Image.dmg.cryptex_info",
    "Image.dmg.root_hash",
];

/// `<tools>/ddi/cryptex`
pub fn cache_dir(tools: &Path) -> PathBuf {
    tools.join("ddi").join("cryptex")
}

/// Are all five files already there (and not empty)?
pub fn cached(dir: &Path) -> bool {
    FILES
        .iter()
        .all(|f| std::fs::metadata(dir.join(f)).is_ok_and(|m| m.is_file() && m.len() > 0))
}

/// Download whatever is missing. `progress` gets a short text for each file.
pub async fn fetch_assets(
    dir: &Path,
    base_url: &str,
    allow_http: bool,
    progress: &(dyn Fn(String) + Send + Sync),
) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    // Two phones can need it at the same time: the second waits, and then finds the files.
    static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _turn = ONE_AT_A_TIME.lock().await;
    for name in FILES {
        let dest = dir.join(name);
        if std::fs::metadata(&dest).is_ok_and(|m| m.len() > 0) {
            continue;
        }
        progress(format!("Downloading the Developer Disk Image: {name}"));
        let url = format!("{}/{name}", base_url.trim_end_matches('/'));
        // No recorded sums: the repository replaces these files with each Xcode. Apple's signature is what counts, and the
        // phone checks it before it takes the image.
        let rules = super::super::fetch::Rules { local: allow_http, sha256: None };
        super::super::fetch::download(&url, &dest, rules, |_, _| {})
            .await
            .map_err(|e| {
                format!("cannot download {name} from the DeveloperDiskImage repository: {e}")
            })?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The phone already had it.
    AlreadyInstalled(String),
    Installed(String),
}

/// Make sure the phone has the DDI cryptex: ask `cryptexd`, and if it is not installed, fetch the payloads and
/// install them. Errors are readable; the caller decides whether they are fatal.
pub async fn ensure_installed(
    adapter: &mut AdapterHandle,
    handshake: &mut RsdHandshake,
    tools: &Path,
    progress: &(dyn Fn(String) + Send + Sync),
) -> Result<Outcome, String> {
    if let Some(found) = installed_ddi(adapter, handshake)
        .await
        .map_err(|e| format!("cannot ask the phone which Developer Disk Image it has: {e:?}"))?
    {
        return Ok(Outcome::AlreadyInstalled(found.version));
    }
    let dir = cache_dir(tools);
    fetch_assets(&dir, BASE_URL, false, progress).await?;
    progress("Installing the Developer Disk Image (Apple signs it for this iPhone)".into());
    let assets = Cryptex1Assets::load(&dir).await.map_err(|e| format!("the downloaded Developer Disk Image is not usable (delete {} to download it again): {e:?}", dir.display()))?;
    let installed = install_ddi(adapter, handshake, &assets)
        .await
        .map_err(|e| format!("the Developer Disk Image could not be installed: {e:?}"))?;
    Ok(Outcome::Installed(installed.version))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("adboard-ddi-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Serves `/<anything>/<file>` with the file's name as its content; records what was asked for.
    async fn serve() -> (u16, Arc<Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    return;
                };
                let log = log.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).to_string();
                    let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                    log.lock().unwrap().push(path.clone());
                    let name = path.rsplit('/').next().unwrap_or("").to_string();
                    let body = format!("content of {name}");
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
                });
            }
        });
        (port, seen)
    }

    #[test]
    fn the_five_payloads_are_the_repositorys_fixed_cryptex_names() {
        assert!(
            BASE_URL.starts_with("https://raw.githubusercontent.com/doronz88/DeveloperDiskImage/")
        );
        assert!(BASE_URL.ends_with("/PersonalizedImages/Xcode_iOS_DDI_Cryptex"));
        assert_eq!(
            FILES,
            [
                "BuildManifest.plist",
                "Image.dmg",
                "Image.dmg.trustcache",
                "Image.dmg.cryptex_info",
                "Image.dmg.root_hash"
            ]
        );
        assert_eq!(
            cache_dir(Path::new("T")),
            Path::new("T").join("ddi").join("cryptex")
        );
    }

    #[tokio::test]
    async fn the_payloads_are_downloaded_once_and_reused() {
        let (port, seen) = serve().await;
        let dir = temp();
        let base = format!("http://127.0.0.1:{port}/repo/Xcode_iOS_DDI_Cryptex");
        assert!(!cached(&dir));
        let notes = Mutex::new(Vec::new());
        fetch_assets(&dir, &base, true, &|t| notes.lock().unwrap().push(t))
            .await
            .unwrap();
        assert!(cached(&dir));
        assert_eq!(
            std::fs::read_to_string(dir.join("Image.dmg")).unwrap(),
            "content of Image.dmg"
        );
        assert_eq!(seen.lock().unwrap().len(), 5);
        assert!(notes
            .lock()
            .unwrap()
            .iter()
            .any(|n| n.contains("Image.dmg.root_hash")));
        // A second run asks for nothing.
        fetch_assets(&dir, &base, true, &|_| {}).await.unwrap();
        assert_eq!(seen.lock().unwrap().len(), 5);
        // A missing or empty file is fetched again.
        std::fs::write(dir.join("Image.dmg.trustcache"), b"").unwrap();
        assert!(!cached(&dir));
        fetch_assets(&dir, &base, true, &|_| {}).await.unwrap();
        assert_eq!(seen.lock().unwrap().len(), 6);
        assert!(cached(&dir));
    }

    #[tokio::test]
    async fn a_download_failure_names_the_file_and_the_repository() {
        let dir = temp();
        // Nothing listens on this port.
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        let err = fetch_assets(&dir, &format!("http://127.0.0.1:{port}/x"), true, &|_| {})
            .await
            .unwrap_err();
        assert!(
            err.contains("BuildManifest.plist") && err.contains("DeveloperDiskImage repository"),
            "{err}"
        );
        // Plain http is refused for the real download.
        let err = fetch_assets(&dir, "http://example.com/x", false, &|_| {})
            .await
            .unwrap_err();
        assert!(err.contains("https"), "{err}");
    }
}
