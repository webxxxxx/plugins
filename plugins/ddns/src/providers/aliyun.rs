//! Aliyun DNS (AliDNS) — ported from `ddns-rs/crates/ddns-provider-aliyun`.
//!
//! The signing scheme is the RPC v1 HMAC-SHA1 one (the `ddns-rs` version, not
//! ACS3): common params + sorted canonical query + `GET&%2F&<encoded query>`,
//! signed with `access_secret + "&"`, base64-encoded into the URL.
//!
//! Behaviour changes:
//! * the endpoint is the documented `alidns.aliyuncs.com`, not the generic
//!   `aliyun.aliyuncs.com` the original used;
//! * no `DescribeDomainInfo` round-trip. It only existed to read a `DomainId`
//!   this code never used, and it made the provider fail when the field came
//!   back as a number;
//! * `DescribeSubDomainRecords` results are matched by `RR` **and** `Type`
//!   instead of taking `Record[0]`. The API happily returns the `A` record of a
//!   name you asked the `AAAA` for, and updating that id into an `AAAA` earns
//!   `DomainRecordDuplicate`;
//! * `record = "@"` is the apex (`RR=@`, subdomain = the zone), `*` is the
//!   wildcard;
//! * a duplicate on create falls back to an exact `DescribeDomainRecords`
//!   lookup and updates that id — wildcard records are not always visible to
//!   `DescribeSubDomainRecords`.

use super::{Applied, Provider, RecordType};
use crate::config::ProviderCfg;
use crate::http::Http;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use chrono::Utc;
use hmac::{Hmac, Mac};
use serde_json::Value;
use sha1::Sha1;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type HmacSha1 = Hmac<Sha1>;

const ENDPOINT: &str = "https://alidns.aliyuncs.com/";
const API_VERSION: &str = "2015-01-09";
const TIMEOUT: Duration = Duration::from_secs(15);

pub struct Aliyun {
    label: String,
    zone: String,
    name: String,
    record_type: RecordType,
    ttl: u32,
    access_key: String,
    access_secret: String,
}

impl Aliyun {
    pub fn new(
        cfg: &ProviderCfg,
        record_type: RecordType,
        name: &str,
        label: String,
    ) -> Result<Self, String> {
        let access_key = cfg.access_key.clone().unwrap_or_default();
        let access_secret = cfg.access_secret.clone().unwrap_or_default();
        if access_key.is_empty() || access_secret.is_empty() {
            return Err(format!("{label}: access_key/access_secret are empty"));
        }
        Ok(Self {
            label,
            zone: cfg.zone.clone(),
            name: name.to_string(),
            record_type,
            ttl: cfg.ttl(),
            access_key,
            access_secret,
        })
    }

    /// The `RR` value: `@` for the apex, otherwise the name as configured.
    fn rr(&self) -> String {
        let name = self.name.trim();
        if name.is_empty() {
            "@".to_string()
        } else {
            name.to_string()
        }
    }

    fn subdomain(&self) -> String {
        let rr = self.rr();
        if rr == "@" {
            self.zone.clone()
        } else {
            format!("{rr}.{}", self.zone)
        }
    }

    fn call(&self, http: &Http, params: BTreeMap<String, String>) -> Result<Value, String> {
        let params = self.signed_params(params);
        let canonical = crate::config::canonical_query(&params);
        let string_to_sign = format!("GET&%2F&{}", crate::config::encode(&canonical));
        let signature = sign(&self.access_secret, &string_to_sign);
        let url = format!(
            "{ENDPOINT}?Signature={}&{canonical}",
            crate::config::encode(&signature)
        );
        let value = http
            .json("GET", &url, &[], None, TIMEOUT)
            .map_err(|error| self.explain(error))?;
        if let Some(message) = value["Message"].as_str() {
            let code = value["Code"].as_str().unwrap_or("error");
            return Err(self.explain(format!("{}: {code}: {message}", self.label)));
        }
        Ok(value)
    }

