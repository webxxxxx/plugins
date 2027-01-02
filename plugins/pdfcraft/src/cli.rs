//! `pdfcraft-cli` 的查找与版本下限。
//!
//! 顺序：`cli_path`（显式配置；无效即报错，不悄悄回落）→ 包内
//! `<exe_dir>/pdfcraft-cli(.exe)` → `PATH`。找到后跑 `--version`，低于下限或问不出版本
//! 都算失败。
//!
//! 报错必须同时给出：查过的候选路径、能改的配置键、以及怎么把包内 CLI 补回来。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

/// 依赖的 CLI 下限：上游钉住的 v0.23.2（`prebuild.json` 的 `version`）。
///
/// 低于它的 CLI 可能少工具或换了参数外形，插件拒绝使用并把最低版本写进报错。
pub const MIN_CLI_VERSION: (u64, u64, u64) = (0, 23, 2);
pub const CLI_BINARY: &str = if cfg!(windows) {
    "pdfcraft-cli.exe"
} else {
    "pdfcraft-cli"
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliSource {
    ConfigPath,
    Bundled,
    PathLookup,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedCli {
    pub path: PathBuf,
    pub source: CliSource,
    pub version: String,
    /// 这个 CLI 的 `mcp` 子命令认不认 `--headless`。
    ///
    /// **实测**：钉住的 v0.23.2 的 `mcp` 只接受 `[--root] [--compact]
    /// [--automation-read-root] [--automation-write-root]`，`--headless` 是
    /// `unknown option`（退出 1），上游 README 的 MCP 配置示例也只有 `["mcp", "--root", …]`。
    /// 所以这里按帮助文本决定要不要传：认就传（保持无窗口会话的显式意图），不认就不传
    /// （stdio MCP 服务本来就没有窗口）。
    pub supports_headless: bool,
}

/// 解析 `pdfcraft-cli` 的位置；`extra_env` 是配置里的 `env`（同时喂给子进程，
/// 也让测试能在不改进程环境的情况下钉版本）。
pub fn resolve_cli(
    cli_path: &str,
    exe_dir: &Path,
    path_env: Option<&OsStr>,
    extra_env: &[(String, String)],
) -> Result<ResolvedCli, String> {
    if !cli_path.trim().is_empty() {
        let configured = PathBuf::from(cli_path.trim());
        if !configured.is_file() {
            return Err(format!(
                "配置项 cli_path 指向的 pdfcraft-cli 不存在：{}（显式配置优先，不会回落到包内 CLI；把它改成实际的可执行文件，或留空使用包内 CLI / PATH）",
                configured.display()
            ));
        }
        return finish(configured, CliSource::ConfigPath, extra_env);
    }

    let bundled = exe_dir.join(CLI_BINARY);
    if bundled.is_file() {
        return finish(bundled, CliSource::Bundled, extra_env);
    }

    let mut checked = vec![bundled.clone()];
    if let Some(path_env) = path_env {
        for dir in std::env::split_paths(path_env) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            let candidate = dir.join(CLI_BINARY);
            if candidate.is_file() {
                return finish(candidate, CliSource::PathLookup, extra_env);
            }
            checked.push(candidate);
        }
    }

    let candidates = checked
        .iter()
        .map(|path| format!("  - {}", path.display()))
        .collect::<Vec<_>>()
        .join("\n");
    Err(format!(
        "找不到 pdfcraft-cli，MCP 能力暂不可用（插件本身与 WebASM 站不受影响）。已检查：\n  - 配置项 cli_path（当前留空）\n{candidates}\n  - PATH 里的 {CLI_BINARY}（未命中）\n修法二选一：在插件配置里把 cli_path 指向 pdfcraft-cli 可执行文件；或在完整构建（不带 PDFCRAFT_SKIP_PREBUILD=1）里跑 scripts/prepare_payload.py，把包内 CLI 落位到 payload/bin/{CLI_BINARY}。"
    ))
}

fn finish(
    path: PathBuf,
    source: CliSource,
    extra_env: &[(String, String)],
) -> Result<ResolvedCli, String> {
    let output = {
        let mut command = Command::new(&path);
        command.arg("--version");
        for (key, value) in extra_env {
            command.env(key, value);
        }
        command.output()
    };
    let output = match output {
        Ok(output) => output,
        Err(error) => {
            return Err(format!(
                "无法运行 {} --version：{error}（该文件不是可用的 pdfcraft-cli 可执行文件；检查 cli_path 或包内 payload/bin/{CLI_BINARY}）",
                path.display()
            ));
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let version = if output.status.success() {
        parse_version(&stdout)
    } else {
        None
    };
    let Some(version) = version else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "{} --version 没有报出可用版本（退出码 {:?}，stdout：{}，stderr：{}）；它应当输出 `pdfcraft-cli <x.y.z>`。检查 cli_path 或包内 payload/bin/{CLI_BINARY}",
            path.display(),
            output.status.code(),
            stdout.trim(),
            stderr.trim()
        ));
    };
    if version < MIN_CLI_VERSION {
        return Err(format!(
            "pdfcraft-cli 版本过低：{} 报的是 {}.{}.{}，插件要求至少 {}.{}.{}（检查 cli_path，或重新跑 scripts/prepare_payload.py 取回钉住的 v{}.{}.{}）",
            path.display(),
            version.0,
            version.1,
            version.2,
            MIN_CLI_VERSION.0,
            MIN_CLI_VERSION.1,
            MIN_CLI_VERSION.2,
            MIN_CLI_VERSION.0,
            MIN_CLI_VERSION.1,
            MIN_CLI_VERSION.2
        ));
    }
    let supports_headless = mcp_accepts_headless(&path, extra_env);
    Ok(ResolvedCli {
        path,
        source,
        version: format!("{}.{}.{}", version.0, version.1, version.2),
        supports_headless,
    })
}

/// 这个 CLI 的 `mcp` 子命令认不认 `--headless`（问一次帮助文本）。
///
/// 实测钉住的 v0.23.2 不认（`mcp: unknown option --headless`，帮助里也没有它）；
/// 认的版本就把 `--headless` 传上。帮助拿不到时按「不认」处理（宁可少传一个可选参数，
/// 不要因为塞了个不认识的旗标把会话打不起来）。
fn mcp_accepts_headless(path: &Path, extra_env: &[(String, String)]) -> bool {
    let output = {
        let mut command = Command::new(path);
        command.arg("mcp").arg("--help");
        for (key, value) in extra_env {
            command.env(key, value);
        }
        command.output()
    };
    let Ok(output) = output else {
        return false;
    };
    let mut text = String::from_utf8_lossy(&output.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text.contains("--headless")
}

/// 从 `--version` 的输出里取出 `x.y.z`；格式不对就是 `None`。
pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let token = text.split_whitespace().nth(1)?;
    let mut parts = token.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_line_parses_and_odd_shapes_do_not() {
        assert_eq!(parse_version("pdfcraft-cli 0.23.2"), Some((0, 23, 2)));
        assert_eq!(parse_version("pdfcraft-cli 1.2.3\n"), Some((1, 2, 3)));
        assert_eq!(parse_version("pdfcraft-cli 0.23.2.1"), None);
        assert_eq!(parse_version("pdfcraft-cli nightly"), None);
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn the_minimum_is_the_pinned_upstream_version() {
        assert_eq!(MIN_CLI_VERSION, (0, 23, 2));
    }
}
