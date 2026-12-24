//! Issues 托管平台适配层的公共类型：provider 标识、远端 issue 记录与 API 契约。

use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::domain::Comment;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Provider {
    GitHub,
    GitLab,
    Gitee,
}

impl Provider {
    pub fn id(self) -> &'static str {
        match self {
            Provider::GitHub => "github-issues",
            Provider::GitLab => "gitlab-issues",
            Provider::Gitee => "gitee-issues",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Provider::GitHub => "GitHub Issues",
            Provider::GitLab => "GitLab Issues",
            Provider::Gitee => "Gitee Issues",
        }
    }

    pub fn default_host(self) -> &'static str {
        match self {
            Provider::GitHub => "github.com",
            Provider::GitLab => "gitlab.com",
            Provider::Gitee => "gitee.com",
        }
    }

    pub fn token_env(self) -> &'static [&'static str] {
        match self {
            Provider::GitHub => &["GITHUB_TOKEN", "GH_TOKEN"],
            Provider::GitLab => &["GITLAB_TOKEN", "GL_TOKEN"],
            Provider::Gitee => &["GITEE_TOKEN"],
        }
    }

    pub fn config_token(self, config: &Config) -> Option<&str> {
        match self {
            Provider::GitHub => config.github_token.as_deref(),
            Provider::GitLab => config.gitlab_token.as_deref(),
            Provider::Gitee => config.gitee_token.as_deref(),
        }
    }

    /// 没有显式 `issues_api_base` 时，按 remote 主机推导 API 根。
    pub fn api_base(self, host: Option<&str>, override_base: Option<&str>) -> String {
        if let Some(base) = override_base
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            return base.trim_end_matches('/').to_string();
        }
        let host = host
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| self.default_host());
        match self {
            Provider::GitHub => {
                if host.eq_ignore_ascii_case("github.com") {
                    "https://api.github.com".to_string()
                } else {
                    format!("https://{host}/api/v3")
                }
            }
            Provider::GitLab => format!("https://{host}/api/v4"),
            Provider::Gitee => {
                if host.eq_ignore_ascii_case("gitee.com") {
                    "https://gitee.com/api/v5".to_string()
                } else {
                    format!("https://{host}/api/v5")
                }
            }
        }
    }

    pub fn web_base(self, host: Option<&str>, repo: &str) -> String {
        let host = host
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| self.default_host());
        format!("https://{host}/{repo}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteIssue {
    /// 平台侧 issue 编号；GitHub/GitLab 是数字串，Gitee 是字母数字串。
    pub key: String,
    pub title: String,
    /// 平台原始正文，保留顶部约定行与正文。
    pub body: String,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    pub is_open: bool,
    pub url: String,
    pub updated_at: Option<u64>,
    pub comments_count: usize,
    /// 平台原生父子关系（目前为 GitHub 原生 sub-issue）里的父 issue key。
    pub native_parent: Option<String>,
    /// 平台原生阻塞关系（GitHub issue dependencies）里的阻塞 issue key；
    /// `None` 表示平台未提供或无该信息，读取时回退正文约定。
    #[serde(default)]
    pub native_blocked_by: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default)]
pub struct RemoteDraft {
    pub title: String,
    pub body: String,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    pub closed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RemotePatch {
    pub title: Option<String>,
    pub body: Option<String>,
    pub labels: Option<Vec<String>>,
    pub assignees: Option<Vec<String>>,
    /// `Some(true)` 关闭，`Some(false)` 重新打开。
    pub closed: Option<bool>,
}

/// 远端 issue 列表一页；`has_more` 由平台原始页大小判断，不受 PR 过滤影响。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteIssuePage {
    pub issues: Vec<RemoteIssue>,
    pub has_more: bool,
}

/// 展示层按页拉取的固定大小；本地 Markdown 不走这个分页。
pub(crate) const ISSUE_PAGE_SIZE: usize = 50;
const MAX_ISSUE_PAGES: usize = 100;

pub trait IssuesApi: Send + Sync {
    /// `refresh = true` 绕过缓存强制向平台重新拉取当前查询页。
    fn list_issues_page(
        &self,
        page: usize,
        per_page: usize,
        refresh: bool,
    ) -> Result<RemoteIssuePage, String>;

    /// 仅未关闭 issue 的分页；展示快照用它把「可接」票优先带进第一页。
    fn list_open_issues_page(
        &self,
        page: usize,
        per_page: usize,
        refresh: bool,
    ) -> Result<RemoteIssuePage, String>;

    /// 按单个标签过滤的分页；展示快照用 wayfinder:map / wayfinder:spec 优先带进需求容器。
    fn list_labeled_issues_page(
        &self,
        label: &str,
        page: usize,
        per_page: usize,
        refresh: bool,
    ) -> Result<RemoteIssuePage, String>;

    /// 原生子 issue 列表（GitHub sub-issues）；不支持原生父子关系的平台返回空。
    fn list_sub_issues(&self, _key: &str, _refresh: bool) -> Result<Vec<RemoteIssue>, String> {
        Ok(Vec::new())
    }

    /// 需要完整模型时逐页拉取；展示快照按 `list_issues_page` 一页一页取。
    fn list_issues(&self) -> Result<Vec<RemoteIssue>, String> {
        let mut issues = Vec::new();
        for page in 1..=MAX_ISSUE_PAGES {
            let item = self.list_issues_page(page, ISSUE_PAGE_SIZE, false)?;
            issues.extend(item.issues);
            if !item.has_more {
                return Ok(issues);
            }
            if page == MAX_ISSUE_PAGES {
                return Err(format!(
                    "Issues 超过 {} 条，已停止分页读取",
                    ISSUE_PAGE_SIZE * MAX_ISSUE_PAGES
                ));
            }
        }
        Ok(issues)
    }

    fn get_issue(&self, key: &str) -> Result<RemoteIssue, String>;
    fn create_issue(&self, draft: &RemoteDraft) -> Result<RemoteIssue, String>;
    fn update_issue(&self, key: &str, patch: &RemotePatch) -> Result<RemoteIssue, String>;
    fn list_comments(&self, key: &str) -> Result<Vec<Comment>, String>;
    fn add_comment(&self, key: &str, body: &str) -> Result<Comment, String>;
}
