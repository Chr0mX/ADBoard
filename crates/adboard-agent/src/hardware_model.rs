//! Which phone this really is. A custom ROM brought from a newer phone says it is that phone (`ro.product.model`);
//! the factory product code and the bootloader's properties keep saying what the hardware is.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{LazyLock, Mutex};

/// What a phone's properties say about the model its ROM names.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Verdict {
    /// The hardware's model, when it is known and is not the ROM's.
    pub real: Option<String>,
    /// The vendor partitions' model, when only they disagree with the ROM's: a sign, not proof of what the phone is.
    pub vendor: Option<String>,
    /// The model the ROM names, the chip and the RAM, to hold against the specification database.
    pub claimed: Option<String>,
    pub chip: Option<String>,
    pub ram_bytes: Option<u64>,
}

impl Verdict {
    /// Whether the properties alone show it.
    pub fn renamed(&self) -> bool {
        self.real.is_some() || self.vendor.is_some()
    }

    /// Whether they do, or the chip or RAM does not fit the claimed model. Asked each time, since the database may
    /// arrive after the phone.
    pub fn spoofed(&self) -> bool {
        self.renamed() || self.claimed.as_deref().is_some_and(|model| !crate::phone_db::mismatches(&crate::phone_db::by_model(model), self.chip.as_deref(), self.ram_bytes).is_empty())
    }
}

/// By serial.
static KNOWN: LazyLock<Mutex<HashMap<String, Verdict>>> = LazyLock::new(Default::default);

fn known() -> std::sync::MutexGuard<'static, HashMap<String, Verdict>> {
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

/// The model at the start of a Samsung factory product code: `SM-G935F` of `SM-G935FEDUXXV`. The last six characters
/// are the colour, storage and sales region.
fn product_code_model(code: &str) -> Option<&str> {
    let (model, _) = code.split_at_checked(code.len().checked_sub(6)?)?;
    let name = model.strip_prefix("SM-")?.as_bytes();
    ((4..=6).contains(&name.len()) && name[0].is_ascii_uppercase() && name[1..4].iter().all(u8::is_ascii_digit)).then_some(model)
}

/// The model the hardware is, such as `SM-G935F`, when `getprop` shows the ROM naming a different one. Samsung only:
/// other makers give nothing that says it for certain.
pub fn real_model(props: &HashMap<String, String>) -> Option<String> {
    let get = |name: &str| props.get(name).map(|v| v.trim()).filter(|v| !v.is_empty());
    let claimed = get("ro.product.model")?.to_ascii_uppercase();
    let samsung = claimed.starts_with("SM-") || ["ro.boot.hardware", "ro.hardware"].iter().any(|p| get(p).is_some_and(|v| v.starts_with("samsung")));
    let written = get("ro.boot.em.model").filter(|m| m.starts_with("SM-")).or_else(|| get("ril.product_code").and_then(product_code_model));
    let real = match written {
        Some(model) => model.to_string(),
        None if samsung => format!("SM-{}", samsung_code(get("ro.boot.bootloader").or_else(|| get("ro.bootloader"))?)?),
        None => return None,
    };
    // A longer name of the same phone (SM-G935FD for the bootloader's G935F) is not another phone.
    (!claimed.starts_with(&real.to_ascii_uppercase())).then_some(real)
}

/// Everything the properties show about the model the ROM names.
pub fn verdict(props: &HashMap<String, String>) -> Verdict {
    let text = |name: &str| props.get(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let facts = Verdict {
        claimed: text("ro.product.model"),
        // `x.` names are added by `ask`: they are not properties.
        chip: text("x.soc").filter(|v| v.parse::<u64>().is_err()).or_else(|| text("ro.hardware")),
        ram_bytes: text("x.meminfo_kb").and_then(|v| v.parse::<u64>().ok()).map(|kb| kb * 1024),
        ..Verdict::default()
    };
    if let Some(real) = real_model(props) {
        return Verdict { real: Some(real), ..facts };
    }
    let get = |name: &str| props.get(name).map(|v| v.trim().to_ascii_uppercase()).filter(|v| !v.is_empty());
    // Both vendor partitions have to agree with each other and name something that is not a variant of the ROM's.
    let vendor = match (get("ro.product.model"), get("ro.product.vendor.model"), get("ro.product.odm.model")) {
        (Some(claimed), Some(vendor), Some(odm)) if vendor == odm && !claimed.starts_with(&vendor) && !vendor.starts_with(&claimed) => {
            props.get("ro.product.vendor.model").map(|v| v.trim().to_string())
        }
        _ => None,
    };
    Verdict { vendor, ..facts }
}

/// The real model of this phone, when it has been asked and the ROM names another.
pub fn of(serial: &str) -> Option<String> {
    known().get(serial).and_then(|v| v.real.clone())
}

/// Whether this phone has been asked and its ROM's model does not fit it.
pub fn spoofed(serial: &str) -> bool {
    known().get(serial).is_some_and(Verdict::spoofed)
}

/// Whether `serial` still has to be asked.
pub fn unasked(serial: &str) -> bool {
    !known().contains_key(serial)
}

/// The properties, then the chip and the RAM written the same way.
const PROBE: &str = "getprop; echo \"[x.soc]: [$(cat /sys/devices/soc0/soc_id 2>/dev/null)]\"; echo \"[x.meminfo_kb]: [$(grep MemTotal /proc/meminfo | tr -dc 0-9)]\"";

/// Ask the phone once. A phone that does not answer is asked again at the next poll.
pub async fn ask(adb: &Path, serial: &str) {
    let args = ["-s".to_string(), serial.to_string(), "shell".into(), PROBE.into()];
    if let Ok(out) = crate::device_ops::adb_text(adb, &args).await {
        let props = crate::device_info::parse_getprop(&out);
        if !props.is_empty() {
            known().insert(serial.to_string(), verdict(&props));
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
    fn the_factory_product_code_names_the_model_too() {
        for (code, model) in [("SM-G935FEDUXXV", "SM-G935F"), ("SM-N950FZDDMM1", "SM-N950F"), ("SM-G998U1ZKAXAA", "SM-G998U1")] {
            let claimed = props(&[("ro.product.model", "SM-S999B"), ("ril.product_code", code)]);
            assert_eq!(real_model(&claimed).as_deref(), Some(model), "{code}");
        }
        for code in ["", "SM-G935F", "XX-G935FEDUXXV", "SM-garbageXXXXXX"] {
            assert_eq!(real_model(&props(&[("ro.product.model", "SM-S999B"), ("ril.product_code", code)])), None, "{code}");
        }
    }

    #[test]
    fn vendor_partitions_that_disagree_are_a_sign_without_renaming() {
        let both = |vendor: &str, odm: &str| verdict(&props(&[("ro.product.model", "Pixel 8"), ("ro.product.vendor.model", vendor), ("ro.product.odm.model", odm)]));
        assert_eq!(both("M2102J20SG", "M2102J20SG").vendor.as_deref(), Some("M2102J20SG"));
        for (vendor, odm) in [("Pixel 8", "Pixel 8"), ("M2102J20SG", "other"), ("Pixel", "Pixel"), ("Pixel 8 Pro", "Pixel 8 Pro")] {
            assert!(!both(vendor, odm).renamed(), "{vendor} {odm}");
        }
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
