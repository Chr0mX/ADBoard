//! Which phone this really is. A custom ROM brought from a newer phone says it is that phone (`ro.product.model`);
//! the boot properties come from the phone's own bootloader and keep saying what the hardware is.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{LazyLock, Mutex};

/// By serial: the real model when the ROM names another, `None` when what it says is right.
static KNOWN: LazyLock<Mutex<HashMap<String, Option<String>>>> = LazyLock::new(Default::default);

fn known() -> std::sync::MutexGuard<'static, HashMap<String, Option<String>>> {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner())
}

/// The model code at the start of a Samsung bootloader's version: `G935F` of `G935FXXU8EVG3`. The last eight
/// characters are the region, bootloader and build letters. `None` for anything not shaped like that.
fn samsung_code(bootloader: &str) -> Option<&str> {
    if !bootloader.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) {
        return None;
    }
    let (code, build) = bootloader.split_at_checked(bootloader.len().checked_sub(8)?)?;
    let code_fits = (4..=6).contains(&code.len()) && code.as_bytes()[0].is_ascii_uppercase() && code.as_bytes()[1..4].iter().all(u8::is_ascii_digit);
    let build_fits = build.as_bytes()[..2].iter().all(u8::is_ascii_uppercase) && matches!(build.as_bytes()[2], b'U' | b'S');
    (code_fits && build_fits).then_some(code)
}

/// The model the hardware is, such as `SM-G935F`, when `getprop` shows the ROM naming a different one. Samsung only:
/// nothing is guessed for other makers.
pub fn real_model(props: &HashMap<String, String>) -> Option<String> {
    let get = |name: &str| props.get(name).map(|v| v.trim()).filter(|v| !v.is_empty());
    let claimed = get("ro.product.model")?.to_ascii_uppercase();
    let samsung = claimed.starts_with("SM-") || ["ro.boot.hardware", "ro.hardware"].iter().any(|p| get(p).is_some_and(|v| v.starts_with("samsung")));
    let real = match get("ro.boot.em.model").filter(|m| m.starts_with("SM-")) {
        Some(model) => model.to_string(),
        None if samsung => format!("SM-{}", samsung_code(get("ro.boot.bootloader").or_else(|| get("ro.bootloader"))?)?),
        None => return None,
    };
    // A longer name of the same phone (SM-G935FD for the bootloader's G935F) is not another phone.
    (!claimed.starts_with(&real.to_ascii_uppercase())).then_some(real)
}

/// The real model of this phone, when it has been asked and the ROM names another.
pub fn of(serial: &str) -> Option<String> {
    known().get(serial).cloned().flatten()
}

/// Whether `serial` still has to be asked.
pub fn unasked(serial: &str) -> bool {
    !known().contains_key(serial)
}

/// Ask the phone once. A phone that does not answer is asked again at the next poll.
pub async fn ask(adb: &Path, serial: &str) {
    let args = ["-s".to_string(), serial.to_string(), "shell".into(), "getprop".into()];
    if let Ok(out) = crate::device_ops::adb_text(adb, &args).await {
        let props = crate::device_info::parse_getprop(&out);
        if !props.is_empty() {
            known().insert(serial.to_string(), real_model(&props));
        }
    }
}

/// Forget phones that are gone, so one flashed with another ROM meanwhile is asked again.
pub fn keep_only(present: &HashSet<&str>) {
    known().retain(|serial, _| present.contains(serial.as_str()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn a_rom_naming_another_phone_is_seen_through() {
        // As read from a Note 8 and an S7 edge running ROMs from newer phones.
        let note8 = props(&[("ro.product.model", "SM-S901B"), ("ro.boot.em.model", "SM-N950F"), ("ro.boot.bootloader", "N950FXXUGDZEB")]);
        assert_eq!(real_model(&note8).as_deref(), Some("SM-N950F"));
        let edge = props(&[("ro.product.model", "SM-S908B"), ("ro.boot.bootloader", "G935FXXU8EVG3"), ("ro.boot.hardware", "samsungexynos8890")]);
        assert_eq!(real_model(&edge).as_deref(), Some("SM-G935F"));
        // A ROM that calls a Samsung a Pixel: the hardware says whose it is.
        let posing = props(&[("ro.product.model", "Pixel 8"), ("ro.bootloader", "G998U1UEU5CVLL"), ("ro.hardware", "samsungexynos2100")]);
        assert_eq!(real_model(&posing).as_deref(), Some("SM-G998U1"));
    }

    #[test]
    fn a_phone_that_says_what_it_is_is_left_alone() {
        for pairs in [
            vec![("ro.product.model", "SM-S721B"), ("ro.boot.bootloader", "S721BXXS5AYG1"), ("ro.boot.em.model", "SM-S721B")],
            // Dual SIM: the model has letters the bootloader does not.
            vec![("ro.product.model", "SM-G935FD"), ("ro.boot.bootloader", "G935FXXU8EVG3")],
            vec![("ro.product.model", "Pixel 8"), ("ro.boot.bootloader", "shiba-14.5-11788218"), ("ro.hardware", "shiba")],
            vec![("ro.product.model", "M2102J20SG"), ("ro.boot.bootloader", "unknown"), ("ro.hardware", "qcom")],
            vec![("ro.product.model", "SC-03K"), ("ro.boot.bootloader", "SC03KOMU1CSD1")],
            vec![],
        ] {
            assert_eq!(real_model(&props(&pairs)), None, "{pairs:?}");
        }
    }
}
