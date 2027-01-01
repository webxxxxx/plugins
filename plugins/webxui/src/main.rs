// webxui - WebXUI standard Svelte project backend, Svelte editor and workbench as an svcd plugin.
//
// The browser gets three things from `package/payload/web/` (the host reverse
// proxies it under `/plugin-ui/webxui/<token>/`):
//
//   * `index.html` - the workbench: demo pages plus a snapshot render lab;
//   * `editor/` - the WebxUI editor, built from `spikes/editor-prototype`;
//
// Built-in component sources live in `payload/web/svelte-kit/`; imported
// components live in the plugin data dir. Nothing is `include_str!`-ed except
// the framework assets. No Node process is involved at runtime.

use std::fs;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use svcd_plugin::{
    log_error, log_info, log_warn, CallError, Context, Exit, Peer, Plugin, ToolOutcome,
};

mod assets;
mod components;
mod export_zip;
mod files;
mod flow_domain;
mod flow_worker;
mod preview;
mod project_bundle;
mod project_templates;
mod publish;
mod svelte_components;
mod svelte_islands;
mod svelte_pages;
mod svelte_preview;
mod svelte_ui_packs;
mod refine_config;
mod workbench_config;
mod refine_sessions;
mod snippets;
mod tables;
pub(crate) mod standard_project;
pub(crate) mod workspace_publish;
mod workbench;

use components::Paths;
use preview::Preview;

const CAPABILITIES: &[&str] = &[
    "svelte_page_screenshot",
    "preview_url",
    "svelte_files_list",
    "svelte_file_read",
    "svelte_preview_sources",
    "svelte_file_write",
    "svelte_file_delete",
    "svelte_page_rename",
    "svelte_build",
    "svelte_components_list",
    "svelte_component_manifest_write",
    "ui_packs",
    "ui_pack_install",
    "list_files",
    "get_file",
    "create_file",
    "duplicate_file",
    "import_file",
    "save_file",
    "save_project_meta",
    "plan_table_change",
    "save_tables",
    "plan_copy_table",
    "list_public_tables",
    "delete_file",
    "save_version",
    "list_versions",
    "restore_version",
    "delete_version",
    "list_assets",
    "get_asset",
    "upload_asset",
    "delete_asset",
    "export_file_archive",
    "export_source_zip",
    "import_file_archive",
    "list_snippets",
    "save_snippet",
    "delete_snippet",
    "status",
    "refine",
    "save_refine_session",
    "get_refine_session",
    "get_refine_asset",
    "get_refine_config",
    "list_refine_sessions",
    "delete_refine_session",
    "cleanup_refine_sessions",
    "get_app_meta",
    "save_app_meta",
    "publish_plan",
    "publish_app",
    "publish_workspace",
    "publish",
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
    "wb_attachment_get",
    "wb_completion_check",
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
    "wb_requirement_completion_start",
    "wb_requirement_skip_complete",
    "wb_requirement_reopen_dev",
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
    "wb_flow_build",
    "wb_flow_publish",
    "wb_delivery_start",
    "wb_flow_delivery_check",
    "wb_dev_ticket_start",
    "wb_dev_ticket_finish",
    "wb_dev_ticket_complete",
    "wb_dev_ticket_fail",
    "wb_stage_check",
    "wb_releases_list",
    "wb_release_prepare",
    "wb_release_rollback_plan",
    "wb_release_attachment_get",
    "wb_release_attachment_reveal",
    "wb_diagnostics",
];

/// One `render` result must stay well under the host's 1 MiB frame cap.
const MAX_RESULT_BYTES: usize = 512 * 1024;
/// A component zip is small by design; refuse before unpacking anything huge.
const MAX_ARCHIVE_BYTES: usize = 9 * 1024 * 1024;


struct Webui {
    workbench: workbench::Workbench,
    paths: Paths,
    preview: Option<Preview>,
    /// 宿主托管 core 的调用桥；refine 只透传给 openai 系统组件。
    peer: Peer,
    /// 宿主活动配置路径；refine 轮次/超时每次从这里读。
    config_path: Option<PathBuf>,
    /// 宿主临时目录：导出 blob 结果落在这里。
    temp_dir: Option<PathBuf>,
}

/// 已登记复杂项目（标准 spk 工程）的发布计划：不扫描旧 Svelte 页面清单，
/// 因此自带 UI / 0 页项目不会被“项目没有可导出的页面”误拦。依赖闭包由标准
/// 工程的 manifest 与 template.build 负责，这里只校验应用元数据并合并 store 计划。
fn standard_project_plan(file: &Value, raw: &Value) -> Value {
    let (app, errors) = publish::normalize_meta(file, raw);
    json!({
        "ok": errors.is_empty(),
        "app": app,
        "errors": errors,
        "dependencies": [],
        "flows": [],
        "hostDependencies": [],
        "missing": [],
        "svelte": true,
    })
}

/// 发布前检查的 workspace 标准分支：先按已登记复杂项目（含 linked worktree）
/// 解析，再使用标准元数据计划，不进入旧 `workspace_publish::assemble` 的
/// Svelte 页面数检查。未登记工作区返回 None，由调用方保留旧兼容路径。
fn standard_publish_plan_for_workspace(
    paths: &crate::components::Paths,
    arguments: &Value,
    workspace: &Path,
) -> Result<Option<Value>, String> {
    let Some(project) = crate::workbench::project_for_publish_workspace(
        paths,
        arguments.get("project_id").and_then(Value::as_str),
        workspace,
    ) else {
        return Ok(None);
    };
    let file = files::get(paths, &project.id)?;
    let raw = arguments
        .get("app")
        .cloned()
        .or_else(|| file.get("app").cloned())
        .unwrap_or_else(|| json!({}));
    Ok(Some(standard_project_plan(&file, &raw)))
}

