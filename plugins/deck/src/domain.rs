//! Deck 的规范化领域模型：与具体 tracker 后端解耦，面板只消费这组结构。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// 后端能力声明：面板据此决定是否展示写操作，能力层据此做只读降级。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub read: bool,
    pub write: bool,
    pub comments: bool,
    pub labels: bool,
    pub create: bool,
    pub blocked_by: bool,
    pub git: bool,
}

impl Capabilities {
    pub fn read_only() -> Self {
        Self {
            read: true,
            ..Self::default()
        }
    }
}

/// 本地文件/文件夹或远程 URL 的打开信息。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OpenInfo {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl OpenInfo {
    pub fn file(path: impl Into<String>) -> Self {
        Self {
            kind: "file".to_string(),
            path: Some(path.into()),
            url: None,
        }
    }

    pub fn folder(path: impl Into<String>) -> Self {
        Self {
            kind: "folder".to_string(),
            path: Some(path.into()),
            url: None,
        }
    }
}

/// 规范化的 markdown 文档（map / spec）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub path: String,
    pub title: String,
    pub status: Option<String>,
    pub labels: Vec<String>,
    pub body: String,
    pub progress: Option<u8>,
    pub open: OpenInfo,
    pub frontmatter: BTreeMap<String, String>,
}

/// 评论条目。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    pub body: String,
}

/// 问题摘要（列表、地图、阻塞关系共用）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IssueSummary {
    /// 工作区相对路径，作为跨能力稳定 id。
    pub id: String,
    pub path: String,
    pub effort: String,
    pub number: Option<u32>,
    pub slug: String,
    pub title: String,
    pub status: Option<String>,
    /// 0..100 的进度；来自 frontmatter/正文约定或远端正文。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
    /// open = 未完成；状态词按常见 tracker 词表归类。
    pub is_open: bool,
    #[serde(rename = "type")]
    pub issue_type: Option<String>,
    pub labels: Vec<String>,
    #[serde(default)]
    pub assignees: Vec<String>,
    /// 原始阻塞引用（保留用户写法）。
    pub blocked_by: Vec<String>,
    /// 已解析到本工作区 issue id 的阻塞项；未知引用不出现。
    pub blocked_by_ids: Vec<String>,
    pub part_of: Option<String>,
    pub comments_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<u64>,
    pub open: OpenInfo,
}

/// 单票详情：摘要 + 正文 + 评论 + frontmatter。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IssueDetail {
    #[serde(flatten)]
    pub summary: IssueSummary,
    pub body: String,
    pub frontmatter: BTreeMap<String, String>,
    pub comments: Vec<Comment>,
}

/// 一个 feature/effort 目录。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Effort {
    pub slug: String,
    pub title: String,
    pub path: String,
    pub open: OpenInfo,
    pub map: Option<Document>,
    pub spec: Option<Document>,
    pub issues: Vec<IssueSummary>,
}

/// 阻塞边：from 被 to 阻塞。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BlockEdge {
    pub from: String,
    pub to: String,
    /// 阻断方是否仍未完成；引用未解析时为 None。
    pub blocker_open: Option<bool>,
}

/// 地图视图：地图/规格文档 + 子票 + 阻塞边。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MapView {
    pub effort: String,
    pub title: String,
    pub map: Option<Document>,
    pub spec: Option<Document>,
    pub tickets: Vec<IssueSummary>,
    pub edges: Vec<BlockEdge>,
}

/// 本地 git 上下文；探测过程不访问远程。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitWorktree {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub current: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitStatusEntry {
    pub path: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitContext {
    pub repo_root: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub worktrees: Vec<GitWorktree>,
    pub status: Vec<GitStatusEntry>,
    pub status_truncated: bool,
}

/// 面板主快照。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub backend: String,
    pub workspace: String,
    pub tracker_root: String,
    pub writable: bool,
    pub capabilities: Capabilities,
    pub efforts: Vec<Effort>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git: Option<GitContext>,
    /// 远端 Issues 后端按页返回时标记页码与是否还有下一页；本地后端不返回。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pagination: Option<SnapshotPagination>,
    pub warnings: Vec<String>,
}

/// 远端 Issues 快照分页信息。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotPagination {
    pub page: usize,
    pub page_size: usize,
    pub has_more: bool,
}

/// 单票评论列表响应。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CommentList {
    pub issue_id: String,
    pub comments: Vec<Comment>,
}

/// 初始化本地 tracker 的请求与结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackerInit {
    pub effort: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TrackerInitResult {
    pub effort: String,
    pub title: String,
    pub path: String,
}
