//! workbench 自有 flow 的注册/升级/清理机制（票 07；flow 定义本体由票 11 提供）。
//!
//! 宿主侧权限与归属（S1 ADR-0075）保证插件只能写/删自己拥有的 flow；这里做
//! 幂等同步：目标定义与现有一致就不重复写；不一致时带既有 revision 做 CAS
//! 更新；删除走 `flow_def_delete`（宿主会先取消并清理 run）。

use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use super::store::{project, require_complex, require_string};
use crate::components::Paths;

pub trait FlowHost {
    /// 读一份 flow 定义：不存在返回 `None`；存在返回 `{definition, revision}`。
    fn flow_def(&self, id: &str) -> Result<Option<Value>, String>;
    /// 校验后原子写入（`revision` 为乐观并发令牌）。
    fn put_flow(&self, id: &str, definition: &Value, revision: Option<&str>) -> Result<Value, String>;
    /// 删除自有 flow 及其 run。
    fn delete_flow(&self, id: &str) -> Result<Value, String>;
    /// 向 run 投递信号（编辑器提交/取消等；走宿主 `svcd.flow_run_signal`）。
    fn signal_run(&self, _arguments: Value) -> Result<Value, String> {
        Err("当前 flow 宿主不支持 signal（测试/未接线）".to_string())
    }
    /// 提交人工节点答案（Decision 解决后对齐 flow 等待；走宿主 `svcd.flow_run_submit`）。
    fn submit_run(&self, _arguments: Value) -> Result<Value, String> {
        Err("当前 flow 宿主不支持 submit（测试/未接线）".to_string())
    }
    /// 列出本插件自有 flow 的 run（对账/过期重算用；走 `svcd.flow_runs_list`）。
    fn list_runs(&self, _arguments: Value) -> Result<Value, String> {
        Err("当前 flow 宿主不支持 list_runs（测试/未接线）".to_string())
    }
    /// 读取一条 run 的完整投影（对账时按 input.project_id 过滤；走 `svcd.flow_run`）。
    fn get_run(&self, _arguments: Value) -> Result<Value, String> {
        Err("当前 flow 宿主不支持 get_run（测试/未接线）".to_string())
    }
    /// 暂停一条 run（步骤条控制；走 `svcd.flow_pause`）。
    fn pause_run(&self, _arguments: Value) -> Result<Value, String> {
        Err("当前 flow 宿主不支持 pause_run（测试/未接线）".to_string())
    }
    /// 继续一条暂停的 run（manual/journal_limit；走 `svcd.flow_continue`）。
    fn continue_run(&self, _arguments: Value) -> Result<Value, String> {
        Err("当前 flow 宿主不支持 continue_run（测试/未接线）".to_string())
    }
    /// 取消一条 run（退回/过期重算/暂不发布；走 `svcd.flow_cancel`）。
    fn cancel_run(&self, _arguments: Value) -> Result<Value, String> {
        Err("当前 flow 宿主不支持 cancel_run（测试/未接线）".to_string())
    }
    /// 从指定阶段起一条新根 run（退回/过期重算；走 `svcd.flow_runs_start`）。
    fn start_run(&self, _arguments: Value) -> Result<Value, String> {
        Err("当前 flow 宿主不支持 start_run（测试/未接线）".to_string())
    }
    /// 当前预览服务地址（`http://127.0.0.1:<port>`）；G2 截图需要。
    fn preview_base(&self) -> Option<String> {
        None
    }
    /// 对预览页面 URL 截图（桌面 WebView2 → Obscura）；不可用时返回 `None`。
    fn capture_url_screenshot(
        &self,
        _url: &str,
        _width: u32,
        _height: u32,
    ) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }
}

