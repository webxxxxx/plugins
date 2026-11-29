//! `ddns.toml` — the ddns-rs config format, minus the parts this plugin no
//! longer needs.
//!
//! Kept verbatim from ddns-rs: `[scheduler]`, `[[detect]]`, `[[provider]]`, the
//! `${ENV}` substitution in every string, and the `kind` / `zone` / `record` /
//! `record_type` / `ttl` field names.
//!
//! Deleted: the whole `[http]` table (listen / intranet_only / jwt_secret /
//! token_ttl_sec / auth) — there is no dashboard, the host owns the port.
//! Also deleted: `[[detect]] kind = "interface"` (needs `pnet_datalink`, a
//! per-OS dep, and it never worked on Windows), and `[scheduler] concurrency`
//! (updates are now sequential in one worker thread).
//!
//! Added, optional and backwards compatible: `family = "v4" | "v6"` on a
//! `[[detect]]` entry. ddns-rs picked one IP for every provider, which silently
//! broke an `AAAA` provider behind a v4-only detector. Without the key an entry
//! is eligible for both families.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    V4,
    V6,
}

impl Family {
    pub fn label(self) -> &'static str {
        match self {
            Family::V4 => "IPv4",
            Family::V6 => "IPv6",
        }
    }

    fn parse(text: &str) -> Option<Family> {
        match text.trim().to_ascii_lowercase().as_str() {
            "v4" | "ipv4" | "4" | "a" => Some(Family::V4),
            "v6" | "ipv6" | "6" | "aaaa" => Some(Family::V6),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct AppConfig {
    #[serde(default)]
    pub scheduler: SchedulerCfg,
    #[serde(default)]
    pub detect: Vec<DetectCfg>,
    #[serde(default)]
    pub provider: Vec<ProviderCfg>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SchedulerCfg {
    /// Six-field cron expression, as in ddns-rs. `None` runs exactly once.
    #[serde(default)]
    pub cron: Option<String>,
}

/// One link of the public-IP detection chain.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum DetectCfg {
    Http {
        url: String,
        /// Timeout in milliseconds.
        #[serde(default)]
        timeout: Option<u64>,
        #[serde(default)]
        priority: Option<u32>,
        #[serde(default)]
        family: Option<String>,
    },
    /// Read a global address straight off a network interface.
    ///
    /// The only detector that works when the host holds a public IPv6 but has
    /// no IPv6 egress: an HTTP echo service would have to be reached *over*
    /// IPv6 to report it, and that connection is exactly what is missing.
    Interface {
        /// Adapter name, matched as a case-insensitive substring. Omit for any.
        #[serde(default)]
        iface: Option<String>,
        #[serde(default)]
        priority: Option<u32>,
        #[serde(default)]
        family: Option<String>,
    },
    Command {
        /// Shell command that prints the public IP.
        cmd: String,
        #[serde(default)]
        timeout: Option<u64>,
        #[serde(default)]
        priority: Option<u32>,
        #[serde(default)]
        family: Option<String>,
    },
}

impl DetectCfg {
    pub fn priority(&self) -> u32 {
        match self {
            DetectCfg::Http { priority, .. }
            | DetectCfg::Interface { priority, .. }
            | DetectCfg::Command { priority, .. } => priority.unwrap_or(100),
        }
    }

    pub fn family(&self) -> Option<Family> {
        self.family_raw().and_then(Family::parse)
    }

    /// The `family` key as written, before parsing.
    ///
    /// `validate` needs the raw text: a typo (`v5`) currently degrades to "both
    /// families" through `family()`, which is a silent wrong answer rather than
    /// a config error.
    pub fn family_raw(&self) -> Option<&str> {
        match self {
            DetectCfg::Http { family, .. }
            | DetectCfg::Interface { family, .. }
            | DetectCfg::Command { family, .. } => family.as_deref(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProviderCfg {
    /// `cloudflare` or `aliyun`.
    pub kind: String,
    pub zone: String,
    /// One record name. `"@"` (or empty) is the apex, `"*"` the wildcard.
    #[serde(default)]
    pub record: String,
    /// Several record names in one block, sharing these credentials.
    /// When present, `record` is ignored.
    #[serde(default)]
    pub records: Vec<String>,

    #[serde(default)]
    pub alias: Option<String>,
    /// `A` (default) or `AAAA`.
    #[serde(default)]
    pub record_type: Option<String>,
    /// Aliyun's floor is 600; `0` means "provider default".
    #[serde(default)]
    pub ttl: u32,

    // cloudflare
    #[serde(default)]
    pub token: Option<String>,
    // aliyun
    #[serde(default)]
    pub access_key: Option<String>,
    #[serde(default)]
    pub access_secret: Option<String>,
    /// Kept for config compatibility; the DNS API has a single endpoint, so
    /// this is accepted and ignored (ddns-rs ignored it too).
    #[serde(default)]
    #[allow(dead_code)]
    pub region: Option<String>,
}

impl ProviderCfg {
    pub fn family(&self) -> Family {
        match self.record_type.as_deref() {
            Some(text) if Family::parse(text) == Some(Family::V6) => Family::V6,
            _ => Family::V4,
        }
    }

    pub fn ttl(&self) -> u32 {
        if self.ttl == 0 {
            match self.kind.as_str() {
                "aliyun" => 600,
                _ => 1, // Cloudflare: 1 = automatic
            }
        } else {
            self.ttl
        }
    }

    /// Every record name this block expands into, `records` first.
    ///
    /// `record` stays supported so existing ddns-rs configs keep working.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .records
            .iter()
            .map(|name| name.trim())
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect();
        if names.is_empty() {
            let single = self.record.trim();
            if !single.is_empty() {
                names.push(single.to_string());
            }
        }
        names
    }

    /// `alias` when present, else `<kind> <record>.<zone>`.
    pub fn label(&self) -> String {
        match &self.alias {
            Some(alias) if !alias.is_empty() => alias.clone(),
            _ => {
                let name = self
                    .names()
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "<no record>".to_string());
                format!("{} {}.{}", self.kind, name, self.zone)
            }
        }
    }

    /// Label for one concrete record when a block carries several.
    pub fn label_for(&self, name: &str, single: bool) -> String {
        match &self.alias {
            Some(alias) if !alias.is_empty() && !single => format!("{alias}:{name}"),
            Some(alias) if !alias.is_empty() => alias.clone(),
            _ => format!("{} {}.{}", self.kind, name, self.zone),
        }
    }
}

/// Read and parse `ddns.toml`, expanding `${ENV}` first.
pub fn load(path: &Path) -> Result<AppConfig, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let text = expand_env(&text);
    let cfg: AppConfig =
        toml::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    validate(&cfg)?;
    Ok(cfg)
}

fn validate(cfg: &AppConfig) -> Result<(), String> {
    if cfg.provider.is_empty() {
        return Err("no [[provider]] entries: nothing to update".to_string());
    }
    for entry in &cfg.provider {
        let name = format!("provider {}", entry.label());
        let names = entry.names();
        if entry.zone.trim().is_empty() {
            return Err(format!("{name}: zone is required"));
        }
        if names.is_empty() {
            return Err(format!(
                "{name}: record (or records) is required; \"@\" is the apex, \"*\" the wildcard"
            ));
        }
        if entry.records.iter().any(|name| name.trim().is_empty()) {
            return Err(format!("{name}: records contains an empty name"));
        }
        match entry.kind.as_str() {
            "cloudflare" => {
                if entry.token.as_deref().unwrap_or("").is_empty() {
                    return Err(format!("{name}: token is required"));
                }
            }
            "aliyun" => {
                if entry.access_key.as_deref().unwrap_or("").is_empty()
                    || entry.access_secret.as_deref().unwrap_or("").is_empty()
                {
                    return Err(format!("{name}: access_key and access_secret are required"));
                }
            }
            other => return Err(format!("{name}: unknown kind `{other}`")),
        }
        if entry.ttl != 0 && entry.ttl < 60 {
            return Err(format!(
                "{name}: ttl {ttl} is below 60; use 0 for the default",
                ttl = entry.ttl
            ));
        }
        if let Some(record_type) = entry.record_type.as_deref() {
            // `ProviderCfg::family` reads the record type through `Family::parse`
            // and falls back to A, so `record_type = "AAAAA"` would quietly write
            // an A record. Reject it here instead of guessing.
            let upper = record_type.trim().to_ascii_uppercase();
            if upper != "A" && upper != "AAAA" {
                return Err(format!(
                    "{name}: record_type must be A or AAAA (got `{record_type}`)"
                ));
            }
        }
    }
    if cfg.detect.is_empty() {
        return Err("no [[detect]] entries: cannot learn the public IP".to_string());
    }
    for entry in &cfg.detect {
        if let Some(family) = entry.family_raw() {
            if Family::parse(family).is_none() {
                return Err(format!("detect: family must be v4 or v6 (got `{family}`)"));
            }
        }
        match entry {
            DetectCfg::Http { url, .. } if url.trim().is_empty() => {
                return Err("detect: kind = \"http\" needs a url".to_string())
            }
            DetectCfg::Command { cmd, .. } if cmd.trim().is_empty() => {
                return Err("detect: kind = \"command\" needs a cmd".to_string())
            }
            _ => {}
        }
    }
    Ok(())
}

/// One line for `--check-config`, so a passing check says what it accepted.
pub fn summary(cfg: &AppConfig) -> String {
    let records: usize = cfg.provider.iter().map(|entry| entry.names().len()).sum();
    format!(
        "{} provider(s), {records} record(s), {} detect probe(s)",
        cfg.provider.len(),
        cfg.detect.len()
    )
}

/// Replace `${VAR}` with the process environment.
///
/// Unset variables are left as-is rather than blanked: a literal `${CF_TOKEN}`
/// in an error message is far easier to diagnose than an empty bearer token.
fn expand_env(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == '$' && i + 1 < bytes.len() && bytes[i + 1] == '{' {
            if let Some(close) = (i + 2..bytes.len()).find(|&j| bytes[j] == '}') {
                let name: String = bytes[i + 2..close].iter().collect();
                let value = std::env::var(&name)
                    .ok()
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| format!("${{{name}}}"));
                out.push_str(&value);
                i = close + 1;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

/// Canonicalise for the Aliyun RPC signature: sorted keys, RFC 3986 escaped.
pub fn canonical_query(params: &BTreeMap<String, String>) -> String {
    params
        .iter()
        .map(|(key, value)| format!("{}={}", encode(key), encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// RFC 3986: everything but `A-Z a-z 0-9 - _ . ~` is percent-encoded.
pub fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIPPED: &str = include_str!("../package/config/ddns.toml");

    #[test]
    fn shipped_template_parses() {
        let cfg: AppConfig = toml::from_str(SHIPPED).expect("template parses");
        // Providers ship commented out: an active placeholder would fail auth
        // on every cycle, while an empty list produces one clear error.
        assert!(cfg.provider.is_empty());
        assert!(!cfg.detect.is_empty());
        assert_eq!(cfg.scheduler.cron.as_deref(), Some("0 */5 * * * *"));
        assert_eq!(cfg.detect[0].family(), Some(Family::V4));
    }

    #[test]
    fn env_is_expanded_and_missing_vars_survive() {
        std::env::set_var("DDNS_TEST_TOKEN", "abc123");
        let text = expand_env("token = \"${DDNS_TEST_TOKEN}\"\nother = \"${DDNS_TEST_NOPE}\"");
        assert!(text.contains("abc123"));
        assert!(text.contains("${DDNS_TEST_NOPE}"));
        std::env::remove_var("DDNS_TEST_TOKEN");
    }

    #[test]
    fn encode_matches_rfc3986() {
        assert_eq!(encode("a b"), "a%20b");
        assert_eq!(encode("a+b&c=d"), "a%2Bb%26c%3Dd");
        assert_eq!(encode("-_.~"), "-_.~");
        assert_eq!(encode("中文"), "%E4%B8%AD%E6%96%87");
    }

    #[test]
    fn canonical_query_sorts_by_key() {
        let mut params = BTreeMap::new();
        params.insert("Zed".to_string(), "1".to_string());
        params.insert("Action".to_string(), "A B".to_string());
        assert_eq!(canonical_query(&params), "Action=A%20B&Zed=1");
    }

    #[test]
    fn defaults_are_provider_specific() {
        let cf = ProviderCfg {
            kind: "cloudflare".into(),
            zone: "example.com".into(),
            record: "home".into(),
            records: Vec::new(),
            alias: None,
            record_type: None,
            ttl: 0,
            token: Some("t".into()),
            access_key: None,
            access_secret: None,
            region: None,
        };
        assert_eq!(cf.ttl(), 1);
        assert_eq!(cf.family(), Family::V4);
        let ali = ProviderCfg {
            kind: "aliyun".into(),
            ttl: 0,
            ..cf.clone()
        };
        assert_eq!(ali.ttl(), 600);
    }

    #[test]
    fn records_expand_and_keep_labels_unique() {
        let mut cfg = ProviderCfg {
            kind: "aliyun".into(),
            zone: "webx.xin".into(),
            record: "ignored".into(),
            records: vec!["@".into(), "office".into(), "*.dev".into()],
            alias: Some("ali".into()),
            record_type: Some("AAAA".into()),
            ttl: 0,
            token: None,
            access_key: Some("k".into()),
            access_secret: Some("s".into()),
            region: None,
        };
        assert_eq!(cfg.names(), vec!["@", "office", "*.dev"]);
        assert_eq!(cfg.label_for("@", false), "ali:@");
        assert_eq!(cfg.label_for("office", false), "ali:office");

        // A single name keeps the old label, so existing status keys survive.
        cfg.records = vec!["office".into()];
        assert_eq!(cfg.label_for("office", true), "ali");

        // `records` wins over `record`; without either there is no name.
        cfg.records.clear();
        assert_eq!(cfg.names(), vec!["ignored"]);
        cfg.record = String::new();
        assert!(cfg.names().is_empty());
    }

    #[test]
    fn wildcard_and_apex_names_survive_parsing() {
        let cfg: ProviderCfg = toml::from_str(
            r#"
kind = "cloudflare"
zone = "example.com"
records = ["@", "*"]
token = "t"
"#,
        )
        .unwrap();
        assert_eq!(cfg.names(), vec!["@", "*"]);
    }

    /// What `--check-config` does with the text: parse, then validate.
    fn check(text: &str) -> Result<AppConfig, String> {
        let cfg: AppConfig = toml::from_str(text).map_err(|error| error.to_string())?;
        validate(&cfg)?;
        Ok(cfg)
    }

    const COMPLETE: &str = r#"
[[detect]]
kind = "http"
url = "https://ipinfo.io/ip"

[[provider]]
kind = "cloudflare"
zone = "example.com"
records = ["@", "home"]
token = "t"
"#;

    #[test]
    fn a_complete_config_passes_and_says_what_it_accepts() {
        let cfg = check(COMPLETE).expect("complete config passes");
        assert_eq!(
            summary(&cfg),
            "1 provider(s), 2 record(s), 1 detect probe(s)"
        );
    }

    #[test]
    fn a_wrong_record_type_is_rejected_instead_of_becoming_an_a_record() {
        // `record_type` reaches the provider through `Family::parse`, which falls
        // back to A: "AAAAA" would have silently written an A record.
        let text = COMPLETE.replace("token = \"t\"", "token = \"t\"\nrecord_type = \"AAAAA\"");
        let error = check(&text).expect_err("typo rejected");
        assert!(error.contains("record_type must be A or AAAA"), "{error}");
    }

    #[test]
    fn record_type_round_trips_through_the_family_in_any_case() {
        let text = COMPLETE.replace("token = \"t\"", "token = \"t\"\nrecord_type = \"aaaa\"");
        let cfg = check(&text).expect("lowercase AAAA is fine");
        assert_eq!(cfg.provider[0].family(), Family::V6);
    }

    #[test]
    fn an_unknown_detect_family_is_rejected() {
        let text = COMPLETE.replace("url = ", "family = \"v5\"\nurl = ");
        let error = check(&text).expect_err("unknown family rejected");
        assert!(error.contains("family must be v4 or v6"), "{error}");
    }

    #[test]
    fn a_provider_without_a_record_is_rejected() {
        let text = COMPLETE.replace("records = [\"@\", \"home\"]\n", "");
        let error = check(&text).expect_err("no record name rejected");
        assert!(error.contains("record (or records) is required"), "{error}");
    }

    #[test]
    fn an_empty_detect_http_url_is_rejected() {
        let text = COMPLETE.replace("url = \"https://ipinfo.io/ip\"", "url = \"\"");
        let error = check(&text).expect_err("empty url rejected");
        assert!(error.contains("needs a url"), "{error}");
    }
}