    fn signed_params(&self, mut params: BTreeMap<String, String>) -> BTreeMap<String, String> {
        params.insert("Format".into(), "JSON".into());
        params.insert("Version".into(), API_VERSION.into());
        params.insert("AccessKeyId".into(), self.access_key.clone());
        params.insert(
            "Timestamp".into(),
            Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        );
        params.insert("SignatureMethod".into(), "HMAC-SHA1".into());
        params.insert("SignatureVersion".into(), "1.0".into());
        params.insert("SignatureNonce".into(), nonce());
        params
    }

    /// Turn Aliyun's error envelope into something actionable.
    ///
    /// The raw error is several hundred bytes of signed URL followed by JSON;
    /// the useful part is the `Code`, and the codes people actually hit have a
    /// single likely cause each.
    fn explain(&self, error: String) -> String {
        if error.contains("InvalidDomainName.NoExist") {
            return format!(
                "{}: 阿里云云解析里没有 `{}`（InvalidDomainName.NoExist）。\
                 `zone` 要填云解析列表里的主域名，子域放进 `record`——\
                 比如 zone = \"example.com\"、record = \"office.dns\"；\
                 域名没接入云解析也会报这个错",
                self.label, self.zone
            );
        }
        if error.contains("SignatureDoesNotMatch") {
            return format!("{}: 签名不匹配，检查 access_secret", self.label);
        }
        if error.contains("InvalidAccessKeyId") {
            return format!("{}: access_key 无效或不属于这个账号", self.label);
        }
        if error.contains("DomainRecordDuplicate") {
            return format!(
                "{}: 阿里云报冲突：`{}` 上已有同类型记录（DomainRecordDuplicate）",
                self.label,
                self.subdomain()
            );
        }
        error
    }

    /// Params for the sub-domain lookup.
    ///
    /// `DomainName` is not optional in practice: without it the API answers
    /// with an empty list, every cycle then tries to create a record that
    /// already exists, and the second run dies with `DomainRecordDuplicate`.
    fn subdomain_lookup(&self) -> BTreeMap<String, String> {
        let mut params = BTreeMap::new();
        params.insert("Action".into(), "DescribeSubDomainRecords".into());
        params.insert("DomainName".into(), self.zone.clone());
        params.insert("SubDomain".into(), self.subdomain());
        params.insert("Type".into(), self.record_type.as_str().into());
        params
    }

    /// Look the record up in the cloud. Never cached: the console may have
    /// deleted or edited it since the last cycle.
    fn existing(&self, http: &Http) -> Result<Option<Existing>, String> {
        let value = self.call(http, self.subdomain_lookup())?;

        let rr = self.rr();
        // A CNAME owns the whole name: no A/AAAA can be added next to it, and
        // saying so now beats a `DomainRecordDuplicate` three retries later.
        if let Some(conflict) = value["DomainRecords"]["Record"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|record| {
                record["RR"].as_str() == Some(rr.as_str())
                    && record["Type"].as_str() == Some("CNAME")
            })
        {
            let value = conflict["Value"].as_str().unwrap_or("?");
            return Err(format!(
                "{}: `{}` 上已有 CNAME 记录（→ {value}）；CNAME 独占这个名字，\
                 A/AAAA 不能与它共存，请先在云解析控制台删掉它或换个名字",
                self.label,
                self.subdomain()
            ));
        }
        Ok(pick_record(&value, &rr, self.record_type))
    }

    /// Exact `RR` lookup used when a create reported a duplicate.
    fn existing_by_keyword(&self, http: &Http) -> Result<Option<Existing>, String> {
        let mut params = BTreeMap::new();
        params.insert("Action".into(), "DescribeDomainRecords".into());
        params.insert("DomainName".into(), self.zone.clone());
        params.insert("RRKeyWord".into(), self.rr());
        params.insert("SearchMode".into(), "EXACT".into());
        params.insert("Type".into(), self.record_type.as_str().into());
        let value = self.call(http, params)?;
        Ok(pick_record(&value, &self.rr(), self.record_type))
    }

