//! Fetch the latest Shizuku-Next release from GitHub, keep its APK in the Files area (`APKs/`), and
//! verify it before anything installs it (docs/phone-controls.md, "Auto-install Shizuku").
//!
//! Downloads go through `curl` (as `device_models` does), so `HTTPS_PROXY` and friends apply.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const RELEASE_API: &str = "https://api.github.com/repos/rushiranpise/Shizuku-Next/releases/latest";
const ASSET_URL_PREFIX: &str = "https://github.com/rushiranpise/Shizuku-Next/releases/download/";
const META_FILE: &str = "shizuku-next.json";
const MIN_APK_BYTES: u64 = 100 * 1024;
const MAX_APK_BYTES: u64 = 200 * 1024 * 1024;
const MAX_JSON_BYTES: u64 = 2 * 1024 * 1024;
/// GitHub allows 60 unauthenticated calls an hour: installing on many phones asks once.
const RECHECK_AFTER: Duration = Duration::from_secs(10 * 60);

/// What is cached in `APKs/`, and what was found out while looking.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CachedApk {
    pub tag: String,
    pub file: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    #[serde(flatten)]
    pub apk: CachedApk,
    /// False when this call downloaded it.
    pub cached: bool,
    /// Set when GitHub could not be asked and the cached copy is used instead.
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub digest: Option<String>,
    pub browser_download_url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LatestRelease {
    pub tag_name: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

pub fn apk_dir() -> PathBuf {
    crate::device_ops::files_root().join("APKs")
}

/// `shizuku-next.apk`, else `shizuku-v*-next.apk`. Never a debug build.
pub fn select_asset(assets: &[Asset]) -> Option<&Asset> {
    let release = |a: &&Asset| !a.name.to_ascii_lowercase().ends_with("-debug.apk");
    assets
        .iter()
        .filter(release)
        .find(|a| a.name == "shizuku-next.apk")
        .or_else(|| assets.iter().filter(release).find(|a| a.name.starts_with("shizuku-v") && a.name.ends_with("-next.apk")))
}

/// A tag is used in a file name, so only plain characters are accepted.
pub fn safe_tag(tag: &str) -> Option<&str> {
    let ok = !tag.is_empty()
        && tag.len() <= 64
        && !tag.starts_with('.')
        && !tag.contains("..")
        && tag.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    ok.then_some(tag)
}

fn sha256_of(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Size, ZIP header and (when GitHub gave one) SHA-256. Returns the file's SHA-256.
pub fn verify_apk(bytes: &[u8], expected_size: u64, digest: Option<&str>) -> Result<String, String> {
    let size = bytes.len() as u64;
    if size != expected_size {
        return Err(format!("the APK is {size} bytes; the release says {expected_size}"));
    }
    if !(MIN_APK_BYTES..=MAX_APK_BYTES).contains(&size) {
        return Err(format!("the APK size ({size} bytes) is not plausible"));
    }
    if !bytes.starts_with(b"PK\x03\x04") {
        return Err("the download is not an APK (no ZIP header)".into());
    }
    let actual = sha256_of(bytes);
    if let Some(want) = digest.and_then(|d| d.strip_prefix("sha256:")) {
        if !want.eq_ignore_ascii_case(&actual) {
            return Err("the APK's SHA-256 does not match the release".into());
        }
    }
    Ok(actual)
}

/// The cached APK, only if the file is still exactly what was saved.
pub fn read_cache(dir: &Path) -> Option<CachedApk> {
    let meta: CachedApk = serde_json::from_slice(&std::fs::read(dir.join(META_FILE)).ok()?).ok()?;
    let tag = safe_tag(&meta.tag)?;
    if meta.file != file_name(tag) {
        return None;
    }
    let bytes = std::fs::read(dir.join(&meta.file)).ok()?;
    (bytes.len() as u64 == meta.size && sha256_of(&bytes) == meta.sha256).then_some(meta)
}

fn file_name(tag: &str) -> String {
    format!("shizuku-next-{tag}.apk")
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    let done = std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, path));
    done.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot save {}: {e}", path.display())
    })
}

/// How a URL is fetched into a file: `(url, destination, largest size)`.
pub trait Fetch {
    fn fetch(&self, url: &str, dest: &Path, max: u64) -> impl std::future::Future<Output = Result<(), String>> + Send;
}

pub struct Curl;

