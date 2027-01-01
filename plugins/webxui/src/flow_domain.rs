//! WebXUI 领域动作 provider 的生产接线（ADR-0188）。
//!
//! 白名单内的 `wb_flow_*` 能力由 flow Worker 领取后经 [`DomainActions`] 执行。
//! worktree/票据投影/验证走 `workbench::flow_actions`；构建/发布走本模块的
//! [`FlowOps`]（生产实现直接复用 `Webui` 的同步发布与 template core 构建）。
//! 共享资源只用进程内锁；flow 资源租约原语缺失，详见 ADR-0188。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use svcd_plugin::{log_warn, Cancel, Peer};

use crate::components::Paths;
use crate::flow_worker::{DomainActions, DomainOutcome};
use crate::workbench::Workbench;

/// flow Worker 允许执行的 WebXUI 领域动作（manifest 同名能力）。
pub const FLOW_CAPABILITIES: &[&str] = &[
    "wb_flow_worktree_prepare",
    "wb_flow_worktree_integrate",
    "wb_flow_main_commit",
    "wb_flow_ticket_project",
    "wb_flow_verify",
    "wb_flow_build",
    "wb_flow_publish",
];

/// 进程内按键互斥；`lock_many` 一次原子等待全部键，按字典序加锁避免死锁。
/// 所有共享写动作（worktree 准备/集成、验证、构建、发布）都经同一实例串行。
#[derive(Default)]
pub struct ResourceLocker {
    state: Mutex<HashSet<String>>,
    condvar: Condvar,
}

pub struct ResourceGuard<'a> {
    locker: &'a ResourceLocker,
    keys: Vec<String>,
}

impl ResourceLocker {
    pub fn lock(&self, key: &str) -> ResourceGuard<'_> {
        self.lock_many(&[key.to_string()])
    }

    pub fn lock_many(&self, keys: &[String]) -> ResourceGuard<'_> {
        self.lock_many_cancellable(keys, &Cancel::default())
            .expect("Cancel::default() 永不取消")
    }

    /// 可取消的等待：取消时返回 `None` 且不持有任何键。
    pub fn lock_many_cancellable(
        &self,
        keys: &[String],
        cancel: &Cancel,
    ) -> Option<ResourceGuard<'_>> {
        let mut keys: Vec<String> = keys
            .iter()
            .map(|key| key.trim().to_string())
            .filter(|key| !key.is_empty())
            .collect();
        keys.sort();
        keys.dedup();
        let mut held = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            if cancel.is_cancelled() {
                return None;
            }
            if !keys.iter().any(|key| held.contains(key)) {
                for key in &keys {
                    held.insert(key.clone());
                }
                drop(held);
                return Some(ResourceGuard { locker: self, keys });
            }
            let (next, _) = self
                .condvar
                .wait_timeout(held, Duration::from_millis(25))
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            held = next;
        }
    }
}

impl Drop for ResourceGuard<'_> {
    fn drop(&mut self) {
        let mut held = self
            .locker
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for key in &self.keys {
            held.remove(key);
        }
        drop(held);
        self.locker.condvar.notify_all();
    }
}

static PROCESS_RESOURCES: OnceLock<ResourceLocker> = OnceLock::new();

/// WebXUI 进程内共享资源锁；worktree 动作另持 `worktree::lock` 与旧路径互斥。
pub fn process_resources() -> &'static ResourceLocker {
    PROCESS_RESOURCES.get_or_init(ResourceLocker::default)
}

/// 构建/发布的可注入宿主操作；生产实现见 [`WebxuiOps`]，测试可注入替身。
pub trait FlowOps: Send + Sync {
    fn template_build(&self, arguments: Value, cancel: &Cancel) -> Result<Value, String>;
    fn publish_sync(&self, arguments: Value, cancel: &Cancel) -> Result<Value, String>;
}

/// 生产宿主操作：复用 `Webui` 的同步发布与 template core 构建，不创建后台任务。
pub struct WebxuiOps {
    paths: Paths,
    peer: Peer,
    workbench: Workbench,
    config_path: Option<PathBuf>,
    temp_dir: Option<PathBuf>,
}

impl WebxuiOps {
    fn temp_root(&self) -> Option<PathBuf> {
        self.temp_dir
            .clone()
            .or_else(|| std::env::var_os("SVCD_TEMP_DIR").map(PathBuf::from))
    }

