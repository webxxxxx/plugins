//! 交付工作台领域模块（票 07）。
//!
//! 顶层 `webxui` 插件内部的 `workbench` 模块：项目（simple/complex）、工作区
//! 文件与修订、工件/票据/Decision 一等工件、进度/门投影、自有 flow 注册/清理
//! 机制与后台任务接线。流程编排在 flow（票 11），本模块只提供领域能力与 UI
//! 事件来源；不新建仓库、不引入第二份事实源。

mod agent;
mod agent_rules;
mod artifacts;
mod attachments;
mod decisions;
mod delivery;
mod dev;
mod diagnostics;
mod editor;
pub(crate) mod flow_actions;
mod flows;
mod host_events;
mod progress;
mod prompts;
mod prototype;
mod source_baseline;
mod release;
mod requirements;
mod stop;
mod prototype_pages;
pub(crate) mod store;
mod tasks;
mod tracker;
mod wake;
mod worktree;

pub use agent::recover_watches;
pub use dev::recover_dev_runs;
pub use host_events::spawn as spawn_host_event_listener;
pub use flows::{FlowHost, sync_directory_with_limit};
pub use attachments::view_file as attachment_file;
pub use release::{
    attach_completed_tickets, begin_pending_publish, fail_pending_publish,
    finish_pending_publish, materialize_pending_source, release_attachment_file,
    release_attachments, project_for_publish_workspace, reveal_release_attachment,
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
        "wb_project_templates" => crate::project_templates::catalog(),
        "wb_project_create" => store::create_project(paths, arguments),
        "wb_project_list" => store::list_projects(paths),
        "wb_project_get" => {
            let project = store::project(paths, require_string(object, "project_id")?)?;
            Ok(json!({
                "project": project.to_json(),
                "auto_approval": store::auto_approval_for(paths, &project.id),
            }))
        }
        "wb_project_auto_approval_get" => store::auto_approval_get(paths, arguments),
        "wb_project_auto_approval_set" => store::auto_approval_set(paths, arguments),
        "wb_project_resources" => store::resources(paths, arguments),
        "wb_project_upgrade" => store::upgrade_project(paths, arguments),
        "wb_project_rename" => store::rename_project(paths, arguments),
        "wb_project_delete" => {
            let project_id = require_string(object, "project_id")?;
            let project = store::project(paths, project_id)?;
            let agent_cleanup = if project.kind == "complex" {
                agent::cleanup_project(workbench, project_id)?
            } else {
                Value::Null
            };
            let mut deleted = store::delete_project(paths, arguments)?;
            if !agent_cleanup.is_null() {
                deleted["agent_cleanup"] = agent_cleanup;
            }
            deleted["note"] = json!(
                "已删除工作台项目登记并清理 agent 执行记录/会话；工作区文件保留"
            );
            Ok(deleted)
        }
        "wb_project_export" => store::export_project(paths, arguments),
        "wb_requirements_list" => requirements::list(workbench, host, arguments),
        "wb_requirements_get" => requirements::get(workbench, host, arguments),
        "wb_requirements_create" => requirements::create(workbench, host, arguments),
        "wb_requirements_update" => requirements::update(workbench, host, arguments),
        "wb_requirements_delete" => requirements::delete(workbench, host, arguments),
        "wb_requirements_implement" => requirements::implement(workbench, host, arguments),
        "wb_requirement_run_action" => requirements::run_action(workbench, host, arguments),
        "wb_requirement_route" => requirements::route(paths, arguments),
        "wb_requirements_deck_detail" => requirements::deck_detail(workbench, arguments),
        "wb_requirements_attach" => requirements::attach(paths, arguments),
        "wb_requirements_attachment_remove" => requirements::remove_attachment(paths, arguments),
        "wb_work_item_attach" => attachments::work_item_attach(workbench, arguments),
        "wb_work_item_attachment_remove" => {
            attachments::work_item_remove_attachment(workbench, arguments)
        }
        "wb_work_item_get" => dev::work_item_get(workbench, arguments),
        "wb_completion_check" => requirements::completion_check(workbench, arguments),
        "wb_requirement_completion_start" => {
            requirements::completion_start(workbench, host, arguments)
        }
        "wb_requirement_skip_complete" => requirements::skip_complete(workbench, arguments),
        "wb_requirement_reopen_dev" => {
            requirements::reopen_dev(workbench, host, arguments)
        }
        "wb_revision_get" => store::revision_get(paths, arguments),
        "wb_revision_check" => store::revision_check(paths, arguments),
        "wb_artifact_put" => artifact_put(workbench, arguments),
        "wb_artifact_get" => artifact_get(workbench, arguments),
        "wb_artifact_attach" => artifacts::artifact_attach(paths, arguments),
        "wb_artifact_list" => artifacts::artifact_list(paths, arguments),
        "wb_artifacts_graph" => artifacts::graph(paths, arguments),
        "wb_artifacts_reconcile" => artifacts::reconcile(host, paths, arguments),
        "wb_decisions_open" => open_decision(workbench, host, paths, arguments),
        "wb_decisions_list" => {
            if let Ok(project_id) = require_string(object, "project_id") {
                let _ = agent::reconcile_approvals(
                    workbench,
                    &json!({ "project_id": project_id }),
                );
            }
            decisions::list(paths, arguments)
        }
        "wb_decisions_get" => decisions::get(paths, arguments),
        "wb_decisions_suggest" => decisions::suggest(paths, arguments),
        "wb_decisions_resolve" => resolve_decision(workbench, host, paths, arguments),
        "wb_decisions_reopen" => decisions::reopen(paths, arguments),
        "wb_decisions_cancel" => cancel_decision(workbench, paths, arguments),
        "wb_decisions_skip" => skip_decision(workbench, paths, arguments),
        "wb_tickets_list" => tickets_list(workbench, arguments),
        "wb_work_item_create" => dev::work_item_create(workbench, arguments),
        "wb_work_item_implement" => dev::work_item_implement(workbench, arguments),
        "wb_work_item_triage" => dev::work_item_triage(workbench, arguments),
        "wb_tracker_snapshot" => tracker::snapshot_view(workbench, arguments),
        "wb_progress_get" => progress::progress_get(workbench, arguments),
        "wb_prompt_render" => prompts::render(workbench, arguments),
        "wb_requirement_mode" => dev::requirement_mode(workbench, arguments),
        "wb_dev_run" => dev::run(workbench, arguments),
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
        "wb_pipeline_start" => flows::start_pipeline(host, paths, arguments),
        "wb_delivery_start" => delivery::start(workbench, host, arguments),
        "wb_flow_delivery_check" => delivery::check(workbench, arguments),
        "wb_reindex" => workbench.reindex(arguments),
        "wb_tasks_list" => workbench.tasks_list(),
        "wb_tasks_get" => workbench.task_get(arguments),
        "wb_tasks_cancel" => workbench.task_cancel(arguments),
        "wb_agent_execution_open" => agent::execution_open(workbench, arguments),
        "wb_agent_execution_get" => agent::execution_get(workbench, arguments),
        "wb_agent_approval_check" => agent::approval_check(workbench, arguments),
        "wb_agent_approve" => agent::approve(workbench, arguments),
        "wb_agent_apply_decision" => agent::apply_decision(workbench, arguments),
        "wb_agent_interaction_check" => agent::interaction_check(workbench, arguments),
        "wb_agent_execution_watch" => agent::execution_watch(workbench, arguments),
        "wb_bind_workspace" => editor::bind(paths, arguments),
        "wb_editor_draft_open" => editor::draft_open(paths, arguments),
        "wb_editor_draft_save" => editor::draft_save(paths, arguments),
        "wb_editor_draft_discard" => editor::draft_discard(paths, arguments),
        "wb_editor_refine_check" => editor::refine_check(paths, arguments),
        "wb_editor_submit" => editor::submit(paths, host, arguments),
        "wb_prototype_pages_list" => {
            source_baseline::status(workbench, host, paths, arguments)
        }
        "wb_prototype_page_save" => prototype_pages::save(paths, arguments),
        "wb_prototype_page_delete" => prototype_pages::delete(paths, arguments),
        "wb_prototype_page_confirm" => {
            source_baseline::confirm_page(workbench, host, paths, arguments)
        }
        "wb_prototype_source_status" => {
            source_baseline::status(workbench, host, paths, arguments)
        }
        "wb_dev_next_ticket" => dev::next_ticket(workbench, arguments),
        "wb_dev_ticket_start" => dev::ticket_start(workbench, arguments),
        "wb_dev_ticket_finish" => dev::ticket_finish(workbench, arguments),
        "wb_dev_ticket_complete" => dev::ticket_complete(workbench, arguments),
        "wb_dev_ticket_fail" => dev::ticket_fail(workbench, arguments),
        "wb_stage_check" => dev::stage_check(workbench, host, arguments),
        "wb_releases_list" => release::list(workbench, arguments),
        "wb_release_prepare" => release::prepare(workbench, arguments),
        "wb_release_rollback_plan" => release::rollback_plan(paths, arguments),
        "wb_diagnostics" => diagnostics::diagnostics(workbench, host, arguments),
        other => Err(format!("unknown workbench capability: {other}")),
    }
}

