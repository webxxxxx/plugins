// webxui - WebxUI pages, the editor and a Node-free A2UI renderer as an svcd plugin.
//
// The browser gets three things from `package/payload/web/` (the host reverse
// proxies it under `/plugin-ui/webxui/<token>/`):
//
//   * `index.html` - the workbench: demo pages plus a snapshot render lab;
//   * `editor/` - the WebxUI editor, built from `spikes/editor-prototype`;
//   * `ui/*.html` - three demo pages rendered ahead of time by this engine.
//
// Component sources live on disk (`payload/web/components/*.svelte`); imported
// components live in the plugin data dir. Nothing is `include_str!`-ed except
// the framework assets. No Node process is involved at runtime.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use svcd_plugin::{log_error, log_info, CallError, Context, Exit, Peer, Plugin, ToolOutcome};

mod aot_packs;
mod assets;
mod components;
mod edit;
mod engine;
mod export_zip;
mod files;
mod pages;
mod preview;
mod publish;
mod source_export;
mod svelte_components;
mod svelte_pages;
mod svelte_ui_packs;
mod ui_packs;
mod refine_config;
mod workbench_config;
mod refine_sessions;
mod snippets;
mod tables;
pub(crate) mod standard_project;
pub(crate) mod workspace_publish;
mod workbench;

use components::Paths;
use edit::EditService;
use engine::{page, Engine, PAGES};
use preview::Preview;

