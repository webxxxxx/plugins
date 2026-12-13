use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

/// The active settings for the converter.
///
/// Both fields are optional in `config/config.json`; an absent file means the
/// packaged defaults, so a fresh install converts documents without anyone
/// opening the settings dialog first.
#[derive(Debug, Clone)]
pub struct Config {
    /// When set, relative document paths resolve below this directory and an
    /// absolute path outside it is refused. Empty means "no path boundary".
    pub read_root: Option<PathBuf>,
    /// Refuse documents larger than this many bytes. `anydoc` reads the whole
    /// file into memory, so the cap is the memory guard as well.
    pub max_bytes: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            read_root: None,
            max_bytes: 64 * 1024 * 1024,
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

        if let Some(value) = object.get("read_root") {
            let text = value
                .as_str()
                .ok_or_else(|| format!("{}: read_root must be a string", path.display()))?;
            if !text.trim().is_empty() {
                config.read_root = Some(PathBuf::from(text.trim()));
            }
        }

        if let Some(value) = object.get("max_bytes") {
            let bytes = value
                .as_u64()
                .ok_or_else(|| format!("{}: max_bytes must be an integer", path.display()))?;
            if !(1024..=1024 * 1024 * 1024).contains(&bytes) {
                return Err(format!(
                    "{}: max_bytes must be between 1024 and 1073741824",
                    path.display()
                ));
            }
            config.max_bytes = bytes;
        }

        Ok(config)
    }

    pub fn summary(&self) -> String {
        format!(
            "anydoc config ok: read_root={}, max_bytes={}",
            self.read_root
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "(none)".to_string()),
            self.max_bytes
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_config_keeps_the_packaged_defaults() {
        let config = Config::parse("{}", Path::new("config.json")).expect("empty");
        assert!(config.read_root.is_none());
        assert_eq!(config.max_bytes, 64 * 1024 * 1024);
    }

    #[test]
    fn a_blank_read_root_means_no_boundary() {
        let config = Config::parse(r#"{"read_root":"  "}"#, Path::new("c")).expect("blank");
        assert!(config.read_root.is_none());
    }

    #[test]
    fn a_configured_read_root_is_kept() {
        let config = Config::parse(r#"{"read_root":"docs"}"#, Path::new("c")).expect("root");
        assert_eq!(config.read_root.as_deref(), Some(Path::new("docs")));
    }

    #[test]
    fn an_out_of_range_max_bytes_is_refused() {
        let error = Config::parse(r#"{"max_bytes":10}"#, Path::new("c")).expect_err("too small");
        assert!(error.contains("max_bytes"), "{error}");
    }

    #[test]
    fn a_malformed_config_names_the_file() {
        let error = Config::parse("{", Path::new("svcd.conf.json")).expect_err("bad json");
        assert!(error.starts_with("svcd.conf.json"), "{error}");
    }
}
