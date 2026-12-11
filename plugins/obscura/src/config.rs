//! 插件自己的配置。
//!
//! 活动配置由宿主写在 `<SVCD_PLUGIN_DIR>/config`，模板与 schema 在包里（manifest
//! 的 `config` / `configSchema` 指路）。`configCheck` 运行时宿主把候选文件放在
//! `config.tmp.<pid>` 并通过 `SVCD_CONFIG` 指过来，所以这里优先读该环境变量；
//! 正常服务进程没有 `SVCD_CONFIG`，退回到插件目录下的 `config`。
//!
//! 配置在每次 `crawl_start` 时重新读取，改完配置不需要重启插件；正在跑的任务
//! 使用启动时的快照。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// 页面 HTML 的输出上限。比单个资源的上限大，防止一个异常页面把内存吃满。
pub const MAX_PAGE_BYTES: usize = 16 * 1024 * 1024;

pub const WAIT_UNTIL: [&str; 4] = ["domcontentloaded", "load", "networkidle2", "networkidle0"];

fn default_threads() -> usize {
    2
}
fn default_queue_size() -> usize {
    256
}
fn default_output_root() -> String {
    "mirrors".to_string()
}
fn default_max_pages() -> usize {
    500
}
fn default_max_depth() -> u32 {
    5
}
fn default_page_timeout_secs() -> u64 {
    60
}
fn default_asset_timeout_secs() -> u64 {
    20
}
fn default_wait_until() -> String {
    "networkidle0".to_string()
}
fn default_wait_secs() -> u64 {
    3
}
fn default_allow_private_network() -> bool {
    true
}
fn default_sync_wait_secs() -> u64 {
    15
}
fn default_download_assets() -> bool {
    true
}
fn default_max_asset_bytes() -> u64 {
    10 * 1024 * 1024
}
fn default_max_total_mib() -> u64 {
    2048
}
fn default_obscura_path() -> String {
    "payload/bin/obscura-engine".to_string()
}
fn default_font_dirs() -> Vec<String> {
    Vec::new()
}

/// 包内自带的中文字体目录；`font_dirs` 为空时用它，保证截图不出现方框。
pub const BUNDLED_FONT_DIR: &str = "payload/fonts";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_threads")]
    pub threads: usize,
    #[serde(default = "default_queue_size")]
    pub queue_size: usize,
    #[serde(default = "default_output_root")]
    pub output_root: String,
    #[serde(default = "default_max_pages")]
    pub max_pages: usize,
    #[serde(default = "default_max_depth")]
    pub max_depth: u32,
    #[serde(default = "default_page_timeout_secs")]
    pub page_timeout_secs: u64,
    #[serde(default = "default_asset_timeout_secs")]
    pub asset_timeout_secs: u64,
    #[serde(default = "default_wait_until")]
    pub wait_until: String,
    #[serde(default = "default_wait_secs")]
    pub wait_secs: u64,
    #[serde(default = "default_sync_wait_secs")]
    pub sync_wait_secs: u64,
    #[serde(default = "default_download_assets")]
    pub download_assets: bool,
    #[serde(default = "default_max_asset_bytes")]
    pub max_asset_bytes: u64,
    #[serde(default = "default_max_total_mib")]
    pub max_total_mib: u64,
    #[serde(default = "default_obscura_path")]
    pub obscura_path: String,
    #[serde(default = "default_font_dirs")]
    pub font_dirs: Vec<String>,
    #[serde(default = "default_allow_private_network")]
    pub allow_private_network: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            threads: default_threads(),
            queue_size: default_queue_size(),
            output_root: default_output_root(),
            max_pages: default_max_pages(),
            max_depth: default_max_depth(),
            page_timeout_secs: default_page_timeout_secs(),
            asset_timeout_secs: default_asset_timeout_secs(),
            wait_until: default_wait_until(),
            wait_secs: default_wait_secs(),
            sync_wait_secs: default_sync_wait_secs(),
            download_assets: default_download_assets(),
            max_asset_bytes: default_max_asset_bytes(),
            max_total_mib: default_max_total_mib(),
            obscura_path: default_obscura_path(),
            font_dirs: default_font_dirs(),
            allow_private_network: default_allow_private_network(),
        }
    }
}