const CAPABILITIES: &[&str] = &[
    "pages",
    "render",
    "components",
    "import_component",
    "remove_component",
    "component_module",
    "ui_packs",
    "ui_pack_install",
    "save_page",
    "list_pages",
    "get_page",
    "delete_page",
    "export_page",
    "export_site",
    "preview_url",
    "svelte_page_screenshot",
    "svelte_files_list",
    "svelte_file_read",
    "svelte_file_write",
    "svelte_build",
    "svelte_components_list",
    "svelte_component_manifest_write",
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
    "publish_project",
    "publish_app",
    "publish_workspace",
    "publish",
    "export_project_source",
    "export_aot_source",
    "project_create",
    "page_add",
    "table_add",
    "page_export",
    "page_outline",
    "page_context",
    "page_apply",
    "page_propose",
    "draft_open",
    "draft_apply",
    "draft_undo",
    "draft_commit",
    "draft_discard",
    "page_preview_image",
    "wb_project_create",
    "wb_project_list",
    "wb_project_get",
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
    "wb_prototype_submit",
    "wb_prototype_pages_list",
    "wb_prototype_source_status",
    "wb_prototype_source_confirm",
    "wb_dev_next_ticket",
    "wb_dev_run",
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

fn current_ui_pack_revision() -> Option<String> {
    let root = ui_packs::plugins_root_from_env()?;
    let index = ui_packs::index(&root);
    index
        .get("revision")
        .and_then(Value::as_str)
        .map(str::to_string)
}

struct Webui {
    engine: Engine,
    workbench: workbench::Workbench,
    paths: Paths,
    preview: Option<Preview>,
    /// 导出用的独立 QuickJS worker：导出会跑十几秒，不能占住渲染线程。
    export_engine: Option<Engine>,
    /// 当前导出 worker 绑定的版本（None = 当前文件，Some(n) = 冻结版本）。
    export_version: Option<u64>,
    /// 上一次看到的 UI Pack 索引 revision；变化时重建 AOT/预览 worker。
    ui_pack_revision: Option<String>,
    /// 导出产物与索引放在宿主临时目录（svcd.conf 的临时根），由宿主定时回收。
    exports_dir: PathBuf,
    export_cache_dir: PathBuf,
    /// 宿主托管 core 的调用桥；refine 只透传给 openai 系统组件。
    peer: Peer,
    /// 宿主活动配置路径；refine 轮次/超时每次从这里读。
    config_path: Option<PathBuf>,
    /// 统一编辑服务：草稿 + 语义 Patch。
    edit: EditService,
    /// 宿主临时目录：导出 blob 结果落在这里。
    temp_dir: Option<PathBuf>,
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
            "pages" => ToolOutcome::text(pages_json()),
            "render" => match self.render(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "components" => match self.components_json() {
                Ok(output) => ToolOutcome::text(output),
                Err(error) => ToolOutcome::error(error),
            },
            "import_component" => match self.import_component(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "remove_component" => match self.remove_component(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "component_module" => match self.component_module(arguments) {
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
            "save_page" => match self.save_page(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "list_pages" => {
                ToolOutcome::text(json!({ "pages": pages::list(&self.paths) }).to_string())
            }
            "get_page" => match self.get_page(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "delete_page" => match self.delete_page(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "export_site" => match self.export_site(arguments) {
                Ok(value) => ToolOutcome::text(value.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "export_page" => match self.export_page(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "preview_url" => match self.preview_url(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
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
            "svelte_file_write" => match svelte_pages::write(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "svelte_build" => match svelte_pages::build(arguments, &self.paths) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "svelte_components_list" => match svelte_components::list(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "svelte_component_manifest_write" => match svelte_components::write_manifest(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "list_files" => {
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
                ToolOutcome::text(status_json(&self.engine, self.preview.as_ref()).to_string())
            }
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
            "publish_project" => match self.publish_project(arguments) {
                Ok(output) => output,
                Err(error) => ToolOutcome::error(error),
            },
            "export_project_source" => match self.export_project_source(arguments) {
                Ok(output) => output,
                Err(error) => ToolOutcome::error(error),
            },
            "export_aot_source" => match self.export_aot_source(arguments) {
                Ok(output) => output,
                Err(error) => ToolOutcome::error(error),
            },
            "page_preview_image" => match self.page_preview_image(arguments) {
                Ok(output) => output,
                Err(error) => ToolOutcome::error(error),
            },
            "project_create" => match self.edit.project_create(&self.paths, arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "page_add" => match self.edit.page_add(&self.paths, arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "table_add" => match self.edit.table_add(&self.paths, arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "page_export" => {
                let runtime = arguments.get("format").and_then(Value::as_str) == Some("runtime");
                if runtime {
                    match self
                        .edit
                        .page_export_runtime_zip(&self.paths, &self.engine, arguments)
                        .and_then(|bytes| self.write_blob(&bytes, "webxui-runtime.zip", "application/zip"))
                    {
                        Ok(outcome) => outcome,
                        Err(error) => ToolOutcome::error(error),
                    }
                } else {
                    match self.edit.page_export(&self.paths, &self.engine, arguments) {
                        Ok(output) => ToolOutcome::text(output.to_string()),
                        Err(error) => ToolOutcome::error(error),
                    }
                }
            },
            "page_outline" => match self.edit.outline(&self.paths, arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "page_context" => match self.edit.context(&self.paths, arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "page_apply" => {
                let workspace_engine = match self.workspace_engine(arguments) {
                    Ok(engine) => engine,
                    Err(error) => return ToolOutcome::error(error),
                };
                let engine = workspace_engine.as_ref().unwrap_or(&self.engine);
                match self.edit.page_apply(&self.paths, engine, arguments) {
                    Ok(output) => {
                        if output
                            .get("installedComponents")
                            .and_then(Value::as_array)
                            .is_some_and(|items| !items.is_empty())
                        {
                            self.export_engine = None;
                            self.export_version = None;
                        }
                        ToolOutcome::text(output.to_string())
                    }
                    Err(error) => ToolOutcome::error(error),
                }
            }
            "page_propose" => match self.page_propose(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "draft_open" => match self.edit.open(&self.paths, arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "draft_apply" => {
                let workspace_engine = match self.workspace_engine(arguments) {
                    Ok(engine) => engine,
                    Err(error) => return ToolOutcome::error(error),
                };
                let engine = workspace_engine.as_ref().unwrap_or(&self.engine);
                match self.edit.apply(engine, arguments) {
                    Ok(output) => ToolOutcome::text(output.to_string()),
                    Err(error) => ToolOutcome::error(error),
                }
            }
            "draft_undo" => match self.edit.undo(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "draft_commit" => match self.edit.commit(&self.paths, &self.engine, arguments) {
                Ok(output) => {
                    if output
                        .get("installedComponents")
                        .and_then(Value::as_array)
                        .is_some_and(|items| !items.is_empty())
                    {
                        self.export_engine = None;
                        self.export_version = None;
                    }
                    ToolOutcome::text(output.to_string())
                }
                Err(error) => ToolOutcome::error(error),
            },
            "draft_discard" => match self.edit.discard(arguments) {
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
            name if workbench::CAPABILITIES.contains(&name) => {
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

    fn status(&self) -> Option<String> {
        let status = self.engine.status();
        Some(format!(
            "engine={} renders={} components={}",
            if status.ready { "ready" } else { "cold" },
            status.renders,
            status.components
        ))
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

impl Webui {
    /// 为一个发布后台任务构造隔离的 Webui 快照：Engine 是共享 worker 池的
    /// 廉价克隆，导出状态/缓存/临时目录各自独立，避免与主插件线程互相覆盖。
    fn publish_snapshot(&self) -> Result<(Webui, PathBuf), String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let parent = self
            .exports_dir
            .parent()
            .ok_or_else(|| "发布导出目录缺少父目录".to_string())?;
        let base = parent.join(format!("publish-task-{}-{stamp}", std::process::id()));
        let exports_dir = base.join("exports");
        let export_cache_dir = base.join("export-cache");
        std::fs::create_dir_all(&exports_dir)
            .map_err(|error| format!("创建发布导出目录失败：{error}"))?;
        std::fs::create_dir_all(&export_cache_dir)
            .map_err(|error| format!("创建发布缓存目录失败：{error}"))?;
        Ok((
            Webui {
                engine: self.engine.clone(),
                workbench: self.workbench.clone(),
                paths: self.paths.clone(),
                preview: None,
                export_engine: None,
                export_version: None,
                ui_pack_revision: self.ui_pack_revision.clone(),
                exports_dir,
                export_cache_dir,
                peer: self.peer.clone(),
                config_path: self.config_path.clone(),
                edit: EditService::new(),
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
        let task = match self.workbench.spawn_task("workbench.publish", None, move |_context| {
            let _gate = PublishGateGuard(gate_key);
            let pending_publish = arguments
                .get("pending_id")
                .and_then(Value::as_str)
                .is_some();
            let result = if pending_publish {
                match workbench::begin_pending_publish(&snapshot.workbench, &arguments) {
                    Ok(_) => match capability.as_str() {
                        "publish_app" => snapshot.publish_app(&arguments),
                        "publish_workspace" => snapshot.publish_workspace(&arguments),
                        _ => snapshot.publish_unified(&arguments),
                    },
                    Err(error) => Err(error),
                }
            } else {
                match capability.as_str() {
                    "publish_app" => snapshot.publish_app(&arguments),
                    "publish_workspace" => snapshot.publish_workspace(&arguments),
                    _ => snapshot.publish_unified(&arguments),
                }
            };
            if pending_publish {
                match &result {
                    Ok(value) => {
                        if let Err(error) = workbench::finish_pending_publish(
                            &snapshot.workbench,
                            &arguments,
                            value,
                        ) {
                            log_error!("finish pending release: {error}");
                        }
                    }
                    Err(error) => {
                        if let Err(mark_error) = workbench::fail_pending_publish(
                            &snapshot.workbench,
                            &arguments,
                            error,
                        ) {
                            log_error!("mark pending release failed: {mark_error}");
                        }
                    }
                }
            }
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

    fn page_propose(&mut self, arguments: &Value) -> Result<Value, String> {
        let mut args = arguments.clone();
        if args.get("format").is_none() {
            if let Ok(config) = refine_config::RefineConfig::load(self.config_path.as_deref()) {
                args["format"] = json!(config.format);
            }
        }
        let workspace_engine = self.workspace_engine(&args)?;
        let engine = workspace_engine.as_ref().unwrap_or(&self.engine);
        self.edit.propose(&self.paths, engine, &self.peer, &args)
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
    fn render(&mut self, arguments: &Value) -> Result<Value, String> {
        let title = arguments.get("title").and_then(Value::as_str);
        let snapshot = match arguments.get("snapshot") {
            Some(Value::String(text)) => text.clone(),
            Some(value @ Value::Object(_)) => value.to_string(),
            Some(_) => return Err("snapshot 必须是 A2UI 对象或它的 JSON 字符串".to_string()),
            None => {
                let name = arguments
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("给 name（{}）或 snapshot", page_names()))?;
                let page = page(name)
                    .ok_or_else(|| format!("没有这个页面：{name}；可用：{}", page_names()))?;
                page.snapshot.to_string()
            }
        };
        let responsive = responsive_json(arguments.get("responsive"))?;
        let tokens = tokens_json(arguments.get("tokens"))?;
        let output =
            self.engine
                .render_with(&snapshot, title, responsive.as_deref(), tokens.as_deref())?;
        // The host caps one protocol frame at 1 MiB; JSON-escaping the document
        // inflates it further, so refuse oversized pages instead of truncating
        // the frame and wedging the channel.
        if output.html.len() > MAX_RESULT_BYTES {
            return Err(format!(
                "渲染结果 {} B 超过 {} B 上限；缩小 snapshot 的文本/列表数据",
                output.html.len(),
                MAX_RESULT_BYTES
            ));
        }
        Ok(json!({
            "title": output.title,
            "html": output.html,
            "bytes": output.html.len(),
            "cssBytes": output.css_bytes,
            "bodyBytes": output.body_bytes,
            "components": output.components,
            "cssMissing": output.css_missing,
            "ms": round1(output.ms),
        }))
    }

    /// 页面编辑在 workspace 模式下把项目内组件临时加入 catalog，避免为每个组件先全局安装。
    fn workspace_engine(&self, arguments: &Value) -> Result<Option<Engine>, String> {
        let Some(root) = arguments.get("workspace").and_then(Value::as_str) else {
            return Ok(None);
        };
        let Some(data) = crate::standard_project::prepare_components_data(
            std::path::Path::new(root),
            self.temp_dir.as_deref(),
        )?
        else {
            return Ok(None);
        };
        let paths = components::Paths {
            web: self.paths.web.clone(),
            data,
        };
        Ok(Some(Engine::spawn_pool(paths, Engine::worker_count())?))
    }

    fn components_json(&mut self) -> Result<String, String> {
        let list = self.engine.list()?;
        Ok(json!({
            "builtin": list.builtin,
            "imported": list.imported,
            "count": list.components,
            "dataDir": self.paths.components_dir().display().to_string(),
        })
        .to_string())
    }

    /// Import a `.zip` component package. It is compiled first; only a package
    /// Svelte accepts both server- and client-side reaches the data dir.
    fn import_component(&mut self, arguments: &Value) -> Result<Value, String> {
        let blob = svcd_plugin::blob::blob_argument(arguments, "archive")?.ok_or_else(|| {
            "import_component 需要 archive（先 uploadBlob，再传 $blob）".to_string()
        })?;
        let mut file = blob.open()?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|error| format!("读取组件包失败：{error}"))?;
        if bytes.len() > MAX_ARCHIVE_BYTES {
            return Err(format!(
                "组件包 {} B 超过 {} B 上限",
                bytes.len(),
                MAX_ARCHIVE_BYTES
            ));
        }
        let builtin = self.engine.list()?.builtin;
        let package = components::extract(&bytes, &builtin)?;
        self.engine.validate(&package.source, &package.catalog)?;
        let target = components::install(&self.paths, &package)?;
        self.engine.reload()?;
        // 导出 worker 在创建时缓存了组件源码与 catalog；组件安装/更新后必须重建，
        // 否则 AOT 预览/导出会继续用旧源码（例如更新后的 AI 组件不生效）。
        self.export_engine = None;
        self.export_version = None;
        Ok(json!({
            "name": package.name,
            "title": package.title,
            "description": package.description,
            "sourceBytes": package.source.len(),
            "path": target.display().to_string(),
        }))
    }

    fn remove_component(&mut self, arguments: &Value) -> Result<Value, String> {
        let name = arguments
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "remove_component 需要 name".to_string())?;
        components::remove(&self.paths, name)?;
        self.engine.reload()?;
        self.export_engine = None;
        self.export_version = None;
        Ok(json!({ "name": name, "removed": true }))
    }

    /// Compile one imported component for the browser. `runtimeBase` is the
    /// editor's `editor/rt/` URL; the modules import their Svelte runtime from
    /// there so they share the editor's runtime instance.
    fn component_module(&mut self, arguments: &Value) -> Result<Value, String> {
        let name = arguments
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "component_module 需要 name".to_string())?;
        let runtime_base = arguments
            .get("runtimeBase")
            .and_then(Value::as_str)
            .ok_or_else(|| "component_module 需要 runtimeBase".to_string())?;
        let module = self.engine.module(name, runtime_base)?;
        Ok(json!({
            "name": name,
            "implementation": module.implementation,
            "adapter": module.adapter,
            "css": module.css,
        }))
    }

    /// Read-only UI Pack index for the editor (enabled installed plugins only).
    fn ui_pack_index(&mut self) -> Result<Value, String> {
        let root = ui_packs::plugins_root_from_env()
            .ok_or_else(|| "宿主没有提供插件目录（SVCD_PLUGIN_DIR）".to_string())?;
        let index = svelte_ui_packs::index(&root);
        self.ui_pack_revision = index
            .get("revision")
            .and_then(Value::as_str)
            .map(str::to_string);
        Ok(index)
    }

    /// 把一个已安装 Svelte UI Pack 的组件目录安装进项目 `webxui/components/<Name>/`；
    /// 编译/预览由项目自己的 Vite 构建完成，不再有 QuickJS pack 编译。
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
        let plugins_root = ui_packs::plugins_root_from_env()
            .ok_or_else(|| "宿主没有提供插件目录（SVCD_PLUGIN_DIR）".to_string())?;
        let pack = svelte_ui_packs::resolve_pack(&plugins_root, plugin_id, &pack_id, &pack_version)?;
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
            return self.publish_workspace_plan(arguments, workspace);
        }
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "publish_plan 需要 id 或 workspace".to_string())?;
        let file = files::get(&self.paths, id)?;
        let raw = arguments
            .get("app")
            .cloned()
            .or_else(|| file.get("app").cloned())
            .unwrap_or_else(|| json!({}));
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
        let mut app = old_app.clone();
        app["version"] = json!(next_version);

        let temp = temp_dir()?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0);
        let export_root = temp.join(format!("publish-{id}-{stamp}"));
        std::fs::create_dir_all(&export_root)
            .map_err(|error| format!("创建 {} 失败：{error}", export_root.display()))?;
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
                    let guard = crate::standard_project::prepare_build(&project_root, &app)?;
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
                    // 标准本地发布：前端由项目内 Vite 构建（build.sh 执行）写入
                    // package/payload/web；WebXUI 不再用 QuickJS/AOT 导出或覆盖该目录。
                    _standard_guard = Some(guard);
                    (project_root.to_string_lossy().to_string(), vec![platform])
                } else {
                    let mut export_args = arguments.clone();
                    export_args["app"] = app.clone();
                    if let Some(object) = export_args.as_object_mut() {
                        object.remove("build");
                    }
                    export_args["outDir"] = json!(export_root.to_string_lossy());
                    let output = if standard {
                        self.export_project_source(&export_args)?
                    } else {
                        self.publish_project(&export_args)?
                    };
                    let text = match output {
                        ToolOutcome::Text(text) => text,
                        ToolOutcome::Blob { .. } => {
                            return Err("导出应用工程意外返回了 blob".to_string())
                        }
                        ToolOutcome::Error(error) => return Err(error),
                    };
                    let exported: Value = serde_json::from_str(&text)
                        .map_err(|error| format!("导出结果不是 JSON：{error}"))?;
                    let project_dir = exported
                        .get("path")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "导出应用工程没有返回目录".to_string())?
                        .to_string();
                    if standard {
                        // 旧的标准导出路径（远程/兼容）仍把 AOT 前端产物放进 payload/web。
                        let aot_root = PathBuf::from(&project_dir)
                            .join("webxui")
                            .join("targets")
                            .join("aot");
                        if aot_root.is_dir() {
                            for (relative, bytes) in read_tree(&aot_root)? {
                                let target = PathBuf::from(&project_dir)
                                    .join("package")
                                    .join("payload")
                                    .join("web")
                                    .join(&relative);
                                if let Some(parent) = target.parent() {
                                    std::fs::create_dir_all(parent)
                                        .map_err(|error| error.to_string())?;
                                }
                                std::fs::write(&target, bytes)
                                    .map_err(|error| format!("写入 {} 失败：{error}", target.display()))?;
                            }
                        }
                    }
                    let platforms: Vec<String> = exported
                        .get("platforms")
                        .and_then(Value::as_array)
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    (project_dir, platforms)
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
        result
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
                crate::standard_project::install_builtin_components(&root, &self.paths)?;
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

    /// 预览图片：先把当前页（文件或草稿）渲染为静态 HTML，先用桌面 WebView2
    /// （未接入时回退）再用 Obscura 截图；都没有则跳过，不阻塞编辑。
    fn page_preview_image(&mut self, arguments: &Value) -> Result<ToolOutcome, String> {
        let Some(preview) = self.preview.as_ref() else {
            return Ok(ToolOutcome::text(
                json!({
                    "available": false,
                    "skipped": true,
                    "provider": "none",
                    "reason": "预览服务没有启动"
                })
                .to_string(),
            ));
        };
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "page_preview_image 需要 id".to_string())?
            .to_string();
        let mut export_args = json!({ "id": id, "format": "aot" });
        for key in ["editId", "page"] {
            if let Some(value) = arguments.get(key) {
                export_args[key] = value.clone();
            }
        }
        let exported = self
            .edit
            .page_export(&self.paths, &self.engine, &export_args)?;
        let html = exported
            .get("html")
            .and_then(Value::as_str)
            .ok_or_else(|| "预览渲染没有返回 html".to_string())?
            .to_string();
        let page_name = exported
            .get("page")
            .and_then(Value::as_str)
            .unwrap_or("page")
            .to_string();
        let width = arguments
            .get("width")
            .and_then(Value::as_u64)
            .unwrap_or(1280)
            .clamp(320, 3840);
        let height = arguments
            .get("height")
            .and_then(Value::as_u64)
            .unwrap_or(800)
            .clamp(200, 4320);
        let cache_key = preview_cache_key(&html, width, height);
        let temp = self
            .temp_dir
            .as_deref()
            .ok_or_else(|| "宿主没有临时目录环境变量 SVCD_TEMP_DIR".to_string())?;
        if let Some(bytes) = preview_cache_lookup(cache_key) {
            return write_png_blob(temp, &page_name, &bytes);
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default();
        let export_id = format!("preview-{stamp}");
        let dir = self.exports_dir.join(&export_id);
        std::fs::create_dir_all(&dir)
            .map_err(|error| format!("创建预览目录失败：{error}"))?;
        std::fs::write(dir.join("index.html"), html.as_bytes())
            .map_err(|error| format!("写预览页失败：{error}"))?;
        let url = format!("{}/aot/{}/", preview.base, export_id);
        let mut desktop_error: Option<String> = None;
        let desktop_available = temp.join("svcd-desktop-capture.json").is_file();
        if crate::preview::choose_preview_provider(desktop_available, true) == Some("webview2") {
            match try_desktop_preview_image(temp, &url, width, height) {
                Ok(Some(bytes)) => {
                    let _ = std::fs::remove_dir_all(&dir);
                    preview_cache_store(cache_key, &bytes);
                    return write_png_blob(temp, &page_name, &bytes);
                }
                Ok(None) => {}
                Err(error) => desktop_error = Some(error),
            }
        }
        let unavailable = |reason: String| -> ToolOutcome {
            let _ = std::fs::remove_dir_all(&dir);
            let reason = match &desktop_error {
                Some(desktop) => {
                    format!("桌面 WebView2 截图不可用：{desktop}；Obscura 截图不可用：{reason}")
                }
                None => reason,
            };
            ToolOutcome::text(
                json!({
                    "available": false,
                    "skipped": true,
                    "provider": "none",
                    "reason": reason
                })
                .to_string(),
            )
        };
        let shot = match self.peer.call_with_timeout(
            "obscura",
            "screenshot",
            json!({
                "url": url,
                "mode": "viewport",
                "width": width,
                "height": height
            }),
            Duration::from_secs(60),
        ) {
            Ok(value) => value,
            Err(error) => return Ok(unavailable(format!("Obscura 不可用：{error}"))),
        };
        let parsed = match peer_json(shot) {
            Ok(value) => value,
            Err(error) => return Ok(unavailable(format!("Obscura 截图失败：{error}"))),
        };
        let file = parsed
            .get("file")
            .and_then(Value::as_str)
            .or_else(|| {
                parsed
                    .get("files")
                    .and_then(Value::as_array)
                    .and_then(|files| files.first())
                    .and_then(Value::as_str)
            });
        let Some(file) = file else {
            return Ok(unavailable("Obscura 没有返回截图文件".to_string()));
        };
        let bytes = match std::fs::read(file) {
            Ok(bytes) => bytes,
            Err(error) => return Ok(unavailable(format!("读取截图失败：{error}"))),
        };
        let _ = std::fs::remove_dir_all(&dir);
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err("截图结果不是 PNG".to_string());
        }
        preview_cache_store(cache_key, &bytes);
        write_png_blob(temp, &page_name, &bytes)
    }

    /// 导出可编辑的 AOT 源码工程；工程自带构建器，产物与编辑器 AOT 导出一致。
    fn export_aot_source(&self, arguments: &Value) -> Result<ToolOutcome, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "export_aot_source 需要 id".to_string())?;
        let entries = source_export::build_entries(&self.paths, &self.engine, id)?;
        let bytes = crate::export_zip::build_zip(&entries)?;
        self.write_blob(&bytes, "webxui-source.zip", "application/zip")
    }

    /// 导出可继续开发的 spk 源码工程：标准插件目录 + webxui 源 + aot/runtime 目标。
    fn export_project_source(&mut self, arguments: &Value) -> Result<ToolOutcome, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "export_project_source 需要 id".to_string())?
            .to_string();
        let file = files::get(&self.paths, &id)?;
        let raw = arguments
            .get("app")
            .cloned()
            .or_else(|| file.get("app").cloned())
            .unwrap_or_else(|| json!({}));
        let (app, errors) = publish::normalize_meta(&file, &raw);
        if !errors.is_empty() {
            return Err(format!("应用元数据不完整：{}", errors.join("；")));
        }
        let app_id = app
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "应用缺少 id".to_string())?
            .to_string();
        let name = app
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&app_id)
            .to_string();
        let version = app
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("0.1.0")
            .to_string();
        let desc = app
            .get("desc")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("{name} · WebXUI 导出的应用插件"));
        let entry_page = app
            .get("entryPage")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let host = publish_platform_host();
        let platforms: Vec<String> = match host {
            Some(host) => vec![host],
            None => publish::PLATFORMS.iter().map(|value| value.to_string()).collect(),
        };
        let pretty = |value: &Value| -> Vec<u8> {
            let mut text = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
            text.push('\n');
            text.into_bytes()
        };

        // AOT/runtime 目标：无页面（headless）标准插件跳过前端站点导出。
        let (aot_files, runtime_files) = if entry_page.is_empty() {
            (Vec::new(), Vec::new())
        } else {
            let export_args = json!({ "file": id, "entryPage": entry_page });
            let export = self.export_site(&export_args)?;
            let export_id = export
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| "AOT 导出没有返回 id".to_string())?
                .to_string();
            let aot_files = read_tree(&self.exports_dir.join(&export_id))?;
            let runtime_files = self.edit.project_export_runtime_entries(
                &self.paths,
                &self.engine,
                &json!({ "id": id, "entryPage": entry_page }),
            )?;
            (aot_files, runtime_files)
        };

        let cargo = format!(
            "[package]\nname = \"{app_id}\"\nversion = \"{version}\"\nedition = \"2021\"\npublish = false\n\n[dependencies]\nsvcd-plugin = {{ path = \"../../sdk/rust\" }}\nserde_json = \"1\"\n\n[[bin]]\nname = \"{app_id}\"\npath = \"src/main.rs\"\n"
        );
        let main_rs = r#"//! WebXUI 导出的应用插件：在前端页面之外补上你的后台能力。
//!
//! 改 `call()` 与 `package/manifest.json` 的 capabilities，然后运行：
//!   ./build.sh aot
//!   ./build.sh runtime

use serde_json::{json, Value};
use svcd_plugin::{serve, Context, Exit, Plugin, ToolOutcome};

struct App;

impl Plugin for App {
    const CAPABILITIES: &'static [&'static str] = &["ping"];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            "ping" => {
                let message = arguments
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("pong");
                ToolOutcome::text(json!({ "ok": true, "message": message }).to_string())
            }
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }
}

fn main() -> Exit {
    let context = Context::from_env();
    serve(context, App)
}
"#;
        let build_sh = r#"#!/bin/sh
# 用法：./build.sh [aot|runtime]
# 生成 package/payload/web（有页面时）后调用 plugin-tools build 打包标准 spk。
set -eu
DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
TARGET=${1:-aot}
case "$TARGET" in
  aot|runtime) ;;
  *) echo "用法: ./build.sh [aot|runtime]" >&2; exit 2 ;;
esac
rm -rf "$DIR/package/payload/web"
if [ -d "$DIR/webxui/targets/$TARGET" ]; then
  mkdir -p "$DIR/package/payload/web"
  cp -R "$DIR/webxui/targets/$TARGET/." "$DIR/package/payload/web/"
fi
exec plugin-tools build --dir "$DIR"
"#;
        let readme = format!(
            "# {name}\n\nWebXUI 导出的可开发 spk 插件工程，无 Node 构建依赖。\n\n- `webxui/project.json`：项目源（页面、表、元数据）\n- `webxui/assets/`：项目资源\n- `webxui/targets/aot/`：预生成 AOT 站点\n- `webxui/targets/runtime/`：预生成入口页 A2UI runtime 站点\n- `src/main.rs`、`package/manifest.json`：你的后台能力代码与声明（二次导出不会覆盖）\n\n在 `plugins/plugins/<id>/` 下构建：\n\n```sh\n./build.sh aot      # 使用 AOT 前端产物并打包 spk\n./build.sh runtime  # 使用 A2UI runtime 前端产物并打包 spk\n```\n\n需要本机 `plugin-tools` 与 Rust 工具链；`svcd-plugin` 依赖按 plugins 仓布局 `../../sdk/rust`。\n"
        );
        let mut manifest = json!({
            "schema": 1,
            "id": app_id,
            "name": name,
            "version": version,
            "desc": desc,
            "protocol": 1,
            "exec": { "path": format!("payload/bin/{app_id}"), "ready": "notify" },
            "capabilities": [{
                "name": "ping",
                "effect": "read",
                "desc": "示例能力：回显 message，用于验证插件协议",
                "inputSchema": {
                    "type": "object",
                    "properties": { "message": { "type": "string" } },
                    "additionalProperties": false
                }
            }]
        });
        if !entry_page.is_empty() {
            manifest["ui"] = json!({ "type": "web", "entry": "index.html" });
        }

        let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
        entries.push((
            ".plugin.json".into(),
            pretty(&json!({
                "name": app_id,
                "language": "rust",
                "platforms": platforms,
                "variants": []
            })),
        ));
        entries.push((
            "build.json".into(),
            pretty(&json!({
                "build": {
                    "command": ["cargo", "build", "--release", "--target", "{platform}"],
                    "artifact": "target/{platform}/release/{name}"
                }
            })),
        ));
        entries.push(("Cargo.toml".into(), cargo.into_bytes()));
        entries.push(("src/main.rs".into(), main_rs.as_bytes().to_vec()));
        entries.push(("build.sh".into(), build_sh.as_bytes().to_vec()));
        entries.push(("README.md".into(), readme.into_bytes()));
        entries.push((".gitignore".into(), b"target/\ndist/\npackage/payload/web/\n".to_vec()));
        entries.push(("package/manifest.json".into(), pretty(&manifest)));
        entries.push((
            "webxui/project.json".into(),
            pretty(&file),
        ));
        let assets_dir = crate::assets::assets_dir(&self.paths, &id);
        if assets_dir.is_dir() {
            for (path, bytes) in read_tree(&assets_dir)? {
                entries.push((format!("webxui/assets/{path}"), bytes));
            }
        }
        for (path, bytes) in &aot_files {
            entries.push((format!("webxui/targets/aot/{path}"), bytes.clone()));
        }
        for (path, bytes) in &runtime_files {
            entries.push((format!("webxui/targets/runtime/{path}"), bytes.clone()));
        }

        if let Some(out) = arguments.get("outDir").and_then(Value::as_str) {
            let out_path = PathBuf::from(out);
            if !out_path.is_absolute() {
                return Err("outDir 必须是绝对路径".to_string());
            }
            std::fs::create_dir_all(&out_path)
                .map_err(|error| format!("创建 {}: {error}", out_path.display()))?;
            // 二次导出同步 webxui/ 与生成目标，但保留用户写过的后台代码与声明。
            let preserved = preserve_source_files(&out_path.join(&app_id))?;
            let target = publish::write_project_dir(&out_path, &app_id, &entries)?;
            restore_source_files(&target, &preserved)?;
            let preserved_paths: Vec<String> =
                preserved.iter().map(|(path, _)| path.clone()).collect();
            return Ok(ToolOutcome::text(
                json!({
                    "ok": true,
                    "appId": app_id,
                    "path": target.to_string_lossy(),
                    "targets": ["aot", "runtime"],
                    "entryPage": entry_page,
                    "platforms": platforms,
                    "files": entries.len(),
                    "preserved": preserved_paths,
                    "note": "在 plugins 仓的 plugins/<id>/ 下运行 build.sh [aot|runtime] 构建 spk"
                })
                .to_string(),
            ));
        }
        let zip = publish::zip_project(&app_id, &entries)?;
        let temp = temp_dir()?;
        let mut writer = svcd_plugin::blob::BlobWriter::create_in(
            &temp,
            &format!("{app_id}-source.zip"),
            "application/zip",
        )?;
        writer
            .write_all(&zip)
            .map_err(|error| format!("写源码工程 zip 失败: {error}"))?;
        Ok(writer.finish())
    }

    /// 发布导出：检查 -> 取 flow 定义 -> 取依赖 .spk -> 渲染 AOT -> 写工程/zip。
    fn publish_project(&mut self, arguments: &Value) -> Result<ToolOutcome, String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "publish_project 需要 id".to_string())?
            .to_string();
        let mode = arguments
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("thin");
        if mode != "thin" && mode != "fat" {
            return Err(format!("不支持的包形态：{mode}（只能 thin 或 fat）"));
        }
        let file = files::get(&self.paths, &id)?;
        let raw = arguments
            .get("app")
            .cloned()
            .or_else(|| file.get("app").cloned())
            .unwrap_or_else(|| json!({}));
        let descriptors = self.descriptors_for(arguments)?;
        let planned = publish::plan(&file, &raw, &descriptors);
        if planned.get("ok").and_then(Value::as_bool) != Some(true) {
            let errors = planned
                .get("errors")
                .and_then(Value::as_array)
                .map(|rows| {
                    rows.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            return Err(format!(
                "发布前检查未通过：\n{}",
                if errors.is_empty() {
                    "未知错误".to_string()
                } else {
                    errors.join("\n")
                }
            ));
        }
        let app = planned.get("app").cloned().unwrap_or(Value::Null);
        let app_id = app
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "应用缺少 id".to_string())?
            .to_string();
        let platforms: Vec<String> = planned
            .get("platforms")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if platforms.is_empty() {
            return Err("没有共同平台：依赖闭包的平台交集为空".to_string());
        }

        let mut flows: Vec<(String, Value)> = Vec::new();
        let flow_ids: Vec<String> = planned
            .get("flows")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| row.get("id").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let plugin_ids: Vec<String> = planned
            .get("dependencies")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| row.get("id").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if let Some(rows) = planned.get("flows").and_then(Value::as_array) {
            for row in rows {
                let flow_id = row
                    .get("id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "计划里的 flow 缺少 id".to_string())?
                    .to_string();
                let definition = self.flow_definition(&flow_id, arguments)?;
                let bindings = row.get("bindings").cloned().unwrap_or_else(|| json!({}));
                let mut fixed = publish::fix_flow_bindings(&definition, &bindings)?;
                publish::namespace_flow(&mut fixed, &app_id, &plugin_ids, &flow_ids)?;
                flows.push((flow_id, fixed));
            }
        }

        let mut packages: Vec<publish::ResolvedPackage> = Vec::new();
        let mut missing: Vec<String> = Vec::new();
        let provided = arguments
            .get("packages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if let Some(rows) = planned.get("requirements").and_then(Value::as_array) {
            for row in rows {
                let dep_id = row.get("id").and_then(Value::as_str).unwrap_or("");
                let dep_version = row.get("version").and_then(Value::as_str).unwrap_or("");
                let platform = row.get("platform").and_then(Value::as_str).unwrap_or("");
                let mut resolved: Option<publish::ResolvedPackage> = None;
                let mut failure: Option<String> = None;
                let local = provided_package(
                    arguments,
                    &provided,
                    dep_id,
                    dep_version,
                    platform,
                );
                if mode == "thin" {
                    // 精简包安装时会从商店下载组件并按 sha256 校验；锁必须取商店
                    // 实际提供的归档，不能拿本机重新构建的包（同 version 也可能
                    // 哈希不同）。商店不可用或组件未上架时再退回本机包。
                    match self.resolve_package(dep_id, dep_version, platform) {
                        Ok(package) => resolved = Some(package),
                        Err(store_error) => match local {
                            Ok(Some(package)) => resolved = Some(package),
                            Ok(None) => failure = Some(store_error),
                            Err(error) => {
                                failure = Some(format!("{store_error}；{error}"));
                            }
                        },
                    }
                } else {
                    match local {
                        Ok(Some(package)) => resolved = Some(package),
                        Ok(None) => match self.resolve_package(dep_id, dep_version, platform) {
                            Ok(package) => resolved = Some(package),
                            Err(error) => failure = Some(error),
                        },
                        Err(error) => failure = Some(error),
                    }
                }
                match (resolved, failure) {
                    (Some(package), _) => packages.push(package),
                    (None, Some(error)) => {
                        missing.push(format!("{dep_id}@{dep_version} ({platform})：{error}"));
                    }
                    (None, None) => {}
                }
            }
        }
        if !missing.is_empty() {
            return Err(format!(
                "缺少依赖组件，发布已中止：\n{}",
                missing.join("\n")
            ));
        }

        let namespace = json!({
            "app": app_id,
            "plugins": plugin_ids,
            "flows": flow_ids,
        });
        let entry_page = app
            .get("entryPage")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mut export_args = json!({ "file": id, "namespace": namespace });
        if !entry_page.is_empty() {
            export_args["entryPage"] = json!(entry_page);
        }
        let export = self.export_site(&export_args)?;
        let export_id = export
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| "AOT 导出没有返回 id".to_string())?;
        let mut payload = read_tree(&self.exports_dir.join(export_id))?;
        let project_migrations = crate::tables::project_migrations(&file);
        let hooks = if !project_migrations.is_empty() && plugin_ids.iter().any(|dep| dep == "turso") {
            let database = publish::published_database(&app_id);
            publish::post_install_hook(&database, &project_migrations)
        } else {
            None
        };

        let icon_name = app.get("icon").and_then(Value::as_str).unwrap_or("");
        let icon: Option<(String, Vec<u8>)> = if icon_name.is_empty() {
            None
        } else {
            let stored = icon_name
                .rsplit("/assets/")
                .next()
                .unwrap_or(icon_name)
                .trim_matches('/');
            if !crate::assets::valid_stored(stored) {
                return Err(format!("图标资源名不合法：{icon_name}"));
            }
            let path = crate::assets::assets_dir(&self.paths, &id).join(stored);
            match std::fs::read(&path) {
                Ok(bytes) => Some((stored.to_string(), bytes)),
                // 旧资产被清理后 app.icon 可能还指向已删除文件；发布时按无图标处理。
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => {
                    return Err(format!("读取图标 {}: {error}", path.display()));
                }
            }
        };

        let entries = publish::render_project(
            &app,
            mode,
            &platforms,
            &flows,
            &packages,
            &payload,
            icon.as_ref()
                .map(|(name, bytes)| (name.as_str(), bytes.as_slice())),
            hooks,
        )?;

        if let Some(out) = arguments.get("outDir").and_then(Value::as_str) {
            let out_path = PathBuf::from(out);
            if !out_path.is_absolute() {
                return Err("outDir 必须是绝对路径".to_string());
            }
            std::fs::create_dir_all(&out_path)
                .map_err(|error| format!("创建 {}: {error}", out_path.display()))?;
            let target = publish::write_project_dir(&out_path, &app_id, &entries)?;
            let dep_ids: Vec<String> = packages
                .iter()
                .map(|package| {
                    format!(
                        "{}@{} ({})",
                        package.id, package.version, package.platform
                    )
                })
                .collect();
            let mut result = json!({
                "ok": true,
                "appId": app_id,
                "mode": mode,
                "path": target.to_string_lossy(),
                "platforms": platforms,
                "entryPage": entry_page,
                "flows": flows.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(),
                "packages": dep_ids,
                "files": entries.len(),
            });
            if arguments.get("build").and_then(Value::as_bool) == Some(true) {
                result["build"] = run_plugin_tools_build(&target)?;
            }
            return Ok(ToolOutcome::text(result.to_string()));
        }

        let temp = temp_dir()?;
        let zip = publish::zip_project(&app_id, &entries)?;
        let mut writer = svcd_plugin::blob::BlobWriter::create_in(
            &temp,
            &format!("{app_id}-{mode}.zip"),
            "application/zip",
        )?;
        writer
            .write_all(&zip)
            .map_err(|error| format!("写发布 zip 失败: {error}"))?;
        Ok(writer.finish())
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

    fn save_page(&mut self, arguments: &Value) -> Result<Value, String> {
        let name = arguments
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "save_page 需要 name".to_string())?;
        let title = arguments.get("title").and_then(Value::as_str);
        let snapshot = arguments
            .get("snapshot")
            .filter(|value| value.is_object())
            .ok_or_else(|| "save_page 需要 snapshot 对象".to_string())?;
        pages::save(&self.paths, name, title, snapshot)
    }

    fn get_page(&mut self, arguments: &Value) -> Result<Value, String> {
        let name = arguments
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "get_page 需要 name".to_string())?;
        pages::get(&self.paths, name)
    }

    fn delete_page(&mut self, arguments: &Value) -> Result<Value, String> {
        let name = arguments
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "delete_page 需要 name".to_string())?;
        pages::remove(&self.paths, name)?;
        Ok(json!({ "name": name, "deleted": true }))
    }

    /// AOT export: the same static document `render` produces, returned as a
    /// file the editor can download. Saved pages can be exported by name.
    fn export_site(&mut self, arguments: &Value) -> Result<Value, String> {
        // 三种入参：file（整份文件的所有页）、snapshot（单页）、两者都没有就报错。
        let version = arguments.get("version").and_then(Value::as_u64);
        let navigation = match arguments.get("navigation").and_then(Value::as_str) {
            None | Some("hard") => None,
            Some("soft-document") => Some("soft-document"),
            Some(value) => return Err(format!("不支持的 navigation：{value}")),
        };
        let mut tokens = tokens_json(arguments.get("tokens"))?;
        let namespace = match arguments.get("namespace") {
            Some(value) if !value.is_null() => Some(publish::parse_namespace(value)?),
            _ => None,
        };
        let requested_entry = arguments
            .get("entryPage")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        let mut targets: Vec<(String, String, String, String, Option<String>)> = Vec::new();
        // 资源来源：当前文件读 live assets/；版本导出读版本冻结的 assets/。
        // workspace 直接读工作区 webxui/current.json（标准项目前端源）。
        let workspace = arguments
            .get("workspace")
            .and_then(Value::as_str)
            .map(PathBuf::from);
        let mut asset_owner: Option<String> = None;
        let mut asset_root: Option<PathBuf> = None;
        let file_arg = arguments.get("file").and_then(Value::as_str);
        let workspace_doc = match &workspace {
            Some(root) => {
                let path = root.join("webxui").join("current.json");
                let bytes = std::fs::read(&path)
                    .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
                let value: Value = serde_json::from_slice(&bytes)
                    .map_err(|error| format!("{} 不是 JSON：{error}", path.display()))?;
                Some(value)
            }
            None => None,
        };
        if file_arg.is_some() || workspace_doc.is_some() {
            // 带 version 就导出那一刻的冻结内容，否则导出当前文件/工作区。
            let (file, file_id) = if let Some(root) = &workspace {
                let doc = workspace_doc.clone().expect("workspace doc");
                let id = doc
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("workspace")
                    .to_string();
                tokens = tokens.or_else(|| doc.get("tokens").map(Value::to_string));
                asset_owner = Some(id.clone());
                asset_root = Some(root.join("webxui").join("assets"));
                (doc, id)
            } else {
                let file_id = file_arg.expect("file arg").to_string();
                let file = match version {
                    Some(value) => crate::files::get_version(&self.paths, &file_id, value)?,
                    None => crate::files::get(&self.paths, &file_id)?,
                };
                tokens = tokens.or_else(|| file.get("tokens").map(Value::to_string));
                asset_owner = Some(file_id.clone());
                asset_root = Some(match version {
                    Some(value) => crate::assets::version_assets_dir(
                        &crate::files::version_resources(&self.paths, &file_id, value),
                    ),
                    None => crate::assets::assets_dir(&self.paths, &file_id),
                });
                (file, file_id)
            };
            let pages = file
                .get("pages")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            // AOT 是静态文件：页面名 `aaabb` 必须落成 `aaabb.html`，否则硬导航会
            // 请求 `/aaabb` 而 404。入口页面落到 `index.html`（根路径 `/`），其余
            // 页面落到 `<name>.html`；先把整份文件里的页面链接改写成产物文件名。
            let names: Vec<String> = pages
                .iter()
                .filter_map(|page| page.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .collect();
            let entry_name = match requested_entry.as_deref() {
                // 没有显式入口时，名为 index 的页面是默认入口；否则第一页作入口。
                None => names
                    .iter()
                    .find(|name| name.as_str() == "index")
                    .cloned()
                    .or_else(|| names.first().cloned())
                    .unwrap_or_else(|| "page".to_string()),
                Some(name) if names.iter().any(|candidate| candidate == name) => name.to_string(),
                Some(name) => return Err(format!("入口页面不存在：{name}")),
            };
            let mut link_files: HashMap<String, String> = HashMap::new();
            link_files.insert(String::new(), "index.html".to_string());
            for name in &names {
                let file = if name == &entry_name {
                    "index.html".to_string()
                } else if name == "index" {
                    "page-index.html".to_string()
                } else {
                    format!("{name}.html")
                };
                link_files.insert(name.clone(), file);
            }
            for page in pages.iter() {
                let name = page
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("page")
                    .to_string();
                let title = page
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or(&name)
                    .to_string();
                let route = if name == entry_name {
                    "/".to_string()
                } else if name == "index" {
                    "/page-index".to_string()
                } else {
                    format!("/{name}")
                };
                if let Some(snapshot) = page.get("snapshot") {
                    let responsive = page.get("responsive").map(Value::to_string);
                    let mut rewritten = snapshot.clone();
                    rewrite_page_links(&mut rewritten, &link_files);
                    if let Some((app, plugins, flows)) = &namespace {
                        publish::namespace_database(
                            &mut rewritten,
                            &crate::tables::database_for(&file_id),
                            &publish::published_database(app),
                        );
                        publish::namespace_snapshot(&mut rewritten, app, plugins, flows)?;
                    }
                    targets.push((name, route, title, rewritten.to_string(), responsive));
                }
            }
            if targets.is_empty() {
                return Err("这个文件没有可导出的页面".to_string());
            }
        } else {
            let snapshot = snapshot_argument(arguments.get("snapshot"))
                .ok_or_else(|| "export_site 需要 file 或 snapshot".to_string())?;
            let name = arguments
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("page");
            let route = arguments
                .get("route")
                .and_then(Value::as_str)
                .unwrap_or("/");
            let title = arguments
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or(name);
            let mut snapshot = snapshot;
            if let Some((app, plugins, flows)) = &namespace {
                let mut value: Value = serde_json::from_str(&snapshot)
                    .map_err(|error| format!("export_site snapshot 不是合法 JSON：{error}"))?;
                publish::namespace_snapshot(&mut value, app, plugins, flows)?;
                snapshot = value.to_string();
            }
            targets.push((
                name.to_string(),
                route.to_string(),
                title.to_string(),
                snapshot,
                responsive_json(arguments.get("responsive"))?,
            ));
        }

        // 页面里的 /f/<id>/assets/<stored> 换成包内 media/<stored>，并把字节
        // 一起收进 zip；这样导出的站点离开插件数据目录也能显示图片。
        let asset_entries = match (asset_owner.as_deref(), asset_root.as_deref()) {
            (Some(owner), Some(root)) => rewrite_export_assets(&mut targets, owner, root)?,
            _ => Vec::new(),
        };
        let asset_stamp: String = asset_entries
            .iter()
            .map(|(stored, bytes)| format!("{stored}:{}", bytes.len()))
            .collect::<Vec<_>>()
            .join(",");

        // 版本导出读冻结组件目录；workspace 编译额外加载项目内 webxui/components。
        let project_components = match &workspace {
            Some(root) => crate::standard_project::prepare_components_data(
                root,
                self.temp_dir.as_deref(),
            )?,
            None => None,
        };
        let engine_paths = if let Some(data) = project_components {
            components::Paths {
                web: self.paths.web.clone(),
                data,
            }
        } else {
            match (file_arg, version) {
                (Some(file_id), Some(value)) => components::Paths {
                    web: self.paths.web.clone(),
                    data: crate::files::version_resources(&self.paths, file_id, value),
                },
                _ => self.paths.clone(),
            }
        };
        // 缓存键是稳定内容哈希：公开 id 故意混了时间/进程（防枚举），拿它做键
        // 永远命不中。标题/路由也进键；组件源码与插件构建时间也进键，否则改了
        // 组件或升级插件后同一份快照会命中旧产物。
        let components_stamp = components_fingerprint(&self.paths.web, &engine_paths.data);
        let build_stamp = build_stamp();
        let mut content_source: String = targets
            .iter()
            .map(|(name, route, title, snapshot, responsive)| {
                format!(
                    "{name}\u{0}{route}\u{0}{title}\u{0}{snapshot}\u{0}{}\u{0}{}\u{0}{}\u{0}{components_stamp}\u{0}{build_stamp}",
                    responsive.as_deref().unwrap_or(""),
                    tokens.as_deref().unwrap_or(""),
                    navigation.unwrap_or("hard")
                )
            })
            .collect();
        content_source.push('\u{0}');
        content_source.push_str(&asset_stamp);
        let content_key = stable_key(&content_source);
        let index_path = self
            .export_cache_dir
            .join(format!("{content_key}.json"));
        if let Ok(raw) = std::fs::read_to_string(&index_path) {
            if let Ok(meta) = serde_json::from_str::<Value>(&raw) {
                if let (Some(id), Some(files), Some(bytes)) = (
                    meta.get("id").and_then(Value::as_str),
                    meta.get("files").and_then(Value::as_u64),
                    meta.get("bytes").and_then(Value::as_u64),
                ) {
                    let cached_dir = self.exports_dir.join(id);
                    let cached_zip = self.exports_dir.join(format!("{id}.zip"));
                    if cached_dir.is_dir() && cached_zip.is_file() {
                        return Ok(json!({
                            "id": id,
                            "url": format!("/export/{id}.zip"),
                            "files": files,
                            "bytes": bytes,
                            "cached": true,
                        }));
                    }
                }
            }
        }

        let id = export_token(&content_source);
        let dir = self.exports_dir.join(&id);
        let zip_path = self.exports_dir.join(format!("{id}.zip"));

        if workspace.is_some() || self.export_engine.is_none() || self.export_version != version {
            // workspace 编译带项目内组件临时目录，必须用新的 worker；当前文件
            // 才复用预热池，只有冻结版本另起绑定版本资源的单 worker。
            let spawned = if version.is_none() {
                Engine::spawn_pool(engine_paths, Engine::worker_count())
            } else {
                Engine::spawn(engine_paths)
            };
            self.export_engine =
                Some(spawned.map_err(|error| format!("导出 worker 启动失败: {error}"))?);
            self.export_version = version;
        }
        let engine = self
            .export_engine
            .as_ref()
            .ok_or_else(|| "导出 worker 不可用".to_string())?;
        let files = export_targets(engine, &targets, tokens.as_deref(), navigation)?;
        std::fs::create_dir_all(&dir).map_err(|error| format!("建导出目录失败: {error}"))?;

        let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
        // helpers 只打包页面真正 import 的命名空间；未知名字回退整包。
        let helper_js = crate::engine::helpers_for_export(&files)
            .unwrap_or_else(|| crate::engine::WX_HELPERS_JS.to_string());
        // 浏览器侧资产：经典脚本 + 注册表，直接进包。
        for (path, content) in [
            ("assets/wx-runtime.js", crate::engine::WX_RUNTIME_JS),
            ("assets/wx-boot.js", crate::engine::WX_BOOT_JS),
            ("assets/wx-loader.js", crate::engine::WX_LOADER_JS),
        ] {
            let target = dir.join(path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|error| format!("建目录失败: {error}"))?;
            }
            std::fs::write(&target, content)
                .map_err(|error| format!("写资产失败 {path}: {error}"))?;
            entries.push((path.to_string(), content.as_bytes().to_vec()));
        }
        let helpers_path = "assets/wx-helpers.js";
        let helpers_target = dir.join(helpers_path);
        if let Some(parent) = helpers_target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("建目录失败: {error}"))?;
        }
        std::fs::write(&helpers_target, helper_js.as_bytes())
            .map_err(|error| format!("写资产失败 {helpers_path}: {error}"))?;
        entries.push((helpers_path.to_string(), helper_js.into_bytes()));
        for (path, content) in files {
            if path.starts_with('/') || path.contains("..") || path.contains('\\') {
                return Err(format!("非法产物路径：{path}"));
            }
            let target = dir.join(&path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|error| format!("建目录失败: {error}"))?;
            }
            std::fs::write(&target, content.as_bytes())
                .map_err(|error| format!("写产物失败 {path}: {error}"))?;
            entries.push((path, content.into_bytes()));
        }
        for (stored, bytes) in &asset_entries {
            let path = format!("media/{stored}");
            let target = dir.join(&path);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|error| format!("建目录失败: {error}"))?;
            }
            std::fs::write(&target, bytes)
                .map_err(|error| format!("写资源失败 {path}: {error}"))?;
            entries.push((path, bytes.clone()));
        }
        let zip_bytes = crate::export_zip::build_zip(&entries)?;
        // 下载 URL 是 /export/<id>.zip，所以 ZIP 落在 exports/<id>.zip。
        std::fs::write(&zip_path, &zip_bytes).map_err(|error| format!("写 ZIP 失败: {error}"))?;
        // 缓存命中只认「索引 + zip + 目录」同时存在；半途失败不会留下假命中。
        let index = serde_json::json!({
            "id": id.clone(),
            "files": entries.len(),
            "bytes": zip_bytes.len(),
        });
        if let Some(parent) = index_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("建导出缓存目录失败: {error}"))?;
        }
        std::fs::write(&index_path, index.to_string())
            .map_err(|error| format!("写导出缓存索引失败: {error}"))?;

        let _ = prune_exports(&self.exports_dir, 20);

        Ok(serde_json::json!({
            "id": id,
            "url": format!("/export/{id}.zip"),
            "files": entries.len(),
            "bytes": zip_bytes.len(),
            "cached": false,
        }))
    }

    fn export_page(&mut self, arguments: &Value) -> Result<Value, String> {
        let (snapshot, title, responsive, tokens) = self.resolve_export(arguments)?;
        let output = self.engine.render_with(
            &snapshot,
            title.as_deref(),
            responsive.as_deref(),
            tokens.as_deref(),
        )?;
        if output.html.len() > MAX_RESULT_BYTES {
            return Err(format!(
                "导出 HTML {} B 超过 {} B 上限",
                output.html.len(),
                MAX_RESULT_BYTES
            ));
        }
        Ok(json!({
            "title": output.title,
            "html": output.html,
            "bytes": output.html.len(),
            "cssBytes": output.css_bytes,
            "bodyBytes": output.body_bytes,
            "components": output.components,
            "ms": round1(output.ms),
        }))
    }

    fn resolve_export(
        &mut self,
        arguments: &Value,
    ) -> Result<(String, Option<String>, Option<String>, Option<String>), String> {
        if let Some(snapshot) = arguments.get("snapshot") {
            let text = match snapshot {
                Value::String(text) => text.clone(),
                Value::Object(_) => snapshot.to_string(),
                _ => return Err("snapshot 必须是对象或 JSON 字符串".to_string()),
            };
            return Ok((
                text,
                arguments
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                responsive_json(arguments.get("responsive"))?,
                tokens_json(arguments.get("tokens"))?,
            ));
        }
        let name = arguments
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "export_page 需要 name 或 snapshot".to_string())?;
        let page = pages::get(&self.paths, name)?;
        let snapshot = page
            .get("snapshot")
            .cloned()
            .ok_or_else(|| format!("页面 {name} 没有 snapshot"))?;
        let title = arguments
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                page.get("title")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        Ok((
            snapshot.to_string(),
            title,
            page.get("responsive").map(Value::to_string),
            page.get("tokens").map(Value::to_string),
        ))
    }
}

fn pages_json() -> String {
    let pages: Vec<Value> = PAGES
        .iter()
        .map(|page| {
            json!({
                "name": page.name,
                "title": page.title,
                "summary": page.summary,
                "url": page.url,
            })
        })
        .collect();
    json!({ "pages": pages }).to_string()
}

fn status_json(engine: &Engine, preview: Option<&Preview>) -> Value {
    let status = engine.status();
    json!({
        "previewBase": preview.map(|preview| preview.base.clone()),
        "workers": engine.workers(),
        "engine": if status.server_ready {
            "warm"
        } else if status.ready {
            "compiler"
        } else {
            "cold"
        },
        "serverReady": status.server_ready,
        "renders": status.renders,
        "lastMs": round1(status.last_ms),
        "lastError": status.last_error,
        "components": status.components,
        "compilerBytes": engine::COMPILER_JS.len(),
        "runtime": "QuickJS-NG (rquickjs 0.15)",
    })
}

fn page_names() -> String {
    PAGES
        .iter()
        .map(|page| page.name)
        .collect::<Vec<_>>()
        .join(", ")
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

/// 导出产物统一放在宿主临时根（svcd.conf 配置）的 webxui 子目录，宿主定时回收；
/// 没有宿主临时根（开发/单测）时退回 <data>/temp。
fn export_dirs(context: &Context, paths: &Paths) -> (PathBuf, PathBuf) {
    let root = context
        .temp_dir()
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.data.join("temp"))
        .join("webxui");
    (root.join("exports"), root.join("export-cache"))
}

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
    if std::env::args().skip(1).any(|arg| arg == "--selftest") {
        selftest();
        return;
    }
    // 开发/验收用：把 data/pages 里的一页导出成站点目录（与 export_site 同一条管线）。
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--export") {
        export_cli(&args[1..]);
        return;
    }
    if args.first().map(String::as_str) == Some("--export-file") {
        export_file_cli(&args[1..]);
        return;
    }
    if args.first().map(String::as_str) == Some("--export-matrix") {
        export_matrix_cli(&args[1..]);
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
    let engine = match Engine::spawn(paths.clone()) {
        Ok(engine) => engine,
        Err(error) => {
            log_error!("{error}");
            return;
        }
    };
    // 导出用独立 worker 池：QuickJS 单线程，多页导出靠 N 个 VM 并行。
    let export_engine = match Engine::spawn_pool(paths.clone(), Engine::worker_count()) {
        Ok(engine) => {
            log_info!("export workers: {}", engine.workers());
            Some(engine)
        }
        Err(error) => {
            log_error!("export worker disabled: {error}");
            None
        }
    };
    let (exports_dir, export_cache_dir) = export_dirs(&context, &paths);
    // 旧版本把导出缓存留在项目数据目录；迁移到宿主临时目录后清掉旧产物。
    let _ = std::fs::remove_dir_all(paths.data.join("exports"));
    let _ = std::fs::remove_dir_all(paths.data.join("export-cache"));
    let preview = match preview::start(paths.clone(), engine.clone(), exports_dir.clone()) {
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
    // 预热编译栈：打开预览页时 /api/component 已经要编译器，第一次 AOT 渲染也
    // 要 SSR 那一层，都不该让用户等 QuickJS 现装。先装编译器，过 1.5 秒再装
    // 全量（错开首屏，避免和浏览器抢 CPU）。
    if std::env::var_os("WEBXUI_NO_WARM").is_none() {
        let warm = engine.clone();
        let export_warm = export_engine.clone();
        let _ = std::thread::Builder::new()
            .name("webxui-warm".into())
            .spawn(move || {
                // 每个 VM 一个线程：N 个 worker 的编译栈并行装。
                let warm_pool = |pool: &Engine, full: bool| {
                    let mut threads = Vec::new();
                    for index in 0..pool.workers() {
                        let worker = pool.clone();
                        threads.push(std::thread::spawn(move || {
                            let _ = worker.warm_worker(index, full);
                        }));
                    }
                    for thread in threads {
                        let _ = thread.join();
                    }
                };
                warm_pool(&warm, false);
                if let Some(pool) = &export_warm {
                    warm_pool(pool, false);
                }
                std::thread::sleep(std::time::Duration::from_millis(1500));
                warm_pool(&warm, true);
                if let Some(pool) = &export_warm {
                    warm_pool(pool, true);
                }
            });
    }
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
    svcd_plugin::serve(
        context,
        Webui {
            engine,
            workbench,
            paths,
            preview,
            export_engine,
            export_version: None,
            ui_pack_revision: current_ui_pack_revision(),
            exports_dir,
            export_cache_dir,
            peer,
            config_path,
            edit: EditService::new(),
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

fn publish_platform_host() -> Option<String> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("x86_64-pc-windows-msvc".into()),
        ("linux", "x86_64") => Some("x86_64-unknown-linux-musl".into()),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-musl".into()),
        ("macos", "aarch64") => Some("aarch64-apple-darwin".into()),
        ("macos", "x86_64") => Some("x86_64-apple-darwin".into()),
        _ => None,
    }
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

fn preview_cache_key(html: &str, width: u64, height: u64) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    html.hash(&mut hasher);
    width.hash(&mut hasher);
    height.hash(&mut hasher);
    hasher.finish()
}

fn preview_cache_lookup(key: u64) -> Option<Vec<u8>> {
    let mut cache = PREVIEW_CACHE.lock().ok()?;
    cache.retain(|(_, at, _)| at.elapsed() < PREVIEW_CACHE_TTL);
    cache
        .iter()
        .find(|(cached, _, _)| *cached == key)
        .map(|(_, _, bytes)| bytes.clone())
}

fn preview_cache_store(key: u64, bytes: &[u8]) {
    let Ok(mut cache) = PREVIEW_CACHE.lock() else {
        return;
    };
    cache.retain(|(cached, at, _)| *cached != key && at.elapsed() < PREVIEW_CACHE_TTL);
    cache.insert(0, (key, std::time::Instant::now(), bytes.to_vec()));
    cache.truncate(PREVIEW_CACHE_MAX);
}

fn write_png_blob(
    temp: &std::path::Path,
    page_name: &str,
    bytes: &[u8],
) -> Result<ToolOutcome, String> {
    let mut writer = svcd_plugin::blob::BlobWriter::create_in(
        temp,
        &format!("{page_name}.png"),
        "image/png",
    )?;
    writer.write_all(bytes)?;
    Ok(writer.finish())
}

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

/// 把 snapshot 里所有 `href` 从页面名改写成 AOT 产物文件名。
///
/// 只在整份文件导出时调用；单页导出没有其它页面可指，原样保留。
fn rewrite_page_links(value: &mut Value, links: &HashMap<String, String>) {
    match value {
        Value::Object(object) => {
            for (key, child) in object.iter_mut() {
                if key == "href" {
                    if let Value::String(raw) = child {
                        if let Some(target) = export_link_target(raw, links) {
                            *raw = target;
                        }
                    }
                } else {
                    rewrite_page_links(child, links);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                rewrite_page_links(item, links);
            }
        }
        _ => {}
    }
}

/// 将一个页面链接解析成导出文件；不是站内页面链接时返回 None。
fn export_link_target(raw: &str, links: &HashMap<String, String>) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() || value.starts_with('#') || value.starts_with("//") {
        return None;
    }
    // http(s)、mailto、javascript 等带协议的地址不归 AOT 页面路由管。
    if let Some((scheme, _)) = value.split_once(':') {
        if !scheme.is_empty()
            && scheme
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '.' | '-'))
        {
            return None;
        }
    }
    let (before_hash, hash) = match value.split_once('#') {
        Some((head, tail)) => (head, Some(tail)),
        None => (value, None),
    };
    let path = before_hash.split('?').next().unwrap_or("");
    let path = path.strip_prefix("./").unwrap_or(path);
    if path == "index.html" {
        return Some(match hash {
            Some(tail) => format!("index.html#{tail}"),
            None => "index.html".to_string(),
        });
    }
    let name = if path == "/" {
        ""
    } else if let Some(rest) = path.strip_prefix("/p/") {
        rest
    } else if let Some(rest) = path.strip_prefix("/pages/") {
        rest
    } else if let Some(rest) = path.strip_prefix('/') {
        rest
    } else {
        path
    };
    let name = name
        .strip_suffix(".html")
        .or_else(|| name.strip_suffix(".htm"))
        .or_else(|| name.strip_suffix(".json"))
        .unwrap_or(name);
    if name.contains('/') {
        return None;
    }
    let file = links.get(name)?;
    Some(match hash {
        Some(tail) => format!("{file}#{tail}"),
        None => file.clone(),
    })
}

