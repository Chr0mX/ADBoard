//! Reverse-proxy and local-visit settings, editable in the web UI (Settings, "Access and proxy").
//!
//! Four values decide who ADBoard believes and what address it hands out: the public address, the proxies whose
//! forwarding headers are trusted, the passkey domain and the skip-sign-in-on-this-computer switch. Each can come from an
//! `ADBOARD_*` environment variable or from `config/auth.settings.json` (saved from the UI). **The environment wins**: a
//! field the operator set there is shown read-only. Saving applies at once, with no restart (see `WebAuth::save_access`).

use crate::proxy::{clean_base_path, Cidr, ProxyConfig, PublicOrigin, Trust};
use std::path::Path;

/// Whether direct visits from this computer skip sign-in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Bypass {
    /// On, except that it switches itself off as soon as a public address or trusted proxy is configured.
    #[default]
    Auto,
    On,
    Off,
}

/// What the web page saves. Empty text means "not set".
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AccessSettings {
    pub public_origin: String,
    pub trust_proxy: String,
    pub rp_id: String,
    pub bypass_localhost: Bypass,
}

/// The environment's say (`ADBOARD_*`), read once at start.
#[derive(Clone, Debug, Default)]
pub struct EnvSettings {
    pub public_origin: Option<String>,
    pub trust_proxy: Option<String>,
    pub rp_id: Option<String>,
    pub bypass: Option<String>,
    pub base_path: Option<String>,
}

impl EnvSettings {
    pub fn from_env() -> Self {
        let get = |name: &str| crate::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        Self {
            public_origin: get("PUBLIC_ORIGIN"),
            trust_proxy: get("TRUST_PROXY"),
            rp_id: get("WEBAUTHN_RP_ID"),
            bypass: get("AUTH_BYPASS_LOCALHOST"),
            base_path: get("BASE_PATH"),
        }
    }
}

pub const VAR_PUBLIC_ORIGIN: &str = "ADBOARD_PUBLIC_ORIGIN";
pub const VAR_TRUST_PROXY: &str = "ADBOARD_TRUST_PROXY";
pub const VAR_RP_ID: &str = "ADBOARD_WEBAUTHN_RP_ID";
pub const VAR_BYPASS: &str = "ADBOARD_AUTH_BYPASS_LOCALHOST";

