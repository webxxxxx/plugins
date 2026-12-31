//! 工作台后台任务接线（票 07 / S2 BackgroundRuntime）。
//!
//! `wb_reindex` 用 BackgroundRuntime 执行索引重建：能力立刻返回
//! `{accepted:true,task_id}`，页面关闭仍可完成；同项目重复提交按
//! idempotency key 复用 running/completed 任务；任务记录持久化在插件 data。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use svcd_plugin::{
    log_warn, BackgroundRuntime, Context, Peer, TaskCancel, TaskContext, TaskInfo, TaskState,
};

use super::agent::{AgentHost, PeerAgentHost};
#[cfg(test)]
use super::agent::NoopAgentHost;
use super::store::{now_ms, project, require_string};
use super::wake::{WakeResult, WorkbenchWake};
use crate::components::Paths;

/// 插件安装目录下的随包子目录（flows 等；兼容版本目录与 package/ 布局）。
fn resolve_package_subdir(plugin_dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = plugin_dir.join(name);
    if direct.is_dir() {
        return Some(direct);
    }
    if let Ok(version) = std::fs::read_to_string(plugin_dir.join("current")) {
        let versioned = plugin_dir.join(version.trim()).join(name);
        if versioned.is_dir() {
            return Some(versioned);
        }
    }
    let packaged = plugin_dir.join("package").join(name);
    packaged.is_dir().then_some(packaged)
}

#[derive(Clone)]
pub struct Workbench {
    pub(super) paths: Paths,
    tasks: BackgroundRuntime,
    pub(super) agent: Arc<dyn AgentHost>,
    /// 后台任务结束时向 flow 发信号用；测试替身为 None。
    peer: Option<Peer>,
    /// 随包 `package/workbench-flows/` 目录；构造时探测一次。
    flows_dir: Option<PathBuf>,
    /// deck tracker 适配；生产走宿主桥，测试用替身。
    pub(super) tracker: Arc<dyn super::tracker::TrackerHost>,
    /// 进程内唤醒：后台 watch/dev_run 等待事件或低频兜底时被叫醒。
    wake: WorkbenchWake,
    /// 宿主活动配置路径；工作台每次派发/重试前读取 max_model_steps。
    config_path: Option<PathBuf>,
}

impl Workbench {
    pub(super) fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn new(paths: &Paths, context: &Context) -> Self {
        let flows_dir = context
            .plugin_dir()
            .and_then(|dir| resolve_package_subdir(dir, "workbench-flows"));
        Workbench {
            paths: paths.clone(),
            tasks: BackgroundRuntime::new(context),
            agent: Arc::new(PeerAgentHost::new(context.peer())),
            peer: Some(context.peer()),
            flows_dir,
            tracker: Arc::new(super::tracker::PeerTrackerHost::new(context.peer())),
            wake: WorkbenchWake::default(),
            config_path: crate::workbench_config::active_config_path(context),
        }
    }

    /// 读取 `workbench.max_model_steps`；配置损坏时记 warning 并回退默认 64。
    pub(crate) fn max_model_steps(&self) -> Option<usize> {
        crate::workbench_config::WorkbenchConfig::load(self.config_path.as_deref())
            .unwrap_or_else(|error| {
                log_warn!(
                    "读取工作台配置失败，回退 max_model_steps={}：{error}",
                    crate::workbench_config::DEFAULT_MAX_MODEL_STEPS
                );
                crate::workbench_config::WorkbenchConfig::default()
            })
            .max_model_steps
    }

    /// 读取 `workbench.serial_development`；配置损坏时记 warning 并回退 false（一票一会话）。
    pub(crate) fn serial_development(&self) -> bool {
        crate::workbench_config::WorkbenchConfig::load(self.config_path.as_deref())
            .unwrap_or_else(|error| {
                log_warn!("读取工作台配置失败，回退 serial_development=false：{error}");
                crate::workbench_config::WorkbenchConfig::default()
            })
            .serial_development
    }

    #[cfg(test)]
    pub fn set_config_path(&mut self, path: Option<PathBuf>) {
        self.config_path = path;
    }

    /// 随包 flow 目录；启动同步失败时，实施需求前还能再同步一次。
    pub(super) fn flows_dir(&self) -> Option<PathBuf> {
        self.flows_dir
            .as_ref()
            .filter(|dir| dir.is_dir())
            .cloned()
    }

    #[cfg(test)]
    pub fn for_tests(paths: &Paths) -> Self {
        Self::with_agent(paths, Arc::new(NoopAgentHost))
    }