    fn template_build_impl(&self, arguments: &Value, cancel: &Cancel) -> Result<Value, String> {
        if cancel.is_cancelled() {
            return Err("wb_flow_build 已取消".to_string());
        }
        let object = arguments
            .as_object()
            .ok_or_else(|| "wb_flow_build 的 arguments 必须是对象".to_string())?;
        let project_id = object
            .get("project_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "wb_flow_build 需要 project_id".to_string())?;
        let project = crate::workbench::store::project(&self.paths, project_id)?;
        crate::workbench::store::require_complex(&project)?;
        let workspace = crate::workbench::flow_actions::resolve_workspace(&project, arguments)?;
        let file = crate::files::get(&self.paths, &project.id)?;
        let raw_app = arguments
            .get("app")
            .cloned()
            .or_else(|| file.get("app").cloned())
            .unwrap_or_else(|| json!({}));
        let (app, errors) = crate::publish::normalize_meta(&file, &raw_app);
        if !errors.is_empty() {
            return Err(format!("应用元数据不完整：{}", errors.join("；")));
        }
        let platform = arguments
            .get("platform")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                app.get("platforms")
                    .and_then(Value::as_array)
                    .and_then(|rows| rows.iter().filter_map(Value::as_str).next())
                    .map(str::to_string)
            })
            .or_else(crate::publish_platform_host)
            .unwrap_or_else(|| "x86_64-pc-windows-msvc".to_string());
        let frontend = match arguments
            .get("frontend")
            .and_then(Value::as_str)
            .unwrap_or("auto")
        {
            "auto" => "auto",
            "quickjs" => "quickjs",
            "vite" => "vite",
            other => {
                return Err(format!(
                    "frontend 必须是 auto、quickjs 或 vite，收到：{other}"
                ))
            }
        };
        let _guard = crate::standard_project::prepare_build(&workspace, &app)?;
        if cancel.is_cancelled() {
            return Err("wb_flow_build 已取消".to_string());
        }
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let stage = match self.temp_root() {
            Some(root) => {
                let dir = root.join(format!(
                    "flow-build-{}-{}-{stamp}",
                    std::process::id(),
                    project.id
                ));
                fs::create_dir_all(&dir)
                    .map_err(|error| format!("创建构建临时目录 {} 失败：{error}", dir.display()))?;
                Some(dir)
            }
            None => None,
        };
        let mut build_args = json!({
            "dir": workspace.to_string_lossy(),
            "platform": platform,
            "verify": true,
            "fat": false,
            "frontend": frontend,
        });
        if let Some(stage) = &stage {
            build_args["stage"] = json!(stage.to_string_lossy());
        }
        let built = crate::peer_json(
            self.peer
                .call_with_budget("template", "build", build_args, Duration::from_secs(300))
                .map_err(crate::template_error)?,
        )?;
        let frontend_mode =
            crate::template_frontend(&built).unwrap_or_else(|_| frontend.to_string());
        let packages: Vec<Value> = built
            .get("packages")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .map(|row| {
                        json!({
                            "platform": row.get("platform").cloned().unwrap_or(Value::Null),
                            "fat": row.get("fat").cloned().unwrap_or(Value::Null),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let Some(stage) = &stage {
            let _ = fs::remove_dir_all(stage);
        }
        if cancel.is_cancelled() {
            return Err("wb_flow_build 在 template.build 返回后观察到取消".to_string());
        }
        if packages.is_empty() {
            return Err("template build 没有产出任何包".to_string());
        }
        Ok(json!({
            "ok": true,
            "project_id": project.id,
            "workspace": workspace.to_string_lossy(),
            "platform": platform,
            "frontend": frontend_mode,
            "packages": packages,
            "task": "wb_flow_build",
        }))
    }

    fn publish_sync_impl(&self, arguments: &Value, cancel: &Cancel) -> Result<Value, String> {
        let mut webui = crate::Webui {
            workbench: self.workbench.clone(),
            paths: self.paths.clone(),
            preview: None,
            peer: self.peer.clone(),
            config_path: self.config_path.clone(),
            temp_dir: self.temp_dir.clone(),
        };
        publish_sync_with(&mut webui, arguments, "publish", Some(cancel))
    }
}

impl FlowOps for WebxuiOps {
    fn template_build(&self, arguments: Value, cancel: &Cancel) -> Result<Value, String> {
        self.template_build_impl(&arguments, cancel)
    }

    fn publish_sync(&self, arguments: Value, cancel: &Cancel) -> Result<Value, String> {
        self.publish_sync_impl(&arguments, cancel)
    }
}

/// 统一同步发布路径的待发布记录维护（旧异步发布任务与 flow 领域动作共用）。
/// `cancel` 只在进入发布前检查；template/store 的 peer 调用本身不支持中途取消，
/// 发布开始后不会伪造“取消成功”。
pub(crate) fn publish_sync_with(
    webui: &mut crate::Webui,
    arguments: &Value,
    capability: &str,
    cancel: Option<&Cancel>,
) -> Result<Value, String> {
    if cancel.is_some_and(Cancel::is_cancelled) {
        return Err("发布已取消".to_string());
    }
    let mut effective = arguments.clone();
    if effective.get("workspace").and_then(Value::as_str).is_none()
        && effective.get("id").and_then(Value::as_str).is_none()
    {
        if let Some(project_id) = effective
            .get("project_id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
        {
            if let Ok(project) = crate::workbench::store::project(&webui.paths, project_id) {
                effective["workspace"] = json!(project.workspace.to_string_lossy());
            }
        }
    }
    let pending = effective
        .get("pending_id")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty());
    if pending {
        crate::workbench::begin_pending_publish(&webui.workbench, &effective)?;
    }
    let result = match capability {
        "publish_app" => webui.publish_app(&effective),
        "publish_workspace" => webui.publish_workspace(&effective),
        _ => webui.publish_unified(&effective),
    };
    if pending {
        match &result {
            Ok(value) => {
                if let Err(error) =
                    crate::workbench::finish_pending_publish(&webui.workbench, &effective, value)
                {
                    log_warn!("finish pending release: {error}");
                }
            }
            Err(error) => {
                if let Err(mark_error) =
                    crate::workbench::fail_pending_publish(&webui.workbench, &effective, error)
                {
                    log_warn!("mark pending release failed: {mark_error}");
                }
            }
        }
    }
    result
}

pub(crate) fn path_key(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .replace('\\', "/")
}

pub(crate) fn workspace_resource_keys(paths: &Paths, arguments: &Value) -> Vec<String> {
    let mut keys = HashSet::new();
    if let Some(project_id) = arguments
        .get("project_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        if let Ok(project) = crate::workbench::store::project(paths, project_id) {
            keys.insert(format!("workspace:{}", path_key(&project.workspace)));
        }
    }
    if let Some(workspace) = arguments
        .get("workspace")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        let requested = Path::new(workspace);
        let requested_key = path_key(requested);
        keys.insert(format!("workspace:{requested_key}"));
        // workspace 可能是项目主工作区或 `.worktrees/<key>`：把对应项目主工作区
        // 也纳入同一资源键，让 worktree/发布/构建即使没传 project_id 也串行。
        if let Ok(projects) = crate::workbench::store::all_projects(paths) {
            for project in projects {
                let main_key = path_key(&project.workspace);
                let managed_prefix = format!("{main_key}/.worktrees/");
                if requested_key == main_key || requested_key.starts_with(&managed_prefix) {
                    keys.insert(format!("workspace:{main_key}"));
                }
            }
        }
    }
    let mut rows: Vec<String> = keys.into_iter().collect();
    rows.sort();
    rows
}

/// 构建/验证按 workspace 串行；无法解析 workspace 时按项目键兜底。
pub fn build_resource_keys(paths: &Paths, arguments: &Value) -> Vec<String> {
    let mut keys = workspace_resource_keys(paths, arguments);
    if keys.is_empty() {
        if let Some(project_id) = arguments.get("project_id").and_then(Value::as_str) {
            keys.push(format!("build:project:{project_id}"));
        } else {
            keys.push("build:global".to_string());
        }
    }
    keys
}

/// 发布除 workspace 外还按 app/项目串行（发布历史写在项目主工作区）。
pub fn publish_resource_keys(paths: &Paths, arguments: &Value) -> Vec<String> {
    let mut keys = workspace_resource_keys(paths, arguments);
    if let Some(project_id) = arguments.get("project_id").and_then(Value::as_str) {
        keys.push(format!("publish:project:{project_id}"));
    }
    if let Some(id) = arguments
        .get("id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        keys.push(format!("publish:app:{id}"));
    }
    if keys.is_empty() {
        if let Some(workspace) = arguments
            .get("workspace")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
        {
            keys.push(format!("publish:workspace:{workspace}"));
        } else {
            keys.push("publish:global".to_string());
        }
    }
    keys.sort();
    keys.dedup();
    keys
}

fn map_result(result: Result<Value, String>, cancel: &Cancel) -> DomainOutcome {
    match result {
        Ok(value) => {
            if cancel.is_cancelled() {
                DomainOutcome::Cancelled
            } else {
                DomainOutcome::Completed(value)
            }
        }
        Err(error) => {
            if cancel.is_cancelled() {
                DomainOutcome::Cancelled
            } else {
                DomainOutcome::failed(error)
            }
        }
    }
}

pub struct WebxuiFlowActions<O: FlowOps = WebxuiOps> {
    paths: Paths,
    workbench: Workbench,
    ops: O,
}

impl WebxuiFlowActions<WebxuiOps> {
    pub fn new(
        paths: Paths,
        peer: Peer,
        workbench: Workbench,
        config_path: Option<PathBuf>,
        temp_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            paths: paths.clone(),
            workbench: workbench.clone(),
            ops: WebxuiOps {
                paths,
                peer,
                workbench,
                config_path,
                temp_dir,
            },
        }
    }
}

