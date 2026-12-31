//! 文件边界：读根 / 写根。
//!
//! 上游 `wordcraft-cli mcp` 自己也只肯在 `--automation-read-root` /
//! `--automation-write-root` 里读写，但它只收得住那两个根；插件还让用户配多个读根、
//! 并且在把参数交给上游之前就先拦下来（不给上游抱怨的机会，也不让相对路径跟着子进程的
//! 工作目录飘）：
//!
//! * `open_document` 只能开读根（或写根，好让刚存的文档能被重新打开）里的文件；
//! * `save_document` / `screenshot` 只能写进写根；
//! * `execute` 的 `file.*` 命令按 `params.path` 同样处理（`file.open` 是读，其余是写）；
//! * `insert.textFromFile` / `insert.picture` 带 `params.path` 时是读。
//!
//! 相对路径按对应根解析成绝对路径再交给上游，这样结果不依赖子进程的工作目录。

use crate::config::Settings;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

/// 这个工具会不会碰文件、碰的话是读还是写。不碰文件的工具返回 `None`。
pub fn access_for(tool: &str, arguments: &Value) -> Option<Access> {
    match tool {
        "open_document" => Some(Access::Read),
        "save_document" | "screenshot" => Some(Access::Write),
        "execute" => {
            let command = arguments.get("command").and_then(Value::as_str).unwrap_or("");
            if matches!(command, "insert.textFromFile" | "insert.picture") {
                return Some(Access::Read);
            }
            if !command.starts_with("file.") {
                return None;
            }
            Some(match command {
                "file.open" => Access::Read,
                _ => Access::Write,
            })
        }
        _ => None,
    }
}

/// 把一条文档路径规整成绝对路径（相对路径按对应的根解析），不校验存在性。
/// 记录「最近文档」时用：要存的是解析后的绝对路径，不是用户输入的相对串。
pub fn absolutize(settings: &Settings, tool: &str, raw: &str) -> PathBuf {
    let write_side = matches!(tool, "save_document" | "screenshot");
    let base = if write_side {
        settings.write_root.clone()
    } else {
        settings
            .read_roots
            .first()
            .cloned()
            .unwrap_or_else(|| settings.write_root.clone())
    };
    normalize(&if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        base.join(raw)
    })
}

/// 这条路径属于哪个根：先看写根，再看各个读根；都不沾就归到写根。
pub fn root_of(settings: &Settings, path: &Path) -> PathBuf {
    if is_inside(path, &settings.write_root) {
        return settings.write_root.clone();
    }
    for root in &settings.read_roots {
        if is_inside(path, root) {
            return root.clone();
        }
    }
    settings.write_root.clone()
}

/// 把参数里的路径按根校验，并在合法时改写成解析后的绝对路径。
/// 越界就是错误：绝不把越界请求发给上游。
pub fn enforce(settings: &Settings, tool: &str, arguments: &mut Value) -> Result<(), String> {
    let Some(access) = access_for(tool, arguments) else {
        return Ok(());
    };
    let Some(slot) = path_slot(tool, arguments) else {
        return Ok(());
    };
    let Some(raw) = slot.as_str().map(str::to_string) else {
        return Ok(()); // 不是字符串就交给上游去抱怨
    };
    if raw.trim().is_empty() {
        return Ok(());
    }

    let (base, allowed, key) = roots_for(settings, access);
    let resolved = normalize(&if Path::new(&raw).is_absolute() {
        PathBuf::from(&raw)
    } else {
        base.join(&raw)
    });

    if allowed.iter().any(|root| is_inside(&resolved, root)) {
        *slot = Value::String(resolved.to_string_lossy().to_string());
        return Ok(());
    }

    let allowed_text = allowed
        .iter()
        .map(|root| root.display().to_string())
        .collect::<Vec<_>>()
        .join(" 或 ");
    Err(format!(
        "路径越界：{raw} 解析为 {}，不在配置项 {key} 允许的范围内（{allowed_text}）。\n插件在把请求交给 wordcraft-cli 之前就拦下它；把文件放进允许的目录，或改配置项的 {key}。",
        resolved.display()
    ))
}

fn path_slot<'a>(tool: &str, arguments: &'a mut Value) -> Option<&'a mut Value> {
    if tool == "execute" {
        arguments.get_mut("params")?.get_mut("path")
    } else {
        arguments.get_mut("path")
    }
}