/// 把一组页面导出成 (路径, 内容)；顺序与 targets 一致。
fn export_targets(
    engine: &Engine,
    targets: &[(String, String, String, String, Option<String>)],
    tokens: Option<&str>,
    navigation: Option<&str>,
) -> Result<Vec<(String, String)>, String> {
    let mut files: Vec<(String, String)> = Vec::new();
    let mut merge = |page_files: Vec<(String, String)>| {
        for (path, content) in page_files {
            if let Some(existing) = files.iter_mut().find(|(known, _)| known == &path) {
                existing.1 = content;
            } else {
                files.push((path, content));
            }
        }
    };
    if engine.workers() > 1 && targets.len() > 1 {
        // 每页一个线程，轮询分到不同 VM；按页面顺序合并，产物仍然确定。
        let mut per_page: Vec<(usize, Vec<(String, String)>)> = Vec::new();
        std::thread::scope(|scope| -> Result<(), String> {
            let mut handles = Vec::new();
            for (index, (name, route, title, snapshot, responsive)) in targets.iter().enumerate() {
                let engine = engine.clone();
                handles.push((
                    index,
                    scope.spawn(move || {
                        engine.export_page_with(
                            snapshot,
                            name,
                            route,
                            Some(title),
                            responsive.as_deref(),
                            tokens,
                            navigation,
                        )
                    }),
                ));
            }
            for (index, handle) in handles {
                let page_files = handle.join().map_err(|_| "导出线程崩溃".to_string())??;
                per_page.push((index, page_files));
            }
            Ok(())
        })?;
        per_page.sort_by_key(|(index, _)| *index);
        for (_, page_files) in per_page {
            merge(page_files);
        }
    } else if targets.len() == 1 {
        // 单页预览钉在 worker 0：同一份组件缓存跨次导出复用，第二次起只编译岛。
        let (name, route, title, snapshot, responsive) = &targets[0];
        merge(engine.export_page_with_on(
            0,
            snapshot,
            name,
            route,
            Some(title),
            responsive.as_deref(),
            tokens,
            navigation,
        )?);
    } else {
        for (name, route, title, snapshot, responsive) in targets {
            merge(engine.export_page_with(
                snapshot,
                name,
                route,
                Some(title),
                responsive.as_deref(),
                tokens,
                navigation,
            )?);
        }
    }
    Ok(files)
}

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
fn rewrite_export_assets(
    targets: &mut [(String, String, String, String, Option<String>)],
    id: &str,
    root: &std::path::Path,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let prefix = format!("/f/{id}/assets/");
    let mut names: Vec<String> = Vec::new();
    for target in targets.iter_mut() {
        let mut snapshot: Value = serde_json::from_str(&target.3)
            .map_err(|error| format!("导出页面快照不是 JSON: {error}"))?;
        rewrite_asset_nodes(&mut snapshot, &prefix, &mut names);
        target.3 = snapshot.to_string();
    }
    names.sort();
    names.dedup();
    let mut entries = Vec::new();
    for stored in names {
        let path = root.join(&stored);
        let bytes = std::fs::read(&path).map_err(|error| {
            format!(
                "资源 {stored} 不存在或读不出来（{}）：{error}",
                path.display()
            )
        })?;
        entries.push((stored, bytes));
    }
    Ok(entries)
}

