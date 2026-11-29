//! Cloudflare v4 DNS — ported from `ddns-rs/crates/ddns-provider-cloudflare`.
//!
//! Behaviour changes, all deliberate:
//!
//! * an existing record is updated with `PATCH`, not `PUT`. The original sent
//!   `proxied: false` on every update, which silently disables the orange
//!   cloud on a record that had it on. `PATCH` only touches the fields we name.
//! * `ttl = 0` is translated to Cloudflare's "automatic" value (1);
//! * `record = "@"` means the apex, so the name is `<zone>` and not
//!   `@.<zone>` — the original built `@.example.com` and 404'd.

use super::{Applied, Provider, RecordType};
use crate::config::{encode, ProviderCfg};
use crate::http::Http;
use serde_json::{json, Value};
use std::time::Duration;

const API_ROOT: &str = "https://api.cloudflare.com/client/v4";
const TIMEOUT: Duration = Duration::from_secs(15);

pub struct Cloudflare {
    label: String,
    zone: String,
    name: String,
    record_type: RecordType,
    ttl: u32,
    token: String,
    zone_id: Option<String>,
}

impl Cloudflare {
    pub fn new(
        cfg: &ProviderCfg,
        record_type: RecordType,
        name: &str,
        label: String,
    ) -> Result<Self, String> {
        let token = cfg.token.clone().unwrap_or_default();
        if token.is_empty() {
            return Err(format!("{label}: token is empty"));
        }
        Ok(Self {
            label,
            zone: cfg.zone.clone(),
            name: name.to_string(),
            record_type,
            ttl: cfg.ttl(),
            token,
            zone_id: None,
        })
    }

    /// `office.example.com`, `example.com` for `@`, `*.example.com` for `*`.
    fn fqdn(&self) -> String {
        let name = self.name.trim();
        if name.is_empty() || name == "@" {
            self.zone.clone()
        } else {
            format!("{name}.{}", self.zone)
        }
    }

    fn headers(&self) -> Vec<(&'static str, String)> {
        vec![("Authorization", format!("Bearer {}", self.token))]
    }

    fn get(&self, http: &Http, path: &str) -> Result<Value, String> {
        self.check(http.json(
            "GET",
            &format!("{API_ROOT}{path}"),
            &self.headers(),
            None,
            TIMEOUT,
        ))
    }

    fn patch(&self, http: &Http, path: &str, body: Value) -> Result<Value, String> {
        self.check(http.json(
            "PATCH",
            &format!("{API_ROOT}{path}"),
            &self.headers(),
            Some(&body),
            TIMEOUT,
        ))
    }

    fn post(&self, http: &Http, path: &str, body: Value) -> Result<Value, String> {
        self.check(http.json(
            "POST",
            &format!("{API_ROOT}{path}"),
            &self.headers(),
            Some(&body),
            TIMEOUT,
        ))
    }

    fn check(&self, result: Result<Value, String>) -> Result<Value, String> {
        let value = result?;
        if value["success"].as_bool().unwrap_or(false) {
            return Ok(value);
        }
        let message = value["errors"]
            .get(0)
            .and_then(|error| error["message"].as_str())
            .unwrap_or("unknown error");
        Err(format!("{}: {message}", self.label))
    }

    fn zone_id(&mut self, http: &Http) -> Result<String, String> {
        if let Some(id) = &self.zone_id {
            return Ok(id.clone());
        }
        let path = format!("/zones?name={}", encode(&self.zone));
        let value = self.get(http, &path)?;
        let id = value["result"]
            .get(0)
            .and_then(|zone| zone["id"].as_str())
            .ok_or_else(|| format!("{}: zone {} not found", self.label, self.zone))?;
        self.zone_id = Some(id.to_string());
        Ok(id.to_string())
    }

    /// Look the record up in the cloud. Never cached: the dashboard may have
    /// deleted or edited it since the last cycle.
    fn existing(&self, http: &Http, zone_id: &str) -> Result<Option<Existing>, String> {
        let path = format!(
            "/zones/{zone_id}/dns_records?type={}&name={}",
            self.record_type.as_str(),
            encode(&self.fqdn())
        );
        let value = self.get(http, &path)?;
        let Some(record) = value["result"].get(0) else {
            return Ok(None);
        };
        Ok(Some(Existing {
            id: record["id"].as_str().unwrap_or_default().to_string(),
            value: record["content"].as_str().unwrap_or_default().to_string(),
        }))
    }
}

impl Provider for Cloudflare {
    fn label(&self) -> &str {
        &self.label
    }

    fn record_type(&self) -> RecordType {
        self.record_type
    }

    fn upsert(&mut self, http: &Http, ip: &str) -> Result<Applied, String> {
        let zone_id = self.zone_id(http)?;
        let name = self.fqdn();
        match self.existing(http, &zone_id)? {
            Some(existing) => {
                if existing.value == ip {
                    return Ok(Applied::Unchanged);
                }
                // No `proxied` here: keep whatever the record already had.
                let body = json!({
                    "type": self.record_type.as_str(),
                    "name": name,
                    "content": ip,
                    "ttl": self.ttl,
                });
                self.patch(
                    http,
                    &format!("/zones/{zone_id}/dns_records/{}", existing.id),
                    body,
                )?;
                Ok(Applied::Updated)
            }
            None => {
                let body = json!({
                    "type": self.record_type.as_str(),
                    "name": name,
                    "content": ip,
                    "ttl": self.ttl,
                    "proxied": false,
                });
                self.post(http, &format!("/zones/{zone_id}/dns_records"), body)?;
                Ok(Applied::Updated)
            }
        }
    }
}

/// The record as the cloud reports it.
struct Existing {
    id: String,
    value: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(record: &str) -> ProviderCfg {
        ProviderCfg {
            kind: "cloudflare".into(),
            zone: "example.com".into(),
            record: record.into(),
            records: Vec::new(),
            alias: Some("home".into()),
            record_type: Some("AAAA".into()),
            ttl: 0,
            token: Some("secret".into()),
            access_key: None,
            access_secret: None,
            region: None,
        }
    }

    #[test]
    fn rejects_an_empty_token() {
        let mut cfg = cfg("home");
        cfg.token = Some(String::new());
        assert!(Cloudflare::new(&cfg, RecordType::Aaaa, "home", "home".into()).is_err());
    }

    #[test]
    fn apex_and_wildcard_names() {
        let apex = Cloudflare::new(&cfg("@"), RecordType::A, "@", "apex".into()).unwrap();
        assert_eq!(apex.fqdn(), "example.com");

        let wildcard = Cloudflare::new(&cfg("*"), RecordType::A, "*", "wild".into()).unwrap();
        assert_eq!(wildcard.fqdn(), "*.example.com");

        let sub = Cloudflare::new(
            &cfg("office.dns"),
            RecordType::A,
            "office.dns",
            "sub".into(),
        )
        .unwrap();
        assert_eq!(sub.fqdn(), "office.dns.example.com");
    }

    #[test]
    fn ttl_zero_is_automatic() {
        let provider =
            Cloudflare::new(&cfg("home"), RecordType::Aaaa, "home", "home".into()).unwrap();
        assert_eq!(provider.ttl, 1);
    }
}
