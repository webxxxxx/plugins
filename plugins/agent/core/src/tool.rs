use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::cancel::CancelToken;
use crate::subagent::SubagentSpawner;

/// 提供给模型的工具定义。
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

impl ToolSpec {
    /// 创建工具定义。
    pub fn new(name: impl Into<String>, description: impl Into<String>, parameters: Value) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            parameters,
        }
    }
}

/// 一次运行期工具激活的结果；只由会话级激活器填充。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolActivation {
    pub activated: Vec<String>,
    pub limit_reached: bool,
}

/// 会话级动态工具激活接口：搜索工具把命中的宿主工具交给当前会话注册。
pub trait SessionToolActivator: Send + Sync {
    fn activate(&self, tools: Vec<Arc<dyn Tool>>) -> ToolActivation;
}

/// 工具调用的动作级权限分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolPermission {
    /// 只读：自动放行，不弹审批。
    ReadOnly,
    /// 写工作区：需要审批（或被本会话记住）。
    Write,
    /// 执行命令/后台任务：需要审批（或被本会话记住）。
    Execute,
}

impl ToolPermission {
    /// 是否属于写/执行动作。
    pub fn requires_write(self) -> bool {
        !matches!(self, Self::ReadOnly)
    }
}

/// 请求中的工具选择策略。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolChoice {
    Auto,
    None,
    Required,
    Function(String),
}

/// 模型产出的一次工具调用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

impl ToolCall {
    /// 创建工具调用。
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        arguments: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            arguments: arguments.into(),
        }
    }
}

/// 工具执行上下文。
#[derive(Clone)]
pub struct ToolContext {
    pub workspace: PathBuf,
    pub cancel: CancelToken,
    pub subagent_spawner: Option<Arc<dyn SubagentSpawner>>,
    /// 父会话事件发送端；负责启动子代理的工具可在 spawn 后上报
    /// [`crate::event::AgentEvent::SubagentStarted`]。
    pub event_tx: Option<tokio::sync::mpsc::Sender<crate::event::AgentEvent>>,
    /// 允许 `read_file` 只读访问的额外资源根（技能目录）。
    pub read_roots: Vec<PathBuf>,
    /// 当前工具调用所属会话；用于后台任务会话隔离。
    pub session_id: Option<crate::ids::SessionId>,
    /// 完全权限模式：允许文件与命令工具访问工作区之外的路径。
    pub full_access: bool,
    /// 当前会话是否只读：模型工具列表与宿主工具目录据此过滤写能力。
    pub read_only: bool,
    /// 当前会话的动态工具激活器；宿主工具搜索命中后用于注册到本会话。
    pub tool_activator: Option<Arc<dyn SessionToolActivator>>,
    /// 当前会话的 spill 存储；未配置时工具回落为内联头尾截断。
    pub spill: Option<Arc<crate::spill::SpillStore>>,
    /// spill 预览保留的头部字符数。
    pub spill_preview_head_chars: usize,
    /// spill 预览保留的尾部字符数。
    pub spill_preview_tail_chars: usize,
    /// 当前会话笔记文件路径；未配置上下文存储时为 None。
    pub notes_path: Option<PathBuf>,
    /// 当前会话笔记允许的最大字符数。
    pub notes_max_chars: usize,
}

impl std::fmt::Debug for ToolContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ToolContext")
            .field("workspace", &self.workspace)
            .field("cancel", &self.cancel)
            .field(
                "subagent_spawner",
                &self.subagent_spawner.as_ref().map(|_| "<configured>"),
            )
            .field("event_tx", &self.event_tx.as_ref().map(|_| "<configured>"))
            .field("read_roots", &self.read_roots.len())
            .field("session_id", &self.session_id)
            .field("full_access", &self.full_access)
            .field("read_only", &self.read_only)
            .field("tool_activator", &self.tool_activator.is_some())
            .field("spill", &self.spill.as_ref().map(|spill| spill.root()))
            .field("spill_preview_head_chars", &self.spill_preview_head_chars)
            .field("spill_preview_tail_chars", &self.spill_preview_tail_chars)
            .field("notes_path", &self.notes_path)
            .field("notes_max_chars", &self.notes_max_chars)
            .finish()
    }
}

/// 工具执行结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    pub content: String,
    pub is_error: bool,
}

impl ToolOutput {
    /// 创建成功结果。
    pub fn success(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: false,
        }
    }
}

/// 工具执行错误。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ToolError {
    /// 工具参数不合法。
    #[error("工具参数不合法：{0}")]
    InvalidArguments(String),
    /// 普通执行失败。
    #[error("工具执行失败：{0}")]
    Failed(String),
    /// 路径越出工作区。
    #[error("路径位于工作区之外：{0}")]
    OutsideWorkspace(String),
    /// 工具执行被取消。
    #[error("工具执行被取消")]
    Cancelled,
    /// 工具执行超时。
    #[error("工具执行超时")]
    TimedOut,
}