    /// What is actually sitting on this name? Used to explain a duplicate the
    /// lookup could not resolve, instead of guessing.
    fn describe_existing(&self, http: &Http) -> String {
        let mut params = BTreeMap::new();
        params.insert("Action".into(), "DescribeSubDomainRecords".into());
        params.insert("DomainName".into(), self.zone.clone());
        params.insert("SubDomain".into(), self.subdomain());
        let rr = self.rr();
        let mut records: Vec<Value> = Vec::new();

        if let Ok(value) = self.call(http, params) {
            records = value["DomainRecords"]["Record"]
                .as_array()
                .cloned()
                .unwrap_or_default();
        }
        if records.is_empty() {
            // The sub-domain view came back empty: ask for the whole zone by
            // keyword instead, which uses a different index server-side.
            let mut params = BTreeMap::new();
            params.insert("Action".into(), "DescribeDomainRecords".into());
            params.insert("DomainName".into(), self.zone.clone());
            params.insert("RRKeyWord".into(), rr.clone());
            if let Ok(value) = self.call(http, params) {
                records = value["DomainRecords"]["Record"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|record| {
                        record["RR"]
                            .as_str()
                            .map(|name| name.eq_ignore_ascii_case(&rr))
                            .unwrap_or(false)
                    })
                    .collect();
            }
        }

        if records.is_empty() {
            return "（两个查询接口在这个名字下都没有返回记录；名字可能被 CNAME 或子域委派占用）"
                .to_string();
        }
        let found: Vec<String> = records
            .iter()
            .take(5)
            .map(|record| {
                format!(
                    "{} {} = {} (id={}, line={})",
                    record["RR"].as_str().unwrap_or("?"),
                    record["Type"].as_str().unwrap_or("?"),
                    record["Value"].as_str().unwrap_or("?"),
                    record["RecordId"].as_str().unwrap_or("?"),
                    record["Line"].as_str().unwrap_or("?"),
                )
            })
            .collect();
        format!("（现有记录：{}）", found.join("；"))
    }

    fn add(&self, http: &Http, ip: &str) -> Result<(), String> {
        let mut params = BTreeMap::new();
        params.insert("Action".into(), "AddDomainRecord".into());
        params.insert("DomainName".into(), self.zone.clone());
        params.insert("RR".into(), self.rr());
        params.insert("Type".into(), self.record_type.as_str().into());
        params.insert("Value".into(), ip.to_string());
        params.insert("TTL".into(), self.ttl.to_string());
        self.call(http, params)?;
        Ok(())
    }

    fn update(&self, http: &Http, record_id: &str, ip: &str) -> Result<(), String> {
        let mut params = BTreeMap::new();
        params.insert("Action".into(), "UpdateDomainRecord".into());
        params.insert("RecordId".into(), record_id.to_string());
        params.insert("RR".into(), self.rr());
        params.insert("Type".into(), self.record_type.as_str().into());
        params.insert("Value".into(), ip.to_string());
        params.insert("TTL".into(), self.ttl.to_string());
        self.call(http, params)?;
        Ok(())
    }
}

/// The record disappeared between the lookup and the write (deleted in the
/// console, say) — the caller should create it again.
fn record_vanished(error: &str) -> bool {
    error.contains("InvalidRecordId")
        || error.contains("RecordNotExist")
        || error.contains("DomainRecord.NotExist")
}

/// A record we already own: its id and what it points at right now.
#[derive(Debug, PartialEq, Eq)]
struct Existing {
    id: String,
    value: String,
}

