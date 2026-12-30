//! `configCheck`（`--check-config`）：纯解析 + 自检。
//!
//! 宿主契约（`plugins/README.md` §7.7）：宿主把候选配置写成
//! `config.tmp.<pid>`，用 `SVCD_CONFIG` 指过来，10 秒超时，退出码非 0 = 拒绝
//! 这次修改，失败原因写 stderr。
//!
//! 这里的检查**不启动引擎 MCP 会话、不写 store、不建目录、不碰网络**。唯一会起
//! 的进程是内置引擎自己的 `--version` 版本探针（读完就退、不带 `--store`、不握
//! 手、不写任何文件），因为规格要求核对「包内引擎存在且能报出版本，并与随包
//! prebuild 记录一致」；这条取舍记在 `zword-req-0001/spec` 的「待确认」。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use svcd_plugin::Context;

use crate::config::{
    engine_missing_message, HostPaths, UserConfig, PREBUILD_RECORD, REBUILD_HINT, STORE_SUBDIR,
};

/// 引擎 `--version` 版本探针的等待上限（宿主给 configCheck 的总超时是 10 秒，
/// 留足余量给宿主自己的收尾）。
const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// `configCheck` 需要的外部事实（引擎路径、随包 prebuild 记录、插件 data 根）。
#[derive(Clone, Debug)]
pub struct CheckEnv {
    pub engine: PathBuf,
    pub prebuild: PathBuf,
    pub data_dir: PathBuf,
}

impl CheckEnv {
    /// 从宿主 `Context` 推导（`--check-config` 用；宿主不传 `SVCD_PLUGIN_DIR`，
    /// 引擎按 `current_exe()` 往上推）。
    pub fn from_context(context: &Context) -> Self {
        let paths = HostPaths::from_context(context);
        let data_dir = paths.data_root();
        CheckEnv {
            prebuild: prebuild_record_path(&paths.engine),
            engine: paths.engine,
            data_dir,
        }
    }
}

/// 随包 prebuild 记录的位置：引擎在 `<payload>/bin/<engine>`，记录在
/// `<payload>/prebuild.json`。
pub fn prebuild_record_path(engine: &Path) -> PathBuf {
    engine
        .parent()
        .and_then(Path::parent)
        .map(|payload| payload.join(PREBUILD_RECORD))
        .unwrap_or_else(|| PathBuf::from(PREBUILD_RECORD))
}

/// `--check-config` 的宿主入口：`SVCD_CONFIG` 指向候选配置，跑完只回报结论。
pub fn check_from_env() -> Result<String, String> {
    let context = Context::from_env();
    let Some(path) = context.config_path().map(Path::to_path_buf) else {
        return Err("没有可校验的配置：SVCD_CONFIG 未设置".to_string());
    };
    check_config_file(&path, &CheckEnv::from_context(&context))
}

/// `configCheck`：解析 + 路径自检 + 引擎版本核对，返回一行摘要。
pub fn check_config_file(path: &Path, env: &CheckEnv) -> Result<String, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("读取配置 {} 失败：{error}", path.display()))?;
    check_config_text(&text, env)
        .map_err(|error| format!("{}: {error}；请在插件配置里改正后重试", path.display()))
}

/// 纯解析 + 自检：不启动引擎 MCP 会话、不写 store、不建目录、不碰网络；唯一的
/// 子进程是引擎自己的 `--version` 版本探针（见模块注释）。
pub fn check_config_text(text: &str, env: &CheckEnv) -> Result<String, String> {
    let user = UserConfig::parse(text)?;
    user.validate_paths()?;
    let engine_version = check_engine(&env.engine, &env.prebuild)?;
    let store = match &user.store_dir {
        Some(dir) => dir.display().to_string(),
        None => env.data_dir.join(STORE_SUBDIR).display().to_string(),
    };
    let roots = if user.allow_roots.is_empty() {
        "(任意可读本地路径)".to_string()
    } else {
        user.allow_roots
            .iter()
            .map(|root| root.display().to_string())
            .collect::<Vec<_>>()
            .join(",")
    };
    Ok(format!(
        "store={store} budget_ms={} timeout_ms={} allow_roots={roots} strict_path_trust={} engine={} engine_version={engine_version}",
        user.budget_ms,
        user.timeout_ms,
        user.strict_path_trust,
        env.engine.display(),
    ))
}

/// 包内引擎存在、能报出版本，且与随包 prebuild 记录的版本一致。
fn check_engine(engine: &Path, prebuild: &Path) -> Result<String, String> {
    if !engine.is_file() {
        return Err(engine_missing_message(engine, REBUILD_HINT));
    }
    let reported = engine_reported_version(engine)?;
    let recorded = prebuild_version(prebuild)?;
    if reported != recorded {
        return Err(format!(
            "内置 zword 引擎版本与随包 prebuild 记录不一致：引擎报 {reported}，{} 里是 {recorded}；{REBUILD_HINT}",
            prebuild.display()
        ));
    }
    Ok(reported)
}

/// 问引擎自己的版本：`<engine> --version`（不是 MCP 会话，不带 store）。
pub fn engine_reported_version(engine: &Path) -> Result<String, String> {
    let mut command = Command::new(engine);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // 短命探针，不闪控制台窗口。
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().map_err(|error| {
        format!(
            "无法执行内置 zword 引擎 {} --version：{error}（{REBUILD_HINT}）",
            engine.display()
        )
    })?;
    let deadline = Instant::now() + VERSION_PROBE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "内置 zword 引擎 {} --version 在 {}ms 内没有返回；{REBUILD_HINT}",
                        engine.display(),
                        VERSION_PROBE_TIMEOUT.as_millis()
                    ));
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) => {
                return Err(format!(
                    "等待内置 zword 引擎 {} --version 失败：{error}",
                    engine.display()
                ));
            }
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("读取内置 zword 引擎版本输出失败：{error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let text = format!("{stdout}\n{stderr}");
    let Some(version) = first_version_token(&text) else {
        return Err(format!(
            "内置 zword 引擎 {} --version 没有报出版本号（退出码 {:?}，输出：{}）；{REBUILD_HINT}",
            engine.display(),
            output.status.code(),
            text.trim()
        ));
    };
    Ok(version)
}

/// 随包 prebuild 记录里的引擎版本（`package/payload/prebuild.json` 的 `version`）。
pub fn prebuild_version(record: &Path) -> Result<String, String> {
    let text = fs::read_to_string(record).map_err(|error| {
        format!(
            "读取随包 prebuild 记录 {} 失败：{error}（{REBUILD_HINT}）",
            record.display()
        )
    })?;
    let value: Value = serde_json::from_str(&text).map_err(|error| {
        format!(
            "随包 prebuild 记录 {} 不是合法 JSON：{error}",
            record.display()
        )
    })?;
    let version = value
        .get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|version| !version.is_empty())
        .ok_or_else(|| format!("随包 prebuild 记录 {} 缺少 version 字段", record.display()))?;
    Ok(version.to_string())
}

/// 从版本输出里取出第一个 `X.Y.Z`。
fn first_version_token(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if !bytes[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        let mut end = start;
        let mut parts = 0;
        loop {
            let mut cursor = end;
            while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                cursor += 1;
            }
            if cursor == end {
                break;
            }
            parts += 1;
            end = cursor;
            if parts == 3 {
                return Some(text[start..end].to_string());
            }
            if end < bytes.len() && bytes[end] == b'.' {
                end += 1;
            } else {
                break;
            }
        }
        index = start + 1;
    }
    None
}