fn rewrite_asset_nodes(value: &mut Value, prefix: &str, names: &mut Vec<String>) {
    match value {
        Value::String(text) => *text = rewrite_asset_text(text, prefix, names),
        Value::Array(items) => {
            for item in items {
                rewrite_asset_nodes(item, prefix, names);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                rewrite_asset_nodes(item, prefix, names);
            }
        }
        _ => {}
    }
}

fn rewrite_asset_text(text: &str, prefix: &str, names: &mut Vec<String>) -> String {
    if !text.contains(prefix) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find(prefix) {
        out.push_str(&rest[..index]);
        let tail = &rest[index + prefix.len()..];
        let end = tail
            .char_indices()
            .find(|(_, ch)| {
                matches!(
                    ch,
                    '"' | '\'' | ' ' | ')' | '(' | '?' | '#' | '\n' | '\r' | '\t' | '<' | '>'
                )
            })
            .map(|(offset, _)| offset)
            .unwrap_or(tail.len());
        let stored = &tail[..end];
        if crate::assets::valid_stored(stored) {
            out.push_str("media/");
            out.push_str(stored);
            names.push(stored.to_string());
        } else {
            out.push_str(prefix);
            out.push_str(stored);
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

fn matrix_snapshot(component: &components::Component, catalog_id: &str) -> String {
    let props = component
        .catalog
        .get("props")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut subject = serde_json::Map::new();
    subject.insert("id".to_string(), json!("subject"));
    subject.insert("component".to_string(), json!(component.name));
    for (key, definition) in &props {
        let required = definition
            .get("required")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        // 可选属性里这几个能明显改善可测性（可见文案、尺寸、状态）。
        let helpful = matches!(
            key.as_str(),
            "label" | "text" | "title" | "value" | "checked"
        );
        if !required && !helpful {
            continue;
        }
        let kind = definition
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("string");
        let value = match kind {
            "boolean" => json!(false),
            "number" | "integer" => json!(1),
            "array" => json!([]),
            "object" => json!({}),
            "enum" => definition
                .get("values")
                .or_else(|| definition.get("enum"))
                .and_then(Value::as_array)
                .and_then(|values| values.first().cloned())
                .unwrap_or_else(|| json!("示例")),
            _ => json!("示例"),
        };
        subject.insert(key.clone(), value);
    }
    serde_json::json!({
        "surfaceId": format!("m-{}", component.name),
        "catalogId": catalog_id,
        "dataModel": {},
        "components": [
            { "id": "root", "component": "Column", "children": ["subject"], "gap": 8 },
            subject,
        ],
    })
    .to_string()
}

fn export_matrix_cli(args: &[String]) {
    let out = match args.first() {
        Some(dir) => std::path::PathBuf::from(dir),
        None => std::path::PathBuf::from(".dev-data/component-matrix"),
    };
    let context = Context::from_env();
    let paths = match components::resolve_paths(&context) {
        Ok(paths) => paths,
        Err(error) => {
            log_error!("{error}");
            return;
        }
    };
    let catalog = match components::load(&paths) {
        Ok(catalog) => catalog,
        Err(error) => {
            log_error!("{error}");
            return;
        }
    };
    let engine = match Engine::spawn_pool(paths.clone(), Engine::worker_count()) {
        Ok(engine) => engine,
        Err(error) => {
            log_error!("{error}");
            return;
        }
    };
    let runtime = [
        ("assets/wx-runtime.js", engine::WX_RUNTIME_JS),
        ("assets/wx-helpers.js", engine::WX_HELPERS_JS),
        ("assets/wx-boot.js", engine::WX_BOOT_JS),
    ];
    let mut events: Vec<(String, Vec<String>)> = Vec::new();
    for component in catalog.components.iter().filter(|item| !item.imported) {
        let name = component.name.clone();
        let events_of = component
            .catalog
            .get("events")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        events.push((name.clone(), events_of));
    }
    let started = std::time::Instant::now();
    let workers = engine.workers();
    let results: Vec<(String, Result<Vec<(String, String)>, String>)> =
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for component in catalog.components.iter().filter(|item| !item.imported) {
                let engine = engine.clone();
                let snapshot = matrix_snapshot(component, "https://webxui.dev/catalogs/webxui/v1");
                let name = component.name.clone();
                handles.push((
                    name.clone(),
                    scope.spawn(move || {
                        engine.export_page(&snapshot, &format!("m-{name}"), "/", Some(&name))
                    }),
                ));
            }
            handles
                .into_iter()
                .map(|(name, handle)| {
                    let result = handle
                        .join()
                        .map_err(|_| "导出线程崩溃".to_string())
                        .and_then(|result| result);
                    (name, result)
                })
                .collect()
        });
    let mut ok = 0usize;
    let mut failed: Vec<(String, String)> = Vec::new();
    for (name, result) in results {
        match result {
            Ok(files) => {
                let dir = out.join(&name);
                let write = |path: &str, content: &str| {
                    let target = dir.join(path);
                    if let Some(parent) = target.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(&target, content);
                };
                for (path, content) in files
                    .iter()
                    .map(|(path, content)| (path.as_str(), content.as_str()))
                    .chain(runtime.into_iter())
                {
                    write(path, content);
                }
                // 组件声明的事件清单交给浏览器侧断言。
                if let Some((_, events)) = events.iter().find(|(item, _)| item == &name) {
                    write(
                        "component.json",
                        &serde_json::json!({ "name": name, "events": events }).to_string(),
                    );
                }
                ok += 1;
            }
            Err(error) => failed.push((name, error)),
        }
    }
    log_info!(
        "matrix: {ok} components exported, {failed} failed ({workers} workers, {ms} ms)",
        failed = failed.len(),
        ms = started.elapsed().as_millis()
    );
    for (name, error) in failed {
        log_error!("{name}: {error}");
    }
}

fn export_file_cli(args: &[String]) {
    let id = args.first().cloned().unwrap_or_default();
    if id.is_empty() {
        log_error!("用法：--export-file <文件 id> [输出目录]");
        return;
    }
    let context = Context::from_env();
    let paths = match components::resolve_paths(&context) {
        Ok(paths) => paths,
        Err(error) => {
            log_error!("{error}");
            return;
        }
    };
    let file = match crate::files::get(&paths, &id) {
        Ok(file) => file,
        Err(error) => {
            log_error!("{error}");
            return;
        }
    };
    let mut targets: Vec<(String, String, String, String)> = Vec::new();
    let pages = file
        .get("pages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for (index, page) in pages.iter().enumerate() {
        let name = page
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("page")
            .to_string();
        let title = page
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(&name)
            .to_string();
        let route = if index == 0 {
            "/".to_string()
        } else {
            format!("/{name}")
        };
        if let Some(snapshot) = page.get("snapshot") {
            targets.push((name, route, title, snapshot.to_string()));
        }
    }
    if targets.is_empty() {
        log_error!("这个文件没有可导出的页面");
        return;
    }
    let out = match args.get(1) {
        Some(dir) => std::path::PathBuf::from(dir),
        None => paths.data.join("exports").join(format!("cli-{id}")),
    };
    let engine = match Engine::spawn_pool(paths.clone(), Engine::worker_count()) {
        Ok(engine) => engine,
        Err(error) => {
            log_error!("{error}");
            return;
        }
    };
    let started = std::time::Instant::now();
    // 每页一个子目录：矩阵测试要按组件逐页打开，同一目录里 index.html 会互相覆盖。
    let runtime = [
        ("assets/wx-runtime.js", engine::WX_RUNTIME_JS),
        ("assets/wx-helpers.js", engine::WX_HELPERS_JS),
        ("assets/wx-boot.js", engine::WX_BOOT_JS),
    ];
    let mut ok = 0usize;
    let mut failed: Vec<(String, String)> = Vec::new();
    let write_all = |dir: &std::path::Path, files: &[(String, String)]| {
        for (path, content) in files
            .iter()
            .map(|(path, content)| (path.as_str(), content.as_str()))
            .chain(runtime.into_iter())
        {
            let target = dir.join(path);
            if let Some(parent) = target.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(&target, content);
        }
    };
    for (name, _route, title, snapshot) in &targets {
        match engine.export_page(snapshot, name, "/", Some(title)) {
            Ok(files) => {
                let dir = out.join(name);
                write_all(&dir, &files);
                ok += 1;
            }
            Err(error) => failed.push((name.clone(), error)),
        }
    }
    log_info!(
        "exported {ok} pages into per-page directories, {failed} failed in {ms} ms",
        failed = failed.len(),
        ms = started.elapsed().as_millis()
    );
    for (name, error) in failed {
        log_error!("{name}: {error}");
    }
}

/// `snapshot` 允许两种形态：JSON 字符串（CLI/文件）或对象（编辑器直接传状态）。
fn snapshot_argument(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) if !text.trim().is_empty() => Some(text.clone()),
        Value::Object(_) | Value::Array(_) => Some(value?.to_string()),
        _ => None,
    }
}

