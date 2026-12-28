//! Names and files of the pictures a screenshot step keeps: `Screenshots/<serial>/<subfolder>/<name>.png` in the Files
//! folder.
//!
//! A name can hold what an app showed (`{var}`), so everything filled in is made safe first: no value can add a folder,
//! leave the phone's own one, or be a name Windows refuses. The phone's serial stays the second folder, because that is
//! how the API knows whose picture a file is (`api::guard`).

use super::schema::{DEFAULT_TAG, MAX_SUBFOLDERS};
use crate::ocr::substitute;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

/// One value filled into a name, one folder, and the whole name, in bytes.
const MAX_VALUE: usize = 60;
const MAX_FOLDER: usize = 64;
const MAX_STEM: usize = 120;
/// Pictures one phone's folder may hold before a step refuses to add another. Nothing is ever deleted for it.
const DEFAULT_LIMIT: usize = 5_000;

/// `text` as part of a file name: no separators, no characters Windows refuses, nothing invisible, no `..`, and no
/// dots or spaces at its ends.
pub fn clean(text: &str, max: usize) -> String {
    let hidden = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    let safe: String = text
        .chars()
        .filter(|c| !hidden(*c))
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    let mut safe = safe.split_whitespace().collect::<Vec<_>>().join(" ");
    while safe.contains("..") {
        safe = safe.replace("..", "_");
    }
    let mut end = max.min(safe.len());
    while !safe.is_char_boundary(end) {
        end -= 1;
    }
    safe[..end].trim_matches([' ', '.']).to_string()
}

