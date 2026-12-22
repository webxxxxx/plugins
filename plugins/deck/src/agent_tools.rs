//! Agent 工具面的 Deck 能力：与 DSH deck 插件同名（经宿主投影为 deck_*），
//! 覆盖 context/issue_list/issue_get/issue_create/issue_patch/issue_report/
//! map_snapshot/map_link/map_plan_create/work_route/probe。
//! 读写复用本地 Markdown 后端；扩展字段（正文/进度/原话/指派）直接按原文布局维护。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use crate::backend::{IssueCreate, TrackerBackend};
use crate::domain::{Document, Effort, IssueSummary, Snapshot};
use crate::markdown::{is_open_status, parse_markdown};
use crate::markdown_write::{
    add_original_words, add_progress, append_comment, apply_metadata, replace_body, FieldUpdate,
    FieldValue,
};
use crate::work_route;
use crate::workspace::Workspace;

pub const CONTEXT: &str = "context";
pub const ISSUE_CREATE: &str = "issue_create";
pub const ISSUE_LIST: &str = "issue_list";
pub const ISSUE_GET: &str = "issue_get";
pub const ISSUE_PATCH: &str = "issue_patch";
pub const ISSUE_REPORT: &str = "issue_report";
pub const MAP_SNAPSHOT: &str = "map_snapshot";
pub const MAP_LINK: &str = "map_link";
pub const MAP_PLAN_CREATE: &str = "map_plan_create";
pub const WORK_ROUTE: &str = "work_route";
pub const PROBE: &str = "probe";

const HOWTO: &str = "写票前先调 deck_context 确认工作区与后端。建票用 deck_issue_create（kind=map/spec/map-ticket/spec-ticket/bug/issue）；补边用 deck_map_link；改票、认领与改状态用 deck_issue_patch；上报当前在办哪张票用 deck_issue_report；读一张票用 deck_issue_get；看地图全部子票用 deck_map_snapshot；按状态/label/assignee 列行用 deck_issue_list；在办表用 deck_work_route。";

const LOCAL_HOWTO_SUFFIX: &str = "本地 Markdown 建票契约：每个 effort 一个目录（嵌套时写相对路径，如 pdf-edit/zh-font-edit）；规格在 .scratch/<effort>/spec.md，地图在 .scratch/<effort>/map.md，实施票/地图子票/普通票在 .scratch/<effort>/issues/<NN>-<slug>.md。规格的规范引用是 <effort>/spec（也接受 spec.md 路径、<目录 basename>/spec 旧写法，以及带 effort/feature 的 00）。建票一律走 deck_issue_create：kind=spec/map 建顶层容器，kind=spec-ticket 必须带 parentKey 指向规格，kind=map-ticket 必须带 parentKey 与 label，kind=bug/issue 建普通票；编号、frontmatter 与 part_of 由工具写入并归一化为规范 key，不要手写 .scratch 下的票文件。补边用 deck_map_link；改票/认领/关票用 deck_issue_patch；规格下没有实施票或实施票未全部关闭时不能关闭，关规格必须在同一次调用里带 comment。本地 Markdown 的目录归属是父子关系的事实来源，手写票也会归到所在 effort 的规格/地图，但推荐始终用 deck 工具建票。";

fn howto_for(backend_id: &str) -> String {
    if matches!(backend_id, "local-markdown" | "local-git") {
        format!("{HOWTO}{LOCAL_HOWTO_SUFFIX}")
    } else {
        HOWTO.to_string()
    }
}

fn ok(text: impl Into<String>, data: Value) -> Value {
    json!({"status": "ok", "text": text.into(), "data": data})
}

fn unsupported(text: impl Into<String>, data: Value) -> Value {
    json!({
        "status": "unsupported",
        "reason": "bad-args",
        "text": text.into(),
        "data": data
    })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn string_arg(object: &Map<String, Value>, key: &str) -> Option<String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn bool_arg(object: &Map<String, Value>, key: &str) -> bool {
    object.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn string_list(object: &Map<String, Value>, key: &str) -> Result<Vec<String>, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => {
            let mut out = Vec::new();
            for item in items {
                let Some(text) = item.as_str() else {
                    return Err(format!("{key} 必须只包含字符串"));
                };
                let text = text.trim();
                if !text.is_empty() && !out.iter().any(|value| value == text) {
                    out.push(text.to_string());
                }
            }
            Ok(out)
        }
        Some(Value::String(text)) => Ok(vec![text.trim().to_string()]),
        Some(_) => Err(format!("{key} 必须是字符串数组")),
    }
}

fn normalize_scope_reference(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    let normalized = trimmed.replace('\\', "/");
    if normalized.is_empty()
        || normalized.starts_with('/')
        || normalized.ends_with('/')
        || normalized.contains(':')
        || normalized.contains(['*', '?', '"', '<', '>', '|'])
        || normalized.chars().any(char::is_control)
        || normalized
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(format!("目录名不合法：{value}"));
    }
    Ok(normalized)
}

fn scope_of(object: &Map<String, Value>) -> Result<(Option<String>, Option<String>), String> {
    let effort = string_arg(object, "effort");
    let feature = string_arg(object, "feature");
    if effort.is_some() && feature.is_some() {
        return Err("effort 与 feature 只能填一个".to_string());
    }
    let effort = effort
        .as_deref()
        .map(normalize_scope_reference)
        .transpose()?;
    let feature = feature
        .as_deref()
        .map(normalize_scope_reference)
        .transpose()?;
    Ok((effort, feature))
}

fn scope_effort(object: &Map<String, Value>) -> Option<String> {
    string_arg(object, "effort").or_else(|| string_arg(object, "feature"))
}

fn slugify(title: &str, fallback: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in title.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        fallback.to_string()
    } else {
        slug.chars()
            .take(60)
            .collect::<String>()
            .trim_end_matches('-')
            .to_string()
    }
}

fn quote_yaml(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn issue_key(issue: &IssueSummary) -> String {
    issue
        .number
        .map(|number| number.to_string())
        .unwrap_or_else(|| issue.slug.clone())
}

fn map_key(effort: &Effort) -> String {
    effort.slug.clone()
}

fn spec_key(effort: &Effort) -> String {
    format!("{}/spec", effort.slug)
}

fn effort_basename(slug: &str) -> &str {
    slug.rsplit('/').next().unwrap_or(slug)
}

fn normalize_ref(raw: &str) -> String {
    raw.trim().trim_start_matches('#').replace('\\', "/")
}

fn find_effort_by_ref<'a>(snapshot: &'a Snapshot, reference: &str) -> Option<&'a Effort> {
    let normalized = normalize_ref(reference);
    if let Some(effort) = snapshot
        .efforts
        .iter()
        .find(|effort| effort.slug.eq_ignore_ascii_case(&normalized))
    {
        return Some(effort);
    }
    let mut matches = snapshot
        .efforts
        .iter()
        .filter(|effort| effort_basename(&effort.slug).eq_ignore_ascii_case(&normalized));
    let first = matches.next()?;
    if matches.next().is_none() {
        Some(first)
    } else {
        None
    }
}

fn spec_ref_matches(effort: &Effort, spec: &Document, normalized: &str) -> bool {
    let slug = effort.slug.as_str();
    let base = effort_basename(slug);
    normalized.eq_ignore_ascii_case(&format!("{slug}/spec"))
        || normalized.eq_ignore_ascii_case(&format!("{base}/spec"))
        || normalized.eq_ignore_ascii_case(&spec.path)
        || spec
            .frontmatter
            .get("id")
            .is_some_and(|id| normalized.eq_ignore_ascii_case(id.trim()))
        || (effort.map.is_none()
            && (normalized.eq_ignore_ascii_case(slug) || normalized.eq_ignore_ascii_case(base)))
}

fn map_ref_matches(effort: &Effort, map: &Document, normalized: &str) -> bool {
    normalized.eq_ignore_ascii_case(&effort.slug)
        || normalized.eq_ignore_ascii_case(&map.path)
        || map
            .frontmatter
            .get("id")
            .is_some_and(|id| normalized.eq_ignore_ascii_case(id.trim()))
}

fn canonical_parent_ref(target: &Target) -> String {
    match target {
        Target::Map(slug) => slug.clone(),
        Target::Spec(slug) => format!("{slug}/spec"),
        Target::Issue(issue) => issue.id.clone(),
    }
}

fn doc_is_open(doc: &Document) -> bool {
    is_open_status(doc.status.as_deref())
}