fn export_cli(args: &[String]) {
    let name = args.first().cloned().unwrap_or_default();
    if name.is_empty() {
        log_error!("用法：--export <页面名> [输出目录]");
        return;
    }
    let context = Context::from_env();
    let paths = match components::resolve_paths(&context) {
        Ok(paths) => paths,
        Err(error) => {
            log_error!("{error}");
            return;
        }
    };
    let page = match pages::get(&paths, &name) {
        Ok(page) => page,
        Err(error) => {
            log_error!("{error}");
            return;
        }
    };
    let snapshot = page
        .get("snapshot")
        .map(Value::to_string)
        .unwrap_or_default();
    let title = page.get("title").and_then(Value::as_str);
    let out = match args.get(1) {
        Some(dir) => std::path::PathBuf::from(dir),
        None => paths.data.join("exports").join(format!("cli-{name}")),
    };
    let engine = match Engine::spawn(paths.clone()) {
        Ok(engine) => engine,
        Err(error) => {
            log_error!("{error}");
            return;
        }
    };
    match engine.export_page(&snapshot, &name, "/", title) {
        Ok(files) => {
            let runtime = [
                ("assets/wx-runtime.js", engine::WX_RUNTIME_JS),
                ("assets/wx-helpers.js", engine::WX_HELPERS_JS),
                ("assets/wx-boot.js", engine::WX_BOOT_JS),
            ];
            let mut total = 0usize;
            for (path, content) in files
                .iter()
                .map(|(path, content)| (path.as_str(), content.as_str()))
                .chain(runtime.into_iter())
            {
                let target = out.join(path);
                if let Some(parent) = target.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if std::fs::write(&target, content).is_ok() {
                    total += 1;
                }
            }
            log_info!("exported {total} files to {}", out.display());
        }
        Err(error) => log_error!("{error}"),
    }
}

