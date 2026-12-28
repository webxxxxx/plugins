//! WebXUI 插件（ADR-0075）：标准 Vite + Svelte 5 + Tailwind 项目能力、Svelte 编辑器
//! 文件/组件/UI Pack 能力、工作台流程与标准 spk 发布。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use svcd_plugin::{log_error, log_info, CallError, Context, Exit, Peer, Plugin, ToolOutcome};

mod components;
mod preview;
mod publish;
mod refine_config;
mod svelte_components;
mod svelte_pages;
mod svelte_ui_packs;
mod standard_project;
mod workbench;
mod workbench_config;

use components::Paths;
use preview::Preview;

const CAPABILITIES: &[&str] = &[
    "refine",
    "publish_workspace",
    "preview_url",
    "wb_attachment_get",
    "wb_release_attachment_get",
    "wb_release_attachment_reveal",
    "svelte_files_list",
    "svelte_file_read",
    "svelte_file_write",
    "svelte_build",
    "svelte_components_list",
    "svelte_component_manifest_write",
    "ui_packs",
    "ui_pack_install",
    "wb_project_create",
    "wb_project_list",
    "wb_project_get",
    "wb_project_resources",
    "wb_project_upgrade",
    "wb_project_rename",
    "wb_project_delete",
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
    "wb_bind_workspace",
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
    "wb_diagnostics",
];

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

pub(crate) fn peer_json(value: Value) -> Result<Value, String> {
    match value {
        Value::String(text) => {
            Ok(serde_json::from_str::<Value>(&text).unwrap_or_else(|_| Value::String(text)))
        }
        other => Ok(other),
    }
}

struct PeerFlowHost<'a> {
    peer: &'a Peer,
    preview_base: Option<String>,
    temp_dir: Option<PathBuf>,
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


fn publish_in_flight() -> &'static Mutex<HashMap<String, String>> {
    static GATE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    GATE.get_or_init(|| Mutex::new(HashMap::new()))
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
    arguments
        .get("workspace")
        .and_then(Value::as_str)
        .map(|workspace| format!("workspace:{workspace}"))
        .ok_or_else(|| "publish_workspace 需要 workspace".to_string())
}

struct Webui {
    paths: Paths,
    workbench: workbench::Workbench,
    preview: Option<Preview>,
    peer: Peer,
    temp_dir: Option<PathBuf>,
}