fn http_error(code: &str) -> String {
    match code {
        "403" | "429" => format!("GitHub refused the request (HTTP {code}): usually the hourly rate limit, so try again later; a proxy or firewall can also cause it"),
        "404" => "GitHub has no such release or file (HTTP 404)".into(),
        other => format!("GitHub answered HTTP {other}"),
    }
}

impl Fetch for Curl {
    async fn fetch(&self, url: &str, dest: &Path, max: u64) -> Result<(), String> {
        let mut command = tokio::process::Command::new("curl");
        command
            .args(["--silent", "--show-error", "--location", "--proto", "=https", "--proto-redir", "=https"])
            .args(["--connect-timeout", "10", "--max-time", "180", "--max-filesize"])
            .arg(max.to_string())
            .args(["--header", "User-Agent: ADBoard", "--write-out", "%{http_code}", "--output"])
            .arg(dest)
            .arg(url)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000);
        let output = command.output().await.map_err(|e| format!("cannot run curl: {e}"))?;
        if !output.status.success() {
            return Err(format!("download failed: {}", String::from_utf8_lossy(&output.stderr).trim()));
        }
        let code = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if code != "200" {
            return Err(http_error(&code));
        }
        Ok(())
    }
}

async fn latest(fetch: &impl Fetch, scratch: &Path) -> Result<LatestRelease, String> {
    let path = scratch.join(format!("shizuku-release-{}.json", uuid::Uuid::new_v4()));
    let fetched = fetch.fetch(RELEASE_API, &path, MAX_JSON_BYTES).await;
    let bytes = std::fs::read(&path);
    let _ = std::fs::remove_file(&path);
    fetched?;
    let bytes = bytes.map_err(|e| format!("cannot read GitHub's answer: {e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("GitHub's answer is not a release: {e}"))
}

async fn download(fetch: &impl Fetch, dir: &Path, release: &LatestRelease) -> Result<(CachedApk, bool), String> {
    let tag = safe_tag(&release.tag_name).ok_or("the release tag has unexpected characters")?;
    let asset = select_asset(&release.assets).ok_or("the latest release has no release APK")?;
    if !asset.browser_download_url.starts_with(ASSET_URL_PREFIX) {
        return Err("the release points at an unexpected download address".into());
    }
    if asset.size > MAX_APK_BYTES {
        return Err("the release APK is larger than allowed".into());
    }
    if let Some(cached) = read_cache(dir) {
        let digest_matches = asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")).is_none_or(|d| d.eq_ignore_ascii_case(&cached.sha256));
        if cached.tag == tag && cached.size == asset.size && digest_matches {
            return Ok((cached, true));
        }
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    // Downloaded beside the target under another name: an interrupted download is never the APK.
    let part = dir.join(format!(".shizuku-next-{}.part", uuid::Uuid::new_v4()));
    let checked = async {
        fetch.fetch(&asset.browser_download_url, &part, MAX_APK_BYTES).await?;
        let bytes = std::fs::read(&part).map_err(|e| format!("cannot read the download: {e}"))?;
        let sha256 = verify_apk(&bytes, asset.size, asset.digest.as_deref())?;
        let meta = CachedApk { tag: tag.to_string(), file: file_name(tag), size: asset.size, sha256 };
        std::fs::rename(&part, dir.join(&meta.file)).map_err(|e| format!("cannot save the APK: {e}"))?;
        write_atomic(&dir.join(META_FILE), &serde_json::to_vec_pretty(&meta).map_err(|e| e.to_string())?)?;
        Ok::<_, String>(meta)
    }
    .await;
    let _ = std::fs::remove_file(&part);
    checked.map(|meta| (meta, false))
}

/// Ask GitHub and download when needed; fall back to a verified cached copy when GitHub cannot be asked.
pub async fn ensure_with(fetch: &impl Fetch, dir: &Path, scratch: &Path) -> Result<Release, String> {
    let fetched = async {
        let release = latest(fetch, scratch).await?;
        download(fetch, dir, &release).await
    }
    .await;
    match fetched {
        Ok((apk, cached)) => Ok(Release { apk, cached, warning: None }),
        Err(error) => match read_cache(dir) {
            Some(apk) => Ok(Release { apk, cached: true, warning: Some(format!("Could not check GitHub ({error}); using the cached copy.")) }),
            None => Err(error),
        },
    }
}

/// The verified APK and where it is. One download at a time.
pub async fn ensure() -> Result<(Release, PathBuf), String> {
    static LAST: tokio::sync::Mutex<Option<(Instant, Release)>> = tokio::sync::Mutex::const_new(None);
    let dir = apk_dir();
    let mut last = LAST.lock().await;
    let recent = last
        .as_ref()
        .filter(|(at, release)| at.elapsed() < RECHECK_AFTER && read_cache(&dir).as_ref() == Some(&release.apk))
        .map(|(_, release)| Release { cached: true, ..release.clone() });
    let release = match recent {
        Some(release) => release,
        None => {
            let release = ensure_with(&Curl, &dir, &crate::paths::app_temp_dir()).await?;
            if release.warning.is_none() {
                *last = Some((Instant::now(), release.clone()));
            }
            release
        }
    };
    let path = dir.join(&release.apk.file);
    Ok((release, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn asset(name: &str) -> Asset {
        Asset { name: name.into(), size: 1, digest: None, browser_download_url: format!("{ASSET_URL_PREFIX}v1/{name}") }
    }

    fn apk() -> Vec<u8> {
        let mut bytes = b"PK\x03\x04".to_vec();
        bytes.resize(MIN_APK_BYTES as usize + 7, 3);
        bytes
    }

    struct Fake {
        apk: Vec<u8>,
        digest: String,
        offline: bool,
        downloads: AtomicUsize,
    }

    impl Fetch for Fake {
        async fn fetch(&self, url: &str, dest: &Path, _max: u64) -> Result<(), String> {
            if self.offline {
                return Err("offline".into());
            }
            let body = if url == RELEASE_API {
                serde_json::to_vec(&serde_json::json!({ "tag_name": "v1.0-next", "assets": [
                    { "name": "shizuku-next.apk", "size": self.apk.len(), "digest": self.digest,
                      "browser_download_url": format!("{ASSET_URL_PREFIX}v1.0-next/shizuku-next.apk") }
                ]}))
                .unwrap()
            } else {
                self.downloads.fetch_add(1, Ordering::SeqCst);
                self.apk.clone()
            };
            std::fs::write(dest, body).map_err(|e| e.to_string())
        }
    }

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("adboard-shizuku-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_release_apk_is_chosen_and_debug_builds_never_are() {
        let all = [asset("shizuku-v14-next-debug.apk"), asset("shizuku-v14-next.apk"), asset("shizuku-next.apk")];
        assert_eq!(select_asset(&all).unwrap().name, "shizuku-next.apk");
        assert_eq!(select_asset(&all[..2]).unwrap().name, "shizuku-v14-next.apk");
        assert!(select_asset(&all[..1]).is_none());
        assert!(select_asset(&[asset("other.apk")]).is_none());
        for bad in ["", "../x", "a/b", "a\\b", ".hidden", "v1..2"] {
            assert!(safe_tag(bad).is_none(), "{bad}");
        }
        assert_eq!(safe_tag("v14.0.47-next"), Some("v14.0.47-next"));
    }

    #[tokio::test]
    async fn a_good_download_is_cached_once_and_used_offline() {
        let (dir, scratch) = (temp(), temp());
        let mut fake = Fake { digest: format!("sha256:{}", sha256_of(&apk())), apk: apk(), offline: false, downloads: AtomicUsize::new(0) };
        let first = ensure_with(&fake, &dir, &scratch).await.unwrap();
        assert!(!first.cached && dir.join("shizuku-next-v1.0-next.apk").is_file());
        assert!(ensure_with(&fake, &dir, &scratch).await.unwrap().cached);
        assert_eq!(fake.downloads.load(Ordering::SeqCst), 1);
        fake.offline = true;
        assert!(ensure_with(&fake, &dir, &scratch).await.unwrap().warning.is_some());
        // A damaged cache is not used.
        std::fs::write(dir.join("shizuku-next-v1.0-next.apk"), b"junk").unwrap();
        assert!(ensure_with(&fake, &dir, &scratch).await.is_err());
    }

    #[tokio::test]
    async fn a_wrong_checksum_saves_nothing() {
        let (dir, scratch) = (temp(), temp());
        let fake = Fake { digest: format!("sha256:{}", "0".repeat(64)), apk: apk(), offline: false, downloads: AtomicUsize::new(0) };
        assert!(ensure_with(&fake, &dir, &scratch).await.unwrap_err().contains("SHA-256"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    }
}
