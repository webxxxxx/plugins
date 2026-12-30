//! 插件配置解析、运行期配置与内置引擎路径解析。
//!
//! 配置载体按宿主 spk 规范（`plugins/README.md` §5.4 / §7）：模板
//! `package/config/config.json` + 表单 `package/config.schema.json`，manifest 用
//! `config` / `configSchema` / `configCheck` 指路；活动副本是插件安装目录下的
//! `config`（宿主校验候选时用 `SVCD_CONFIG` 指过来）。`configCheck` 自检在
//! [`crate::config_check`]。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use svcd_plugin::Context;

pub const DEFAULT_BUDGET_MS: u64 = 5000;
pub const DEFAULT_TIMEOUT_MS: u64 = 120_000;
/// store 默认落在插件 data 下的短路径子目录（Windows 上 store 内部路径可能超
/// MAX_PATH，所以根目录要短且新空；首次需要时由插件创建为空目录）。
pub const STORE_SUBDIR: &str = "zs";
/// 包内引擎可执行文件名（Windows 带 `.exe`）。
pub const ENGINE_FILE: &str = if cfg!(windows) {
    "zword-mcp.exe"
} else {
    "zword-mcp"
};
/// 插件安装目录下的活动配置文件名（宿主把模板复制成它）。
pub const CONFIG_FILE: &str = "config";
/// 随包 prebuild 记录（`package/payload/prebuild.json`）。
pub const PREBUILD_RECORD: &str = "prebuild.json";
/// 引擎侧出问题时的可操作提示（缺引擎、不能跑、版本不符、读不到随包记录）。
pub const REBUILD_HINT: &str = "请重新构建或重装插件";
/// `budget_ms` 的合法范围（毫秒）。
pub const MIN_BUDGET_MS: u64 = 100;
pub const MAX_BUDGET_MS: u64 = 600_000;
/// `timeout_ms` 的合法范围（毫秒）。
pub const MIN_TIMEOUT_MS: u64 = 1_000;
pub const MAX_TIMEOUT_MS: u64 = 3_600_000;
/// 单个路径配置项的最大字符数。
const MAX_PATH_CHARS: usize = 4096;
/// 宿主没给 `SVCD_DATA_DIR` 时的兜底目录名（运行期与 `configCheck` 共用同一个兜底）。
const DATA_DIR_FALLBACK: &str = "zword-data";

/// 规格里的配置键（模板、schema 与解析器共用同一份清单）。
pub const CONFIG_KEYS: [&str; 5] = [
    "allow_roots",
    "budget_ms",
    "store_dir",
    "strict_path_trust",
    "timeout_ms",
];

/// 宿主递过来的三件事实：引擎路径、插件 data 目录、临时根。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostPaths {
    /// 包内 `zword-mcp` 的绝对路径（从插件 payload 目录解析，不依赖 CWD/PATH）。
    pub engine: PathBuf,
    /// 插件 data 目录（`SVCD_DATA_DIR`）。
    pub data_dir: Option<PathBuf>,
    /// 宿主临时根（`SVCD_TEMP_DIR`），大结果写这里走 `$blobPath`。
    pub temp_dir: Option<PathBuf>,
}

impl HostPaths {
    pub fn from_context(context: &Context) -> Self {
        HostPaths {
            engine: resolve_engine_path(context.plugin_dir()),
            data_dir: context.data_dir().map(Path::to_path_buf),
            temp_dir: context.temp_dir().map(Path::to_path_buf),
        }
    }

    /// 插件 data 根：宿主没给 `SVCD_DATA_DIR` 时落在系统临时目录下。
    pub fn data_root(&self) -> PathBuf {
        self.data_dir
            .clone()
            .unwrap_or_else(|| std::env::temp_dir().join(DATA_DIR_FALLBACK))
    }
}

/// 用户配置（插件配置文件里的语义值；缺省项即规格默认值）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserConfig {
    /// 空 = 插件 data 下的专用短路径子目录；否则必须是绝对路径。
    pub store_dir: Option<PathBuf>,
    pub budget_ms: u64,
    pub timeout_ms: u64,
    /// 空 = 任意可读本地路径（`--allow-path-open`）；非空是白名单根。
    pub allow_roots: Vec<PathBuf>,
    pub strict_path_trust: bool,
}

impl Default for UserConfig {
    fn default() -> Self {
        UserConfig {
            store_dir: None,
            budget_ms: DEFAULT_BUDGET_MS,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            allow_roots: Vec::new(),
            strict_path_trust: false,
        }
    }
}

