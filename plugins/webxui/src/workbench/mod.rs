//! 交付工作台领域模块（票 07）。
//!
//! 顶层 `webxui` 插件内部的 `workbench` 模块：项目（simple/complex）、工作区
//! 文件与修订、需求/票据/附件、提示词渲染、交付 flow 入口与阶段检查。
//! 流程状态、人工门和恢复全部属于 `webxui.workbench.delivery` 的 run 与
//! WorkUnit/Request；本模块不维护 execution、Decision、watcher 或后台调度。

mod agent_cleanup;
mod agent_host;
mod attachments;
mod bugfix;
mod delivery;
mod diagnostics;
mod editor;
pub(crate) mod flow_actions;
mod flows;
mod host_events;
mod prompts;
mod release;
mod requirements;
mod source_baseline;
mod prototype_pages;
pub(crate) mod store;
mod tasks;
mod tracker;
mod work_items;
mod worktree;

pub use host_events::spawn as spawn_host_event_listener;
pub use flows::{sync_directory, FlowHost};
pub use attachments::view_file as attachment_file;
pub use release::{
    attach_completed_tickets, release_attachment_file, release_attachments,
    project_for_publish_workspace, reveal_release_attachment,
};
pub(crate) use tasks::task_to_json;
pub use tasks::Workbench;

use serde_json::{json, Value};

use store::{current_revision, project, require_complex, require_string};

/// 按 project_id 读取已登记项目的工作区根；供 Svelte 构建/预览等能力复用，
/// 避免接受任意绝对路径执行命令或读写文件。
pub(crate) fn all_project_records(
    paths: &crate::components::Paths,
) -> Result<Vec<store::Project>, String> {
    store::all_projects(paths)
}

pub(crate) fn project_record(
    paths: &crate::components::Paths,
    project_id: &str,
) -> Result<store::Project, String> {
    store::project(paths, project_id)
}

pub(crate) fn project_workspace(paths: &crate::components::Paths, project_id: &str) -> Result<std::path::PathBuf, String> {
    Ok(store::project(paths, project_id)?.workspace)
}

