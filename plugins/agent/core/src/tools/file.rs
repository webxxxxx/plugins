use std::path::{Path, PathBuf};

use async_trait::async_trait;
use glob::Pattern;
use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncSeekExt, BufReader};
use walkdir::WalkDir;

use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolPermission, ToolSpec};

use super::path::{resolve_read_root_path, resolve_workspace_path};

const MAX_READ_FILE_BYTES: usize = 128 * 1024;
const MAX_READ_LINE_CHARS: usize = 4_000;
const MAX_GREP_MATCHES: usize = 200;
const MAX_GREP_LINE_CHARS: usize = 300;
const MAX_GREP_OUTPUT_BYTES: usize = 64 * 1024;
const MAX_GLOB_RESULTS: usize = 1000;
const MAX_GLOB_PAGE_LIMIT: usize = 10_000;
const MAX_GLOB_SCAN_RESULTS: usize = 100_000;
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

/// 解析工具路径：工作区相对路径；非 full_access 时绝对路径只允许落在只读资源根内
/// （技能目录、会话 spill/笔记目录）。
fn resolve_tool_path(
    context: &ToolContext,
    input: &str,
    allow_root: bool,
) -> Result<PathBuf, ToolError> {
    if Path::new(input).is_absolute() && !context.full_access {
        resolve_read_root_path(&context.read_roots, input)
    } else {
        resolve_workspace_path(&context.workspace, input, allow_root, context.full_access)
    }
}

fn clip_line_chars(line: &str, max_chars: usize) -> (String, bool) {
    if line.chars().count() <= max_chars {
        (line.to_string(), false)
    } else {
        let mut clipped: String = line.chars().take(max_chars).collect();
        clipped.push('…');
        (clipped, true)
    }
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
    #[serde(default)]
    byte_offset: Option<usize>,
    #[serde(default)]
    byte_limit: Option<usize>,
}