impl<O: FlowOps> WebxuiFlowActions<O> {
    pub fn with_ops(paths: Paths, workbench: Workbench, ops: O) -> Self {
        Self {
            paths,
            workbench,
            ops,
        }
    }

    fn dispatch(&self, capability: &str, arguments: &Value, cancel: &Cancel) -> DomainOutcome {
        match capability {
            "wb_flow_worktree_prepare" => map_result(
                crate::workbench::flow_actions::worktree_prepare(
                    &self.workbench,
                    arguments,
                    cancel,
                ),
                cancel,
            ),
            "wb_flow_worktree_integrate" => map_result(
                crate::workbench::flow_actions::worktree_integrate(
                    &self.workbench,
                    arguments,
                    cancel,
                ),
                cancel,
            ),
            "wb_flow_main_commit" => map_result(
                crate::workbench::flow_actions::main_commit(
                    &self.workbench,
                    arguments,
                    cancel,
                ),
                cancel,
            ),
            "wb_flow_ticket_project" => map_result(
                crate::workbench::flow_actions::ticket_project(&self.workbench, arguments),
                cancel,
            ),
            "wb_flow_verify" => map_result(
                crate::workbench::flow_actions::verify(&self.workbench, arguments, cancel),
                cancel,
            ),
            "wb_flow_build" => {
                let keys = build_resource_keys(&self.paths, arguments);
                let Some(_guard) = process_resources().lock_many_cancellable(&keys, cancel) else {
                    return DomainOutcome::Cancelled;
                };
                map_result(self.ops.template_build(arguments.clone(), cancel), cancel)
            }
            "wb_flow_publish" => {
                let keys = publish_resource_keys(&self.paths, arguments);
                let Some(_guard) = process_resources().lock_many_cancellable(&keys, cancel) else {
                    return DomainOutcome::Cancelled;
                };
                map_result(self.ops.publish_sync(arguments.clone(), cancel), cancel)
            }
            other => DomainOutcome::failed_class(
                "unsupported_capability",
                format!("WebXUI flow worker 不支持领域动作 {other:?}"),
            ),
        }
    }
}