fn issue_row(snapshot: &Snapshot, issue: &IssueSummary) -> Value {
    let blocked_by: Vec<String> = issue
        .blocked_by_ids
        .iter()
        .filter_map(|id| {
            snapshot.efforts.iter().find_map(|effort| {
                effort
                    .issues
                    .iter()
                    .find(|candidate| &candidate.id == id)
                    .map(issue_key)
            })
        })
        .collect();
    json!({
        "key": issue_key(issue),
        "title": issue.title,
        "state": if issue.is_open { "open" } else { "closed" },
        "type": issue.issue_type.as_deref().unwrap_or("issue"),
        "labels": issue.labels,
        "assignees": issue.assignees,
        "blockedBy": blocked_by,
        "parentKey": issue.part_of,
        "updatedAt": issue.updated_at.map(|value| value.to_string()).unwrap_or_default(),
        "url": issue.path,
        "effortId": issue.effort
    })
}

fn map_row(effort: &Effort) -> Option<Value> {
    let map = effort.map.as_ref()?;
    Some(json!({
        "key": map_key(effort),
        "title": map.title,
        "state": if doc_is_open(map) { "open" } else { "closed" },
        "type": "map",
        "labels": map.labels,
        "assignees": Vec::<String>::new(),
        "blockedBy": Vec::<String>::new(),
        "updatedAt": String::new(),
        "url": map.path,
        "effortId": effort.slug
    }))
}

fn spec_row(effort: &Effort) -> Option<Value> {
    let spec = effort.spec.as_ref()?;
    Some(json!({
        "key": spec_key(effort),
        "title": spec.title,
        "state": if doc_is_open(spec) { "open" } else { "closed" },
        "type": "spec",
        "labels": spec.labels,
        "assignees": Vec::<String>::new(),
        "blockedBy": Vec::<String>::new(),
        "updatedAt": String::new(),
        "url": spec.path,
        "effortId": effort.slug
    }))
}

#[derive(Debug, Clone)]
enum Target {
    Map(String),
    Spec(String),
    Issue(IssueSummary),
}

fn find_issue<'a>(
    snapshot: &'a Snapshot,
    key: &str,
    scope: Option<&str>,
) -> Option<&'a IssueSummary> {
    let normalized = normalize_ref(key);
    if let Some(issue) = snapshot
        .efforts
        .iter()
        .flat_map(|effort| effort.issues.iter())
        .find(|issue| {
            issue.id.eq_ignore_ascii_case(&normalized)
                || issue.path.eq_ignore_ascii_case(&normalized)
        })
    {
        return Some(issue);
    }
    let (scope_prefix, bare) = match normalized.rsplit_once('/') {
        Some((left, right)) => (Some(left), right),
        None => (None, normalized.as_str()),
    };
    let wanted_scope = scope_prefix.or(scope);
    let mut matches = snapshot.efforts.iter().flat_map(|effort| {
        effort.issues.iter().filter(move |issue| {
            if let Some(scope) = wanted_scope {
                if !issue.effort.eq_ignore_ascii_case(scope)
                    && !effort_basename(&issue.effort).eq_ignore_ascii_case(scope)
                {
                    return false;
                }
            }
            issue.slug.eq_ignore_ascii_case(bare)
                || issue.number.map(|n| n.to_string()).as_deref() == Some(bare)
                || issue.number.map(|n| format!("{n:02}")).as_deref() == Some(bare)
        })
    });
    matches.next()
}

fn resolve_zero_container(
    snapshot: &Snapshot,
    scope: Option<&str>,
    object: &Map<String, Value>,
) -> Result<Target, String> {
    let Some(scope) = scope else {
        return Err("引用 00 时必须带 effort 或 feature 指明目录".to_string());
    };
    let Some(found) = find_effort_by_ref(snapshot, scope) else {
        return Err(format!("找不到工作单元：{scope}"));
    };
    if found.spec.is_some() && object.contains_key("feature") {
        return Ok(Target::Spec(found.slug.clone()));
    }
    if found.map.is_some() {
        return Ok(Target::Map(found.slug.clone()));
    }
    if found.spec.is_some() {
        return Ok(Target::Spec(found.slug.clone()));
    }
    Err(format!("工作单元没有地图或规格：{scope}"))
}

fn resolve_target(
    snapshot: &Snapshot,
    key: &str,
    scope: Option<&str>,
    object: &Map<String, Value>,
) -> Result<Target, String> {
    let normalized = normalize_ref(key);
    if normalized.is_empty() {
        return Err("缺少票号 key".to_string());
    }
    // 第一层：规范 key（map=<effort>、spec=<effort>/spec）与文件路径。
    for effort in &snapshot.efforts {
        if let Some(map) = &effort.map {
            if normalized.eq_ignore_ascii_case(&effort.slug)
                || normalized.eq_ignore_ascii_case(&map.path)
            {
                return Ok(Target::Map(effort.slug.clone()));
            }
        }
        if let Some(spec) = &effort.spec {
            if normalized.eq_ignore_ascii_case(&format!("{}/spec", effort.slug))
                || normalized.eq_ignore_ascii_case(&spec.path)
            {
                return Ok(Target::Spec(effort.slug.clone()));
            }
        }
    }
    // 第二层：历史/别名引用（basename/spec、frontmatter id、单容器 effort slug、00）。
    let mut aliases = Vec::new();
    if normalized == "00" {
        if let Some(found) = scope_effort(object) {
            return resolve_zero_container(snapshot, Some(&found), object);
        }
    } else if let Some(prefix) = normalized.strip_suffix("/00") {
        return resolve_zero_container(snapshot, Some(prefix), object);
    }
    for effort in &snapshot.efforts {
        if let Some(map) = &effort.map {
            if map_ref_matches(effort, map, &normalized) {
                aliases.push(Target::Map(effort.slug.clone()));
            }
        }
        if let Some(spec) = &effort.spec {
            if spec_ref_matches(effort, spec, &normalized) {
                aliases.push(Target::Spec(effort.slug.clone()));
            }
        }
    }
    aliases.sort_by(|left, right| canonical_parent_ref(left).cmp(&canonical_parent_ref(right)));
    aliases.dedup_by(|left, right| canonical_parent_ref(left) == canonical_parent_ref(right));
    if aliases.len() > 1 {
        let names: Vec<String> = aliases.iter().map(canonical_parent_ref).collect();
        return Err(format!(
            "引用 {key} 有歧义，匹配到多个容器：{}；请写完整 <effort>/spec 或 spec.md 路径",
            names.join("、")
        ));
    }
    if let Some(target) = aliases.into_iter().next() {
        return Ok(target);
    }
    if normalized == "spec" {
        if let Some(scope) = scope {
            if let Some(found) = find_effort_by_ref(snapshot, scope) {
                if found.spec.is_some() {
                    return Ok(Target::Spec(found.slug.clone()));
                }
            }
            return Err(format!("工作单元没有规格：{scope}"));
        }
        let specs: Vec<&Effort> = snapshot
            .efforts
            .iter()
            .filter(|effort| effort.spec.is_some())
            .collect();
        if let [only] = specs.as_slice() {
            return Ok(Target::Spec(only.slug.clone()));
        }
        if specs.len() > 1 {
            return Err("引用 spec 有歧义，请带规格 key 或路径".to_string());
        }
    }
    if let Some(issue) = find_issue(snapshot, &normalized, scope) {
        return Ok(Target::Issue(issue.clone()));
    }
    Err(format!("找不到票：{key}"))
}

fn open_workspace(snapshot: &Snapshot) -> Result<Workspace, String> {
    Workspace::open(&snapshot.workspace)
}

fn read_issue_text(
    workspace: &Workspace,
    issue: &IssueSummary,
) -> Result<(PathBuf, String), String> {
    workspace.read_existing(Path::new(&issue.id))
}

fn doc_path(snapshot: &Snapshot, effort: &str, file: &str) -> PathBuf {
    let root = PathBuf::from(&snapshot.tracker_root);
    if root.as_os_str().is_empty() || root == Path::new(".") {
        PathBuf::from(effort).join(file)
    } else {
        root.join(effort).join(file)
    }
}

fn snapshot_issue<'a>(snapshot: &'a Snapshot, id: &str) -> Option<&'a IssueSummary> {
    snapshot
        .efforts
        .iter()
        .flat_map(|effort| effort.issues.iter())
        .find(|issue| issue.id == id)
}

fn target_scope(target: &Target) -> Option<String> {
    match target {
        Target::Map(slug) | Target::Spec(slug) => Some(slug.clone()),
        Target::Issue(issue) => Some(issue.effort.clone()),
    }
}

