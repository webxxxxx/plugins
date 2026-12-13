use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

/// The active settings for the OCR service.
///
/// All fields are optional in `config/config.json`; an absent file means the
/// packaged defaults, so a fresh install can run without the user opening the
/// settings dialog first.
#[derive(Debug, Clone)]
pub struct Config {
    /// A directory containing the Indra model files. Empty means "use the
    /// models bundled in `payload/models/indra-ocr`".
    pub models_dir: Option<PathBuf>,
    /// Read lines that contain math as inline LaTeX. Needs the math models.
    pub math: bool,
    /// Keep page headers and footers in the Markdown.
    pub keep_furniture: bool,
    /// Rebuild tables from the order model's row/column/cell heads.
    pub table_heads: bool,
    /// CPU workers inside one OCR call. Each worker owns a copy of every ONNX
    /// session, so this multiplies memory use.
    pub workers: usize,
    /// When set, relative image/PDF paths resolve below this directory and an
    /// absolute path outside it is refused. Empty means "no path boundary".
    pub read_root: Option<PathBuf>,
    /// Rasterization resolution for PDF input. 72 dpi is the PDF unit, so this
    /// is also the scale factor: 200 dpi renders a page about 2.8x larger.
    pub pdf_dpi: u32,
    /// Refuse a PDF whose page count exceeds this unless the caller names the
    /// pages they want. Each page is rasterized and read on its own.
    pub pdf_max_pages: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            models_dir: None,
            math: false,
            keep_furniture: false,
            table_heads: false,
            workers: 1,
            read_root: None,
            pdf_dpi: 200,
            pdf_max_pages: 40,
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

        if let Some(value) = object.get("models_dir") {
            let text = value
                .as_str()
                .ok_or_else(|| format!("{}: models_dir must be a string", path.display()))?;
            if !text.trim().is_empty() {
                config.models_dir = Some(PathBuf::from(text.trim()));
            }
        }
        if let Some(value) = object.get("read_root") {
            let text = value
                .as_str()
                .ok_or_else(|| format!("{}: read_root must be a string", path.display()))?;
            if !text.trim().is_empty() {
                config.read_root = Some(PathBuf::from(text.trim()));
            }
        }
        if let Some(value) = object.get("math") {
            config.math = value
                .as_bool()
                .ok_or_else(|| format!("{}: math must be a boolean", path.display()))?;
        }
        if let Some(value) = object.get("keep_furniture") {
            config.keep_furniture = value
                .as_bool()
                .ok_or_else(|| format!("{}: keep_furniture must be a boolean", path.display()))?;
        }
        if let Some(value) = object.get("table_heads") {
            config.table_heads = value
                .as_bool()
                .ok_or_else(|| format!("{}: table_heads must be a boolean", path.display()))?;
        }
        if let Some(value) = object.get("workers") {
            let workers = value
                .as_u64()
                .ok_or_else(|| format!("{}: workers must be an integer", path.display()))?;
            if !(1..=8).contains(&workers) {
                return Err(format!("{}: workers must be 1..=8", path.display()));
            }
            config.workers = workers as usize;
        }
        if let Some(value) = object.get("pdf_dpi") {
            let dpi = value
                .as_u64()
                .ok_or_else(|| format!("{}: pdf_dpi must be an integer", path.display()))?;
            if !(72..=600).contains(&dpi) {
                return Err(format!("{}: pdf_dpi must be 72..=600", path.display()));
            }
            config.pdf_dpi = dpi as u32;
        }
        if let Some(value) = object.get("pdf_max_pages") {
            let pages = value
                .as_u64()
                .ok_or_else(|| format!("{}: pdf_max_pages must be an integer", path.display()))?;
            if !(1..=2000).contains(&pages) {
                return Err(format!(
                    "{}: pdf_max_pages must be 1..=2000",
                    path.display()
                ));
            }
            config.pdf_max_pages = pages as usize;
        }
        Ok(config)
    }

    pub fn summary(&self) -> String {
        let models = self
            .models_dir
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "bundled".to_string());
        format!(
            "models={models}; math={}; keep_furniture={}; table_heads={}; workers={}; pdf_dpi={}; pdf_max_pages={}; read_root={}",
            self.math,
            self.keep_furniture,
            self.table_heads,
            self.workers,
            self.pdf_dpi,
            self.pdf_max_pages,
            self.read_root
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "(any)".to_string())
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        let config = Config::default();
        assert_eq!(config.workers, 1);
        assert_eq!(config.pdf_dpi, 200);
        assert_eq!(config.pdf_max_pages, 40);
        assert!(!config.math);
        assert!(config.models_dir.is_none());
    }

    #[test]
    fn parses_the_documented_keys() {
        let config = Config::parse(
            r#"{
                "models_dir": " D:\\models\\indra ",
                "math": true,
                "keep_furniture": true,
                "table_heads": true,
                "workers": 4,
                "read_root": "D:\\inbox",
                "pdf_dpi": 300,
                "pdf_max_pages": 10
            }"#,
            Path::new("config.json"),
        )
        .expect("config parses");
        assert_eq!(config.workers, 4);
        assert!(config.math);
        assert!(config.keep_furniture);
        assert!(config.table_heads);
        assert_eq!(
            config.models_dir.unwrap(),
            PathBuf::from("D:\\models\\indra")
        );
        assert_eq!(config.read_root.unwrap(), PathBuf::from("D:\\inbox"));
        assert_eq!(config.pdf_dpi, 300);
        assert_eq!(config.pdf_max_pages, 10);
    }

    #[test]
    fn rejects_a_zero_worker_count() {
        let error = Config::parse(r#"{"workers":0}"#, Path::new("config.json"))
            .expect_err("zero workers is invalid");
        assert!(error.contains("workers"), "{error}");
    }

    #[test]
    fn an_empty_models_dir_means_bundled() {
        let config = Config::parse(r#"{"models_dir":""}"#, Path::new("config.json"))
            .expect("empty models_dir is the default");
        assert!(config.models_dir.is_none());
    }
}