impl<O: FlowOps> DomainActions for WebxuiFlowActions<O> {
    fn capabilities(&self) -> &'static [&'static str] {
        FLOW_CAPABILITIES
    }

    fn execute(&self, capability: &str, arguments: &Value, cancel: &Cancel) -> DomainOutcome {
        self.dispatch(capability, arguments, cancel)
    }
}

fn ops_for_webui(webui: &crate::Webui) -> WebxuiOps {
    WebxuiOps {
        paths: webui.paths.clone(),
        peer: webui.peer.clone(),
        workbench: webui.workbench.clone(),
        config_path: webui.config_path.clone(),
        temp_dir: webui.temp_dir.clone(),
    }
}

/// 直接能力调用（非 flow Worker）的同步构建入口；与 Worker 共用进程内资源锁。
pub(crate) fn direct_build(
    webui: &crate::Webui,
    arguments: &Value,
    cancel: &Cancel,
) -> Result<Value, String> {
    let keys = build_resource_keys(&webui.paths, arguments);
    let Some(_guard) = process_resources().lock_many_cancellable(&keys, cancel) else {
        return Err("wb_flow_build 已取消（等待共享资源）".to_string());
    };
    ops_for_webui(webui).template_build_impl(arguments, cancel)
}

/// 直接能力调用（非 flow Worker）的同步发布入口；不创建 `workbench.publish` 后台任务。
pub(crate) fn direct_publish(
    webui: &crate::Webui,
    arguments: &Value,
    cancel: &Cancel,
) -> Result<Value, String> {
    let keys = publish_resource_keys(&webui.paths, arguments);
    let Some(_guard) = process_resources().lock_many_cancellable(&keys, cancel) else {
        return Err("wb_flow_publish 已取消（等待共享资源）".to_string());
    };
    ops_for_webui(webui).publish_sync_impl(arguments, cancel)
}

/// 直接能力调用（非 flow Worker）的验证入口；与构建/发布共用 workspace 资源键。
pub(crate) fn direct_verify(
    webui: &crate::Webui,
    arguments: &Value,
    cancel: &Cancel,
) -> Result<Value, String> {
    crate::workbench::flow_actions::verify(&webui.workbench, arguments, cancel)
}

#[cfg(test)]
mod tests;