fn fnv_digest(text: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn section_of(body: &str, query: &str) -> Option<(String, String)> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let lines: Vec<&str> = body.lines().collect();
    let mut start = None;
    let mut name = String::new();
    for (index, line) in lines.iter().enumerate() {
        if let Some(rest) = line.trim_start().strip_prefix("## ") {
            if rest.to_lowercase().contains(&q) {
                start = Some(index);
                name = rest.trim().to_string();
                break;
            }
        }
    }
    let start = start?;
    let end = lines
        .iter()
        .enumerate()
        .skip(start + 1)
        .find_map(|(index, line)| line.trim_start().starts_with("## ").then_some(index))
        .unwrap_or(lines.len());
    Some((name, lines[start + 1..end].join("\n").trim().to_string()))
}

fn excerpt(text: &str, limit: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= limit {
        return text.to_string();
    }
    let mut out: String = chars[..limit].iter().collect();
    out.push_str("\n…（已截断，用 body='full' 读全文）");
    out
}

pub fn dispatch(
    name: &str,
    object: &Map<String, Value>,
    backend: &dyn TrackerBackend,
    data_dir: Option<&Path>,
) -> Result<Value, String> {
    let result = match name {
        CONTEXT => context(backend),
        ISSUE_CREATE => {
            let snapshot = backend.snapshot()?;
            issue_create(backend, &snapshot, object)
        }
        ISSUE_LIST => issue_list(backend, object),
        ISSUE_GET => issue_get(backend, object),
        ISSUE_PATCH => issue_patch(backend, object),
        ISSUE_REPORT => issue_report(backend, object, data_dir),
        MAP_SNAPSHOT => map_snapshot(backend, object),
        MAP_LINK => map_link(backend, object),
        MAP_PLAN_CREATE => map_plan_create(backend, object, data_dir),
        WORK_ROUTE => work_route_tool(backend, object, data_dir),
        PROBE => probe(backend),
        other => Err(format!("未知 Deck Agent 工具：{other}")),
    }?;
    if matches!(
        name,
        ISSUE_CREATE | ISSUE_PATCH | MAP_LINK | MAP_PLAN_CREATE
    ) && result.get("status").and_then(Value::as_str) == Some("ok")
    {
        // 对齐 DSH：写类 deck 工具成功后自动记入当前会话工作路线，胶囊/在办表不必等
        // Agent 额外调用 deck_issue_report。记录失败不阻断本次写操作。
        let _ = record_work_route_for_write(backend, object, data_dir, name, &result);
    }
    Ok(result)
}

fn record_work_route_for_write(
    backend: &dyn TrackerBackend,
    object: &Map<String, Value>,
    data_dir: Option<&Path>,
    tool: &str,
    result: &Value,
) -> Result<(), String> {
    let action = match tool {
        ISSUE_CREATE => "create",
        ISSUE_PATCH => "edit",
        MAP_LINK => "link",
        MAP_PLAN_CREATE => "plan",
        _ => return Ok(()),
    };
    let Some(session_id) = string_arg(object, "sessionId") else {
        return Ok(());
    };
    let snapshot = backend.snapshot()?;
    let data = result.get("data").unwrap_or(&Value::Null);
    let mut tickets: Vec<(String, String, String, String)> = Vec::new();
    match tool {
        ISSUE_CREATE | ISSUE_PATCH => {
            if let Some(row) = data.get("issue").filter(|row| row.is_object()).or_else(|| {
                if tool == ISSUE_CREATE && data.is_object() {
                    Some(data)
                } else {
                    None
                }
            }) {
                let key = row.get("key").and_then(Value::as_str).unwrap_or("");
                if !key.is_empty() {
                    tickets.push((
                        key.to_string(),
                        row.get("title")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        row.get("state")
                            .and_then(Value::as_str)
                            .unwrap_or("open")
                            .to_string(),
                        row.get("effortId")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    ));
                }
            }
        }
        MAP_LINK => {
            if let Some(rows) = data.get("readback").and_then(Value::as_array) {
                for row in rows {
                    let key = row.get("key").and_then(Value::as_str).unwrap_or("");
                    if key.is_empty() {
                        continue;
                    }
                    tickets.push((
                        key.to_string(),
                        row.get("title")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        row.get("state")
                            .and_then(Value::as_str)
                            .unwrap_or("open")
                            .to_string(),
                        row.get("effortId")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    ));
                }
            }
        }
        MAP_PLAN_CREATE => {
            let effort = data
                .get("map")
                .and_then(|row| row.get("effortId"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if let Some(children) = data.get("children").and_then(Value::as_array) {
                for child in children {
                    let key = child.get("key").and_then(Value::as_str).unwrap_or("");
                    if key.is_empty() {
                        continue;
                    }
                    tickets.push((
                        key.to_string(),
                        child
                            .get("title")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        "open".to_string(),
                        effort.to_string(),
                    ));
                }
            }
        }
        _ => {}
    }
    for (key, title, state, effort) in tickets {
        let resolved = find_issue(
            &snapshot,
            &key,
            if effort.is_empty() {
                None
            } else {
                Some(effort.as_str())
            },
        );
        let (title, state) = match resolved {
            Some(issue) => (
                issue.title.clone(),
                if issue.is_open { "open" } else { "closed" }.to_string(),
            ),
            None => (title, state),
        };
        work_route::record(
            data_dir,
            &snapshot.workspace,
            &session_id,
            &key,
            &title,
            &state,
            action,
            now_ms(),
        )?;
    }
    Ok(())
}

fn context(backend: &dyn TrackerBackend) -> Result<Value, String> {
    let snapshot = backend.snapshot()?;
    let maps: Vec<Value> = snapshot.efforts.iter().filter_map(map_row).collect();
    let data = json!({
        "workspace": {"root": snapshot.workspace, "source": "session"},
        "backend": {"id": snapshot.backend, "trackerRoot": snapshot.tracker_root, "writable": snapshot.writable},
        "capabilities": snapshot.capabilities,
        "maps": maps,
        "howto": howto_for(&snapshot.backend)
    });
    Ok(ok(
        format!(
            "这里是 {}，后端 {}（{}），地图 {} 张。",
            snapshot.workspace,
            snapshot.backend,
            snapshot.tracker_root,
            maps.len()
        ),
        data,
    ))
}

fn all_rows(snapshot: &Snapshot) -> Vec<Value> {
    let mut rows = Vec::new();
    for effort in &snapshot.efforts {
        if let Some(row) = map_row(effort) {
            rows.push(row);
        }
        if let Some(row) = spec_row(effort) {
            rows.push(row);
        }
        for issue in &effort.issues {
            rows.push(issue_row(snapshot, issue));
        }
    }
    rows
}

fn issue_list(backend: &dyn TrackerBackend, object: &Map<String, Value>) -> Result<Value, String> {
    let (scope_e, scope_f) = scope_of(object)?;
    let snapshot = backend.snapshot()?;
    let state = string_arg(object, "state")
        .unwrap_or_else(|| "open".to_string())
        .to_lowercase();
    let kind = string_arg(object, "type")
        .unwrap_or_else(|| "all".to_string())
        .to_lowercase();
    let labels = string_list(object, "labels")?;
    let assignee = string_arg(object, "assignee").map(|value| value.to_lowercase());
    let query = string_arg(object, "query").map(|value| value.to_lowercase());
    let limit = object
        .get("limit")
        .and_then(Value::as_u64)
        .map(|value| value.clamp(1, 200) as usize)
        .unwrap_or(50);
    let scope = scope_e.or(scope_f);
    let mut rows: Vec<Value> = all_rows(&snapshot)
        .into_iter()
        .filter(|row| {
            let row_state = row["state"].as_str().unwrap_or("open");
            let row_type = row["type"].as_str().unwrap_or("issue");
            let row_effort = row["effortId"].as_str().unwrap_or("");
            if state != "all" && row_state != state {
                return false;
            }
            if kind != "all" && row_type != kind {
                return false;
            }
            if let Some(scope) = scope.as_deref() {
                if !row_effort.eq_ignore_ascii_case(scope) {
                    return false;
                }
            }
            let row_labels: Vec<&str> = row["labels"]
                .as_array()
                .map(|items| items.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if labels
                .iter()
                .any(|label| !row_labels.contains(&label.as_str()))
            {
                return false;
            }
            if let Some(assignee) = assignee.as_deref() {
                let assignees: Vec<String> = row["assignees"]
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_lowercase)
                            .collect()
                    })
                    .unwrap_or_default();
                if !assignees.contains(&assignee.to_string()) {
                    return false;
                }
            }
            if let Some(query) = query.as_deref() {
                let title = row["title"].as_str().unwrap_or("").to_lowercase();
                let mut matched = title.contains(query);
                if !matched {
                    if let Some(id) = row["url"].as_str() {
                        if let Some(detail) = backend.issue_detail(id).ok() {
                            matched = detail.body.to_lowercase().contains(query);
                        }
                    }
                }
                if !matched {
                    return false;
                }
            }
            true
        })
        .collect();
    let total = rows.len();
    let truncated = total > limit;
    rows.truncate(limit);
    let data =
        json!({"total": total, "returned": rows.len(), "truncated": truncated, "rows": rows});
    Ok(ok(
        format!("列出 {} 张票（返回 {} 张）。", total, data["returned"]),
        data,
    ))
}