impl Plugin for Webui {
    const CAPABILITIES: &'static [&'static str] = CAPABILITIES;

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        // 发布是长任务：先返回 accepted + task_id，实际工作在 BackgroundRuntime
        // 里的隔离快照上完成，不占用 Plugin 单锁；进度/结果由 wb_tasks_* 查询。
        if matches!(name, "publish" | "publish_app" | "publish_workspace") {
            return match self.start_publish_task(name, arguments) {
                Ok(value) => ToolOutcome::text(value.to_string()),
                Err(error) => ToolOutcome::error(error),
            };
        }
        match name {
            "svelte_page_screenshot" => match self.svelte_page_screenshot(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "svelte_files_list" => match svelte_pages::list(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "svelte_file_read" => match svelte_pages::read(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "svelte_preview_sources" => match self.preview_sources(arguments) {
                Ok(output) => output,
                Err(error) => ToolOutcome::error(error),
            },
            "svelte_file_write" => match svelte_pages::write(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "svelte_file_delete" => match svelte_pages::delete(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "svelte_page_rename" => match svelte_pages::rename_page(arguments, &self.paths) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "svelte_build" => {
                let migrate = arguments
                    .get("project_id")
                    .and_then(Value::as_str)
                    .map(|id| migrate_project_database(&self.paths, id));
                match migrate {
                    Some(Err(error)) => ToolOutcome::error(error),
                    _ => match svelte_pages::build(arguments, &self.paths) {
                        Ok(output) => ToolOutcome::text(output.to_string()),
                        Err(error) => ToolOutcome::error(error),
                    },
                }
            },
            "svelte_components_list" => match svelte_components::list(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "svelte_component_manifest_write" => match svelte_components::write_manifest(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "ui_packs" => match self.ui_pack_index() {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "ui_pack_install" => match self.ui_pack_install(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "list_files" => {
                if let Ok(projects) = crate::workbench::all_project_records(&self.paths) {
                    for project in projects.into_iter().filter(|project| project.kind == "simple") {
                        if let Err(error) = migrate_project_database(&self.paths, &project.id) {
                            eprintln!("[webxui] {error}");
                        }
                    }
                }
                ToolOutcome::text(json!({ "files": files::list(&self.paths) }).to_string())
            }
            "get_file" => match self.get_file(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "save_file" => match self.save_file(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "save_project_meta" => match self.save_project_meta(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "plan_table_change" => match self.plan_table_change(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "save_tables" => match self.save_tables(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "plan_copy_table" => match self.plan_copy_table(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "list_public_tables" => match self.list_public_tables(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "create_file" => match self.create_file(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "duplicate_file" => match self.duplicate_file(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "import_file" => match self.import_file(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "delete_file" => match self.delete_file(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "save_version" => match self.save_version(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "list_versions" => match self.list_versions(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "restore_version" => match self.restore_version(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "delete_version" => match self.delete_version(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "list_assets" => match self.list_assets(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "get_asset" => match self.get_asset(arguments) {
                Ok(output) => output,
                Err(error) => ToolOutcome::error(error),
            },
            "upload_asset" => match self.upload_asset(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "delete_asset" => match self.delete_asset(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "export_file_archive" => match self.export_file_archive(arguments) {
                Ok(output) => output,
                Err(error) => ToolOutcome::error(error),
            },
            "export_source_zip" => match self.export_source_zip(arguments) {
                Ok(output) => output,
                Err(error) => ToolOutcome::error(error),
            },
            "import_file_archive" => match self.import_file_archive(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "list_snippets" => {
                ToolOutcome::text(json!({ "snippets": snippets::list(&self.paths) }).to_string())
            }
            "save_snippet" => match self.save_snippet(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "delete_snippet" => match self.delete_snippet(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "status" => {
                ToolOutcome::text(json!({ "previewBase": self.preview.as_ref().map(|preview| preview.base.clone()) }).to_string())
            }
            "preview_url" => match self.preview.as_ref() {
                Some(preview) => ToolOutcome::text(json!({ "base": preview.base }).to_string()),
                None => ToolOutcome::error("预览服务未启动".to_string()),
            },
            "refine" => match self.refine(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "save_refine_session" => match self.save_refine_session(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "get_refine_session" => match self.get_refine_session(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "get_refine_asset" => match self.get_refine_asset(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "get_refine_config" => match self.get_refine_config() {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "list_refine_sessions" => match self.list_refine_sessions(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "delete_refine_session" => match self.delete_refine_session(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "cleanup_refine_sessions" => match self.cleanup_refine_sessions(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "get_app_meta" => match self.get_app_meta(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "save_app_meta" => match self.save_app_meta(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "publish_plan" => match self.publish_plan(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "wb_attachment_get" => match self.attachment_get(arguments) {
                Ok(output) => output,
                Err(error) => ToolOutcome::error(error),
            },
            "wb_release_attachment_get" => match self.release_attachment_get(arguments) {
                Ok(output) => output,
                Err(error) => ToolOutcome::error(error),
            },
            "wb_release_attachment_reveal" => {
                match workbench::reveal_release_attachment(&self.paths, arguments) {
                    Ok(value) => ToolOutcome::text(value.to_string()),
                    Err(error) => ToolOutcome::error(error),
                }
            }
            "wb_flow_verify" => match flow_domain::direct_verify(
                self,
                arguments,
                &svcd_plugin::Cancel::default(),
            ) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "wb_flow_build" => match flow_domain::direct_build(
                self,
                arguments,
                &svcd_plugin::Cancel::default(),
            ) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "wb_flow_publish" => match flow_domain::direct_publish(
                self,
                arguments,
                &svcd_plugin::Cancel::default(),
            ) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            name if workbench::CAPABILITIES.contains(&name) => {
                if name == "wb_bind_workspace" {
                    if let Some(id) = arguments.get("project_id").and_then(Value::as_str) {
                        if let Err(error) = migrate_project_database(&self.paths, id) {
                            return ToolOutcome::error(error);
                        }
                    }
                }
                let host = PeerFlowHost {
                    peer: &self.peer,
                    preview_base: self.preview.as_ref().map(|preview| preview.base.clone()),
                    temp_dir: self.temp_dir.clone(),
                };
                match workbench::call(&self.workbench, &host, name, arguments) {
                    Ok(output) => ToolOutcome::text(output.to_string()),
                    Err(error) => ToolOutcome::error(error),
                }
            }
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }

    fn call_cancellable(
        &mut self,
        cancel: &svcd_plugin::CallCancel,
        name: &str,
        arguments: &Value,
    ) -> ToolOutcome {
        if !matches!(
            name,
            "wb_flow_verify" | "wb_flow_build" | "wb_flow_publish"
        ) {
            return self.call(name, arguments);
        }
        // 把宿主 CallCancel 镜像进领域动作的取消令牌；等待共享资源、验证子进程
        // 和构建/发布的边界检查会观察它。template.build / store.publish 的 peer
        // 调用本身不可中断，发布开始后不伪造取消结果（见 ADR-0188）。
        let token = svcd_plugin::Cancel::default();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        std::thread::scope(|scope| {
            let watcher_token = token.clone();
            let watcher_stop = stop.clone();
            let watcher = scope.spawn(move || {
                while !watcher_stop.load(std::sync::atomic::Ordering::Relaxed) {
                    if cancel.is_cancelled() {
                        watcher_token.cancel();
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            });
            let outcome = match name {
                "wb_flow_verify" => flow_domain::direct_verify(self, arguments, &token),
                "wb_flow_build" => flow_domain::direct_build(self, arguments, &token),
                _ => flow_domain::direct_publish(self, arguments, &token),
            };
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let _ = watcher.join();
            match outcome {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            }
        })
    }

    fn status(&self) -> Option<String> {
        Some("engine=svelte".to_string())
    }
}

/// 同一应用/工作区同时只允许一个发布任务；运行中再次提交返回原 task_id。
/// 任务结束后清掉，下一轮发布（如版本号已递增）仍会新建任务。
static PUBLISH_IN_FLIGHT: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

fn publish_in_flight() -> &'static Mutex<HashMap<String, String>> {
    PUBLISH_IN_FLIGHT.get_or_init(|| Mutex::new(HashMap::new()))
}

struct PublishGateGuard(String);

impl Drop for PublishGateGuard {
    fn drop(&mut self) {
        if let Ok(mut gate) = publish_in_flight().lock() {
            gate.remove(&self.0);
        }
    }
}

fn publish_gate_key(arguments: &Value) -> Result<String, String> {
    if let Some(workspace) = arguments.get("workspace").and_then(Value::as_str) {
        return Ok(format!("workspace:{workspace}"));
    }
    if let Some(id) = arguments.get("id").and_then(Value::as_str) {
        return Ok(format!("app:{id}"));
    }
    Err("publish 需要 workspace 或 id".to_string())
}

/// 把标准项目旧数据库 `webxui/<projectId>.db` 迁移到带项目名的新命名，
/// 并同步替换页面/组件源码里的 database 引用。幂等；仅标准 simple 项目生效。
fn turso_data_dir(paths: &crate::components::Paths) -> Option<std::path::PathBuf> {
    let mut candidates = Vec::new();
    if let Some(plugins) = paths.data.parent().and_then(|p| p.parent()) {
        candidates.push(plugins.join("turso").join("data"));
    }
    if let Some(parent) = paths.data.parent() {
        candidates.push(parent.join("turso").join("data"));
    }
    candidates.push(paths.data.join("turso").join("data"));
    candidates.into_iter().find(|dir| dir.is_dir())
}

fn rename_turso_database(
    paths: &crate::components::Paths,
    old: &str,
    new: &str,
) -> Result<(), String> {
    let Some(root) = turso_data_dir(paths) else {
        return Err("找不到 Turso 插件数据目录".to_string());
    };
    let source = root.join(old);
    let target = root.join(new);
    if target.is_file() {
        // 目标库已迁移完成；旧版应用可能又创建了空的旧库占位，清理占位即可。
        if source.is_file() && fs::metadata(&source).map(|meta| meta.len()).unwrap_or(1) == 0 {
            let _ = fs::remove_file(&source);
            for suffix in ["-wal", "-shm"] {
                let side = std::path::PathBuf::from(format!("{}{}", source.display(), suffix));
                if side.is_file() {
                    let _ = fs::remove_file(side);
                }
            }
        }
        return Ok(());
    }
    if !source.is_file() {
        return Ok(());
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
    }
    fs::rename(&source, &target)
        .map_err(|error| format!("重命名数据库 {old} -> {new} 失败：{error}"))?;
    for suffix in ["-wal", "-shm"] {
        let side_source = std::path::PathBuf::from(format!("{}{}", source.display(), suffix));
        let side_target = std::path::PathBuf::from(format!("{}{}", target.display(), suffix));
        if side_source.is_file() {
            let _ = fs::rename(side_source, side_target);
        }
    }
    Ok(())
}

fn migrate_project_database(
    paths: &crate::components::Paths,
    id: &str,
) -> Result<(), String> {
    let Ok(project) = crate::workbench::project_record(paths, id) else {
        return Ok(());
    };
    if project.kind != "simple" {
        return Ok(());
    }
    let meta_path = project.workspace.join(".webxui").join("project.json");
    let meta: Value = fs::read_to_string(&meta_path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(text.as_str()).ok())
        .unwrap_or_else(|| json!({}));
    let has_tables = meta
        .get("tables")
        .and_then(Value::as_array)
        .is_some_and(|tables| !tables.is_empty());
    if !has_tables {
        return Ok(());
    }
    let old_db = crate::tables::legacy_database_for(id);
    let new_db = crate::tables::project_database(&project);
    if old_db == new_db {
        return Ok(());
    }
    rename_turso_database(paths, &old_db, &new_db)?;
    crate::tables::rewrite_project_database(&project.workspace, &old_db, &new_db)?;
    Ok(())
}

impl Webui {
    /// 为一个发布后台任务构造隔离的 Webui 快照：Engine 是共享 worker 池的
    /// 廉价克隆，导出状态/缓存/临时目录各自独立，避免与主插件线程互相覆盖。
    fn publish_snapshot(&self) -> Result<(Webui, PathBuf), String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let parent = self
            .temp_dir
            .clone()
            .unwrap_or_else(|| std::env::temp_dir());
        let base = parent.join(format!("publish-task-{}-{stamp}", std::process::id()));
        Ok((
            Webui {
                workbench: self.workbench.clone(),
                paths: self.paths.clone(),
                preview: None,
                peer: self.peer.clone(),
                config_path: self.config_path.clone(),
                temp_dir: self.temp_dir.clone(),
            },
            base,
        ))
    }

    fn start_publish_task(&self, name: &str, arguments: &Value) -> Result<Value, String> {
        let key = publish_gate_key(arguments)?;
        {
            let mut gate = publish_in_flight()
                .lock()
                .map_err(|_| "发布任务表锁失效".to_string())?;
            if let Some(existing) = gate.get(&key).cloned() {
                if existing.starts_with("starting:") {
                    return Err("该应用/工作区已有发布任务正在启动".to_string());
                }
                if let Ok(view) = self.workbench.task_get(&json!({ "id": existing })) {
                    let task = view.get("task").cloned().unwrap_or(Value::Null);
                    if task.get("state").and_then(Value::as_str) == Some("running") {
                        return Ok(json!({
                            "accepted": true,
                            "task_id": existing,
                            "state": "running",
                            "task": task,
                            "deduplicated": true,
                        }));
                    }
                }
                gate.remove(&key);
            }
        }

        let (mut snapshot, base) = self.publish_snapshot()?;
        let sentinel = format!("starting:{key}");
        {
            let mut gate = publish_in_flight()
                .lock()
                .map_err(|_| "发布任务表锁失效".to_string())?;
            gate.insert(key.clone(), sentinel.clone());
        }
        let arguments = arguments.clone();
        let capability = name.to_string();
        let cleanup = base.clone();
        let gate_key = key.clone();
        // 与 flow 领域动作 `wb_flow_publish` 共用进程内资源键：旧异步发布与新
    // flow 发布同一 app/workspace 时串行，避免并发写同一发布记录（ADR-0188）。
        let resource_keys = flow_domain::publish_resource_keys(&self.paths, &arguments);
        let task = match self.workbench.spawn_task("workbench.publish", None, move |_context| {
            let _gate = PublishGateGuard(gate_key);
            let _resource_guard = flow_domain::process_resources().lock_many(&resource_keys);
            let result = flow_domain::publish_sync_with(
                &mut snapshot,
                &arguments,
                &capability,
                None,
            );
            if let Err(error) = std::fs::remove_dir_all(&cleanup) {
                log_error!(
                    "publish cleanup {}: {error}",
                    cleanup.display()
                );
            }
            result
        }) {
            Ok(task) => task,
            Err(error) => {
                if let Ok(mut gate) = publish_in_flight().lock() {
                    if gate.get(&key).map(String::as_str) == Some(sentinel.as_str()) {
                        gate.remove(&key);
                    }
                }
                let _ = std::fs::remove_dir_all(&base);
                return Err(error);
            }
        };
        let task_id = task.id.clone();
        if let Ok(mut gate) = publish_in_flight().lock() {
            if gate.get(&key).map(String::as_str) == Some(sentinel.as_str()) {
                gate.insert(key, task_id);
            }
        }
        Ok(json!({
            "accepted": true,
            "task_id": task.id,
            "state": task.state,
            "task": workbench::task_to_json(&task),
        }))
    }

    fn write_blob(&self, bytes: &[u8], name: &str, mime: &str) -> Result<ToolOutcome, String> {
        let temp = self
            .temp_dir
            .as_deref()
            .ok_or_else(|| "宿主没有临时目录环境变量 SVCD_TEMP_DIR".to_string())?;
        let mut writer = svcd_plugin::blob::BlobWriter::create_in(temp, name, mime)?;
        writer.write_all(bytes)?;
        Ok(writer.finish())
    }

    /// 预览源码默认按分页文本返回；传 blob=true 时写入宿主 blob，避免大 JSON 占 RPC 帧。
    fn preview_sources(&self, arguments: &Value) -> Result<ToolOutcome, String> {
        let blob = match arguments.get("blob") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err("svelte_preview_sources 的 blob 必须是布尔值".to_string()),
        };
        if !blob {
            let value = svelte_preview::sources(arguments, &self.paths)?;
            return Ok(ToolOutcome::text(value.to_string()));
        }
        let value = svelte_preview::bundle(arguments, &self.paths)?;
        let bytes = serde_json::to_vec(&value)
            .map_err(|error| format!("预览源码序列化失败：{error}"))?;
        self.write_blob(&bytes, "webxui-preview-sources.json", "application/json")
    }

    /// AI refine 的模型调用：不在插件里持有 API key，直接转给宿主托管的
    /// openai 系统组件（openai.chat 当前是非流式）。
    fn save_refine_session(&self, arguments: &Value) -> Result<Value, String> {
        let session = arguments
            .get("session")
            .ok_or_else(|| "save_refine_session 需要 session 对象".to_string())?;
        refine_sessions::save(&self.paths, session)
    }

    fn get_refine_session(&self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "get_refine_session 需要 id".to_string())?;
        refine_sessions::get(&self.paths, id)
    }

    fn get_refine_config(&self) -> Result<Value, String> {
        let config = refine_config::RefineConfig::load(self.config_path.as_deref())?;
        Ok(json!({
            "format": config.format,
            "maxRounds": config.max_rounds,
            "maxDurationMs": config.max_duration_ms,
            "roundIntervalMs": config.round_interval_ms,
        }))
    }

    fn get_refine_asset(&self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "get_refine_asset 需要 id".to_string())?;
        let asset = arguments
            .get("asset")
            .and_then(Value::as_str)
            .ok_or_else(|| "get_refine_asset 需要 asset".to_string())?;
        refine_sessions::get_asset(&self.paths, id, asset)
    }

    fn list_refine_sessions(&self, arguments: &Value) -> Result<Value, String> {
        let project = arguments.get("projectId").and_then(Value::as_str);
        let page = arguments.get("pageId").and_then(Value::as_str);
        Ok(json!({ "sessions": refine_sessions::list(&self.paths, project, page) }))
    }

    fn delete_refine_session(&self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "delete_refine_session 需要 id".to_string())?;
        refine_sessions::delete(&self.paths, id)?;
        Ok(json!({ "deleted": true }))
    }

    fn cleanup_refine_sessions(&self, arguments: &Value) -> Result<Value, String> {
        let days = arguments
            .get("retentionDays")
            .and_then(Value::as_u64)
            .unwrap_or(refine_sessions::RETENTION_DAYS);
        let removed = refine_sessions::cleanup(&self.paths, days)?;
        Ok(json!({ "removed": removed, "retentionDays": days.max(1) }))
    }

    fn refine(&self, arguments: &Value) -> Result<Value, String> {
        let messages = arguments
            .get("messages")
            .and_then(Value::as_array)
            .ok_or_else(|| "refine 需要 messages 数组".to_string())?;
        if messages.is_empty() {
            return Err("refine 的 messages 不能为空".to_string());
        }
        let mut chat_args = arguments
            .as_object()
            .cloned()
            .ok_or_else(|| "refine 参数必须是对象".to_string())?;
        let include_screenshot = chat_args
            .get("include_screenshot")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut screenshot_path: Option<PathBuf> = None;
        if include_screenshot {
            let project_id = chat_args
                .get("project_id")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| "refine 附带截图需要 project_id".to_string())?;
            let page = chat_args
                .get("page")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .unwrap_or("home");
            let preview_base = self
                .preview
                .as_ref()
                .map(|preview| preview.base.clone())
                .ok_or_else(|| "预览服务没有启动，无法截取当前页面".to_string())?;
            let width = chat_args
                .get("width")
                .and_then(Value::as_u64)
                .unwrap_or(1280)
                .clamp(320, 3840) as u32;
            let height = chat_args
                .get("height")
                .and_then(Value::as_u64)
                .unwrap_or(900)
                .clamp(200, 4320) as u32;
            let route = format!(
                "#/{}",
                page.trim_start_matches('#').trim_start_matches('/')
            );
            let url = format!(
                "{}/svelte/{}/{}",
                preview_base.trim_end_matches('/'),
                project_id,
                route
            );
            let host = PeerFlowHost {
                peer: &self.peer,
                preview_base: Some(preview_base),
                temp_dir: self.temp_dir.clone(),
            };
            let bytes = workbench::FlowHost::capture_url_screenshot(&host, &url, width, height)
                .map_err(|error| format!("截取当前页面失败：{error}"))?
                .ok_or_else(|| "截图提供方（桌面 WebView2 / Obscura）没有返回图片".to_string())?;
            let temp = self
                .temp_dir
                .as_deref()
                .ok_or_else(|| "宿主没有临时目录环境变量 SVCD_TEMP_DIR".to_string())?;
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default();
            let path = temp.join(format!("webxui-refine-{project_id}-{stamp}.png"));
            std::fs::write(&path, &bytes)
                .map_err(|error| format!("保存 refine 截图失败：{error}"))?;
            attach_refine_screenshot(&mut chat_args, &path, &bytes)?;
            screenshot_path = Some(path);
        }
        for key in [
            "project_id",
            "page",
            "include_screenshot",
            "width",
            "height",
        ] {
            chat_args.remove(key);
        }
        let result = self
            .peer
            .call("openai", "chat", Value::Object(chat_args))
            .map_err(openai_error);
        if let Some(path) = screenshot_path {
            let _ = std::fs::remove_file(&path);
        }
        result
    }

    /// 可选：返回当前页面的 PNG 截图 data URL，供编辑器预览/附件使用。
    fn svelte_page_screenshot(&self, arguments: &Value) -> Result<Value, String> {
        let project_id = arguments
            .get("project_id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "svelte_page_screenshot 需要 project_id".to_string())?;
        let page = arguments
            .get("page")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("home");
        let preview_base = self
            .preview
            .as_ref()
            .map(|preview| preview.base.clone())
            .ok_or_else(|| "预览服务没有启动，无法截取当前页面".to_string())?;
        let width = arguments
            .get("width")
            .and_then(Value::as_u64)
            .unwrap_or(1280)
            .clamp(320, 3840) as u32;
        let height = arguments
            .get("height")
            .and_then(Value::as_u64)
            .unwrap_or(900)
            .clamp(200, 4320) as u32;
        let route = format!(
            "#/{}",
            page.trim_start_matches('#').trim_start_matches('/')
        );
        let url = format!(
            "{}/svelte/{}/{}",
            preview_base.trim_end_matches('/'),
            project_id,
            route
        );
        let host = PeerFlowHost {
            peer: &self.peer,
            preview_base: Some(preview_base.clone()),
            temp_dir: self.temp_dir.clone(),
        };
        let bytes = workbench::FlowHost::capture_url_screenshot(&host, &url, width, height)
            .map_err(|error| format!("截取当前页面失败：{error}"))?
            .ok_or_else(|| "截图提供方（桌面 WebView2 / Obscura）没有返回图片".to_string())?;
        let data_url = format!(
            "data:image/png;base64,{}",
            crate::refine_sessions::encode_base64(&bytes)
        );
        Ok(json!({
            "ok": true,
            "page": page,
            "width": width,
            "height": height,
            "mime": "image/png",
            "previewUrl": url,
            "dataUrl": data_url,
            "bytes": bytes.len(),
        }))
    }

    /// `render` takes either a packaged page name or an inline snapshot; an
    /// explicit `title` wins over the snapshot's `dataModel.title`.


    /// Import a `.zip` component package. It is compiled first; only a package

    /// Compile one imported component for the browser. `runtimeBase` is the
    /// editor's `editor/rt/` URL; the modules import their Svelte runtime from


    /// 把一个已安装 Svelte UI Pack 的组件目录安装进项目 `webxui/components/<Name>/`；

    fn ui_pack_index(&mut self) -> Result<Value, String> {
        let plugin_dir = std::env::var_os("SVCD_PLUGIN_DIR")
            .map(std::path::PathBuf::from)
            .ok_or_else(|| "宿主没有提供插件目录（SVCD_PLUGIN_DIR）".to_string())?;
        let plugins_root = plugin_dir
            .parent()
            .ok_or_else(|| "插件目录缺少父目录".to_string())?;
        Ok(svelte_ui_packs::index(plugins_root))
    }

    /// 把一个已安装 Svelte UI Pack 的组件目录安装进项目 `webxui/components/<Name>/`；
    /// 编译/预览由项目自己的 Vite 构建完成。
    fn ui_pack_install(&self, arguments: &Value) -> Result<Value, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        let field = |key: &str| -> Result<String, String> {
            object
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .ok_or_else(|| format!("ui_pack_install 需要 {key}"))
        };
        let project_id = field("project_id")?;
        let pack_id = field("pack_id")?;
        let pack_version = field("pack_version")?;
        let component = field("component")?;
        let plugin_id = object.get("pluginId").and_then(Value::as_str);
        let plugin_dir = std::env::var_os("SVCD_PLUGIN_DIR")
            .map(std::path::PathBuf::from)
            .ok_or_else(|| "宿主没有提供插件目录（SVCD_PLUGIN_DIR）".to_string())?;
        let plugins_root = plugin_dir
            .parent()
            .ok_or_else(|| "插件目录缺少父目录".to_string())?;
        let pack = svelte_ui_packs::resolve_pack(plugins_root, plugin_id, &pack_id, &pack_version)?;
        let workspace = crate::workbench::project_workspace(&self.paths, &project_id)?;
        svelte_ui_packs::install_component(&pack, &workspace, &component)
    }

    /// Public preview URL for a saved page. The preview server listens on all
    /// interfaces by default (LAN requests require the host login session);
    /// `WEBXUI_PREVIEW_BIND` can restrict or override the address.
    fn preview_url(&self, arguments: &Value) -> Result<Value, String> {
        let preview = self
            .preview
            .as_ref()
            .ok_or_else(|| "预览服务没有启动：检查端口占用或 WEBXUI_PREVIEW_BIND".to_string())?;
        let url = match arguments.get("name").and_then(Value::as_str) {
            Some(name) => format!("{}/p/{}", preview.base, name),
            None => preview.base.clone(),
        };
        Ok(json!({ "base": preview.base, "url": url }))
    }

    fn get_file(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "get_file 需要 id".to_string())?;
        migrate_project_database(&self.paths, id)?;
        files::get(&self.paths, id)
    }

    fn save_project_meta(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "save_project_meta 需要 id".to_string())?;
        tables::save_project_meta(&self.paths, id, arguments)
    }

    fn plan_table_change(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "plan_table_change 需要 id".to_string())?;
        let tables = arguments
            .get("tables")
            .ok_or_else(|| "plan_table_change 需要 tables 数组".to_string())?;
        tables::plan_change(&self.paths, id, tables)
    }

    fn save_tables(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "save_tables 需要 id".to_string())?;
        let tables = arguments
            .get("tables")
            .ok_or_else(|| "save_tables 需要 tables 数组".to_string())?;
        let expected = arguments.get("expectedRevision").and_then(Value::as_u64);
        let confirm = arguments.get("confirmBreaking").and_then(Value::as_bool) == Some(true);
        tables::save_tables(&self.paths, id, tables, expected, confirm)
    }

    fn plan_copy_table(&mut self, arguments: &Value) -> Result<Value, String> {
        let target = arguments
            .get("targetProjectId")
            .and_then(Value::as_str)
            .ok_or_else(|| "plan_copy_table 需要 targetProjectId".to_string())?;
        let source = arguments
            .get("sourceProjectId")
            .and_then(Value::as_str)
            .ok_or_else(|| "plan_copy_table 需要 sourceProjectId".to_string())?;
        let table_id = arguments
            .get("tableId")
            .and_then(Value::as_str)
            .ok_or_else(|| "plan_copy_table 需要 tableId".to_string())?;
        let name = arguments.get("name").and_then(Value::as_str);
        tables::plan_copy_table(&self.paths, target, source, table_id, name)
    }

    fn list_public_tables(&mut self, arguments: &Value) -> Result<Value, String> {
        let exclude = arguments.get("exclude").and_then(Value::as_str);
        tables::list_public_tables(&self.paths, exclude)
    }

    fn save_file(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "save_file 需要 id".to_string())?;
        let name = arguments.get("name").and_then(Value::as_str);
        let pages = arguments
            .get("pages")
            .and_then(Value::as_array)
            .ok_or_else(|| "save_file 需要 pages 数组".to_string())?;
        let checkpoint = arguments.get("checkpoint").and_then(Value::as_bool) == Some(true);
        let label = arguments.get("label").and_then(Value::as_str).unwrap_or("");
        let expected = arguments.get("expectedRevision").and_then(Value::as_u64);
        let tokens = arguments.get("tokens");
        files::save_with_tokens(
            &self.paths,
            id,
            name,
            pages,
            tokens,
            if checkpoint { Some(label) } else { None },
            expected,
        )
    }

    fn create_file(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "create_file 需要 id".to_string())?;
        let name = arguments.get("name").and_then(Value::as_str);
        files::create(&self.paths, id, name, arguments.get("page"))
    }

    fn duplicate_file(&mut self, arguments: &Value) -> Result<Value, String> {
        let from = arguments
            .get("from")
            .and_then(Value::as_str)
            .ok_or_else(|| "duplicate_file 需要 from".to_string())?;
        let to = arguments
            .get("to")
            .and_then(Value::as_str)
            .ok_or_else(|| "duplicate_file 需要 to".to_string())?;
        let name = arguments.get("name").and_then(Value::as_str);
        files::duplicate(&self.paths, from, to, name)
    }

    /// Import an exported `.wxui` document. The editor parses the JSON and
    /// sends the object, so a malformed file fails before it reaches disk.
    fn import_file(&mut self, arguments: &Value) -> Result<Value, String> {
        let document = arguments
            .get("document")
            .filter(|value| value.is_object())
            .ok_or_else(|| "import_file 需要 document 对象".to_string())?;
        let id = arguments.get("id").and_then(Value::as_str);
        if document.get("format").and_then(Value::as_str) == Some(crate::project_bundle::FORMAT) {
            return crate::project_bundle::import_bundle(&self.paths, document);
        }
        files::import_document(&self.paths, document, id)
    }

    fn delete_file(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "delete_file 需要 id".to_string())?;
        files::delete(&self.paths, id)?;
        Ok(json!({ "id": id, "deleted": true }))
    }

    fn save_version(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "save_version 需要 id".to_string())?;
        let label = arguments.get("label").and_then(Value::as_str);
        let page = arguments.get("page").and_then(Value::as_str);
        files::save_version(&self.paths, id, label, page)
    }

    fn list_versions(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "list_versions 需要 id".to_string())?;
        let page = arguments.get("page").and_then(Value::as_str);
        Ok(json!({ "versions": files::list_versions(&self.paths, id, page)? }))
    }

    fn restore_version(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "restore_version 需要 id".to_string())?;
        let version = arguments
            .get("version")
            .and_then(Value::as_u64)
            .ok_or_else(|| "restore_version 需要 version".to_string())?;
        let page = arguments.get("page").and_then(Value::as_str);
        files::restore_version(&self.paths, id, version, page)
    }

    fn delete_version(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "delete_version 需要 id".to_string())?;
        let version = arguments
            .get("version")
            .and_then(Value::as_u64)
            .ok_or_else(|| "delete_version 需要 version".to_string())?;
        files::delete_version(&self.paths, id, version)
    }

    fn list_assets(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("fileId")
            .and_then(Value::as_str)
            .ok_or_else(|| "list_assets 需要 fileId".to_string())?;
        assets::list(&self.paths, id)
    }

    /// 预览页同源加载资源：读成 blob 交给宿主 /api/v1/blobs，不暴露数据目录。
    fn attachment_get(&mut self, arguments: &Value) -> Result<ToolOutcome, String> {
        let (path, mime, name) = workbench::attachment_file(&self.paths, arguments)?;
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("读取附件 {} 失败：{error}", path.display()))?;
        self.write_blob(&bytes, &name, &mime)
    }

    fn release_attachment_get(&mut self, arguments: &Value) -> Result<ToolOutcome, String> {
        let (path, name) = workbench::release_attachment_file(&self.paths, arguments)?;
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("读取发布附件 {} 失败：{error}", path.display()))?;
        self.write_blob(&bytes, &name, "application/octet-stream")
    }

    fn get_asset(&mut self, arguments: &Value) -> Result<ToolOutcome, String> {
        let id = arguments
            .get("fileId")
            .and_then(Value::as_str)
            .ok_or_else(|| "get_asset 需要 fileId".to_string())?;
        let stored = arguments
            .get("stored")
            .and_then(Value::as_str)
            .ok_or_else(|| "get_asset 需要 stored".to_string())?;
        crate::files::get(&self.paths, id)?;
        let path = assets::asset_path(&self.paths, id, stored)
            .ok_or_else(|| format!("非法资源名：{stored}"))?;
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("读取资源 {} 失败：{error}", path.display()))?;
        let mime = assets::mime_for_name(stored).unwrap_or("application/octet-stream");
        self.write_blob(&bytes, stored, mime)
    }

    /// 二进制资源走宿主传输面：编辑器先 uploadBlob，再把 $blob 交给这里。
    fn upload_asset(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("fileId")
            .and_then(Value::as_str)
            .ok_or_else(|| "upload_asset 需要 fileId".to_string())?;
        let blob = svcd_plugin::blob::blob_argument(arguments, "blob")?
            .ok_or_else(|| "upload_asset 需要 blob（先 uploadBlob，再传 blobArg）".to_string())?;
        let name = arguments.get("name").and_then(Value::as_str);
        let mime = arguments.get("mime").and_then(Value::as_str);
        let asset = assets::upload(&self.paths, id, &blob, name, mime)?;
        Ok(json!({ "asset": asset }))
    }

    fn delete_asset(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("fileId")
            .and_then(Value::as_str)
            .ok_or_else(|| "delete_asset 需要 fileId".to_string())?;
        let stored = arguments
            .get("stored")
            .and_then(Value::as_str)
            .ok_or_else(|| "delete_asset 需要 stored".to_string())?;
        assets::delete(&self.paths, id, stored)
    }

    /// Export document.json + referenced assets as a zip the browser downloads.
    fn export_source_zip(&mut self, arguments: &Value) -> Result<ToolOutcome, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "export_source_zip 需要 id".to_string())?;
        let project = crate::workbench::project_record(&self.paths, id)
            .map_err(|_| format!("项目不存在：{id}"))?;
        let (name, zip) = crate::project_bundle::export_source_zip(&project)?;
        let temp = self
            .temp_dir
            .as_deref()
            .ok_or_else(|| "宿主没有临时目录环境变量 SVCD_TEMP_DIR".to_string())?;
        let mut writer = svcd_plugin::blob::BlobWriter::create_in(temp, &name, "application/zip")?;
        writer
            .write_all(&zip)
            .map_err(|error| format!("写源码归档失败：{error}"))?;
        Ok(writer.finish())
    }

    fn export_file_archive(&mut self, arguments: &Value) -> Result<ToolOutcome, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "export_file_archive 需要 id".to_string())?;
        let (name, zip) = file_archive(&self.paths, id)?;
        let temp = std::env::var_os("SVCD_TEMP_DIR")
            .map(PathBuf::from)
            .ok_or_else(|| "没有 SVCD_TEMP_DIR：归档导出只能在宿主里运行".to_string())?;
        let mut writer = svcd_plugin::blob::BlobWriter::create_in(&temp, &name, "application/zip")?;
        writer
            .write_all(&zip)
            .map_err(|error| format!("写归档失败: {error}"))?;
        Ok(writer.finish())
    }

    fn import_file_archive(&mut self, arguments: &Value) -> Result<Value, String> {
        let blob = svcd_plugin::blob::blob_argument(arguments, "archive")?
            .ok_or_else(|| "import_file_archive 需要 archive（$blob）".to_string())?;
        if blob.size > 128 * 1024 * 1024 {
            return Err("归档超过 128 MiB".to_string());
        }
        let source = blob.open()?;
        let mut archive =
            zip::ZipArchive::new(source).map_err(|error| format!("不是有效 zip: {error}"))?;
        let mut document: Option<Value> = None;
        let mut imported_assets: Vec<(String, Vec<u8>)> = Vec::new();
        let mut total: u64 = 0;
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|error| format!("读取 zip 条目失败: {error}"))?;
            if entry.is_dir() {
                continue;
            }
            let Some(path) = entry.enclosed_name().map(|path| path.to_path_buf()) else {
                return Err("归档里有越界路径".to_string());
            };
            let name = path.to_string_lossy().replace('\\', "/");
            if name == "document.json" {
                if entry.size() > 4 * 1024 * 1024 {
                    return Err("document.json 超过 4 MiB".to_string());
                }
                let mut text = String::new();
                entry
                    .read_to_string(&mut text)
                    .map_err(|error| format!("读取 document.json 失败: {error}"))?;
                document = Some(
                    serde_json::from_str(&text)
                        .map_err(|error| format!("document.json 不是 JSON: {error}"))?,
                );
                continue;
            }
            let Some(stored) = name.strip_prefix("assets/") else {
                continue;
            };
            if !assets::valid_stored(stored) {
                return Err(format!("归档资源名不合法: {stored}"));
            }
            if entry.size() > assets::MAX_ASSET_BYTES {
                return Err(format!("资源 {stored} 超过 8 MiB"));
            }
            total = total.saturating_add(entry.size());
            if total > assets::MAX_TOTAL_BYTES {
                return Err("归档资源总量超过 64 MiB".to_string());
            }
            let mut bytes = Vec::with_capacity(entry.size() as usize);
            entry
                .read_to_end(&mut bytes)
                .map_err(|error| format!("读取资源 {stored} 失败: {error}"))?;
            imported_assets.push((stored.to_string(), bytes));
        }
        let document = document.ok_or_else(|| "归档缺 document.json".to_string())?;
        let hint = arguments.get("id").and_then(Value::as_str);
        files::import_archive(&self.paths, &document, hint, &imported_assets)
    }

    // ---------- 应用元数据与发布 ----------

    /// 应用元数据：项目里已保存的值（未保存的地方用项目 id/name 补齐缺省）。
    fn get_app_meta(&self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "get_app_meta 需要 id".to_string())?;
        let file = files::get(&self.paths, id)?;
        let raw = file.get("app").cloned().unwrap_or_else(|| json!({}));
        let (app, _errors) = publish::normalize_meta(&file, &raw);
        Ok(json!({ "app": app, "id": file.get("id"), "name": file.get("name") }))
    }

    /// 保存应用元数据；只动 current.json 的 app 字段，页面与 revision 不动。
    fn save_app_meta(&self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "save_app_meta 需要 id".to_string())?;
        let file = files::get(&self.paths, id)?;
        let raw = arguments.get("app").cloned().unwrap_or_else(|| json!({}));
        let (app, errors) = publish::normalize_meta(&file, &raw);
        if !errors.is_empty() {
            return Err(errors.join("；"));
        }
        let saved = files::save_app(&self.paths, id, &app)?;
        Ok(json!({ "app": app, "file": saved }))
    }

    /// 发布前检查：页面动作 -> 依赖闭包、平台交集、缺项列表。带 target 时
    /// 再向 store 解析目标、已有版本与下一版本，供发布对话框展示。
    fn publish_plan(&self, arguments: &Value) -> Result<Value, String> {
        if let Some(workspace) = arguments.get("workspace").and_then(Value::as_str) {
            if let Some(planned) = standard_publish_plan_for_workspace(
                &self.paths,
                arguments,
                Path::new(workspace),
            )? {
                return Ok(self.attach_target_publish_plan(
                    planned,
                    arguments.get("target"),
                ));
            }
            return self.publish_workspace_plan(arguments, workspace);
        }
        let id = arguments
            .get("id")
            .or_else(|| arguments.get("project_id"))
            .and_then(Value::as_str)
            .ok_or_else(|| "publish_plan 需要 id 或 workspace".to_string())?;
        let file = files::get(&self.paths, id)?;
        let raw = arguments
            .get("app")
            .cloned()
            .or_else(|| file.get("app").cloned())
            .unwrap_or_else(|| json!({}));
        if crate::workbench::project_record(&self.paths, id).is_ok() {
            return Ok(self.attach_target_publish_plan(
                standard_project_plan(&file, &raw),
                arguments.get("target"),
            ));
        }
        let descriptors = self.descriptors_for(arguments)?;
        let mut planned = publish::plan(&file, &raw, &descriptors);
        if let Some(target) = arguments.get("target") {
            if planned.get("ok").and_then(Value::as_bool) == Some(true) {
                let app = planned.get("app").cloned().unwrap_or_else(|| json!({}));
                match self.store_publish_plan(&app, target) {
                    Ok(publish_plan) => {
                        planned["publish"] = publish_plan;
                    }
                    Err(error) => {
                        planned["ok"] = json!(false);
                        if let Some(errors) = planned.get_mut("errors").and_then(Value::as_array_mut) {
                            errors.push(json!(format!("发布目标检查失败：{error}")));
                        } else {
                            planned["errors"] = json!([format!("发布目标检查失败：{error}")]);
                        }
                    }
                }
            }
        }
        Ok(planned)
    }

    fn attach_target_publish_plan(&self, mut planned: Value, target: Option<&Value>) -> Value {
        if let Some(target) = target {
            if planned.get("ok").and_then(Value::as_bool) == Some(true) {
                let app = planned.get("app").cloned().unwrap_or_else(|| json!({}));
                match self.store_publish_plan(&app, target) {
                    Ok(publish_plan) => planned["publish"] = publish_plan,
                    Err(error) => {
                        planned["ok"] = json!(false);
                        let message = format!("发布目标检查失败：{error}");
                        if let Some(errors) = planned.get_mut("errors").and_then(Value::as_array_mut) {
                            errors.push(json!(message));
                        } else {
                            planned["errors"] = json!([message]);
                        }
                    }
                }
            }
        }
        planned
    }

    /// 统一发布计划：`workspace` 走工作区装配，`id` 走 WebXUI 项目；两条路
    /// 都只在这里算依赖闭包/版本计划，UI 与直接接口使用同一入口。
    fn publish_workspace_plan(&self, arguments: &Value, workspace: &str) -> Result<Value, String> {
        let root = PathBuf::from(workspace);
        if !root.is_absolute() {
            return Err("workspace 必须是绝对路径".to_string());
        }
        let ws = workspace_publish::read_workspace(&root)?;
        let platform = arguments
            .get("platform")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| ws.platforms.first().cloned())
            .ok_or_else(|| "publish_plan 需要 platform（应用 platforms 为空时）".to_string())?;
        let host = PeerHostSource {
            peer: self.peer.clone(),
        };
        let assembly = workspace_publish::assemble(&ws, &host, &platform)?;
        let mut planned = assembly.planned;
        if let Some(target) = arguments.get("target") {
            if planned.get("ok").and_then(Value::as_bool) == Some(true) {
                let app = planned.get("app").cloned().unwrap_or_else(|| json!({}));
                match self.store_publish_plan(&app, target) {
                    Ok(publish_plan) => planned["publish"] = publish_plan,
                    Err(error) => {
                        planned["ok"] = json!(false);
                        let message = format!("发布目标检查失败：{error}");
                        if let Some(errors) = planned.get_mut("errors").and_then(Value::as_array_mut) {
                            errors.push(json!(message));
                        } else {
                            planned["errors"] = json!([message]);
                        }
                    }
                }
            }
        }
        Ok(planned)
    }

    /// 统一发布入口（UI 与直接接口同一能力）：有 `workspace` 走工作区发布，
    /// 有 `id` 走 WebXUI 项目发布；装配/依赖/flow 定义/构建/store 都在服务端。
    fn publish_unified(&mut self, arguments: &Value) -> Result<Value, String> {
        if arguments.get("workspace").and_then(Value::as_str).is_some() {
            self.publish_workspace(arguments)
        } else {
            self.publish_app(arguments)
        }
    }

    fn store_publish_plan(&self, app: &Value, target: &Value) -> Result<Value, String> {
        let app_id = app
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "应用缺少 id".to_string())?;
        let version = app
            .get("version")
            .and_then(Value::as_str)
            .ok_or_else(|| "应用缺少版本".to_string())?;
        let mut args = json!({"appId": app_id, "version": version});
        if !target.is_null() {
            args["target"] = target.clone();
        }
        peer_json(
            self.peer
                .call_with_budget("store", "publish_plan", args, Duration::from_secs(60))
                .map_err(store_error)?,
        )
    }

    /// 发布闭环：store 解析下一版本 -> 更新应用元数据 -> 导出工程 ->
    /// template core 构建未签名包（本地发布逐平台 stage）-> store 发布/签名。
    fn publish_app(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "publish_app 需要 id".to_string())?;
        migrate_project_database(&self.paths, id)?;
        let file = files::get(&self.paths, id)?;
        let raw = arguments
            .get("app")
            .cloned()
            .or_else(|| file.get("app").cloned())
            .unwrap_or_else(|| json!({}));
        let (old_app, errors) = publish::normalize_meta(&file, &raw);
        if !errors.is_empty() {
            return Err(format!("应用元数据不完整：{}", errors.join("；")));
        }
        let previous_app = file
            .get("app")
            .cloned()
            .unwrap_or_else(|| old_app.clone());
        let target = arguments
            .get("target")
            .cloned()
            .ok_or_else(|| "publish_app 需要 target（本地目录 / GitHub / Gitee）".to_string())?;
        let planned = self.store_publish_plan(&old_app, &target)?;
        let next_version = planned
            .get("nextVersion")
            .and_then(Value::as_str)
            .ok_or_else(|| "store 发布计划没有返回 nextVersion".to_string())?
            .to_string();
        let target_plan = planned.get("target").cloned().unwrap_or(target.clone());
        let target_kind = target_plan
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("local")
            .to_string();
        let frontend_preference = match arguments.get("frontend").and_then(Value::as_str).unwrap_or("auto") {
            "auto" => "auto",
            "quickjs" => "quickjs",
            "vite" => "vite",
            other => return Err(format!("frontend 必须是 auto、quickjs 或 vite，收到：{other}")),
        };
        let mut app = old_app.clone();
        app["version"] = json!(next_version);
        let mut effective = arguments.clone();
        if let Ok(project) = crate::workbench::project_record(&self.paths, id) {
            if effective.get("packaging").and_then(Value::as_str) != Some("standard") {
                effective["packaging"] = json!("standard");
                effective["projectDir"] = json!(project.workspace.to_string_lossy());
            }
            if effective.get("platform").and_then(Value::as_str).is_none() {
                let platform = app
                    .get("platforms")
                    .and_then(Value::as_array)
                    .and_then(|rows| rows.iter().filter_map(Value::as_str).next())
                    .map(str::to_string)
                    .or_else(publish_platform_host)
                    .unwrap_or_else(|| "x86_64-pc-windows-msvc".to_string());
                effective["platform"] = json!(platform);
            }
        }
        let arguments = &effective;

        let temp = temp_dir()?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0);
        let export_root = temp.join(format!("publish-{id}-{stamp}"));
        std::fs::create_dir_all(&export_root)
            .map_err(|error| format!("创建 {} 失败：{error}", export_root.display()))?;
        let mut frontend_mode: Option<String> = None;
        let result = (|| -> Result<Value, String> {
            let packaging = arguments
                .get("packaging")
                .and_then(Value::as_str)
                .unwrap_or("composite");
            let standard = packaging == "standard";
            let standard_project_dir = if standard {
                arguments
                    .get("projectDir")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            } else {
                None
            };
            let mut _standard_guard: Option<crate::standard_project::BuildGuard> = None;
            let (project_dir, platforms): (String, Vec<String>) =
                if let Some(dir) = standard_project_dir {
                    let project_root = PathBuf::from(dir);
                    let mut guard = crate::standard_project::prepare_build(&project_root, &app)?;
                    let platform = arguments
                        .get("platform")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| {
                            app.get("platforms")
                                .and_then(Value::as_array)
                                .and_then(|items| items.iter().filter_map(Value::as_str).next())
                                .map(str::to_string)
                        })
                        .or_else(publish_platform_host)
                        .unwrap_or_else(|| "x86_64-pc-windows-msvc".to_string());
                    _standard_guard = Some(guard);
                    (project_root.to_string_lossy().to_string(), vec![platform])
                } else {
                    return Err("发布需要 projectDir（标准 Svelte 工程）；旧文件项目不再支持发布".to_string());
                };
            if platforms.is_empty() {
                return Err("没有可发布的平台".to_string());
            }
            let mode = arguments
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or("thin");
            // 标准 app 工程没有可嵌入的依赖组件；template/plugin-tools 明确拒绝
            // 标准工程的 fat bundle。标准 spk 本身已是完整包，fat 对它是无操作。
            let fat = bundle_fat(packaging, mode);

            let mut build_args = json!({
                "dir": project_dir.as_str(),
                "verify": true,
                "fat": fat,
                "frontend": frontend_preference,
            });
            let local = target_kind == "local";
            let mut artifacts = Vec::new();
            if local {
                for platform in &platforms {
                    let stage = export_root.join(format!("stage-{platform}"));
                    let mut args = build_args.clone();
                    args["platform"] = json!(platform);
                    args["stage"] = json!(stage.to_string_lossy());
                    let built = peer_json(
                        self.peer
                            .call_with_budget("template", "build", args, Duration::from_secs(300))
                            .map_err(template_error)?,
                    )?;
                    frontend_mode = Some(template_frontend(&built)?);
                    let packages = built
                        .get("packages")
                        .and_then(Value::as_array)
                        .ok_or_else(|| "template build 没有返回 packages".to_string())?;
                    let package = packages
                        .iter()
                        .find(|package| package.get("platform").and_then(Value::as_str) == Some(platform.as_str()))
                        .or_else(|| packages.first())
                        .ok_or_else(|| format!("template build 没有为 {platform} 产出包"))?;
                    let stage = package
                        .get("stage")
                        .and_then(Value::as_str)
                        .ok_or_else(|| format!("template build 没有返回 {platform} 的 stage"))?
                        .to_string();
                    artifacts.push(json!({
                        "platform": platform,
                        "stage": stage,
                        "fat": fat,
                    }));
                }
            } else {
                // Remote commits source only; build one package to catch a
                // broken project before handing it to CI.
                let host = publish_platform_host().unwrap_or_else(|| platforms[0].clone());
                let platform = if platforms.iter().any(|value| value == &host) {
                    host
                } else {
                    platforms[0].clone()
                };
                build_args["platform"] = json!(platform);
                let built = peer_json(
                    self.peer
                        .call_with_budget("template", "build", build_args, Duration::from_secs(300))
                        .map_err(template_error)?,
                )?;
                frontend_mode = Some(template_frontend(&built)?);
                if built
                    .get("packages")
                    .and_then(Value::as_array)
                    .map(|packages| packages.is_empty())
                    .unwrap_or(true)
                {
                    return Err("template build 没有产出任何包".to_string());
                }
            }

            let mut publish_args = json!({
                "appId": app.get("id"),
                "version": next_version,
                "projectDir": project_dir.as_str(),
                "target": target,
            });
            if local {
                publish_args["artifacts"] = Value::Array(artifacts);
            }
            if let Some(readme) = arguments.get("readme") {
                publish_args["readme"] = readme.clone();
            }
            if let Some(notes) = arguments.get("notes") {
                publish_args["notes"] = notes.clone();
            }
            // Persist the next version before handing the package to store, so
            // the exported manifest and saved metadata agree. A failed publish
            // restores the previous metadata instead of leaving a half state.
            files::save_app(&self.paths, id, &app)?;
            let published_raw = match self.peer.call_with_budget(
                "store",
                "publish",
                publish_args,
                Duration::from_secs(600),
            ) {
                Ok(value) => value,
                Err(error) => {
                    let _ = files::save_app(&self.paths, id, &previous_app);
                    return Err(store_error(error));
                }
            };
            let published = match peer_json(published_raw) {
                Ok(value) => value,
                Err(error) => {
                    let _ = files::save_app(&self.paths, id, &previous_app);
                    return Err(error);
                }
            };
            Ok(json!({
                "ok": true,
                "appId": app.get("id"),
                "version": next_version,
                "target": published.get("target").cloned().unwrap_or(target_plan),
                "result": published,
                "plan": planned,
            }))
        })();
        let _ = std::fs::remove_dir_all(&export_root);
        let mut value = result?;
        if let Some(object) = value.as_object_mut() {
            object.insert(
                "frontend".to_string(),
                json!(frontend_mode.unwrap_or_else(|| frontend_preference.to_string())),
            );
        }
        Ok(value)
    }

    /// 工作区发布（S3 前置 spike）：服务端装配 descriptors/flowDefinitions/
    /// 组件包，然后复用现有 `publish_app` 引擎完成构建、store 签名发布。
    ///
    /// 工作区布局与装配逻辑在 `workspace_publish`；这里只做宿主适配（经插件桥
    /// 调 `svcd.flow_descriptors`/`flow_targets`/`flow_def`、`template.build`）、
    /// 临时物化项目文件与发布元数据落盘。同步执行；异步 job/本地安装/回滚
    /// 重装按 ADR 留给主线接线。
    fn publish_workspace(&mut self, arguments: &Value) -> Result<Value, String> {
        let workspace = arguments
            .get("workspace")
            .and_then(Value::as_str)
            .ok_or_else(|| "publish_workspace 需要 workspace（绝对路径）".to_string())?;
        let root = PathBuf::from(workspace);
        let target = arguments
            .get("target")
            .cloned()
            .ok_or_else(|| "publish_workspace 需要 target（本地目录 / GitHub / Gitee）".to_string())?;
        let mode = arguments
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("thin")
            .to_string();
        if let Some(project) = crate::workbench::project_for_publish_workspace(
            &self.paths,
            arguments.get("project_id").and_then(Value::as_str),
            &root,
        ) {
                let project_id = project.id.as_str();
                    // 项目主工作区是发布历史/pending 的事实源；串行开发传入的
                    // shared worktree 只作为本次构建的源码快照，不能把 release
                    // 写到 worktree 里导致 wb_releases_list 看不到。
                    let release_root = project.workspace.clone();
                    let file = files::get(&self.paths, project_id)?;
                    let app = arguments
                        .get("app")
                        .cloned()
                        .or_else(|| file.get("app").cloned())
                        .unwrap_or_else(|| json!({}));
                    let platform = arguments
                        .get("platform")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(publish_platform_host)
                        .unwrap_or_else(|| "x86_64-pc-windows-msvc".to_string());
                    let packaging = arguments
                        .get("packaging")
                        .and_then(Value::as_str)
                        .unwrap_or("standard");
                    if packaging == "composite" {
                        return Err("复杂项目当前使用标准 Svelte 工程打包，不能切回旧 composite 装配".to_string());
                    }
                    let pending_source = if let Some(pending_id) = arguments
                        .get("pending_id")
                        .and_then(Value::as_str)
                        .filter(|value| !value.trim().is_empty())
                    {
                        let source_dir = temp_dir()?.join(format!(
                            "pending-source-{}-{}",
                            std::process::id(),
                            workspace_publish::now_ms()
                        ));
                        Some(workbench::materialize_pending_source(
                            &project,
                            pending_id,
                            &source_dir,
                        )?)
                    } else {
                        None
                    };
                    let project_dir = pending_source
                        .as_ref()
                        .map(|source| source.workspace().to_path_buf())
                        .unwrap_or_else(|| root.clone());
                    let mut publish_arguments = json!({
                        "id": project_id,
                        "mode": mode,
                        "target": target,
                        "packaging": "standard",
                        "app": app,
                        "platform": platform,
                        "projectDir": project_dir.to_string_lossy(),
                    });
                    if let Some(frontend) = arguments.get("frontend") {
                        publish_arguments["frontend"] = frontend.clone();
                    }
                    let value = self.publish_app(&publish_arguments)?;
                    let version = value
                        .get("version")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "发布结果缺少 version".to_string())?;
                    let previous_release =
                        workspace_publish::previous_release(&release_root, version)?
                        .and_then(|release| release.get("version").cloned())
                        .unwrap_or(Value::Null);
                    let git_head = pending_source
                        .as_ref()
                        .map(|source| source.commit().to_string())
                        .or_else(|| git_head(&root));
                    let released_at = workspace_publish::now_ms();
                    let metadata = json!({
                        "appId": value.get("appId"),
                        "version": version,
                        "previous_release": previous_release,
                        "releasedAt": released_at,
                        "gitHead": git_head,
                        "sourceRevision": git_head,
                        "publishedAtMs": released_at,
                        "mode": mode,
                        "platform": platform,
                        "packaging": "standard",
                        "pluginDependencies": [],
                        "flowDependencies": [],
                        "target": value.get("target"),
                        "components": [],
                        "flows": [],
                        "attachments": workbench::release_attachments(&value),
                        "result": value.get("result"),
                    });
                    let release_path =
                        workspace_publish::write_release_metadata(&release_root, &metadata)?;
                    let completed_tickets = workbench::attach_completed_tickets(
                        &self.workbench,
                        &release_root,
                        &release_path,
                    )
                    .unwrap_or(Value::Null);
                    let mut output = value;
                    if let Some(object) = output.as_object_mut() {
                        object.insert(
                            "workspace".to_string(),
                            json!(root.to_string_lossy()),
                        );
                        object.insert(
                            "releaseWorkspace".to_string(),
                            json!(release_root.to_string_lossy()),
                        );
                        object.insert("releasePath".to_string(), json!(release_path.to_string_lossy()));
                        object.insert("completedTickets".to_string(), completed_tickets);
                    }
                    return Ok(output);
        }
        if arguments.get("pending_id").and_then(Value::as_str).is_some() {
            return Err(
                "待发布记录所属的已登记复杂项目与 workspace 不匹配，不能按提交构建".to_string(),
            );
        }
        let ws = workspace_publish::read_workspace(&root)?;
        let decision = workspace_publish::packaging_decision(&ws);
        let detected = decision
            .get("packaging")
            .and_then(Value::as_str)
            .unwrap_or("standard");
        let requested = arguments
            .get("packaging")
            .and_then(Value::as_str)
            .unwrap_or("auto");
        let packaging = match requested {
            "auto" | "" => detected,
            "standard" | "composite" => {
                if requested == "standard" && detected != "standard" {
                    return Err(
                        "存在 plugin 依赖或 flow 依赖，不能按标准 spk 打包；请使用 composite 或 auto"
                            .to_string(),
                    );
                }
                requested
            }
            other => return Err(format!("packaging 必须是 auto/standard/composite，收到 {other}")),
        };
        let platform = arguments
            .get("platform")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| ws.platforms.first().cloned())
            .ok_or_else(|| "publish_workspace 需要 platform（应用 platforms 为空时）".to_string())?;
        let host = PeerHostSource {
            peer: self.peer.clone(),
        };
        let assembly = workspace_publish::assemble(&ws, &host, &platform)?;
        let temp = temp_dir()?;
        let stamp = workspace_publish::now_ms();
        let work = (|| -> Result<(Value, Vec<workspace_publish::BuiltComponent>), String> {
            let mut built = Vec::new();
            for component in &assembly.components {
                let stage = temp.join(format!("ws-component-{}-{stamp}", component.id));
                let built_value = peer_json(
                    self.peer
                        .call_with_budget(
                            "template",
                            "build",
                            json!({
                                "dir": component.dir.to_string_lossy(),
                                "platform": platform,
                                "stage": stage.to_string_lossy(),
                                "verify": true,
                            }),
                            Duration::from_secs(300),
                        )
                        .map_err(template_error)?,
                )?;
                let package = built_value
                    .get("packages")
                    .and_then(Value::as_array)
                    .and_then(|rows| rows.first())
                    .ok_or_else(|| format!("template build 没有为组件 {} 产出包", component.id))?;
                let spk = package
                    .get("spk")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("template build 没有返回组件 {} 的 spk 路径", component.id))?;
                let spk_path = PathBuf::from(spk);
                let spk_bytes = std::fs::read(&spk_path).map_err(|error| {
                    format!("读取组件产物 {} 失败：{error}", spk_path.display())
                })?;
                built.push(workspace_publish::BuiltComponent {
                    id: package
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or(&component.id)
                        .to_string(),
                    version: package
                        .get("version")
                        .and_then(Value::as_str)
                        .unwrap_or(&component.version)
                        .to_string(),
                    platform: package
                        .get("platform")
                        .and_then(Value::as_str)
                        .unwrap_or(&platform)
                        .to_string(),
                    sha256: publish::sha256_hex(&spk_bytes),
                    spk: spk_path,
                });
            }
            let (packages, fields) = workspace_publish::closure_packages(&assembly, &built)?;

            // 现有 publish_project 以 WebXUI 文件 id 读取项目；在 bind_workspace
            // 落地前，把工作区项目临时物化成一个合成 id，发布后清掉。
            let file_id = workspace_publish::workspace_file_id(&root);
            let pages = assembly
                .project_file
                .get("pages")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            files::save_with_tokens(
                &self.paths,
                &file_id,
                assembly
                    .project_file
                    .get("name")
                    .and_then(Value::as_str),
                &pages,
                assembly.project_file.get("tokens"),
                None,
                None,
            )?;
            files::save_app(&self.paths, &file_id, &assembly.app)?;
            let mut publish_args = json!({
                "id": file_id,
                "mode": mode,
                "target": target,
                "packaging": packaging,
                "app": assembly.app,
                "descriptors": assembly.descriptors,
                "flowDefinitions": assembly.flow_definitions,
                "packages": packages,
            });
            if let Some(object) = publish_args.as_object_mut() {
                if let Some(fields) = fields.as_object() {
                    for (key, value) in fields {
                        object.insert(key.clone(), value.clone());
                    }
                }
            }
            let target_kind = target
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("local");
            if packaging == "standard" && target_kind == "local" {
                crate::standard_project::ensure_scaffold(&root, &assembly.app)?;
                crate::standard_project::ensure_project_components(&root, &self.paths)?;
                if let Some(object) = publish_args.as_object_mut() {
                    object.insert("projectDir".to_string(), json!(root.to_string_lossy()));
                    object.insert("platform".to_string(), json!(platform));
                }
            }
            let result = self.publish_app(&publish_args);
            let _ = std::fs::remove_dir_all(crate::files::file_root(&self.paths, &file_id));
            result.map(|value| (value, built))
        })();
        let _ = std::fs::remove_dir_all(&temp);
        let (value, built) = work?;
        let version = value
            .get("version")
            .and_then(Value::as_str)
            .ok_or_else(|| "发布结果缺少 version".to_string())?;
        let previous_release = workspace_publish::previous_release(&root, version)?
            .and_then(|release| release.get("version").cloned())
            .unwrap_or(Value::Null);
        let git_head = git_head(&root);
        let released_at = workspace_publish::now_ms();
        let metadata = json!({
            "appId": value.get("appId"),
            "version": version,
            "previous_release": previous_release,
            "releasedAt": released_at,
            "gitHead": git_head,
            "sourceRevision": git_head,
            "publishedAtMs": released_at,
            "mode": mode,
            "platform": platform,
            "packaging": packaging,
            "pluginDependencies": decision.get("plugin_dependencies"),
            "flowDependencies": decision.get("flow_dependencies"),
            "target": value.get("target"),
            "components": built.iter().map(|component| json!({
                "id": component.id,
                "version": component.version,
                "platform": component.platform,
                "spk": component.spk.to_string_lossy(),
                "sha256": component.sha256,
            })).collect::<Vec<_>>(),
            "flows": assembly.planned.get("flows").cloned().unwrap_or(json!([])),
            "attachments": workbench::release_attachments(&value),
            "result": value.get("result"),
        });
        let release_path = workspace_publish::write_release_metadata(&root, &metadata)?;
        let completed_tickets = workbench::attach_completed_tickets(
            &self.workbench,
            &root,
            &release_path,
        )
        .unwrap_or(Value::Null);
        let mut output = value;
        if let Some(object) = output.as_object_mut() {
            object.insert("workspace".to_string(), json!(root.to_string_lossy()));
            object.insert(
                "releasePath".to_string(),
                json!(release_path.to_string_lossy()),
            );
            object.insert("completedTickets".to_string(), completed_tickets);
        }
        Ok(output)
    }

    /// 描述符由宿主提供。UI 与直接接口都不再传 descriptors：由服务端经
    /// `svcd.flow_descriptors` / `svcd.flow_targets` / `svcd.plugin_manifest`
    /// 装配（调用方仍可显式传 descriptors 走离线/测试路径）。
    fn descriptors_argument(&self, value: Option<&Value>) -> Result<Value, String> {
        value
            .filter(|value| value.is_object())
            .cloned()
            .ok_or_else(|| "descriptors 必须是对象".to_string())
    }

    fn descriptors_for(&self, arguments: &Value) -> Result<Value, String> {
        match arguments.get("descriptors") {
            Some(value) => self.descriptors_argument(Some(value)),
            None => self.server_descriptors(),
        }
    }

    /// 服务端装配发布输入：宿主能力 + 宿主提供的能力行 + 可达插件 manifest
    /// （含传递 dependencies）。编译/依赖闭包仍由 publish::plan 计算。
    fn server_descriptors(&self) -> Result<Value, String> {
        let host = PeerHostSource {
            peer: self.peer.clone(),
        };
        let mut descriptors = workspace_publish::HostSource::editor_descriptors(&host)?;
        if !descriptors.is_object() {
            return Err("宿主编辑器描述符不是对象".to_string());
        }
        let targets = workspace_publish::HostSource::flow_targets(&host)?;
        let target_rows = targets
            .get("targets")
            .and_then(Value::as_array)
            .cloned()
            .or_else(|| targets.as_array().cloned())
            .unwrap_or_default();
        let mut capabilities = descriptors
            .get("capabilities")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut known: std::collections::BTreeSet<String> = capabilities
            .iter()
            .filter_map(|row| row.get("address").and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        for target in &target_rows {
            let Some(service) = target.get("service").and_then(Value::as_str) else {
                continue;
            };
            let Some(capability) = target.get("capability").and_then(Value::as_str) else {
                continue;
            };
            if target.get("kind").and_then(Value::as_str) == Some("plugin") {
                continue;
            }
            let address = format!("{service}.{capability}");
            if !known.insert(address.clone()) {
                continue;
            }
            let service_kind = target
                .get("serviceKind")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| match service {
                    "svcd" => "management".to_string(),
                    "svc" => "core".to_string(),
                    "file" | "script" | "url" => "builtin".to_string(),
                    _ => "core".to_string(),
                });
            capabilities.push(json!({
                "kind": "capability",
                "hostProvided": true,
                "serviceKind": service_kind,
                "service": service,
                "plugin": service,
                "pluginName": service,
                "name": capability,
                "address": address,
                "version": target.get("version").and_then(Value::as_str).unwrap_or(""),
                "platforms": [],
            }));
        }
        descriptors["capabilities"] = Value::Array(capabilities.clone());
        let mut queue: Vec<String> = Vec::new();
        for capability in &capabilities {
            if let Some(plugin) = capability.get("plugin").and_then(Value::as_str) {
                queue.push(plugin.to_string());
            }
        }
        for flow in descriptors
            .get("flows")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            for dependency in flow
                .get("dependencies")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if dependency.get("serviceKind").and_then(Value::as_str) != Some("plugin") {
                    continue;
                }
                if let Some(id) = dependency
                    .get("service")
                    .and_then(Value::as_str)
                    .or_else(|| dependency.get("id").and_then(Value::as_str))
                {
                    queue.push(id.to_string());
                }
            }
        }
        let mut plugins = serde_json::Map::new();
        let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        while let Some(id) = queue.pop() {
            if !seen.insert(id.clone()) {
                continue;
            }
            let Ok(view) = host.call("plugin_manifest", json!({ "id": id })) else {
                continue;
            };
            for dependency in view
                .get("dependencies")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(id) = dependency.as_str() {
                    queue.push(id.to_string());
                }
            }
            plugins.insert(id, view);
        }
        descriptors["plugins"] = Value::Object(plugins);
        Ok(descriptors)
    }

    /// 读取 flow 定义：显式 flowDefinitions 优先（离线/测试），否则向宿主查
    /// （webxui 已获发布装配所需的只读 flow_def 权限）。
    fn flow_definition(&self, id: &str, arguments: &Value) -> Result<Value, String> {
        if let Some(definition) = arguments
            .get("flowDefinitions")
            .and_then(|value| value.get(id))
            .filter(|value| value.is_object())
        {
            return Ok(definition.clone());
        }
        match self.peer.call("svcd", "flow_def", json!({ "id": id })) {
            Ok(value) => {
                let view = peer_json(value)?;
                if let Some(definition) = view.get("definition").filter(|value| value.is_object()) {
                    return Ok(definition.clone());
                }
            }
            Err(error) => {
                let text = error.to_string();
                if !(text.contains("not found")
                    || text.contains("不存在")
                    || text.contains("404"))
                {
                    return Err(format!("读取 flow {id} 失败：{text}"));
                }
            }
        }
        Err(format!("缺少 flow {id} 的定义（宿主与入参都没有）"))
    }

    /// 商城精确版本下载：启动 store.download job，轮询到结束后读宿主临时目录里的包。
    /// 本机已安装版本由工作台页面经宿主 `/api/v1/export/<id>/spk` 取回后以 blob 传入。
    fn download_store_spk(
        &self,
        id: &str,
        version: &str,
        platform: &str,
        device: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let mut args = json!({
            "kind": "plugin",
            "name": id,
            "version": version,
            "platform": platform,
        });
        if let Some(device) = device {
            args["device"] = json!(device);
        }
        let started = peer_json(
            self.peer
                .call("store", "download", args)
                .map_err(store_error)?,
        )?;
        let mut job = started.get("job").cloned().unwrap_or(Value::Null);
        for _ in 0..1500 {
            let phase = job.get("phase").and_then(Value::as_str).unwrap_or("");
            let done = job.get("done").and_then(Value::as_bool) == Some(true);
            // The store hands a finished package to the host as phase=ready;
            // a peer call has no host install consumer, so `done` stays false
            // until the caller reads the path. Waiting for `done` here used to
            // burn the whole five-minute loop on every dependency download.
            if done || phase == "ready" || phase == "error" {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            let status = peer_json(
                self.peer
                    .call("store", "download_status", json!({}))
                    .map_err(store_error)?,
            )?;
            if let Some(next) = status.get("job").cloned() {
                job = next;
            }
        }
        let phase = job.get("phase").and_then(Value::as_str).unwrap_or("");
        let done = job.get("done").and_then(Value::as_bool) == Some(true);
        if !done && phase != "ready" && phase != "error" {
            return Err("商城下载超时".to_string());
        }
        if phase == "error"
            || (phase != "ready" && job.get("ok").and_then(Value::as_bool) != Some(true))
        {
            return Err(job
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("商城下载失败")
                .to_string());
        }
        let path = job
            .get("path")
            .or_else(|| started.get("path"))
            .and_then(Value::as_str)
            .ok_or_else(|| "商城下载没有返回路径".to_string())?;
        let path = PathBuf::from(path);
        let temp = temp_dir()?;
        let temp = std::fs::canonicalize(&temp)
            .map_err(|error| format!("{}: {error}", temp.display()))?;
        let resolved = std::fs::canonicalize(&path)
            .map_err(|error| format!("读取下载包 {}: {error}", path.display()))?;
        if !resolved.starts_with(&temp) {
            return Err("商城下载的路径不在宿主临时目录里".to_string());
        }
        std::fs::read(&resolved).map_err(|error| format!("读取下载包: {error}"))
    }

    fn resolve_package(
        &self,
        id: &str,
        version: &str,
        platform: &str,
    ) -> Result<publish::ResolvedPackage, String> {
        let bytes = self.download_store_spk(id, version, platform, None)?;
        inspect_package(&bytes, id, version, platform)
            .map_err(|error| format!("商城下载的包不匹配：{error}"))
    }

    fn save_snippet(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "save_snippet 需要 id".to_string())?;
        let name = arguments
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "save_snippet 需要 name".to_string())?;
        let payload = arguments
            .get("payload")
            .ok_or_else(|| "save_snippet 需要 payload".to_string())?;
        snippets::save(&self.paths, id, name, payload)
    }

    fn delete_snippet(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "delete_snippet 需要 id".to_string())?;
        snippets::delete(&self.paths, id)?;
        Ok(json!({ "id": id, "deleted": true }))
    }

}




fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

/// 导出产物统一放在宿主临时根（svcd.conf 配置）的 webxui 子目录，宿主定时回收；
/// 没有宿主临时根（开发/单测）时退回 <data>/temp。

/// 工作台 flow 注册/清理走插件桥的 `svcd.*` 管理工具（S1 已给 webxui 权限）。
struct PeerFlowHost<'a> {
    peer: &'a Peer,
    preview_base: Option<String>,
    temp_dir: Option<std::path::PathBuf>,
}

impl workbench::FlowHost for PeerFlowHost<'_> {
    fn flow_def(&self, id: &str) -> Result<Option<Value>, String> {
        match self.peer.call("svcd", "flow_def", json!({ "id": id })) {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                let text = error.to_string();
                if text.contains("not found")
                    || text.contains("不存在")
                    || text.contains("404")
                    || text.contains("不属于插件")
                {
                    Ok(None)
                } else {
                    Err(format!("读取 flow {id} 失败：{text}"))
                }
            }
        }
    }

    fn put_flow(&self, id: &str, definition: &Value, revision: Option<&str>) -> Result<Value, String> {
        let mut arguments = json!({ "id": id, "definition": definition });
        if let Some(revision) = revision {
            arguments["revision"] = json!(revision);
        }
        self.peer
            .call("svcd", "flow_def_put", arguments)
            .map_err(|error| format!("写入 flow {id} 失败：{error}"))
    }

    fn delete_flow(&self, id: &str) -> Result<Value, String> {
        self.peer
            .call("svcd", "flow_def_delete", json!({ "id": id }))
            .map_err(|error| format!("删除 flow {id} 失败：{error}"))
    }

    fn signal_run(&self, arguments: Value) -> Result<Value, String> {
        self.peer
            .call("svcd", "flow_run_signal", arguments)
            .map_err(|error| format!("投递 flow 信号失败：{error}"))
    }

    fn submit_run(&self, arguments: Value) -> Result<Value, String> {
        let raw = self
            .peer
            .call("svcd", "flow_run_submit", arguments)
            .map_err(|error| format!("提交 flow 人工答案失败：{error}"))?;
        peer_json(raw)
    }

    fn list_runs(&self, arguments: Value) -> Result<Value, String> {
        let raw = self
            .peer
            .call("svcd", "flow_runs_list", arguments)
            .map_err(|error| format!("列出 flow run 失败：{error}"))?;
        peer_json(raw)
    }

    fn get_run(&self, arguments: Value) -> Result<Value, String> {
        let raw = self
            .peer
            .call("svcd", "flow_run", arguments)
            .map_err(|error| format!("读取 flow run 失败：{error}"))?;
        peer_json(raw)
    }

    fn pause_run(&self, arguments: Value) -> Result<Value, String> {
        let raw = self
            .peer
            .call("svcd", "flow_pause", arguments)
            .map_err(|error| format!("暂停 flow run 失败：{error}"))?;
        peer_json(raw)
    }

    fn continue_run(&self, arguments: Value) -> Result<Value, String> {
        let raw = self
            .peer
            .call("svcd", "flow_continue", arguments)
            .map_err(|error| format!("继续 flow run 失败：{error}"))?;
        peer_json(raw)
    }

    fn cancel_run(&self, arguments: Value) -> Result<Value, String> {
        let raw = self
            .peer
            .call("svcd", "flow_cancel", arguments)
            .map_err(|error| format!("取消 flow run 失败：{error}"))?;
        peer_json(raw)
    }

    fn start_run(&self, arguments: Value) -> Result<Value, String> {
        let raw = self
            .peer
            .call("svcd", "flow_runs_start", arguments)
            .map_err(|error| format!("启动 flow run 失败：{error}"))?;
        peer_json(raw)
    }

    fn preview_base(&self) -> Option<String> {
        self.preview_base.clone()
    }

    fn capture_url_screenshot(
        &self,
        url: &str,
        width: u32,
        height: u32,
    ) -> Result<Option<Vec<u8>>, String> {
        if let Some(temp) = self.temp_dir.as_deref() {
            if temp.join("svcd-desktop-capture.json").is_file() {
                match try_desktop_preview_image(temp, url, u64::from(width), u64::from(height)) {
                    Ok(Some(bytes)) if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => {
                        return Ok(Some(bytes));
                    }
                    Ok(_) => {}
                    Err(_) => {}
                }
            }
        }
        let shot = self
            .peer
            .call_with_timeout(
                "obscura",
                "screenshot",
                json!({
                    "url": url,
                    "mode": "viewport",
                    "width": width,
                    "height": height
                }),
                Duration::from_secs(60),
            )
            .map_err(|error| format!("Obscura 不可用：{error}"))?;
        let parsed = peer_json(shot).map_err(|error| format!("Obscura 截图失败：{error}"))?;
        let file = parsed
            .get("file")
            .and_then(Value::as_str)
            .or_else(|| {
                parsed
                    .get("files")
                    .and_then(Value::as_array)
                    .and_then(|files| files.first())
                    .and_then(Value::as_str)
            })
            .ok_or_else(|| "Obscura 没有返回截图文件".to_string())?;
        let bytes = std::fs::read(file).map_err(|error| format!("读取截图失败：{error}"))?;
        Ok(Some(bytes))
    }
}

