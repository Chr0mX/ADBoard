//! Resolve vendored ADB / scrcpy binaries under the project tree.
//!
//! Layout (populated by `make fetch-deps` / `scripts/fetch-deps.*`):
//! - Linux: `tools/linux/adb/adb`, `tools/linux/scrcpy/scrcpy` (+ `scrcpy-server`)
//! - Windows pack: `dist/windows/vendor/adb/adb.exe`, `dist/windows/vendor/scrcpy/scrcpy.exe`
//! - OCR models (text steps): `tools/ocr/`, `dist/windows/vendor/ocr/`
//!
//! Also checks next to the running executable (for a copied `dist/windows/` folder).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn project_roots() -> &'static [PathBuf] {
    static ROOTS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    ROOTS.get_or_init(|| {
        let mut roots = Vec::new();
        if let Ok(cwd) = std::env::current_dir() {
            push_unique(&mut roots, cwd.clone());
            if let Some(r) = find_repo_root(&cwd) {
                push_unique(&mut roots, r);
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                push_unique(&mut roots, dir.to_path_buf());
                // ADBoard.exe lives in dist/windows/ — repo root is two up.
                if let Some(grand) = dir.parent().and_then(|p| p.parent()) {
                    push_unique(&mut roots, grand.to_path_buf());
                }
                if let Some(r) = find_repo_root(dir) {
                    push_unique(&mut roots, r);
                }
            }
        }
        roots
    })
}

/// Working folder for staged APKs, file pushes/pulls and upload chunks:
/// `ADBOARD_TEMP`, else `temp/` in the ADBoard data folder. Falls back to the
/// OS temp dir if it can't be created.
pub fn app_temp_dir() -> PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let preferred = crate::env::var("TEMP")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(crate::data_dir::temp_dir);
        match std::fs::create_dir_all(&preferred) {
            Ok(()) => preferred,
            Err(error) => {
                tracing::warn!(path = %preferred.display(), %error, "cannot create temp folder; using the system temp dir");
                std::env::temp_dir()
            }
        }
    })
    .clone()
}

fn push_unique(roots: &mut Vec<PathBuf>, path: PathBuf) {
    if !roots.iter().any(|r| r == &path) {
        roots.push(path);
    }
}

pub(crate) fn find_repo_root(start: &Path) -> Option<PathBuf> {
    let mut cur = start.to_path_buf();
    loop {
        if cur.join("Cargo.toml").is_file()
            && (cur.join("scripts/fetch-deps.sh").is_file()
                || cur.join("tools/linux").is_dir()
                || cur.join("dist/windows").is_dir())
        {
            return Some(cur);
        }
        if !cur.pop() {
            return None;
        }
    }
}

fn first_existing(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| p.is_file()).cloned()
}

/// Vendored `adb` / `adb.exe` (after env override is handled by caller).
pub fn vendored_adb() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for root in project_roots() {
        candidates.push(root.join("tools/linux/adb/adb"));
        candidates.push(root.join("dist/windows/vendor/adb/adb.exe"));
        // Running from dist/windows/
        candidates.push(root.join("vendor/adb/adb.exe"));
        candidates.push(root.join("adb.exe"));
        candidates.push(root.join("adb"));
    }
    first_existing(&candidates)
}

/// Vendored `scrcpy` / `scrcpy.exe`.
pub fn vendored_scrcpy() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for root in project_roots() {
        candidates.push(root.join("tools/linux/scrcpy/scrcpy"));
        candidates.push(root.join("dist/windows/vendor/scrcpy/scrcpy.exe"));
        candidates.push(root.join("vendor/scrcpy/scrcpy.exe"));
        candidates.push(root.join("scrcpy.exe"));
        candidates.push(root.join("scrcpy"));
    }
    first_existing(&candidates)
}

/// Folder with the iPhone helper tools (ffmpeg, the pymobiledevice3 install, the WebDriverAgent
/// `.ipa`): `ADBOARD_IOS_TOOLS`, else an existing `tools/ios` / `vendor/ios` next to the pack or repo,
/// else `tools/ios` in the ADBoard data folder, which is writable when the pack sits in a read-only place.
/// The folder may not exist yet: "Download tools" creates it.
pub fn ios_tools_dir() -> PathBuf {
    if let Some(dir) = crate::env::var("IOS_TOOLS").ok().filter(|v| !v.trim().is_empty()) {
        return PathBuf::from(dir);
    }
    for root in project_roots() {
        for sub in ["tools/ios", "dist/windows/vendor/ios", "vendor/ios"] {
            let dir = root.join(sub);
            if dir.is_dir() {
                return dir;
            }
        }
    }
    crate::data_dir::path("tools/ios")
}

/// Folder with the OCR models (`text-detection.rten` + `text-recognition.rten`).
pub fn vendored_ocr_models() -> Option<PathBuf> {
    let mut dirs = Vec::new();
    for root in project_roots() {
        dirs.push(root.join("tools/ocr"));
        dirs.push(root.join("dist/windows/vendor/ocr"));
        dirs.push(root.join("vendor/ocr"));
    }
    dirs.into_iter().find(|d| d.join(crate::ocr::DETECTION_MODEL).is_file() && d.join(crate::ocr::RECOGNITION_MODEL).is_file())
}

/// Vendored scrcpy-server jar/blob.
pub fn vendored_scrcpy_server() -> Option<PathBuf> {
    let mut dirs = Vec::new();
    for root in project_roots() {
        dirs.push(root.join("tools/linux/scrcpy"));
        dirs.push(root.join("dist/windows/vendor/scrcpy"));
        dirs.push(root.join("vendor/scrcpy"));
        dirs.push(root.clone());
    }
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        for name in ["scrcpy-server", "scrcpy-server.jar"] {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with("scrcpy-server") && entry.path().is_file() {
                    return Some(entry.path());
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vendored_lookups_do_not_panic() {
        let _ = vendored_adb();
        let _ = vendored_scrcpy();
        let _ = vendored_scrcpy_server();
        let _ = vendored_ocr_models();
    }
}

/// A file in the ADBoard temp folder that is deleted when this value is
/// dropped, however the request ends: success, an error, an early return or a
/// client that disconnected. Uploads, pulls and installs use it so no partial
/// APK or download is left behind.
pub struct TempFile {
    path: PathBuf,
}

impl TempFile {
    /// `<temp>/<prefix>-<random><suffix>`. The file is not created.
    pub fn new(prefix: &str, suffix: &str) -> Self {
        Self {
            path: app_temp_dir().join(format!("{prefix}-{}{suffix}", uuid::Uuid::new_v4())),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod temp_file_tests {
    use super::*;

    #[test]
    fn the_file_goes_away_with_its_guard() {
        let guard = TempFile::new("adboard-test", ".bin");
        std::fs::write(guard.path(), b"data").unwrap();
        let path = guard.path().to_path_buf();
        assert!(path.exists());
        drop(guard);
        assert!(!path.exists());
        // A guard whose file was never written drops quietly too.
        drop(TempFile::new("adboard-test", ".bin"));
    }
}