fn issue_get(backend: &dyn TrackerBackend, object: &Map<String, Value>) -> Result<Value, String> {
    let snapshot = backend.snapshot()?;
    let key = string_arg(object, "key").ok_or_else(|| "缺 key".to_string())?;
    let (scope_e, scope_f) = scope_of(object)?;
    let scope = scope_e.or(scope_f);
    let target = resolve_target(&snapshot, &key, scope.as_deref(), object)?;
    let body_mode = string_arg(object, "body")
        .unwrap_or_else(|| "excerpt".to_string())
        .to_lowercase();
    let section_query = string_arg(object, "section");
    let comment_limit = object
        .get("comments")
        .and_then(Value::as_u64)
        .map(|value| value.min(200) as usize)
        .unwrap_or(0);
    match target {
        Target::Issue(issue) => {
            let detail = backend.issue_detail(&issue.id)?;
            let progress = {
                let workspace = open_workspace(&snapshot)?;
                read_issue_text(&workspace, &issue)
                    .ok()
                    .and_then(|(_, text)| parse_markdown(&text, &issue.slug).progress())
            };
            let body_text = if let Some(section) = section_query.as_deref() {
                section_of(&detail.body, section)
                    .map(|(_, text)| text)
                    .unwrap_or_default()
            } else if body_mode == "full" {
                detail.body.clone()
            } else {
                excerpt(&detail.body, 2000)
            };
            let blocking: Vec<Value> = snapshot
                .efforts
                .iter()
                .flat_map(|effort| effort.issues.iter())
                .filter(|other| other.blocked_by_ids.contains(&issue.id))
                .map(|other| json!({"key": issue_key(other), "title": other.title, "state": if other.is_open { "open" } else { "closed" }}))
                .collect();
            let blocked: Vec<Value> = issue
                .blocked_by_ids
                .iter()
                .filter_map(|id| snapshot_issue(&snapshot, id))
                .map(|other| json!({"key": issue_key(other), "title": other.title, "state": if other.is_open { "open" } else { "closed" }}))
                .collect();
            let comments: Vec<Value> = detail
                .comments
                .iter()
                .take(comment_limit)
                .map(|comment| json!({"author": comment.author, "body": comment.body}))
                .collect();
            let data = json!({
                "key": issue_key(&issue),
                "title": detail.summary.title,
                "state": if detail.summary.is_open { "open" } else { "closed" },
                "type": detail.summary.issue_type.as_deref().unwrap_or("issue"),
                "labels": detail.summary.labels,
                "assignees": detail.summary.assignees,
                "updatedAt": detail.summary.updated_at.map(|v| v.to_string()).unwrap_or_default(),
                "url": detail.summary.path,
                "effortId": detail.summary.effort,
                "commentCount": detail.comments.len(),
                "body": body_text,
                "bodyDigest": fnv_digest(&detail.body),
                "progress": {"percent": progress, "note": ""},
                "blockedBy": blocked,
                "blocking": if bool_arg(object, "blocking") || !object.contains_key("blocking") { blocking } else { Vec::<Value>::new() },
                "parentKey": detail.summary.part_of,
                "comments": comments
            });
            Ok(ok(
                format!(
                    "票 {}（{}），状态 {}。",
                    issue_key(&issue),
                    detail.summary.title,
                    if detail.summary.is_open {
                        "open"
                    } else {
                        "closed"
                    }
                ),
                data,
            ))
        }
        Target::Map(slug) | Target::Spec(slug) => {
            let effort = snapshot
                .efforts
                .iter()
                .find(|item| item.slug == slug)
                .ok_or_else(|| format!("找不到工作单元：{slug}"))?;
            let is_map = matches!(
                resolve_target(&snapshot, &key, scope.as_deref(), object)?,
                Target::Map(_)
            );
            let doc = if is_map {
                effort
                    .map
                    .as_ref()
                    .ok_or_else(|| format!("地图不存在：{slug}"))?
            } else {
                effort
                    .spec
                    .as_ref()
                    .ok_or_else(|| format!("规格不存在：{slug}"))?
            };
            let body_text = if let Some(section) = section_query.as_deref() {
                section_of(&doc.body, section)
                    .map(|(_, text)| text)
                    .unwrap_or_default()
            } else if body_mode == "full" {
                doc.body.clone()
            } else {
                excerpt(&doc.body, 2000)
            };
            let data = json!({
                "key": if is_map { slug.clone() } else { format!("{}/spec", slug) },
                "title": doc.title,
                "state": if doc_is_open(doc) { "open" } else { "closed" },
                "type": if is_map { "map" } else { "spec" },
                "labels": doc.labels,
                "assignees": Vec::<String>::new(),
                "url": doc.path,
                "effortId": slug,
                "body": body_text,
                "bodyDigest": fnv_digest(&doc.body),
                "progress": {"percent": doc.progress, "note": ""},
                "children": effort.issues.iter().map(|issue| issue_row(&snapshot, issue)).collect::<Vec<_>>()
            });
            Ok(ok(
                format!(
                    "{}（{}）。",
                    if is_map { "地图" } else { "规格" },
                    doc.title
                ),
                data,
            ))
        }
    }
}

fn map_snapshot(
    backend: &dyn TrackerBackend,
    object: &Map<String, Value>,
) -> Result<Value, String> {
    let snapshot = backend.snapshot()?;
    let key = string_arg(object, "key").or_else(|| scope_effort(object));
    let (scope_e, scope_f) = scope_of(object)?;
    let scope = scope_e.or(scope_f);
    let target = match key.as_deref() {
        Some(key) => resolve_target(&snapshot, key, scope.as_deref(), object)?,
        None => {
            let effort = scope
                .clone()
                .or_else(|| snapshot.efforts.first().map(|e| e.slug.clone()))
                .ok_or_else(|| "缺地图 key".to_string())?;
            resolve_target(&snapshot, &effort, Some(&effort), object)?
        }
    };
    let slug = match &target {
        Target::Map(slug) => slug.clone(),
        Target::Spec(slug) => return Err(format!("{slug} 是规格，不是地图")),
        Target::Issue(issue) => return Err(format!("{} 是任务票，不是地图", issue_key(issue))),
    };
    let effort = snapshot
        .efforts
        .iter()
        .find(|item| item.slug == slug)
        .ok_or_else(|| format!("找不到地图工作单元：{slug}"))?;
    let map = effort
        .map
        .as_ref()
        .ok_or_else(|| format!("地图不存在：{slug}"))?;
    let detail = string_arg(object, "detail")
        .unwrap_or_else(|| "full".to_string())
        .to_lowercase();
    let thick = detail != "thin";
    let children: Vec<Value> = effort
        .issues
        .iter()
        .map(|issue| issue_row(&snapshot, issue))
        .collect();
    let counts = json!({
        "total": effort.issues.len(),
        "open": effort.issues.iter().filter(|issue| issue.is_open).count(),
        "closed": effort.issues.iter().filter(|issue| !issue.is_open).count()
    });
    let mut edges: Vec<Value> = Vec::new();
    for issue in &effort.issues {
        for target_id in &issue.blocked_by_ids {
            edges.push(json!({
                "from": issue_key(issue),
                "to": snapshot_issue(&snapshot, target_id).map(issue_key).unwrap_or_else(|| target_id.clone())
            }));
        }
    }
    let data = json!({
        "key": map_key(effort),
        "title": map.title,
        "state": if doc_is_open(map) { "open" } else { "closed" },
        "labels": map.labels,
        "body": if thick { map.body.clone() } else { String::new() },
        "progress": map.progress,
        "effortId": effort.slug,
        "children": children,
        "counts": counts,
        "edges": edges
    });
    Ok(ok(
        format!(
            "地图「{}」共有 {} 张子票（未完成 {} 张）。",
            map.title, counts["total"], counts["open"]
        ),
        data,
    ))
}

