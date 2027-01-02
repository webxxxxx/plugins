//! `configCheck`：宿主在替换活动配置**之前**跑的那次语义校验。
//!
//! 宿主契约（SDK README §7.7）：候选配置在 `config.tmp.<pid>`、`SVCD_CONFIG` 指向它、
//! cwd 是版本目录、超时 10 秒、环境被清空只剩 `PATH` / `SystemRoot` / `WINDIR` 与
//! `SVCD_*`；**不传 `SVCD_PLUGIN_DIR`**（包自己的位置从 `current_exe()` 往上推）。
//! 退出码非 0 = 拒绝这次修改，stderr 进 409 响应正文。
//!
//! 本插件在这里做两件事（规格 1.2）：
//!
//! 1. 配置语义校验：与运行期同一套规则（根的绝对性/存在性、`timeout_ms` 范围、
//!    `extra_args` 不许放插件自己管理的参数、`env` 形状）——**只解析**，不创建目录、
//!    不写 `data/`、不碰网络；
//! 2. 跑一次 `pdfcraft-cli --version`（有下限：钉住的 v0.23.2）——**不启动 MCP**。
//!
//! 判定口径：
//!
//! * 配置本身不合法 → 拒绝（退出 1）；
//! * 显式填了 `cli_path` 但那不是可用的 pdfcraft-cli，或版本低于下限 → 拒绝；
//! * `cli_path` 留空且包内 / PATH 里都没有 CLI → **不算配置错**：只提示（插件照常
//!   启动、`ping` 仍应答，MCP 类能力会给出可读错误），退出 0。否则在没跑 prebuild
//!   的机器上连配置都存不下来。

use crate::cli::{resolve_cli, CLI_BINARY, MIN_CLI_VERSION};
use crate::config::Settings;
use std::path::PathBuf;
use webxui_app_runtime::Context;

/// 校验结果：0 = 接受这次配置修改，非 0 = 拒绝。
pub fn run(context: &Context) -> i32 {
    match check(context) {
        Ok(notes) => {
            for note in notes {
                eprintln!("[pdfcraft --check-config] {note}");
            }
            0
        }
        Err(problems) => {
            for problem in problems {
                eprintln!("[pdfcraft --check-config] {problem}");
            }
            eprintln!(
                "配置被拒绝（退出码 1）：活动配置与 config.last-good 都不会改动，改完再保存即可。"
            );
            1
        }
    }
}

/// 校验并且把提示信息带回来（测试用同一个接缝）。
pub fn check(context: &Context) -> Result<Vec<String>, Vec<String>> {
    let mut notes: Vec<String> = Vec::new();

    let config = match context.config_json() {
        Ok(config) => config,
        Err(error) => {
            return Err(vec![format!(
                "配置读不出来：{error}（检查 SVCD_CONFIG 指向的文件是不是 UTF-8 的 JSON）"
            )])
        }
    };

    // 只解析：不建目录、不写 data/（configCheck 不许有副作用）。
    let settings = match Settings::check_only(config.as_ref(), context.data_dir()) {
        Ok(settings) => settings,
        Err(error) => return Err(vec![error]),
    };
    notes.push(format!("配置校验通过：{}", settings.cli_summary()));

    match cli_note(&settings) {
        Ok(note) => {
            notes.push(note);
            Ok(notes)
        }
        Err(problem) => Err(vec![problem]),
    }
}

/// 跑一次 `pdfcraft-cli --version`，把结论折成一条提示或一条拒绝原因。
///
/// 显式 `cli_path` 指向的不是可用 CLI（或版本低于下限）→ `Err`（拒绝这次配置）；
/// `cli_path` 留空且找不到任何 CLI → `Ok` 提示（不算配置错）。
fn cli_note(settings: &Settings) -> Result<String, String> {
    let exe_dir = exe_dir_of_current_exe();
    let path_env = std::env::var_os("PATH");
    match resolve_cli(&settings.cli_path, &exe_dir, path_env.as_deref(), &settings.env) {
        Ok(cli) => Ok(format!(
            "pdfcraft-cli {} 可用（{}，来源 {:?}；最低要求 {}.{}.{}）",
            cli.version,
            cli.path.display(),
            cli.source,
            MIN_CLI_VERSION.0,
            MIN_CLI_VERSION.1,
            MIN_CLI_VERSION.2
        )),
        Err(error) if settings.cli_path.trim().is_empty() => Ok(format!(
            "提示（不算配置错）：{error}\n插件仍然会启动、ping 仍应答，MCP 类能力会返回上面的可读错误。"
        )),
        Err(error) => Err(error),
    }
}

/// 包内 CLI 与插件后端二进制同目录（都在 `payload/bin`）。
///
/// configCheck 拿不到 `SVCD_PLUGIN_DIR`，所以从 `current_exe()` 直接取所在目录。
fn exe_dir_of_current_exe() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 给测试与文档用：把「cli_path 留空时找不到 CLI 不算配置错」这条口径写成一个可调用的
/// 判定，免得以后有人把它改成退出 1。
pub fn missing_cli_is_not_a_config_error(settings: &Settings) -> bool {
    settings.cli_path.trim().is_empty()
}

/// 这条路径在 `payload/bin` 下应当叫这个名字（报错里要写清）。
pub fn bundled_cli_name() -> &'static str {
    CLI_BINARY
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_cli_path_is_not_a_config_error_but_an_explicit_one_is() {
        let settings = Settings {
            cli_path: String::new(),
            read_roots: vec![PathBuf::from("/tmp")],
            write_root: PathBuf::from("/tmp"),
            timeout_ms: 60_000,
            extra_args: Vec::new(),
            env: Vec::new(),
        };
        assert!(missing_cli_is_not_a_config_error(&settings));

        let explicit = Settings {
            cli_path: "/definitely/not/here/pdfcraft-cli".to_string(),
            ..settings
        };
        assert!(!missing_cli_is_not_a_config_error(&explicit));
    }

    #[test]
    fn the_bundled_cli_name_matches_the_platform() {
        if cfg!(windows) {
            assert_eq!(bundled_cli_name(), "pdfcraft-cli.exe");
        } else {
            assert_eq!(bundled_cli_name(), "pdfcraft-cli");
        }
    }
}