impl Webui {
    fn ui_pack_index(&mut self) -> Result<Value, String> {
        let root = svelte_ui_packs::plugins_root_from_env()
            .ok_or_else(|| "宿主没有提供插件目录（SVCD_PLUGIN_DIR）".to_string())?;
        Ok(svelte_ui_packs::index(&root))
    }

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
        let plugins_root = svelte_ui_packs::plugins_root_from_env()
            .ok_or_else(|| "宿主没有提供插件目录（SVCD_PLUGIN_DIR）".to_string())?;
        let pack = svelte_ui_packs::resolve_pack(&plugins_root, plugin_id, &pack_id, &pack_version)?;
        let workspace = crate::workbench::project_workspace(&self.paths, &project_id)?;
        svelte_ui_packs::install_component(&pack, &workspace, &component)
    }

    fn start_publish_task(&self, arguments: &Value) -> Result<Value, String> {
        let key = publish_gate_key(arguments)?;
        {
            let mut gate = publish_in_flight()
                .lock()
                .map_err(|_| "发布任务表锁失效".to_string())?;
            if let Some(existing) = gate.get(&key).cloned() {
                if existing.starts_with("starting:") {
                    return Err("该工作区已有发布任务正在启动".to_string());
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
            gate.insert(key.clone(), format!("starting:{key}"));
        }
        let arguments = arguments.clone();
        let peer = self.peer.clone();
        let workbench = self.workbench.clone();
        let gate_key = key.clone();
        let task = match self.workbench.spawn_task("workbench.publish", None, move |_context| {
            let _gate = PublishGateGuard(gate_key);
            let pending_publish = arguments
                .get("pending_id")
                .and_then(Value::as_str)
                .is_some();
            let result = if pending_publish {
                match workbench::begin_pending_publish(&workbench, &arguments) {
                    Ok(_) => publish::publish_workspace(&peer, &workbench, &arguments),
                    Err(error) => Err(error),
                }
            } else {
                publish::publish_workspace(&peer, &workbench, &arguments)
            };
            if pending_publish {
                match &result {
                    Ok(value) => {
                        if let Err(error) =
                            workbench::finish_pending_publish(&workbench, &arguments, value)
                        {
                            log_error!("finish pending release: {error}");
                        }
                    }
                    Err(error) => {
                        if let Err(mark_error) =
                            workbench::fail_pending_publish(&workbench, &arguments, error)
                        {
                            log_error!("mark pending release failed: {mark_error}");
                        }
                    }
                }
            }
            result
        }) {
            Ok(task) => task,
            Err(error) => {
                if let Ok(mut gate) = publish_in_flight().lock() {
                    let sentinel = format!("starting:{key}");
                    if gate.get(&key).map(String::as_str) == Some(sentinel.as_str()) {
                        gate.remove(&key);
                    }
                }
                return Err(error);
            }
        };
        let task_id = task.id.clone();
        if let Ok(mut gate) = publish_in_flight().lock() {
            if gate.get(&key).map(|value| value.starts_with("starting:")).unwrap_or(false) {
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

    fn attachment_get(&self, arguments: &Value) -> Result<ToolOutcome, String> {
        let (path, mime, name) = workbench::attachment_file(&self.paths, arguments)?;
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("读取附件 {} 失败：{error}", path.display()))?;
        self.write_blob(&bytes, &name, &mime)
    }

    fn release_attachment_get(&self, arguments: &Value) -> Result<ToolOutcome, String> {
        let (path, name) = workbench::release_attachment_file(&self.paths, arguments)?;
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("读取发布附件 {} 失败：{error}", path.display()))?;
        self.write_blob(&bytes, &name, "application/octet-stream")
    }

    fn preview_url(&self, arguments: &Value) -> Result<Value, String> {
        let preview = self
            .preview
            .as_ref()
            .ok_or_else(|| "预览服务没有启动：检查端口占用或 WEBXUI_PREVIEW_BIND".to_string())?;
        let url = match arguments.get("project_id").and_then(Value::as_str) {
            Some(id) => format!("{}/svelte/{id}/", preview.base),
            None => preview.base.clone(),
        };
        Ok(json!({ "base": preview.base, "url": url }))
    }
}

impl Plugin for Webui {
    const CAPABILITIES: &'static [&'static str] = CAPABILITIES;

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        if name == "publish_workspace" {
            return match self.start_publish_task(arguments) {
                Ok(value) => ToolOutcome::text(value.to_string()),
                Err(error) => ToolOutcome::error(error),
            };
        }
        match name {
            "preview_url" => match self.preview_url(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "refine" => match self.refine(arguments) {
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
            "ui_packs" => match self.ui_pack_index() {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
            "ui_pack_install" => match self.ui_pack_install(arguments) {
                Ok(output) => ToolOutcome::text(output.to_string()),
                Err(error) => ToolOutcome::error(error),
            },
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
}

impl Webui {
    fn refine(&self, arguments: &Value) -> Result<Value, String> {
        let messages = arguments
            .get("messages")
            .and_then(Value::as_array)
            .ok_or_else(|| "refine 需要 messages 数组".to_string())?;
        if messages.is_empty() {
            return Err("refine 的 messages 不能为空".to_string());
        }
        self.peer
            .call("openai", "chat", arguments.clone())
            .map_err(openai_error)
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
    let paths = match components::resolve_paths(&context) {
        Ok(paths) => paths,
        Err(error) => {
            log_error!("{error}");
            return;
        }
    };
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
    log_info!("webxui ready; web root {}", paths.web.display());
    let peer = context.peer();
    let temp_dir = context.temp_dir().map(PathBuf::from);
    let workbench = workbench::Workbench::new(&paths, &context);
    if let Some(receiver) = context.host_events() {
        workbench::spawn_host_event_listener(peer.clone(), receiver, workbench.clone());
    }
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
            paths,
            workbench,
            preview,
            peer,
            temp_dir,
        },
    )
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
}