/// Where a field's effective value comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", content = "name", rename_all = "lowercase")]
pub enum Source {
    Env(&'static str),
    Saved,
    Default,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sources {
    pub public_origin: Source,
    pub trust_proxy: Source,
    pub rp_id: Source,
    pub bypass_localhost: Source,
}

/// The values in force, as text for the page.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Values {
    pub public_origin: String,
    pub trust_proxy: String,
    pub rp_id: String,
    pub bypass_mode: Bypass,
    /// What `bypass_mode` comes to right now (Auto resolves to on or off).
    pub bypass_effective: bool,
}

pub struct Resolved {
    pub config: ProxyConfig,
    pub values: Values,
    pub sources: Sources,
}

fn truthy(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")
}

/// `env > saved > default`, per field.
pub fn resolve(env: &EnvSettings, saved: &AccessSettings) -> Resolved {
    fn pick(env: &Option<String>, saved: &str, var: &'static str) -> (String, Source) {
        match env {
            Some(value) => (value.clone(), Source::Env(var)),
            None if !saved.trim().is_empty() => (saved.trim().to_string(), Source::Saved),
            None => (String::new(), Source::Default),
        }
    }
    let (public_text, public_source) = pick(&env.public_origin, &saved.public_origin, VAR_PUBLIC_ORIGIN);
    let (trust_text, trust_source) = pick(&env.trust_proxy, &saved.trust_proxy, VAR_TRUST_PROXY);
    let (rp_text, rp_source) = pick(&env.rp_id, &saved.rp_id, VAR_RP_ID);

    let public_origin = (!public_text.is_empty()).then(|| PublicOrigin::parse(&public_text)).flatten();
    if !public_text.is_empty() && public_origin.is_none() {
        tracing::warn!("the public address \"{public_text}\" is not an http(s) URL; ignoring it");
    }
    let trust = Trust::parse(&trust_text);
    let (bypass_mode, bypass_source) = match &env.bypass {
        Some(value) => (if truthy(value) { Bypass::On } else { Bypass::Off }, Source::Env(VAR_BYPASS)),
        None if saved.bypass_localhost != Bypass::Auto => (saved.bypass_localhost, Source::Saved),
        None => (Bypass::Auto, Source::Default),
    };
    let proxy_deployment = public_origin.is_some() || trust != Trust::Off;
    let bypass_effective = match bypass_mode {
        Bypass::On => true,
        Bypass::Off => false,
        Bypass::Auto => !proxy_deployment,
    };
    let config = ProxyConfig {
        trust,
        public_origin,
        rp_id: (!rp_text.is_empty()).then(|| rp_text.clone()),
        base_path: env.base_path.as_deref().map(clean_base_path).unwrap_or_default(),
        bypass_localhost: bypass_effective,
    };
    Resolved {
        config,
        values: Values { public_origin: public_text, trust_proxy: trust_text, rp_id: rp_text, bypass_mode, bypass_effective },
        sources: Sources { public_origin: public_source, trust_proxy: trust_source, rp_id: rp_source, bypass_localhost: bypass_source },
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct FieldError {
    pub field: &'static str,
    pub message: String,
}

fn validate_trust(text: &str) -> Result<(), String> {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("off") {
        return Ok(());
    }
    if let Ok(hops) = text.parse::<usize>() {
        return if hops <= 8 { Ok(()) } else { Err("Use a number of proxies from 1 to 8.".into()) };
    }
    let items: Vec<&str> = text.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    if items.is_empty() || items.len() > 32 {
        return Err("List up to 32 addresses, separated by commas.".into());
    }
    for item in items {
        if !item.eq_ignore_ascii_case("loopback") && Cidr::parse(item).is_none() {
            return Err(format!("\"{item}\" is not an IP address or a range like 10.0.0.0/8."));
        }
    }
    Ok(())
}

fn validate_rp_id(rp: &str, public_host: Option<&str>) -> Result<(), String> {
    let ok_chars = !rp.is_empty()
        && rp.len() <= 253
        && rp.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
        && !rp.starts_with(['.', '-'])
        && !rp.ends_with(['.', '-'])
        && rp.parse::<std::net::IpAddr>().is_err();
    if !ok_chars {
        return Err("Use a domain name such as example.com (no https://, port or path).".into());
    }
    if let Some(host) = public_host {
        if host != rp && !host.ends_with(&format!(".{rp}")) {
            return Err(format!("The passkey domain must be the public address's domain ({host}) or a parent of it."));
        }
    }
    Ok(())
}

/// Checks the values and returns them tidied (public address as `scheme://host[:port]`, domain lower-case).
/// `effective_public_host` is the host in force when the saved public address is empty (the environment's), so the
/// passkey domain can be checked against it.
pub fn validate(input: &AccessSettings, effective_public_host: Option<&str>) -> Result<AccessSettings, Vec<FieldError>> {
    let mut errors = Vec::new();
    let mut out = AccessSettings { bypass_localhost: input.bypass_localhost, ..AccessSettings::default() };

    let public = input.public_origin.trim();
    let mut public_host = effective_public_host.map(str::to_string);
    if !public.is_empty() {
        match url::Url::parse(public) {
            Ok(url)
                if matches!(url.scheme(), "http" | "https")
                    && url.host_str().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && matches!(url.path(), "" | "/")
                    && url.query().is_none()
                    && url.fragment().is_none() =>
            {
                let parsed = PublicOrigin::parse(public).expect("checked above");
                public_host = Some(parsed.host.clone());
                out.public_origin = parsed.origin();
            }
            _ => errors.push(FieldError {
                field: "publicOrigin",
                message: "Enter the address people type, like https://adboard.example.com (no path).".into(),
            }),
        }
    }
    let trust = input.trust_proxy.trim();
    match validate_trust(trust) {
        Ok(()) => out.trust_proxy = trust.to_string(),
        Err(message) => errors.push(FieldError { field: "trustProxy", message }),
    }
    let rp = input.rp_id.trim().to_ascii_lowercase();
    if !rp.is_empty() {
        match validate_rp_id(&rp, public_host.as_deref()) {
            Ok(()) => out.rp_id = rp,
            Err(message) => errors.push(FieldError { field: "rpId", message }),
        }
    }
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(errors)
    }
}

pub fn load(path: &Path) -> AccessSettings {
    let Ok(text) = std::fs::read_to_string(path) else {
        return AccessSettings::default();
    };
    match serde_json::from_str::<AccessSettings>(&text) {
        Ok(settings) => settings,
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "ignoring unreadable access settings file");
            AccessSettings::default()
        }
    }
}

