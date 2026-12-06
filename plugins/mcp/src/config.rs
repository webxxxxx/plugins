//! The package config: MCP servers and the tool-list cache TTL.
//!
//! The canonical shape is the ticket's array:
//!
//!   {"servers":[{"name":"gh","transport":"http","url":"..."}],"cache_ttl_s":300}
//!
//! The array exists because the host's config schema v2 has no dynamic-key map
//! node, so a map cannot be rendered as a form. A legacy map keyed by server
//! name is still read (hand-written configs exist), but the template and the
//! form only ever write the array.
//!
//! headers and env are objects at rest. The config form models them as text
//! fields containing a JSON object, so the parser accepts either the object or
//! that JSON string.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use serde_json::Value;
use url::Url;

/// Per-call timeout when the server entry does not set one.
pub const DEFAULT_TIMEOUT_MS: u64 = 30_000;
/// The host refuses calls longer than five minutes; so does the package.
pub const MAX_TIMEOUT_MS: u64 = 300_000;
/// Tool-list cache TTL when the config does not set one.
pub const DEFAULT_CACHE_TTL_S: u64 = 300;
/// One day is enough; a longer list cache hides changes for a whole release.
pub const MAX_CACHE_TTL_S: u64 = 86_400;

/// The host and this repo reserve these ids for their own packages. A server
/// label using one is refused at runtime: a config that looks like it names
/// svcd itself must not be silently treated as an external server.
pub const RESERVED_SERVER_IDS: &[&str] = &["svc", "svcd", "mcp"];

