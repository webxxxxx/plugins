//! 工作台后台任务接线（票 07 / S2 BackgroundRuntime）。
//!
//! `wb_reindex` 用 BackgroundRuntime 执行索引重建：能力立刻返回
//! `{accepted:true,task_id}`，页面关闭仍可完成；同项目重复提交按
//! idempotency key 复用 running/completed 任务；任务记录持久化在插件 data。

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use svcd_plugin::{BackgroundRuntime, Context, TaskCancel, TaskContext, TaskInfo, TaskState};

use super::agent::{AgentHost, NoopAgentHost, PeerAgentHost};
use super::store::{now_ms, project, require_string};
use crate::components::Paths;

#[derive(Clone)]
pub struct Workbench {
    pub(super) paths: Paths,
    tasks: BackgroundRuntime,
    pub(super) agent: Arc<dyn AgentHost>,
}

impl Workbench {
    pub(super) fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn new(paths: &Paths, context: &Context) -> Self {
        Workbench {
            paths: paths.clone(),
            tasks: BackgroundRuntime::new(context),
            agent: Arc::new(PeerAgentHost::new(context.peer())),
        }
    }

    pub fn for_tests(paths: &Paths) -> Self {
        Self::with_agent(paths, Arc::new(NoopAgentHost))
    }

    pub fn with_agent(paths: &Paths, agent: Arc<dyn AgentHost>) -> Self {
        let tasks_dir = paths.data.join("workbench-tasks");
        Workbench {
            paths: paths.clone(),
            tasks: BackgroundRuntime::with_dir(Some(tasks_dir), svcd_plugin::Cancel::default(), 4),
            agent,
        }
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

    pub(super) fn sleep_task(cancel: &TaskCancel, ms: u64) -> bool {
        cancel.sleep(Duration::from_millis(ms))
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