impl UserConfig {
    /// 纯解析：空白配置算空配置（默认值）；拒绝未知键、校验类型与范围、要求
    /// `allow_roots`/`store_dir` 是绝对路径；不碰文件系统。
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.trim().is_empty() {
            return Ok(UserConfig::default());
        }
        let value: Value =
            serde_json::from_str(text).map_err(|error| format!("配置不是合法 JSON：{error}"))?;
        Self::from_value(&value)
    }

    pub fn from_value(value: &Value) -> Result<Self, String> {
        let object = value
            .as_object()
            .ok_or_else(|| "配置根必须是 JSON 对象".to_string())?;
        if let Some(unknown) = object
            .keys()
            .find(|key| !CONFIG_KEYS.contains(&key.as_str()))
        {
            return Err(format!(
                "未知配置键 \"{unknown}\"（只认 {}）",
                CONFIG_KEYS.join(" / ")
            ));
        }
        let defaults = UserConfig::default();
        let store_dir = match string_field(object, "store_dir")? {
            Some(raw) if !raw.is_empty() => Some(absolute_path("store_dir", &raw)?),
            _ => None,
        };
        let budget_ms = integer_field(
            object,
            "budget_ms",
            MIN_BUDGET_MS,
            MAX_BUDGET_MS,
            defaults.budget_ms,
        )?;
        let timeout_ms = integer_field(
            object,
            "timeout_ms",
            MIN_TIMEOUT_MS,
            MAX_TIMEOUT_MS,
            defaults.timeout_ms,
        )?;
        let mut allow_roots = Vec::new();
        match object.get("allow_roots") {
            None | Some(Value::Null) => {}
            Some(Value::Array(items)) => {
                for item in items {
                    let Some(raw) = item.as_str() else {
                        return Err(format!("allow_roots 的每一项必须是字符串（是 {item}）"));
                    };
                    let raw = raw.trim();
                    if raw.is_empty() {
                        return Err("allow_roots 里不能有空路径".to_string());
                    }
                    allow_roots.push(absolute_path("allow_roots", raw)?);
                }
            }
            Some(other) => {
                return Err(format!("allow_roots 必须是字符串数组（是 {other}）"));
            }
        }
        let strict_path_trust = bool_field(
            object,
            "strict_path_trust",
            defaults.strict_path_trust,
        )?;
        Ok(UserConfig {
            store_dir,
            budget_ms,
            timeout_ms,
            allow_roots,
            strict_path_trust,
        })
    }

    /// 文件系统自检：`allow_roots` 每项必须是已存在的目录，`store_dir` 不能是
    /// 文件；不创建任何目录、不写任何文件。
    pub fn validate_paths(&self) -> Result<(), String> {
        for root in &self.allow_roots {
            let metadata = fs::metadata(root).map_err(|error| {
                format!(
                    "allow_roots 里的目录不存在或读不到：{}（{error}）；请改成已存在的绝对目录，或留空表示放行任意可读本地路径",
                    root.display()
                )
            })?;
            if !metadata.is_dir() {
                return Err(format!(
                    "allow_roots 里的每一项必须是目录：{} 不是目录；请改成已存在的绝对目录，或留空表示放行任意可读本地路径",
                    root.display()
                ));
            }
        }
        if let Some(store_dir) = &self.store_dir {
            match fs::metadata(store_dir) {
                Ok(metadata) if !metadata.is_dir() => Err(format!(
                    "store_dir 不能指向文件：{} 是一个文件；请改成目录路径或留空使用插件 data 下的默认目录",
                    store_dir.display()
                )),
                Ok(_) => Ok(()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(format!(
                    "store_dir 读不到：{}（{error}）；请改成可写的绝对目录路径，或留空使用插件 data 下的默认目录",
                    store_dir.display()
                )),
            }
        } else {
            Ok(())
        }
    }
}

/// 缺省 / `null` 都当没写；非字符串是错误。
fn string_field(object: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => Ok(Some(raw.trim().to_string())),
        Some(other) => Err(format!("{key} 必须是字符串（是 {other}）")),
    }
}

fn bool_field(object: &Map<String, Value>, key: &str, default: bool) -> Result<bool, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(other) => Err(format!("{key} 必须是布尔（是 {other}）")),
    }
}

fn integer_field(
    object: &Map<String, Value>,
    key: &str,
    min: u64,
    max: u64,
    default: u64,
) -> Result<u64, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Number(number)) => {
            let Some(value) = number.as_u64() else {
                return Err(format!("{key} 必须是整数（是 {number}）"));
            };
            if value < min || value > max {
                return Err(format!("{key} 必须在 {min}..={max} 之间（是 {value}）"));
            }
            Ok(value)
        }
        Some(other) => Err(format!("{key} 必须是整数（是 {other}）")),
    }
}