/// A whole folder or file name: [`clean`], and not one Windows keeps for a device (`CON`, `COM1`, `nul.txt`).
fn segment(text: &str, max: usize) -> String {
    let name = clean(text, max);
    let stem = name.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let numbered = |prefix: &str| stem.strip_prefix(prefix).is_some_and(|n| n.chars().count() == 1 && n.chars().all(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³')));
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered("COM") || numbered("LPT") {
        return format!("_{name}");
    }
    name
}

/// Folders as a macro writes them: relative, no way up, not too deep.
pub fn check_subfolder(subfolder: &str) -> Result<(), String> {
    if subfolder.trim().is_empty() {
        return Ok(());
    }
    let parts: Vec<&str> = subfolder.split('/').map(str::trim).collect();
    if subfolder.contains(['\\', ':']) || parts.iter().any(|p| p.is_empty() || p.chars().all(|c| c == '.') || p.contains("..")) {
        return Err("folders inside the phone's own one, such as {macro}/{date}: no drive, no .., no slash at either end".into());
    }
    if parts.len() > MAX_SUBFOLDERS {
        return Err(format!("at most {MAX_SUBFOLDERS} folders deep"));
    }
    Ok(())
}

/// The folder of a phone in `Screenshots`: its serial, as every screenshot has it. Windows allows no `:` (a phone on
/// Wi-Fi is `192.168.1.5:5555`).
pub fn serial_folder(serial: &str) -> String {
    folder_of(serial, cfg!(windows))
}

fn folder_of(serial: &str, windows: bool) -> String {
    let safe = serial.replace(['/', '\\', '\0'], "_").replace("..", "_");
    if windows { safe.replace(':', "_") } else { safe }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Named {
    /// `Screenshots/<serial>/…`, without a slash at the end.
    pub folder: String,
    /// The file's name without `.png`.
    pub stem: String,
}

impl Named {
    pub fn path(&self) -> String {
        format!("{}/{}.png", self.folder, self.stem)
    }
}

/// Fill in a step's name and folders. `words` are the values by name; each is made safe on its own, so a value with a
/// slash in it stays one name.
pub fn name(serial: &str, tag: &str, subfolder: &str, words: &BTreeMap<String, String>) -> Named {
    let words: BTreeMap<String, String> = words.iter().map(|(name, value)| (name.clone(), clean(value, MAX_VALUE))).collect();
    let fill = |text: &str, max: usize| segment(&substitute(text, &words, false), max);
    let mut folder = format!("Screenshots/{}", serial_folder(serial));
    if check_subfolder(subfolder).is_ok() {
        for part in subfolder.split('/').map(|part| fill(part, MAX_FOLDER)).filter(|part| !part.is_empty()) {
            folder = format!("{folder}/{part}");
        }
    }
    let wanted = fill(if tag.trim().is_empty() { DEFAULT_TAG } else { tag }, MAX_STEM);
    // Only an empty value: the time names it.
    let stem = if wanted.chars().any(|c| c != '_' && c != ' ') { wanted } else { fill("{ts}", MAX_STEM) };
    Named { folder, stem: if stem.is_empty() { "screenshot".into() } else { stem } }
}

/// `ADBOARD_MACRO_SCREENSHOT_LIMIT`; 0 is no limit.
pub fn limit() -> usize {
    crate::env::var("MACRO_SCREENSHOT_LIMIT").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(DEFAULT_LIMIT)
}

fn count(dir: &Path, depth: usize) -> usize {
    std::fs::read_dir(dir).map_or(0, |entries| {
        entries
            .flatten()
            .map(|entry| match entry.file_type() {
                Ok(kind) if kind.is_dir() && depth > 0 => count(&entry.path(), depth - 1),
                Ok(kind) if kind.is_file() => 1,
                _ => 0,
            })
            .sum()
    })
}

/// Write `png` under a name nothing has yet, and say which. The file appears whole or not at all. Blocking.
pub fn save(root: &Path, named: &Named, png: &[u8], limit: usize) -> Result<String, String> {
    /// Two runs on one phone could pick the same free name.
    static NAMING: Mutex<()> = Mutex::new(());
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("the phone did not give a PNG".into());
    }
    let own = named.folder.split('/').take(2).collect::<Vec<_>>().join("/");
    let failed = |e: std::io::Error| format!("cannot write the screenshot: {e}");
    let dir = crate::device_ops::host_path(root, &named.folder)?;
    std::fs::create_dir_all(&dir).map_err(failed)?;
    // A link inside the folder must not lead out of the phone's own one.
    let top = std::fs::canonicalize(root).map_err(failed)?.join(&own);
    let dir = std::fs::canonicalize(&dir).map_err(failed)?;
    if !dir.starts_with(&top) {
        return Err("the folder leads out of the phone's own one".into());
    }
    if limit > 0 && count(&top, MAX_SUBFOLDERS) >= limit {
        return Err(format!("{own} has {limit} files, the most a macro may add to: move or delete some (ADBOARD_MACRO_SCREENSHOT_LIMIT changes this)"));
    }
    let unfinished = dir.join(format!(".{}.tmp", uuid::Uuid::new_v4().simple()));
    let written = (|| {
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&unfinished)?;
        file.write_all(png)?;
        file.sync_all()
    })();
    let placed = written.map_err(failed).and_then(|()| {
        let _naming = NAMING.lock().unwrap_or_else(|e| e.into_inner());
        let file = (1..10_000)
            .map(|n| if n == 1 { format!("{}.png", named.stem) } else { format!("{}_{n}.png", named.stem) })
            .find(|file| dir.join(file).symlink_metadata().is_err())
            .ok_or("too many screenshots have this name")?;
        crate::host_files::valid_host_filename(&file, true).map_err(|why| format!("the name cannot be used: {why}"))?;
        std::fs::rename(&unfinished, dir.join(&file)).map_err(failed)?;
        Ok(format!("{}/{file}", named.folder))
    });
    if placed.is_err() {
        let _ = std::fs::remove_file(&unfinished);
    }
    placed
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    fn words(all: &[(&str, &str)]) -> BTreeMap<String, String> {
        all.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn root() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("adboard-shots-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn nothing_filled_in_can_name_another_place() {
        for (value, safe) in [
            ("../../etc/passwd", "____etc_passwd"), (r"..\..\boot", "____boot"), ("a:b", "a_b"), ("a\0b\nc", "a_b_c"), ("<x>|\"y\"?*", "_x___y___"), ("....", "__"), (" . done. ", "done"),
            ("été 日本", "été 日本"), ("safe\u{202e}gnp", "safegnp"),
        ] {
            assert_eq!(clean(value, 60), safe, "{value:?}");
            let named = name("S1", "{v}", "{v}/x", &words(&[("v", value), ("ts", "now")]));
            assert!(named.folder.starts_with("Screenshots/S1/") && named.folder.split('/').count() <= 4 && !named.path().contains(".."), "{named:?}");
            assert!(crate::host_files::valid_host_filename(&format!("{}.png", named.stem), true).is_ok(), "{named:?}");
        }
        // A value is not read again for more values.
        assert_eq!(name("S1", "{a}", "", &words(&[("a", "{b}"), ("b", "secret")])).stem, "{b}");
        // Only an empty value leaves the time.
        assert_eq!(name("S1", "{a}_{b}", "", &words(&[("a", ""), ("b", ".."), ("ts", "20260102-030405")])).stem, "20260102-030405");
    }

    #[test]
    fn names_windows_keeps_are_changed_and_long_ones_cut() {
        for reserved in ["CON", "nul", "Com1", "LPT9", "aux.txt", "COM²", "con ."] {
            assert!(segment(reserved, 60).starts_with('_'), "{reserved}");
        }
        for fine in ["CONSOLE", "COM", "COM10", "null"] {
            assert_eq!(segment(fine, 60), fine);
        }
        let long = name("S1", "{v}{v}{v}", "{v}", &words(&[("v", &"日本".repeat(200))]));
        assert!(long.stem.len() <= MAX_STEM && long.folder.len() < 100, "{long:?}");
    }

    #[test]
    fn subfolders_stay_inside() {
        for good in ["", "{macro}", "{macro}/{date}", "a b/c"] {
            assert!(check_subfolder(good).is_ok(), "{good}");
        }
        for bad in ["..", "../x", "a/../b", "/abs", "a//b", "a/", r"a\b", "C:/x", ".", "a/b/c/d", "a../b"] {
            assert!(check_subfolder(bad).is_err(), "{bad}");
        }
        assert_eq!(folder_of("192.168.1.5:5555", true), "192.168.1.5_5555");
        assert_eq!(folder_of("192.168.1.5:5555", false), "192.168.1.5:5555", "as every other screenshot there");
    }

    #[test]
    fn pictures_are_written_whole_and_never_over_another() {
        let root = root();
        let named = name("S1", "level {n}", "run", &words(&[("n", "7")]));
        assert_eq!(save(&root, &named, PNG, 0).unwrap(), "Screenshots/S1/run/level 7.png");
        assert_eq!(save(&root, &named, PNG, 0).unwrap(), "Screenshots/S1/run/level 7_2.png");
        assert_eq!(save(&root, &named, PNG, 0).unwrap(), "Screenshots/S1/run/level 7_3.png");
        assert_eq!(std::fs::read(root.join("Screenshots/S1/run/level 7_2.png")).unwrap(), PNG);
        assert!(save(&root, &named, b"<html>", 0).is_err());
        // The folder is full: refused, nothing deleted, nothing left behind.
        assert!(save(&root, &named, PNG, 3).unwrap_err().contains("S1 has 3 files"));
        assert!(save(&root, &name("S2", "a", "", &words(&[])), PNG, 3).is_ok(), "another phone counts for itself");
        assert_eq!(std::fs::read_dir(root.join("Screenshots/S1/run")).unwrap().count(), 3);
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_does_not_lead_out_of_the_phones_folder() {
        let (root, outside) = (root(), root());
        std::fs::create_dir_all(root.join("Screenshots/S1")).unwrap();
        std::fs::create_dir_all(root.join("Screenshots/S2")).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("Screenshots/S1/out")).unwrap();
        std::os::unix::fs::symlink(root.join("Screenshots/S2"), root.join("Screenshots/S1/other")).unwrap();
        for link in ["out", "other"] {
            assert!(save(&root, &name("S1", "x", link, &words(&[])), PNG, 0).is_err(), "{link}");
        }
        assert_eq!((std::fs::read_dir(&outside).unwrap().count(), std::fs::read_dir(root.join("Screenshots/S2")).unwrap().count()), (0, 0));
        // A name taken by a link is taken.
        std::os::unix::fs::symlink(outside.join("x.png"), root.join("Screenshots/S1/x.png")).unwrap();
        assert_eq!(save(&root, &name("S1", "x", "", &words(&[])), PNG, 0).unwrap(), "Screenshots/S1/x_2.png");
        for dir in [root, outside] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