    #[cfg(test)]
    pub fn with_agent(paths: &Paths, agent: Arc<dyn AgentHost>) -> Self {
        Self::with_agent_tracker(
            paths,
            agent,
            Arc::new(super::tracker::NoopTrackerHost),
        )
    }

    /// 测试用：指定 agent 与 tracker 替身。
    #[cfg(test)]
    pub fn with_agent_tracker(
        paths: &Paths,
        agent: Arc<dyn AgentHost>,
        tracker: Arc<dyn super::tracker::TrackerHost>,
    ) -> Self {
        let tasks_dir = paths.data.join("workbench-tasks");
        Workbench {
            paths: paths.clone(),
            tasks: BackgroundRuntime::with_dir(Some(tasks_dir), svcd_plugin::Cancel::default(), 4),
            agent,
            peer: None,
            flows_dir: Some(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("package")
                    .join("workbench-flows"),
            ),
            tracker,
            wake: WorkbenchWake::default(),
            config_path: None,
        }
    }

    #[cfg(test)]
    pub fn with_tracker(paths: &Paths, tracker: Arc<dyn super::tracker::TrackerHost>) -> Self {
        Self::with_agent_tracker(paths, Arc::new(NoopAgentHost), tracker)
    }

    pub(super) fn wake_generation(&self) -> u64 {
        self.wake.generation()
    }

    pub(super) fn notify_wake(&self) {
        self.wake.notify();
    }

    pub(super) fn wait_for_wake(
        &self,
        seen: &mut u64,
        cancel: &TaskCancel,
        timeout: Duration,
    ) -> WakeResult {
        self.wake.wait(seen, cancel, timeout)
    }

