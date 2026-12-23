//! TrackerBackend 接缝与后端注册表：领域模型/能力层只认这个接口，
//! 本地 Markdown 与 GitHub/GitLab/Gitee Issues 托管后端都通过注册接入。

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::config::Config;
use crate::domain::{
    Comment, CommentList, Document, IssueDetail, IssueSummary, MapView, Snapshot, TrackerInit,
    TrackerInitResult,
};
use crate::workspace::Workspace;

#[derive(Debug, Clone)]
pub struct BackendRequest {
    pub workspace: Workspace,
    pub tracker_root: Option<PathBuf>,
    pub read_only: bool,
    /// 完整插件配置；远端 Issues 后端从中读取仓库与凭据设置。
    pub config: Config,
}

#[derive(Debug, Clone, Default)]
pub struct IssueCreate {
    pub effort: String,
    pub title: String,
    pub body: Option<String>,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    pub issue_type: Option<String>,
    pub blocked_by: Vec<String>,
    pub status: Option<String>,
    pub part_of: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct IssueUpdate {
    pub id: String,
    pub title: Option<String>,
    pub status: Option<String>,
    pub labels: Option<Vec<String>>,
    pub blocked_by: Option<Vec<String>>,
    pub issue_type: Option<String>,
    pub part_of: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CommentAdd {
    pub id: String,
    pub body: String,
    pub author: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DocumentCreate {
    /// `map` 或 `spec`。
    pub kind: String,
    pub effort: String,
    pub title: String,
    pub body: Option<String>,
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct DocumentUpdate {
    /// `map` 或 `spec`。
    pub kind: String,
    pub effort: String,
    pub title: Option<String>,
    pub close: bool,
    pub comment: Option<String>,
    pub close_reason: Option<String>,
    pub body: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgressUpdate {
    pub percent: u8,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginalWords {
    pub text: String,
    pub source: String,
}

/// Agent 工具 `issue_patch` 的统一写请求；本地后端写 Markdown，远端后端走平台 API
/// 与统一正文约定，不再由工具层直接改文件。
#[derive(Debug, Clone, Default)]
pub struct IssuePatch {
    pub id: String,
    pub title: Option<String>,
    pub add_labels: Vec<String>,
    pub remove_labels: Vec<String>,
    pub assignees: Option<Vec<String>>,
    pub close: bool,
    pub close_reason: Option<String>,
    pub body: Option<String>,
    pub progress: Option<ProgressUpdate>,
    pub original_words: Option<OriginalWords>,
    pub comment: Option<String>,
}

pub trait TrackerBackend: Send + Sync {
    fn id(&self) -> &'static str;

    /// 当前后端绑定的工作区显示路径；供不依赖完整快照的工具（如在办表）使用。
    fn workspace(&self) -> String;

    fn snapshot(&self) -> Result<Snapshot, String>;

    /// 展示用快照；远端 Issues 后端按页拉取，本地后端忽略页码并返回完整快照。
    /// `refresh` 只对远端缓存生效：手动刷新时绕过缓存重新同步当前查询。
    fn snapshot_page(&self, _page: usize, _refresh: bool) -> Result<Snapshot, String> {
        self.snapshot()
    }

    fn issue_detail(&self, id: &str) -> Result<IssueDetail, String>;

    /// 详情页读取；远端后端按 `refresh` 决定是否绕过详情缓存，本地后端忽略。
    fn issue_detail_page(&self, id: &str, _refresh: bool) -> Result<IssueDetail, String> {
        self.issue_detail(id)
    }

    /// 后台预热单票详情缓存；默认无操作（本地读取足够快）。
    fn prefetch_details(&self, _ids: &[String]) {}

    fn map_tickets(&self, effort: &str) -> Result<MapView, String>;

    fn issue_comments(&self, id: &str) -> Result<CommentList, String> {
        let detail = self.issue_detail(id)?;
        Ok(CommentList {
            issue_id: detail.summary.id,
            comments: detail.comments,
        })
    }

    fn issue_create(&self, _request: &IssueCreate) -> Result<IssueSummary, String> {
        Err(format!("后端 {} 不支持创建 issue", self.id()))
    }

    fn issue_update(&self, _request: &IssueUpdate) -> Result<IssueDetail, String> {
        Err(format!("后端 {} 不支持更新 issue", self.id()))
    }

    fn comment_add(&self, _request: &CommentAdd) -> Result<Comment, String> {
        Err(format!("后端 {} 不支持评论", self.id()))
    }

    /// 创建地图/规格容器文档。远端后端把它落成带统一约定的 issue。
    fn create_document(&self, _request: &DocumentCreate) -> Result<Document, String> {
        Err(format!("后端 {} 不支持创建地图/规格", self.id()))
    }

    /// 更新地图/规格容器文档（标题、关闭、正文）。
    fn update_document(&self, _request: &DocumentUpdate) -> Result<Document, String> {
        Err(format!("后端 {} 不支持更新地图/规格", self.id()))
    }

    /// 统一的 Agent 改票写路径：标题、标签、认领、关闭、正文、进度、原话与评论。
    fn issue_patch(&self, _request: &IssuePatch) -> Result<IssueDetail, String> {
        Err(format!("后端 {} 不支持 patch issue", self.id()))
    }

    fn initialize_tracker(&self, _request: &TrackerInit) -> Result<TrackerInitResult, String> {
        Err(format!("后端 {} 不支持初始化本地 tracker", self.id()))
    }
}

pub type BackendFactory = fn(&BackendRequest) -> Result<Box<dyn TrackerBackend>, String>;

pub struct BackendRegistry {
    factories: BTreeMap<String, BackendFactory>,
}

impl BackendRegistry {
    pub fn builtin() -> Self {
        let mut registry = Self {
            factories: BTreeMap::new(),
        };
        registry
            .register("local-markdown", crate::local_markdown::open)
            .expect("内置 local-markdown 后端 id 唯一");
        registry
            .register("github-issues", crate::hosted_issues::open_github)
            .expect("内置 github-issues 后端 id 唯一");
        registry
            .register("gitlab-issues", crate::hosted_issues::open_gitlab)
            .expect("内置 gitlab-issues 后端 id 唯一");
        registry
            .register("gitee-issues", crate::hosted_issues::open_gitee)
            .expect("内置 gitee-issues 后端 id 唯一");
        registry
    }

    /// 注册新适配器；同名重复注册按错误处理，避免静默覆盖内置实现。
    pub fn register(&mut self, id: &str, factory: BackendFactory) -> Result<(), String> {
        if id.is_empty() || id == "auto" || id.len() > 64 {
            return Err(format!("后端 id 非法：{id}"));
        }
        if !id
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
        {
            return Err(format!("后端 id 只允许小写字母、数字与连字符：{id}"));
        }
        if self.factories.contains_key(id) {
            return Err(format!("后端重复注册：{id}"));
        }
        self.factories.insert(id.to_string(), factory);
        Ok(())
    }

    pub fn available(&self) -> Vec<String> {
        self.factories.keys().cloned().collect()
    }

    #[cfg(test)]
    pub fn select(
        &self,
        config: &Config,
        workspace_arg: Option<&str>,
    ) -> Result<Box<dyn TrackerBackend>, String> {
        self.select_with_options(config, workspace_arg, None, None)
    }

    #[cfg(test)]
    pub fn select_with_location(
        &self,
        config: &Config,
        workspace_arg: Option<&str>,
        tracker_root_override: Option<&str>,
    ) -> Result<Box<dyn TrackerBackend>, String> {
        self.select_with_options(config, workspace_arg, tracker_root_override, None)
    }

    /// 选择后端并允许调用方覆盖 tracker_root 与 backend：`Some("")` 表示强制自动探测
    /// 并忽略 Deck 插件配置里的 workspace/tracker_root（面板路径）；`None` 保留配置回退。
    pub fn select_with_options(
        &self,
        config: &Config,
        workspace_arg: Option<&str>,
        tracker_root_override: Option<&str>,
        backend_override: Option<&str>,
    ) -> Result<Box<dyn TrackerBackend>, String> {
        let raw = workspace_arg
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| {
                config
                    .workspace
                    .as_ref()
                    .map(|path| path.to_string_lossy().into_owned())
            })
            .ok_or_else(|| {
                "未指定工作区：请传 workspace 参数或在 deck 配置里设置 workspace".to_string()
            })?;
        let workspace = Workspace::open(&raw)?;
        let requested_backend = backend_override
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(config.backend.as_str());
        let id = requested_backend;
        let tracker_root = match tracker_root_override {
            None => config.tracker_root.clone(),
            Some(value) => {
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(PathBuf::from(trimmed))
                }
            }
        };
        let request = BackendRequest {
            workspace,
            tracker_root,
            read_only: config.read_only,
            config: config.clone(),
        };
        self.select_named(id, &request)
    }

    pub fn select_named(
        &self,
        id: &str,
        request: &BackendRequest,
    ) -> Result<Box<dyn TrackerBackend>, String> {
        let factory = self.factories.get(id).ok_or_else(|| {
            format!(
                "未知 deck 后端：{id}；可用后端：{}",
                self.available().join("、")
            )
        })?;
        factory(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_supports_new_adapters_without_changing_domain() {
        struct Fake;
        impl TrackerBackend for Fake {
            fn id(&self) -> &'static str {
                "fake"
            }
            fn workspace(&self) -> String {
                ".".to_string()
            }
            fn snapshot(&self) -> Result<Snapshot, String> {
                Err("not used".into())
            }
            fn issue_detail(&self, _id: &str) -> Result<IssueDetail, String> {
                Err("not used".into())
            }
            fn map_tickets(&self, _effort: &str) -> Result<MapView, String> {
                Err("not used".into())
            }
        }
        fn factory(_request: &BackendRequest) -> Result<Box<dyn TrackerBackend>, String> {
            Ok(Box::new(Fake))
        }
        let mut registry = BackendRegistry::builtin();
        registry.register("fake", factory).expect("register");
        assert!(registry.available().contains(&"fake".to_string()));
        assert!(registry.register("fake", factory).is_err());
        let request = BackendRequest {
            workspace: Workspace::open(env!("CARGO_MANIFEST_DIR")).expect("workspace"),
            tracker_root: None,
            read_only: false,
            config: Config::default(),
        };
        let backend = registry.select_named("fake", &request).expect("fake");
        assert_eq!(backend.id(), "fake");
    }
}