/// Write a settings file: whole, readable by its owner only.
pub fn save<T: serde::Serialize>(path: &Path, settings: &T) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path)
}

/// One line per changed field for the sign-in log (addresses and modes only, nothing secret).
pub fn describe_changes(old: &Values, new: &Values) -> Vec<String> {
    let show = |text: &str| if text.is_empty() { "(not set)".to_string() } else { text.to_string() };
    let mut changes = Vec::new();
    if old.bypass_mode != new.bypass_mode || old.bypass_effective != new.bypass_effective {
        changes.push(format!(
            "skip sign-in on this computer: {:?} ({}) -> {:?} ({})",
            old.bypass_mode,
            if old.bypass_effective { "on" } else { "off" },
            new.bypass_mode,
            if new.bypass_effective { "on" } else { "off" }
        ));
    }
    if old.public_origin != new.public_origin {
        changes.push(format!("public address: {} -> {}", show(&old.public_origin), show(&new.public_origin)));
    }
    if old.trust_proxy != new.trust_proxy {
        changes.push(format!("trusted proxy: {} -> {}", show(&old.trust_proxy), show(&new.trust_proxy)));
    }
    if old.rp_id != new.rp_id {
        changes.push(format!("passkey domain: {} -> {}", show(&old.rp_id), show(&new.rp_id)));
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(origin: &str, trust: &str, bypass: Bypass) -> AccessSettings {
        AccessSettings { public_origin: origin.into(), trust_proxy: trust.into(), rp_id: String::new(), bypass_localhost: bypass }
    }

    #[test]
    fn nothing_set_means_a_plain_local_install() {
        let r = resolve(&EnvSettings::default(), &AccessSettings::default());
        assert!(r.config.bypass_localhost && r.values.bypass_effective);
        assert_eq!(r.values.bypass_mode, Bypass::Auto);
        assert_eq!(r.config.trust, Trust::Off);
        assert!(r.config.public_origin.is_none());
        assert_eq!(r.sources.trust_proxy, Source::Default);
    }

    #[test]
    fn automatic_bypass_turns_itself_off_when_a_proxy_is_configured() {
        let r = resolve(&EnvSettings::default(), &saved("https://adboard.example.com", "", Bypass::Auto));
        assert!(!r.config.bypass_localhost);
        let r = resolve(&EnvSettings::default(), &saved("", "loopback", Bypass::Auto));
        assert!(!r.config.bypass_localhost);
        // Explicit choices are respected either way.
        let on = resolve(&EnvSettings::default(), &saved("https://adboard.example.com", "loopback", Bypass::On));
        assert!(on.config.bypass_localhost);
        let off = resolve(&EnvSettings::default(), &saved("", "", Bypass::Off));
        assert!(!off.config.bypass_localhost);
        assert_eq!(off.sources.bypass_localhost, Source::Saved);
    }

    #[test]
    fn the_environment_wins_field_by_field() {
        let env = EnvSettings { trust_proxy: Some("2".into()), bypass: Some("1".into()), ..EnvSettings::default() };
        let saved = saved("https://adboard.example.com", "loopback", Bypass::Off);
        let r = resolve(&env, &saved);
        assert_eq!(r.config.trust, Trust::Hops(2));
        assert_eq!(r.sources.trust_proxy, Source::Env(VAR_TRUST_PROXY));
        assert!(r.config.bypass_localhost);
        assert_eq!(r.sources.bypass_localhost, Source::Env(VAR_BYPASS));
        // The saved public address still applies: the environment left it alone.
        assert_eq!(r.sources.public_origin, Source::Saved);
        assert_eq!(r.config.public_origin.as_ref().unwrap().host, "adboard.example.com");
        let r = resolve(&EnvSettings { bypass: Some("0".into()), ..EnvSettings::default() }, &AccessSettings::default());
        assert!(!r.config.bypass_localhost);
    }

    #[test]
    fn values_are_checked_and_tidied() {
        let ok = validate(&AccessSettings {
            public_origin: " https://AdBoard.Example.com/ ".into(),
            trust_proxy: " 10.0.0.0/8 , loopback ".into(),
            rp_id: "Example.COM".into(),
            bypass_localhost: Bypass::Off,
        }, None)
        .unwrap();
        assert_eq!((ok.public_origin.as_str(), ok.rp_id.as_str()), ("https://adboard.example.com", "example.com"));
        assert_eq!(ok.trust_proxy, "10.0.0.0/8 , loopback");
        assert!(validate(&AccessSettings::default(), None).is_ok());
        assert!(validate(&saved("http://192.168.1.5:3848", "off", Bypass::On), None).is_ok());

        let bad = |settings: AccessSettings| -> Vec<&'static str> { validate(&settings, None).err().unwrap_or_default().into_iter().map(|e| e.field).collect() };
        for origin in ["adboard.example.com", "ftp://adboard.example.com", "https://adboard.example.com/path", "https://adboard.example.com/?a=1", "https://user:pw@adboard.example.com", "javascript:alert(1)"] {
            assert_eq!(bad(saved(origin, "", Bypass::Auto)), ["publicOrigin"], "{origin}");
        }
        for trust in ["9", "banana", "10.0.0.0/33", "10.0.0.1,,nope", ","] {
            assert_eq!(bad(saved("", trust, Bypass::Auto)), ["trustProxy"], "{trust}");
        }
        let rp = |rp: &str, origin: &str| bad(AccessSettings { rp_id: rp.into(), public_origin: origin.into(), ..AccessSettings::default() });
        assert_eq!(rp("https://example.com", ""), ["rpId"]);
        assert_eq!(rp("192.168.1.5", ""), ["rpId"]);
        assert_eq!(rp("other.org", "https://adboard.example.com"), ["rpId"]);
        assert!(rp("example.com", "https://adboard.example.com").is_empty());
        assert!(rp("adboard.example.com", "https://adboard.example.com").is_empty());
        // The passkey domain is checked against the environment's public address when none is saved.
        let with_env_host = |rp: &str| validate(&AccessSettings { rp_id: rp.into(), ..AccessSettings::default() }, Some("adboard.example.com")).is_ok();
        assert!(with_env_host("example.com") && !with_env_host("other.org"));
        // Several mistakes are all reported.
        assert_eq!(bad(AccessSettings { public_origin: "x".into(), trust_proxy: "y".into(), ..AccessSettings::default() }), ["publicOrigin", "trustProxy"]);
    }

    #[test]
    fn the_file_round_trips_and_a_broken_one_is_ignored() {
        let dir = std::env::temp_dir().join(format!("adboard-access-{}", uuid::Uuid::new_v4().simple()));
        let path = dir.join("auth.settings.json");
        assert_eq!(load(&path), AccessSettings::default());
        let settings = saved("https://adboard.example.com", "loopback", Bypass::Off);
        save(&path, &settings).unwrap();
        assert_eq!(load(&path), settings);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"bypassLocalhost\": \"off\""), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::write(&path, "{ nope").unwrap();
        assert_eq!(load(&path), AccessSettings::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn changes_are_described_without_noise() {
        let a = resolve(&EnvSettings::default(), &AccessSettings::default()).values;
        let b = resolve(&EnvSettings::default(), &saved("https://adboard.example.com", "loopback", Bypass::Auto)).values;
        let changes = describe_changes(&a, &b);
        assert_eq!(changes.len(), 3, "{changes:?}");
        assert!(changes[0].contains("Auto (on) -> Auto (off)"));
        assert!(changes[1].contains("(not set) -> https://adboard.example.com"));
        assert!(describe_changes(&a, &a).is_empty());
    }
}