/// 查找同 flow 的活跃 run；可按项目与需求过滤，返回完整 RunView。
pub(super) fn find_active_run(
    host: &dyn FlowHost,
    flow: &str,
    project_id: &str,
    requirement_id: Option<&str>,
) -> Result<Option<Value>, String> {
    let listed = host.list_runs(json!({ "flow": flow, "limit": 1000 }))?;
    let runs = listed
        .as_array()
        .cloned()
        .or_else(|| listed.get("runs").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    for run in runs {
        let status = run.get("status").and_then(Value::as_str).unwrap_or("");
        if !matches!(status, "queued" | "running" | "paused" | "parked") {
            continue;
        }
        let Some(run_id) = run
            .get("run_id")
            .or_else(|| run.get("id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        let full = host.get_run(json!({ "id": run_id }))?;
        let input = full.get("input").cloned().unwrap_or(Value::Null);
        if input.get("project_id").and_then(Value::as_str) == Some(project_id)
            && requirement_id.is_none_or(|requirement_id| {
                input.get("requirement_id").and_then(Value::as_str) == Some(requirement_id)
            })
        {
            return Ok(Some(full));
        }
    }
    Ok(None)
}

/// 启动工作台 pipeline；若该项目已有 queued/running/paused 的 run 则不重复启动。
pub fn start_pipeline(
    host: &dyn FlowHost,
    paths: &Paths,
    arguments: &Value,
) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let start_stage = match object
        .get("start_stage")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        None => "requirement",
        Some(value) if matches!(value, "requirement" | "prototype" | "development") => value,
        Some(other) => {
            return Err(format!(
                "start_stage 必须是 requirement/prototype/development，收到 {other}"
            ))
        }
    };
    if let Some(full) = find_active_run(host, "webxui.workbench.pipeline", &project.id, None)? {
        return Ok(json!({
            "project_id": project.id,
            "started": false,
            "reason": "active_run",
            "start_stage": start_stage,
            "run": full,
        }));
    }
    let mut input = json!({
        "project_id": project.id,
        "start_stage": start_stage,
        "reason": "pipeline_start",
        "skip_review": project.skip_review,
    });
    if let Some(requirement_id) = object
        .get("requirement_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        input["requirement_id"] = json!(requirement_id);
    }
    if let Some(effort) = object
        .get("effort")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        input["effort"] = json!(effort);
    }
    let started = host.start_run(json!({
        "flow": "webxui.workbench.pipeline",
        "input": input,
    }))?;
    Ok(json!({
        "project_id": project.id,
        "started": true,
        "start_stage": start_stage,
        "run": started,
    }))
}

struct FlowSyncAdapter<'a>(&'a dyn FlowHost);

impl webxui_app_runtime::flows::FlowSyncHost for FlowSyncAdapter<'_> {
    fn flow_def(&self, id: &str) -> Result<Option<Value>, String> {
        self.0.flow_def(id)
    }

    fn put_flow(
        &self,
        id: &str,
        definition: &Value,
        revision: Option<&str>,
    ) -> Result<Value, String> {
        self.0.put_flow(id, definition, revision)
    }

    fn delete_flow(&self, id: &str) -> Result<Value, String> {
        self.0.delete_flow(id)
    }
}

/// 幂等注册 wrapper：实际实现在 webxui-app-runtime::flows。
pub fn sync_one(host: &dyn FlowHost, entry: &Value) -> Result<Value, String> {
    webxui_app_runtime::flows::sync_one(&FlowSyncAdapter(host), entry)
}

pub fn register(host: &dyn FlowHost, arguments: &Value) -> Result<Value, String> {
    webxui_app_runtime::flows::register(&FlowSyncAdapter(host), arguments)
}

pub fn cleanup(host: &dyn FlowHost, arguments: &Value) -> Result<Value, String> {
    webxui_app_runtime::flows::cleanup(&FlowSyncAdapter(host), arguments)
}

pub fn sync_directory(host: &dyn FlowHost, dir: &Path) -> Result<Value, String> {
    webxui_app_runtime::flows::sync_directory(&FlowSyncAdapter(host), dir)
}

/// 按 `workbench.max_model_steps` 同步随包 flow：`agent.chat@*` 节点写入或省略步数上限。
pub fn sync_directory_with_limit(
    host: &dyn FlowHost,
    dir: &Path,
    max_model_steps: Option<usize>,
) -> Result<Value, String> {
    webxui_app_runtime::flows::sync_directory_with(
        &FlowSyncAdapter(host),
        dir,
        &mut |definition| apply_model_step_limit(definition, max_model_steps),
    )
}

/// 工作台阶段对话节点统一按配置写入 `max_model_steps`；配置为不限时删除该键。
pub(super) fn apply_model_step_limit(definition: &mut Value, max_model_steps: Option<usize>) {
    let Some(nodes) = definition
        .pointer_mut("/graph/nodes")
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    for node in nodes {
        let is_chat = node
            .get("uses")
            .and_then(Value::as_str)
            .is_some_and(|uses| uses.starts_with("agent.chat@"));
        if !is_chat {
            continue;
        }
        let Some(input) = node.get_mut("in").and_then(Value::as_object_mut) else {
            continue;
        };
        match max_model_steps {
            Some(limit) => {
                input.insert("max_model_steps".to_string(), json!(limit));
            }
            None => {
                input.remove("max_model_steps");
            }
        }
    }
}