/// 删除项目前确认 delivery/bugfix 没有残留 run（含已结束）；项目页删除会先清理 run，
/// 直接 API 调用遇到 run 时拒绝，避免留下孤儿 run 与请求历史。
fn ensure_no_project_runs(host: &dyn FlowHost, project_id: &str) -> Result<(), String> {
    let mut total = 0usize;
    let mut first: Option<(String, String)> = None;
    for flow in [delivery::DELIVERY_FLOW_ID, bugfix::BUGFIX_FLOW_ID] {
        let runs = flows::all_runs_for_project(host, flow, project_id)
            .map_err(|error| format!("检查项目 flow run 失败：{error}"))?;
        total += runs.len();
        if first.is_none() {
            if let Some(run) = runs.first() {
                let run_id = run
                    .get("run_id")
                    .or_else(|| run.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("?")
                    .to_string();
                first = Some((flow.to_string(), run_id));
            }
        }
    }
    if let Some((flow, run_id)) = first {
        return Err(format!(
            "项目还有 {total} 条 flow run（如 {flow} / {run_id}）；请通过项目页删除项目以同时取消并删除 flow run，或先通过宿主 flow API 删除"
        ));
    }
    Ok(())
}

/// 返回项目关联的 delivery/bugfix 全部 run_id（含历史状态），供 Flow 请求按项目过滤。
fn flow_request_scope(
    host: &dyn FlowHost,
    paths: &crate::components::Paths,
    arguments: &Value,
) -> Result<Value, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project_id = require_string(object, "project_id")?;
    store::project(paths, project_id)?;
    let mut run_ids: Vec<String> = Vec::new();
    for flow in [delivery::DELIVERY_FLOW_ID, bugfix::BUGFIX_FLOW_ID] {
        for run in flows::all_runs_for_project(host, flow, project_id)? {
            let Some(run_id) = run
                .get("run_id")
                .or_else(|| run.get("id"))
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            if !run_ids.iter().any(|existing| existing == run_id) {
                run_ids.push(run_id.to_string());
            }
        }
    }
    Ok(json!({ "run_ids": run_ids }))
}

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
        "wb_project_templates" => {
            let mut catalog = crate::project_templates::catalog()?;
            let default_workspace = workbench
                .default_workspace()
                .ok()
                .flatten()
                .filter(|path| path.is_absolute())
                .map(|path| path.to_string_lossy().to_string())
                .unwrap_or_default();
            catalog["default_workspace"] = json!(default_workspace);
            Ok(catalog)
        }
        "wb_project_create" => {
            store::create_project_with_default(paths, arguments, || workbench.default_workspace())
        }
        "wb_project_list" => store::list_projects(paths),
        "wb_project_get" => {
            let project = store::project(paths, require_string(object, "project_id")?)?;
            Ok(json!({
                "project": project.to_json(),
                "auto_approval": store::auto_approval_for(paths, &project.id),
            }))
        }
        "wb_project_auto_approval_get" => {
            let result = store::auto_approval_get(paths, arguments)?;
            Ok(attach_managed_policy_sync(workbench, paths, result))
        }
        "wb_project_auto_approval_set" => {
            let result = store::auto_approval_set(paths, arguments)?;
            Ok(attach_managed_policy_sync(workbench, paths, result))
        }
        "wb_project_resources" => store::resources(paths, arguments),
        "wb_project_upgrade" => store::upgrade_project(paths, arguments),
        "wb_project_rename" => store::rename_project(paths, arguments),
        "wb_project_delete" => {
            let project_id = require_string(object, "project_id")?;
            let project = store::project(paths, project_id)?;
            if project.kind == "complex" {
                ensure_no_project_runs(host, &project.id)?;
                agent_cleanup::preflight_agent_sessions(
                    workbench,
                    &project.workspace.to_string_lossy(),
                )?;
            }
            let mut deleted = store::delete_project(paths, arguments)?;
            if project.kind == "complex" {
                let workspace = deleted
                    .get("workspace")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let cleanup = agent_cleanup::cleanup_agent_project(workbench, &workspace);
                let failed = cleanup
                    .get("errors")
                    .and_then(Value::as_array)
                    .is_some_and(|errors| !errors.is_empty());
                deleted["agent_cleanup"] = cleanup;
                deleted["note"] = if failed {
                    json!("已删除工作台项目登记；Agent 会话/项目登记清理未完全成功，详见 agent_cleanup；工作区文件、deck 历史与 flow run 保留")
                } else {
                    json!("已删除工作台项目登记并移除 Agent 中对应的项目登记与会话；工作区文件、deck 历史与 flow run 保留")
                };
            } else {
                deleted["note"] = json!(
                    "已删除工作台项目登记；工作区文件、既有 deck 历史、Agent 会话与 flow run 保留"
                );
            }
            Ok(deleted)
        }
        "wb_project_export" => store::export_project(paths, arguments),
        "wb_flow_request_scope" => flow_request_scope(host, paths, arguments),
        "wb_requirements_list" => requirements::list(workbench, host, arguments),
        "wb_requirements_get" => requirements::get(workbench, host, arguments),
        "wb_requirements_create" => requirements::create(workbench, host, arguments),
        "wb_requirements_update" => requirements::update(workbench, host, arguments),
        "wb_requirements_delete" => requirements::delete(workbench, host, arguments),
        "wb_requirement_run_action" => requirements::run_action(workbench, host, arguments),
        "wb_requirement_route" => requirements::route(paths, arguments),
        "wb_requirements_deck_detail" => requirements::deck_detail(workbench, arguments),
        "wb_requirements_attach" => requirements::attach(paths, arguments),
        "wb_requirements_attachment_remove" => requirements::remove_attachment(paths, arguments),
        "wb_work_item_attach" => attachments::work_item_attach(workbench, arguments),
        "wb_work_item_attachment_remove" => {
            attachments::work_item_remove_attachment(workbench, arguments)
        }
        "wb_work_item_get" => work_items::get(workbench, arguments),
        "wb_revision_get" => store::revision_get(paths, arguments),
        "wb_revision_check" => store::revision_check(paths, arguments),
        "wb_tickets_list" => tickets_list(workbench, host, arguments),
        "wb_work_item_create" => work_items::create(workbench, arguments),
        "wb_tracker_snapshot" => tracker::snapshot_view(workbench, arguments),
        "wb_prompt_render" => prompts::render(workbench, arguments),
        "wb_flow_worktree_prepare" => flow_actions::worktree_prepare(
            workbench,
            arguments,
            &svcd_plugin::Cancel::default(),
        ),
        "wb_flow_worktree_integrate" => flow_actions::worktree_integrate(
            workbench,
            arguments,
            &svcd_plugin::Cancel::default(),
        ),
        "wb_flow_main_commit" => flow_actions::main_commit(
            workbench,
            arguments,
            &svcd_plugin::Cancel::default(),
        ),
        "wb_flow_ticket_project" => flow_actions::ticket_project(workbench, arguments),
        "wb_flow_verify" => flow_actions::verify(
            workbench,
            arguments,
            &svcd_plugin::Cancel::default(),
        ),
        "wb_flows_register" => flows::register(host, arguments),
        "wb_flows_cleanup" => flows::cleanup(host, arguments),
        "wb_delivery_start" => delivery::start(workbench, host, arguments),
        "wb_bugfix_start" => bugfix::start(workbench, host, arguments),
        "wb_flow_delivery_check" => delivery::check(workbench, arguments),
        "wb_flow_dev_segments" => delivery::dev_segments(workbench, arguments),
        "wb_reindex" => workbench.reindex(arguments),
        "wb_tasks_list" => workbench.tasks_list(),
        "wb_tasks_get" => workbench.task_get(arguments),
        "wb_tasks_cancel" => workbench.task_cancel(arguments),
        "wb_bind_workspace" => editor::bind(paths, arguments),
        "wb_editor_draft_open" => editor::draft_open(paths, arguments),
        "wb_editor_draft_save" => editor::draft_save(paths, arguments),
        "wb_editor_draft_discard" => editor::draft_discard(paths, arguments),
        "wb_editor_refine_check" => editor::refine_check(paths, arguments),
        "wb_editor_submit" => editor::submit(paths, host, arguments),
        "wb_prototype_pages_list" => source_baseline::status(workbench, host, paths, arguments),
        "wb_prototype_page_save" => prototype_pages::save(paths, arguments),
        "wb_prototype_page_delete" => prototype_pages::delete(paths, arguments),
        "wb_releases_list" => release::list(workbench, arguments),
        "wb_release_prepare" => release::prepare(workbench, arguments),
        "wb_release_rollback_plan" => release::rollback_plan(paths, arguments),
        "wb_diagnostics" => diagnostics::diagnostics(workbench, host, arguments),
        other => Err(format!("unknown workbench capability: {other}")),
    }
}