fn main() -> Exit {
    if std::env::args().skip(1).any(|arg| arg == "--check-config") {
        let code = refine_config::check_config();
        if code != 0 {
            std::process::exit(code);
        }
        return;
    }
    let context = Context::from_env();
    let config_path = workbench_config::active_config_path(&context);
    let paths = match components::resolve_paths(&context) {
        Ok(paths) => paths,
        Err(error) => {
            log_error!("{error}");
            return;
        }
    };
    match workbench::store::migrate_complex_default_pages(&paths) {
        Ok(0) => {}
        Ok(removed) => log_info!("已清理 {removed} 个旧复杂项目的默认首页"),
        Err(error) => log_warn!("{error}"),
    }
    let preview = match preview::start(paths.clone()) {
        Ok(preview) => {
            log_info!("preview server: {}/", preview.base);
            Some(preview)
        }
        Err(error) => {
            log_error!("preview server disabled: {error}");
            None
        }
    };
    log_info!(
        "webxui ready; components from {}; imported components in {}",
        paths.web.display(),
        paths.components_dir().display()
    );
    let peer = context.peer();
    let temp_dir = context.temp_dir().map(PathBuf::from);
    let workbench = workbench::Workbench::new(&paths, &context);
    if let Some(receiver) = context.host_events() {
        workbench::spawn_host_event_listener(peer.clone(), receiver, workbench.clone());
    }
    // 启动时幂等同步随包 flow（目录不存在为空操作；失败记日志不阻止启动）。
    // Peer 通道要等 serve 启动后才可用，所以放在后台线程重试同步，不阻塞启动。
    if let Some(dir) = context.plugin_dir().and_then(|plugin_dir| {
        let direct = plugin_dir.join("workbench-flows");
        if direct.is_dir() {
            return Some(direct);
        }
        if let Ok(version) = std::fs::read_to_string(plugin_dir.join("current")) {
            let versioned = plugin_dir.join(version.trim()).join("workbench-flows");
            if versioned.is_dir() {
                return Some(versioned);
            }
        }
        let packaged = plugin_dir.join("package").join("workbench-flows");
        packaged.is_dir().then_some(packaged)
    }) {
        let sync_peer = peer.clone();
        let max_model_steps = workbench.max_model_steps();
        std::thread::spawn(move || {
            let host = PeerFlowHost {
                peer: &sync_peer,
                preview_base: None,
                temp_dir: None,
            };
            let mut last = String::new();
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_millis(250));
                match workbench::sync_directory_with_limit(&host, &dir, max_model_steps) {
                    Ok(_) => return,
                    Err(error) => last = error,
                }
            }
            log_error!("workbench flow sync: {last}");
        });
    }
    let recover_workbench = workbench.clone();
    std::thread::spawn(move || {
        let mut last = String::new();
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            match workbench::recover_watches(&recover_workbench) {
                Ok(result) => {
                    if result["recovered"]
                        .as_array()
                        .is_some_and(|rows| !rows.is_empty())
                    {
                        log_info!("workbench watch recovery: {result}");
                    }
                    return;
                }
                Err(error) => last = error,
            }
        }
        log_error!("workbench watch recovery: {last}");
    });
    let recover_dev_workbench = workbench.clone();
    let recover_dev_peer = peer.clone();
    std::thread::spawn(move || {
        let host = PeerFlowHost {
            peer: &recover_dev_peer,
            preview_base: None,
            temp_dir: None,
        };
        let mut last = String::new();
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            match workbench::recover_dev_runs(&recover_dev_workbench, &host) {
                Ok(result) => {
                    if result["recovered"]
                        .as_array()
                        .is_some_and(|rows| !rows.is_empty())
                    {
                        log_info!("workbench dev-run recovery: {result}");
                    }
                    return;
                }
                Err(error) => last = error,
            }
        }
        log_error!("workbench dev-run recovery: {last}");
    });
                // ADR-0188：注册 flow provider `webxui`，只执行 wb_flow_* 领域动作；不创建
    // watcher/triage-followup/dev-run/Decision。旧路径的后台恢复保持原样。
    let flow_actions = std::sync::Arc::new(flow_domain::WebxuiFlowActions::new(
        paths.clone(),
        peer.clone(),
        workbench.clone(),
        config_path.clone(),
        temp_dir.clone(),
    ));
    if let Err(error) = flow_worker::spawn(&context, flow_actions) {
        log_warn!("flow worker 启动失败：{error}");
    }
    svcd_plugin::serve(
        context,
        Webui {
            workbench,
            paths,
            preview,
            peer,
            config_path,
            temp_dir,
        },
    )
}