fn create_document(
    snapshot: &Snapshot,
    kind: &str,
    effort: &str,
    title: &str,
    body: Option<&str>,
    labels: &[String],
) -> Result<Value, String> {
    let workspace = open_workspace(snapshot)?;
    let relative = doc_path(
        snapshot,
        effort,
        if kind == "map" { "map.md" } else { "spec.md" },
    );
    let workspace_rel = workspace.relative(&workspace.root().join(&relative));
    if workspace_rel
        .as_ref()
        .is_ok_and(|path| workspace.root().join(path).exists())
    {
        return Err(format!(
            "{} 已存在：{effort}",
            if kind == "map" { "地图" } else { "规格" }
        ));
    }
    let default_body = if kind == "map" {
        "## 目的\n\n## Notes\n\n## Decisions so far\n\n## Not yet specified\n\n## Out of scope"
            .to_string()
    } else {
        "## 背景\n\n## 范围\n\n## 验收".to_string()
    };
    let body_text = body
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(&default_body)
        .to_string();
    let mut all_labels = vec![];
    if kind == "map" {
        all_labels.push("wayfinder:map".to_string());
    } else if !labels.iter().any(|label| label == "ready-for-agent") {
        all_labels.push("ready-for-agent".to_string());
    }
    all_labels.extend(labels.iter().cloned());
    all_labels.dedup();
    let status = if kind == "map" { "active" } else { "open" };
    let text = format!(
        "---\ntitle: {}\nstatus: {}\nlabels: [{}]\n---\n\n# {}\n\n{}\n",
        quote_yaml(title),
        status,
        all_labels
            .iter()
            .map(|label| quote_yaml(label))
            .collect::<Vec<_>>()
            .join(", "),
        title,
        body_text
    );
    workspace.create_dir_all(&relative.parent().unwrap_or(Path::new(".")).join("issues"))?;
    workspace.write_atomic(&relative, &text)?;
    Ok(json!({
        "key": if kind == "map" { effort.to_string() } else { format!("{}/spec", effort) },
        "title": title,
        "state": "open",
        "type": kind,
        "labels": all_labels,
        "url": workspace.relative(&workspace.root().join(&relative)).unwrap_or_else(|_| relative.to_string_lossy().replace('\\', "/")),
        "effortId": effort
    }))
}