fn absolute_path(key: &str, raw: &str) -> Result<PathBuf, String> {
    if raw.contains('\0') || raw.chars().count() > MAX_PATH_CHARS {
        return Err(format!("{key} 含有非法字符或超过 {MAX_PATH_CHARS} 个字符"));
    }
    let path = PathBuf::from(raw);
    if !path.is_absolute() {
        return Err(format!(
            "{key} 必须是绝对路径（是 {raw:?}；例如 C:\\\\samples 或 /data/samples）"
        ));
    }
    Ok(path)
}

#[derive(Clone, Debug)]
pub struct ZwordConfig {
    /// 包内 `zword-mcp` 的绝对路径（从插件 payload 目录解析，不依赖 CWD/PATH）。
    pub engine: PathBuf,
    /// 传给引擎的 `--store`，必须是绝对路径。
    pub store_dir: PathBuf,
    /// 宿主临时根（`SVCD_TEMP_DIR`），大结果写这里走 `$blobPath`。
    pub temp_dir: Option<PathBuf>,
    /// 传给引擎的 `--call-budget-ms`。
    pub budget_ms: u64,
    /// 插件侧硬超时（含排队时间）。
    pub timeout_ms: u64,
    /// 非空时每个根一个 `--import-root`；为空时用 `--allow-path-open`。
    pub allow_roots: Vec<PathBuf>,
    /// 打开时加 `--strict-path-trust`。
    pub strict_path_trust: bool,
}

impl ZwordConfig {
    /// 宿主注入的 `Context` 推导默认配置（等于空配置 / 无配置时的行为）。
    pub fn from_context(context: &Context) -> Self {
        Self::from_parts(&HostPaths::from_context(context), &UserConfig::default())
    }

    /// 把用户配置套到运行期配置上。
    pub fn from_parts(paths: &HostPaths, user: &UserConfig) -> Self {
        let store_dir = match &user.store_dir {
            Some(dir) => dir.clone(),
            None => paths.data_root().join(STORE_SUBDIR),
        };
        ZwordConfig {
            engine: paths.engine.clone(),
            store_dir,
            temp_dir: paths.temp_dir.clone(),
            budget_ms: user.budget_ms,
            timeout_ms: user.timeout_ms,
            allow_roots: user.allow_roots.clone(),
            strict_path_trust: user.strict_path_trust,
        }
    }

    /// 引擎启动参数：`--store <绝对路径>`、`--call-budget-ms <配置值>`、
    /// `--no-local-session`；不给 `--tools`（= 上游全量工具目录）。
    pub fn launch_args(&self) -> Vec<String> {
        let mut args = vec![
            "--store".to_string(),
            self.store_dir.to_string_lossy().into_owned(),
            "--call-budget-ms".to_string(),
            self.budget_ms.to_string(),
            "--no-local-session".to_string(),
        ];
        if self.allow_roots.is_empty() {
            args.push("--allow-path-open".to_string());
        } else {
            for root in &self.allow_roots {
                args.push("--import-root".to_string());
                args.push(root.to_string_lossy().into_owned());
            }
        }
        if self.strict_path_trust {
            args.push("--strict-path-trust".to_string());
        }
        args
    }

    /// 启动前检查包内引擎存在。
    pub fn ensure_engine(&self) -> Result<(), String> {
        if self.engine.is_file() {
            return Ok(());
        }
        Err(engine_missing_message(
            &self.engine,
            "请确认插件包内已带引擎；请重新构建或重装插件",
        ))
    }

    /// 启动前检查 `--store` 是绝对路径并创建为空目录（首次需要时）。
    pub fn ensure_store(&self) -> Result<(), String> {
        if !self.store_dir.is_absolute() {
            return Err(format!(
                "zword 引擎的 --store 必须是绝对路径：{}",
                self.store_dir.display()
            ));
        }
        fs::create_dir_all(&self.store_dir).map_err(|error| {
            format!(
                "创建 zword store 目录 {} 失败：{error}",
                self.store_dir.display()
            )
        })
    }
}

/// 「找不到内置引擎」的统一文案（运行期与 `configCheck` 共用）。
pub fn engine_missing_message(engine: &Path, advice: &str) -> String {
    format!(
        "找不到内置 zword 引擎可执行文件：{}（应位于插件 payload/bin/{}；{advice}）",
        engine.display(),
        ENGINE_FILE
    )
}

/// 运行期解析：`text` 为 `None`（没有配置文件）走默认值；给了文本就严格解析 +
/// 路径自检，非法配置返回明确原因，**不静默改用默认值**。
pub fn resolve_config(paths: &HostPaths, text: Option<&str>) -> Result<ZwordConfig, String> {
    match text {
        None => Ok(ZwordConfig::from_parts(paths, &UserConfig::default())),
        Some(text) => {
            let parsed = UserConfig::parse(text).and_then(|user| {
                user.validate_paths()?;
                Ok(user)
            });
            let user = parsed.map_err(|error| {
                format!(
                    "zword 插件配置非法：{error}；请在插件配置里改正后重试（插件不会用默认值顶替非法配置）"
                )
            })?;
            Ok(ZwordConfig::from_parts(paths, &user))
        }
    }
}

