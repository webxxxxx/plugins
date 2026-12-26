//! agent 审批安全默认规则（票 08）：只读工具与工作区内普通写自动批准；工作区外
//! 写入、删除/破坏性、命令/网络/安装/远端/凭据等一律转 Decision。

use std::path::{Component, Path, PathBuf};

use serde_json::Value;

pub(super) fn short_text(value: &Value, max: usize) -> String {
    let text = value.to_string();
    if text.chars().count() <= max {
        text
    } else {
        text.chars().take(max).collect::<String>() + "…"
    }
}

fn normalize_lexical(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::Normal(part) => out.push(part),
        }
    }
    Some(out)
}

fn path_inside_workspace(raw: &str, workspace: &Path) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let candidate = Path::new(trimmed);
    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        workspace.join(candidate)
    };
    let Some(normalized) = normalize_lexical(&joined) else {
        return false;
    };
    let root = normalize_lexical(workspace).unwrap_or_else(|| workspace.to_path_buf());
    normalized.starts_with(&root)
}

const READ_ONLY_TOOLS: &[&str] = &[
    "read_file",
    "read",
    "list_files",
    "list_directories",
    "search",
    "grep",
    "glob",
    "file_preview",
    "file_download",
    "get_file",
    "get_asset",
    "list_pages",
    "get_page",
    "get_app_meta",
    "status",
    "state",
    "session_status",
    "session_view",
    "history_turns",
    "sessions_list",
    "projects_list",
    "jobs_list",
    "jobs_output",
    "preferences_get",
    "extensions_list",
];

const WORKSPACE_WRITE_TOOLS: &[&str] = &[
    "write_file",
    "edit_file",
    "create_file",
    "save_file",
    "patch_file",
    "apply_patch",
    "append_file",
    "str_replace",
];

const PATH_KEYS: &[&str] = &["path", "file", "file_path", "filePath", "target", "dir"];

fn arg_path(arguments: &Value) -> Option<String> {
    let object = arguments.as_object()?;
    for key in PATH_KEYS {
        if let Some(text) = object.get(*key).and_then(Value::as_str) {
            if !text.trim().is_empty() {
                return Some(text.to_string());
            }
        }
    }
    None
}

pub(super) fn classify_approval(tool_name: &str, arguments: &Value, workspace: &Path) -> (&'static str, &'static str, String) {
    let tool = tool_name.to_ascii_lowercase();
    if READ_ONLY_TOOLS.contains(&tool.as_str()) {
        return ("auto_approve", "read_only_tool", "只读工具自动批准".to_string());
    }
    if WORKSPACE_WRITE_TOOLS.contains(&tool.as_str()) {
        return match arg_path(arguments) {
            Some(path) if path_inside_workspace(&path, workspace) => (
                "auto_approve",
                "workspace_write",
                "工作区内普通写文件自动批准".to_string(),
            ),
            Some(path) => (
                "decision",
                "outside_workspace",
                format!("写文件目标在工作区外：{path}"),
            ),
            None => (
                "decision",
                "write_unknown_path",
                "写文件工具未给出可判定路径，转待办".to_string(),
            ),
        };
    }
    for (needle, rule, reason) in [
        ("delete", "destructive", "删除/破坏性操作必须人工确认"),
        ("remove", "destructive", "删除/破坏性操作必须人工确认"),
        ("unlink", "destructive", "删除/破坏性操作必须人工确认"),
        ("rm", "destructive", "删除/破坏性操作必须人工确认"),
    ] {
        if tool == needle || tool.contains(needle) {
            return ("decision", rule, reason.to_string());
        }
    }
    for (needle, rule, reason) in [
        ("run", "command", "执行命令/非白名单外部命令必须人工确认"),
        ("exec", "command", "执行命令/非白名单外部命令必须人工确认"),
        ("shell", "command", "执行命令/非白名单外部命令必须人工确认"),
        ("bash", "command", "执行命令/非白名单外部命令必须人工确认"),
        ("command", "command", "执行命令/非白名单外部命令必须人工确认"),
        ("terminal", "command", "执行命令/非白名单外部命令必须人工确认"),
        ("fetch", "network", "网络访问/下载必须人工确认"),
        ("http", "network", "网络访问/下载必须人工确认"),
        ("download", "network", "网络访问/下载必须人工确认"),
        ("install", "network", "安装依赖/软件必须人工确认"),
        ("push", "git_remote", "git 远端操作必须人工确认"),
        ("secret", "credential", "修改凭据/环境/系统配置必须人工确认"),
        ("credential", "credential", "修改凭据/环境/系统配置必须人工确认"),
        ("env", "credential", "修改凭据/环境/系统配置必须人工确认"),
    ] {
        if tool.contains(needle) {
            return ("decision", rule, reason.to_string());
        }
    }
    (
        "decision",
        "unclassified",
        format!("规则无法判定工具 {tool_name}，转人工待办"),
    )
}