/// `wb_decisions_open` 的包装：auto resolver 直接定案后，若该 Decision 来自
/// flow.on_pause，也立即把答案对齐给 flow（避免自动门需要第二次人工触发）。
fn open_decision(
    workbench: &Workbench,
    host: &dyn FlowHost,
    paths: &crate::components::Paths,
    arguments: &Value,
) -> Result<Value, String> {
    let arguments = auto_gate_decision_arguments(paths, arguments);
    let mut opened = decisions::open(paths, &arguments)?;
    let decision = opened["decision"].clone();
    if decision.get("status").and_then(Value::as_str) == Some("resolved") {
        let defer = workbench.flow_peer_available() && auto_flow_gate_resolved(&decision);
        if defer {
            let submit_workbench = workbench.clone();
            match schedule_auto_flow_submit(workbench, &decision, move |submit| {
                submit_workbench.submit_flow_run(submit)
            }) {
                Ok(task) => {
                    opened["flow_submit"] = json!({
                        "attempted": true,
                        "deferred": true,
                        "task": task,
                    });
                }
                Err(error) => {
                    opened["flow_submit"] = json!({
                        "attempted": true,
                        "deferred": true,
                        "ok": false,
                        "error": error,
                    });
                }
            }
        } else if let Some(flow_submit) = sync_flow_decision(host, &decision) {
            opened["flow_submit"] = flow_submit;
        }
        workbench.notify_wake();
    }
    Ok(opened)
}