const ALLOWED_ROOT_KEYS: &[&str] = &["servers", "cache_ttl_s"];
const ALLOWED_SERVER_KEYS: &[&str] = &[
    "name",
    "transport",
    "url",
    "headers",
    "timeout_ms",
    "command",
    "args",
    "env",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub servers: BTreeMap<String, ServerSpec>,
    pub cache_ttl_s: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServerSpec {
    pub name: String,
    pub transport: TransportSpec,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TransportSpec {
    Http {
        url: Url,
        headers: BTreeMap<String, String>,
    },
    Stdio {
        command: String,
        args: Vec<String>,
        env: BTreeMap<String, String>,
    },
}

impl Default for Config {
    fn default() -> Self {
        Config {
            servers: BTreeMap::new(),
            cache_ttl_s: DEFAULT_CACHE_TTL_S,
        }
    }
}

impl Config {
    /// Read the active config. A missing file means "no servers yet": the
    /// package is installed with a template, but a hand-run binary may not
    /// have one, and that must not turn into a startup failure.
    pub fn load(path: Option<&Path>) -> Result<Config, String> {
        let Some(path) = path else {
            return Ok(Config::default());
        };
        match std::fs::read_to_string(path) {
            Ok(text) => parse(&text).map_err(|error| format!("{}: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    pub fn summary(&self) -> String {
        if self.servers.is_empty() {
            return format!("0 servers; cache_ttl_s={}", self.cache_ttl_s);
        }
        let rows: Vec<String> = self
            .servers
            .values()
            .map(|server| match &server.transport {
                TransportSpec::Http { .. } => format!("{}=http", server.name),
                TransportSpec::Stdio { .. } => format!("{}=stdio", server.name),
            })
            .collect();
        format!(
            "{} server(s): {}; cache_ttl_s={}",
            self.servers.len(),
            rows.join(", "),
            self.cache_ttl_s
        )
    }
}

impl ServerSpec {
    /// What the tool-list cache is keyed by. Credentials live in headers (HTTP)
    /// or env (stdio); including the whole transport means rotating a token
    /// invalidates the list instead of leaking the old server's tools.
    pub fn fingerprint(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.name.hash(&mut hasher);
        self.timeout_ms.hash(&mut hasher);
        match &self.transport {
            TransportSpec::Http { url, headers } => {
                "http".hash(&mut hasher);
                url.as_str().hash(&mut hasher);
                for (key, value) in headers {
                    key.hash(&mut hasher);
                    value.hash(&mut hasher);
                }
            }
            TransportSpec::Stdio { command, args, env } => {
                "stdio".hash(&mut hasher);
                command.hash(&mut hasher);
                for arg in args {
                    arg.hash(&mut hasher);
                }
                for (key, value) in env {
                    key.hash(&mut hasher);
                    value.hash(&mut hasher);
                }
            }
        }
        hasher.finish()
    }
}

/// Parse and shape-check a config document. The error names the JSON path so
/// --check-config can hand the host one actionable line.
pub fn parse(text: &str) -> Result<Config, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|error| format!("invalid JSON: {error}"))?;
    let root = match &value {
        Value::Object(root) => root,
        _ => return Err("the config root must be a JSON object".to_string()),
    };
    for key in root.keys() {
        if !ALLOWED_ROOT_KEYS.contains(&key.as_str()) {
            return Err(format!(
                "unknown key {key}; allowed keys: {}",
                ALLOWED_ROOT_KEYS.join(", ")
            ));
        }
    }

    let cache_ttl_s = match root.get("cache_ttl_s") {
        None => DEFAULT_CACHE_TTL_S,
        Some(value) => {
            let ttl = value
                .as_u64()
                .ok_or_else(|| "cache_ttl_s must be a non-negative integer".to_string())?;
            if ttl > MAX_CACHE_TTL_S {
                return Err(format!(
                    "cache_ttl_s must be between 0 and {MAX_CACHE_TTL_S}"
                ));
            }
            ttl
        }
    };

    let mut servers = BTreeMap::new();
    match root.get("servers") {
        None => {}
        Some(Value::Array(entries)) => {
            for (index, entry) in entries.iter().enumerate() {
                let path = format!("servers[{index}]");
                let spec = parse_array_entry(entry, &path)?;
                if servers.insert(spec.name.clone(), spec.clone()).is_some() {
                    return Err(format!(
                        "{path}.name: duplicate server name {:?}; server names must be unique",
                        spec.name
                    ));
                }
            }
        }
        // Legacy hand-written shape. The host routes read both, and a config
        // edited before the array became canonical should not become invalid.
        Some(Value::Object(entries)) => {
            for (name, entry) in entries {
                let path = format!("servers.{name}");
                let spec = parse_server(name, entry, &path)?;
                servers.insert(name.clone(), spec);
            }
        }
        Some(_) => return Err("servers must be an array of objects with a name field".to_string()),
    }
    Ok(Config {
        servers,
        cache_ttl_s,
    })
}

fn parse_array_entry(value: &Value, path: &str) -> Result<ServerSpec, String> {
    let entry = value
        .as_object()
        .ok_or_else(|| format!("{path}: server entry must be an object"))?;
    let name = entry
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{path}.name: required for every server entry"))?;
    parse_server(name, value, path)
}

fn parse_server(name: &str, value: &Value, path: &str) -> Result<ServerSpec, String> {
    if !valid_server_name(name) {
        return Err(format!(
            "{path}.name: server name must match [a-z0-9][a-z0-9_-]{{0,63}}"
        ));
    }
    let entry = value
        .as_object()
        .ok_or_else(|| format!("{path}: server entry must be an object"))?;
    for key in entry.keys() {
        if !ALLOWED_SERVER_KEYS.contains(&key.as_str()) {
            return Err(format!(
                "{path}.{key}: unknown key; allowed keys: {}",
                ALLOWED_SERVER_KEYS.join(", ")
            ));
        }
    }

    let transport = entry
        .get("transport")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{path}.transport: required (http or stdio)"))?;
    let timeout_ms = match entry.get("timeout_ms") {
        None => DEFAULT_TIMEOUT_MS,
        Some(value) => {
            let timeout = value
                .as_u64()
                .ok_or_else(|| format!("{path}.timeout_ms must be an integer"))?;
            if !(1..=MAX_TIMEOUT_MS).contains(&timeout) {
                return Err(format!(
                    "{path}.timeout_ms must be between 1 and {MAX_TIMEOUT_MS}"
                ));
            }
            timeout
        }
    };

    let transport = match transport {
        "http" => {
            for key in ["command", "args", "env"] {
                if entry.contains_key(key) {
                    return Err(format!("{path}.{key}: not allowed for transport http"));
                }
            }
            let raw = entry
                .get("url")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{path}.url: required for transport http"))?;
            if raw.len() > 8192 {
                return Err(format!("{path}.url: longer than 8192 bytes"));
            }
            let url = Url::parse(raw).map_err(|error| format!("{path}.url: {error}"))?;
            if !matches!(url.scheme(), "http" | "https") {
                return Err(format!("{path}.url: scheme must be http or https"));
            }
            if url.host_str().is_none() {
                return Err(format!("{path}.url: missing host"));
            }
            let headers = parse_string_map(entry.get("headers"), &format!("{path}.headers"))?;
            for (key, value) in &headers {
                if !valid_header_name(key) {
                    return Err(format!("{path}.headers: invalid header name {key:?}"));
                }
                if value.contains(['\r', '\n']) {
                    return Err(format!(
                        "{path}.headers.{key}: value must not contain CR or LF"
                    ));
                }
            }
            TransportSpec::Http { url, headers }
        }
        "stdio" => {
            for key in ["url", "headers"] {
                if entry.contains_key(key) {
                    return Err(format!("{path}.{key}: not allowed for transport stdio"));
                }
            }
            let command = entry
                .get("command")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| format!("{path}.command: required for transport stdio"))?;
            if command.contains('\0') {
                return Err(format!("{path}.command: must not contain NUL"));
            }
            let args = match entry.get("args") {
                None => Vec::new(),
                Some(value) => value
                    .as_array()
                    .ok_or_else(|| format!("{path}.args must be an array of strings"))?
                    .iter()
                    .map(|arg| {
                        arg.as_str()
                            .map(str::to_string)
                            .ok_or_else(|| format!("{path}.args must be an array of strings"))
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            };
            let env = parse_string_map(entry.get("env"), &format!("{path}.env"))?;
            for key in env.keys() {
                if key.is_empty() || key.contains(['=', '\0']) {
                    return Err(format!("{path}.env: invalid variable name {key:?}"));
                }
            }
            TransportSpec::Stdio {
                command: command.to_string(),
                args,
                env,
            }
        }
        other => {
            return Err(format!(
                "{path}.transport: must be http or stdio, got {other:?}"
            ))
        }
    };

    Ok(ServerSpec {
        name: name.to_string(),
        transport,
        timeout_ms,
    })
}

/// headers/env accept the object shape and the JSON-object string the config
/// form writes for its text field.
fn parse_string_map(value: Option<&Value>, path: &str) -> Result<BTreeMap<String, String>, String> {
    let Some(value) = value else {
        return Ok(BTreeMap::new());
    };
    let value = match value {
        Value::Object(_) => value,
        Value::String(text) => {
            let parsed: Value = serde_json::from_str(text)
                .map_err(|error| format!("{path}: not a JSON object string: {error}"))?;
            if !parsed.is_object() {
                return Err(format!("{path}: the JSON string must contain an object"));
            }
            return collect_string_map(&parsed, path);
        }
        _ => return Err(format!("{path} must be a JSON object of strings")),
    };
    collect_string_map(value, path)
}

fn collect_string_map(value: &Value, path: &str) -> Result<BTreeMap<String, String>, String> {
    let entries = value
        .as_object()
        .ok_or_else(|| format!("{path} must be a JSON object of strings"))?;
    let mut map = BTreeMap::new();
    for (key, value) in entries {
        let text = value
            .as_str()
            .ok_or_else(|| format!("{path}.{key} must be a string"))?;
        if text.contains('\0') {
            return Err(format!("{path}.{key}: must not contain NUL"));
        }
        map.insert(key.clone(), text.to_string());
    }
    Ok(map)
}

/// [a-z0-9][a-z0-9_-]{0,63}, the same shape as a plugin id.
pub fn valid_server_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) {
        return false;
    }
    bytes.iter().all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
    })
}