    /// 向 flow run 投递信号（开发后台调度结束时唤醒 dev_wait）。测试替身没有 peer 时为空操作。
    pub(super) fn signal_run(
        &self,
        run_id: &str,
        signal: &str,
        key: &str,
        payload: Value,
    ) -> Result<Value, String> {
        let Some(peer) = self.peer.as_ref() else {
            return Ok(json!({ "ok": false, "skipped": "test-host" }));
        };
        let raw = peer
            .call(
                "svcd",
                "flow_run_signal",
                json!({
                    "id": run_id,
                    "name": signal,
                    "key": key,
                    "payload": payload,
                }),
            )
            .map_err(|error| format!("投递 flow 信号失败：{error}"))?;
        Ok(match raw {
            Value::String(text) => {
                serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text))
            }
            other => other,
        })
    }

    /// 生产宿主允许后台任务提交人工节点答案；测试替身没有 peer 时由调用方回退到同步提交。
    pub(super) fn flow_peer_available(&self) -> bool {
        self.peer.is_some()
    }

    /// 向 flow run 的等待中人工节点提交答案。自动门的 on_pause 回调期间同步回调
    /// 宿主的 flow_run_submit 会与 flow 引擎互相等待，因此由后台任务延迟重试。
    pub(super) fn submit_flow_run(&self, arguments: Value) -> Result<Value, String> {
        let Some(peer) = self.peer.as_ref() else {
            return Err("当前 flow 宿主未接线".to_string());
        };
        let raw = peer
            .call("svcd", "flow_run_submit", arguments)
            .map_err(|error| format!("提交 flow 节点答案失败：{error}"))?;
        Ok(match raw {
            Value::String(text) => {
                serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text))
            }
            other => other,
        })
    }

    /// 读取权威 flow run（停止协调用）；测试替身无 peer 时返回未接线错误。
    pub(super) fn host_flow_run(&self, run_id: &str) -> Result<Value, String> {
        let Some(peer) = self.peer.as_ref() else {
            return Err("当前 flow 宿主未接线".to_string());
        };
        let raw = peer
            .call("svcd", "flow_run", json!({ "id": run_id }))
            .map_err(|error| format!("读取 flow run {run_id} 失败：{error}"))?;
        Ok(match raw {
            Value::String(text) => {
                serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text))
            }
            other => other,
        })
    }

    /// 取消关联 flow run（agent 回合中断时停止阶段 run）。
    pub(super) fn cancel_flow_run(&self, run_id: &str, reason: &str) -> Result<Value, String> {
        let Some(peer) = self.peer.as_ref() else {
            return Err("当前 flow 宿主未接线".to_string());
        };
        peer.call(
            "svcd",
            "flow_cancel",
            json!({ "id": run_id, "reason": reason }),
        )
        .map_err(|error| format!("取消 flow run {run_id} 失败：{error}"))
    }

    pub(super) fn cancel_task_by_key(&self, key: &str) -> bool {
        let ids: Vec<String> = self
            .tasks
            .list()
            .into_iter()
            .filter(|task| {
                task.state == TaskState::Running
                    && task.idempotency_key.as_deref() == Some(key)
            })
            .map(|task| task.id)
            .collect();
        let mut cancelled = false;
        for id in ids {
            cancelled |= self.tasks.cancel(&id);
        }
        cancelled
    }

    pub(super) fn cancel_tasks_with_prefix(&self, kind: &str, prefix: &str) -> usize {
        let ids: Vec<String> = self
            .tasks
            .list()
            .into_iter()
            .filter(|task| {
                task.state == TaskState::Running
                    && task.kind == kind
                    && task
                        .idempotency_key
                        .as_deref()
                        .is_some_and(|key| key.starts_with(prefix))
            })
            .map(|task| task.id)
            .collect();
        let count = ids.len();
        for id in ids {
            self.tasks.cancel(&id);
        }
        count
    }

    /// 某个幂等键前缀下是否还有运行中的任务（用于拒绝重复点击自动续跑）。
    pub(super) fn has_running_task_with_prefix(&self, kind: &str, prefix: &str) -> bool {
        self.running_task_with_prefix(kind, prefix).is_some()
    }

    /// 按 kind + 幂等键前缀找到运行中的任务，供事件 watcher 复用而不是重复创建。
    pub(super) fn running_task_with_prefix(&self, kind: &str, prefix: &str) -> Option<TaskInfo> {
        self.tasks.list().into_iter().find(|task| {
            task.state == TaskState::Running
                && task.kind == kind
                && task
                    .idempotency_key
                    .as_deref()
                    .is_some_and(|key| key.starts_with(prefix))
        })
    }

    /// 某个幂等键是否已有 Running/Completed 任务（用于判断是否要开启下一代 watcher）。
    pub(super) fn has_task_with_key(&self, kind: &str, key: &str) -> bool {
        self.tasks.list().iter().any(|task| {
            task.kind == kind
                && task.idempotency_key.as_deref() == Some(key)
                && matches!(task.state, TaskState::Running | TaskState::Completed)
        })
    }

    pub(crate) fn spawn_task<F>(
        &self,
        kind: &str,
        idempotency_key: Option<&str>,
        work: F,
    ) -> Result<TaskInfo, String>
    where
        F: FnOnce(TaskContext) -> Result<Value, String> + Send + 'static,
    {
        self.tasks.spawn(kind, idempotency_key, work)
    }

    pub fn reindex(&self, arguments: &Value) -> Result<Value, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        let id = require_string(object, "project_id")?.to_string();
        let project = project(&self.paths, &id)?;
        let task_project = project.clone();
        let task = self
            .tasks
            .spawn("workbench.reindex", Some(&project.id), move |_context| {
                super::store::write_index(&task_project)
            })?;
        Ok(json!({
            "accepted": true,
            "task_id": task.id,
            "state": task.state,
            "task": task_to_json(&task),
        }))
    }

    pub fn tasks_list(&self) -> Result<Value, String> {
        let tasks: Vec<Value> = self.tasks.list().iter().map(task_to_json).collect();
        Ok(json!({ "tasks": tasks, "total": tasks.len(), "now_ms": now_ms() }))
    }

    pub fn task_get(&self, arguments: &Value) -> Result<Value, String> {
        let id = require_string(
            arguments
                .as_object()
                .ok_or_else(|| "arguments must be a JSON object".to_string())?,
            "id",
        )?;
        let Some(task) = self.tasks.get(id) else {
            return Err(format!("后台任务不存在：{id}"));
        };
        Ok(json!({ "task": task_to_json(&task) }))
    }

    pub fn task_cancel(&self, arguments: &Value) -> Result<Value, String> {
        let id = require_string(
            arguments
                .as_object()
                .ok_or_else(|| "arguments must be a JSON object".to_string())?,
            "id",
        )?;
        // 发布任务不可中途取消：它已经/正在产生 store 副作用，假报 cancelled
        // 会让页面误以为发布没有发生。
        if let Some(task) = self.tasks.get(id) {
            if task.kind == "workbench.publish" && task.state == TaskState::Running {
                return Ok(json!({
                    "id": id,
                    "cancelled": false,
                    "task": task_to_json(&task),
                    "reason": "发布任务不支持中途取消，请等待完成或重启插件",
                }));
            }
        }
        let cancelled = self.tasks.cancel(id);
        Ok(json!({
            "id": id,
            "cancelled": cancelled,
            "task": self.tasks.get(id).map(|task| task_to_json(&task)),
        }))
    }
}

pub(crate) fn task_to_json(task: &TaskInfo) -> Value {
    serde_json::to_value(task).unwrap_or_else(|_| json!({ "id": task.id, "state": task.state }))
}
