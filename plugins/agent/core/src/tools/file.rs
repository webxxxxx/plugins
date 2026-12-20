use std::path::Path;

use async_trait::async_trait;
use glob::Pattern;
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value};
use walkdir::WalkDir;

use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolPermission, ToolSpec};

use super::path::{resolve_read_root_path, resolve_workspace_path};

const MAX_READ_FILE_BYTES: usize = 128 * 1024;
const MAX_GREP_MATCHES: usize = 200;
const MAX_GREP_LINE_CHARS: usize = 300;
const MAX_GREP_OUTPUT_BYTES: usize = 64 * 1024;
const MAX_GLOB_RESULTS: usize = 1000;
const MAX_GREP_FILE_BYTES: u64 = 2 * 1024 * 1024;
const IGNORED_WALK_DIRS: &[&str] = &[
    "target",
    "node_modules",
    ".git",
    ".worktrees",
    "__pycache__",
    ".venv",
    "venv",
];

fn parse_arguments<T: for<'de> Deserialize<'de>>(arguments: Value) -> Result<T, ToolError> {
    serde_json::from_value(arguments)
        .map_err(|error| ToolError::InvalidArguments(error.to_string()))
}

fn is_ignored_walk_dir(entry: &walkdir::DirEntry) -> bool {
    entry.file_type().is_dir()
        && entry
            .file_name()
            .to_str()
            .is_some_and(|name| IGNORED_WALK_DIRS.contains(&name))
}

fn workspace_root(context: &ToolContext) -> Result<std::path::PathBuf, ToolError> {
    std::fs::canonicalize(&context.workspace)
        .map_err(|error| ToolError::Failed(format!("workspace 不可用：{error}")))
}

fn relative_display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// 读取工作区内的 UTF-8 文件。
pub struct ReadFileTool;

#[derive(Deserialize)]
struct ReadArgs {
    path: String,
    #[serde(default)]
    offset: Option<usize>,
    #[serde(default)]
    limit: Option<usize>,
}

#[async_trait]
impl Tool for ReadFileTool {
    fn is_concurrency_safe(&self, _arguments: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "read_file",
            "读取 UTF-8 文本文件；path 通常是工作区相对路径；full_access 模式允许工作区之外的路径；技能资源可使用技能目录给出的绝对路径。单次最多返回 128KB，超出会截断；大文件请用 offset（从 1 开始的行号）和 limit（行数）分段读取。",
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "offset": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "可选；起始行号（从 1 开始）"
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "可选；最多读取的行数"
                    }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
        )
    }

    async fn execute(
        &self,
        context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        let args: ReadArgs = parse_arguments(arguments)?;
        if matches!(args.offset, Some(0)) || matches!(args.limit, Some(0)) {
            return Err(ToolError::InvalidArguments(
                "offset 和 limit 必须大于 0".to_string(),
            ));
        }
        let path = if Path::new(&args.path).is_absolute() && !context.full_access {
            resolve_read_root_path(&context.read_roots, &args.path)?
        } else {
            resolve_workspace_path(
                &context.workspace,
                &args.path,
                false,
                context.full_access,
            )?
        };
        let content = tokio::fs::read_to_string(&path)
            .await
            .map_err(|error| ToolError::Failed(format!("读取 {} 失败：{error}", args.path)))?;
        let mut output = if args.offset.is_some() || args.limit.is_some() {
            let skip = args.offset.unwrap_or(1).saturating_sub(1);
            let lines: Vec<&str> = content
                .lines()
                .skip(skip)
                .take(args.limit.unwrap_or(usize::MAX))
                .collect();
            lines.join("\n")
        } else {
            content
        };
        if output.len() > MAX_READ_FILE_BYTES {
            let mut end = MAX_READ_FILE_BYTES;
            while !output.is_char_boundary(end) {
                end -= 1;
            }
            if let Some(newline) = output[..end].rfind('\n') {
                end = newline + 1;
            }
            output.truncate(end);
            output.push_str(&format!(
                "\n\n[内容已截断：单次最多读取 {}KB。请用 offset/limit 分段继续读取。]",
                MAX_READ_FILE_BYTES / 1024
            ));
        }
        Ok(ToolOutput::success(output))
    }
}

/// 写入工作区内的文件；需要写权限。
pub struct WriteFileTool;

#[derive(Deserialize)]
struct WriteArgs {
    path: String,
    content: String,
}

