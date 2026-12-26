//! 交付工作台领域模块（票 07）。
//!
//! 顶层 `webxui` 插件内部的 `workbench` 模块：项目（simple/complex）、工作区
//! 文件与修订、工件/票据/Decision 一等工件、进度/门投影、自有 flow 注册/清理
//! 机制与后台任务接线。流程编排在 flow（票 11），本模块只提供领域能力与 UI
//! 事件来源；不新建仓库、不引入第二份事实源。

mod agent;
mod agent_rules;
mod artifacts;
mod decisions;
mod dev;
mod diagnostics;
mod editor;
mod flows;
mod progress;
mod release;
mod store;
mod tasks;

pub use flows::{FlowHost, sync_directory};
pub use tasks::Workbench;

use serde_json::{json, Value};

use store::require_string;

/// `wb_*` 能力入口：所有能力参数必须是对象；返回 JSON 值或可读错误。
pub fn call(
    workbench: &Workbench,
    host: &dyn FlowHost,
    name: &str,
    arguments: &Value,
) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let paths = workbench.paths();
    match name {
        "wb_project_create" => store::create_project(paths, arguments),
        "wb_project_list" => store::list_projects(paths),
        "wb_project_get" => {
            let project = store::project(paths, require_string(object, "project_id")?)?;
            Ok(json!({ "project": project.to_json() }))
        }
        "wb_project_upgrade" => store::upgrade_project(paths, arguments),
        "wb_revision_get" => store::revision_get(paths, arguments),
        "wb_revision_check" => store::revision_check(paths, arguments),
        "wb_artifact_put" => artifacts::artifact_put(paths, arguments),
        "wb_artifact_get" => artifacts::artifact_get(paths, arguments),
        "wb_artifact_list" => artifacts::artifact_list(paths, arguments),
        "wb_decisions_open" => decisions::open(paths, arguments),
        "wb_decisions_list" => decisions::list(paths, arguments),
        "wb_decisions_get" => decisions::get(paths, arguments),
        "wb_decisions_resolve" => decisions::resolve(paths, arguments),
        "wb_decisions_reopen" => decisions::reopen(paths, arguments),
        "wb_decisions_cancel" => decisions::cancel(paths, arguments),
        "wb_tickets_set" => artifacts::tickets_set(paths, arguments),
        "wb_tickets_list" => artifacts::tickets_list(paths, arguments),
        "wb_ticket_update" => artifacts::ticket_update(paths, arguments),
        "wb_progress_get" => progress::progress_get(paths, arguments),
        "wb_flows_register" => flows::register(host, arguments),
        "wb_flows_cleanup" => flows::cleanup(host, arguments),
        "wb_reindex" => workbench.reindex(arguments),
        "wb_tasks_list" => workbench.tasks_list(),
        "wb_tasks_get" => workbench.task_get(arguments),
        "wb_tasks_cancel" => workbench.task_cancel(arguments),
        "wb_agent_execution_open" => agent::execution_open(workbench, arguments),
        "wb_agent_execution_get" => agent::execution_get(workbench, arguments),
        "wb_agent_approval_check" => agent::approval_check(workbench, arguments),
        "wb_agent_approve" => agent::approve(workbench, arguments),
        "wb_agent_apply_decision" => agent::apply_decision(workbench, arguments),
        "wb_agent_execution_watch" => agent::execution_watch(workbench, arguments),
        "wb_bind_workspace" => editor::bind(paths, arguments),
        "wb_editor_draft_open" => editor::draft_open(paths, arguments),
        "wb_editor_draft_save" => editor::draft_save(paths, arguments),
        "wb_editor_draft_discard" => editor::draft_discard(paths, arguments),
        "wb_editor_refine_check" => editor::refine_check(paths, arguments),
        "wb_editor_submit" => editor::submit(paths, host, arguments),
        "wb_dev_next_ticket" => dev::next_ticket(workbench, arguments),
        "wb_dev_ticket_start" => dev::ticket_start(workbench, arguments),
        "wb_dev_ticket_complete" => dev::ticket_complete(workbench, arguments),
        "wb_dev_ticket_fail" => dev::ticket_fail(workbench, arguments),
        "wb_releases_list" => release::list(paths, arguments),
        "wb_release_rollback_plan" => release::rollback_plan(paths, arguments),
        "wb_diagnostics" => diagnostics::diagnostics(workbench, host, arguments),
        other => Err(format!("unknown workbench capability: {other}")),
    }
}

pub const CAPABILITIES: &[&str] = &[
    "wb_project_create",
    "wb_project_list",
    "wb_project_get",
    "wb_project_upgrade",
    "wb_revision_get",
    "wb_revision_check",
    "wb_artifact_put",
    "wb_artifact_get",
    "wb_artifact_list",
    "wb_decisions_open",
    "wb_decisions_list",
    "wb_decisions_get",
    "wb_decisions_resolve",
    "wb_decisions_reopen",
    "wb_decisions_cancel",
    "wb_tickets_set",
    "wb_tickets_list",
    "wb_ticket_update",
    "wb_progress_get",
    "wb_flows_register",
    "wb_flows_cleanup",
    "wb_reindex",
    "wb_tasks_list",
    "wb_tasks_get",
    "wb_tasks_cancel",
    "wb_agent_execution_open",
    "wb_agent_execution_get",
    "wb_agent_approval_check",
    "wb_agent_approve",
    "wb_agent_apply_decision",
    "wb_agent_execution_watch",
    "wb_bind_workspace",
    "wb_editor_draft_open",
    "wb_editor_draft_save",
    "wb_editor_draft_discard",
    "wb_editor_refine_check",
    "wb_editor_submit",
    "wb_dev_next_ticket",
    "wb_dev_ticket_start",
    "wb_dev_ticket_complete",
    "wb_dev_ticket_fail",
    "wb_releases_list",
    "wb_release_rollback_plan",
    "wb_diagnostics",
];

#[cfg(test)]
mod tests;
