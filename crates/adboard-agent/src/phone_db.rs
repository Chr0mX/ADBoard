//! What a model should be: chip and RAM per model code, from the Open Phone Database
//! (<https://github.com/mahiepit/open-phone-database>, MIT; its chip and RAM come from the Google Play device catalog
//! by way of an Apache-2.0 parser). Used to see when the model a ROM claims does not fit the phone, and to look models
//! up.
//!
//! Downloaded with `curl` like the names database, kept small at `<data folder>/device/phone-specs.json`, read at
//! startup and refreshed weekly in the background. A failed download never touches the cache.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::{info, warn};

const SOURCE: &str = "https://cdn.jsdelivr.net/gh/mahiepit/open-phone-database@main/data/";
const CACHE_FILE: &str = "phone-specs.json";
const SCHEMA: u32 = 1;
const FRESH_SECS: u64 = 7 * 24 * 60 * 60;
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_DOWNLOAD_BYTES: usize = 40 * 1024 * 1024;
/// Fewer phones than this and the download is not the database.
const MIN_PHONES: usize = 5_000;

/// One phone as the database has it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Phone {
    pub brand: String,
    pub names: Vec<String>,
    pub models: Vec<String>,
    pub codename: String,
    /// The chip's code, such as `S5E9925`.
    pub soc: Option<String>,
    /// Its other spellings and its name, such as `Exynos 2200`.
    pub chip: Vec<String>,
    /// Smallest and largest RAM seen, in MiB.
    pub ram: Option<[u32; 2]>,
    pub screens: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Cache {
    schema: u32,
    fetched_at: u64,
    phones: Vec<Phone>,
}

struct Loaded {
    cache: Cache,
    /// Upper-case model code to the phones that have it.
    by_model: HashMap<String, Vec<usize>>,
}

static DB: RwLock<Option<Arc<Loaded>>> = RwLock::new(None);