fn issue_create(
    backend: &dyn TrackerBackend,
    snapshot: &Snapshot,
    object: &Map<String, Value>,
) -> Result<Value, String> {
    if !snapshot.writable {
        return Ok(unsupported("当前后端只读，不能建票。", json!({})));
    }
    let title = string_arg(object, "title").ok_or_else(|| "title 不能为空".to_string())?;
    let kind = string_arg(object, "kind")
        .unwrap_or_else(|| {
            if object.contains_key("effort") {
                "issue".to_string()
            } else {
                "issue".to_string()
            }
        })
        .to_lowercase();
    if matches!(kind.as_str(), "task" | "ticket") {
        return Ok(unsupported(
            format!("旧 kind={kind} 不再接受，请改成 map-ticket 或 spec-ticket。"),
            json!({}),
        ));
    }
    if !["map", "spec", "map-ticket", "spec-ticket", "bug", "issue"].contains(&kind.as_str()) {
        return Ok(unsupported(format!("不支持的 kind：{kind}"), json!({})));
    }
    let (scope_e, scope_f) = scope_of(object)?;
    let explicit_scope = scope_e.or(scope_f);
    let parent_key = string_arg(object, "parentKey");
    let parent_target = match parent_key.as_deref() {
        Some(key) => Some(resolve_target(
            snapshot,
            key,
            explicit_scope.as_deref(),
            object,
        )?),
        None => None,
    };
    if matches!(kind.as_str(), "map" | "spec") && parent_target.is_some() {
        return Ok(unsupported(
            "地图与规格是顶层容器，不收 parentKey。",
            json!({}),
        ));
    }
    if kind == "map-ticket" && parent_target.is_none() {
        return Ok(unsupported(
            "地图工单必须带 parentKey（探索地图）。",
            json!({}),
        ));
    }
    if kind == "spec-ticket" && parent_target.is_none() {
        return Ok(unsupported("实施票必须带 parentKey（规格）。", json!({})));
    }
    if let Some(parent) = &parent_target {
        match kind.as_str() {
            "map-ticket" if !matches!(parent, Target::Map(_)) => {
                return Ok(unsupported("地图工单的父票必须是探索地图。", json!({})));
            }
            "spec-ticket" if !matches!(parent, Target::Spec(_)) => {
                return Ok(unsupported("实施票的父票必须是规格。", json!({})));
            }
            _ => {}
        }
    }
    let parent_scope = parent_target.as_ref().and_then(target_scope);
    if let (Some(parent_scope), Some(scope)) = (&parent_scope, explicit_scope.as_deref()) {
        let matches = scope.eq_ignore_ascii_case(parent_scope)
            || effort_basename(parent_scope).eq_ignore_ascii_case(scope)
            || find_effort_by_ref(snapshot, scope)
                .is_some_and(|effort| effort.slug.eq_ignore_ascii_case(parent_scope));
        if !matches {
            return Ok(unsupported(
                format!(
                    "effort/feature（{scope}）与 parentKey 指向的容器（{parent_scope}）不一致，拒绝把票写到别的目录。"
                ),
                json!({}),
            ));
        }
    }
    let explicit_effort = explicit_scope.as_deref().map(|scope| {
        find_effort_by_ref(snapshot, scope)
            .map(|effort| effort.slug.clone())
            .unwrap_or_else(|| scope.to_string())
    });
    let effort = parent_scope
        .or(explicit_effort)
        .or_else(|| {
            if snapshot.efforts.len() == 1 {
                snapshot.efforts.first().map(|item| item.slug.clone())
            } else {
                None
            }
        })
        .unwrap_or_else(|| {
            if matches!(kind.as_str(), "map" | "spec") {
                slugify(&title, "default")
            } else {
                "default".to_string()
            }
        });
    let canonical_parent = parent_target.as_ref().map(canonical_parent_ref);
    let mut labels = string_list(object, "labels")?;
    if kind == "map-ticket" {
        let label = string_arg(object, "label").unwrap_or_default();
        if ![
            "wayfinder:research",
            "wayfinder:prototype",
            "wayfinder:grilling",
            "wayfinder:task",
        ]
        .contains(&label.as_str())
        {
            return Ok(unsupported(
                "kind=map-ticket 必须给 label：wayfinder:research / wayfinder:prototype / wayfinder:grilling / wayfinder:task。",
                json!({}),
            ));
        }
        if !labels.contains(&label) {
            labels.insert(0, label);
        }
    } else if string_arg(object, "label").is_some() {
        return Ok(unsupported("只有 kind=map-ticket 才收 label。", json!({})));
    }
    match kind.as_str() {
        "bug" => {
            for label in ["bug", "needs-triage"] {
                if !labels.iter().any(|item| item == label) {
                    labels.insert(0, label.to_string());
                }
            }
        }
        "spec-ticket" => {
            if !labels.iter().any(|item| item == "ready-for-agent") {
                labels.push("ready-for-agent".to_string());
            }
        }
        _ => {}
    }
    let mut body_text = string_arg(object, "body");
    if let Some(words) = object.get("originalWords").and_then(Value::as_object) {
        let words_text = words
            .get("text")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "originalWords.text 必填".to_string())?;
        let source = words
            .get("source")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "originalWords.source 必填".to_string())?;
        let quoted = words_text
            .trim_end_matches('\n')
            .lines()
            .map(|line| {
                if line.is_empty() {
                    ">".to_string()
                } else {
                    format!("> {line}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let existing = body_text.take().unwrap_or_default();
        body_text = Some(format!(
            "{}{}\n## 维护者原话\n\n> 出处：{}\n\n{}\n",
            existing,
            if existing.trim().is_empty() { "" } else { "\n" },
            source.trim(),
            quoted
        ));
    }
    if matches!(kind.as_str(), "map" | "spec") {
        let created = create_document(
            snapshot,
            &kind,
            &effort,
            &title,
            body_text.as_deref(),
            &labels,
        )?;
        return Ok(ok(
            format!(
                "已创建 {}：{}。",
                if kind == "map" { "地图" } else { "规格" },
                title
            ),
            created,
        ));
    }
    let blocked_keys = string_list(object, "blockedBy")?;
    let mut blocked_by = Vec::new();
    for key in blocked_keys {
        let target = resolve_target(snapshot, &key, Some(&effort), object)?;
        match target {
            Target::Issue(issue) => blocked_by.push(issue_key(&issue)),
            _ => {
                return Ok(unsupported(
                    format!("blockedBy 只接受任务票：{key}"),
                    json!({}),
                ))
            }
        }
    }
    let assignees = string_list(object, "assignees")?;
    let request = IssueCreate {
        effort: effort.clone(),
        title: title.clone(),
        body: body_text.clone(),
        labels: labels.clone(),
        assignees,
        issue_type: if kind == "bug" {
            Some("bug".to_string())
        } else {
            None
        },
        blocked_by,
        status: string_arg(object, "status"),
        part_of: canonical_parent.clone(),
    };
    let summary = backend.issue_create(&request)?;
    let key = issue_key(&summary);
    let refreshed = backend.snapshot()?;
    let landed = snapshot_issue(&refreshed, &summary.id);
    let row = landed
        .map(|issue| issue_row(&refreshed, issue))
        .unwrap_or_else(|| issue_row(&refreshed, &summary));
    if let Some(expected) = canonical_parent.as_deref() {
        let actual = landed.and_then(|issue| issue.part_of.as_deref());
        if !actual.is_some_and(|value| value.eq_ignore_ascii_case(expected)) {
            return Ok(json!({
                "status": "partial",
                "reason": "parent-readback-failed",
                "text": format!(
                    "{} {} 已创建，但写后读回的父子关联不符合预期：要 {}，读到 {}。不要把它当成已经挂到父票上。",
                    if kind == "bug" { "缺陷票" } else { "任务票" },
                    key,
                    expected,
                    actual.unwrap_or("空")
                ),
                "data": row
            }));
        }
    }
    Ok(ok(
        format!(
            "已创建{}：{}（key {}）{}。",
            if kind == "bug" {
                "缺陷票"
            } else {
                "任务票"
            },
            title,
            key,
            if let Some(parent) = canonical_parent.as_deref() {
                format!("，父票 {parent}")
            } else {
                String::new()
            }
        ),
        row,
    ))
}

fn issue_patch(backend: &dyn TrackerBackend, object: &Map<String, Value>) -> Result<Value, String> {
    let snapshot = backend.snapshot()?;
    if !snapshot.writable {
        return Ok(unsupported("当前后端只读，不能改票。", json!({})));
    }
    let key = string_arg(object, "key").ok_or_else(|| "缺 key".to_string())?;
    let (scope_e, scope_f) = scope_of(object)?;
    let scope = scope_e.or(scope_f);
    let target = resolve_target(&snapshot, &key, scope.as_deref(), object)?;
    let workspace = open_workspace(&snapshot)?;
    match target {
        Target::Issue(issue) => {
            let detail = backend.issue_detail(&issue.id)?;
            let (path, mut text) = read_issue_text(&workspace, &issue)?;
            let mut changed = false;
            let mut notes: Vec<String> = Vec::new();
            if let Some(title) = string_arg(object, "title") {
                text = apply_metadata(
                    &text,
                    &[FieldUpdate {
                        key: "title",
                        label: "Title",
                        value: Some(FieldValue::Text(title)),
                    }],
                );
                changed = true;
            }
            let add_labels = string_list(object, "addLabels")?;
            let remove_labels = string_list(object, "removeLabels")?;
            if !add_labels.is_empty() || !remove_labels.is_empty() {
                let mut labels = detail.summary.labels.clone();
                labels.retain(|label| !remove_labels.contains(label));
                for label in add_labels {
                    if !labels.contains(&label) {
                        labels.push(label);
                    }
                }
                text = apply_metadata(
                    &text,
                    &[FieldUpdate {
                        key: "labels",
                        label: "Labels",
                        value: Some(FieldValue::List(labels)),
                    }],
                );
                changed = true;
            }
            if object.contains_key("assignees") {
                let assignees = string_list(object, "assignees")?;
                text = apply_metadata(
                    &text,
                    &[FieldUpdate {
                        key: "assignees",
                        label: "Assignees",
                        value: Some(FieldValue::List(assignees)),
                    }],
                );
                changed = true;
            }
            let closing = bool_arg(object, "close");
            if object.contains_key("close")
                && object.get("close").and_then(Value::as_bool) == Some(false)
            {
                return Ok(unsupported("deck_issue_patch 不支持重开。", json!({})));
            }
            if closing {
                text = apply_metadata(
                    &text,
                    &[FieldUpdate {
                        key: "status",
                        label: "Status",
                        value: Some(FieldValue::Text("closed".to_string())),
                    }],
                );
                changed = true;
                if let Some(reason) = string_arg(object, "closeReason") {
                    text = append_comment(&text, &reason, None);
                    changed = true;
                    notes.push("关闭原因已追加为评论。".to_string());
                }
            }
            if let Some(body) = object.get("body").and_then(Value::as_str) {
                let digest = object.get("bodyDigest").and_then(Value::as_str);
                if digest.is_none() {
                    return Ok(unsupported("改整段正文要先带 bodyDigest。", json!({})));
                }
                if digest != Some(fnv_digest(&detail.body).as_str()) {
                    return Ok(unsupported(
                        "正文指纹对不上，请重新 deck_issue_get(body='full')。",
                        json!({}),
                    ));
                }
                text = replace_body(&text, body);
                changed = true;
            }
            if let Some(progress) = object.get("progress").and_then(Value::as_object) {
                let percent = progress
                    .get("percent")
                    .and_then(Value::as_u64)
                    .filter(|value| *value <= 100)
                    .ok_or_else(|| "progress.percent 必须是 0..100 的整数".to_string())?
                    as u8;
                let note = progress
                    .get("note")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| "progress.note 必填".to_string())?;
                text = add_progress(&text, percent, note);
                changed = true;
            }
            if let Some(words) = object.get("originalWords").and_then(Value::as_object) {
                let words_text = words
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .ok_or_else(|| "originalWords.text 必填".to_string())?;
                let source = words
                    .get("source")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| "originalWords.source 必填".to_string())?;
                text = add_original_words(&text, source, words_text);
                changed = true;
            }
            if let Some(comment) = string_arg(object, "comment") {
                text = append_comment(&text, &comment, None);
                changed = true;
            }
            if changed {
                workspace.write_atomic(&path, &text)?;
            }
            let refreshed = backend.issue_detail(&issue.id)?;
            let refreshed_snapshot = backend.snapshot()?;
            let row = snapshot_issue(&refreshed_snapshot, &issue.id)
                .map(|item| issue_row(&refreshed_snapshot, item))
                .unwrap_or_else(|| issue_row(&refreshed_snapshot, &refreshed.summary));
            Ok(ok(
                format!("已更新票 {}。", issue_key(&issue)),
                json!({"issue": row, "notes": notes}),
            ))
        }
        Target::Map(slug) | Target::Spec(slug) => {
            let is_map = matches!(
                target_kind(&snapshot, &key, scope.as_deref(), object),
                Some(Target::Map(_))
            );
            let closing = bool_arg(object, "close");
            let comment = string_arg(object, "comment");
            let close_reason = string_arg(object, "closeReason");
            if closing && !is_map {
                let Some(effort) = snapshot.efforts.iter().find(|item| item.slug == slug) else {
                    return Err(format!("找不到规格工作单元：{slug}"));
                };
                if effort.issues.is_empty() {
                    return Ok(unsupported(
                        "这张规格下面还没有实施票：先跑 /to-tickets（用 deck_issue_create，kind=spec-ticket）补实施票再回来关。",
                        json!({}),
                    ));
                }
                let open: Vec<Value> = effort
                    .issues
                    .iter()
                    .filter(|issue| issue.is_open)
                    .map(|issue| {
                        json!({
                            "key": issue_key(issue),
                            "title": issue.title,
                            "state": "open"
                        })
                    })
                    .collect();
                if !open.is_empty() {
                    let names: Vec<String> = effort
                        .issues
                        .iter()
                        .filter(|issue| issue.is_open)
                        .map(|issue| format!("#{}（{}）", issue_key(issue), issue.title))
                        .collect();
                    return Ok(unsupported(
                        format!(
                            "这张规格下面还有 {} 张实施票没关：{}。实施票没全关时不能关规格。",
                            open.len(),
                            names.join("；")
                        ),
                        json!({"missing": open}),
                    ));
                }
                if comment.is_none() {
                    return Ok(unsupported(
                        "关规格前必须留一条评论写明逐张核对结论：这次调用没带 comment，关闭动作没做（评论与关闭要在同一次调用里）。",
                        json!({}),
                    ));
                }
            }
            let file = doc_path(&snapshot, &slug, if is_map { "map.md" } else { "spec.md" });
            let (path, mut text) = workspace.read_existing(&file)?;
            let mut changed = false;
            if let Some(title) = string_arg(object, "title") {
                text = apply_metadata(
                    &text,
                    &[FieldUpdate {
                        key: "title",
                        label: "Title",
                        value: Some(FieldValue::Text(title)),
                    }],
                );
                changed = true;
            }
            if let Some(comment) = comment.as_deref() {
                text = append_comment(&text, comment, None);
                changed = true;
            }
            if let Some(reason) = close_reason.as_deref() {
                if Some(reason) != comment.as_deref() {
                    text = append_comment(&text, reason, None);
                    changed = true;
                }
            }
            if closing {
                text = apply_metadata(
                    &text,
                    &[FieldUpdate {
                        key: "status",
                        label: "Status",
                        value: Some(FieldValue::Text("closed".to_string())),
                    }],
                );
                changed = true;
            }
            if let Some(body) = object.get("body").and_then(Value::as_str) {
                text = replace_body(&text, body);
                changed = true;
            }
            if changed {
                workspace.write_atomic(&path, &text)?;
            }
            let refreshed_snapshot = backend.snapshot()?;
            let row = if is_map {
                refreshed_snapshot
                    .efforts
                    .iter()
                    .find(|item| item.slug == slug)
                    .and_then(map_row)
            } else {
                refreshed_snapshot
                    .efforts
                    .iter()
                    .find(|item| item.slug == slug)
                    .and_then(spec_row)
            };
            Ok(ok(
                format!("已更新{}。", if is_map { "地图" } else { "规格" }),
                json!({"issue": row}),
            ))
        }
    }
}