/// 把截图以 OpenAI image_url（openai 插件会按 path 内联为 data URI）注入最后一条 user 消息。
fn attach_refine_screenshot(
    chat_args: &mut serde_json::Map<String, Value>,
    path: &Path,
    bytes: &[u8],
) -> Result<(), String> {
    let messages = chat_args
        .get_mut("messages")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "refine 需要 messages 数组".to_string())?;
    let message = messages
        .iter_mut()
        .rev()
        .find(|message| message.get("role").and_then(Value::as_str) == Some("user"))
        .ok_or_else(|| "refine 附带截图需要一条 user 消息".to_string())?;
    let image_part = json!({
        "type": "image_url",
        "image_url": {
            "path": path.to_string_lossy(),
            "size": bytes.len(),
        },
    });
    match message.get_mut("content") {
        Some(Value::String(text)) => {
            let text = text.clone();
            message["content"] = json!([
                { "type": "text", "text": text },
                image_part,
            ]);
        }
        Some(Value::Array(parts)) => parts.push(image_part),
        _ => return Err("refine 的 user 消息缺少 content".to_string()),
    }
    Ok(())
}

/// 宿主 openai 系统组件缺失/未配置时说清楚怎么修，而不是把底层错误原样丢给用户。
pub(crate) fn openai_error(error: CallError) -> String {
    match error {
        CallError::Unauthorized => {
            "系统组件 openai 未安装或未配置：去 设置 → 系统组件 安装/配置".to_string()
        }
        CallError::Unavailable => {
            "本宿主不支持插件调 core（svcd.call 桥不可用），先升级 svcd".to_string()
        }
        other => format!("系统组件 openai 调用失败：{other}"),
    }
}