fn tickets_list(
    workbench: &Workbench,
    host: &dyn FlowHost,
    arguments: &Value,
) -> Result<Value, String> {
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let snapshot = tracker::snapshot(workbench, &project)?;
    let scoped = object
        .get("effort")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            object
                .get("requirement_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .and_then(|id| {
                    requirements::load_rows(&project)
                        .ok()
                        .and_then(|rows| {
                            rows.into_iter().find(|row| {
                                row.get("id").and_then(Value::as_str) == Some(id)
                            })
                        })
                        .and_then(|row| row.get("effort").and_then(Value::as_str).map(str::to_string))
                })
        });
    let requirement_by_effort: std::collections::BTreeMap<String, (String, String)> =
        requirements::load_rows(&project)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|row| {
                let effort = row.get("effort").and_then(Value::as_str)?.to_string();
                let id = row.get("id").and_then(Value::as_str)?.to_string();
                let title = row
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or(&id)
                    .to_string();
                Some((effort, (id, title)))
            })
            .collect();
    let latest_runs =
        requirements::latest_runs_for_project(host, &project.id).unwrap_or_default();
    let recoveries = requirements::active_recoveries(workbench, &latest_runs);
    let recovery_ticket_by_effort: std::collections::BTreeMap<String, String> =
        requirement_by_effort
            .iter()
            .filter_map(|(effort, (requirement_id, _))| {
                let recovery = recoveries.get(requirement_id)?;
                if recovery.stage != "dev" {
                    return None;
                }
                let ticket_id = requirements::active_dev_ticket_id(&snapshot, effort)?;
                Some((effort.clone(), ticket_id))
            })
            .collect();
    let active_by_ticket: std::collections::BTreeMap<(String, String), (String, Option<String>)> =
        flows::active_runs_for_project(host, bugfix::BUGFIX_FLOW_ID, &project.id)?
            .into_iter()
            .filter_map(|run| {
                let input = run.get("input")?;
                let effort = input.get("effort").and_then(Value::as_str)?.to_string();
                let ticket_id = input.get("ticket_id").and_then(Value::as_str)?.to_string();
                let run_id = run
                    .get("run_id")
                    .or_else(|| run.get("id"))
                    .and_then(Value::as_str)?
                    .to_string();
                let stage = run
                    .get("parked_node")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                Some(((effort, ticket_id), (run_id, stage)))
            })
            .collect();
    let mut tickets = Vec::new();
    let effort_rows = snapshot
        .get("efforts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for effort in effort_rows {
        let Some(slug) = effort.get("slug").and_then(Value::as_str) else {
            continue;
        };
        if scoped.as_deref().is_some_and(|value| value != slug) {
            continue;
        }
        for mut row in tracker::ticket_rows_for_slug(&snapshot, slug) {
            if let Some((id, title)) = requirement_by_effort.get(slug) {
                row["requirement_id"] = json!(id);
                row["requirement_title"] = json!(title);
            }
            if slug.ends_with("-unassigned") {
                row["unassigned"] = json!(true);
            }
            let ticket_id = row.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            row["attachments"] = json!(attachments::issue_attachments(&project, slug, &ticket_id));
            if let Some((run_id, stage)) =
                active_by_ticket.get(&(slug.to_string(), ticket_id.clone()))
            {
                row["bugfix_active"] = json!(true);
                row["bugfix_run_id"] = json!(run_id);
                if let Some(stage) = stage {
                    row["bugfix_stage"] = json!(stage);
                }
            }
            if recovery_ticket_by_effort.get(slug) == Some(&ticket_id)
                && row.get("status").and_then(Value::as_str) != Some("done")
            {
                row["status"] = json!("doing");
                row["recovery_active"] = json!(true);
            }
            tickets.push(row);
        }
    }
    tickets.sort_by(|left, right| {
        let left_effort = left.get("effort").and_then(Value::as_str).unwrap_or("");
        let right_effort = right.get("effort").and_then(Value::as_str).unwrap_or("");
        left_effort.cmp(right_effort).then_with(|| {
            tracker::compare_ticket_ids(
                left.get("id").and_then(Value::as_str).unwrap_or(""),
                right.get("id").and_then(Value::as_str).unwrap_or(""),
            )
        })
    });
    Ok(json!({
        "tickets": tickets,
        "total": tickets.len(),
        "revision": current_revision(&project.workspace),
        "tracker": "deck",
    }))
}