/// 项目级自动审批只接管真实的 flow 人工门：G1 默认确认、G4 默认发布。
/// G4 单独开关且默认关闭；缺少 run/wait 或不是 flow.on_pause 的 Decision
/// 保持调用方给定的 resolver，避免把普通手工 Decision 误判为自动审批。
fn auto_gate_decision_arguments(
    paths: &crate::components::Paths,
    arguments: &Value,
) -> Value {
    let Some(object) = arguments.as_object() else {
        return arguments.clone();
    };
    if object.get("source").and_then(Value::as_str) != Some("flow.on_pause") {
        return arguments.clone();
    }
    let Some(project_id) = object
        .get("project_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    else {
        return arguments.clone();
    };
    let Some(gate) = object.get("gate").and_then(Value::as_str) else {
        return arguments.clone();
    };
    let default_option = match gate {
        "G1" => "approve",
        "G4" => "publish",
        _ => return arguments.clone(),
    };
    if object
        .get("run_id")
        .and_then(Value::as_str)
        .is_none_or(|value| value.trim().is_empty())
        || object
            .get("wait_id")
            .and_then(Value::as_str)
            .is_none_or(|value| value.trim().is_empty())
    {
        return arguments.clone();
    }
    let policy = store::auto_approval_for(paths, project_id);
    if policy
        .get("gates")
        .and_then(|gates| gates.get(gate))
        .and_then(Value::as_bool)
        != Some(true)
    {
        return arguments.clone();
    }
    let mut next = arguments.clone();
    if let Some(map) = next.as_object_mut() {
        // 自动门只接受固定确认答案，不能被调用方夹带的 AI 建议改写。
        map.insert("ai_recommendation".to_string(), Value::Null);
        map.insert(
            "resolver".to_string(),
            json!({
                "kind": "rule",
                "auto": true,
                "default_option": default_option,
                "rationale": format!("项目自动审批开启：自动确认 {gate}"),
                "confidence": 1.0,
            }),
        );
    }
    next
}

/// 自动门是否已经以肯定答案 resolved。只有这种 Decision 才由后台任务延迟提交，
/// 避免在 flow.on_pause 回调内同步调用 flow_run_submit 与 flow 引擎互锁。
fn auto_flow_gate_resolved(decision: &Value) -> bool {
    decision.get("source").and_then(Value::as_str) == Some("flow.on_pause")
        && decision
            .get("resolver")
            .and_then(|resolver| resolver.get("auto"))
            .and_then(Value::as_bool)
            == Some(true)
        && matches!(
            decision.pointer("/answer/value").and_then(Value::as_str),
            Some("approve" | "publish" | "confirm" | "ok" | "yes")
        )
}