#[async_trait]
impl Tool for WriteFileTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "write_file",
            "写入 UTF-8 文件；会创建缺失的父目录。path 默认是工作区相对路径；full_access 模式允许工作区外的绝对路径或相对路径。",
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "content": {"type": "string"}
                },
                "required": ["path", "content"],
                "additionalProperties": false
            }),
        )
    }

    fn permission(&self) -> ToolPermission {
        ToolPermission::Write
    }

    async fn execute(
        &self,
        context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        let args: WriteArgs = parse_arguments(arguments)?;
        let path = resolve_workspace_path(
            &context.workspace,
            &args.path,
            false,
            context.full_access,
        )?;
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|error| ToolError::Failed(format!("创建目录失败：{error}")))?;
        }
        tokio::fs::write(&path, args.content.as_bytes())
            .await
            .map_err(|error| ToolError::Failed(format!("写入 {} 失败：{error}", args.path)))?;
        Ok(ToolOutput::success(format!(
            "已写入 {} 字节：{}",
            args.content.len(),
            args.path
        )))
    }
}

/// 对工作区文件做精确文本替换；需要写权限。
pub struct EditFileTool;

#[derive(Deserialize)]
struct EditArgs {
    path: String,
    old: String,
    new: String,
    #[serde(default)]
    replace_all: bool,
}

#[async_trait]
impl Tool for EditFileTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "edit_file",
            "把文件中的一段精确文本替换为另一段文本；默认只替换第一处，replace_all=true 时全部替换。默认 path 为工作区相对路径；full_access 模式允许工作区外路径。",
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "old": {"type": "string"},
                    "new": {"type": "string"},
                    "replace_all": {"type": "boolean"}
                },
                "required": ["path", "old", "new"],
                "additionalProperties": false
            }),
        )
    }

    fn permission(&self) -> ToolPermission {
        ToolPermission::Write
    }

    async fn execute(
        &self,
        context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        let args: EditArgs = parse_arguments(arguments)?;
        if args.old.is_empty() {
            return Err(ToolError::InvalidArguments("old 不能为空".to_string()));
        }
        let path = resolve_workspace_path(
            &context.workspace,
            &args.path,
            false,
            context.full_access,
        )?;
        let content = tokio::fs::read_to_string(&path)
            .await
            .map_err(|error| ToolError::Failed(format!("读取 {} 失败：{error}", args.path)))?;
        let occurrences = content.matches(&args.old).count();
        if occurrences == 0 {
            return Err(ToolError::Failed(format!(
                "未找到要替换的文本：{}",
                args.path
            )));
        }
        let (updated, replaced) = if args.replace_all {
            (content.replace(&args.old, &args.new), occurrences)
        } else {
            (content.replacen(&args.old, &args.new, 1), 1)
        };
        tokio::fs::write(&path, updated.as_bytes())
            .await
            .map_err(|error| ToolError::Failed(format!("写入 {} 失败：{error}", args.path)))?;
        Ok(ToolOutput::success(format!(
            "已替换 {replaced} 处：{}",
            args.path
        )))
    }
}

/// 用正则搜索工作区文本文件。
pub struct GrepTool;

#[derive(Deserialize)]
struct GrepArgs {
    pattern: String,
    path: Option<String>,
}