fn roots_for(settings: &Settings, access: Access) -> (PathBuf, Vec<PathBuf>, &'static str) {
    match access {
        Access::Read => {
            let base = settings
                .read_roots
                .first()
                .cloned()
                .unwrap_or_else(|| settings.write_root.clone());
            let mut allowed = settings.read_roots.clone();
            allowed.push(settings.write_root.clone());
            (base, allowed, "read_roots")
        }
        Access::Write => (
            settings.write_root.clone(),
            vec![settings.write_root.clone()],
            "write_root",
        ),
    }
}

/// 词法规整（`.` / `..`），不碰文件系统：保存目标可能还不存在。
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn is_inside(path: &Path, root: &Path) -> bool {
    let path = normalize(path);
    let root = normalize(root);
    let mut path_parts = path.components();
    for root_part in root.components() {
        let Some(path_part) = path_parts.next() else {
            return false;
        };
        if !same_component(path_part.as_os_str(), root_part.as_os_str()) {
            return false;
        }
    }
    true
}

/// Windows 的路径不分大小写，比较时要忽略大小写，否则用户写 `c:\...` 会被误拦。
fn same_component(left: &std::ffi::OsStr, right: &std::ffi::OsStr) -> bool {
    if cfg!(windows) {
        left.to_string_lossy().eq_ignore_ascii_case(&right.to_string_lossy())
    } else {
        left == right
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(root: &Path) -> Settings {
        Settings {
            cli_path: String::new(),
            read_roots: vec![root.join("read")],
            write_root: root.join("write"),
            timeout_ms: 60_000,
            extra_args: Vec::new(),
            env: Vec::new(),
        }
    }

    #[test]
    fn a_relative_path_that_climbs_out_of_the_root_is_refused() {
        let root = std::env::temp_dir().join("wordcraft-roots-climb");
        let settings = settings(&root);
        let mut arguments = serde_json::json!({ "path": "../escaped.docx" });

        let error = enforce(&settings, "save_document", &mut arguments)
            .expect_err(".. 爬出去必须被拦");

        assert!(error.contains("write_root"), "{error}");
        // 参数没有被悄悄改写成越界路径
        assert_eq!(arguments["path"], serde_json::json!("../escaped.docx"));
    }

    #[test]
    fn a_relative_read_path_lands_under_the_first_read_root() {
        let root = std::env::temp_dir().join("wordcraft-roots-read");
        let settings = settings(&root);
        let mut arguments = serde_json::json!({ "path": "specs/a.docx" });

        enforce(&settings, "open_document", &mut arguments).expect("读根内的相对路径合法");

        assert_eq!(
            std::path::Path::new(arguments["path"].as_str().unwrap()),
            root.join("read").join("specs").join("a.docx")
        );
    }

    #[test]
    fn execute_file_commands_are_checked_the_same_way() {
        let root = std::env::temp_dir().join("wordcraft-roots-exec");
        let settings = settings(&root);

        let mut save_outside = serde_json::json!({
            "command": "file.saveAs",
            "params": { "path": root.join("elsewhere").join("x.docx").display().to_string() },
        });
        let error = enforce(&settings, "execute", &mut save_outside).expect_err("越界写要拦");
        assert!(error.contains("write_root"), "{error}");

        let mut open_outside = serde_json::json!({
            "command": "file.open",
            "params": { "path": root.join("elsewhere").join("x.docx").display().to_string() },
        });
        let error = enforce(&settings, "execute", &mut open_outside).expect_err("越界读要拦");
        assert!(error.contains("read_roots"), "{error}");

        // 不碰文件的命令原样放行
        let mut zoom = serde_json::json!({
            "command": "view.zoom",
            "params": { "scale": 1.25 },
        });
        let before = zoom.clone();
        enforce(&settings, "execute", &mut zoom).expect("不碰文件的命令不该被拦");
        assert_eq!(zoom, before);
    }

    #[test]
    fn insert_from_file_is_a_read_constrained_to_the_read_roots() {
        let root = std::env::temp_dir().join("wordcraft-roots-insert");
        let settings = settings(&root);
        let mut outside = serde_json::json!({
            "command": "insert.textFromFile",
            "params": { "path": root.join("elsewhere").join("notes.md").display().to_string() },
        });

        let error = enforce(&settings, "execute", &mut outside).expect_err("读根外的输入文件要拦");
        assert!(error.contains("read_roots"), "{error}");
    }

    #[test]
    fn screenshot_writes_only_into_the_write_root() {
        let root = std::env::temp_dir().join("wordcraft-roots-shot");
        let settings = settings(&root);
        let mut arguments = serde_json::json!({ "path": "shot.png" });

        enforce(&settings, "screenshot", &mut arguments).expect("写根内的相对路径合法");
        assert_eq!(
            std::path::Path::new(arguments["path"].as_str().unwrap()),
            root.join("write").join("shot.png")
        );
    }
}