impl Config {
    /// 只做语义校验；不创建目录、不访问网络，`configCheck` 与启动都走它。
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=16).contains(&self.threads) {
            return Err(format!("threads 必须在 1..=16 之间，当前 {}", self.threads));
        }
        if !(1..=10_000).contains(&self.queue_size) {
            return Err(format!(
                "queue_size 必须在 1..=10000 之间，当前 {}",
                self.queue_size
            ));
        }
        if self.output_root.contains('\0') {
            return Err("output_root 不能包含 NUL".to_string());
        }
        if self.output_root.len() > 4096 {
            return Err("output_root 超过 4096 字节".to_string());
        }
        if !(1..=100_000).contains(&self.max_pages) {
            return Err(format!(
                "max_pages 必须在 1..=100000 之间，当前 {}",
                self.max_pages
            ));
        }
        if !(1..=10).contains(&self.max_depth) {
            return Err(format!(
                "max_depth 必须在 1..=10 之间，当前 {}",
                self.max_depth
            ));
        }
        if !(5..=300).contains(&self.page_timeout_secs) {
            return Err(format!(
                "page_timeout_secs 必须在 5..=300 之间，当前 {}",
                self.page_timeout_secs
            ));
        }
        if !(5..=120).contains(&self.asset_timeout_secs) {
            return Err(format!(
                "asset_timeout_secs 必须在 5..=120 之间，当前 {}",
                self.asset_timeout_secs
            ));
        }
        if !WAIT_UNTIL.contains(&self.wait_until.as_str()) {
            return Err(format!(
                "wait_until 必须是 {} 之一，当前 {:?}",
                WAIT_UNTIL.join("/"),
                self.wait_until
            ));
        }
        if self.wait_secs > 60 {
            return Err(format!(
                "wait_secs 必须在 0..=60 之间，当前 {}",
                self.wait_secs
            ));
        }
        if !(1..=25).contains(&self.sync_wait_secs) {
            return Err(format!(
                "sync_wait_secs 必须在 1..=25 之间，当前 {}",
                self.sync_wait_secs
            ));
        }
        if !(1024..=100 * 1024 * 1024).contains(&self.max_asset_bytes) {
            return Err(format!(
                "max_asset_bytes 必须在 1024..=104857600 之间，当前 {}",
                self.max_asset_bytes
            ));
        }
        if !(16..=20_480).contains(&self.max_total_mib) {
            return Err(format!(
                "max_total_mib 必须在 16..=20480 之间，当前 {}",
                self.max_total_mib
            ));
        }
        if self.obscura_path.trim().is_empty() {
            return Err("obscura_path 不能为空".to_string());
        }
        if self.obscura_path.contains('\0') {
            return Err("obscura_path 不能包含 NUL".to_string());
        }
        if self.font_dirs.len() > 8 {
            return Err(format!(
                "font_dirs 最多 8 个目录，当前 {}",
                self.font_dirs.len()
            ));
        }
        for dir in &self.font_dirs {
            let dir = dir.trim();
            if dir.is_empty() {
                return Err("font_dirs 不能包含空路径".to_string());
            }
            if dir.contains('\0') {
                return Err("font_dirs 不能包含 NUL".to_string());
            }
            if dir.len() > 4096 {
                return Err("font_dirs 中单个路径超过 4096 字节".to_string());
            }
        }
        Ok(())
    }

    pub fn max_total_bytes(&self) -> u64 {
        self.max_total_mib.saturating_mul(1024 * 1024)
    }

    /// 读取活动配置；文件不存在表示尚未改过，返回模板默认值。
    pub fn load(plugin_dir: &Path, env_config: Option<&Path>) -> Result<Self, String> {
        let candidates = env_config
            .map(Path::to_path_buf)
            .into_iter()
            .chain(std::iter::once(plugin_dir.join("config")));
        for path in candidates {
            match fs::read_to_string(&path) {
                Ok(text) => {
                    let config: Config = serde_json::from_str(&text)
                        .map_err(|error| format!("{}: {error}", path.display()))?;
                    config.validate()?;
                    return Ok(config);
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(format!("读取 {}: {error}", path.display()));
                }
            }
        }
        let config = Config::default();
        config.validate()?;
        Ok(config)
    }

    /// 把配置里的保存位置解析成绝对目录，并在使用前创建/探测可写。
    pub fn prepare_output_root(&self, data_dir: &Path) -> Result<PathBuf, String> {
        let raw = self.output_root.trim();
        let requested = if raw.is_empty() {
            data_dir.join("mirrors")
        } else {
            let path = Path::new(raw);
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                data_dir.join(path)
            }
        };
        fs::create_dir_all(&requested)
            .map_err(|error| format!("创建保存位置 {}: {error}", requested.display()))?;
        let canonical = fs::canonicalize(&requested)
            .map_err(|error| format!("解析保存位置 {}: {error}", requested.display()))?;
        let probe = canonical.join(format!(".write-probe-{}", std::process::id()));
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&probe)
            .map_err(|error| format!("保存位置 {} 不可写: {error}", canonical.display()))?;
        let _ = fs::remove_file(&probe);
        Ok(without_verbatim(canonical))
    }

    /// 包内自带的 Obscura；相对路径按**当前版本目录**解析。
    ///
    /// 插件目录的布局是 `<plugins>/<id>/<version>/...`，`SVCD_PLUGIN_DIR` 指向
    /// `<plugins>/<id>`；配置里写 `payload/bin/obscura` 时，实际文件
    /// 在 `<plugins>/<id>/<version>/payload/bin/obscura`。
    pub fn obscura_binary(&self, plugin_dir: &Path) -> Result<PathBuf, String> {
        let base = version_dir(plugin_dir);
        let raw = self.obscura_path.trim();
        let path = if raw.is_empty() {
            base.join(default_obscura_path())
        } else {
            let path = Path::new(raw);
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                base.join(path)
            }
        };
        #[cfg(windows)]
        if path.extension().is_none() {
            let with_exe = path.with_extension("exe");
            if with_exe.is_file() {
                return Ok(with_exe);
            }
        }
        let metadata = fs::metadata(&path)
            .map_err(|error| format!("找不到 Obscura 可执行文件 {}: {error}", path.display()))?;
        if !metadata.is_file() {
            return Err(format!("Obscura 不是文件: {}", path.display()));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o111 == 0 {
                return Err(format!(
                    "Obscura 没有执行位: {}（打包时需保留 0755）",
                    path.display()
                ));
            }
        }
        Ok(path)
    }

    /// 截图字体目录（Obscura 的 `--font-dir` 只接受目录）。空列表表示用包内
    /// `payload/fonts`；显式配置时按顺序使用，相对路径按**当前版本目录**解析。
    /// 显式目录不存在会直接报错，避免静默截出方框。
    pub fn font_dir_paths(&self, plugin_dir: &Path) -> Result<Vec<PathBuf>, String> {
        let base = version_dir(plugin_dir);
        if self.font_dirs.is_empty() {
            let bundled = base.join(BUNDLED_FONT_DIR);
            return Ok(if bundled.is_dir() {
                vec![bundled]
            } else {
                Vec::new()
            });
        }
        let mut paths = Vec::with_capacity(self.font_dirs.len());
        for raw in &self.font_dirs {
            let raw = raw.trim();
            let path = Path::new(raw);
            let path = if path.is_absolute() {
                path.to_path_buf()
            } else {
                base.join(path)
            };
            let metadata = fs::metadata(&path).map_err(|error| {
                format!(
                    "找不到截图字体目录 {}: {error}（font_dirs；相对路径按版本目录解析）",
                    path.display()
                )
            })?;
            if !metadata.is_dir() {
                return Err(format!("截图字体路径不是目录: {}", path.display()));
            }
            paths.push(path);
        }
        Ok(paths)
    }
}