fn store_error(error: CallError) -> String {
    match error {
        CallError::Unauthorized => {
            "系统组件 store 未安装或未启用：去 设置 → 系统组件 安装 store".to_string()
        }
        CallError::Unavailable => {
            "本宿主不支持插件调 core（svcd.call 桥不可用），先升级 svcd".to_string()
        }
        CallError::NotCapability => {
            "当前 store 系统组件没有发布能力：升级 store 到支持发布的版本".to_string()
        }
        other => format!("系统组件 store 调用失败：{other}"),
    }
}

fn template_error(error: CallError) -> String {
    match error {
        CallError::Unauthorized => {
            "系统组件 template 未安装或未启用：去 设置 → 系统组件 安装 template".to_string()
        }
        CallError::Unavailable => {
            "本宿主不支持插件调 core（svcd.call 桥不可用），先升级 svcd".to_string()
        }
        CallError::NotCapability => {
            "当前 template 系统组件不支持模板构建能力：升级 template".to_string()
        }
        other => format!("系统组件 template 调用失败：{other}"),
    }
}

/// 工作区发布装配的宿主数据来源：经插件桥调 `svcd` 的只读管理工具。
struct PeerHostSource {
    peer: Peer,
}

impl PeerHostSource {
    fn call(&self, capability: &str, arguments: Value) -> Result<Value, String> {
        let value = self
            .peer
            .call_with_budget("svcd", capability, arguments, Duration::from_secs(60))
            .map_err(|error| format!("宿主管理接口 {capability} 调用失败：{error}"))?;
        peer_json(value)
    }
}