/// 工具抽象。
#[async_trait]
pub trait Tool: Send + Sync {
    /// 提供给模型的工具定义。
    fn spec(&self) -> ToolSpec;

    /// 该工具的默认动作级权限；默认只读。
    fn permission(&self) -> ToolPermission {
        ToolPermission::ReadOnly
    }

    /// 按本次调用参数判定动作级权限；默认沿用工具默认权限。
    fn permission_for(&self, _arguments: &Value) -> ToolPermission {
        self.permission()
    }

    /// 该工具是否会写工作区；由动作级权限推导。
    fn requires_write(&self) -> bool {
        self.permission().requires_write()
    }

    /// 该工具是否对指定工作区可用；默认全部可用。
    fn applies_to(&self, _workspace: &std::path::Path) -> bool {
        true
    }

    /// 该调用是否可与同一批里的其他调用并行执行。
    ///
    /// 只有明确返回 `true` 的调用才会进入并行池；未声明或返回 `false` 的调用按独占屏障处理。
    fn is_concurrency_safe(&self, _arguments: &Value) -> bool {
        false
    }

    /// 执行工具。
    async fn execute(
        &self,
        context: &ToolContext,
        arguments: Value,
    ) -> Result<ToolOutput, ToolError>;
}

/// 按编辑距离给出最接近的可用工具名（用于未知工具调用恢复提示）。
pub fn suggest_tool_names(requested: &str, available: &[String], limit: usize) -> Vec<String> {
    if limit == 0 {
        return Vec::new();
    }
    let target: Vec<char> = requested.to_lowercase().chars().collect();
    let mut scored: Vec<(usize, String)> = available
        .iter()
        .filter(|name| name.as_str() != requested)
        .map(|name| {
            let candidate: Vec<char> = name.to_lowercase().chars().collect();
            let distance = levenshtein_distance(&target, &candidate);
            (distance, name.clone())
        })
        .collect();
    scored.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    scored.truncate(limit);
    scored.into_iter().map(|(_, name)| name).collect()
}

fn levenshtein_distance(left: &[char], right: &[char]) -> usize {
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0; right.len() + 1];
    for (left_index, left_char) in left.iter().enumerate() {
        current[0] = left_index + 1;
        for (right_index, right_char) in right.iter().enumerate() {
            let substitution = previous[right_index] + usize::from(left_char != right_char);
            current[right_index + 1] = (previous[right_index + 1] + 1)
                .min(current[right_index] + 1)
                .min(substitution);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[right.len()]
}

/// 核心编码与 Web 工具的工具组分类；宿主/外部工具按自身规则过滤。
fn core_tool_group(name: &str) -> Option<&'static str> {
    match name {
        "read_file" | "write_file" | "edit_file" | "grep" | "glob" | "exec" | "subagent"
        | "Skill" | "jobs" | "session_note" | "suggest_next_steps" => Some("core"),
        "web_search" | "web_fetch" => Some("web"),
        _ => None,
    }
}

/// 工具注册表。
#[derive(Clone, Default)]
pub struct ToolRegistry {
    tools: BTreeMap<String, Arc<dyn Tool>>,
}

impl ToolRegistry {
    /// 创建空注册表。
    pub fn new() -> Self {
        Self {
            tools: BTreeMap::new(),
        }
    }

    /// 创建包含默认编程工具的注册表。
    pub fn builtin() -> Self {
        let mut registry = Self::new();
        for tool in crate::tools::builtin_tools() {
            registry.register(tool);
        }
        registry
    }

    /// 注册工具；同名工具会被替换并返回旧实现。
    pub fn register(&mut self, tool: Arc<dyn Tool>) -> Option<Arc<dyn Tool>> {
        self.tools.insert(tool.spec().name, tool)
    }

    /// 按名称取得工具。
    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.get(name).cloned()
    }

    /// 返回全部工具定义，按名称排序。
    pub fn specs(&self) -> Vec<ToolSpec> {
        self.tools.values().map(|tool| tool.spec()).collect()
    }

    /// 返回对指定工作区、访问模式与启用工具组可用的工具定义；只读会话仅暴露只读工具。
    pub fn specs_for_access(
        &self,
        workspace: &std::path::Path,
        read_only: bool,
        tool_groups: &[String],
    ) -> Vec<ToolSpec> {
        self.tools
            .values()
            .filter(|tool| tool.applies_to(workspace))
            .filter(|tool| !read_only || !tool.permission().requires_write())
            .filter(|tool| {
                if tool_groups.is_empty() {
                    return true;
                }
                match core_tool_group(&tool.spec().name) {
                    Some(group) => tool_groups
                        .iter()
                        .any(|wanted| wanted.eq_ignore_ascii_case(group)),
                    None => true,
                }
            })
            .map(|tool| tool.spec())
            .collect()
    }
}