fn target_kind(
    snapshot: &Snapshot,
    key: &str,
    scope: Option<&str>,
    object: &Map<String, Value>,
) -> Option<Target> {
    resolve_target(snapshot, key, scope, object).ok()
}

fn map_link(backend: &dyn TrackerBackend, object: &Map<String, Value>) -> Result<Value, String> {
    let snapshot = backend.snapshot()?;
    if !snapshot.writable {
        return Ok(unsupported("当前后端只读，不能改边。", json!({})));
    }
    let (scope_e, scope_f) = scope_of(object)?;
    let scope = scope_e.or(scope_f);
    let workspace = open_workspace(&snapshot)?;
    let mut items: Vec<Value> = Vec::new();
    let mut changed = false;
    let apply_parent =
        |from_key: &str, to_key: &str, items: &mut Vec<Value>| -> Result<bool, String> {
            let from = resolve_target(&snapshot, from_key, scope.as_deref(), object)?;
            let parent = resolve_target(&snapshot, to_key, scope.as_deref(), object)?;
            let Target::Issue(issue) = from else {
                items.push(
                    json!({"key": from_key, "status": "failed", "reason": "只有任务票能挂父票"}),
                );
                return Ok(false);
            };
            if matches!(parent, Target::Issue(_)) {
                items.push(
                    json!({"key": from_key, "status": "failed", "reason": "父票必须是地图或规格"}),
                );
                return Ok(false);
            }
            let parent_ref = match parent {
                Target::Map(slug) => slug,
                Target::Spec(slug) => format!("{slug}/spec"),
                Target::Issue(_) => unreachable!(),
            };
            let (path, text) = read_issue_text(&workspace, &issue)?;
            let updated = apply_metadata(
                &text,
                &[FieldUpdate {
                    key: "part_of",
                    label: "Part of",
                    value: Some(FieldValue::Text(parent_ref.clone())),
                }],
            );
            workspace.write_atomic(&path, &updated)?;
            items.push(json!({"key": from_key, "status": "ok", "parentKey": parent_ref}));
            Ok(true)
        };
    let apply_block = |from_key: &str,
                       target_keys: &[String],
                       items: &mut Vec<Value>|
     -> Result<bool, String> {
        let from = resolve_target(&snapshot, from_key, scope.as_deref(), object)?;
        let Target::Issue(issue) = from else {
            items.push(
                json!({"key": from_key, "status": "failed", "reason": "只有任务票能写 blockedBy"}),
            );
            return Ok(false);
        };
        let mut refs = Vec::new();
        for target_key in target_keys {
            match resolve_target(&snapshot, target_key, scope.as_deref(), object) {
                Ok(Target::Issue(target)) => refs.push(issue_key(&target)),
                Ok(_) => {
                    items.push(json!({"key": from_key, "status": "failed", "reason": format!("blockedBy 只接受任务票：{target_key}")}));
                    return Ok(false);
                }
                Err(error) => {
                    items.push(json!({"key": from_key, "status": "failed", "reason": error}));
                    return Ok(false);
                }
            }
        }
        let (path, text) = read_issue_text(&workspace, &issue)?;
        let updated = apply_metadata(
            &text,
            &[FieldUpdate {
                key: "blocked_by",
                label: "Blocked by",
                value: Some(FieldValue::List(refs.clone())),
            }],
        );
        workspace.write_atomic(&path, &updated)?;
        items.push(json!({"key": from_key, "status": "ok", "blockedBy": refs}));
        Ok(true)
    };
    if let Some(edges) = object.get("edges").and_then(Value::as_array) {
        for edge in edges {
            let Some(edge) = edge.as_object() else {
                items.push(json!({"status": "failed", "reason": "edge 必须是对象"}));
                continue;
            };
            let from = string_arg(edge, "from").unwrap_or_default();
            let to = string_arg(edge, "to").unwrap_or_default();
            let edge_type = string_arg(edge, "type").unwrap_or_else(|| "blocked-by".to_string());
            if from.is_empty() || to.is_empty() {
                items.push(json!({"status": "failed", "reason": "edge 缺少 from/to"}));
                continue;
            }
            if from == to {
                items.push(
                    json!({"from": from, "to": to, "status": "failed", "reason": "不能指向自己"}),
                );
                continue;
            }
            let did = if edge_type == "parent" {
                apply_parent(&from, &to, &mut items)?
            } else if edge_type == "blocked-by" {
                apply_block(&from, &[to], &mut items)?
            } else {
                items.push(json!({"from": from, "to": to, "status": "failed", "reason": "type 只认 blocked-by 与 parent"}));
                false
            };
            changed |= did;
        }
    }
    if let Some(key) = string_arg(object, "key") {
        if let Some(parent_key) = string_arg(object, "parentKey") {
            changed |= apply_parent(&key, &parent_key, &mut items)?;
        }
        if object.contains_key("blockedBy") {
            let target_keys = string_list(object, "blockedBy")?;
            changed |= apply_block(&key, &target_keys, &mut items)?;
        }
    }
    if items.is_empty() {
        return Ok(unsupported(
            "没有要写的边：给 key（带 parentKey/blockedBy）或 edges。",
            json!({}),
        ));
    }
    let refreshed = backend.snapshot()?;
    let mut readback = Vec::new();
    for item in &items {
        if item["status"].as_str() != Some("ok") {
            continue;
        }
        if let Some(key) = item["key"].as_str() {
            if let Some(issue) = find_issue(&refreshed, key, scope.as_deref()) {
                readback.push(issue_row(&refreshed, issue));
            }
        }
    }
    let done = items
        .iter()
        .filter(|item| item["status"].as_str() == Some("ok"))
        .count();
    Ok(ok(
        format!("边已写入 {} 条。", done),
        json!({"items": items, "done": done, "readback": readback, "changed": changed}),
    ))
}

fn plan_store_path(data_dir: Option<&Path>) -> Option<PathBuf> {
    data_dir.map(|dir| dir.join("tool-plans.json"))
}

fn load_plan(data_dir: Option<&Path>, plan_id: &str) -> Option<Value> {
    let path = plan_store_path(data_dir)?;
    let text = fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value.get(plan_id).cloned()
}

fn save_plan(data_dir: Option<&Path>, plan_id: &str, value: &Value) -> Result<(), String> {
    let Some(path) = plan_store_path(data_dir) else {
        return Ok(());
    };
    let dir = path
        .parent()
        .ok_or_else(|| "计划存储目录不存在".to_string())?;
    fs::create_dir_all(dir).map_err(|error| format!("创建插件 data 目录失败：{error}"))?;
    let workspace = Workspace::open(&dir.to_string_lossy())?;
    let mut store = fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    store.insert(plan_id.to_string(), value.clone());
    let text = serde_json::to_string_pretty(&Value::Object(store))
        .map_err(|error| format!("序列化计划失败：{error}"))?;
    workspace.write_atomic(Path::new("tool-plans.json"), &text)
}