/// 需求当前活跃 delivery run（queued/running/paused/parked）的 id。
pub(super) fn active_run_for(
    host: &dyn FlowHost,
    project_id: &str,
    requirement_id: &str,
) -> Result<Option<String>, String> {
    Ok(flows::find_active_run(
        host,
        delivery::DELIVERY_FLOW_ID,
        project_id,
        Some(requirement_id),
    )?
    .and_then(|run| {
        run.get("run_id")
            .or_else(|| run.get("id"))
            .and_then(Value::as_str)
            .map(str::to_string)
    }))
}

fn attach_managed_policy_sync(
    workbench: &Workbench,
    paths: &crate::components::Paths,
    mut result: Value,
) -> Value {
    let Some(project_id) = result.get("project_id").and_then(Value::as_str) else {
        return result;
    };
    let workspace = match project(paths, project_id) {
        Ok(project) => project.workspace,
        Err(error) => {
            result["managed_policy_sync_error"] = json!(error);
            return result;
        }
    };
    let auto_approval = result.get("auto_approval").cloned().unwrap_or(Value::Null);
    match workbench.agent.call(
        "managed_policy_update",
        json!({
            "workspace": workspace.to_string_lossy(),
            "auto_approval": auto_approval,
        }),
    ) {
        Ok(synced) => result["managed_policy_sync"] = synced,
        Err(error) => result["managed_policy_sync_error"] = json!(error),
    }
    result
}

pub const CAPABILITIES: &[&str] = &[
    "wb_project_templates",
    "wb_project_create",
    "wb_project_list",
    "wb_project_get",
    "wb_project_auto_approval_get",
    "wb_project_auto_approval_set",
    "wb_project_resources",
    "wb_project_upgrade",
    "wb_project_rename",
    "wb_project_delete",
    "wb_project_export",
    "wb_flow_request_scope",
    "wb_requirements_list",
    "wb_requirements_get",
    "wb_requirements_create",
    "wb_requirements_update",
    "wb_requirements_delete",
    "wb_requirement_run_action",
    "wb_requirement_route",
    "wb_requirements_deck_detail",
    "wb_requirements_attach",
    "wb_requirements_attachment_remove",
    "wb_work_item_attach",
    "wb_work_item_attachment_remove",
    "wb_work_item_get",
    "wb_revision_get",
    "wb_revision_check",
    "wb_tickets_list",
    "wb_work_item_create",
    "wb_tracker_snapshot",
    "wb_prompt_render",
    "wb_flows_register",
    "wb_flows_cleanup",
    "wb_delivery_start",
    "wb_bugfix_start",
    "wb_flow_delivery_check",
    "wb_flow_dev_segments",
    "wb_reindex",
    "wb_tasks_list",
    "wb_tasks_get",
    "wb_tasks_cancel",
    "wb_bind_workspace",
    "wb_editor_draft_open",
    "wb_editor_draft_save",
    "wb_editor_draft_discard",
    "wb_editor_refine_check",
    "wb_editor_submit",
    "wb_prototype_pages_list",
    "wb_prototype_page_save",
    "wb_prototype_page_delete",
    "wb_flow_worktree_prepare",
    "wb_flow_worktree_integrate",
    "wb_flow_main_commit",
    "wb_flow_ticket_project",
    "wb_flow_verify",
    "wb_releases_list",
    "wb_release_prepare",
    "wb_release_rollback_plan",
    "wb_diagnostics",
];

#[cfg(test)]
mod tests;
