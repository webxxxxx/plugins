//! workbench 自有 flow 的注册/升级/清理机制（票 07；flow 定义本体由票 11 提供）。
//!
//! 宿主侧权限与归属（S1 ADR-0075）保证插件只能写/删自己拥有的 flow；这里做
//! 幂等同步：目标定义与现有一致就不重复写；不一致时带既有 revision 做 CAS
//! 更新；删除走 `flow_def_delete`（宿主会先取消并清理 run）。

use std::path::Path;

use serde_json::{json, Value};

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
    /// 重试一条 failed run 的失败节点及其下游（走宿主 `svcd.flow_run_retry`）。
    /// 不新建 run，已成功的上游节点保持不重跑。
    fn retry_run(&self, _arguments: Value) -> Result<Value, String> {
        Err("当前 flow 宿主不支持 retry_run（测试/未接线）".to_string())
    }
    /// 取消一条 run（退回/过期重算/暂不发布；走 `svcd.flow_cancel`）。
    fn cancel_run(&self, _arguments: Value) -> Result<Value, String> {
        Err("当前 flow 宿主不支持 cancel_run（测试/未接线）".to_string())
    }
    /// 从指定阶段起一条新根 run（退回/过期重算；走 `svcd.flow_runs_start`）。
    fn start_run(&self, _arguments: Value) -> Result<Value, String> {
        Err("当前 flow 宿主不支持 start_run（测试/未接线）".to_string())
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

fn runs_for_project(
    host: &dyn FlowHost,
    flow: &str,
    project_id: &str,
    active_only: bool,
) -> Result<Vec<Value>, String> {
    let listed = host.list_runs(json!({ "flow": flow, "limit": 1000 }))?;
    let runs = listed
        .as_array()
        .cloned()
        .or_else(|| listed.get("runs").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    let mut active = Vec::new();
    for run in runs {
        let status = run.get("status").and_then(Value::as_str).unwrap_or("");
        if active_only && !matches!(status, "queued" | "running" | "paused" | "parked") {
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
        let mut full = host.get_run(json!({ "id": run_id }))?;
        if full.get("run_id").and_then(Value::as_str).is_none() {
            full["run_id"] = json!(run_id);
        }
        let input = full.get("input").cloned().unwrap_or(Value::Null);
        if input.get("project_id").and_then(Value::as_str) == Some(project_id) {
            active.push(full);
        }
    }
    Ok(active)
}

/// 列出某项目在指定 flow 下的全部活跃 run；返回完整 RunView。
pub(super) fn active_runs_for_project(
    host: &dyn FlowHost,
    flow: &str,
    project_id: &str,
) -> Result<Vec<Value>, String> {
    runs_for_project(host, flow, project_id, true)
}

/// 列出某项目在指定 flow 下的全部 run（所有状态）；返回完整 RunView。
pub(super) fn all_runs_for_project(
    host: &dyn FlowHost,
    flow: &str,
    project_id: &str,
) -> Result<Vec<Value>, String> {
    runs_for_project(host, flow, project_id, false)
}

/// 查找同 flow 的活跃 run；可按项目与需求过滤，返回完整 RunView。
pub(super) fn find_active_run(
    host: &dyn FlowHost,
    flow: &str,
    project_id: &str,
    requirement_id: Option<&str>,
) -> Result<Option<Value>, String> {
    let runs = active_runs_for_project(host, flow, project_id)?;
    Ok(runs.into_iter().find(|full| {
        requirement_id.is_none_or(|requirement_id| {
            full.get("input")
                .and_then(|input| input.get("requirement_id"))
                .and_then(Value::as_str)
                == Some(requirement_id)
        })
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

pub fn register(host: &dyn FlowHost, arguments: &Value) -> Result<Value, String> {
    webxui_app_runtime::flows::register(&FlowSyncAdapter(host), arguments)
}

pub fn cleanup(host: &dyn FlowHost, arguments: &Value) -> Result<Value, String> {
    webxui_app_runtime::flows::cleanup(&FlowSyncAdapter(host), arguments)
}

pub fn sync_directory(host: &dyn FlowHost, dir: &Path) -> Result<Value, String> {
    webxui_app_runtime::flows::sync_directory(&FlowSyncAdapter(host), dir)
}