/// 后台延迟提交已定案的自动门。on_pause 回调返回后 flow 引擎才能处理提交，
/// 因此这里允许短间隔重试；成功或明确取消后任务结束。
pub(super) fn schedule_auto_flow_submit<F>(
    workbench: &Workbench,
    decision: &Value,
    submit: F,
) -> Result<Value, String>
where
    F: Fn(Value) -> Result<Value, String> + Send + 'static,
{
    let links = decision.get("links").cloned().unwrap_or(json!({}));
    let run_id = links
        .get("run_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "自动门缺少 run_id".to_string())?
        .to_string();
    let wait_id = links
        .get("wait_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| "自动门缺少 wait_id".to_string())?
        .to_string();
    let value = decision
        .pointer("/answer/value")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let feedback = decision
        .pointer("/answer/free_text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let key = format!("auto-flow-submit:{run_id}:{wait_id}");
    let values = json!({
        "ok": true,
        "answer": value,
        "feedback": feedback,
    });
    let task = workbench.spawn_task(
        "workbench.auto-flow-submit",
        Some(&key),
        move |context| {
            let mut last_error = String::new();
            for attempt in 1..=100 {
                if context.cancel.is_cancelled() {
                    return Ok(json!({
                        "ok": false,
                        "cancelled": true,
                        "attempts": attempt - 1,
                    }));
                }
                match submit(json!({
                    "id": run_id.clone(),
                    "wait_id": wait_id.clone(),
                    "values": values.clone(),
                })) {
                    Ok(result)
                        if result.get("ok").and_then(Value::as_bool) != Some(false) =>
                    {
                        return Ok(json!({
                            "ok": true,
                            "attempts": attempt,
                            "result": result,
                        }));
                    }
                    Ok(result) => last_error = format!("宿主返回 ok=false：{result}"),
                    Err(error) => last_error = error,
                }
                if attempt < 100 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
            Err(format!(
                "自动提交 flow {run_id}/{wait_id} 失败：{last_error}"
            ))
        },
    )?;
    Ok(task_to_json(&task))
}

/// 解决 Decision；若它来自 flow.on_pause（links 带 run_id/wait_id），把答案对齐提交给
/// flow 人工节点。对齐失败不回滚 Decision，只在结果里带 flow_submit 错误。
fn cancel_decision(
    workbench: &Workbench,
    paths: &crate::components::Paths,
    arguments: &Value,
) -> Result<Value, String> {
    let mut result = decisions::cancel(paths, arguments)?;
    if result["decision"].get("source").and_then(Value::as_str) == Some("agent.failure") {
        if let Some(session_id) = result["decision"]["links"]
            .get("session_id")
            .and_then(Value::as_str)
        {
            let cleanup = dev::cleanup_worktree_for_session(workbench, session_id);
            if !cleanup.is_null() {
                result["worktree_cleanup"] = cleanup;
            }
        }
    }
    workbench.notify_wake();
    Ok(result)
}

fn skip_decision(
    workbench: &Workbench,
    paths: &crate::components::Paths,
    arguments: &Value,
) -> Result<Value, String> {
    let result = decisions::skip(paths, arguments)?;
    workbench.notify_wake();
    Ok(result)
}

fn resolve_decision(
    workbench: &Workbench,
    host: &dyn FlowHost,
    paths: &crate::components::Paths,
    arguments: &Value,
) -> Result<Value, String> {
    let mut resolved = decisions::resolve(paths, arguments)?;
    let decision = resolved["decision"].clone();
    if decision.get("status").and_then(Value::as_str) != Some("resolved") {
        return Ok(resolved);
    }
    let outcome = (|| -> Result<Value, String> {
        if let Some(flow_submit) = sync_flow_decision(host, &decision) {
            resolved["flow_submit"] = flow_submit;
        }
        if let Some(action) = handle_failure_decision(workbench, host, paths, &decision)? {
            resolved["failure_action"] = action;
        }
        Ok(resolved)
    })();
    // 先完成票据重排队/flow 对齐再唤醒等待方，避免 dev_run 醒来时只看到
    // “Decision 已解决但票据尚未重新排队”的中间态；即使重排队/启动失败，
    // Decision 已 resolved，仍必须唤醒等待方回源。
    workbench.notify_wake();
    outcome
}

/// 失败票据的待处理 Decision 及其执行范围；由 pending 的 `agent.failure`
/// Decision 经 session 找到 execution 映射，供需求视图、启动拦截与 dev_run 等待共用。
pub(super) struct PendingFailureDecision {
    pub requirement_id: Option<String>,
    pub effort: Option<String>,
    pub id: String,
    pub ticket_id: Option<String>,
    pub reason: Option<String>,
    pub decision: Value,
}

pub(super) fn pending_failure_decisions(
    workbench: &Workbench,
    project_id: &str,
) -> Result<Vec<PendingFailureDecision>, String> {
    let paths = workbench.paths();
    let listed = decisions::list(paths, &json!({ "project_id": project_id }))?;
    let mut pending = Vec::new();
    for decision in listed["decisions"].as_array().into_iter().flatten() {
        if decision.get("status").and_then(Value::as_str) != Some("pending")
            || decision.get("source").and_then(Value::as_str) != Some("agent.failure")
        {
            continue;
        }
        let links = decision.get("links").cloned().unwrap_or(json!({}));
        let record = links
            .get("session_id")
            .and_then(Value::as_str)
            .and_then(|session_id| agent::find_by_session(paths, session_id).ok().flatten());
        if record
            .as_ref()
            .and_then(|row| row.get("project_id").and_then(Value::as_str))
            .is_some_and(|value| value != project_id)
        {
            continue;
        }
        let requirement_id = record
            .as_ref()
            .and_then(|row| row.get("requirement_id").and_then(Value::as_str))
            .or_else(|| links.get("requirement_id").and_then(Value::as_str))
            .map(str::to_string);
        let effort = record
            .as_ref()
            .and_then(|row| row.get("effort").and_then(Value::as_str))
            .or_else(|| links.get("effort").and_then(Value::as_str))
            .map(str::to_string);
        if requirement_id.is_none() && effort.is_none() {
            continue;
        }
        pending.push(PendingFailureDecision {
            requirement_id,
            effort,
            id: decision
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            ticket_id: links
                .get("ticket_id")
                .and_then(Value::as_str)
                .map(str::to_string),
            reason: decision
                .get("question_reason")
                .and_then(Value::as_str)
                .map(str::to_string),
            decision: decision.clone(),
        });
    }
    Ok(pending)
}

pub(super) fn active_run_for(
    host: &dyn FlowHost,
    project_id: &str,
    requirement_id: &str,
) -> Result<Option<String>, String> {
    let listed = host.list_runs(json!({ "flow": "webxui.workbench.pipeline", "limit": 1000 }))?;
    let runs = listed
        .as_array()
        .cloned()
        .or_else(|| listed.get("runs").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    for run in runs {
        if !matches!(
            run.get("status").and_then(Value::as_str),
            Some("queued" | "running" | "paused")
        ) {
            continue;
        }
        let Some(run_id) = run
            .get("run_id")
            .or_else(|| run.get("id"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let full = host.get_run(json!({ "id": run_id }))?;
        let input = full.get("input").cloned().unwrap_or(json!({}));
        if input.get("project_id").and_then(Value::as_str) == Some(project_id)
            && input.get("requirement_id").and_then(Value::as_str) == Some(requirement_id)
        {
            return Ok(Some(run_id.to_string()));
        }
    }
    Ok(None)
}

/// 票据失败 decision 的处理：重排队票据并从正确的门禁之后重新起 run。
/// 非 headless 且没有 G2 确认快照时从 requirement 起跑，绝不直接跳 spec。
fn handle_failure_decision(
    workbench: &Workbench,
    host: &dyn FlowHost,
    paths: &crate::components::Paths,
    decision: &Value,
) -> Result<Option<Value>, String> {
    if decision.get("source").and_then(Value::as_str) != Some("agent.failure") {
        return Ok(None);
    }
    let project_id = decision
        .get("project_id")
        .and_then(Value::as_str)
        .ok_or_else(|| "失败 Decision 缺少 project_id".to_string())?;
    let project = project(paths, project_id)?;
    require_complex(&project)?;
    let action = decision["answer"]["value"]
        .as_str()
        .unwrap_or("cancel")
        .to_string();
    if action == "cancel" {
        let cleanup = decision
            .get("links")
            .and_then(|links| links.get("session_id"))
            .and_then(Value::as_str)
            .map(|session_id| dev::cleanup_worktree_for_session(workbench, session_id))
            .unwrap_or(Value::Null);
        return Ok(Some(json!({
            "action": action,
            "started": false,
            "reason": "cancelled",
            "worktree_cleanup": cleanup,
        })));
    }
    if !matches!(action.as_str(), "retry" | "ai" | "back") {
        return Ok(Some(json!({
            "action": action,
            "started": false,
            "reason": "unknown_action",
        })));
    }
    let links = decision.get("links").cloned().unwrap_or(json!({}));
    let ticket_id = links
        .get("ticket_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let record = links
        .get("session_id")
        .and_then(Value::as_str)
        .map(|session_id| agent::find_by_session(paths, session_id))
        .transpose()?
        .flatten();
    let requirement_id = record
        .as_ref()
        .and_then(|row| row.get("requirement_id"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let effort = record
        .as_ref()
        .and_then(|row| row.get("effort"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let (Some(requirement_id), Some(effort)) = (requirement_id, effort) else {
        return Ok(Some(json!({
            "action": action,
            "started": false,
            "reason": "missing_requirement_or_effort",
        })));
    };
    let mut ticket_title = String::new();
    let mut ticket_done = false;
    let mut tickets_loaded = false;
    if !ticket_id.is_empty() {
        if let Ok(tickets) = tracker::ticket_rows_for_effort(workbench, &project, &effort) {
            tickets_loaded = true;
            if let Some(ticket) = tickets.iter().find(|ticket| {
                ticket.get("id").and_then(Value::as_str) == Some(ticket_id.as_str())
            }) {
                ticket_title = ticket
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                ticket_done = ticket.get("status").and_then(Value::as_str) == Some("done");
            }
        }
    }
    let failure_reason = decision
        .get("question_reason")
        .and_then(Value::as_str)
        .or_else(|| {
            record
                .as_ref()
                .and_then(|row| row.get("error"))
                .and_then(Value::as_str)
        })
        .unwrap_or("");
    let mut recovery_set = false;
    if !ticket_id.is_empty() && !ticket_done {
        if action == "ai" {
            let prompt = dev::failure_recovery_prompt(
                &project,
                &requirement_id,
                &ticket_id,
                &ticket_title,
                failure_reason,
            );
            recovery_set = dev::set_ticket_recovery(
                workbench,
                &project,
                &effort,
                &ticket_id,
                Some(&prompt),
            )?;
            if !recovery_set {
                let execution_id = record
                    .as_ref()
                    .filter(|row| {
                        row.get("project_id").and_then(Value::as_str) == Some(project.id.as_str())
                            && row.get("ticket_id").and_then(Value::as_str)
                                == Some(ticket_id.as_str())
                    })
                    .and_then(|row| row.get("id"))
                    .and_then(Value::as_str);
                if let Some(execution_id) = execution_id {
                    recovery_set = dev::set_execution_recovery(
                        workbench,
                        execution_id,
                        Some(&prompt),
                    )?;
                }
            }
            if !recovery_set {
                return Err(format!(
                    "票据 {ticket_id} 选择 AI 分析/修复，但找不到对应的开发 execution，无法写入恢复提示"
                ));
            }
        } else if matches!(action.as_str(), "retry" | "back") {
            dev::set_ticket_recovery(workbench, &project, &effort, &ticket_id, None)?;
        }
    }
    let mut requeued = false;
    if !ticket_id.is_empty() && tickets_loaded && !ticket_done {
        if let Err(error) = tracker::mark_ticket_status_for_effort(
            workbench, &project, &effort, &ticket_id, "todo",
        )
        .and_then(|_| {
            store::commit(
                &project.workspace,
                &format!("chore: requeue ticket {ticket_id}"),
            )
            .map(|_| ())
        })
        {
            if action == "ai" {
                let _ = dev::set_ticket_recovery(workbench, &project, &effort, &ticket_id, None);
            }
            return Err(error);
        }
        requeued = true;
    }
    if let Some(active_run) = active_run_for(host, project_id, &requirement_id)? {
        let dev_run = dev::ensure_dev_run_for_run(workbench, host, &active_run)?;
        workbench.notify_wake();
        let mut action = json!({
            "action": action,
            "started": false,
            "requeued": requeued,
            "reason": "active_run",
            "run_id": active_run,
            "recovery_set": recovery_set,
        });
        if let Some(started) = dev_run {
            action["dev_run"] = started;
        }
        return Ok(Some(action));
    }
    let g2_confirmed = project.skips_prototype()
        || crate::workbench::prototype::has_confirmation_for(&project, &requirement_id);
    let start_stage = if !g2_confirmed {
        "requirement"
    } else if action == "back" {
        "spec"
    } else {
        let snapshot = tracker::snapshot(workbench, &project).unwrap_or_else(|_| json!({"efforts": []}));
        let effort_row = snapshot
            .get("efforts")
            .and_then(Value::as_array)
            .and_then(|efforts| {
                efforts
                    .iter()
                    .find(|row| row.get("slug").and_then(Value::as_str) == Some(effort.as_str()))
            });
        let has_spec = effort_row
            .and_then(|row| row.get("spec"))
            .is_some_and(|spec| spec.is_object());
        let has_tickets = effort_row
            .and_then(|row| row.get("issues"))
            .and_then(Value::as_array)
            .is_some_and(|issues| !issues.is_empty());
        if has_tickets {
            "development"
        } else if has_spec {
            "spec"
        } else {
            "requirement"
        }
    };
    let started = host.start_run(json!({
        "flow": "webxui.workbench.pipeline",
        "input": {
            "project_id": project.id,
            "requirement_id": requirement_id,
            "effort": effort,
            "start_stage": start_stage,
            "reason": format!("failure_action_{action}"),
            "skip_review": project.skip_review,
        },
    }))?;
    Ok(Some(json!({
        "action": action,
        "started": true,
        "requeued": requeued,
        "start_stage": start_stage,
        "run": started,
        "recovery_set": recovery_set,
    })))
}

fn gate_stage(links: &Value) -> &str {
    match links.get("stage").and_then(Value::as_str) {
        Some("prototype") => "prototype",
        Some("development") => "development",
        Some("release") => "release",
        _ => "requirement",
    }
}

/// 把已解决 Decision 的答案同步给 flow：肯定答案提交 `{ok:true, answer, feedback}`；
/// 否定答案不再提交 `ok:false`（会被 human 节点忽略而继续推进），而是取消旧 run，
/// 对 G1/G2 的退回从所属阶段起一条新根 run，对 G4 的暂不发布只取消不重启。
fn sync_flow_decision(host: &dyn FlowHost, decision: &Value) -> Option<Value> {
    let links = decision.get("links").cloned().unwrap_or(json!({}));
    let run_id = links.get("run_id").and_then(Value::as_str)?;
    let wait_id = links.get("wait_id").and_then(Value::as_str)?;
    let answer = decision.get("answer").cloned().unwrap_or(json!({}));
    let value = answer
        .get("value")
        .and_then(Value::as_str)
        .unwrap_or("");
    let feedback = answer
        .get("free_text")
        .and_then(Value::as_str)
        .unwrap_or("");
    let ok = matches!(value, "approve" | "publish" | "confirm" | "ok" | "yes");
    if ok {
        return Some(match host.submit_run(json!({
            "id": run_id,
            "wait_id": wait_id,
            "values": { "ok": true, "answer": value, "feedback": feedback },
        })) {
            Ok(submitted) => json!({
                "attempted": true,
                "ok": true,
                "action": "submit",
                "result": submitted,
            }),
            Err(error) => json!({
                "attempted": true,
                "ok": false,
                "action": "submit",
                "error": error,
            }),
        });
    }
    let stage = gate_stage(&links);
    let gate = links.get("gate").and_then(Value::as_str).unwrap_or("");
    let cancel_only = gate == "G4" || stage == "release" || value == "cancel";
    let cancelled = host.cancel_run(json!({
        "id": run_id,
        "reason": format!("gate decision {gate}/{value}: rework or cancel"),
    }));
    let cancelled = match cancelled {
        Ok(result) => result,
        Err(error) => {
            return Some(json!({
                "attempted": true,
                "ok": false,
                "action": "cancel",
                "error": error,
            }));
        }
    };
    if cancel_only {
        return Some(json!({
            "attempted": true,
            "ok": true,
            "action": "cancel",
            "cancelled": cancelled,
        }));
    }
    let mut input = json!({
        "project_id": decision.get("project_id").cloned().unwrap_or(Value::Null),
        "start_stage": stage,
        "reason": "gate_rework",
        "from_run": run_id,
        "answer": value,
    });
    if let Some(requirement_id) = links.get("requirement_id").cloned() {
        input["requirement_id"] = requirement_id;
    }
    if let Some(effort) = links.get("effort").cloned() {
        input["effort"] = effort;
    }
    if !feedback.trim().is_empty() {
        input["feedback"] = json!(format!("上次门退回意见：{}", feedback.trim()));
    }
    match host.start_run(json!({
        "flow": "webxui.workbench.pipeline",
        "input": input,
    })) {
        Ok(started) => Some(json!({
            "attempted": true,
            "ok": true,
            "action": "restart",
            "start_stage": stage,
            "cancelled": cancelled,
            "started": started,
        })),
        Err(error) => Some(json!({
            "attempted": true,
            "ok": false,
            "action": "restart",
            "start_stage": stage,
            "cancelled": cancelled,
            "error": error,
        })),
    }
}

fn artifact_put(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    if arguments.get("kind").and_then(Value::as_str) == Some("spec") {
        return Err(
            "spec 由 deck tracker 管理：请用 deck 工具更新 spec.md，工作台不再保存 spec.json"
                .to_string(),
        );
    }
    artifacts::artifact_put(workbench.paths(), arguments)
}

fn artifact_get(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
    if arguments.get("kind").and_then(Value::as_str) != Some("spec") {
        return artifacts::artifact_get(workbench.paths(), arguments);
    }
    let paths = workbench.paths();
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    let project = project(paths, require_string(object, "project_id")?)?;
    require_complex(&project)?;
    let snapshot = tracker::snapshot(workbench, &project)?;
    let Some(spec) = tracker::spec_doc(&snapshot, &project) else {
        return Err(format!(
            "deck tracker 里没有规格：effort={} 缺少 spec.md",
            project.slug
        ));
    };
    Ok(json!({
        "artifact": {
            "kind": "spec",
            "content": spec.get("body").cloned().unwrap_or(Value::Null),
            "title": spec.get("title").cloned().unwrap_or(Value::Null),
            "status": spec.get("status").cloned().unwrap_or(Value::Null),
            "labels": spec.get("labels").cloned().unwrap_or(json!([])),
            "tracker_path": spec.get("path").cloned().unwrap_or(Value::Null),
            "source": "deck",
        },
        "revision": current_revision(&project.workspace),
    }))
}

fn tickets_list(workbench: &Workbench, arguments: &Value) -> Result<Value, String> {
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
            row["triage_running"] = json!(dev::triage_followup_running(
                workbench,
                &project.id,
                slug,
                &ticket_id
            ));
            row["attachments"] = json!(attachments::issue_attachments(&project, slug, &ticket_id));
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
    "wb_requirements_list",
    "wb_requirements_get",
    "wb_requirements_create",
    "wb_requirements_update",
    "wb_requirements_delete",
    "wb_requirements_implement",
    "wb_requirement_run_action",
    "wb_requirement_route",
    "wb_requirements_deck_detail",
    "wb_requirements_attach",
    "wb_requirements_attachment_remove",
    "wb_work_item_attach",
    "wb_work_item_attachment_remove",
    "wb_work_item_get",
    "wb_completion_check",
    "wb_requirement_completion_start",
    "wb_requirement_skip_complete",
    "wb_requirement_reopen_dev",
    "wb_revision_get",
    "wb_revision_check",
    "wb_artifact_put",
    "wb_artifact_get",
    "wb_artifact_attach",
    "wb_artifact_list",
    "wb_artifacts_graph",
    "wb_artifacts_reconcile",
    "wb_decisions_open",
    "wb_decisions_list",
    "wb_decisions_get",
    "wb_decisions_suggest",
    "wb_decisions_resolve",
    "wb_decisions_reopen",
    "wb_decisions_cancel",
    "wb_decisions_skip",
    "wb_tickets_list",
    "wb_work_item_create",
    "wb_work_item_implement",
    "wb_work_item_triage",
    "wb_tracker_snapshot",
    "wb_progress_get",
    "wb_prompt_render",
    "wb_requirement_mode",
    "wb_flows_register",
    "wb_flows_cleanup",
    "wb_pipeline_start",
    "wb_delivery_start",
    "wb_flow_delivery_check",
    "wb_reindex",
    "wb_tasks_list",
    "wb_tasks_get",
    "wb_tasks_cancel",
    "wb_agent_execution_open",
    "wb_agent_execution_get",
    "wb_agent_approval_check",
    "wb_agent_approve",
    "wb_agent_apply_decision",
    "wb_agent_interaction_check",
    "wb_agent_execution_watch",
    "wb_bind_workspace",
    "wb_editor_draft_open",
    "wb_editor_draft_save",
    "wb_editor_draft_discard",
    "wb_editor_refine_check",
    "wb_editor_submit",
    "wb_prototype_pages_list",
    "wb_prototype_page_save",
    "wb_prototype_page_delete",
    "wb_prototype_page_confirm",
    "wb_prototype_source_status",
    "wb_dev_next_ticket",
    "wb_dev_run",
    "wb_flow_worktree_prepare",
    "wb_flow_worktree_integrate",
    "wb_flow_main_commit",
    "wb_flow_ticket_project",
    "wb_flow_verify",
    "wb_dev_ticket_start",
    "wb_dev_ticket_finish",
    "wb_dev_ticket_complete",
    "wb_dev_ticket_fail",
    "wb_stage_check",
    "wb_releases_list",
    "wb_release_prepare",
    "wb_release_rollback_plan",
    "wb_diagnostics",
];

#[cfg(test)]
mod tests;
