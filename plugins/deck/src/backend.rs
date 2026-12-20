//! TrackerBackend 接缝与后端注册表：领域模型/能力层只认这个接口，
//! 本地 Markdown、本地 git 与后续 GitHub/GitLab 适配器都通过注册接入。

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::config::Config;
use crate::domain::{
    Capabilities, Comment, CommentList, IssueDetail, IssueSummary, MapView, Snapshot, TrackerInit,
    TrackerInitResult,
};
use crate::workspace::Workspace;

#[derive(Debug, Clone)]
pub struct BackendRequest {
    pub workspace: Workspace,
    pub tracker_root: Option<PathBuf>,
    pub read_only: bool,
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

pub trait TrackerBackend: Send + Sync {
    fn id(&self) -> &'static str;

    fn capabilities(&self) -> Capabilities;

    fn snapshot(&self) -> Result<Snapshot, String>;

    fn issue_detail(&self, id: &str) -> Result<IssueDetail, String>;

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

    fn initialize_tracker(&self, _request: &TrackerInit) -> Result<TrackerInitResult, String> {
        Err(format!("后端 {} 不支持初始化本地 tracker", self.id()))
    }

    /// 轻量变更探针：返回一个随 tracker 文件变化而变化的指纹。
    fn revision(&self) -> Result<String, String> {
        Err(format!("后端 {} 不支持 revision", self.id()))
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
            .register("local-git", crate::local_git::open)
            .expect("内置 local-git 后端 id 唯一");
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
            fn capabilities(&self) -> Capabilities {
                Capabilities::read_only()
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
        };
        let backend = registry.select_named("fake", &request).expect("fake");
        assert_eq!(backend.id(), "fake");
    }
}
