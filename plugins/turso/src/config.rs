use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

/// The active settings for the Turso plugin.
///
/// All fields are optional in `config/config.json`; an absent file means the
/// packaged defaults, so a fresh install can run without the user opening the
/// settings dialog first.
#[derive(Debug, Clone)]
pub struct Config {
    /// Database file. A relative path resolves under `<plugin>/data`; the
    /// default keeps user data outside the version directory, so an upgrade
    /// never touches it.
    pub db: PathBuf,
    /// How `tursodb` prints result rows: `list` (`a|b`), `pretty` (box table)
    /// or `line` (`col = value`).
    pub format: String,
    /// Hard limit for one `tursodb` process. A runaway query is killed instead
    /// of pinning a worker slot forever.
    pub timeout: u64,
    /// Schema cache lifetime in seconds. 0 disables caching.
    pub schema_cache_ttl: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            db: PathBuf::from("main.db"),
            format: "list".to_string(),
            timeout: 30,
            schema_cache_ttl: 60,
        }
    }
}

impl Config {
    /// Read the live config. A missing file is the packaged default, not an
    /// error; a malformed or unreadable file is an error so the host does not
    /// silently run with settings the user did not choose.
    pub fn load(path: Option<&Path>) -> Result<Self, String> {
        let Some(path) = path else {
            return Ok(Self::default());
        };
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text, path),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    /// The `--check-config` path: the candidate must exist, so a missing file
    /// cannot pass by falling back to defaults.
    pub fn check(path: &Path) -> Result<Self, String> {
        let text =
            fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        Self::parse(&text, path)
    }

    fn parse(text: &str, path: &Path) -> Result<Self, String> {
        let value: Value =
            serde_json::from_str(text).map_err(|error| format!("{}: {error}", path.display()))?;
        let object = value
            .as_object()
            .ok_or_else(|| format!("{}: config must be a JSON object", path.display()))?;
        let mut config = Self::default();

        if let Some(value) = object.get("db") {
            let text = value
                .as_str()
                .ok_or_else(|| format!("{}: db must be a string", path.display()))?;
            let text = text.trim();
            if text.is_empty() {
                return Err(format!("{}: db must not be empty", path.display()));
            }
            config.db = PathBuf::from(text);
        }
        if let Some(value) = object.get("format") {
            let text = value
                .as_str()
                .ok_or_else(|| format!("{}: format must be a string", path.display()))?;
            if !matches!(text, "list" | "pretty" | "line") {
                return Err(format!(
                    "{}: format must be list, pretty or line",
                    path.display()
                ));
            }
            config.format = text.to_string();
        }
        if let Some(value) = object.get("timeout") {
            let seconds = value
                .as_u64()
                .ok_or_else(|| format!("{}: timeout must be an integer", path.display()))?;
            if !(1..=300).contains(&seconds) {
                return Err(format!("{}: timeout must be 1..=300", path.display()));
            }
            config.timeout = seconds;
        }
        if let Some(value) = object.get("schema_cache_ttl") {
            let seconds = value.as_u64().ok_or_else(|| {
                format!("{}: schema_cache_ttl must be an integer", path.display())
            })?;
            if seconds > 3600 {
                return Err(format!(
                    "{}: schema_cache_ttl must be 0..=3600",
                    path.display()
                ));
            }
            config.schema_cache_ttl = seconds;
        }
        Ok(config)
    }

    pub fn summary(&self) -> String {
        format!(
            "db={}; format={}; timeout={}s; schema_cache_ttl={}s",
            self.db.display(),
            self.format,
            self.timeout,
            self.schema_cache_ttl
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        let config = Config::default();
        assert_eq!(config.db, PathBuf::from("main.db"));
        assert_eq!(config.format, "list");
        assert_eq!(config.timeout, 30);
        assert_eq!(config.schema_cache_ttl, 60);
    }

    #[test]
    fn parses_the_documented_keys() {
        let config = Config::parse(
            r#"{ "db": "notes.db", "format": "pretty", "timeout": 5, "schema_cache_ttl": 10 }"#,
            Path::new("config.json"),
        )
        .expect("config parses");
        assert_eq!(config.db, PathBuf::from("notes.db"));
        assert_eq!(config.format, "pretty");
        assert_eq!(config.timeout, 5);
        assert_eq!(config.schema_cache_ttl, 10);
    }

    #[test]
    fn rejects_a_schema_cache_ttl_over_an_hour() {
        let error = Config::parse(r#"{"schema_cache_ttl":3601}"#, Path::new("config.json"))
            .expect_err("oversized ttl is invalid");
        assert!(error.contains("schema_cache_ttl"), "{error}");
    }

    #[test]
    fn rejects_a_zero_timeout() {
        let error = Config::parse(r#"{"timeout":0}"#, Path::new("config.json"))
            .expect_err("zero timeout is invalid");
        assert!(error.contains("timeout"), "{error}");
    }

    #[test]
    fn rejects_an_unknown_format() {
        let error = Config::parse(r#"{"format":"csv"}"#, Path::new("config.json"))
            .expect_err("csv is not a tursodb output mode");
        assert!(error.contains("format"), "{error}");
    }
}