/// 只保留最近 `keep` 份导出（目录 + zip 同名成对删除）；失败不影响本次导出。
fn prune_exports(root: &std::path::Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let mut items: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, path))
        })
        .collect();
    if items.len() <= keep {
        return;
    }
    items.sort_by(|left, right| right.0.cmp(&left.0));
    for (_, path) in items.into_iter().skip(keep) {
        if path.is_dir() {
            let _ = std::fs::remove_dir_all(&path);
        } else {
            let _ = std::fs::remove_file(&path);
        }
    }
}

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
fn components_fingerprint(web: &std::path::Path, data: &std::path::Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    hash_tree(&web.join("components"), &mut hash);
    hash_tree(&data.join("components"), &mut hash);
    format!("{hash:016x}")
}

fn hash_tree(dir: &std::path::Path, hash: &mut u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<std::path::PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            hash_tree(&path, hash);
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        hash_bytes(hash, path.to_string_lossy().as_bytes());
        hash_bytes(hash, &bytes);
    }
}

/// 插件二进制的时间戳；升级/重装后缓存全部失效，避免旧导出跨版本存活。
fn build_stamp() -> u128 {
    std::env::current_exe()
        .ok()
        .and_then(|path| std::fs::metadata(path).ok())
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|value| value.as_nanos())
        .unwrap_or(0)
}

/// 导出包的下载 token：快照 + 时间 + 进程/堆信息，猜不到也枚举不了。
fn export_token(snapshot: &str) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut hasher = DefaultHasher::new();
    snapshot.hash(&mut hasher);
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or_default()
        .hash(&mut hasher);
    std::process::id().hash(&mut hasher);
    let local = 0u8;
    (&local as *const u8 as usize).hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// `webxui --selftest`: render every packaged page and list component sources
/// on this machine without a host. Used by the README smoke test.
fn selftest() {
    let started = std::time::Instant::now();
    let paths = match components::resolve_paths_for_selftest() {
        Ok(paths) => paths,
        Err(error) => {
            eprintln!("FAIL paths: {error}");
            std::process::exit(1);
        }
    };
    let engine = match Engine::spawn(paths.clone()) {
        Ok(engine) => engine,
        Err(error) => {
            eprintln!("FAIL spawn: {error}");
            std::process::exit(1);
        }
    };
    let mut failed = false;
    let list = match engine.list() {
        Ok(list) => list,
        Err(error) => {
            eprintln!("FAIL components: {error}");
            std::process::exit(1);
        }
    };
    println!(
        "components: {} built-in, {} imported (data dir {})",
        list.builtin.len(),
        list.imported.len(),
        paths.components_dir().display()
    );
    for component in &list.imported {
        println!(
            "imported: {}",
            component.get("name").and_then(Value::as_str).unwrap_or("?")
        );
    }
    for page in PAGES {
        match engine.render(page.snapshot, None) {
            Ok(output) => {
                println!(
                    "ok   {:<12} {:>7.1} ms  html {:>6} B  css {:>6} B  css_missing={}  components={}",
                    page.name,
                    output.ms,
                    output.html.len(),
                    output.css_bytes,
                    output.css_missing,
                    output.components
                );
                match engine.export_page(page.snapshot, page.name, "/", None) {
                    Ok(files) => {
                        let mut entries: Vec<(String, Vec<u8>)> = files
                            .iter()
                            .map(|(path, content)| (path.clone(), content.clone().into_bytes()))
                            .collect();
                        for (path, content) in [
                            ("assets/wx-runtime.js", crate::engine::WX_RUNTIME_JS),
                            ("assets/wx-helpers.js", crate::engine::WX_HELPERS_JS),
                            ("assets/wx-boot.js", crate::engine::WX_BOOT_JS),
                        ] {
                            entries.push((path.to_string(), content.as_bytes().to_vec()));
                        }
                        let out_dir = paths.data.join("export-selftest").join(page.name);
                        for (path, content) in &entries {
                            let target = out_dir.join(path);
                            if let Some(parent) = target.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            let _ = std::fs::write(target, content);
                        }
                        match crate::export_zip::build_zip(&entries) {
                            Ok(zip) => {
                                let has_island = files.iter().any(|(path, content)| {
                                    path.ends_with(".html") && content.contains("wx-island")
                                });
                                println!(
                                    "     export {:<12} {} 个文件  zip {} B  island={}  dir={}",
                                    page.name,
                                    entries.len(),
                                    zip.len(),
                                    has_island,
                                    paths.data.join("export-selftest").join(page.name).display()
                                );
                            }
                            Err(error) => {
                                failed = true;
                                println!("FAIL zip {:<12} {error}", page.name);
                            }
                        }
                    }
                    Err(error) => {
                        failed = true;
                        println!("FAIL export {:<12} {error}", page.name);
                    }
                }
            }
            Err(error) => {
                failed = true;
                println!("FAIL {:<12} {error}", page.name);
            }
        }
    }
    let status = engine.status();
    println!(
        "engine {} · {} renders · {:.0} ms total · {} components · compiler {} B",
        if status.ready { "ready" } else { "cold" },
        status.renders,
        started.elapsed().as_secs_f64() * 1000.0,
        status.components,
        engine::COMPILER_JS.len()
    );
    if failed {
        std::process::exit(1);
    }
}

