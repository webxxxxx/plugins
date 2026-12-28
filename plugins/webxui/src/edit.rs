//! 统一编辑服务：草稿（Draft）+ 语义 Patch。
//!
//! 文档的权威状态仍是 `files::*` 落盘的 revision；草稿只在插件内存里，
//! 从某份 revision 打开，apply 只改草稿，commit 以 baseRevision 做 CAS 落盘。
//! 所有语义 Patch 都交给共享 edit-core（QuickJS）执行，插件不维护第二套校验。

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use svcd_plugin::Peer;

use crate::components::Paths;
use crate::engine::Engine;
use crate::files;
use crate::pages;
use crate::tables;

const DRAFT_TTL_SECS: u64 = 30 * 60;
const MAX_DRAFTS: usize = 32;
const MAX_DRAFT_HISTORY: usize = 20;

struct Draft {
    id: String,
    project: String,
    /// 复杂项目 workspace 目标（票据 worktree 根）；None 沿用插件 files 存储。
    workspace: Option<PathBuf>,
    base_revision: u64,
    document: Value,
    /// 待提交的 AI 组件草稿；apply 时用于扩展校验 catalog，commit 才安装。
    components: Vec<Value>,
    history: Vec<Value>,
    seq: u64,
    updated: u64,
}

pub struct EditService {
    drafts: HashMap<String, Draft>,
    next: u64,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn require_str<'a>(arguments: &'a Value, key: &str, where_: &str) -> Result<&'a str, String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{where_} 需要 {key}"))
}

fn revision_of(document: &Value) -> u64 {
    document
        .get("revision")
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

fn pages_of(document: &Value) -> Vec<Value> {
    document
        .get("pages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn page_names(document: &Value) -> Vec<String> {
    pages_of(document)
        .iter()
        .filter_map(|page| page.get("name").and_then(Value::as_str))
        .map(str::to_string)
        .collect()
}

/// 解析目标页面：显式 name 优先；只有一页时可省略。
fn page_name(document: &Value, arguments: &Value) -> Result<String, String> {
    if let Some(name) = arguments.get("page").and_then(Value::as_str) {
        if !name.is_empty() {
            return Ok(name.to_string());
        }
    }
    let names = page_names(document);
    match names.as_slice() {
        [only] => Ok(only.clone()),
        [] => Err("项目还没有页面；先调用 page_add".to_string()),
        _ => Err(format!("需要 page；可用页面：{}", names.join("、"))),
    }
}

fn workspace_arg(arguments: &Value) -> Option<PathBuf> {
    arguments
        .get("workspace")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn read_workspace_document(root: &std::path::Path) -> Result<Value, String> {
    let path = root.join("webxui").join("current.json");
    let bytes = std::fs::read(&path)
        .map_err(|error| format!("读取 {} 失败：{error}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("{} 不是有效 JSON：{error}", path.display()))
}

fn write_workspace_document(root: &std::path::Path, document: &Value) -> Result<(), String> {
    let path = root.join("webxui").join("current.json");
    let bytes = serde_json::to_vec_pretty(document).map_err(|error| error.to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
    }
    let temp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    std::fs::write(&temp, &bytes)
        .map_err(|error| format!("写入 {} 失败：{error}", temp.display()))?;
    if let Err(error) = std::fs::rename(&temp, &path) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("写入 {} 失败：{error}", path.display()));
    }
    Ok(())
}

fn find_page_mut<'a>(document: &'a mut Value, name: &str) -> Option<&'a mut Value> {
    document
        .get_mut("pages")
        .and_then(Value::as_array_mut)
        .and_then(|pages| {
            pages
                .iter_mut()
                .find(|page| page.get("name").and_then(Value::as_str) == Some(name))
        })
}

fn find_page<'a>(document: &'a Value, name: &str) -> Option<&'a Value> {
    document
        .get("pages")
        .and_then(Value::as_array)
        .and_then(|pages| {
            pages
                .iter()
                .find(|page| page.get("name").and_then(Value::as_str) == Some(name))
        })
}

fn merge_draft_components(existing: &[Value], incoming: &[Value]) -> Vec<Value> {
    let mut merged = existing.to_vec();
    for item in incoming {
        let name = item.get("name").and_then(Value::as_str);
        if let Some(pos) = name.and_then(|name| {
            merged
                .iter()
                .position(|current| current.get("name").and_then(Value::as_str) == Some(name))
        }) {
            merged[pos] = item.clone();
        } else {
            merged.push(item.clone());
        }
    }
    merged
}

fn draft_catalog(draft: &Value) -> Value {
    let mut catalog = draft
        .get("catalog")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !catalog.get("props").is_some_and(Value::is_object) {
        catalog["props"] = json!({});
    }
    catalog["category"] = json!("ai");
    catalog["origin"] = json!("ai");
    catalog
}