/// First record whose `RR` and `Type` both match — never blindly `Record[0]`.
fn pick_record(value: &Value, rr: &str, record_type: RecordType) -> Option<Existing> {
    let record = value["DomainRecords"]["Record"]
        .as_array()?
        .iter()
        .find(|record| {
            record["RR"].as_str() == Some(rr)
                && record["Type"].as_str() == Some(record_type.as_str())
        })?;
    Some(Existing {
        id: record["RecordId"].as_str()?.to_string(),
        value: record["Value"].as_str().unwrap_or_default().to_string(),
    })
}

impl Provider for Aliyun {
    fn label(&self) -> &str {
        &self.label
    }

    fn record_type(&self) -> RecordType {
        self.record_type
    }

    fn upsert(&mut self, http: &Http, ip: &str) -> Result<Applied, String> {
        if let Some(existing) = self.existing(http)? {
            // Aliyun reports `DomainRecordDuplicate` for an update that changes
            // nothing, so a matching value must be a success without a request.
            if existing.value == ip {
                return Ok(Applied::Unchanged);
            }
            return match self.update(http, &existing.id, ip) {
                Ok(()) => Ok(Applied::Updated),
                // Deleted between the lookup and the update: recreate it.
                Err(error) if record_vanished(&error) => {
                    self.add(http, ip)?;
                    Ok(Applied::Updated)
                }
                Err(error) => Err(error),
            };
        }
        match self.add(http, ip) {
            Ok(()) => Ok(Applied::Updated),
            Err(error) if error.contains("DomainRecordDuplicate") => {
                // Someone else's record (or a wildcard) is already there.
                match self.existing_by_keyword(http)? {
                    Some(existing) if existing.value == ip => Ok(Applied::Unchanged),
                    Some(existing) => {
                        self.update(http, &existing.id, ip)?;
                        Ok(Applied::Updated)
                    }
                    None => Err(format!(
                        "{}: `{}` 上已存在同名记录，但两种查询都拿不到它的 RecordId —— {}",
                        self.label,
                        self.subdomain(),
                        self.describe_existing(http)
                    )),
                }
            }
            Err(error) => Err(error),
        }
    }
}

/// HMAC-SHA1 with `<secret>&` as the key, base64-encoded — Aliyun RPC v1.
fn sign(access_secret: &str, string_to_sign: &str) -> String {
    let mut mac = HmacSha1::new_from_slice(format!("{access_secret}&").as_bytes())
        .expect("HMAC accepts any key length");
    mac.update(string_to_sign.as_bytes());
    BASE64.encode(mac.finalize().into_bytes())
}