fn map_plan_create(
    backend: &dyn TrackerBackend,
    object: &Map<String, Value>,
    data_dir: Option<&Path>,
) -> Result<Value, String> {
    let snapshot = backend.snapshot()?;
    if !snapshot.writable {
        return Ok(unsupported("当前后端只读，不能建地图。", json!({})));
    }
    let title = string_arg(object, "title").ok_or_else(|| "title 不能为空".to_string())?;
    let plan_id =
        string_arg(object, "planId").unwrap_or_else(|| format!("plan-{}", slugify(&title, "map")));
    if let Some(existing) = load_plan(data_dir, &plan_id) {
        return Ok(ok("复用上次的计划结果。", existing));
    }
    let children = object
        .get("children")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if children.is_empty() {
        return Ok(unsupported("建整张地图至少要给一张子票。", json!({})));
    }
    let (scope_e, scope_f) = scope_of(object)?;
    let explicit_scope = scope_e.or(scope_f);
    let map_effort = explicit_scope
        .clone()
        .unwrap_or_else(|| slugify(&title, "default"));
    for (index, child) in children.iter().enumerate() {
        let Some(child) = child.as_object() else {
            return Ok(unsupported(
                format!("children[{}] 必须是对象", index),
                json!({}),
            ));
        };
        let kind = string_arg(child, "kind").unwrap_or_default();
        if !["map-ticket", "bug", "issue"].contains(&kind.as_str()) {
            return Ok(unsupported(
                format!("children[{}].kind 只认 map-ticket / bug / issue", index),
                json!({}),
            ));
        }
        if string_arg(child, "key").is_none() || string_arg(child, "title").is_none() {
            return Ok(unsupported(
                format!("children[{}] 需要 key 与 title", index),
                json!({}),
            ));
        }
        if kind == "map-ticket"
            && ![
                "wayfinder:research",
                "wayfinder:prototype",
                "wayfinder:grilling",
                "wayfinder:task",
            ]
            .contains(&string_arg(child, "label").unwrap_or_default().as_str())
        {
            return Ok(unsupported(
                format!("children[{}] 是地图工单，必须给合法 label", index),
                json!({}),
            ));
        }
    }
    let map_args = {
        let mut args = object.clone();
        args.insert("kind".to_string(), json!("map"));
        args.insert("effort".to_string(), json!(map_effort));
        args
    };
    let map_created = issue_create(backend, &snapshot, &map_args)?;
    if map_created["status"] != "ok" {
        return Ok(map_created);
    }
    let map_key = map_created["data"]["key"]
        .as_str()
        .unwrap_or(&map_effort)
        .to_string();
    let mut key_map: BTreeMap<String, String> = BTreeMap::new();
    let mut created_children = Vec::new();
    for child in &children {
        let child = child.as_object().expect("validated");
        let plan_key = string_arg(child, "key").unwrap_or_default();
        let mut args = child.clone();
        args.insert("effort".to_string(), json!(map_effort));
        args.insert("parentKey".to_string(), json!(map_key));
        let kind = string_arg(child, "kind").unwrap_or_default();
        if kind == "map-ticket" {
            args.insert("kind".to_string(), json!("map-ticket"));
        } else {
            args.insert("kind".to_string(), json!(kind));
        }
        let current_snapshot = backend.snapshot()?;
        let created = issue_create(backend, &current_snapshot, &args)?;
        if created["status"] != "ok" {
            return Ok(unsupported(
                format!(
                    "子票 {} 创建失败：{}",
                    plan_key,
                    created["text"].as_str().unwrap_or("")
                ),
                json!({"map": map_created["data"], "created": created_children}),
            ));
        }
        let child_key = created["data"]["key"].as_str().unwrap_or("").to_string();
        key_map.insert(plan_key.clone(), child_key.clone());
        created_children
            .push(json!({"planKey": plan_key, "key": child_key, "title": child["title"]}));
    }
    let mut edge_results = Vec::new();
    if let Some(edges) = object.get("edges").and_then(Value::as_array) {
        for edge in edges {
            let Some(edge) = edge.as_object() else {
                return Ok(unsupported("edges[] 必须是对象", json!({})));
            };
            let from = string_arg(edge, "from").unwrap_or_default();
            let to = string_arg(edge, "to").unwrap_or_default();
            let edge_type = string_arg(edge, "type").unwrap_or_else(|| "blocked-by".to_string());
            let resolve_key = |key: &str| -> String {
                if key == "@map" {
                    return map_key.clone();
                }
                key_map.get(key).cloned().unwrap_or_else(|| key.to_string())
            };
            let from_key = resolve_key(&from);
            let to_key = resolve_key(&to);
            let mut edge_args = Map::new();
            edge_args.insert(
                "edges".to_string(),
                json!([{"from": from_key, "to": to_key, "type": edge_type}]),
            );
            edge_args.insert("effort".to_string(), json!(map_effort));
            let result = map_link(backend, &edge_args)?;
            edge_results.push(result);
        }
    }
    let result = json!({
        "planId": plan_id,
        "map": map_created["data"],
        "children": created_children,
        "edges": edge_results,
        "done": created_children.len()
    });
    save_plan(data_dir, &plan_id, &result)?;
    Ok(ok(
        format!(
            "地图骨架已创建：地图 {}，子票 {} 张。",
            map_key,
            created_children.len()
        ),
        result,
    ))
}

fn issue_report(
    backend: &dyn TrackerBackend,
    object: &Map<String, Value>,
    data_dir: Option<&Path>,
) -> Result<Value, String> {
    let snapshot = backend.snapshot()?;
    let key = string_arg(object, "key").ok_or_else(|| "缺 key".to_string())?;
    let (scope_e, scope_f) = scope_of(object)?;
    let scope = scope_e.or(scope_f);
    let target = resolve_target(&snapshot, &key, scope.as_deref(), object)?;
    let (ticket_key, title, state, effort_id) = match &target {
        Target::Issue(issue) => (
            issue_key(issue),
            issue.title.clone(),
            if issue.is_open { "open" } else { "closed" }.to_string(),
            issue.effort.clone(),
        ),
        Target::Map(slug) | Target::Spec(slug) => {
            let effort = snapshot
                .efforts
                .iter()
                .find(|item| &item.slug == slug)
                .ok_or_else(|| format!("找不到工作单元：{slug}"))?;
            let doc = match &target {
                Target::Map(_) => effort.map.as_ref(),
                _ => effort.spec.as_ref(),
            }
            .ok_or_else(|| "文档不存在".to_string())?;
            (
                if matches!(target, Target::Map(_)) {
                    slug.clone()
                } else {
                    format!("{slug}/spec")
                },
                doc.title.clone(),
                if doc_is_open(doc) { "open" } else { "closed" }.to_string(),
                slug.clone(),
            )
        }
    };
    let session_id = string_arg(object, "sessionId").unwrap_or_else(|| "unknown".to_string());
    let note = string_arg(object, "note").unwrap_or_default();
    if bool_arg(object, "release") {
        work_route::release(data_dir, &snapshot.workspace, &session_id, &ticket_key)?;
        return Ok(ok(
            format!("票 {ticket_key} 已从本会话在办表释放。"),
            json!({"key": ticket_key, "title": title, "state": state, "backendId": snapshot.backend, "effortId": effort_id, "note": note, "release": true}),
        ));
    }
    work_route::report(
        data_dir,
        &snapshot.workspace,
        &session_id,
        &ticket_key,
        &title,
        &state,
        now_ms(),
    )?;
    Ok(ok(
        format!("票 {ticket_key} 已上报（{title}）。"),
        json!({"key": ticket_key, "title": title, "state": state, "backendId": snapshot.backend, "effortId": effort_id, "note": note}),
    ))
}

fn work_route_tool(
    backend: &dyn TrackerBackend,
    object: &Map<String, Value>,
    data_dir: Option<&Path>,
) -> Result<Value, String> {
    let snapshot = backend.snapshot()?;
    let include_stale = bool_arg(object, "includeStale");
    let limit = object
        .get("limit")
        .and_then(Value::as_u64)
        .map(|value| value.clamp(1, 200) as usize)
        .unwrap_or(100);
    let session_id = string_arg(object, "sessionId").unwrap_or_default();
    let readout = work_route::read(
        data_dir,
        &snapshot.workspace,
        &session_id,
        include_stale,
        limit,
        now_ms(),
    )?;
    let total = readout["total"].as_u64().unwrap_or(0);
    let returned = readout["returned"].as_u64().unwrap_or(0);
    Ok(ok(
        format!("在办表共 {total} 条，返回 {returned} 条。"),
        readout,
    ))
}

fn probe(backend: &dyn TrackerBackend) -> Result<Value, String> {
    let snapshot = backend.snapshot()?;
    Ok(ok(
        "Deck 工具通道正常。",
        json!({
            "tool": "deck_probe",
            "version": env!("CARGO_PKG_VERSION"),
            "workspace": snapshot.workspace,
            "backend": snapshot.backend,
            "host_tools": true,
            "services": {
                "deck": true,
                "agent": true
            }
        }),
    ))
}