fn outline_page(page: &Value) -> Value {
    let snapshot = page.get("snapshot").cloned().unwrap_or(Value::Null);
    let components = snapshot
        .get("components")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|component| {
                    Some(json!({
                        "id": component.get("id")?,
                        "component": component.get("component")?,
                    }))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    json!({
        "name": page.get("name").cloned().unwrap_or(Value::Null),
        "title": page.get("title").cloned().unwrap_or(Value::Null),
        "surfaceId": snapshot.get("surfaceId").cloned().unwrap_or(Value::Null),
        "components": components,
    })
}

impl EditService {
    pub fn new() -> Self {
        Self {
            drafts: HashMap::new(),
            next: 0,
        }
    }

    fn cleanup(&mut self) {
        let cutoff = now_secs().saturating_sub(DRAFT_TTL_SECS);
        self.drafts.retain(|_, draft| draft.updated >= cutoff);
        while self.drafts.len() >= MAX_DRAFTS {
            let Some(oldest) = self
                .drafts
                .values()
                .min_by_key(|draft| draft.updated)
                .map(|draft| draft.id.clone())
            else {
                break;
            };
            self.drafts.remove(&oldest);
        }
    }

    fn draft_mut(&mut self, arguments: &Value, where_: &str) -> Result<&mut Draft, String> {
        let id = require_str(arguments, "editId", where_)?;
        self.drafts
            .get_mut(id)
            .ok_or_else(|| format!("草稿不存在或已过期：{id}"))
    }

    /// 打开草稿：从已保存文件的 revision 复制一份工作文档。
    pub fn open(&mut self, paths: &Paths, arguments: &Value) -> Result<Value, String> {
        self.cleanup();
        let workspace = workspace_arg(arguments);
        let (project, document) = if let Some(root) = &workspace {
            let document = read_workspace_document(root)?;
            let project = arguments
                .get("id")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .or_else(|| document.get("id").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_else(|| "workspace".to_string());
            (project, document)
        } else {
            let project = require_str(arguments, "id", "draft_open")?.to_string();
            let document = files::get(paths, &project)?;
            (project, document)
        };
        let actual = revision_of(&document);
        if let Some(expected) = arguments.get("baseRevision").and_then(Value::as_u64) {
            if expected != actual {
                return Err(format!(
                    "REVISION_CONFLICT actual={actual} expected={expected}；重新读取后再编辑"
                ));
            }
        }
        self.next += 1;
        let id = format!("edit-{}", self.next);
        let draft = Draft {
            id: id.clone(),
            project: project.clone(),
            workspace,
            base_revision: actual,
            document,
            components: Vec::new(),
            history: Vec::new(),
            seq: 0,
            updated: now_secs(),
        };
        let pages = page_names(&draft.document);
        self.drafts.insert(id.clone(), draft);
        Ok(json!({
            "editId": id,
            "project": project,
            "baseRevision": actual,
            "revision": actual,
            "pages": pages,
        }))
    }

    /// 在草稿上应用一组语义 ops；只改草稿，不落盘。
    pub fn apply(&mut self, engine: &Engine, arguments: &Value) -> Result<Value, String> {
        let edit_id = require_str(arguments, "editId", "draft_apply")?.to_string();
        let ops = arguments
            .get("ops")
            .and_then(Value::as_array)
            .ok_or_else(|| "draft_apply 需要 ops 数组".to_string())?
            .clone();
        let scope_ids = arguments
            .get("scopeIds")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_else(|| vec![json!("root")]);
        let page_arg = arguments.get("page").cloned();
        let incoming_components = arguments
            .get("components")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let draft = self
            .drafts
            .get(&edit_id)
            .ok_or_else(|| format!("草稿不存在或已过期：{edit_id}"))?;
        let existing_components = draft.components.clone();
        let name = page_name(&draft.document, &json!({ "page": page_arg }))?;
        let page = find_page(&draft.document, &name)
            .ok_or_else(|| format!("页面不存在：{name}"))?;
        let snapshot = page
            .get("snapshot")
            .cloned()
            .ok_or_else(|| format!("页面 {name} 缺 snapshot"))?;
        let merged_components = merge_draft_components(&existing_components, &incoming_components);
        let canonical_components = if incoming_components.is_empty() {
            existing_components
        } else {
            let parsed = engine.edit_call(
                "parseComponentDrafts",
                &json!({ "components": merged_components }),
            )?;
            parsed.as_array().cloned().unwrap_or_default()
        };
        let result = engine.edit_call(
            "applyEditPatch",
            &json!({
                "snapshot": snapshot,
                "ops": ops,
                "scopeIds": scope_ids,
                "components": canonical_components,
            }),
        )?;
        let next_snapshot = result
            .get("snapshot")
            .cloned()
            .ok_or_else(|| "编辑内核没有返回 snapshot".to_string())?;
        let diff = result.get("diff").cloned().unwrap_or(Value::Null);
        // 重新借一次：上面的不可变借用已经结束。
        let draft = self
            .drafts
            .get_mut(&edit_id)
            .expect("draft checked above");
        let previous = draft.document.clone();
        let page = find_page_mut(&mut draft.document, &name)
            .ok_or_else(|| format!("页面不存在：{name}"))?;
        page["snapshot"] = next_snapshot;
        draft.components = canonical_components;
        draft.history.push(previous);
        if draft.history.len() > MAX_DRAFT_HISTORY {
            draft.history.remove(0);
        }
        draft.seq += 1;
        draft.updated = now_secs();
        Ok(json!({
            "editId": edit_id,
            "seq": draft.seq,
            "page": name,
            "baseRevision": draft.base_revision,
            "diff": diff,
        }))
    }

    pub fn undo(&mut self, arguments: &Value) -> Result<Value, String> {
        let draft = self.draft_mut(arguments, "draft_undo")?;
        let Some(previous) = draft.history.pop() else {
            return Err("草稿没有可撤销的修改".to_string());
        };
        draft.document = previous;
        draft.seq += 1;
        draft.updated = now_secs();
        Ok(json!({
            "editId": draft.id,
            "seq": draft.seq,
            "undone": true,
        }))
    }

    pub fn discard(&mut self, arguments: &Value) -> Result<Value, String> {
        let id = require_str(arguments, "editId", "draft_discard")?.to_string();
        self.drafts
            .remove(&id)
            .ok_or_else(|| format!("草稿不存在或已过期：{id}"))?;
        Ok(json!({ "editId": id, "discarded": true }))
    }

    /// 把草稿一次写回文件；当前文件 revision 必须仍等于草稿的 baseRevision。
    /// 草稿携带的自定义组件在这里先编译校验、再安装并 reload。
    pub fn commit(
        &mut self,
        paths: &Paths,
        engine: &Engine,
        arguments: &Value,
    ) -> Result<Value, String> {
        let id = require_str(arguments, "editId", "draft_commit")?.to_string();
        let draft = self
            .drafts
            .get(&id)
            .ok_or_else(|| format!("草稿不存在或已过期：{id}"))?;
        let current = match &draft.workspace {
            Some(root) => read_workspace_document(root)?,
            None => files::get(paths, &draft.project)?,
        };
        let actual = revision_of(&current);
        if actual != draft.base_revision {
            return Err(format!(
                "REVISION_CONFLICT actual={actual} expected={}；草稿已过期，请重新打开",
                draft.base_revision
            ));
        }
        let pages = pages_of(&draft.document);
        let tokens = draft.document.get("tokens").cloned();
        let components_to_install = draft.components.clone();
        let installed_names: Vec<String> = components_to_install
            .iter()
            .filter_map(|component| component.get("name").and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        if !components_to_install.is_empty() {
            if draft.workspace.is_some() {
                return Err("workspace 页面修改请把自定义组件源码放到 webxui/components/*.svelte；不支持 components 草稿".to_string());
            }
            let builtin = engine.list()?.builtin;
            for component in &components_to_install {
                let source = component
                    .get("source")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "组件草稿缺 source".to_string())?;
                engine.validate(source, &draft_catalog(component))?;
            }
            for component in &components_to_install {
                crate::components::install_draft(paths, component, &builtin)?;
            }
            engine.reload()?;
        }
        let checkpoint = arguments.get("checkpoint").and_then(Value::as_bool) == Some(true);
        let label = arguments.get("label").and_then(Value::as_str).unwrap_or("");
        let pages_count = pages.len();
        let project = draft.project.clone();
        if let Some(root) = &draft.workspace {
            let revision = draft.base_revision + 1;
            let workspace = root.to_string_lossy().to_string();
            let mut document = draft.document.clone();
            document["revision"] = json!(revision);
            document["updatedAt"] = json!(now_secs());
            write_workspace_document(root, &document)?;
            self.drafts.remove(&id);
            return Ok(json!({
                "editId": id,
                "project": project,
                "workspace": workspace,
                "revision": revision,
                "pages": pages_count,
                "installedComponents": installed_names,
                "summary": { "saved": true },
            }));
        }
        let saved = files::save_with_tokens(
            paths,
            &draft.project,
            None,
            &pages,
            tokens.as_ref(),
            checkpoint.then_some(label),
            Some(draft.base_revision),
        )?;
        self.drafts.remove(&id);
        Ok(json!({
            "editId": id,
            "project": project,
            "revision": saved.get("revision").cloned().unwrap_or(Value::Null),
            "pages": pages_count,
            "installedComponents": installed_names,
            "summary": saved,
        }))
    }

    /// 一次性 Patch：打开临时草稿 → apply → commit；任何一步失败都丢弃草稿。
    pub fn page_apply(
        &mut self,
        paths: &Paths,
        engine: &Engine,
        arguments: &Value,
    ) -> Result<Value, String> {
        let project = arguments.get("id").and_then(Value::as_str).unwrap_or("workspace");
        let mut open_args = json!({ "id": project });
        if let Some(base) = arguments.get("baseRevision") {
            open_args["baseRevision"] = base.clone();
        }
        if let Some(workspace) = arguments.get("workspace") {
            open_args["workspace"] = workspace.clone();
        }
        let opened = self.open(paths, &open_args)?;
        let edit_id = opened
            .get("editId")
            .and_then(Value::as_str)
            .ok_or_else(|| "draft_open 没有返回 editId".to_string())?
            .to_string();
        let mut apply_args = arguments.clone();
        apply_args["editId"] = json!(edit_id);
        let applied = match self.apply(engine, &apply_args) {
            Ok(value) => value,
            Err(error) => {
                let _ = self.discard(&json!({ "editId": edit_id }));
                return Err(error);
            }
        };
        let committed = match self.commit(paths, engine, &json!({ "editId": edit_id })) {
            Ok(value) => value,
            Err(error) => {
                let _ = self.discard(&json!({ "editId": edit_id }));
                return Err(error);
            }
        };
        Ok(json!({
            "revision": committed.get("revision").cloned().unwrap_or(Value::Null),
            "page": applied.get("page").cloned().unwrap_or(Value::Null),
            "diff": applied.get("diff").cloned().unwrap_or(Value::Null),
            "installedComponents": committed
                .get("installedComponents")
                .cloned()
                .unwrap_or(json!([])),
            "summary": committed.get("summary").cloned().unwrap_or(Value::Null),
        }))
    }

    pub fn outline(&self, paths: &Paths, arguments: &Value) -> Result<Value, String> {
        let workspace = workspace_arg(arguments);
        let project = arguments
            .get("id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| "workspace".to_string());
        let document = if let Some(edit_id) = arguments.get("editId").and_then(Value::as_str) {
            self.drafts
                .get(edit_id)
                .filter(|draft| draft.project == project || draft.workspace.is_some())
                .map(|draft| draft.document.clone())
                .ok_or_else(|| format!("草稿不存在或已过期：{edit_id}"))?
        } else if let Some(root) = &workspace {
            read_workspace_document(root)?
        } else {
            files::get(paths, &require_str(arguments, "id", "page_outline")?)?
        };
        let pages = pages_of(&document);
        let outline: Vec<Value> = pages.iter().map(outline_page).collect();
        Ok(json!({
            "id": project,
            "revision": revision_of(&document),
            "pages": outline,
        }))
    }

    pub fn context(&self, paths: &Paths, arguments: &Value) -> Result<Value, String> {
        let workspace = workspace_arg(arguments);
        let project = arguments
            .get("id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| "workspace".to_string());
        let document = if let Some(edit_id) = arguments.get("editId").and_then(Value::as_str) {
            self.drafts
                .get(edit_id)
                .filter(|draft| draft.project == project || draft.workspace.is_some())
                .map(|draft| draft.document.clone())
                .ok_or_else(|| format!("草稿不存在或已过期：{edit_id}"))?
        } else if let Some(root) = &workspace {
            read_workspace_document(root)?
        } else {
            files::get(paths, &require_str(arguments, "id", "page_context")?)?
        };
        let name = page_name(&document, arguments)?;
        let page = find_page(&document, &name)
            .ok_or_else(|| format!("页面不存在：{name}"))?;
        Ok(json!({
            "id": project,
            "revision": revision_of(&document),
            "page": page,
        }))
    }

    fn edit_text(engine: &Engine, method: &str, payload: Value) -> Result<String, String> {
        let value = engine.edit_call(method, &payload)?;
        value
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("edit-core {method} 没有返回文本"))
    }

    fn clean_error(error: &str) -> String {
        // edit_call 会带上 "edit-core <method>: Error: " 前缀，修复提示只需要原因。
        error
            .rsplit(": Error: ")
            .next()
            .unwrap_or(error)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// 让宿主模型对草稿/文件的一页生成候选提案；不修改草稿或文件。
    pub fn propose(
        &mut self,
        paths: &Paths,
        engine: &Engine,
        peer: &Peer,
        arguments: &Value,
    ) -> Result<Value, String> {
        let workspace = workspace_arg(arguments);
        let project = arguments
            .get("id")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| "workspace".to_string());
        let (document, draft_revision, edit_id, draft_components) =
            if let Some(edit_id) = arguments.get("editId").and_then(Value::as_str) {
                let draft = self
                    .drafts
                    .get(edit_id)
                    .filter(|draft| draft.project == project || draft.workspace.is_some())
                    .ok_or_else(|| format!("草稿不存在或已过期：{edit_id}"))?;
                (
                    draft.document.clone(),
                    Some(draft.base_revision),
                    Some(edit_id.to_string()),
                    draft.components.clone(),
                )
            } else if let Some(root) = &workspace {
                (read_workspace_document(root)?, None, None, Vec::new())
            } else {
                (files::get(paths, &require_str(arguments, "id", "page_propose")?)?, None, None, Vec::new())
            };
        let name = page_name(&document, arguments)?;
        let page = find_page(&document, &name)
            .ok_or_else(|| format!("页面不存在：{name}"))?;
        let snapshot = page
            .get("snapshot")
            .cloned()
            .ok_or_else(|| format!("页面 {name} 缺 snapshot"))?;
        let instruction = require_str(arguments, "instruction", "page_propose")?.to_string();
        let format = arguments
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or("express")
            .to_string();
        let mut scope_ids = arguments
            .get("scopeIds")
            .or_else(|| arguments.get("selectedIds"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if scope_ids.is_empty() {
            scope_ids.push(json!("root"));
        }
        let capabilities = arguments
            .get("capabilities")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut input = json!({
            "instruction": instruction,
            "snapshot": snapshot,
            "selectedIds": scope_ids,
        });
        for key in ["round", "steer", "previous", "attachments"] {
            if let Some(value) = arguments.get(key) {
                input[key] = value.clone();
            }
        }
        let components_payload = json!(draft_components);
        let system = Self::edit_text(
            engine,
            "refineSystemPrompt",
            json!({
                "format": format,
                "capabilities": capabilities,
                "components": components_payload,
            }),
        )?;
        let user = Self::edit_text(
            engine,
            "refineUserText",
            json!({
                "format": format,
                "input": input,
                "components": components_payload,
            }),
        )?;
        let temperature = arguments
            .get("temperature")
            .and_then(Value::as_f64)
            .unwrap_or(0.2);
        let timeout_ms = arguments
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .unwrap_or(180_000);
        let mut messages = vec![
            json!({ "role": "system", "content": system }),
            json!({ "role": "user", "content": user }),
        ];
        let correction = Self::edit_text(
            engine,
            "refineCorrection",
            json!({ "format": format }),
        )?;
        let mut last_error = "refine 没有返回结果".to_string();
        for attempt in 0..3 {
            let response = peer
                .call(
                    "openai",
                    "chat",
                    json!({
                        "messages": messages,
                        "temperature": temperature,
                        "timeout_ms": timeout_ms,
                    }),
                )
                .map_err(crate::openai_error)?;
            let content = match Self::edit_text(
                engine,
                "modelContent",
                json!({ "response": response }),
            ) {
                Ok(content) => content,
                Err(error) => {
                    last_error = Self::clean_error(&error);
                    if attempt < 2 {
                        messages.push(json!({ "role": "assistant", "content": "（无效回复）" }));
                        messages.push(json!({ "role": "user", "content": correction }));
                        continue;
                    }
                    break;
                }
            };
            match engine.edit_call(
                "prepareRefineResponse",
                &json!({
                    "format": format,
                    "input": input,
                    "text": content,
                    "components": components_payload,
                }),
            ) {
                Ok(processed) => {
                    return Ok(json!({
                        "id": project,
                        "editId": edit_id,
                        "page": name,
                        "format": format,
                        "revision": revision_of(&document),
                        "baseRevision": draft_revision.unwrap_or_else(|| revision_of(&document)),
                        "proposals": processed.get("proposals").cloned().unwrap_or(json!([])),
                        "components": processed.get("components").cloned().unwrap_or(json!([])),
                    }));
                }
                Err(error) => {
                    let reason = Self::clean_error(&error);
                    last_error = reason.clone();
                    if attempt < 2 {
                        let repair = Self::edit_text(
                            engine,
                            "refineRepair",
                            json!({ "format": format, "reason": reason }),
                        )?;
                        messages.push(json!({ "role": "assistant", "content": content }));
                        messages.push(json!({ "role": "user", "content": repair }));
                    }
                }
            }
        }
        Err(last_error)
    }

    fn runtime_asset_entries(root: &std::path::Path, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) -> Result<(), String> {
        let mut stack = vec![(root.to_path_buf(), prefix.to_string())];
        while let Some((dir, base)) = stack.pop() {
            let entries = std::fs::read_dir(&dir)
                .map_err(|error| format!("读取运行时资源目录 {} 失败：{error}", dir.display()))?;
            for entry in entries {
                let entry = entry.map_err(|error| format!("读取运行时资源失败：{error}"))?;
                let path = entry.path();
                let relative = entry.file_name().to_string_lossy().to_string();
                let child = if base.is_empty() {
                    relative.clone()
                } else {
                    format!("{base}/{relative}")
                };
                if path.is_dir() {
                    stack.push((path, child));
                } else if path.is_file() {
                    let bytes = std::fs::read(&path)
                        .map_err(|error| format!("读取运行时资源 {} 失败：{error}", path.display()))?;
                    out.push((child, bytes));
                }
            }
        }
        Ok(())
    }

    /// 导出 A2UI runtime 站点文件集合（供 zip 与源码工程复用）。
    pub fn page_export_runtime_entries(
        &self,
        paths: &Paths,
        engine: &Engine,
        arguments: &Value,
    ) -> Result<Vec<(String, Vec<u8>)>, String> {
        let project = require_str(arguments, "id", "page_export")?;
        let document = if let Some(edit_id) = arguments.get("editId").and_then(Value::as_str) {
            self.drafts
                .get(edit_id)
                .filter(|draft| draft.project == project)
                .map(|draft| draft.document.clone())
                .ok_or_else(|| format!("草稿不存在或已过期：{edit_id}"))?
        } else {
            files::get(paths, &project)?
        };
        let name = page_name(&document, arguments)?;
        let page = find_page(&document, &name)
            .ok_or_else(|| format!("页面不存在：{name}"))?
            .clone();
        let snapshot = page
            .get("snapshot")
            .cloned()
            .ok_or_else(|| format!("页面 {name} 缺 snapshot"))?;
        let title = page.get("title").and_then(Value::as_str).unwrap_or(&name).to_string();
        let imported_all: Vec<Value> = engine
            .list()
            .map(|list| list.imported)
            .unwrap_or_default();
        let mut used_imported: Vec<Value> = Vec::new();
        let mut module_map = serde_json::Map::new();
        if let Some(components) = snapshot.get("components").and_then(Value::as_array) {
            for item in components {
                let Some(kind) = item.get("component").and_then(Value::as_str) else {
                    continue;
                };
                let Some(entry) = imported_all
                    .iter()
                    .find(|row| row.get("name").and_then(Value::as_str) == Some(kind))
                else {
                    continue;
                };
                if used_imported
                    .iter()
                    .any(|row| row.get("name").and_then(Value::as_str) == Some(kind))
                {
                    continue;
                }
                // 模块按 /rt/ 为运行时基准编译；站点从根目录提供服务时可用。
                let module = engine.module(kind, "/rt/")?;
                module_map.insert(
                    kind.to_string(),
                    json!({
                        "implementation": module.implementation,
                        "adapter": module.adapter,
                        "css": module.css,
                    }),
                );
                used_imported.push(entry.clone());
            }
        }
        let preview_dir = paths.web.join("preview");
        let html = std::fs::read_to_string(preview_dir.join("preview.html"))
            .map_err(|error| format!("读取 preview.html 失败：{error}"))?;
        // 预览页把页面名取自 /p/<name>；把页面放到 p/<name>/index.html 并用
        // 相对路径引用根 assets，静态站点从根目录访问时无需修改预览构建。
        let mut html = html
            .replace("src=\"/assets/", "src=\"../../assets/")
            .replace("href=\"/assets/", "href=\"../../assets/")
            .replace("href=\"/webxui.svg\"", "href=\"../../webxui.svg\"");
        let page_json = json!({
            "title": page.get("title").cloned().unwrap_or(json!(name)),
            "snapshot": snapshot,
            "responsive": page.get("responsive").cloned().unwrap_or(Value::Null),
            "imported": used_imported,
            "modules": module_map,
        });
        let page_literal = serde_json::to_string(&page_json)
            .map_err(|error| format!("序列化页面失败：{error}"))?
            .replace('<', "\\u003c");
        let shim = format!(
            "<script>window.__WX_EXPORT_PAGE__ = {page_literal};\n\
(function() {{\n\
  var conf = window.__WX_EXPORT_PAGE__;\n\
  var real = window.fetch.bind(window);\n\
  function json(value) {{ return new Response(JSON.stringify(value), {{ status: 200, headers: {{ 'content-type': 'application/json' }} }}); }}\n\
  window.fetch = function(input, init) {{\n\
    var url = typeof input === 'string' ? input : (input && input.url ? input.url : '');\n\
    if (url.indexOf('/api/page/') === 0) return Promise.resolve(json({{ title: conf.title, snapshot: conf.snapshot, responsive: conf.responsive }}));\n\
    if (url === '/api/components') return Promise.resolve(json({{ builtin: [], imported: conf.imported || [] }}));\n\
    if (url.indexOf('/api/component/') === 0) {{\n\
      var name = decodeURIComponent(url.slice('/api/component/'.length).split('?')[0]);\n\
      var module = conf.modules && conf.modules[name];\n\
      if (!module) return Promise.resolve(new Response('not found', {{ status: 404 }}));\n\
      return Promise.resolve(json(module));\n\
    }}\n\
    return real(input, init);\n\
  }};\n\
}})();\n</script>\n"
        );
        if let Some(index) = html.find("<script type=\"module\"") {
            html.insert_str(index, &shim);
        } else {
            html.push_str(&shim);
        }
        let mut entries: Vec<(String, Vec<u8>)> = vec![
            (
                "index.html".to_string(),
                format!(
                    "<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"/><meta http-equiv=\"refresh\" content=\"0; url=./p/{name}/\"/><title>{title} · WebxUI</title></head><body><a href=\"./p/{name}/\">打开页面 {name}</a></body></html>",
                    name = crate::preview::escape_for_html(&name),
                    title = crate::preview::escape_for_html(&title),
                )
                .into_bytes(),
            ),
            (format!("p/{name}/index.html"), html.into_bytes()),
        ];
        let assets_root = paths.web.join("editor").join("assets");
        if assets_root.is_dir() {
            Self::runtime_asset_entries(&assets_root, "assets", &mut entries)?;
        }
        let rt_root = paths.web.join("editor").join("rt");
        if rt_root.is_dir() {
            Self::runtime_asset_entries(&rt_root, "rt", &mut entries)?;
        }
        for extra in ["icons-index.json", "icons-sprite.svg"] {
            let file = paths.web.join("editor").join(extra);
            if file.is_file() {
                let bytes = std::fs::read(&file)
                    .map_err(|error| format!("读取运行时图标资源 {extra} 失败：{error}"))?;
                entries.push((extra.to_string(), bytes));
            }
        }
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(entries)
    }

    /// 导出整个项目的多页面 runtime 站点：每页在 p/<name>/，根 index 跳入口页，
    /// 共用 assets/ 与 rt/ 资源。
    pub fn project_export_runtime_entries(
        &self,
        paths: &Paths,
        engine: &Engine,
        arguments: &Value,
    ) -> Result<Vec<(String, Vec<u8>)>, String> {
        let project = require_str(arguments, "id", "page_export")?.to_string();
        let edit_id = arguments
            .get("editId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let document = if let Some(edit_id) = edit_id.as_deref() {
            self.drafts
                .get(edit_id)
                .filter(|draft| draft.project == project)
                .map(|draft| draft.document.clone())
                .ok_or_else(|| format!("草稿不存在或已过期：{edit_id}"))?
        } else {
            files::get(paths, &project)?
        };
        let pages = pages_of(&document);
        if pages.is_empty() {
            return Err("项目没有可导出的页面".to_string());
        }
        let names: Vec<String> = pages
            .iter()
            .filter_map(|page| page.get("name").and_then(Value::as_str).map(str::to_string))
            .collect();
        let requested = arguments
            .get("entryPage")
            .and_then(Value::as_str)
            .or_else(|| {
                document
                    .get("app")
                    .and_then(|app| app.get("entryPage"))
                    .and_then(Value::as_str)
            })
            .unwrap_or("");
        let entry = if requested.is_empty() || !names.iter().any(|name| name == requested) {
            names.first().cloned().unwrap_or_default()
        } else {
            requested.to_string()
        };
        let mut merged: std::collections::BTreeMap<String, Vec<u8>> =
            std::collections::BTreeMap::new();
        for page in &pages {
            let name = page.get("name").and_then(Value::as_str).unwrap_or("");
            if name.is_empty() {
                continue;
            }
            let mut page_args = json!({ "id": project, "page": name });
            if let Some(edit_id) = edit_id.as_deref() {
                page_args["editId"] = json!(edit_id);
            }
            let entries = self.page_export_runtime_entries(paths, engine, &page_args)?;
            for (path, bytes) in entries {
                if path == "index.html" {
                    continue;
                }
                merged.insert(path, bytes);
            }
        }
        let title = pages
            .iter()
            .find(|page| page.get("name").and_then(Value::as_str) == Some(entry.as_str()))
            .and_then(|page| page.get("title").and_then(Value::as_str))
            .unwrap_or(&entry)
            .to_string();
        let root = format!(
            "<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"/>\
<meta http-equiv=\"refresh\" content=\"0; url=./p/{name}/\"/>\
<title>{title} · WebxUI</title></head><body>\
<a href=\"./p/{name}/\">打开页面 {name}</a> · <a href=\"./p/{name}/\">{title}</a></body></html>",
            name = crate::preview::escape_for_html(&entry),
            title = crate::preview::escape_for_html(&title),
        );
        let mut entries: Vec<(String, Vec<u8>)> = merged.into_iter().collect();
        entries.push(("index.html".to_string(), root.into_bytes()));
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(entries)
    }

    /// 导出 A2UI runtime 站点 ZIP：内嵌 snapshot 与预览构建产物，页面内 fetch
    /// 由一层小 shim 回答 /api/page 与 /api/components，不依赖插件服务。
    pub fn page_export_runtime_zip(
        &self,
        paths: &Paths,
        engine: &Engine,
        arguments: &Value,
    ) -> Result<Vec<u8>, String> {
        let entries = self.page_export_runtime_entries(paths, engine, arguments)?;
        crate::export_zip::build_zip(&entries)
    }

    /// 导出页面：svelte 源码 / json 快照 / aot 静态 HTML。支持文件或草稿页面。
    pub fn page_export(
        &self,
        paths: &Paths,
        engine: &Engine,
        arguments: &Value,
    ) -> Result<Value, String> {
        let project = require_str(arguments, "id", "page_export")?.to_string();
        let format = arguments
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or("svelte");
        if !matches!(format, "svelte" | "json" | "aot") {
            return Err(format!(
                "不支持的 page_export format：{format}（支持 svelte / json / aot）"
            ));
        }
        let document = if let Some(edit_id) = arguments.get("editId").and_then(Value::as_str) {
            self.drafts
                .get(edit_id)
                .filter(|draft| draft.project == project)
                .map(|draft| draft.document.clone())
                .ok_or_else(|| format!("草稿不存在或已过期：{edit_id}"))?
        } else {
            files::get(paths, &project)?
        };
        let name = page_name(&document, arguments)?;
        let page = find_page(&document, &name)
            .ok_or_else(|| format!("页面不存在：{name}"))?;
        let snapshot = page
            .get("snapshot")
            .cloned()
            .ok_or_else(|| format!("页面 {name} 缺 snapshot"))?;
        let title = page.get("title").and_then(Value::as_str).unwrap_or(&name);
        let revision = revision_of(&document);
        match format {
            "json" => Ok(json!({
                "id": project,
                "page": name,
                "revision": revision,
                "format": "json",
                "title": title,
                "snapshot": snapshot,
                "responsive": page.get("responsive").cloned().unwrap_or(Value::Null),
            })),
            "svelte" => {
                let out = engine.compile_source(&snapshot.to_string())?;
                let initial_data: Value =
                    serde_json::from_str(&out.data).unwrap_or(Value::Null);
                Ok(json!({
                    "id": project,
                    "page": name,
                    "revision": revision,
                    "format": "svelte",
                    "componentName": out.component,
                    "source": out.source,
                    "data": initial_data,
                }))
            }
            _ => {
                let responsive = page.get("responsive").map(Value::to_string);
                let tokens = document.get("tokens").map(Value::to_string);
                let out = engine.render_with(
                    &snapshot.to_string(),
                    Some(title),
                    responsive.as_deref(),
                    tokens.as_deref(),
                )?;
                Ok(json!({
                    "id": project,
                    "page": name,
                    "revision": revision,
                    "format": "aot",
                    "title": out.title,
                    "html": out.html,
                    "bytes": out.html.len(),
                    "cssBytes": out.css_bytes,
                    "bodyBytes": out.body_bytes,
                    "components": out.components,
                    "ms": out.ms,
                }))
            }
        }
    }

    /// 向项目追加一张数据表；复用 tables 的规范化与迁移规划，不绕过破坏性检查。
    pub fn table_add(&self, paths: &Paths, arguments: &Value) -> Result<Value, String> {
        let project = require_str(arguments, "id", "table_add")?;
        let table = arguments
            .get("table")
            .filter(|value| value.is_object())
            .ok_or_else(|| "table_add 需要 table 对象".to_string())?
            .clone();
        let document = files::get(paths, project)?;
        let mut all = document
            .get("tables")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        all.push(table);
        let normalized = tables::normalize_tables(&Value::Array(all))?;
        let added = normalized.last().cloned().unwrap_or(Value::Null);
        let base = revision_of(&document);
        let saved = tables::save_tables(
            paths,
            project,
            &Value::Array(normalized),
            Some(base),
            false,
        )?;
        Ok(json!({
            "id": project,
            "table": added,
            "revision": saved.get("revision").cloned().unwrap_or(Value::Null),
            "summary": saved,
        }))
    }

    /// 新建项目：没有默认页面，页面由 `page_add` 显式创建。
    pub fn project_create(&self, paths: &Paths, arguments: &Value) -> Result<Value, String> {
        let id = require_str(arguments, "id", "project_create")?;
        let name = arguments.get("name").and_then(Value::as_str);
        files::create(paths, id, name, None)
    }

    /// 添加一个页面：默认生成只有 root Column 的空画布。
    pub fn page_add(&self, paths: &Paths, arguments: &Value) -> Result<Value, String> {
        let project = require_str(arguments, "id", "page_add")?;
        let name = require_str(arguments, "name", "page_add")?;
        pages::validate_name(name)?;
        let title = arguments
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(name);
        let document = files::get(paths, project)?;
        let mut pages = pages_of(&document);
        if pages.iter().any(|page| page.get("name").and_then(Value::as_str) == Some(name)) {
            return Err(format!("页面已存在：{name}"));
        }
        let snapshot = arguments
            .get("snapshot")
            .cloned()
            .unwrap_or_else(|| {
                json!({
                    "surfaceId": name,
                    "catalogId": "https://webxui.dev/catalogs/webxui/v1",
                    "dataModel": {},
                    "components": [
                        { "id": "root", "component": "Column", "children": [] }
                    ]
                })
            });
        pages.push(json!({
            "name": name,
            "title": title,
            "snapshot": snapshot,
        }));
        let base = revision_of(&document);
        let tokens = document.get("tokens").cloned();
        let saved = files::save_with_tokens(
            paths,
            project,
            None,
            &pages,
            tokens.as_ref(),
            None,
            Some(base),
        )?;
        Ok(json!({
            "id": project,
            "page": name,
            "title": title,
            "revision": saved.get("revision").cloned().unwrap_or(Value::Null),
            "summary": saved,
        }))
    }
}

impl Default for EditService {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{resolve_paths_for_selftest, Paths};

    fn temp_paths() -> Paths {
        let base = resolve_paths_for_selftest().expect("web root");
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default();
        Paths {
            web: base.web,
            data: std::env::temp_dir().join(format!("webxui-edit-{}-{stamp}", std::process::id())),
        }
    }

    #[test]
    fn draft_applies_ops_and_commits_with_revision_guard() {
        let paths = temp_paths();
        let engine = Engine::spawn(paths.clone()).expect("engine");
        let mut edit = EditService::new();
        edit.project_create(&paths, &json!({ "id": "demo", "name": "演示" }))
            .expect("project");
        edit.page_add(&paths, &json!({ "id": "demo", "name": "home", "title": "首页" }))
            .expect("page");
        let opened = edit
            .open(&paths, &json!({ "id": "demo" }))
            .expect("open draft");
        let edit_id = opened["editId"].as_str().expect("edit id").to_string();
        let applied = edit
            .apply(
                &engine,
                &json!({
                    "editId": edit_id,
                    "page": "home",
                    "ops": [
                        { "kind": "addComponent", "parentId": "root", "component": { "id": "title", "component": "Text", "text": "标题" } }
                    ]
                }),
            )
            .expect("apply");
        assert!(applied["diff"].as_array().is_some());
        // 草稿没有改落盘文件
        let before = files::get(&paths, "demo").expect("get");
        assert_eq!(before["revision"], 2);
        let committed = edit
            .commit(&paths, &engine, &json!({ "editId": edit_id }))
            .expect("commit");
        assert_eq!(committed["revision"], 3);
        let after = files::get(&paths, "demo").expect("get after");
        let root = &after["pages"][0]["snapshot"]["components"];
        assert!(root.as_array().expect("components").len() >= 2);
        // 草稿已消费
        assert!(edit.undo(&json!({ "editId": edit_id })).is_err());
        let _ = std::fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn stale_draft_commit_is_rejected_and_can_be_discarded() {
        let paths = temp_paths();
        let engine = Engine::spawn(paths.clone()).expect("engine");
        let mut edit = EditService::new();
        edit.project_create(&paths, &json!({ "id": "demo" }))
            .expect("project");
        edit.page_add(&paths, &json!({ "id": "demo", "name": "home" }))
            .expect("page");
        let opened = edit.open(&paths, &json!({ "id": "demo" })).expect("open");
        let edit_id = opened["editId"].as_str().expect("edit id").to_string();
        // 外部再写一次，草稿 baseRevision 过期
        edit.page_add(&paths, &json!({ "id": "demo", "name": "about" }))
            .expect("second page");
        let error = edit
            .commit(&paths, &engine, &json!({ "editId": edit_id }))
            .expect_err("stale draft must conflict");
        assert!(error.contains("REVISION_CONFLICT"), "{error}");
        edit.discard(&json!({ "editId": edit_id })).expect("discard");
        let _ = std::fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn draft_components_are_installed_only_on_commit() {
        let paths = temp_paths();
        let engine = Engine::spawn(paths.clone()).expect("engine");
        let mut edit = EditService::new();
        edit.project_create(&paths, &json!({ "id": "demo" }))
            .expect("project");
        edit.page_add(&paths, &json!({ "id": "demo", "name": "home" }))
            .expect("page");
        let opened = edit.open(&paths, &json!({ "id": "demo" })).expect("open");
        let edit_id = opened["editId"].as_str().expect("edit id").to_string();
        let draft = json!({
            "name": "HoverCard",
            "title": "悬停操作卡片",
            "description": "测试组件",
            "catalog": {
                "props": { "label": { "type": "string" } },
                "slots": { "children": "children" }
            },
            "source": "<script>let { label = '卡片', children } = $props();</script><div>{label}{#if children}{@render children()}{/if}</div>"
        });
        let applied = edit
            .apply(
                &engine,
                &json!({
                    "editId": edit_id,
                    "page": "home",
                    "ops": [
                        {
                            "kind": "addComponent",
                            "parentId": "root",
                            "component": { "id": "card", "component": "HoverCard", "label": "你好" }
                        }
                    ],
                    "components": [draft]
                }),
            )
            .expect("apply with draft component");
        assert!(applied["diff"].as_array().is_some());
        let component_dir = paths.components_dir().join("HoverCard");
        assert!(!component_dir.exists(), "parse/apply must not install component");
        let committed = edit
            .commit(&paths, &engine, &json!({ "editId": edit_id }))
            .expect("commit");
        assert_eq!(
            committed["installedComponents"],
            json!(["HoverCard"]),
            "{committed}"
        );
        assert!(component_dir.is_dir());
        let installed = engine.list().expect("list").imported;
        assert!(installed.iter().any(|item| item["name"] == "HoverCard"));
        let _ = std::fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn table_add_appends_and_normalizes_table() {
        let paths = temp_paths();
        let edit = EditService::new();
        edit.project_create(&paths, &json!({ "id": "demo" }))
            .expect("project");
        let added = edit
            .table_add(
                &paths,
                &json!({
                    "id": "demo",
                    "table": {
                        "key": "flow",
                        "name": "流程",
                        "fields": [
                            { "key": "name", "name": "名称", "type": "text" }
                        ]
                    }
                }),
            )
            .expect("table add");
        assert_eq!(added["table"]["key"], "flow");
        assert!(added["table"]["tableId"].as_str().is_some());
        let after = files::get(&paths, "demo").expect("file");
        assert_eq!(after["tables"].as_array().map(Vec::len), Some(1));
        let _ = std::fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn page_apply_is_atomic_when_patch_fails() {
        let paths = temp_paths();
        let engine = Engine::spawn(paths.clone()).expect("engine");
        let mut edit = EditService::new();
        edit.project_create(&paths, &json!({ "id": "demo" }))
            .expect("project");
        edit.page_add(&paths, &json!({ "id": "demo", "name": "home" }))
            .expect("page");
        let error = edit
            .page_apply(
                &paths,
                &engine,
                &json!({
                    "id": "demo",
                    "page": "home",
                    "ops": [
                        { "kind": "setProp", "componentId": "ghost", "prop": "text", "value": "x" }
                    ]
                }),
            )
            .expect_err("bad patch must fail");
        assert!(!error.is_empty());
        let after = files::get(&paths, "demo").expect("file");
        assert_eq!(after["revision"], 2, "failed patch must not bump revision");
        let _ = std::fs::remove_dir_all(&paths.data);
    }
}

#[cfg(test)]
mod propose_tests {
    use super::*;
    use crate::components::{resolve_paths_for_selftest, Paths};

    fn temp_paths() -> Paths {
        let base = resolve_paths_for_selftest().expect("web root");
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default();
        Paths {
            web: base.web,
            data: std::env::temp_dir().join(format!("webxui-propose-{}-{stamp}", std::process::id())),
        }
    }

    #[test]
    fn edit_core_prepares_express_prompt_and_validates_response() {
        let paths = temp_paths();
        let engine = Engine::spawn(paths.clone()).expect("engine");
        let snapshot = json!({
            "surfaceId": "home",
            "catalogId": "https://webxui.dev/catalogs/webxui/v1",
            "dataModel": {},
            "components": [
                { "id": "root", "component": "Column", "children": ["title"] },
                { "id": "title", "component": "Text", "text": "旧标题" }
            ]
        });
        let system = engine
            .edit_call(
                "refineSystemPrompt",
                &json!({ "format": "express", "capabilities": [] }),
            )
            .expect("system prompt")
            .as_str()
            .expect("text")
            .to_string();
        assert!(system.contains("A2UI Express"));
        let input = json!({
            "instruction": "把标题改短",
            "snapshot": snapshot,
            "selectedIds": ["root"]
        });
        let user = engine
            .edit_call(
                "refineUserText",
                &json!({ "format": "express", "input": input }),
            )
            .expect("user text")
            .as_str()
            .expect("text")
            .to_string();
        assert!(user.contains("Instruction: 把标题改短"));
        let processed = engine
            .edit_call(
                "prepareRefineResponse",
                &json!({
                    "format": "express",
                    "input": input,
                    "text": "<a2ui>\nsurface(\"home\", update=true)\ntitle = Text(text=\"新标题\", id=\"title\")\n</a2ui>"
                }),
            )
            .expect("prepared");
        assert_eq!(processed["proposals"].as_array().map(Vec::len), Some(1));
        assert_eq!(processed["components"].as_array().map(Vec::len), Some(0));
        let content = engine
            .edit_call(
                "modelContent",
                &json!({ "response": { "choices": [{ "message": { "content": "OK" } }] } }),
            )
            .expect("content");
        assert_eq!(content.as_str(), Some("OK"));
        let _ = std::fs::remove_dir_all(&paths.data);
    }
}

#[cfg(test)]
mod export_tests {
    use super::*;
    use crate::components::{resolve_paths_for_selftest, Paths};

    fn temp_paths() -> Paths {
        let base = resolve_paths_for_selftest().expect("web root");
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default();
        Paths {
            web: base.web,
            data: std::env::temp_dir().join(format!("webxui-export-{}-{stamp}", std::process::id())),
        }
    }

    #[test]
    fn page_export_supports_json_svelte_and_aot() {
        let paths = temp_paths();
        let engine = Engine::spawn(paths.clone()).expect("engine");
        let edit = EditService::new();
        edit.project_create(&paths, &json!({ "id": "demo" }))
            .expect("project");
        edit.page_add(&paths, &json!({ "id": "demo", "name": "home", "title": "首页" }))
            .expect("page");
        let as_json = edit
            .page_export(&paths, &engine, &json!({ "id": "demo", "page": "home", "format": "json" }))
            .expect("json export");
        assert_eq!(as_json["format"], "json");
        assert_eq!(as_json["snapshot"]["surfaceId"], "home");
        let as_svelte = edit
            .page_export(
                &paths,
                &engine,
                &json!({ "id": "demo", "page": "home", "format": "svelte" }),
            )
            .expect("svelte export");
        assert_eq!(as_svelte["format"], "svelte");
        assert!(as_svelte["source"].as_str().is_some_and(|s| s.contains("Column")));
        assert!(as_svelte["componentName"].as_str().is_some_and(|s| s.contains("Page")));
        let as_aot = edit
            .page_export(&paths, &engine, &json!({ "id": "demo", "page": "home", "format": "aot" }))
            .expect("aot export");
        assert_eq!(as_aot["format"], "aot");
        assert!(as_aot["html"].as_str().is_some_and(|s| s.contains("<!doctype html>")));
        let _ = std::fs::remove_dir_all(&paths.data);
    }
}

#[cfg(test)]
mod runtime_export_tests {
    use super::*;
    use crate::components::{resolve_paths_for_selftest, Paths};
    use std::io::{Cursor, Read as _};

    fn temp_paths() -> Paths {
        let base = resolve_paths_for_selftest().expect("web root");
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default();
        Paths {
            web: base.web,
            data: std::env::temp_dir().join(format!("webxui-runtime-{}-{stamp}", std::process::id())),
        }
    }

    #[test]
    fn project_runtime_export_contains_every_page() {
        let paths = temp_paths();
        let engine = Engine::spawn(paths.clone()).expect("engine");
        let edit = EditService::new();
        edit.project_create(&paths, &json!({ "id": "demo" }))
            .expect("project");
        edit.page_add(&paths, &json!({ "id": "demo", "name": "home", "title": "首页" }))
            .expect("home");
        edit.page_add(&paths, &json!({ "id": "demo", "name": "about", "title": "关于" }))
            .expect("about");
        let entries = edit
            .project_export_runtime_entries(&paths, &engine, &json!({ "id": "demo" }))
            .expect("runtime project entries");
        let root = entries
            .iter()
            .find(|(path, _)| path == "index.html")
            .map(|(_, bytes)| String::from_utf8_lossy(bytes).to_string())
            .expect("root");
        assert!(root.contains("./p/home/"));
        assert!(entries.iter().any(|(path, _)| path == "p/home/index.html"));
        assert!(entries.iter().any(|(path, _)| path == "p/about/index.html"));
        assert!(entries.iter().any(|(path, _)| path.starts_with("assets/")));
        let _ = std::fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn runtime_export_embeds_imported_component_modules() {
        let paths = temp_paths();
        let catalog = crate::components::load(&paths).expect("catalog");
        let builtin = catalog.builtin_names();
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/samples/status-pill.zip"
        ))
        .expect("sample zip");
        let package = crate::components::extract(&bytes, &builtin).expect("extract");
        crate::components::install(&paths, &package).expect("install");
        let engine = Engine::spawn(paths.clone()).expect("engine");
        let edit = EditService::new();
        edit.project_create(&paths, &json!({ "id": "demo" }))
            .expect("project");
        let snapshot = json!({
            "surfaceId": "home",
            "catalogId": "https://webxui.dev/catalogs/webxui/v1",
            "dataModel": {},
            "components": [
                { "id": "root", "component": "Column", "children": ["pill"] },
                { "id": "pill", "component": "StatusPill", "label": "正常", "tone": "ok" }
            ]
        });
        edit.page_add(
            &paths,
            &json!({ "id": "demo", "name": "home", "title": "首页", "snapshot": snapshot }),
        )
        .expect("page");
        let entries = edit
            .page_export_runtime_entries(&paths, &engine, &json!({ "id": "demo", "page": "home" }))
            .expect("runtime entries");
        let index = entries
            .iter()
            .find(|(path, _)| path == "p/home/index.html")
            .map(|(_, bytes)| String::from_utf8_lossy(bytes).to_string())
            .expect("page index");
        assert!(index.contains("StatusPill"));
        assert!(index.contains("\"modules\""));
        assert!(entries.iter().any(|(path, _)| path == "rt/svelte.js"));
        assert!(entries.iter().any(|(path, _)| path == "rt/svelte-a2ui.js"));
        let _ = std::fs::remove_dir_all(&paths.data);
    }

    #[test]
    fn runtime_export_zip_embeds_snapshot_and_preview_assets() {
        let paths = temp_paths();
        let engine = Engine::spawn(paths.clone()).expect("engine");
        let edit = EditService::new();
        edit.project_create(&paths, &json!({ "id": "demo" }))
            .expect("project");
        edit.page_add(&paths, &json!({ "id": "demo", "name": "home", "title": "首页" }))
            .expect("page");
        let bytes = edit
            .page_export_runtime_zip(&paths, &engine, &json!({ "id": "demo", "page": "home" }))
            .expect("runtime zip");
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("zip");
        let mut root = String::new();
        archive
            .by_name("index.html")
            .expect("root index")
            .read_to_string(&mut root)
            .expect("root text");
        assert!(root.contains("./p/home/"));
        let mut index = String::new();
        archive
            .by_name("p/home/index.html")
            .expect("page index")
            .read_to_string(&mut index)
            .expect("page text");
        assert!(index.contains("../../assets/"));
        assert!(index.contains("__WX_EXPORT_PAGE__"));
        assert!(index.contains("\"title\":\"首页\""));
        assert!(archive.file_names().any(|name| name.starts_with("assets/")));
        let _ = std::fs::remove_dir_all(&paths.data);
    }
}