/// 活动配置文件：宿主显式 `SVCD_CONFIG` 优先，否则插件安装目录下的 `config`
/// （安装目录可能是插件根或版本目录 `<plugin>/<X.Y.Z>`，两处都找）。
pub fn resolve_config_path(explicit: Option<&Path>, plugin_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = explicit {
        return Some(path.to_path_buf());
    }
    let dir = plugin_dir?;
    let direct = dir.join(CONFIG_FILE);
    if direct.is_file() {
        return Some(direct);
    }
    if let Some(name) = dir.file_name().and_then(|name| name.to_str()) {
        if parse_version(name).is_some() {
            if let Some(parent_config) = dir.parent().map(|parent| parent.join(CONFIG_FILE)) {
                if parent_config.is_file() {
                    return Some(parent_config);
                }
            }
        }
    }
    Some(direct)
}

/// 运行期读配置：文件不存在 = 默认值；文件非法 = 带路径与"改配置"提示的错误。
pub fn load_config_file(context: &Context, path: Option<&Path>) -> Result<ZwordConfig, String> {
    let paths = HostPaths::from_context(context);
    let text = match path {
        None => None,
        Some(path) => match fs::read_to_string(path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(format!(
                    "读取 zword 插件配置 {} 失败：{error}；请在插件配置里修正或删除该文件后重试",
                    path.display()
                ));
            }
        },
    };
    resolve_config(&paths, text.as_deref()).map_err(|error| match path {
        Some(path) => format!("{error}（配置文件：{}）", path.display()),
        None => error,
    })
}

/// 运行期入口：读活动配置（`SVCD_CONFIG` 或插件安装目录的 `config`）。
pub fn load_runtime_config(context: &Context) -> Result<ZwordConfig, String> {
    let path = resolve_config_path(context.config_path(), context.plugin_dir());
    load_config_file(context, path.as_deref())
}

/// `<dir>/payload/bin/<ENGINE_FILE>`，存在才返回。
fn engine_in_dir(dir: &Path) -> Option<PathBuf> {
    let candidate = dir.join("payload").join("bin").join(ENGINE_FILE);
    candidate.is_file().then_some(candidate)
}

/// 从插件自身 payload 目录解析内置 `zword-mcp`。
///
/// 安装形态是 `.../<plugin>/<version>/payload/bin/zword[.exe]`，引擎与插件
/// 可执行文件同在 `payload/bin`；`SVCD_PLUGIN_DIR` 指向 `<plugin>` 时再按
/// `current`、直接布局与版本目录（按版本号数值大到小）依次回退。都找不到时返回
/// 按当前可执行文件推导的期望路径，让调用侧报出明确的"缺引擎"错误。
pub fn resolve_engine_path(plugin_dir: Option<&Path>) -> PathBuf {
    if let Ok(executable) = std::env::current_exe() {
        if let Some(dir) = executable.parent() {
            let candidate = dir.join(ENGINE_FILE);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    if let Some(plugin_dir) = plugin_dir {
        if let Ok(current) = fs::read_to_string(plugin_dir.join("current")) {
            let current = current.trim();
            if !current.is_empty() {
                if let Some(candidate) = engine_in_dir(&plugin_dir.join(current)) {
                    return candidate;
                }
            }
        }
        if let Some(candidate) = engine_in_dir(plugin_dir) {
            return candidate;
        }
        if let Ok(entries) = fs::read_dir(plugin_dir) {
            let mut versions: Vec<PathBuf> = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect();
            // 按版本号数值排序（`0.10.0` 比 `0.9.0` 新），不是按字符串。
            versions.sort_by(|a, b| version_key(a).cmp(&version_key(b)).then_with(|| a.cmp(b)));
            if let Some(candidate) = versions.iter().rev().find_map(|dir| engine_in_dir(dir)) {
                return candidate;
            }
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|executable| executable.parent().map(|dir| dir.join(ENGINE_FILE)))
        .unwrap_or_else(|| PathBuf::from(ENGINE_FILE))
}

/// 解析 `X.Y.Z`（整段都是数字，多于三段或多出后缀都不算）。
fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let text = text.trim();
    let mut parts = text.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !text.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.') {
        return None;
    }
    Some((major, minor, patch))
}

fn version_key(dir: &Path) -> (u64, u64, u64) {
    dir.file_name()
        .and_then(|name| name.to_str())
        .and_then(parse_version)
        .unwrap_or((0, 0, 0))
}