#[async_trait]
impl Tool for GrepTool {
    fn is_concurrency_safe(&self, _arguments: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "grep",
            "用正则搜索 UTF-8 文本文件，返回相对路径:行号:内容；path 可选，默认搜索整个工作区；full_access 模式 path 可为工作区外路径。",
            json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string"},
                    "path": {"type": "string"}
                },
                "required": ["pattern"],
                "additionalProperties": false
            }),
        )
    }

    async fn execute(
        &self,
        context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        let args: GrepArgs = parse_arguments(arguments)?;
        let pattern = Regex::new(&args.pattern)
            .map_err(|error| ToolError::InvalidArguments(format!("pattern 无效：{error}")))?;
        let root = resolve_workspace_path(
            &context.workspace,
            args.path.as_deref().unwrap_or("."),
            true,
            context.full_access,
        )?;
        if !root.exists() {
            return Err(ToolError::Failed(format!(
                "搜索路径不存在：{}",
                args.path.as_deref().unwrap_or(".")
            )));
        }
        let workspace_root = workspace_root(context)?;
        let mut matches = Vec::new();
        let mut output_bytes = 0usize;
        let mut truncated = false;
        let mut scanned = 0usize;
        'search: for entry in WalkDir::new(&root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| entry.depth() == 0 || !is_ignored_walk_dir(entry))
        {
            let entry = entry.map_err(|error| ToolError::Failed(format!("遍历失败：{error}")))?;
            if !entry.file_type().is_file() {
                continue;
            }
            scanned += 1;
            if scanned % 32 == 0 {
                if context.cancel.is_cancelled() {
                    return Err(ToolError::Cancelled);
                }
                tokio::task::yield_now().await;
            }
            if entry
                .metadata()
                .map(|metadata| metadata.len() > MAX_GREP_FILE_BYTES)
                .unwrap_or(true)
            {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            for (index, line) in text.lines().enumerate() {
                if !pattern.is_match(line) {
                    continue;
                }
                if matches.len() >= MAX_GREP_MATCHES {
                    truncated = true;
                    break 'search;
                }
                let preview = if line.chars().count() > MAX_GREP_LINE_CHARS {
                    truncated = true;
                    let mut clipped: String = line.chars().take(MAX_GREP_LINE_CHARS).collect();
                    clipped.push('…');
                    clipped
                } else {
                    line.to_string()
                };
                let entry = format!(
                    "{}:{}:{}",
                    relative_display(&workspace_root, entry.path()),
                    index + 1,
                    preview
                );
                if output_bytes + entry.len() + 1 > MAX_GREP_OUTPUT_BYTES {
                    truncated = true;
                    break 'search;
                }
                output_bytes += entry.len() + 1;
                matches.push(entry);
            }
        }
        let mut output = if matches.is_empty() {
            "没有匹配".to_string()
        } else {
            matches.join("\n")
        };
        if truncated {
            output.push_str(&format!(
                "\n[输出已截断：最多 {MAX_GREP_MATCHES} 条匹配、每行 {MAX_GREP_LINE_CHARS} 字符、总计 {}KB]",
                MAX_GREP_OUTPUT_BYTES / 1024
            ));
        }
        Ok(ToolOutput::success(output))
    }
}

/// 用 glob 查找工作区文件。
pub struct GlobTool;

#[derive(Deserialize)]
struct GlobArgs {
    pattern: String,
    path: Option<String>,
}

#[async_trait]
impl Tool for GlobTool {
    fn is_concurrency_safe(&self, _arguments: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "glob",
            "按 glob 模式查找文件，返回相对路径；path 可选，默认搜索整个工作区；full_access 模式 path 可为工作区外路径。",
            json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string"},
                    "path": {"type": "string"}
                },
                "required": ["pattern"],
                "additionalProperties": false
            }),
        )
    }

    async fn execute(
        &self,
        context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError> {
        let args: GlobArgs = parse_arguments(arguments)?;
        let pattern = Pattern::new(&args.pattern)
            .map_err(|error| ToolError::InvalidArguments(format!("pattern 无效：{error}")))?;
        let root = resolve_workspace_path(
            &context.workspace,
            args.path.as_deref().unwrap_or("."),
            true,
            context.full_access,
        )?;
        if !root.exists() {
            return Err(ToolError::Failed(format!(
                "搜索路径不存在：{}",
                args.path.as_deref().unwrap_or(".")
            )));
        }
        let workspace_root = workspace_root(context)?;
        let mut results = Vec::new();
        let mut truncated = false;
        let mut scanned = 0usize;
        for entry in WalkDir::new(&root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| entry.depth() == 0 || !is_ignored_walk_dir(entry))
        {
            let entry = entry.map_err(|error| ToolError::Failed(format!("遍历失败：{error}")))?;
            if !entry.file_type().is_file() {
                continue;
            }
            scanned += 1;
            if scanned % 64 == 0 {
                if context.cancel.is_cancelled() {
                    return Err(ToolError::Cancelled);
                }
                tokio::task::yield_now().await;
            }
            let relative = relative_display(&workspace_root, entry.path());
            if !pattern.matches(&relative) {
                continue;
            }
            if results.len() >= MAX_GLOB_RESULTS {
                truncated = true;
                break;
            }
            results.push(relative);
        }
        results.sort();
        let mut output = if results.is_empty() {
            "没有匹配".to_string()
        } else {
            results.join("\n")
        };
        if truncated {
            output.push_str(&format!("\n[仅返回前 {MAX_GLOB_RESULTS} 个结果]"));
        }
        Ok(ToolOutput::success(output))
    }
}