fn current() -> Option<Arc<Loaded>> {
    DB.read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn index(cache: Cache) -> Loaded {
    let mut by_model: HashMap<String, Vec<usize>> = HashMap::new();
    for (at, phone) in cache.phones.iter().enumerate() {
        for model in &phone.models {
            by_model.entry(key(model)).or_default().push(at);
        }
    }
    Loaded { cache, by_model }
}

/// `SM S901B`, as `adb devices` writes it, is `SM-S901B`.
fn key(model: &str) -> String {
    model.trim().to_ascii_uppercase().replace(' ', "-")
}

/// The phones that have this model code.
pub fn by_model(model: &str) -> Vec<Phone> {
    let Some(db) = current() else { return Vec::new() };
    db.by_model.get(&key(model)).into_iter().flatten().map(|at| db.cache.phones[*at].clone()).collect()
}

/// Phones for a model code, a codename or words of a name, best first. `None` while there is no database yet.
pub fn search(query: &str, limit: usize) -> Option<Vec<Phone>> {
    let db = current()?;
    Some(search_in(&db, query, limit))
}

fn search_in(db: &Loaded, query: &str, limit: usize) -> Vec<Phone> {
    let wanted = query.trim().to_lowercase();
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<usize> = db.by_model.get(&key(query)).cloned().unwrap_or_default();
    let words: Vec<&str> = wanted.split_whitespace().collect();
    let named = |phone: &Phone| {
        let text = format!("{} {}", phone.brand, phone.names.join(" ")).to_lowercase();
        words.iter().all(|w| text.contains(w))
    };
    for (at, phone) in db.cache.phones.iter().enumerate() {
        if found.len() >= limit {
            break;
        }
        if !found.contains(&at) && (phone.codename.eq_ignore_ascii_case(&wanted) || named(phone)) {
            found.push(at);
        }
    }
    found.into_iter().take(limit).map(|at| db.cache.phones[at].clone()).collect()
}

fn squash(text: &str) -> String {
    text.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_uppercase()
}

/// A chip code that can be compared: a vendor's prefix followed by a number. A board codename (`lahaina`, `qcom`) says
/// nothing either way.
fn comparable(chip: &str) -> bool {
    ["EXYNOS", "S5E", "SDM", "MSM", "APQ", "SM", "MT"].iter().any(|prefix| {
        chip.match_indices(prefix).any(|(at, _)| chip[at + prefix.len()..].chars().take(3).filter(char::is_ascii_digit).count() == 3)
    })
}

/// Why a phone with this chip and this much RAM is not the model its ROM claims; empty when it fits, or when there is
/// nothing to compare. `phones` are the database's records for the claimed model.
pub fn mismatches(phones: &[Phone], chip: Option<&str>, ram_bytes: Option<u64>) -> Vec<String> {
    let mut wrong = Vec::new();
    if let Some(actual) = chip.map(squash).filter(|c| comparable(c)) {
        let expected: Vec<&Phone> = phones.iter().filter(|p| p.soc.is_some()).collect();
        let fits = |p: &&Phone| p.soc.iter().chain(&p.chip).map(|name| squash(name)).any(|name| !name.is_empty() && actual.contains(&name));
        if let Some(first) = expected.first() {
            if !expected.iter().any(fits) {
                let named = first.chip.last().cloned().or_else(|| first.soc.clone()).unwrap_or_default();
                wrong.push(format!("chip is {}, the model has {named}", chip.unwrap_or_default()));
            }
        }
    }
    if let Some(mib) = ram_bytes.map(|b| (b >> 20) as u32) {
        let ranges: Vec<[u32; 2]> = phones.iter().filter_map(|p| p.ram).collect();
        // Well outside every variant seen: a little under the box's figure is what every phone reports.
        let outside = |r: &[u32; 2]| u64::from(mib) * 5 < u64::from(r[0]) * 4 || u64::from(mib) * 2 > u64::from(r[1]) * 3;
        if !ranges.is_empty() && ranges.iter().all(outside) {
            let gib = |mb: u32| f64::from(mb) / 1024.0;
            let low = ranges.iter().map(|r| r[0]).min().unwrap_or(0);
            let high = ranges.iter().map(|r| r[1]).max().unwrap_or(0);
            let expected = if low == high { format!("{:.1}", gib(low)) } else { format!("{:.1} to {:.1}", gib(low), gib(high)) };
            wrong.push(format!("RAM is {:.1} GiB, the model has {expected} GiB", gib(mib)));
        }
    }
    wrong
}

/* ------------------------------ the download and the cache ------------------------------ */

/// The two files of the database, made into the small cache.
fn parse(android: &[u8], soc: &[u8]) -> Result<Vec<Phone>, String> {
    #[derive(Deserialize)]
    #[serde(default)]
    #[derive(Default)]
    struct Row {
        brand: String,
        names: Vec<String>,
        models: Vec<String>,
        codename: String,
        soc: Option<String>,
        ram: Option<Vec<u32>>,
        screens: Vec<String>,
    }
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Chip {
        code: String,
        aliases: Vec<String>,
        name: String,
    }
    let rows: Vec<Row> = serde_json::from_slice(android).map_err(|e| format!("not the phone list: {e}"))?;
    let chips: Vec<Chip> = serde_json::from_slice(soc).map_err(|e| format!("not the chip list: {e}"))?;
    let chips: BTreeMap<String, Chip> = chips.into_iter().map(|c| (squash(&c.code), c)).collect();
    Ok(rows
        .into_iter()
        // Without hardware data there is nothing to check or show.
        .filter(|r| r.soc.is_some() || r.ram.is_some())
        .map(|r| {
            let chip = r.soc.as_deref().and_then(|code| chips.get(&squash(code))).map(|c| c.aliases.iter().cloned().chain((!c.name.is_empty()).then(|| c.name.clone())).collect()).unwrap_or_default();
            let ram = r.ram.and_then(|v| Some([*v.first()?, *v.last()?]));
            Phone { brand: r.brand, names: r.names, models: r.models, codename: r.codename, soc: r.soc, chip, ram, screens: r.screens }
        })
        .collect())
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

async fn download(file: &str) -> Result<Vec<u8>, String> {
    let url = format!("{SOURCE}{file}");
    let output = tokio::process::Command::new("curl")
        .args(["--fail", "--silent", "--show-error", "--location", "--max-time", "120", &url])
        .output()
        .await
        .map_err(|e| format!("cannot run curl: {e}"))?;
    if !output.status.success() {
        return Err(format!("download failed: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    if output.stdout.len() > MAX_DOWNLOAD_BYTES {
        return Err(format!("{file} is larger than {MAX_DOWNLOAD_BYTES} bytes"));
    }
    Ok(output.stdout)
}

fn write(path: &Path, cache: &Cache) -> Result<(), String> {
    let dir = path.parent().ok_or("the cache has no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let part = path.with_extension("part");
    std::fs::write(&part, serde_json::to_vec(cache).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&part, path).map_err(|e| e.to_string())
}

fn read(path: &Path) -> Result<Cache, String> {
    let cache: Cache = serde_json::from_slice(&std::fs::read(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    (cache.schema == SCHEMA && cache.phones.len() >= MIN_PHONES).then_some(cache).ok_or_else(|| "not a usable cache".into())
}

async fn refresh(path: &Path) {
    if current().is_some_and(|db| now_secs().saturating_sub(db.cache.fetched_at) < FRESH_SECS) {
        return;
    }
    let fetched = async {
        let phones = parse(&download("android.json").await?, &download("soc.json").await?)?;
        if phones.len() < MIN_PHONES {
            return Err(format!("only {} phones", phones.len()));
        }
        let cache = Cache { schema: SCHEMA, fetched_at: now_secs(), phones };
        write(path, &cache)?;
        Ok::<_, String>(cache)
    };
    match fetched.await {
        Ok(cache) => {
            info!(phones = cache.phones.len(), "phone specification database refreshed");
            *DB.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(index(cache)));
        }
        Err(error) => warn!(%error, "phone specification database not refreshed; keeping what there is"),
    }
}

/// Loads the cache now and keeps it refreshed. Call once at startup, inside the Tokio runtime.
pub fn start(data_dir: PathBuf) {
    let path = data_dir.join("device").join(CACHE_FILE);
    match read(&path) {
        Ok(cache) => *DB.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(index(cache))),
        Err(error) if path.exists() => warn!(%error, "phone specification cache is unusable; downloading"),
        Err(_) => info!("no phone specification cache yet; downloading"),
    }
    tokio::spawn(async move {
        loop {
            refresh(&path).await;
            tokio::time::sleep(CHECK_EVERY).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records as the database had them on 2026-12-22.
    const ANDROID: &str = r#"[
      {"brand":"samsung","codename":"greatlte","names":["Galaxy Note8"],"models":["SM-N950F"],"soc":"EXYNOS 8895","ram":[3858,5599],"screens":["1080x2220","1440x2960"]},
      {"brand":"samsung","codename":"hero2lte","names":["Galaxy S7 edge"],"models":["SM-G935F","SM-G935X"],"soc":"EXYNOS 8890","ram":[3709,3709]},
      {"brand":"samsung","codename":"r0s","names":["Galaxy S22"],"models":["SM-S901B"],"soc":"S5E9925","ram":[7624,7624]},
      {"brand":"samsung","codename":"b0s","names":["Galaxy S22 Ultra"],"models":["SM-S908B"],"soc":"S5E9925","ram":[7649,11026]},
      {"brand":"10or","codename":"x","names":["D"],"models":["D"]}
    ]"#;
    const SOC: &str = r#"[{"code":"S5E9925","name":"Exynos 2200"},{"code":"EXYNOS 8895","aliases":["EXYNOS8895"],"name":"Exynos 8895"}]"#;

    fn db() -> Loaded {
        index(Cache { schema: SCHEMA, fetched_at: 0, phones: parse(ANDROID.as_bytes(), SOC.as_bytes()).unwrap() })
    }

    fn records(db: &Loaded, model: &str) -> Vec<Phone> {
        db.by_model[&key(model)].iter().map(|at| db.cache.phones[*at].clone()).collect()
    }

    #[test]
    fn a_rom_claiming_a_newer_phone_does_not_fit_it() {
        let db = db();
        // What the two phones here measured: a Note 8 saying S22, an S7 edge saying S22 Ultra.
        let note = mismatches(&records(&db, "SM S901B"), Some("EXYNOS8895"), Some(5_495_468 * 1024));
        assert_eq!(note, ["chip is EXYNOS8895, the model has Exynos 2200", "RAM is 5.2 GiB, the model has 7.4 GiB"]);
        let edge = mismatches(&records(&db, "SM-S908B"), Some("samsungexynos8890"), Some(3_641_196 * 1024));
        assert_eq!(edge.len(), 2, "{edge:?}");
        assert!(edge[1].starts_with("RAM is 3.5 GiB, the model has 7.5 to 10.8"), "{edge:?}");
    }

    #[test]
    fn a_genuine_phone_and_an_unknown_one_are_left_alone() {
        let db = db();
        assert!(mismatches(&records(&db, "SM-N950F"), Some("EXYNOS8895"), Some(5_495_468 * 1024)).is_empty());
        assert!(mismatches(&records(&db, "SM-G935F"), Some("samsungexynos8890"), Some(3_641_196 * 1024)).is_empty());
        assert!(mismatches(&records(&db, "SM-S901B"), Some("s5e9925"), Some(7_300_000 * 1024)).is_empty());
        // A board name is not a chip, and no record says nothing.
        assert!(mismatches(&records(&db, "SM-S901B"), Some("qcom"), None).is_empty());
        assert!(mismatches(&[], Some("MT6765"), Some(1 << 30)).is_empty());
    }

    #[test]
    fn models_codenames_and_names_are_found() {
        let db = db();
        assert_eq!(search_in(&db, "sm n950f", 5)[0].names, ["Galaxy Note8"]);
        assert_eq!(search_in(&db, "hero2lte", 5)[0].codename, "hero2lte");
        assert_eq!(search_in(&db, "galaxy s22", 5).len(), 2);
        assert_eq!(search_in(&db, "galaxy s22", 1).len(), 1);
        assert!(search_in(&db, "  ", 5).is_empty() && search_in(&db, "pixel", 5).is_empty());
    }
}
