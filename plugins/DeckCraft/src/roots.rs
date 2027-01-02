//! 路径解析：把请求里相对的 `path` 按对应的根解成绝对路径再交给上游。
//!
//! **边界判定只在上游。** 上游 `deckcraft-cli mcp` 收 `--automation-read-root` /
//! `--automation-write-root`，越界由它拒绝，错误原样透传（形如
//! `automation path rejected: outside the write root <root>: <path>`）。插件**不做**
//! 插件侧越界判定——操作员确认的 `upstream-plus-resolve` 分工：插件只负责把根解成
//! 绝对路径显式传给上游、把相对 `path` 按根解析，好让结果不依赖子进程的工作目录。
//!
//! 解析规则：读类工具的相对路径按**第一个读根**，写类工具按**写根**。

use crate::config::Settings;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// 读上游（打开文稿、插入图片等）：相对路径按第一个读根解析。
    Read,
    /// 写上游（保存、导出等）：相对路径按写根解析。
    Write,
}

/// 工具在「根」这件事上站在哪一侧：`None` = 不碰文件（不解析路径）。
pub fn access_for(tool: &str) -> Option<Access> {
    match tool {
        // 读侧：打开文稿、插入图片、列目录
        "open_presentation" | "insert_picture" | "list_presentations" | "inspect_document"
        | "inspect_slide" | "list_commands" | "agent_folders" => Some(Access::Read),
        // 写侧：保存、新建、导出、出图
        "save_presentation" | "new_presentation" | "export" | "render_slide" => {
            Some(Access::Write)
        }
        _ => None,
    }
}

/// 工具的参数里哪个字段是路径（`None` = 这个工具的参数里没有路径字段）。
///
/// 上游 v0.21.0 的路径参数取自 `tools/list` 的 inputSchema（见验收记录）；
/// 只列确实带路径的工具，其余工具的参数原样转发。
pub fn path_field(tool: &str) -> Option<&'static str> {
    match tool {
        "open_presentation"
        | "save_presentation"
        | "new_presentation"
        | "insert_picture"
        | "list_presentations"
        | "export"
        | "render_slide" => Some("path"),
        _ => None,
    }
}

/// 把参数里的相对 `path` 改写成按根解析出来的绝对路径。
///
/// 越界**不在这里**拦：上游会拒绝，错误原样透传。不是字符串（或空串）就原样交给
/// 上游去抱怨。
pub fn resolve(settings: &Settings, tool: &str, arguments: &mut Value) {
    let Some(access) = access_for(tool) else {
        return;
    };
    let Some(field) = path_field(tool) else {
        return;
    };
    let Some(slot) = arguments.get_mut(field) else {
        return;
    };
    let Some(raw) = slot.as_str().map(str::to_string) else {
        return;
    };
    if raw.trim().is_empty() {
        return;
    }
    *slot = Value::String(
        absolutize(settings, access, &raw)
            .to_string_lossy()
            .to_string(),
    );
}

/// 按侧把一条路径解成绝对路径（相对路径按对应的根解析），不校验存在性。
pub fn absolutize(settings: &Settings, access: Access, raw: &str) -> PathBuf {
    let base = match access {
        Access::Write => settings.write_root.clone(),
        Access::Read => settings
            .read_roots
            .first()
            .cloned()
            .unwrap_or_else(|| settings.write_root.clone()),
    };
    normalize(&if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        base.join(raw)
    })
}

/// 这条路径属于哪个根：先看写根，再看各个读根；都不沾就归到写根。
///
/// 只用于记录「最近文稿」的 `root` 字段，不参与任何放行/拒绝判断。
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

/// Windows 的路径不分大小写，比较时要忽略大小写，否则用户写 `c:\...` 会被认成别处。
fn same_component(left: &std::ffi::OsStr, right: &std::ffi::OsStr) -> bool {
    if cfg!(windows) {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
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
    fn a_relative_read_path_lands_under_the_first_read_root() {
        let root = std::env::temp_dir().join("deckcraft-roots-read");
        let settings = settings(&root);
        let mut arguments = serde_json::json!({ "path": "specs/a.pptx" });

        resolve(&settings, "open_presentation", &mut arguments);

        assert_eq!(
            Path::new(arguments["path"].as_str().unwrap()),
            root.join("read").join("specs").join("a.pptx")
        );
    }

    #[test]
    fn a_relative_write_path_lands_under_the_write_root() {
        let root = std::env::temp_dir().join("deckcraft-roots-write");
        let settings = settings(&root);
        let mut arguments = serde_json::json!({ "path": "deck.pptx" });

        resolve(&settings, "save_presentation", &mut arguments);

        assert_eq!(
            Path::new(arguments["path"].as_str().unwrap()),
            root.join("write").join("deck.pptx")
        );
    }

    #[test]
    fn an_absolute_path_is_kept_as_it_is_so_the_upstream_can_judge_it() {
        let root = std::env::temp_dir().join("deckcraft-roots-absolute");
        let settings = settings(&root);
        let outside = root.join("elsewhere").join("leak.pptx");
        let mut arguments = serde_json::json!({ "path": outside.display().to_string() });

        resolve(&settings, "save_presentation", &mut arguments);

        // 插件既不拦也不改写绝对路径：越界与否由上游说。
        assert_eq!(arguments["path"], serde_json::json!(outside.display().to_string()));
    }

    #[test]
    fn tools_without_a_path_parameter_are_left_alone() {
        let root = std::env::temp_dir().join("deckcraft-roots-none");
        let settings = settings(&root);
        let mut arguments = serde_json::json!({ "slide": 1, "path": "not-a-file-arg.pptx" });

        resolve(&settings, "add_slide", &mut arguments);

        assert_eq!(arguments["path"], serde_json::json!("not-a-file-arg.pptx"));
    }

    #[test]
    fn root_of_picks_the_root_a_path_lives_under() {
        let root = std::env::temp_dir().join("deckcraft-roots-of");
        let settings = settings(&root);

        assert_eq!(
            root_of(&settings, &root.join("write").join("a.pptx")),
            root.join("write")
        );
        assert_eq!(
            root_of(&settings, &root.join("read").join("a.pptx")),
            root.join("read")
        );
    }
}