/// 当前安装版本目录：优先读 `<plugin_dir>/current`，再退回到可执行文件所在的
/// `.../<version>/payload/bin/<binary>` 结构。
fn version_dir(plugin_dir: &Path) -> PathBuf {
    if let Ok(current) = fs::read_to_string(plugin_dir.join("current")) {
        let current = current.trim();
        if !current.is_empty() {
            let candidate = plugin_dir.join(current);
            if candidate.is_dir() {
                return candidate;
            }
        }
    }
    if let Ok(executable) = std::env::current_exe() {
        if let Ok(executable) = fs::canonicalize(executable) {
            // <version>/payload/bin/<binary>
            if let Some(version) = executable
                .parent()
                .and_then(Path::parent)
                .and_then(Path::parent)
            {
                if version.parent() == Some(plugin_dir) && version.is_dir() {
                    return version.to_path_buf();
                }
            }
        }
    }
    plugin_dir.to_path_buf()
}

/// Windows `canonicalize` returns a verbatim path (`\\?\D:\...`). That prefix
/// is correct for the OS but leaks into capability JSON and the UI; strip it
/// while keeping UNC paths usable (`\\?\UNC\server\share` -> `\\server\share`).
fn without_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix("\\\\?\\UNC\\") {
            return PathBuf::from(format!("\\\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix("\\\\?\\") {
            return PathBuf::from(rest);
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        Config::default().validate().expect("defaults");
    }

    #[test]
    fn rejects_out_of_range_values() {
        let config = Config {
            threads: 0,
            ..Config::default()
        };
        assert!(config.validate().unwrap_err().contains("threads"));
        let config = Config {
            wait_until: "forever".into(),
            ..Config::default()
        };
        assert!(config.validate().unwrap_err().contains("wait_until"));
        let config = Config {
            max_total_mib: 1,
            ..Config::default()
        };
        assert!(config.validate().unwrap_err().contains("max_total_mib"));
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let error = serde_json::from_str::<Config>(r#"{"thread": 2}"#).unwrap_err();
        assert!(error.to_string().contains("thread"));
    }

    #[test]
    fn version_dir_follows_current() {
        let dir = std::env::temp_dir().join(format!("obscura-version-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("0.1.0")).expect("version dir");
        fs::write(dir.join("current"), b"0.1.0\n").expect("current");
        assert_eq!(version_dir(&dir), dir.join("0.1.0"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn font_dirs_default_to_bundled_dir() {
        let dir = std::env::temp_dir().join(format!("obscura-font-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("0.1.0/payload/fonts")).expect("font dir");
        fs::write(dir.join("current"), b"0.1.0\n").expect("current");
        let paths = Config::default().font_dir_paths(&dir).expect("bundled dir");
        assert_eq!(paths, vec![dir.join("0.1.0").join(BUNDLED_FONT_DIR)]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn font_dirs_resolve_relative_and_reject_missing() {
        let dir = std::env::temp_dir().join(format!("obscura-font-missing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("0.1.0/fonts")).expect("font dir");
        fs::write(dir.join("current"), b"0.1.0\n").expect("current");
        let config = Config {
            font_dirs: vec!["fonts".into()],
            ..Config::default()
        };
        let paths = config.font_dir_paths(&dir).expect("custom dir");
        assert_eq!(paths, vec![dir.join("0.1.0/fonts")]);
        let config = Config {
            font_dirs: vec!["missing".into()],
            ..Config::default()
        };
        let error = config.font_dir_paths(&dir).unwrap_err();
        assert!(error.contains("找不到截图字体目录"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_verbatim_canonical_path_is_returned_plain() {
        assert_eq!(
            without_verbatim(PathBuf::from(r"\\?\D:\svcd\data")).to_string_lossy(),
            r"D:\svcd\data"
        );
        assert_eq!(
            without_verbatim(PathBuf::from(r"\\?\UNC\server\share\dir")).to_string_lossy(),
            r"\\server\share\dir"
        );
    }

    #[test]
    fn a_relative_output_root_lands_under_data() {
        let dir = std::env::temp_dir().join(format!("obscura-config-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        let config = Config {
            output_root: "mirrors".into(),
            ..Config::default()
        };
        let root = config.prepare_output_root(&dir).expect("output root");
        assert!(root.ends_with("mirrors"));
        assert!(root.is_dir());
        let _ = fs::remove_dir_all(&dir);
    }
}