#[async_trait]
impl Tool for ReadFileTool {
    fn is_concurrency_safe(&self, _arguments: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "read_file",
            "读取 UTF-8 文本文件；path 通常是工作区相对路径；full_access 模式允许工作区之外的路径；技能资源与会话 spill/笔记可使用只读根内的绝对路径。默认按行读取，支持 offset（从 1 开始的行号）与 limit（行数）；单行超长或需要精确回读单行大输出时可用 byte_offset（0 开始字节偏移）+ byte_limit（最多字节数，单次最多 128KB）。行模式输出末尾带 total_lines/returned_lines/range/has_more/next_offset，字节模式带 total_bytes/byte_offset/returned_bytes/has_more/next_byte_offset。",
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
                    },
                    "byte_offset": {
                        "type": "integer",
                        "minimum": 0,
                        "description": "可选；按字节读取的起始偏移（从 0 开始，不能与 offset/limit 同用）"
                    },
                    "byte_limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 131072,
                        "description": "可选；按字节读取的最多字节数（单次最多 128KB）"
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
        let path = resolve_tool_path(context, &args.path, false)?;
        if args.byte_offset.is_some() || args.byte_limit.is_some() {
            if args.offset.is_some() || args.limit.is_some() {
                return Err(ToolError::InvalidArguments(
                    "byte_offset/byte_limit 不能与 offset/limit 同时使用".to_string(),
                ));
            }
            let byte_limit = args.byte_limit.unwrap_or(MAX_READ_FILE_BYTES);
            if byte_limit == 0 || byte_limit > MAX_READ_FILE_BYTES {
                return Err(ToolError::InvalidArguments(format!(
                    "byte_limit 必须在 1 到 {MAX_READ_FILE_BYTES} 之间"
                )));
            }
            let mut file = tokio::fs::File::open(&path)
                .await
                .map_err(|error| ToolError::Failed(format!("读取 {} 失败：{error}", args.path)))?;
            let total_bytes = file
                .metadata()
                .await
                .map_err(|error| ToolError::Failed(format!("读取 {} 失败：{error}", args.path)))?
                .len() as usize;
            let desired = args.byte_offset.unwrap_or(0).min(total_bytes);
            let read_start = desired.saturating_sub(3);
            file.seek(std::io::SeekFrom::Start(read_start as u64))
                .await
                .map_err(|error| ToolError::Failed(format!("读取 {} 失败：{error}", args.path)))?;
            let to_read = (total_bytes - read_start).min(byte_limit.saturating_add(3));
            let mut buffer = vec![0_u8; to_read];
            file.read_exact(&mut buffer)
                .await
                .map_err(|error| ToolError::Failed(format!("读取 {} 失败：{error}", args.path)))?;
            let mut start = desired - read_start;
            let mut end = (start + byte_limit).min(buffer.len());
            while start < end && std::str::from_utf8(&buffer[start..end]).is_err() {
                if std::str::from_utf8(&buffer[start + 1..end]).is_ok() {
                    start += 1;
                } else if std::str::from_utf8(&buffer[start..end - 1]).is_ok() {
                    end -= 1;
                } else {
                    // 区间过长或纯二进制/多字节连续损坏时，退化为 lossy 文本并继续。
                    break;
                }
            }
            let body = String::from_utf8_lossy(&buffer[start..end]);
            let returned_bytes = end.saturating_sub(start);
            let next_byte_offset = read_start + end;
            let has_more = next_byte_offset < total_bytes;
            let mut output = body.into_owned();
            let footer = format!(
                "[read_file] mode=bytes; total_bytes={total_bytes}; byte_offset={}; returned_bytes={returned_bytes}; has_more={has_more}; next_byte_offset={}",
                read_start + start,
                if has_more {
                    next_byte_offset.to_string()
                } else {
                    "null".to_string()
                }
            );
            if output.is_empty() {
                output.push_str(&footer);
            } else {
                output.push_str("\n\n");
                output.push_str(&footer);
            }
            return Ok(ToolOutput::success(output));
        }
        let file = tokio::fs::File::open(&path)
            .await
            .map_err(|error| ToolError::Failed(format!("读取 {} 失败：{error}", args.path)))?;
        let mut reader = BufReader::new(file);
        let start_line = args.offset.unwrap_or(1);
        let max_lines = args.limit;
        let mut line_number = 0_usize;
        let mut total_lines = 0_usize;
        let mut returned_lines: Vec<String> = Vec::new();
        let mut output_bytes = 0_usize;
        let mut truncated_by_bytes = false;
        let mut clipped_any_line = false;
        let mut buffer = String::new();
        loop {
            buffer.clear();
            let read = reader
                .read_line(&mut buffer)
                .await
                .map_err(|error| ToolError::Failed(format!("读取 {} 失败：{error}", args.path)))?;
            if read == 0 {
                break;
            }
            line_number += 1;
            total_lines = line_number;
            if line_number < start_line {
                continue;
            }
            if let Some(limit) = max_lines {
                if line_number >= start_line.saturating_add(limit) {
                    continue;
                }
            }
            if truncated_by_bytes {
                continue;
            }
            let line = buffer.trim_end_matches(['\r', '\n']);
            let (clipped, line_clipped) = clip_line_chars(line, MAX_READ_LINE_CHARS);
            if line_clipped {
                clipped_any_line = true;
            }
            let extra_separator = usize::from(!returned_lines.is_empty());
            if output_bytes + extra_separator + clipped.len() > MAX_READ_FILE_BYTES {
                truncated_by_bytes = true;
                continue;
            }
            output_bytes += extra_separator + clipped.len();
            returned_lines.push(clipped);
        }
        let returned = returned_lines.len();
        let start_display = if returned > 0 {
            start_line
        } else if start_line <= total_lines {
            start_line
        } else {
            total_lines.saturating_add(1)
        };
        let end_display = if returned > 0 {
            start_line.saturating_add(returned - 1)
        } else {
            start_line.saturating_sub(1)
        };
        let has_more = returned > 0
            && (start_line.saturating_add(returned) <= total_lines || truncated_by_bytes);
        let next_offset = has_more.then(|| start_line.saturating_add(returned));
        let mut output = returned_lines.join("\n");
        let mut footer = format!(
            "[read_file] total_lines={total_lines}; returned_lines={returned}; range={start_display}-{end_display}; has_more={has_more}; next_offset={}",
            next_offset
                .map(|value| value.to_string())
                .unwrap_or_else(|| "null".to_string())
        );
        if clipped_any_line {
            footer.push_str("; clipped_lines=true");
        }
        if truncated_by_bytes {
            footer.push_str(&format!(
                "; truncated_by_bytes=true (单次最多 {}KB)",
                MAX_READ_FILE_BYTES / 1024
            ));
        }
        if output.is_empty() {
            output.push_str(&footer);
        } else {
            output.push_str("\n\n");
            output.push_str(&footer);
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
        if context.read_only {
            return Err(ToolError::Failed("只读会话不允许写文件".to_string()));
        }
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
        if context.read_only {
            return Err(ToolError::Failed("只读会话不允许修改文件".to_string()));
        }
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
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    offset: Option<usize>,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GrepMode {
    Content,
    FilesWithMatches,
    Count,
}

impl GrepMode {
    fn parse(mode: Option<&str>) -> Result<Self, ToolError> {
        match mode.unwrap_or("content") {
            "content" => Ok(Self::Content),
            "files_with_matches" => Ok(Self::FilesWithMatches),
            "count" => Ok(Self::Count),
            other => Err(ToolError::InvalidArguments(format!(
                "mode 必须是 content、files_with_matches 或 count，收到：{other}"
            ))),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Content => "content",
            Self::FilesWithMatches => "files_with_matches",
            Self::Count => "count",
        }
    }
}

#[async_trait]
impl Tool for GrepTool {
    fn is_concurrency_safe(&self, _arguments: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "grep",
            "用正则搜索 UTF-8 文本文件。mode=content（默认）返回 相对路径:行号:内容；mode=files_with_matches 只返回命中文件路径；mode=count 返回 相对路径:命中数。支持 offset（跳过的结果数）与 limit（本页最多条数，默认 200），输出末尾带 has_more/next_offset 分页元数据；path 可选，默认搜索整个工作区；full_access 或会话只读根（技能/spill/笔记）允许绝对路径。",
            json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string"},
                    "path": {"type": "string"},
                    "mode": {
                        "type": "string",
                        "enum": ["content", "files_with_matches", "count"]
                    },
                    "offset": {
                        "type": "integer",
                        "minimum": 0,
                        "description": "可选；跳过的结果条数"
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": MAX_GREP_MATCHES,
                        "description": "可选；本页最多返回条数（默认 200）"
                    }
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
        let mode = GrepMode::parse(args.mode.as_deref())?;
        let offset = args.offset.unwrap_or(0);
        let limit = args.limit.unwrap_or(MAX_GREP_MATCHES);
        if limit == 0 || limit > MAX_GREP_MATCHES {
            return Err(ToolError::InvalidArguments(format!(
                "limit 必须在 1 到 {MAX_GREP_MATCHES} 之间"
            )));
        }
        let pattern = Regex::new(&args.pattern)
            .map_err(|error| ToolError::InvalidArguments(format!("pattern 无效：{error}")))?;
        let root = resolve_tool_path(
            context,
            args.path.as_deref().unwrap_or("."),
            true,
        )?;
        if !root.exists() {
            return Err(ToolError::Failed(format!(
                "搜索路径不存在：{}",
                args.path.as_deref().unwrap_or(".")
            )));
        }
        let workspace_root = workspace_root(context)?;
        let mut results: Vec<String> = Vec::new();
        let mut output_bytes = 0usize;
        let mut entry_index = 0usize;
        let mut has_more = false;
        let mut line_clipped = false;
        let mut byte_truncated = false;
        let mut scanned = 0usize;
        let push_entry = |entry: String,
                              results: &mut Vec<String>,
                              output_bytes: &mut usize|
         -> Result<(), ()> {
            if *output_bytes + entry.len() + 1 > MAX_GREP_OUTPUT_BYTES {
                return Err(());
            }
            *output_bytes += entry.len() + 1;
            results.push(entry);
            Ok(())
        };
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
            let display_path = relative_display(&workspace_root, entry.path());
            match mode {
                GrepMode::Content => {
                    for (index, line) in text.lines().enumerate() {
                        if !pattern.is_match(line) {
                            continue;
                        }
                        if entry_index < offset {
                            entry_index += 1;
                            continue;
                        }
                        if results.len() >= limit {
                            has_more = true;
                            break 'search;
                        }
                        let (preview, clipped) = clip_line_chars(line, MAX_GREP_LINE_CHARS);
                        if clipped {
                            line_clipped = true;
                        }
                        let item = format!("{display_path}:{}:{preview}", index + 1);
                        if push_entry(item, &mut results, &mut output_bytes).is_err() {
                            byte_truncated = true;
                            has_more = true;
                            break 'search;
                        }
                        entry_index += 1;
                    }
                }
                GrepMode::FilesWithMatches => {
                    if !text.lines().any(|line| pattern.is_match(line)) {
                        continue;
                    }
                    if entry_index < offset {
                        entry_index += 1;
                        continue;
                    }
                    if results.len() >= limit {
                        has_more = true;
                        break 'search;
                    }
                    if push_entry(display_path, &mut results, &mut output_bytes).is_err() {
                        byte_truncated = true;
                        has_more = true;
                        break 'search;
                    }
                    entry_index += 1;
                }
                GrepMode::Count => {
                    let count = text.lines().filter(|line| pattern.is_match(line)).count();
                    if count == 0 {
                        continue;
                    }
                    if entry_index < offset {
                        entry_index += 1;
                        continue;
                    }
                    if results.len() >= limit {
                        has_more = true;
                        break 'search;
                    }
                    if push_entry(format!("{display_path}:{count}"), &mut results, &mut output_bytes)
                        .is_err()
                    {
                        byte_truncated = true;
                        has_more = true;
                        break 'search;
                    }
                    entry_index += 1;
                }
            }
        }
        let mut output = if results.is_empty() {
            "没有匹配".to_string()
        } else {
            results.join("\n")
        };
        let next_offset = has_more.then(|| offset.saturating_add(results.len()));
        if line_clipped || byte_truncated {
            output.push_str(&format!(
                "\n[输出已截断：每行最多 {MAX_GREP_LINE_CHARS} 字符、总计 {}KB]",
                MAX_GREP_OUTPUT_BYTES / 1024
            ));
        } else if has_more {
            output.push_str(&format!(
                "\n[输出已截断：最多返回 {limit} 条/页、共 {MAX_GREP_MATCHES} 条匹配上限]"
            ));
        }
        output.push_str(&format!(
            "\n[grep] mode={}; offset={offset}; returned={}; has_more={has_more}; next_offset={}",
            mode.as_str(),
            results.len(),
            next_offset
                .map(|value| value.to_string())
                .unwrap_or_else(|| "null".to_string())
        ));
        Ok(ToolOutput::success(output))
    }
}

/// 用 glob 查找工作区文件。
pub struct GlobTool;

#[derive(Deserialize)]
struct GlobArgs {
    pattern: String,
    path: Option<String>,
    #[serde(default)]
    offset: Option<usize>,
    #[serde(default)]
    limit: Option<usize>,
}

#[async_trait]
impl Tool for GlobTool {
    fn is_concurrency_safe(&self, _arguments: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "glob",
            "按 glob 模式查找文件，返回相对路径；支持 offset（跳过的结果数）与 limit（本页条数，默认 1000，最大 10000），输出末尾带 total/offset/returned/has_more/next_offset 分页元数据；path 可选，默认搜索整个工作区；full_access 或会话只读根（技能/spill/笔记）允许绝对路径。",
            json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string"},
                    "path": {"type": "string"},
                    "offset": {
                        "type": "integer",
                        "minimum": 0,
                        "description": "可选；跳过的结果数"
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": MAX_GLOB_PAGE_LIMIT,
                        "description": "可选；本页最多返回条数（默认 1000）"
                    }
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
        let offset = args.offset.unwrap_or(0);
        let limit = args.limit.unwrap_or(MAX_GLOB_RESULTS);
        if limit == 0 || limit > MAX_GLOB_PAGE_LIMIT {
            return Err(ToolError::InvalidArguments(format!(
                "limit 必须在 1 到 {MAX_GLOB_PAGE_LIMIT} 之间"
            )));
        }
        let pattern = Pattern::new(&args.pattern)
            .map_err(|error| ToolError::InvalidArguments(format!("pattern 无效：{error}")))?;
        let root = resolve_tool_path(
            context,
            args.path.as_deref().unwrap_or("."),
            true,
        )?;
        if !root.exists() {
            return Err(ToolError::Failed(format!(
                "搜索路径不存在：{}",
                args.path.as_deref().unwrap_or(".")
            )));
        }
        let workspace_root = workspace_root(context)?;
        let mut all_results = Vec::new();
        let mut scan_truncated = false;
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
            if all_results.len() >= MAX_GLOB_SCAN_RESULTS {
                scan_truncated = true;
                break;
            }
            all_results.push(relative);
        }
        all_results.sort();
        let total = all_results.len();
        let start = offset.min(total);
        let end = start.saturating_add(limit).min(total);
        let page: Vec<&str> = all_results[start..end]
            .iter()
            .map(String::as_str)
            .collect();
        let has_more = end < total;
        let next_offset = has_more.then_some(end);
        let mut output = if page.is_empty() {
            "没有匹配".to_string()
        } else {
            page.join("\n")
        };
        if scan_truncated {
            output.push_str(&format!(
                "\n[结果超过扫描上限 {MAX_GLOB_SCAN_RESULTS} 个，已截断]"
            ));
        }
        output.push_str(&format!(
            "\n[glob] total={total}; offset={offset}; returned={}; has_more={has_more}; next_offset={}",
            page.len(),
            next_offset
                .map(|value| value.to_string())
                .unwrap_or_else(|| "null".to_string())
        ));
        Ok(ToolOutput::success(output))
    }
}