impl workspace_publish::HostSource for PeerHostSource {
    fn editor_descriptors(&self) -> Result<Value, String> {
        self.call("flow_descriptors", json!({}))
    }

    fn flow_targets(&self) -> Result<Value, String> {
        self.call("flow_targets", json!({}))
    }

    fn flow_definition(&self, id: &str) -> Result<Option<Value>, String> {
        let value = self.call("flow_def", json!({ "id": id }))?;
        Ok(value
            .get("definition")
            .filter(|definition| definition.is_object())
            .cloned())
    }
}

/// 工作区当前 git revision（发布元数据用）；非 git 工作区返回 `None`。
fn git_head(root: &Path) -> Option<String> {
    let mut command = std::process::Command::new("git");
    command
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "HEAD"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// `svcd.call` returns a host-projected capability value (ADR-0051). Text
/// results may still arrive as JSON strings, so parse strings into JSON when
/// possible and pass every other value through unchanged.
fn peer_json(value: Value) -> Result<Value, String> {
    match value {
        Value::String(text) => {
            Ok(serde_json::from_str::<Value>(&text).unwrap_or_else(|_| Value::String(text)))
        }
        other => Ok(other),
    }
}

/// The frontend path template.build actually took; older cores do not report it.
fn template_frontend(built: &Value) -> Result<String, String> {
    built
        .get("frontend")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "template build 没有返回 frontend（请升级 template core）".to_string())
}

pub(crate) fn host_platform_for(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("windows", "x86_64") => Some("x86_64-pc-windows-msvc"),
        ("linux", "x86_64") => Some("x86_64-unknown-linux-musl"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-musl"),
        ("linux", "arm") => Some("armv7-unknown-linux-musleabihf"),
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin"),
        _ => None,
    }
}

fn publish_platform_host() -> Option<String> {
    host_platform_for(std::env::consts::OS, std::env::consts::ARCH).map(str::to_string)
}

/// RPC 的 responsive 参数：对象或 JSON 字符串；空值表示没有 sidecar。
fn responsive_json(value: Option<&Value>) -> Result<Option<String>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(Some(text.clone())),
        Some(value @ Value::Object(_)) => Ok(Some(value.to_string())),
        Some(_) => Err("responsive 必须是对象或 JSON 字符串".to_string()),
    }
}

/// RPC 的 tokens 参数：对象或 JSON 字符串；空值表示用全局默认主题。
fn tokens_json(value: Option<&Value>) -> Result<Option<String>, String> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(Some(text.clone())),
        Some(value @ Value::Object(_)) => Ok(Some(value.to_string())),
        Some(_) => Err("tokens 必须是对象或 JSON 字符串".to_string()),
    }
}

fn temp_dir() -> Result<PathBuf, String> {
    std::env::var_os("SVCD_TEMP_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| "没有 SVCD_TEMP_DIR：发布导出只能在宿主里运行".to_string())
}

/// 可选「一键构建」：调用本机 plugin-tools 的同一构建命令（打包逻辑仍在
/// plugin-tools + 宿主 plugin bundle，不在 webxui 复制）。输出捕获后放进
/// 结果，绝不写 stdout（那是插件协议通道）。
fn run_plugin_tools_build(project: &Path) -> Result<Value, String> {
    let bin = std::env::var("SVCD_PLUGIN_TOOLS_BIN").unwrap_or_else(|_| "plugin-tools".to_string());
    let mut command = std::process::Command::new(&bin);
    command
        .arg("build")
        .arg("--dir")
        .arg(project)
        .current_dir(project)
        .stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command
        .output()
        .map_err(|error| {
            format!(
                "找不到或无法运行 {bin}: {error}（把 plugin-tools 放进 PATH 或设置 SVCD_PLUGIN_TOOLS_BIN）"
            )
        })?;
    let clip = |bytes: &[u8]| -> String {
        let text = String::from_utf8_lossy(bytes).to_string();
        text.chars().take(4000).collect()
    };
    let stdout = clip(&output.stdout);
    let stderr = clip(&output.stderr);
    if !output.status.success() {
        return Err(format!(
            "plugin-tools build 失败（退出 {}）：\n{}{}",
            output.status.code().unwrap_or(-1),
            stdout,
            stderr
        ));
    }
    Ok(json!({ "bin": bin, "stdout": stdout, "stderr": stderr }))
}

/// 校验一个下载/导出的 .spk 正是依赖闭包要求的身份。
fn provided_package(
    arguments: &Value,
    provided: &[Value],
    id: &str,
    version: &str,
    platform: &str,
) -> Result<Option<publish::ResolvedPackage>, String> {
    let Some(entry) = provided.iter().find(|entry| {
        entry.get("id").and_then(Value::as_str) == Some(id)
            && entry.get("version").and_then(Value::as_str) == Some(version)
            && entry.get("platform").and_then(Value::as_str) == Some(platform)
    }) else {
        return Ok(None);
    };
    let field = entry
        .get("field")
        .and_then(Value::as_str)
        .ok_or_else(|| "packages[].field 缺失".to_string())?;
    let blob = svcd_plugin::blob::blob_argument(arguments, field)?
        .ok_or_else(|| format!("缺少传入的包 blob \"{field}\""))?;
    let bytes = std::fs::read(&blob.path)
        .map_err(|error| format!("读取传入的包失败：{error}"))?;
    inspect_package(&bytes, id, version, platform)
        .map(Some)
        .map_err(|error| format!("传入的包不匹配：{error}"))
}

fn inspect_package(
    bytes: &[u8],
    id: &str,
    version: &str,
    platform: &str,
) -> Result<publish::ResolvedPackage, String> {
    let manifest = publish::manifest_from_spk(bytes)?;
    let got_id = manifest.get("id").and_then(Value::as_str).unwrap_or("");
    let got_version = manifest.get("version").and_then(Value::as_str).unwrap_or("");
    let got_platform = manifest.get("platform").and_then(Value::as_str).unwrap_or("");
    if got_id != id || got_version != version || got_platform != platform {
        return Err(format!(
            "需要 {id}@{version} ({platform})，拿到 {got_id}@{got_version} ({got_platform})"
        ));
    }
    let device = manifest
        .get("compat")
        .and_then(|compat| compat.get("devices"))
        .and_then(Value::as_array)
        .and_then(|devices| devices.first())
        .and_then(Value::as_str)
        .map(str::to_string);
    Ok(publish::ResolvedPackage {
        id: got_id.to_string(),
        version: got_version.to_string(),
        platform: got_platform.to_string(),
        device,
        sha256: publish::sha256_hex(bytes),
        bytes: bytes.to_vec(),
    })
}

/// 递归读导出目录，返回相对路径（/ 分隔）。
/// 通过桌面壳的本地实例监听器请求隐藏 WebView2 截图（#958）。
/// 桌面壳未运行（没有发现文件）返回 Ok(None)，由调用方回退 Obscura。
fn try_desktop_preview_image(
    temp: &std::path::Path,
    url: &str,
    width: u64,
    height: u64,
) -> Result<Option<Vec<u8>>, String> {
    use std::io::{BufRead, Write};

    let discovery_path = temp.join("svcd-desktop-capture.json");
    let Ok(text) = std::fs::read_to_string(&discovery_path) else {
        return Ok(None);
    };
    let discovery: Value = serde_json::from_str(&text)
        .map_err(|error| format!("解析桌面截图发现文件失败：{error}"))?;
    let port = discovery
        .get("port")
        .and_then(Value::as_u64)
        .ok_or_else(|| "桌面截图发现文件缺少 port".to_string())?;
    let token = discovery
        .get("token")
        .and_then(Value::as_str)
        .ok_or_else(|| "桌面截图发现文件缺少 token".to_string())?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or_default();
    let out_path = temp.join(format!("webxui-desktop-{stamp}.png"));
    let request = json!({
        "token": token,
        "cmd": "capture",
        "url": url,
        "width": width,
        "height": height,
        "out": out_path.to_string_lossy()
    })
    .to_string();
    let address: std::net::SocketAddr = format!("127.0.0.1:{port}")
        .parse()
        .map_err(|error| format!("桌面截图端口无效：{error}"))?;
    let mut stream = std::net::TcpStream::connect_timeout(&address, Duration::from_secs(1))
        .map_err(|error| format!("连接桌面截图服务失败：{error}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(25)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    stream
        .write_all(request.as_bytes())
        .and_then(|_| stream.write_all(b"\n"))
        .map_err(|error| format!("发送桌面截图请求失败：{error}"))?;
    let mut reader = std::io::BufReader::new(stream);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|error| format!("读取桌面截图回复失败：{error}"))?;
    let reply: Value = serde_json::from_str(line.trim())
        .map_err(|error| format!("解析桌面截图回复失败：{error}"))?;
    if reply.get("ok").and_then(Value::as_bool) != Some(true) {
        let reason = reply
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("桌面截图失败");
        return Err(reason.to_string());
    }
    let file = reply
        .get("result")
        .and_then(|value| value.get("path"))
        .and_then(Value::as_str)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| out_path.clone());
    let bytes = std::fs::read(&file)
        .map_err(|error| format!("读取桌面截图失败：{error}"))?;
    let _ = std::fs::remove_file(&file);
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("桌面截图结果不是 PNG".to_string());
    }
    Ok(Some(bytes))
}

