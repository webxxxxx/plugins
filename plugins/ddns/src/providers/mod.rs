//! DNS providers. One blocking trait, two implementations, both ported from
//! ddns-rs's async versions.
//!
//! The trait stayed synchronous on purpose: the plugin serves capabilities on
//! worker threads and runs the update cycle on its own thread, so there is
//! nothing to await. That deleted `async-trait`, `tokio` and the `OnceCell`
//! interior mutability — a provider is owned by one thread and caches its zone
//! and record ids in plain `Option<String>` fields.

pub mod aliyun;
pub mod cloudflare;

use crate::config::{Family, ProviderCfg};
use crate::http::Http;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RecordType {
    A,
    Aaaa,
}

impl RecordType {
    pub fn as_str(self) -> &'static str {
        match self {
            RecordType::A => "A",
            RecordType::Aaaa => "AAAA",
        }
    }

    pub fn family(self) -> Family {
        match self {
            RecordType::A => Family::V4,
            RecordType::Aaaa => Family::V6,
        }
    }
}

impl From<Family> for RecordType {
    fn from(family: Family) -> Self {
        match family {
            Family::V4 => RecordType::A,
            Family::V6 => RecordType::Aaaa,
        }
    }
}

/// What one `upsert` actually did.
///
/// `Unchanged` still costs a read: the record is checked against the cloud every
/// cycle, because it may have been deleted or edited in the console behind our
/// back. Skipping the read entirely is what made a manual delete invisible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    Updated,
    Unchanged,
}

/// One configured record. `upsert` is idempotent: create when missing, update
/// when the value differs, and leave it alone when it already matches.
pub trait Provider: Send {
    fn label(&self) -> &str;
    fn record_type(&self) -> RecordType;
    fn upsert(&mut self, http: &Http, ip: &str) -> Result<Applied, String>;
}

/// Expand one `[[provider]]` block into one provider per record name.
///
/// A block with `records = ["@", "office", "*"]` becomes three independent
/// providers sharing the credentials and the `record_type`; each keeps its own
/// cached zone/record id.
pub fn build(cfg: &ProviderCfg) -> Result<Vec<Box<dyn Provider>>, String> {
    let record_type = RecordType::from(cfg.family());
    let names = cfg.names();
    if names.is_empty() {
        return Err(format!("{}: no record name", cfg.label()));
    }
    let single = names.len() == 1;

    let mut built: Vec<Box<dyn Provider>> = Vec::with_capacity(names.len());
    for name in &names {
        let label = cfg.label_for(name, single);
        let provider: Box<dyn Provider> = match cfg.kind.as_str() {
            "cloudflare" => Box::new(cloudflare::Cloudflare::new(cfg, record_type, name, label)?),
            "aliyun" => Box::new(aliyun::Aliyun::new(cfg, record_type, name, label)?),
            other => return Err(format!("unknown provider kind `{other}`")),
        };
        built.push(provider);
    }
    Ok(built)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_type_maps_to_family() {
        assert_eq!(RecordType::from(Family::V4), RecordType::A);
        assert_eq!(RecordType::from(Family::V6), RecordType::Aaaa);
        assert_eq!(RecordType::Aaaa.as_str(), "AAAA");
    }
}
