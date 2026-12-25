//! Runtime loopback refusal: the package must never call the host's own HTTP
//! management/UI face (`/api/v1`, `/plugin-ui`), even when a hand-edited config
//! bypassed the save-time check in plugin-manager#615. The `/mcp` face is
//! explicitly not part of the rule (#1169).
//!
//! The host injects its listening address at spawn time. The ticket leaves the
//! env is SVCD_SELF_BIND, as #615 reserves it. SelfBind::parse accepts a bare
//! host:port, a URL, or a comma/space separated list.

use url::Url;

use crate::config::{ServerSpec, TransportSpec};
use crate::error::McpError;

/// The host's own listening addresses, as far as the package may know them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SelfBind {
    targets: Vec<BindTarget>,
}

#[derive(Debug, Clone, PartialEq)]
struct BindTarget {
    /// Empty for a port-only injection (:8787): match any loopback host.
    host: String,
    port: u16,
}

impl SelfBind {
    pub fn empty() -> Self {
        SelfBind::default()
    }

    pub fn from_env() -> Self {
        match std::env::var("SVCD_SELF_BIND") {
            Ok(value) if !value.trim().is_empty() => SelfBind::parse(&value),
            _ => SelfBind::empty(),
        }
    }

    pub fn parse(raw: &str) -> Self {
        let mut targets = Vec::new();
        for token in raw.split([',', ' ', '\t', ';', '\n']) {
            if let Some(target) = parse_token(token) {
                targets.push(target);
            }
        }
        SelfBind { targets }
    }

    pub fn is_empty(&self) -> bool {
        self.targets.is_empty()
    }

    /// True when the URL addresses this host's own listener.
    pub fn matches(&self, url: &Url) -> bool {
        let Some(port) = url.port_or_known_default() else {
            return false;
        };
        let host = url
            .host_str()
            .unwrap_or("")
            .trim_matches(['[', ']'])
            .to_ascii_lowercase();
        self.targets.iter().any(|target| {
            target.port == port
                && (target.host.is_empty()
                    || target.host == host
                    || (is_unspecified(&target.host)
                        && (host == "localhost" || host.parse::<std::net::IpAddr>().is_ok()))
                    || (is_loopback(&target.host) && is_loopback(&host)))
        })
    }
}

fn parse_token(token: &str) -> Option<BindTarget> {
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    let token = token
        .strip_prefix("http://")
        .or_else(|| token.strip_prefix("https://"))
        .unwrap_or(token);
    let token = token.split('/').next().unwrap_or("").trim();
    if token.is_empty() {
        return None;
    }
    if let Ok(parsed) = Url::parse(&format!("http://{token}")) {
        if let Some(port) = parsed.port() {
            let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
            return Some(BindTarget { host, port });
        }
    }
    if let Ok(port) = token.parse::<u16>() {
        return Some(BindTarget {
            host: String::new(),
            port,
        });
    }
    None
}

fn is_unspecified(host: &str) -> bool {
    matches!(host, "0.0.0.0" | "::" | "[::]")
}

fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host == "::1"
        || host
            .parse::<std::net::IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
}

/// Refuse a server whose name is reserved or whose URL hits the host itself.
///
/// The path rule is the ticket's: /api/v1 and /plugin-ui are svcd's own
/// HTTP management/UI faces; `/mcp` is explicitly not included (#1169).
pub fn check_server(server: &ServerSpec, self_bind: &SelfBind) -> Result<(), McpError> {
    if crate::config::RESERVED_SERVER_IDS.contains(&server.name.as_str()) {
        return Err(McpError::ReservedServer(server.name.clone()));
    }
    let TransportSpec::Http { url, .. } = &server.transport else {
        return Ok(());
    };
    if !self_bind.is_empty() && self_bind.matches(url) && is_self_path(url.path()) {
        return Err(McpError::Loopback {
            server: server.name.clone(),
            target: url.to_string(),
        });
    }
    Ok(())
}

fn is_self_path(path: &str) -> bool {
    ["/api/v1", "/plugin-ui"]
        .iter()
        .any(|prefix| path == *prefix || path.starts_with(&format!("{prefix}/")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::parse;

    fn server(url: &str) -> ServerSpec {
        parse(&format!(
            r#"{{"servers":[{{"name":"gh","transport":"http","url":"{url}"}}]}}"#
        ))
        .expect("valid config")
        .servers
        .get("gh")
        .expect("gh")
        .clone()
    }

    #[test]
    fn the_injected_bind_address_matches_loopback_and_localhost() {
        let bind = SelfBind::parse("127.0.0.1:8787");
        for url in [
            "http://127.0.0.1:8787/api/v1/plugins",
            "http://localhost:8787/plugin-ui/x",
            "http://[::1]:8787/api/v1/status",
        ] {
            assert!(bind.matches(&Url::parse(url).expect("url")), "{url}");
        }
        assert!(!bind.matches(&Url::parse("http://127.0.0.1:9999/api/v1").expect("url")));
        assert!(!bind.matches(&Url::parse("https://example.com:8787/api/v1").expect("url")));
    }

    #[test]
    fn a_wildcard_bind_matches_a_lan_address_on_the_same_port() {
        let bind = SelfBind::parse("0.0.0.0:8787");
        assert!(bind.matches(&Url::parse("http://192.168.1.5:8787/api/v1").expect("url")));
    }

    #[test]
    fn a_self_target_is_rejected_and_an_external_one_is_not() {
        let bind = SelfBind::parse("http://127.0.0.1:8787");
        let error =
            check_server(&server("http://127.0.0.1:8787/api/v1/plugins"), &bind).expect_err("loop");
        match error {
            McpError::Loopback { server, target } => {
                assert_eq!(server, "gh");
                assert!(target.contains("/api/v1"));
            }
            other => panic!("expected loopback, got {other:?}"),
        }
        check_server(&server("http://127.0.0.1:8787/some/other/path"), &bind)
            .expect("same port, different face");
        // `/mcp` 面明确不计入回环（#1169 决定）。
        check_server(&server("http://127.0.0.1:8787/mcp"), &bind).expect("mcp face excluded");
        check_server(&server("https://example.com/mcp"), &bind).expect("external");
    }

    #[test]
    fn without_an_injected_bind_the_check_cannot_claim_a_loop() {
        check_server(
            &server("http://127.0.0.1:8787/api/v1/x"),
            &SelfBind::empty(),
        )
        .expect("no known bind");
    }

    #[test]
    fn reserved_server_names_are_refused_at_runtime() {
        let mut spec = server("https://example.com/mcp");
        spec.name = "svc".to_string();
        let error = check_server(&spec, &SelfBind::empty()).expect_err("reserved");
        assert!(matches!(error, McpError::ReservedServer(name) if name == "svc"));

        spec.name = "plugin".to_string();
        check_server(&spec, &SelfBind::empty()).expect("plugin is not reserved");
    }

    #[test]
    fn the_path_prefix_is_segment_aware() {
        assert!(is_self_path("/api/v1"));
        assert!(is_self_path("/api/v1/plugins"));
        assert!(is_self_path("/plugin-ui/x"));
        // `/mcp` 面明确不计入回环（#1169 决定）。
        assert!(!is_self_path("/mcp"));
        assert!(!is_self_path("/api/v10"));
        assert!(!is_self_path("/plugins"));
    }
}