fn nonce() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() as u64)
        .unwrap_or(0);
    format!(
        "{nanos:x}{:x}{:x}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(record: &str) -> ProviderCfg {
        ProviderCfg {
            kind: "aliyun".into(),
            zone: "example.com".into(),
            record: record.into(),
            records: Vec::new(),
            alias: None,
            record_type: Some("A".into()),
            ttl: 0,
            token: None,
            access_key: Some("key".into()),
            access_secret: Some("secret".into()),
            region: Some("cn-hangzhou".into()),
        }
    }

    /// RFC 2202, test case 2: the only part of the signature we can check
    /// without calling Aliyun.
    #[test]
    fn hmac_sha1_matches_rfc2202() {
        let mut mac = HmacSha1::new_from_slice(b"Jefe").unwrap();
        mac.update(b"what do ya want for nothing?");
        let hex: String = mac
            .finalize()
            .into_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(hex, "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79");
    }

    #[test]
    fn string_to_sign_is_stable_for_fixed_params() {
        let provider = Aliyun::new(&cfg("home"), RecordType::A, "home", "home".into()).unwrap();
        let mut params = BTreeMap::new();
        params.insert("Action".to_string(), "DescribeSubDomainRecords".to_string());
        params.insert("SubDomain".to_string(), "home.example.com".to_string());
        let mut signed = provider.signed_params(params);
        // Pinned so a reordering or an encoding change cannot slip through.
        signed.insert("Timestamp".into(), "2026-01-01T00:00:00Z".into());
        signed.insert("SignatureNonce".into(), "deadbeef".into());
        let canonical = crate::config::canonical_query(&signed);
        let string_to_sign = format!("GET&%2F&{}", crate::config::encode(&canonical));
        // The canonical query is escaped, then escaped *again* into the
        // string-to-sign — that is why `:` shows up as `%253A` here.
        assert_eq!(
            string_to_sign,
            "GET&%2F&AccessKeyId%3Dkey%26Action%3DDescribeSubDomainRecords%26Format%3DJSON%26SignatureMethod%3DHMAC-SHA1%26SignatureNonce%3Ddeadbeef%26SignatureVersion%3D1.0%26SubDomain%3Dhome.example.com%26Timestamp%3D2026-01-01T00%253A00%253A00Z%26Version%3D2015-01-09"
        );
    }

    #[test]
    fn apex_and_wildcard_names() {
        let apex = Aliyun::new(&cfg("@"), RecordType::A, "@", "apex".into()).unwrap();
        assert_eq!(apex.rr(), "@");
        assert_eq!(apex.subdomain(), "example.com");

        let wildcard = Aliyun::new(&cfg("*"), RecordType::Aaaa, "*", "wild".into()).unwrap();
        assert_eq!(wildcard.rr(), "*");
        assert_eq!(wildcard.subdomain(), "*.example.com");
    }

    /// The bug that produced a real `DomainRecordDuplicate`: the response holds
    /// an `A` and an `AAAA` for the same name, and `Record[0]` is the wrong one.
    #[test]
    fn picks_the_record_with_the_right_type() {
        let value = serde_json::json!({
            "DomainRecords": { "Record": [
                { "RR": "dns", "Type": "A", "RecordId": "111", "Value": "1.2.3.4" },
                { "RR": "dns", "Type": "AAAA", "RecordId": "222", "Value": "240e::1" },
                { "RR": "other", "Type": "AAAA", "RecordId": "333", "Value": "240e::2" }
            ]}
        });
        let picked = pick_record(&value, "dns", RecordType::Aaaa).unwrap();
        assert_eq!(picked.id, "222");
        // The value matters: Aliyun treats a same-value update as a duplicate,
        // so `upsert` skips the request when this matches.
        assert_eq!(picked.value, "240e::1");
        assert_eq!(
            pick_record(&value, "dns", RecordType::A).map(|record| record.id),
            Some("111".to_string())
        );
        assert_eq!(pick_record(&value, "missing", RecordType::A), None);
    }

    /// The regression that cost two rounds: the lookup must name the domain.
    #[test]
    fn subdomain_lookup_sends_the_domain_name() {
        let provider = Aliyun::new(&cfg("dns"), RecordType::Aaaa, "dns", "ali".into()).unwrap();
        let params = provider.subdomain_lookup();
        assert_eq!(
            params.get("DomainName").map(String::as_str),
            Some("example.com")
        );
        assert_eq!(
            params.get("SubDomain").map(String::as_str),
            Some("dns.example.com")
        );
        assert_eq!(params.get("Type").map(String::as_str), Some("AAAA"));
    }

    #[test]
    fn domain_errors_are_explained_without_the_signed_url() {
        let provider = Aliyun::new(&cfg("home"), RecordType::A, "home", "home".into()).unwrap();
        let raw = "https://alidns.aliyuncs.com/?Signature=abc123&Action=AddDomainRecord&AccessKeyId=key: \
                   HTTP 400: {\"Code\":\"InvalidDomainName.NoExist\",\"Message\":\"The specified domain name does not exist.\"}";
        let text = provider.explain(raw.to_string());
        assert!(text.contains("InvalidDomainName.NoExist"));
        assert!(text.contains("example.com"));
        assert!(
            !text.contains("Signature=abc123"),
            "signed URL should not survive"
        );

        // Anything unrecognised passes through untouched.
        assert_eq!(provider.explain("boom".to_string()), "boom");
    }
}
