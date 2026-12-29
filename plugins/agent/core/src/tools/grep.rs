use std::path::PathBuf;

use async_trait::async_trait;
use glob::Pattern;
use regex::RegexBuilder;
use serde::Deserialize;
use serde_json::{json, Value};
use walkdir::WalkDir;

use crate::tool::{Tool, ToolContext, ToolError, ToolOutput, ToolSpec};

use super::file::{
    clip_line_chars, is_ignored_walk_dir, parse_arguments, relative_display, workspace_root,
};
use super::path::resolve_tool_path;

const MAX_GREP_MATCHES: usize = 200;
const MAX_GREP_LINE_CHARS: usize = 300;
const MAX_GREP_OUTPUT_BYTES: usize = 64 * 1024;
const MAX_GREP_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_GREP_CONTEXT: usize = 10;

/// 用正则或字面量搜索工作区文本文件。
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
    #[serde(default)]
    context_before: Option<usize>,
    #[serde(default)]
    context_after: Option<usize>,
    #[serde(default)]
    case_insensitive: bool,
    #[serde(default)]
    fixed_strings: bool,
    #[serde(default)]
    glob: Option<String>,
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

struct GrepSearch {
    results: Vec<String>,
    has_more: bool,
    line_clipped: bool,
    byte_truncated: bool,
}

struct GrepOptions {
    mode: GrepMode,
    offset: usize,
    limit: usize,
    context_before: usize,
    context_after: usize,
    glob: Option<Pattern>,
}

fn push_entry(
    entry: String,
    results: &mut Vec<String>,
    output_bytes: &mut usize,
) -> Result<(), ()> {
    if *output_bytes + entry.len() + 1 > MAX_GREP_OUTPUT_BYTES {
        return Err(());
    }
    *output_bytes += entry.len() + 1;
    results.push(entry);
    Ok(())
}