/// 仅复合应用工程支持 fat bundle；标准 spk 无论请求模式如何都按非 fat 构建。
fn bundle_fat(packaging: &str, mode: &str) -> bool {
    packaging != "standard" && mode == "fat"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refine_screenshot_is_injected_into_last_user_message() {
        let mut args = serde_json::Map::new();
        args.insert(
            "messages".to_string(),
            json!([
                { "role": "system", "content": "sys" },
                { "role": "user", "content": "把标题改大" }
            ]),
        );
        attach_refine_screenshot(
            &mut args,
            Path::new("C:/tmp/shot.png"),
            b"\x89PNG\r\n\x1a\n",
        )
        .expect("inject screenshot");
        let messages = args["messages"].as_array().expect("messages");
        let content = messages[1]["content"].as_array().expect("content array");
        assert_eq!(content[0]["text"], json!("把标题改大"));
        assert_eq!(content[1]["type"], json!("image_url"));
        assert_eq!(
            content[1]["image_url"]["path"],
            json!("C:/tmp/shot.png")
        );
        let mut array_args = serde_json::Map::new();
        array_args.insert(
            "messages".to_string(),
            json!([{ "role": "user", "content": [{ "type": "text", "text": "x" }] }]),
        );
        attach_refine_screenshot(&mut array_args, Path::new("a.png"), b"x")
            .expect("append screenshot");
        assert_eq!(
            array_args["messages"][0]["content"].as_array().unwrap().len(),
            2
        );
    }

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

        assert_eq!(
            declared, implemented,
            "manifest and code disagree on capabilities"
        );
    }

    #[test]
    fn snapshot_argument_accepts_strings_and_objects() {
        assert_eq!(
            snapshot_argument(Some(&Value::String("{\"surfaceId\":\"x\"}".into()))),
            Some("{\"surfaceId\":\"x\"}".to_string())
        );
        let object = json!({ "surfaceId": "x", "components": [] });
        assert_eq!(
            snapshot_argument(Some(&object)),
            Some(object.to_string()),
            "编辑器直接传对象，export_site 必须照收"
        );
        assert_eq!(snapshot_argument(Some(&Value::String("  ".into()))), None);
        assert_eq!(snapshot_argument(None), None);
    }

    #[test]
    fn stable_key_is_deterministic_and_sensitive() {
        assert_eq!(stable_key("same"), stable_key("same"));
        assert_ne!(stable_key("same"), stable_key("different"));
    }

    #[test]
    fn file_archive_round_trips_document_and_assets() {
        let paths = Paths {
            web: PathBuf::new(),
            data: std::env::temp_dir().join(format!(
                "webxui-archive-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|value| value.as_nanos())
                    .unwrap_or_default()
            )),
        };
        let snapshot = json!({
            "surfaceId": "home",
            "dataModel": {},
            "components": [
                { "id": "img", "component": "Image", "src": "/f/demo/assets/abc-logo.png" }
            ]
        });
        let page = json!({ "name": "home", "title": "首页", "snapshot": snapshot });
        files::save(&paths, "demo", None, &[page], None, None).expect("save");
        let assets_dir = assets::assets_dir(&paths, "demo");
        std::fs::create_dir_all(&assets_dir).expect("asset dir");
        std::fs::write(assets_dir.join("abc-logo.png"), b"png-bytes").expect("asset");

        let (name, zip) = file_archive(&paths, "demo").expect("archive");
        assert!(name.ends_with("-r1.wxui"), "{name}");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).expect("zip");
        let mut document = Value::Null;
        let mut imported = Vec::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).expect("entry");
            let entry_name = entry.name().to_string();
            if entry_name == "document.json" {
                let mut text = String::new();
                entry.read_to_string(&mut text).expect("doc");
                document = serde_json::from_str(&text).expect("doc json");
            } else if let Some(stored) = entry_name.strip_prefix("assets/") {
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).expect("asset");
                imported.push((stored.to_string(), bytes));
            }
        }
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].0, "abc-logo.png");
        assert_eq!(imported[0].1, b"png-bytes");

        let summary =
            files::import_archive(&paths, &document, Some("copy"), &imported).expect("import");
        assert_eq!(summary["id"], "copy");
        let copy = files::get(&paths, "copy").expect("copy");
        assert!(copy.to_string().contains("/f/copy/assets/abc-logo.png"));
        assert!(assets::assets_dir(&paths, "copy")
            .join("abc-logo.png")
            .is_file());
        let _ = std::fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn export_site_bundles_referenced_assets_as_media() {
        let base = components::resolve_paths_for_selftest().expect("web root");
        let data = std::env::temp_dir().join(format!(
            "webxui-export-site-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default()
        ));
        let paths = Paths {
            web: base.web,
            data: data.clone(),
        };
        let snapshot = json!({
            "surfaceId": "home",
            "dataModel": {},
            "components": [
                { "id": "root", "component": "Column", "children": ["img"] },
                { "id": "img", "component": "Image", "src": "/f/demo/assets/abc-logo.png", "alt": "logo" }
            ]
        });
        let page = json!({
            "name": "home",
            "title": "首页",
            "snapshot": snapshot,
        });
        files::save(&paths, "demo", None, &[page], None, None).expect("save file");
        let assets_dir = assets::assets_dir(&paths, "demo");
        std::fs::create_dir_all(&assets_dir).expect("asset dir");
        std::fs::write(assets_dir.join("abc-logo.png"), b"png-bytes").expect("asset");

        let engine = Engine::spawn(paths.clone()).expect("engine");
        let context = Context::from_env();
        let (exports_dir, export_cache_dir) = export_dirs(&context, &paths);
        let mut webui = Webui {
            engine,
            workbench: workbench::Workbench::for_tests(&paths),
            paths: paths.clone(),
            preview: None,
            export_engine: None,
            export_version: None,
            ui_pack_revision: None,
            exports_dir: exports_dir.clone(),
            export_cache_dir,
            peer: context.peer(),
            config_path: None,
            edit: EditService::new(),
            temp_dir: None,
        };
        let result = webui
            .export_site(&json!({ "file": "demo" }))
            .expect("export site");
        let id = result["id"].as_str().expect("export id");
        let zip_path = exports_dir.join(format!("{id}.zip"));
        let file = std::fs::File::open(&zip_path).expect("zip");
        let mut archive = zip::ZipArchive::new(file).expect("zip archive");
        let mut media = Vec::new();
        let mut index_html = String::new();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).expect("entry");
            let name = entry.name().to_string();
            if name == "media/abc-logo.png" {
                entry.read_to_end(&mut media).expect("media");
            } else if name == "index.html" {
                entry.read_to_string(&mut index_html).expect("index");
            }
        }
        assert_eq!(media, b"png-bytes");
        assert!(index_html.contains("media/abc-logo.png"), "{index_html}");
        assert!(!index_html.contains("/f/demo/assets/"), "{index_html}");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn export_site_places_the_selected_entry_page_at_the_root() {
        let base = components::resolve_paths_for_selftest().expect("web root");
        let data = std::env::temp_dir().join(format!(
            "webxui-export-entry-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default()
        ));
        let paths = Paths {
            web: base.web,
            data: data.clone(),
        };
        let pages = vec![
            json!({
                "name": "home",
                "title": "首页",
                "snapshot": {
                    "surfaceId": "home",
                    "dataModel": {},
                    "components": [
                        { "id": "root", "component": "Column", "children": ["text"] },
                        { "id": "text", "component": "Text", "text": "首页内容" }
                    ]
                }
            }),
            json!({
                "name": "about",
                "title": "关于",
                "snapshot": {
                    "surfaceId": "about",
                    "dataModel": {},
                    "components": [
                        { "id": "root", "component": "Column", "children": ["text"] },
                        { "id": "text", "component": "Text", "text": "入口页内容" }
                    ]
                }
            }),
            json!({
                "name": "index",
                "title": "索引页",
                "snapshot": {
                    "surfaceId": "index",
                    "dataModel": {},
                    "components": [
                        { "id": "root", "component": "Column", "children": ["text"] },
                        { "id": "text", "component": "Text", "text": "索引页内容" }
                    ]
                }
            }),
        ];
        files::save(&paths, "demo", None, &pages, None, None).expect("save file");
        let engine = Engine::spawn(paths.clone()).expect("engine");
        let context = Context::from_env();
        let (exports_dir, export_cache_dir) = export_dirs(&context, &paths);
        let mut webui = Webui {
            engine,
            workbench: workbench::Workbench::for_tests(&paths),
            paths: paths.clone(),
            preview: None,
            export_engine: None,
            export_version: None,
            ui_pack_revision: None,
            exports_dir: exports_dir.clone(),
            export_cache_dir,
            peer: context.peer(),
            config_path: None,
            edit: EditService::new(),
            temp_dir: None,
        };
        let result = webui
            .export_site(&json!({ "file": "demo", "entryPage": "about" }))
            .expect("export site");
        let id = result["id"].as_str().expect("export id");
        let file = std::fs::File::open(exports_dir.join(format!("{id}.zip"))).expect("zip");
        let mut archive = zip::ZipArchive::new(file).expect("zip archive");
        let mut index_html = String::new();
        let mut home_html = String::new();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).expect("entry");
            match entry.name() {
                "index.html" => {
                    entry.read_to_string(&mut index_html).expect("index");
                }
                "home.html" => {
                    entry.read_to_string(&mut home_html).expect("home");
                }
                _ => {}
            }
        }
        assert!(index_html.contains("入口页内容"), "{index_html}");
        assert!(home_html.contains("首页内容"), "{home_html}");
        assert!(
            webui
                .export_site(&json!({ "file": "demo", "entryPage": "missing" }))
                .is_err()
        );
        // 默认入口优先选名为 index 的页面，而不是文件里的第一页。
        let default_result = webui
            .export_site(&json!({ "file": "demo" }))
            .expect("default export site");
        let default_id = default_result["id"].as_str().expect("default export id");
        let default_file =
            std::fs::File::open(exports_dir.join(format!("{default_id}.zip"))).expect("default zip");
        let mut default_archive = zip::ZipArchive::new(default_file).expect("default archive");
        let mut default_index = String::new();
        let mut default_home = String::new();
        for i in 0..default_archive.len() {
            let mut entry = default_archive.by_index(i).expect("default entry");
            match entry.name() {
                "index.html" => {
                    entry.read_to_string(&mut default_index).expect("default index");
                }
                "home.html" => {
                    entry.read_to_string(&mut default_home).expect("default home");
                }
                _ => {}
            }
        }
        assert!(default_index.contains("索引页内容"), "{default_index}");
        assert!(default_home.contains("首页内容"), "{default_home}");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn aot_export_rewrites_and_collects_project_assets() {
        let root =
            std::env::temp_dir().join(format!("webxui-export-assets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        std::fs::write(root.join("abc-logo.png"), b"png-bytes").expect("asset");
        let snapshot = json!({
            "surfaceId": "home",
            "components": [
                { "id": "img", "component": "Image", "src": "/f/demo/assets/abc-logo.png" }
            ]
        });
        let mut targets = vec![(
            "home".to_string(),
            "/".to_string(),
            "首页".to_string(),
            snapshot.to_string(),
            None,
        )];
        let entries = rewrite_export_assets(&mut targets, "demo", &root).expect("rewrite assets");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, "abc-logo.png");
        assert_eq!(entries[0].1, b"png-bytes");
        assert!(
            targets[0].3.contains("media/abc-logo.png"),
            "{}",
            targets[0].3
        );
        assert!(
            !targets[0].3.contains("/f/demo/assets/"),
            "{}",
            targets[0].3
        );

        let missing = json!({
            "components": [
                { "id": "img", "component": "Image", "src": "/f/demo/assets/missing.png" }
            ]
        });
        let mut broken = vec![(
            "home".to_string(),
            "/".to_string(),
            "首页".to_string(),
            missing.to_string(),
            None,
        )];
        let error = rewrite_export_assets(&mut broken, "demo", &root).expect_err("missing asset");
        assert!(error.contains("missing.png"), "{error}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn aot_rewrites_page_links_to_export_files() {
        let mut links = HashMap::new();
        links.insert(String::new(), "index.html".to_string());
        links.insert("home".to_string(), "index.html".to_string());
        links.insert("aaabb".to_string(), "aaabb.html".to_string());
        links.insert("faq".to_string(), "faq.html".to_string());

        for (href, expected) in [
            ("aaabb", "aaabb.html"),
            ("aaabb.html", "aaabb.html"),
            ("/aaabb", "aaabb.html"),
            ("/p/aaabb", "aaabb.html"),
            ("/pages/aaabb.html", "aaabb.html"),
            ("./faq", "faq.html"),
            ("/", "index.html"),
            ("/p/aaabb#top", "aaabb.html#top"),
        ] {
            assert_eq!(
                export_link_target(href, &links).as_deref(),
                Some(expected),
                "{href}"
            );
        }
        for href in [
            "https://example.com/a",
            "mailto:a@b.c",
            "#top",
            "/docs/readme",
        ] {
            assert_eq!(export_link_target(href, &links), None, "{href}");
        }

        let mut snapshot = json!({
            "components": [
                { "id": "l", "component": "Link", "href": "aaabb" },
                { "id": "b", "component": "Button", "href": "https://example.com" },
                { "id": "c", "component": "Column", "children": [] }
            ]
        });
        rewrite_page_links(&mut snapshot, &links);
        assert_eq!(snapshot["components"][0]["href"], "aaabb.html");
        assert_eq!(snapshot["components"][1]["href"], "https://example.com");
    }


    fn test_tar_entry(name: &str, data: &[u8]) -> Vec<u8> {
        let mut header = vec![0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        let size = format!("{:011o}\0", data.len());
        header[124..136].copy_from_slice(size.as_bytes());
        header[156] = b'0';
        header[257..262].copy_from_slice(b"ustar");
        let mut out = header;
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(512) * 512, 0);
        out.extend_from_slice(&[0u8; 1024]);
        out
    }

    fn test_webui(label: &str) -> (Webui, PathBuf) {
        let base = components::resolve_paths_for_selftest().expect("web root");
        let data = std::env::temp_dir().join(format!(
            "webxui-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default()
        ));
        let paths = Paths {
            web: base.web,
            data: data.clone(),
        };
        let engine = Engine::spawn(paths.clone()).expect("engine");
        let context = Context::from_env();
        let (exports_dir, export_cache_dir) = export_dirs(&context, &paths);
        (
            Webui {
                engine,
                workbench: workbench::Workbench::for_tests(&paths),
                paths,
                preview: None,
                export_engine: None,
                export_version: None,
                ui_pack_revision: None,
                exports_dir,
                export_cache_dir,
                peer: context.peer(),
                config_path: None,
                edit: EditService::new(),
                temp_dir: None,
            },
            data,
        )
    }

    #[test]
    fn publish_gate_dedupes_a_running_task_for_the_same_app() {
        let (mut webui, data) = test_webui("publish-gate");
        let fake = webui
            .workbench
            .spawn_task("workbench.publish", None, |_| {
                std::thread::sleep(Duration::from_millis(200));
                Ok(json!({"ok": true}))
            })
            .expect("fake running publish task");
        publish_in_flight()
            .lock()
            .expect("gate")
            .insert("app:demo".to_string(), fake.id.clone());
        let outcome = webui.call(
            "publish",
            &json!({"id": "demo", "target": {"kind": "local"}}),
        );
        let accepted = match outcome {
            ToolOutcome::Text(text) => serde_json::from_str::<Value>(&text).expect("accepted"),
            ToolOutcome::Error(error) => panic!("dedupe should accept: {error}"),
            ToolOutcome::Blob { .. } => panic!("dedupe should accept"),
        };
        assert_eq!(accepted["accepted"], true, "{accepted}");
        assert_eq!(accepted["task_id"], json!(fake.id));
        assert_eq!(accepted["deduplicated"], true);
        publish_in_flight()
            .lock()
            .expect("gate")
            .remove("app:demo");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn publish_snapshot_isolates_export_state_from_the_main_plugin() {
        let (mut webui, data) = test_webui("publish-snapshot");
        webui.ui_pack_revision = Some("rev-test".to_string());
        let (snapshot, root) = webui.publish_snapshot().expect("publish snapshot");
        assert_ne!(snapshot.exports_dir, webui.exports_dir);
        assert_ne!(snapshot.export_cache_dir, webui.export_cache_dir);
        assert!(snapshot.exports_dir.starts_with(&root), "{root:?}");
        assert!(snapshot.export_cache_dir.starts_with(&root), "{root:?}");
        assert!(snapshot.export_engine.is_none());
        assert!(snapshot.export_version.is_none());
        assert_eq!(snapshot.ui_pack_revision.as_deref(), Some("rev-test"));
        assert!(snapshot.preview.is_none());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn publish_capability_accepts_and_settles_through_workbench_tasks() {
        let (mut webui, data) = test_webui("publish-task");
        let outcome = webui.call(
            "publish",
            &json!({"id": "missing", "target": {"kind": "local"}}),
        );
        let started = match outcome {
            ToolOutcome::Text(text) => serde_json::from_str::<Value>(&text).expect("accepted json"),
            ToolOutcome::Error(error) => panic!("publish should be accepted first: {error}"),
            ToolOutcome::Blob { .. } => panic!("publish should accept first"),
        };
        assert_eq!(started["accepted"], true, "{started}");
        let task_id = started["task_id"].as_str().expect("task id").to_string();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let view = webui
                .workbench
                .task_get(&json!({ "id": task_id }))
                .expect("task view");
            let task = &view["task"];
            if task["state"] != "running" {
                assert_eq!(task["state"], "failed", "{view}");
                assert!(task["error"].as_str().is_some_and(|text| !text.is_empty()));
                break;
            }
            assert!(std::time::Instant::now() < deadline, "publish task did not settle");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn publish_project_writes_a_buildable_project_from_blobs_and_descriptors() {
        let root = std::env::temp_dir().join(format!(
            "webxui-publish-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default()
        ));
        let data = root.join("data");
        let base = components::resolve_paths_for_selftest().expect("web root");
        let paths = Paths {
            web: base.web,
            data: data.clone(),
        };
        let platform = "x86_64-unknown-linux-musl".to_string();
        let snapshot = json!({
            "surfaceId": "home",
            "components": [
                { "id": "root", "component": "Column", "children": ["btn"] },
                { "id": "btn", "component": "Button", "label": "Run", "action": {
                    "functionCall": {
                        "call": "capability.invoke",
                        "args": { "address": "plug-a.echo" }
                    }
                }}
            ]
        });
        let page = json!({ "name": "home", "title": "首页", "snapshot": snapshot });
        files::save(&paths, "demo", None, &[page], None, None).expect("save project");
        let meta = publish::normalize_meta(
            &files::get(&paths, "demo").unwrap(),
            &json!({
                "id": "demoapp",
                "name": "Demo App",
                "version": "1.0.0",
                "desc": "publish fixture",
                "platforms": [platform],
            }),
        )
        .0;
        files::save_app(&paths, "demo", &meta).expect("save meta");
        let descriptors = json!({
            "version": 1,
            "platform": platform,
            "capabilities": [{
                "kind": "capability",
                "plugin": "plug-a",
                "name": "echo",
                "version": "2.0.0",
                "address": "plug-a.echo",
                "platforms": [platform],
            }],
            "flows": [],
        });
        let manifest = json!({
            "schema": 1,
            "id": "plug-a",
            "name": "Plug A",
            "version": "2.0.0",
            "platform": platform,
            "desc": "component",
        });
        let spk = {
            let manifest = serde_json::to_vec(&manifest).unwrap();
            test_tar_entry("manifest.json", &manifest)
        };
        let blob = root.join("plug-a.spk");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&blob, &spk).unwrap();
        let engine = Engine::spawn(paths.clone()).expect("engine");
        let context = Context::from_env();
        let (exports_dir, export_cache_dir) = export_dirs(&context, &paths);
        let mut webui = Webui {
            engine,
            workbench: workbench::Workbench::for_tests(&paths),
            paths: paths.clone(),
            preview: None,
            export_engine: None,
            export_version: None,
            ui_pack_revision: None,
            exports_dir,
            export_cache_dir,
            peer: context.peer(),
            config_path: None,
            edit: EditService::new(),
            temp_dir: None,
        };
        for mode in ["thin", "fat"] {
            let out = root.join(format!("out-{mode}"));
            let outcome = webui
                .publish_project(&json!({
                    "id": "demo",
                    "mode": mode,
                    "outDir": out.to_string_lossy(),
                    "descriptors": descriptors,
                    "packages": [{
                        "id": "plug-a",
                        "version": "2.0.0",
                        "platform": platform,
                        "field": "pkg0"
                    }],
                    "pkg0": { "path": blob.to_string_lossy(), "size": spk.len() }
                }))
                .expect("publish");
            let ToolOutcome::Text(text) = outcome else {
                panic!("expected text outcome");
            };
            let summary: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(summary["ok"], true, "{text}");
            let project = out.join("demoapp");
            assert!(project.join(".plugin.json").is_file());
            assert!(project.join("package/manifest.json").is_file());
            assert!(project.join("package/payload/web/index.html").is_file());
            assert!(project
                .join("platforms")
                .join(&platform)
                .join("components/plug-a.spk")
                .is_file());
            let plugin_meta: Value =
                serde_json::from_slice(&std::fs::read(project.join(".plugin.json")).unwrap()).unwrap();
            assert_eq!(plugin_meta["bundle"], mode);
            let lock: Value = serde_json::from_slice(
                &std::fs::read(project.join("platforms").join(format!("{platform}.json"))).unwrap(),
            )
            .unwrap();
            assert_eq!(lock["components"][0]["id"], "plug-a");
            assert_eq!(lock["components"][0]["sha256"], publish::sha256_hex(&spk));
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn component_fingerprint_changes_when_source_changes() {
        let root = std::env::temp_dir().join(format!(
            "webxui-fingerprint-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default()
        ));
        let components = root.join("components");
        std::fs::create_dir_all(&components).expect("create components dir");
        std::fs::write(components.join("A.svelte"), "one").expect("write source");
        let first = components_fingerprint(&root, &root);
        std::fs::write(components.join("A.svelte"), "two").expect("rewrite source");
        let second = components_fingerprint(&root, &root);
        let _ = std::fs::remove_dir_all(&root);
        assert_ne!(first, second, "组件源码变了，缓存键必须跟着变");
    }

    #[test]
    fn pages_cover_every_packaged_html_file() {
        for page in PAGES {
            assert!(
                page.url.starts_with("ui/") && page.url.ends_with(".html"),
                "{}: {}",
                page.name,
                page.url
            );
        }
    }

    #[test]
    fn peer_results_pass_through_or_parse_json_strings() {
        let direct = peer_json(json!({"ok": true, "nextVersion": "0.1.2"})).unwrap();
        assert_eq!(direct["ok"], true);
        assert_eq!(direct["nextVersion"], "0.1.2");
        let string = peer_json(json!("{\"job\":{\"phase\":\"ready\"}}")).unwrap();
        assert_eq!(string["job"]["phase"], "ready");
        let plain = peer_json(json!("签名密钥不可用")).unwrap();
        assert_eq!(plain, json!("签名密钥不可用"));
    }
    #[test]
    fn export_project_source_writes_buildable_scaffold_with_both_targets() {
        let base = components::resolve_paths_for_selftest().expect("web root");
        let data = std::env::temp_dir().join(format!(
            "webxui-source-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default()
        ));
        let paths = Paths {
            web: base.web,
            data: data.clone(),
        };
        let page = json!({
            "name": "home",
            "title": "首页",
            "snapshot": {
                "surfaceId": "home",
                "catalogId": "https://webxui.dev/catalogs/webxui/v1",
                "dataModel": {},
                "components": [
                    { "id": "root", "component": "Column", "children": ["title"] },
                    { "id": "title", "component": "Text", "text": "你好" }
                ]
            }
        });
        let about = json!({
            "name": "about",
            "title": "关于",
            "snapshot": {
                "surfaceId": "about",
                "catalogId": "https://webxui.dev/catalogs/webxui/v1",
                "dataModel": {},
                "components": [
                    { "id": "root", "component": "Column", "children": ["about-text"] },
                    { "id": "about-text", "component": "Text", "text": "关于页面" }
                ]
            }
        });
        files::save(&paths, "demo", None, &[page, about], None, None).expect("save");
        files::save_app(
            &paths,
            "demo",
            &json!({
                "id": "demoapp",
                "name": "演示应用",
                "version": "0.1.0",
                "entryPage": "home"
            }),
        )
        .expect("app");
        let engine = Engine::spawn(paths.clone()).expect("engine");
        let context = Context::from_env();
        let (exports_dir, export_cache_dir) = export_dirs(&context, &paths);
        let mut webui = Webui {
            engine,
            workbench: workbench::Workbench::for_tests(&paths),
            paths: paths.clone(),
            preview: None,
            export_engine: None,
            export_version: None,
            ui_pack_revision: None,
            exports_dir,
            export_cache_dir,
            peer: context.peer(),
            config_path: None,
            edit: EditService::new(),
            temp_dir: None,
        };
        webui
            .edit
            .table_add(
                &paths,
                &json!({
                    "id": "demo",
                    "table": {
                        "key": "flow",
                        "name": "流程",
                        "fields": [{ "key": "name", "name": "名称", "type": "text" }]
                    }
                }),
            )
            .expect("table add");
        let assets_dir = crate::assets::assets_dir(&paths, "demo");
        std::fs::create_dir_all(&assets_dir).expect("assets dir");
        std::fs::write(assets_dir.join("logo.svg"), "<svg></svg>").expect("asset");
        let out = std::env::var_os("WEBXUI_SOURCE_EXPORT_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| data.join("out"));
        let outcome = webui
            .export_project_source(&json!({
                "id": "demo",
                "outDir": out.to_string_lossy()
            }))
            .expect("source export");
        let text = match outcome {
            ToolOutcome::Text(text) => text,
            _ => panic!("expected text outcome"),
        };
        let result: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(result["ok"], true);
        assert_eq!(result["appId"], "demoapp");
        let root = out.join("demoapp");
        for path in [
            ".plugin.json",
            "build.json",
            "Cargo.toml",
            "src/main.rs",
            "build.sh",
            "package/manifest.json",
            "webxui/project.json",
            "webxui/assets/logo.svg",
            "webxui/targets/aot/index.html",
            "webxui/targets/runtime/p/home/index.html",
            "webxui/targets/runtime/p/about/index.html",
        ] {
            assert!(root.join(path).is_file(), "missing {path}");
        }
        let project_text =
            std::fs::read_to_string(root.join("webxui/project.json")).expect("project");
        assert!(project_text.contains("流程"), "table not exported");
        assert!(project_text.contains("\"about\""), "second page not exported");
        let build_sh = std::fs::read_to_string(root.join("build.sh")).expect("build.sh");
        assert!(build_sh.contains("aot|runtime"));
        assert!(build_sh.contains("plugin-tools build"));
        let manifest: Value = serde_json::from_slice(
            &std::fs::read(root.join("package/manifest.json")).expect("manifest"),
        )
        .expect("manifest json");
        assert_eq!(manifest["id"], "demoapp");
        assert_eq!(manifest["exec"]["path"], "payload/bin/demoapp");
        assert_eq!(manifest["capabilities"][0]["effect"], "read");
        let _ = std::fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn preserves_user_backend_files_on_reexport() {
        let root = std::env::temp_dir().join(format!(
            "webxui-preserve-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(root.join("src")).expect("src");
        std::fs::create_dir_all(root.join("package")).expect("package");
        std::fs::write(root.join("Cargo.toml"), "user cargo").expect("cargo");
        std::fs::write(root.join("package/manifest.json"), "{\"user\":true}").expect("manifest");
        std::fs::write(root.join("src/main.rs"), "fn main() {}").expect("main");
        let preserved = preserve_source_files(&root).expect("preserve");
        std::fs::remove_dir_all(&root).expect("clean");
        std::fs::create_dir_all(&root).expect("recreate");
        restore_source_files(&root, &preserved).expect("restore");
        assert_eq!(
            std::fs::read_to_string(root.join("src/main.rs")).expect("main"),
            "fn main() {}"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("Cargo.toml")).expect("cargo"),
            "user cargo"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("package/manifest.json")).expect("manifest"),
            "{\"user\":true}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn preview_image_skips_when_no_preview_provider_is_available() {
        let base = components::resolve_paths_for_selftest().expect("web root");
        let data = std::env::temp_dir().join(format!(
            "webxui-preview-skip-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default()
        ));
        let paths = Paths {
            web: base.web,
            data,
        };
        let engine = Engine::spawn(paths.clone()).expect("engine");
        let context = Context::from_env();
        let (exports_dir, export_cache_dir) = export_dirs(&context, &paths);
        let mut webui = Webui {
            engine,
            workbench: workbench::Workbench::for_tests(&paths),
            paths: paths.clone(),
            preview: None,
            export_engine: None,
            export_version: None,
            ui_pack_revision: None,
            exports_dir,
            export_cache_dir,
            peer: context.peer(),
            config_path: None,
            edit: EditService::new(),
            temp_dir: None,
        };
        let outcome = webui
            .page_preview_image(&json!({ "id": "demo" }))
            .expect("skip outcome");
        let text = match outcome {
            ToolOutcome::Text(text) => text,
            _ => panic!("expected text outcome"),
        };
        let value: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(value["available"], false);
        assert_eq!(value["skipped"], true);
        let _ = std::fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn preview_cache_keys_by_html_and_dimensions_and_round_trips() {
        assert_ne!(
            preview_cache_key("a", 1280, 800),
            preview_cache_key("b", 1280, 800)
        );
        assert_ne!(
            preview_cache_key("a", 1280, 800),
            preview_cache_key("a", 1280, 900)
        );
        let key = u64::MAX - 42;
        preview_cache_store(key, b"png-bytes");
        assert_eq!(
            preview_cache_lookup(key).as_deref(),
            Some(&b"png-bytes"[..])
        );
    }

    #[test]
    fn desktop_preview_client_uses_discovery_and_reads_png() {
        use std::io::{BufRead, Write};
        let root = std::env::temp_dir().join(format!(
            "webxui-desktop-client-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|value| value.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&root).expect("temp dir");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
        let port = listener.local_addr().expect("addr").port();
        let out_for_server = root.join("shot.png");
        let expected = b"\x89PNG\r\n\x1a\nfake".to_vec();
        let png = expected.clone();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = std::io::BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            reader.read_line(&mut line).expect("request");
            let request: Value = serde_json::from_str(line.trim()).expect("request json");
            assert_eq!(request["cmd"], "capture");
            assert_eq!(request["url"], "http://127.0.0.1:8787/x/");
            assert_eq!(request["width"], 1280);
            assert_eq!(request["height"], 800);
            std::fs::write(&out_for_server, &png).expect("png");
            let reply = json!({
                "ok": true,
                "result": { "path": out_for_server.to_string_lossy() }
            });
            let mut stream = stream;
            stream
                .write_all(reply.to_string().as_bytes())
                .and_then(|_| stream.write_all(b"\n"))
                .expect("reply");
        });
        std::fs::write(
            root.join("svcd-desktop-capture.json"),
            json!({ "port": port, "token": "token" }).to_string(),
        )
        .expect("discovery");
        let bytes = try_desktop_preview_image(&root, "http://127.0.0.1:8787/x/", 1280, 800)
            .expect("desktop call")
            .expect("png");
        server.join().expect("server");
        assert_eq!(bytes, expected);
        std::fs::remove_file(root.join("svcd-desktop-capture.json")).expect("remove discovery");
        assert!(try_desktop_preview_image(&root, "http://127.0.0.1:8787/x/", 1280, 800)
            .expect("no desktop")
            .is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn bundle_fat_only_applies_to_composite_projects() {
        assert!(!bundle_fat("standard", "fat"));
        assert!(!bundle_fat("standard", "thin"));
        assert!(bundle_fat("composite", "fat"));
        assert!(!bundle_fat("composite", "thin"));
    }

}
