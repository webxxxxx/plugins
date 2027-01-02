//! 路径解析：把请求里相对的 `path` 按对应的根解成绝对路径再交给上游。
//!
//! **边界判定只在上游。** 上游 `pdfcraft-cli mcp` 收 `--automation-read-root` /
//! `--automation-write-root`，越界由它拒绝，错误原样透传（形如
//! `automation path rejected: outside the write root <root>: <path>`）。插件**不做**
//! 插件侧越界判定——操作员确认的 `upstream-plus-resolve` 分工：插件只负责把根解成
//! 绝对路径显式传给上游、把相对 `path` 按根解析，好让结果不依赖子进程的工作目录。
//!
//! 解析规则：读类工具的相对路径按**第一个读根**，写类工具按**写根**。
//!
//! 表里只列规格 1.1 点名的 pdfcraft 工具；**票 04 用 `pdfcraft-cli tools` 的
//! inputSchema 无头实测定稿后按实际参数名修订**。没列出来的工具参数一律原样转发
//! （不猜它的参数外形）。

use crate::config::Settings;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// 读上游（打开文档、检查、出图）：相对路径按第一个读根解析。
    Read,
    /// 写上游（保存、导出、合并、拆分、优化）：相对路径按写根解析。
    Write,
}

/// 工具在「根」这件事上站在哪一侧：`None` = 不碰文件（不解析路径）。
///
/// 这里说的是该工具**主路径参数**那一侧（`doc_open` 的 `path` 在读根、
/// `doc_save` / 导出类的 `path` 在写根）。实测（`pdfcraft-cli` v0.23.2 的 argument
/// 外形）：除 `doc_open` 吃文件路径外，其余文档工具吃的是 `doc` **文档 id**，
/// 所以它们没有路径可解析。
pub fn access_for(tool: &str) -> Option<Access> {
    match tool {
        // 读侧（文件路径进来）
        "doc_open" => Some(Access::Read),
        // 写侧（把文件写出去）
        "doc_save" | "doc_export_text" | "doc_export_images" | "doc_export_data"
        | "doc_export_office" | "doc_optimize" | "doc_combine" => Some(Access::Write),
        _ => None,
    }
}

/// 一个路径字段：字段名、属于哪一侧、是不是字符串数组。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathField {
    pub field: &'static str,
    pub access: Access,
    pub array: bool,
}

const fn scalar(field: &'static str, access: Access) -> PathField {
    PathField {
        field,
        access,
        array: false,
    }
}

const fn array(field: &'static str, access: Access) -> PathField {
    PathField {
        field,
        access,
        array: true,
    }
}

const OPEN: &[PathField] = &[scalar("path", Access::Read)];
const SAVE: &[PathField] = &[scalar("path", Access::Write)];
const EXPORT_IMAGES: &[PathField] = &[scalar("folder", Access::Write)];
const COMBINE: &[PathField] = &[array("paths", Access::Read), scalar("out", Access::Write)];
const SPLIT: &[PathField] = &[scalar("out_dir", Access::Write)];

/// 工具的参数里哪些字段是路径（实测的 argument 外形；空 = 这个工具没有路径参数）。
///
/// 依据 `pdfcraft-cli` v0.23.2 的 `tools` 表：`doc_open{path}`（读根）、
/// `doc_save{doc,path}` / `doc_optimize{doc,path}` / `doc_export_*{doc,path|folder}`
/// （写根）、`doc_split{doc,out_dir}`（写根）、`doc_combine{paths[],out}`（读根 + 写根）。
/// 其余工具（`doc_inspect` / `text_extract` / `text_find` / `doc_close` /
/// `render_preview` / `command_*`）吃 `doc` 或别的标量，**没有路径参数**。
pub fn path_fields(tool: &str) -> &'static [PathField] {
    match tool {
        "doc_open" => OPEN,
        "doc_save" | "doc_export_text" | "doc_export_data" | "doc_export_office"
        | "doc_optimize" => SAVE,
        "doc_export_images" => EXPORT_IMAGES,
        "doc_split" => SPLIT,
        "doc_combine" => COMBINE,
        _ => &[],
    }
}

/// 把参数里的相对路径改写成按根解析出来的绝对路径。
///
/// 越界**不在这里**拦：上游会拒绝，错误原样透传（实测原文形如
/// `automation path rejected: outside the write root <root>: <path>`）。
/// 不是字符串（或空串）就原样交给上游去抱怨。
pub fn resolve(settings: &Settings, tool: &str, arguments: &mut Value) {
    for field in path_fields(tool) {
        let Some(slot) = arguments.get_mut(field.field) else {
            continue;
        };
        if field.array {
            let Some(items) = slot.as_array_mut() else {
                continue;
            };
            for item in items.iter_mut() {
                resolve_slot(settings, field.access, item);
            }
        } else {
            resolve_slot(settings, field.access, slot);
        }
    }
}