fn search_blocking(
    root: PathBuf,
    workspace_root: PathBuf,
    pattern: regex::Regex,
    options: GrepOptions,
    cancel: crate::cancel::CancelToken,
) -> Result<GrepSearch, ToolError> {
    let mut results: Vec<String> = Vec::new();
    let mut output_bytes = 0usize;
    let mut entry_index = 0usize;
    let mut has_more = false;
    let mut line_clipped = false;
    let mut byte_truncated = false;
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
        if scanned % 32 == 0 && cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        let display_path = relative_display(&workspace_root, entry.path());
        if options
            .glob
            .as_ref()
            .is_some_and(|glob| !glob.matches(&display_path))
        {
            continue;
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
        match options.mode {
            GrepMode::Content => {
                let lines: Vec<&str> = text.lines().collect();
                for (index, line) in lines.iter().enumerate() {
                    if !pattern.is_match(line) {
                        continue;
                    }
                    if entry_index < options.offset {
                        entry_index += 1;
                        continue;
                    }
                    if results.len() >= options.limit {
                        has_more = true;
                        break 'search;
                    }
                    let start = index.saturating_sub(options.context_before);
                    let end = (index + 1 + options.context_after).min(lines.len());
                    let mut item = String::new();
                    for context_index in start..end {
                        if !item.is_empty() {
                            item.push('\n');
                        }
                        let (preview, clipped) =
                            clip_line_chars(lines[context_index], MAX_GREP_LINE_CHARS);
                        if clipped {
                            line_clipped = true;
                        }
                        if context_index == index {
                            item.push_str(&format!(
                                "{display_path}:{}:{preview}",
                                context_index + 1
                            ));
                        } else {
                            item.push_str(&format!(
                                "{display_path}-{}-{preview}",
                                context_index + 1
                            ));
                        }
                    }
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
                if entry_index < options.offset {
                    entry_index += 1;
                    continue;
                }
                if results.len() >= options.limit {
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
                if entry_index < options.offset {
                    entry_index += 1;
                    continue;
                }
                if results.len() >= options.limit {
                    has_more = true;
                    break 'search;
                }
                if push_entry(
                    format!("{display_path}:{count}"),
                    &mut results,
                    &mut output_bytes,
                )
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
    Ok(GrepSearch {
        results,
        has_more,
        line_clipped,
        byte_truncated,
    })
}

#[async_trait]
impl Tool for GrepTool {
    fn is_concurrency_safe(&self, _arguments: &Value) -> bool {
        true
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "grep",
            "搜索 UTF-8 文本文件；默认正则匹配，fixed_strings=true 时按字面量。mode=content 返回 相对路径:行号:内容（可用 context_before/context_after 带上下文，上下文行显示为 相对路径-行号-内容），也可用 mode=files_with_matches/count。支持 case_insensitive、glob（相对路径过滤）、offset/limit 分页（默认 200 条），输出含 has_more/next_offset；path 可选，默认整个工作区，full_access 或只读根内允许绝对路径。",
            json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string"},
                    "path": {"type": "string"},
                    "mode": {
                        "type": "string",
                        "enum": ["content", "files_with_matches", "count"]
                    },
                    "context_before": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": MAX_GREP_CONTEXT,
                        "description": "可选；content 模式每条匹配前保留的上下文行数（0–10，默认 0）"
                    },
                    "context_after": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": MAX_GREP_CONTEXT,
                        "description": "可选；content 模式每条匹配后保留的上下文行数（0–10，默认 0）"
                    },
                    "case_insensitive": {"type": "boolean", "description": "忽略大小写"},
                    "fixed_strings": {"type": "boolean", "description": "按字面量而不是正则匹配"},
                    "glob": {"type": "string", "description": "相对路径的 glob 过滤（如 **/*.rs）"},
                    "offset": {
                        "type": "integer",
                        "minimum": 0,
                        "description": "可选；跳过的匹配组数"
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": MAX_GREP_MATCHES,
                        "description": "可选；本页最多返回匹配组数（默认 200）"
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
        let context_before = args.context_before.unwrap_or(0);
        let context_after = args.context_after.unwrap_or(0);
        if context_before > MAX_GREP_CONTEXT || context_after > MAX_GREP_CONTEXT {
            return Err(ToolError::InvalidArguments(format!(
                "context_before/context_after 必须在 0 到 {MAX_GREP_CONTEXT} 之间"
            )));
        }
        if mode != GrepMode::Content && (context_before > 0 || context_after > 0) {
            return Err(ToolError::InvalidArguments(
                "context_before/context_after 仅支持 content 模式".to_string(),
            ));
        }
        let source = if args.fixed_strings {
            regex::escape(&args.pattern)
        } else {
            args.pattern.clone()
        };
        let pattern = RegexBuilder::new(&source)
            .case_insensitive(args.case_insensitive)
            .build()
            .map_err(|error| ToolError::InvalidArguments(format!("pattern 无效：{error}")))?;
        let glob = args
            .glob
            .as_deref()
            .map(Pattern::new)
            .transpose()
            .map_err(|error| ToolError::InvalidArguments(format!("glob 无效：{error}")))?;
        let root = resolve_tool_path(context, args.path.as_deref().unwrap_or("."), true)?;
        if !root.exists() {
            return Err(ToolError::Failed(format!(
                "搜索路径不存在：{}",
                args.path.as_deref().unwrap_or(".")
            )));
        }
        let workspace_root = workspace_root(context)?;
        let cancel = context.cancel.clone();
        let search = tokio::task::spawn_blocking(move || {
            search_blocking(
                root,
                workspace_root,
                pattern,
                GrepOptions {
                    mode,
                    offset,
                    limit,
                    context_before,
                    context_after,
                    glob,
                },
                cancel,
            )
        })
        .await
        .map_err(|error| ToolError::Failed(format!("grep 搜索任务失败：{error}")))??;

        let results = search.results;
        let mut output = if results.is_empty() {
            "没有匹配".to_string()
        } else {
            results.join("\n")
        };
        let next_offset = search.has_more.then(|| offset.saturating_add(results.len()));
        if search.line_clipped || search.byte_truncated {
            output.push_str(&format!(
                "\n[输出已截断：每行最多 {MAX_GREP_LINE_CHARS} 字符、总计 {}KB]",
                MAX_GREP_OUTPUT_BYTES / 1024
            ));
        } else if search.has_more {
            output.push_str(&format!(
                "\n[输出已截断：最多返回 {limit} 条/页、共 {MAX_GREP_MATCHES} 条匹配上限]"
            ));
        }
        output.push_str(&format!(
            "\n[grep] mode={}; offset={offset}; returned={}; has_more={}; next_offset={}",
            mode.as_str(),
            results.len(),
            search.has_more,
            next_offset
                .map(|value| value.to_string())
                .unwrap_or_else(|| "null".to_string())
        ));
        Ok(ToolOutput::success(output))
    }
}