const PREVIEW_CACHE_TTL: Duration = Duration::from_secs(600);
const PREVIEW_CACHE_MAX: usize = 16;
static PREVIEW_CACHE: std::sync::Mutex<Vec<(u64, std::time::Instant, Vec<u8>)>> =
    std::sync::Mutex::new(Vec::new());





/// 二次导出保留用户后台代码：src/ 整棵子树与 Cargo.toml / package/manifest.json。
fn preserve_source_files(target: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    if !target.is_dir() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    for relative in ["Cargo.toml", "package/manifest.json"] {
        let path = target.join(relative);
        if path.is_file() {
            files.push((
                relative.to_string(),
                std::fs::read(&path)
                    .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?,
            ));
        }
    }
    let src = target.join("src");
    if src.is_dir() {
        for (path, bytes) in read_tree(&src)? {
            files.push((format!("src/{path}"), bytes));
        }
    }
    Ok(files)
}

fn restore_source_files(target: &Path, files: &[(String, Vec<u8>)]) -> Result<(), String> {
    for (relative, bytes) in files {
        if !publish::safe_relative_path(relative) {
            return Err(format!("保留文件路径不合法：{relative}"));
        }
        let file = target.join(relative);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
        }
        std::fs::write(&file, bytes)
            .map_err(|error| format!("写 {} 失败：{error}", file.display()))?;
    }
    Ok(())
}

fn read_tree(dir: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) -> Result<(), String> {
        let entries = std::fs::read_dir(dir)
            .map_err(|error| format!("读取 {}: {error}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out)?;
            } else if path.is_file() {
                let relative = path
                    .strip_prefix(root)
                    .map_err(|error| error.to_string())?
                    .to_string_lossy()
                    .replace('\\', "/");
                let bytes = std::fs::read(&path)
                    .map_err(|error| format!("读取 {}: {error}", path.display()))?;
                out.push((relative, bytes));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    if !dir.is_dir() {
        return Err(format!("导出目录不存在：{}", dir.display()));
    }
    walk(dir, dir, &mut out)?;
    out.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(out)
}

///
/// 只在整份文件导出时调用；单页导出没有其它页面可指，原样保留。

/// 将一个页面链接解析成导出文件；不是站内页面链接时返回 None。

/// 把一组页面导出成 (路径, 内容)；顺序与 targets 一致。

/// 每个内置组件一页的最小快照：样式/事件矩阵测试的输入。
/// Build document.json + referenced assets as a zip, and the suggested name.
fn file_archive(paths: &Paths, id: &str) -> Result<(String, Vec<u8>), String> {
    let file = files::get(paths, id)?;
    let pages = file
        .get("pages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let document =
        serde_json::to_vec_pretty(&file).map_err(|error| format!("序列化文档失败: {error}"))?;
    entries.push(("document.json".to_string(), document));
    for (stored, bytes) in assets::read_referenced(paths, id, &pages)? {
        entries.push((format!("assets/{stored}"), bytes));
    }
    let raw = format!(
        "{}-r{}.wxui",
        file.get("name").and_then(Value::as_str).unwrap_or(id),
        file.get("revision").and_then(Value::as_u64).unwrap_or(0)
    );
    let name: String = raw
        .chars()
        .map(|ch| {
            if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '-'
            } else {
                ch
            }
        })
        .collect();
    Ok((name, crate::export_zip::build_zip(&entries)?))
}

/// Replace /f/<id>/assets/<stored> in every page snapshot with media/<stored>
/// and collect the referenced bytes. Missing files fail the export instead of
/// silently producing a broken image.






/// `snapshot` 允许两种形态：JSON 字符串（CLI/文件）或对象（编辑器直接传状态）。
fn snapshot_argument(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
        Value::Object(_) | Value::Array(_) => Some(value?.to_string()),
        _ => None,
    }
}


/// 只保留最近 `keep` 份导出（目录 + zip 同名成对删除）；失败不影响本次导出。

/// 稳定的内容键（FNV-1a）。跨进程一致，只用于缓存查找，不暴露给 URL。
fn stable_key(value: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    hash_bytes(&mut hash, value.as_bytes());
    format!("{hash:016x}")
}

fn hash_bytes(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
}

/// 内置 + 导入组件的源码指纹；组件改了但快照没变时缓存必须失效。


/// 插件二进制的时间戳；升级/重装后缓存全部失效，避免旧导出跨版本存活。

/// 导出包的下载 token：快照 + 时间 + 进程/堆信息，猜不到也枚举不了。

/// `webxui --selftest`: render every packaged page and list component sources
/// on this machine without a host. Used by the README smoke test.

/// 仅复合应用工程支持 fat bundle；标准 spk 无论请求模式如何都按非 fat 构建。
fn bundle_fat(packaging: &str, mode: &str) -> bool {
    packaging != "standard" && mode == "fat"
}




#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_capabilities_match_the_manifest() {
        let mut declared = svcd_plugin::declared_capabilities(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/package/manifest.json"
        ))
        .expect("read the manifest");
        declared.sort();
        let mut implemented: Vec<String> =
            CAPABILITIES.iter().map(|name| name.to_string()).collect();
        implemented.sort();
        implemented.dedup();
        assert_eq!(declared, implemented);
    }

    #[test]
    fn workbench_declares_project_auto_approval_capabilities() {
        for name in [
            "wb_project_auto_approval_get",
            "wb_project_auto_approval_set",
            "wb_work_item_triage",
        ] {
            assert!(
                workbench::CAPABILITIES.contains(&name),
                "main.rs must route {name} into the workbench dispatcher"
            );
        }
    }

    #[test]
    fn flow_capability_lists_stay_in_parity() {
        let manifest: Value = serde_json::from_str(include_str!(
            concat!(env!("CARGO_MANIFEST_DIR"), "/package/manifest.json")
        ))
        .expect("manifest json");
        let capabilities = manifest["capabilities"].as_array().expect("capabilities");
        let names: Vec<&str> = capabilities
            .iter()
            .filter_map(|row| row["name"].as_str())
            .collect();
        assert_eq!(flow_domain::FLOW_CAPABILITIES.len(), 7);
        for name in flow_domain::FLOW_CAPABILITIES {
            assert!(names.contains(name), "manifest missing {name}");
            assert!(CAPABILITIES.contains(name), "main CAPABILITIES missing {name}");
            let row = capabilities
                .iter()
                .find(|row| row["name"] == json!(name))
                .unwrap_or_else(|| panic!("manifest row {name}"));
            assert_eq!(row["effect"], json!("write"), "{name} effect");
        }
        for name in [
            "wb_flow_worktree_prepare",
            "wb_flow_worktree_integrate",
            "wb_flow_main_commit",
            "wb_flow_ticket_project",
            "wb_flow_verify",
        ] {
            assert!(
                workbench::CAPABILITIES.contains(&name),
                "workbench dispatch missing {name}"
            );
        }
        for name in ["wb_flow_build", "wb_flow_publish"] {
            assert!(!workbench::CAPABILITIES.contains(&name), "{name} not in workbench::CAPABILITIES");
        }
        for name in workbench::CAPABILITIES {
            assert!(
                CAPABILITIES.contains(&name),
                "main CAPABILITIES missing workbench capability {name}"
            );
        }
    }

    #[test]
    fn refine_screenshot_is_injected_into_last_user_message() {
        let mut args = serde_json::Map::new();
        args.insert(
            "messages".to_string(),
            json!([{ "role": "user", "content": "把标题改大" }]),
        );
        attach_refine_screenshot(
            &mut args,
            Path::new("C:/tmp/shot.png"),
            b"\x89PNG\r\n\x1a\n",
        )
        .expect("inject screenshot");
        let content = args["messages"][0]["content"].as_array().expect("content");
        assert_eq!(content[1]["type"], json!("image_url"));
    }

    #[test]
    fn template_frontend_reads_actual_mode_or_asks_for_newer_core() {
        assert_eq!(
            template_frontend(&json!({ "frontend": "quickjs" })).unwrap(),
            "quickjs"
        );
        let error = template_frontend(&json!({})).unwrap_err();
        assert!(error.contains("请升级 template core"), "{error}");
    }

    #[test]
    fn plugin_platforms_match_the_publish_platform_table() {
        let meta: Value =
            serde_json::from_str(include_str!("../.plugin.json")).expect("plugin meta");
        let platforms: std::collections::BTreeSet<&str> = meta["platforms"]
            .as_array()
            .expect("platforms")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let expected: std::collections::BTreeSet<&str> =
            crate::publish::PLATFORMS.iter().copied().collect();
        assert_eq!(
            platforms, expected,
            "plugins/webxui/.plugin.json 的 platforms 必须与发布平台表一致"
        );
        assert!(platforms.contains("armv7-unknown-linux-musleabihf"));
    }

    #[test]
    fn standard_publish_plan_accepts_zero_page_self_hosted_ui_app() {
        let file = json!({
            "format": "webxui-file/1",
            "pages": [],
            "app": {
                "id": "gridcraft",
                "name": "GridCraft",
                "version": "0.1.0",
                "platforms": ["x86_64-pc-windows-msvc"]
            }
        });
        let planned = standard_project_plan(&file, &file["app"]);
        assert_eq!(planned["ok"], json!(true), "{planned}");
        assert_eq!(planned["errors"], json!([]), "{planned}");
        assert_eq!(planned["app"]["id"], json!("gridcraft"));
        assert!(
            planned.to_string().find("没有可导出的页面").is_none(),
            "standard self_hosted_ui plan must not apply the legacy Svelte page check: {planned}"
        );
    }

    #[test]
    fn publish_plan_workspace_routes_registered_self_hosted_ui_to_standard_plan() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
            .join(format!("publish-plan-selfui-{}-{stamp}", std::process::id()));
        let data = base.join("data");
        fs::create_dir_all(&data).expect("data dir");
        let paths = crate::components::Paths {
            web: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("package")
                .join("payload")
                .join("web"),
            data,
        };
        let workspace = base.join("workspace");
        let created = workbench::store::create_project(
            &paths,
            &json!({
                "workspace": workspace.to_string_lossy(),
                "title": "Self UI plan test",
                "kind": "complex",
                "frontend": "svelte",
                "backend": "rust",
                "headless": false,
                "self_hosted_ui": true,
                "skip_review": true
            }),
        )
        .expect("create registered complex project");
        let project_id = created["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();
        let _ = fs::remove_dir_all(workspace.join("webxui").join("pages"));
        let planned = standard_publish_plan_for_workspace(
            &paths,
            &json!({"workspace": workspace.to_string_lossy()}),
            &workspace,
        )
        .expect("workspace plan")
        .expect("registered complex workspace must route to standard plan");
        assert_eq!(planned["ok"], json!(true), "{planned}");
        assert_eq!(planned["errors"], json!([]), "{planned}");
        assert!(
            planned.to_string().find("没有可导出的页面").is_none(),
            "0-page self_hosted_ui workspace must not hit legacy page check: {planned}"
        );
        assert_eq!(
            workbench::project_record(&paths, &project_id)
                .expect("project record")
                .self_hosted_ui,
            true
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn publish_capability_schemas_declare_project_routing_fields() {
        let manifest: Value = serde_json::from_str(include_str!("../package/manifest.json"))
            .expect("manifest json");
        let capabilities = manifest["capabilities"]
            .as_array()
            .expect("capabilities");
        let properties = |name: &str| {
            capabilities
                .iter()
                .find(|row| row["name"] == json!(name))
                .and_then(|row| row["inputSchema"]["properties"].as_object())
                .unwrap_or_else(|| panic!("{name} schema"))
        };
        for name in ["publish", "publish_workspace"] {
            let props = properties(name);
            for field in ["project_id", "pending_id", "packaging", "frontend", "platform"] {
                assert!(props.contains_key(field), "{name} must declare {field}");
            }
        }
        let plan = properties("publish_plan");
        for field in ["project_id", "platform"] {
            assert!(plan.contains_key(field), "publish_plan must declare {field}");
        }
    }

    #[test]
    fn host_platform_for_covers_seven_platforms_and_rejects_unknown() {
        assert_eq!(
            host_platform_for("linux", "arm"),
            Some("armv7-unknown-linux-musleabihf")
        );
        assert_eq!(
            host_platform_for("windows", "x86_64"),
            Some("x86_64-pc-windows-msvc")
        );
        assert_eq!(
            host_platform_for("linux", "aarch64"),
            Some("aarch64-unknown-linux-musl")
        );
        assert_eq!(
            host_platform_for("macos", "aarch64"),
            Some("aarch64-apple-darwin")
        );
        assert_eq!(host_platform_for("linux", "riscv64"), None);
        assert_eq!(host_platform_for("freebsd", "x86_64"), None);
    }
}