fn resolve_slot(settings: &Settings, access: Access, slot: &mut Value) {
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
/// 只用于记录「最近文档」的 `root` 字段，不参与任何放行/拒绝判断。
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

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(root: &Path) -> Settings {
        Settings {
            cli_path: String::new(),
            read_roots: vec![root.join("read"), root.join("read2")],
            write_root: root.join("write"),
            timeout_ms: 60_000,
            extra_args: Vec::new(),
            env: Vec::new(),
        }
    }

    #[test]
    fn a_relative_read_path_lands_under_the_first_read_root() {
        let root = std::env::temp_dir().join("pdfcraft-roots-read");
        let settings = settings(&root);
        let mut arguments = serde_json::json!({ "path": "specs/a.pdf" });

        resolve(&settings, "doc_open", &mut arguments);

        assert_eq!(
            Path::new(arguments["path"].as_str().unwrap()),
            root.join("read").join("specs").join("a.pdf")
        );
    }

    #[test]
    fn a_relative_write_path_lands_under_the_write_root() {
        let root = std::env::temp_dir().join("pdfcraft-roots-write");
        let settings = settings(&root);
        let mut arguments = serde_json::json!({ "path": "out.pdf" });

        resolve(&settings, "doc_save", &mut arguments);

        assert_eq!(
            Path::new(arguments["path"].as_str().unwrap()),
            root.join("write").join("out.pdf")
        );
    }

    #[test]
    fn an_absolute_path_is_kept_as_it_is_so_the_upstream_can_judge_it() {
        let root = std::env::temp_dir().join("pdfcraft-roots-absolute");
        let settings = settings(&root);
        let outside = root.join("elsewhere").join("leak.pdf");
        let mut arguments = serde_json::json!({ "path": outside.display().to_string() });

        resolve(&settings, "doc_save", &mut arguments);

        // 插件既不拦也不改写绝对路径：越界与否由上游说。
        assert_eq!(
            arguments["path"],
            serde_json::json!(outside.display().to_string())
        );
    }

    #[test]
    fn tools_without_a_path_parameter_are_left_alone() {
        let root = std::env::temp_dir().join("pdfcraft-roots-none");
        let settings = settings(&root);
        // 实测：`doc_inspect` 之类吃的是 doc id，参数里就算混进个 path 也不是它的路径字段。
        let mut arguments = serde_json::json!({ "doc": 1, "path": "not-a-file-arg.pdf" });

        resolve(&settings, "doc_inspect", &mut arguments);

        assert_eq!(arguments["path"], serde_json::json!("not-a-file-arg.pdf"));
    }

    #[test]
    fn a_dot_dot_segment_is_normalized_before_the_upstream_sees_it() {
        let root = std::env::temp_dir().join("pdfcraft-roots-dotdot");
        let settings = settings(&root);
        let mut arguments = serde_json::json!({ "path": "sub/../a.pdf" });

        resolve(&settings, "doc_save", &mut arguments);

        assert_eq!(
            Path::new(arguments["path"].as_str().unwrap()),
            root.join("write").join("a.pdf")
        );
    }

    #[test]
    fn doc_split_out_dir_is_resolved_against_the_write_root() {
        // 实测：out_dir 不在写根里时上游会原样拒绝
        // （`automation path rejected: outside the write root …`）。
        let root = std::env::temp_dir().join("pdfcraft-roots-split");
        let settings = settings(&root);
        let mut arguments = serde_json::json!({ "doc": 1, "out_dir": "split" });

        resolve(&settings, "doc_split", &mut arguments);

        assert_eq!(
            Path::new(arguments["out_dir"].as_str().unwrap()),
            root.join("write").join("split")
        );
    }

    #[test]
    fn doc_combine_resolves_inputs_against_the_read_root_and_the_output_against_the_write_root() {
        let root = std::env::temp_dir().join("pdfcraft-roots-combine");
        let settings = settings(&root);
        let mut arguments =
            serde_json::json!({ "paths": ["a.pdf", "sub/b.pdf"], "out": "merged.pdf" });

        resolve(&settings, "doc_combine", &mut arguments);

        assert_eq!(
            Path::new(arguments["paths"][0].as_str().unwrap()),
            root.join("read").join("a.pdf")
        );
        assert_eq!(
            Path::new(arguments["paths"][1].as_str().unwrap()),
            root.join("read").join("sub").join("b.pdf")
        );
        assert_eq!(
            Path::new(arguments["out"].as_str().unwrap()),
            root.join("write").join("merged.pdf")
        );
    }

    #[test]
    fn the_measured_argument_shape_is_what_the_tables_carry() {
        // 实测 v0.23.2：只有 doc_open 吃文件路径，其余文档工具吃 doc id。
        assert_eq!(access_for("doc_open"), Some(Access::Read));
        assert_eq!(access_for("doc_save"), Some(Access::Write));
        assert_eq!(access_for("doc_export_text"), Some(Access::Write));
        assert_eq!(access_for("doc_export_images"), Some(Access::Write));
        assert_eq!(access_for("doc_combine"), Some(Access::Write));
        assert_eq!(access_for("doc_optimize"), Some(Access::Write));
        // 吃 doc id 的工具没有路径可解析
        for tool in [
            "doc_inspect",
            "text_extract",
            "text_find",
            "doc_close",
            "render_preview",
            "command_list",
            "command_run",
            "command_batch",
        ] {
            assert!(
                path_fields(tool).is_empty(),
                "{tool} 实测没有路径参数，不该被解析"
            );
        }
        assert_eq!(path_fields("doc_split")[0].field, "out_dir");
        assert_eq!(path_fields("doc_export_images")[0].field, "folder");
        assert!(path_fields("doc_combine")[0].array, "paths 是字符串数组");
    }
}