fn valid_header_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'~'
                )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(servers: Value) -> Result<Config, String> {
        parse(&format!(r#"{{"servers":{servers}}}"#))
    }

    #[test]
    fn a_full_config_parses_both_transports() {
        let parsed = parse(
            r#"{
              "servers": [
                {
                  "name": "gh",
                  "transport": "http",
                  "url": "https://example.com/mcp",
                  "headers": {"Authorization": "Bearer t"},
                  "timeout_ms": 1500
                },
                {
                  "name": "local",
                  "transport": "stdio",
                  "command": "/usr/local/bin/some-mcp-server",
                  "args": ["--stdio"],
                  "env": {"TOKEN": "x"}
                }
              ],
              "cache_ttl_s": 30
            }"#,
        )
        .expect("valid config");
        assert_eq!(parsed.cache_ttl_s, 30);
        assert_eq!(parsed.servers.len(), 2);
        let gh = parsed.servers.get("gh").expect("gh");
        assert_eq!(gh.timeout_ms, 1500);
        assert!(
            matches!(&gh.transport, TransportSpec::Http { headers, .. } if headers["Authorization"] == "Bearer t")
        );
        let local = parsed.servers.get("local").expect("local");
        assert_eq!(local.timeout_ms, DEFAULT_TIMEOUT_MS);
        assert!(
            matches!(&local.transport, TransportSpec::Stdio { args, .. } if args == &["--stdio"])
        );
    }

    #[test]
    fn the_legacy_map_shape_still_reads() {
        let parsed = config(serde_json::json!({
            "gh": {"transport": "http", "url": "https://example.com/mcp"}
        }))
        .expect("legacy map");
        assert!(parsed.servers.contains_key("gh"));
    }

    #[test]
    fn an_empty_server_list_is_not_an_error() {
        for servers in [serde_json::json!([]), serde_json::json!({})] {
            let parsed = config(servers).expect("valid");
            assert!(parsed.servers.is_empty());
            assert_eq!(parsed.cache_ttl_s, DEFAULT_CACHE_TTL_S);
        }
    }

    #[test]
    fn a_server_name_is_required_and_unique_in_the_array() {
        let error = config(serde_json::json!([
            {"transport": "stdio", "command": "x"}
        ]))
        .expect_err("missing name");
        assert!(error.contains("servers[0].name"), "{error}");

        let error = config(serde_json::json!([
            {"name": "gh", "transport": "stdio", "command": "x"},
            {"name": "gh", "transport": "stdio", "command": "y"}
        ]))
        .expect_err("duplicate");
        assert!(error.contains("duplicate server name"), "{error}");
    }

    #[test]
    fn an_http_server_needs_an_http_url() {
        let error = config(serde_json::json!([
            {"name": "gh", "transport": "http", "url": "ftp://example.com/mcp"}
        ]))
        .expect_err("ftp");
        assert!(error.contains("servers[0].url"), "{error}");

        let error = config(serde_json::json!([
            {"name": "gh", "transport": "http"}
        ]))
        .expect_err("missing url");
        assert!(error.contains("servers[0].url"), "{error}");
    }

    #[test]
    fn a_stdio_server_needs_a_command() {
        let error = config(serde_json::json!([
            {"name": "local", "transport": "stdio", "url": "https://example.com"}
        ]))
        .expect_err("url on stdio");
        assert!(error.contains("servers[0].url"), "{error}");
        let error = config(serde_json::json!([
            {"name": "local", "transport": "stdio"}
        ]))
        .expect_err("missing command");
        assert!(error.contains("servers[0].command"), "{error}");
    }

    #[test]
    fn the_timeout_is_bounded() {
        for timeout in [0, MAX_TIMEOUT_MS + 1] {
            let error = config(serde_json::json!([
                {"name": "gh", "transport": "http", "url": "http://example.com/mcp", "timeout_ms": timeout}
            ]))
            .expect_err("out of range");
            assert!(error.contains("timeout_ms"), "{error}");
        }
        let error = config(serde_json::json!([
            {"name": "gh", "transport": "http", "url": "http://example.com/mcp", "timeout_ms": 1.5}
        ]))
        .expect_err("float");
        assert!(error.contains("timeout_ms"), "{error}");
    }

    #[test]
    fn a_server_name_is_a_plugin_id_and_typos_are_rejected() {
        for name in ["", "Upper", "-lead", "with.dot", "with space"] {
            let error = config(serde_json::json!([
                {"name": name, "transport": "stdio", "command": "x"}
            ]))
            .expect_err(name);
            assert!(error.contains("server name"), "{name}: {error}");
        }
        assert!(valid_server_name("gh"));
        assert!(valid_server_name("local_2"));
    }

    #[test]
    fn unknown_keys_are_named_instead_of_ignored() {
        let error = parse(r#"{"servers":[], "cache_ttl": 3}"#).expect_err("typo");
        assert!(error.contains("cache_ttl"), "{error}");
        let error = config(serde_json::json!([
            {"name": "gh", "transport": "http", "url": "http://example.com", "header": {}}
        ]))
        .expect_err("typo");
        assert!(error.contains("servers[0].header"), "{error}");
    }

    #[test]
    fn the_form_string_for_headers_and_env_is_accepted() {
        let parsed = config(serde_json::json!([
            {
                "name": "gh",
                "transport": "http",
                "url": "http://example.com/mcp",
                "headers": "{\"Authorization\":\"Bearer t\"}"
            },
            {
                "name": "local",
                "transport": "stdio",
                "command": "x",
                "env": "{\"TOKEN\":\"v\"}"
            }
        ]))
        .expect("form shape");
        assert!(
            matches!(&parsed.servers["gh"].transport, TransportSpec::Http { headers, .. } if headers["Authorization"] == "Bearer t")
        );
        assert!(
            matches!(&parsed.servers["local"].transport, TransportSpec::Stdio { env, .. } if env["TOKEN"] == "v")
        );
    }

    #[test]
    fn header_values_cannot_smuggle_newlines() {
        let error = config(serde_json::json!([
            {
                "name": "gh",
                "transport": "http",
                "url": "http://example.com/mcp",
                "headers": {"Authorization": "Bearer x\r\nX-Evil: 1"}
            }
        ]))
        .expect_err("crlf");
        assert!(error.contains("CR or LF"), "{error}");
    }

    #[test]
    fn the_fingerprint_changes_when_a_credential_does() {
        let base = |token: &str| {
            parse(&format!(
                r#"{{"servers":[{{"name":"gh","transport":"http","url":"https://example.com/mcp","headers":{{"Authorization":"{token}"}}}}]}}"#
            ))
            .expect("valid")
            .servers
            .get("gh")
            .expect("gh")
            .fingerprint()
        };
        assert_ne!(base("Bearer a"), base("Bearer b"));
        assert_eq!(base("Bearer a"), base("Bearer a"));
    }
}
