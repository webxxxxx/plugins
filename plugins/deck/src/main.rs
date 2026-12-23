//! Deck：独立 SPK 的 tracker 后端。
//! 领域模型与能力层不绑定平台；本地 Markdown/git 与 GitHub/GitLab/Gitee Issues 适配器
//! 都通过 TrackerBackend 接缝接入。

mod agent_tools;
mod backend;
mod browse;
mod config;
mod domain;
mod git;
mod hosted_issues;
mod local_markdown;
mod markdown;
mod markdown_write;
mod preferences;
mod work_route;
mod workspace;

use serde_json::Value;
use std::path::Path;
use std::process::ExitCode;
use svcd_plugin::{log_info, serve, Context, Plugin, ToolOutcome};

use backend::{BackendRegistry, CommentAdd, IssueUpdate, TrackerBackend};
use config::Config;
use domain::TrackerInit;

const SNAPSHOT: &str = "snapshot";
const ISSUE_DETAIL: &str = "issue_detail";
const MAP_TICKETS: &str = "map_tickets";
const ISSUE_COMMENTS: &str = "issue_comments";
const ISSUE_CREATE: &str = "issue_create";
const ISSUE_UPDATE: &str = "issue_update";
const COMMENT_ADD: &str = "comment_add";
const INIT_TRACKER: &str = "init_tracker";
const LIST_DIRECTORIES: &str = "list_directories";
const LIST_BACKENDS: &str = "list_backends";
const PICK_DIRECTORY: &str = "pick_directory";
const PREFERENCES_GET: &str = "preferences_get";
const PREFERENCES_SET: &str = "preferences_set";
const CONTEXT: &str = "context";
const ISSUE_LIST: &str = "issue_list";
const ISSUE_GET: &str = "issue_get";
const ISSUE_PATCH: &str = "issue_patch";
const ISSUE_REPORT: &str = "issue_report";
const MAP_SNAPSHOT: &str = "map_snapshot";
const MAP_LINK: &str = "map_link";
const MAP_PLAN_CREATE: &str = "map_plan_create";
const WORK_ROUTE: &str = "work_route";
const PROBE: &str = "probe";
const PREFETCH_DETAILS: &str = "prefetch_details";

const CAPABILITIES: &[&str] = &[
    SNAPSHOT,
    ISSUE_DETAIL,
    PREFETCH_DETAILS,
    MAP_TICKETS,
    ISSUE_COMMENTS,
    ISSUE_CREATE,
    ISSUE_UPDATE,
    COMMENT_ADD,
    INIT_TRACKER,
    LIST_DIRECTORIES,
    LIST_BACKENDS,
    PICK_DIRECTORY,
    PREFERENCES_GET,
    PREFERENCES_SET,
    CONTEXT,
    ISSUE_LIST,
    ISSUE_GET,
    ISSUE_PATCH,
    ISSUE_REPORT,
    MAP_SNAPSHOT,
    MAP_LINK,
    MAP_PLAN_CREATE,
    WORK_ROUTE,
    PROBE,
];

const MAX_ARG_CHARS: usize = 4096;
const MAX_BODY_BYTES: usize = 512 * 1024;

struct Deck {
    config: Config,
    registry: BackendRegistry,
    temp_dir: Option<std::path::PathBuf>,
    data_dir: Option<std::path::PathBuf>,
}

impl Deck {
    fn new(config: Config) -> Self {
        Self {
            config,
            registry: BackendRegistry::builtin(),
            temp_dir: None,
            data_dir: None,
        }
    }

    fn with_paths(mut self, temp_dir: Option<&Path>, data_dir: Option<&Path>) -> Self {
        self.temp_dir = temp_dir.map(Path::to_path_buf);
        self.data_dir = data_dir.map(Path::to_path_buf);
        self
    }

    fn dispatch(&self, name: &str, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "参数必须是 JSON 对象".to_string())?;
        if name == LIST_DIRECTORIES {
            allow_keys(object, &["path"])?;
            let path = optional_string(object, "path", MAX_ARG_CHARS)?;
            let listing = browse::list_directories(path.as_deref())?;
            return serde_json::to_string(&listing)
                .map_err(|error| format!("序列化目录结果失败：{error}"));
        }
        if name == LIST_BACKENDS {
            allow_keys(object, &[])?;
            return Ok(self.backends_json().to_string());
        }
        if name == PICK_DIRECTORY {
            allow_keys(object, &["initialPath"])?;
            let initial = optional_string(object, "initialPath", MAX_ARG_CHARS)?;
            let picked = browse::pick_directory(initial.as_deref(), self.temp_dir.as_deref())?;
            return serde_json::to_string(&picked)
                .map_err(|error| format!("序列化目录选择结果失败：{error}"));
        }
        if name == PREFERENCES_GET {
            allow_keys(object, &["workspace"])?;
            let workspace = required_string(object, "workspace", MAX_ARG_CHARS)?;
            let prefs = preferences::get(self.data_dir.as_deref(), &workspace)?;
            return serde_json::to_string(&prefs)
                .map_err(|error| format!("序列化 Deck 偏好失败：{error}"));
        }
        if name == PREFERENCES_SET {
            allow_keys(object, &["workspace", "location", "backend"])?;
            let workspace = required_string(object, "workspace", MAX_ARG_CHARS)?;
            let location = preferences_location_argument(object)?;
            let backend = preferences_backend_argument(object)?;
            if let Some(Some(backend)) = &backend {
                if !self.registry.available().contains(backend) {
                    return Err(format!(
                        "未知 deck 后端：{backend}；可用后端：{}",
                        self.registry.available().join("、")
                    ));
                }
            }
            let prefs = preferences::set(self.data_dir.as_deref(), &workspace, location, backend)?;
            return serde_json::to_string(&prefs)
                .map_err(|error| format!("序列化 Deck 偏好失败：{error}"));
        }
        let backend = self.select_backend(object)?;
        let result = match name {
            SNAPSHOT => {
                allow_position_keys(object, &["page", "refresh"])?;
                let page = snapshot_page_argument(object)?;
                let refresh = refresh_argument(object)?;
                serde_json::to_value(backend.snapshot_page(page, refresh)?)
            }
            ISSUE_DETAIL => {
                allow_position_keys(object, &["id", "refresh"])?;
                let id = required_string(object, "id", MAX_ARG_CHARS)?;
                let refresh = refresh_argument(object)?;
                serde_json::to_value(backend.issue_detail_page(&id, refresh)?)
            }
            PREFETCH_DETAILS => {
                allow_position_keys(object, &["ids"])?;
                let ids = optional_string_list_option(object, "ids")?.unwrap_or_default();
                backend.prefetch_details(&ids);
                Ok(serde_json::json!({"status": "ok", "ids": ids.len()}))
            }
            MAP_TICKETS => {
                allow_position_keys(object, &["effort"])?;
                let effort = required_string(object, "effort", 256)?;
                serde_json::to_value(backend.map_tickets(&effort)?)
            }
            ISSUE_COMMENTS => {
                allow_position_keys(object, &["id"])?;
                let id = required_string(object, "id", MAX_ARG_CHARS)?;
                serde_json::to_value(backend.issue_comments(&id)?)
            }
            ISSUE_CREATE | CONTEXT | ISSUE_LIST | ISSUE_GET | ISSUE_PATCH | ISSUE_REPORT
            | MAP_SNAPSHOT | MAP_LINK | MAP_PLAN_CREATE | WORK_ROUTE | PROBE => Ok(
                agent_tools::dispatch(name, object, backend.as_ref(), self.data_dir.as_deref())?,
            ),
            ISSUE_UPDATE => {
                allow_position_keys(
                    object,
                    &[
                        "id",
                        "title",
                        "status",
                        "labels",
                        "blockedBy",
                        "type",
                        "partOf",
                    ],
                )?;
                let request = IssueUpdate {
                    id: required_string(object, "id", MAX_ARG_CHARS)?,
                    title: optional_string(object, "title", 256)?,
                    status: optional_string(object, "status", 128)?,
                    labels: optional_string_list_option(object, "labels")?,
                    blocked_by: optional_string_list_option(object, "blockedBy")?,
                    issue_type: optional_string(object, "type", 128)?,
                    part_of: optional_string(object, "partOf", 256)?,
                };
                if request.title.is_none()
                    && request.status.is_none()
                    && request.labels.is_none()
                    && request.blocked_by.is_none()
                    && request.issue_type.is_none()
                    && request.part_of.is_none()
                {
                    return Err("issue_update 至少需要一个可更新字段".to_string());
                }
                serde_json::to_value(backend.issue_update(&request)?)
            }
            COMMENT_ADD => {
                allow_position_keys(object, &["id", "body", "author"])?;
                let request = CommentAdd {
                    id: required_string(object, "id", MAX_ARG_CHARS)?,
                    body: required_string(object, "body", MAX_BODY_BYTES)?,
                    author: optional_string(object, "author", 128)?,
                };
                serde_json::to_value(backend.comment_add(&request)?)
            }
            INIT_TRACKER => {
                allow_position_keys(object, &["effort", "title"])?;
                let effort = optional_string(object, "effort", 256)?
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or_else(|| "default".to_string());
                let title = optional_string(object, "title", 256)?
                    .filter(|value| !value.trim().is_empty())
                    .unwrap_or_else(|| "任务地图".to_string());
                serde_json::to_value(backend.initialize_tracker(&TrackerInit { effort, title })?)
            }
            other => return Err(format!("unknown tool: {other}")),
        };
        result
            .map(|value| value.to_string())
            .map_err(|error| format!("序列化 deck 结果失败：{error}"))
    }

    fn backends_json(&self) -> Value {
        let mut ids = self.registry.available();
        ids.sort_by(|left, right| {
            let rank = |id: &str| if id == "local-markdown" { 0 } else { 1 };
            rank(left).cmp(&rank(right)).then(left.cmp(right))
        });
        let backends: Vec<Value> = ids
            .into_iter()
            .map(|id| {
                let label = match id.as_str() {
                    "local-markdown" => "本地 Markdown",
                    "github-issues" => "GitHub Issues",
                    "gitlab-issues" => "GitLab Issues",
                    "gitee-issues" => "Gitee Issues",
                    _ => id.as_str(),
                };
                serde_json::json!({"id": id, "label": label})
            })
            .collect();
        serde_json::json!({ "backends": backends })
    }

    fn select_backend(
        &self,
        object: &serde_json::Map<String, Value>,
    ) -> Result<Box<dyn TrackerBackend>, String> {
        let mut workspace = match object.get("workspace") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) => Some(value.as_str().to_string()),
            Some(_) => return Err("workspace 必须是字符串".to_string()),
        };
        let mut tracker_root = match object.get("trackerRoot") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) => Some(value.as_str().to_string()),
            Some(_) => return Err("trackerRoot 必须是字符串".to_string()),
        };
        let mut backend = match object.get("backend") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) => Some(value.as_str().to_string()),
            Some(_) => return Err("backend 必须是字符串".to_string()),
        };
        // Agent 工具只注入 workspace；位置/后端跟随面板在该工作区保存的偏好。
        if let Some(workspace_key) = workspace.clone() {
            if tracker_root.is_none() || backend.is_none() {
                if let Ok(prefs) = preferences::get(self.data_dir.as_deref(), &workspace_key) {
                    if let Some(location) = prefs.location {
                        if tracker_root.is_none() {
                            workspace = Some(location.workspace);
                            tracker_root = Some(location.tracker_root);
                        }
                    }
                    if backend.is_none() {
                        backend = prefs.backend;
                    }
                }
            }
        }
        self.registry.select_with_options(
            &self.config,
            workspace.as_deref(),
            tracker_root.as_deref(),
            backend.as_deref(),
        )
    }
}

fn preferences_location_argument(
    object: &serde_json::Map<String, Value>,
) -> Result<Option<Option<preferences::TrackerLocation>>, String> {
    match object.get("location") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::Object(map)) => {
            for key in map.keys() {
                if !matches!(key.as_str(), "workspace" | "trackerRoot" | "label") {
                    return Err(format!("未知 location 字段：{key}"));
                }
            }
            let workspace = match map.get("workspace") {
                Some(Value::String(value)) => value.trim().to_string(),
                _ => return Err("location.workspace 必须是非空字符串".to_string()),
            };
            let tracker_root = match map.get("trackerRoot") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(value)) => value.trim().to_string(),
                Some(_) => return Err("location.trackerRoot 必须是字符串".to_string()),
            };
            let label = match map.get("label") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(value)) => value.trim().to_string(),
                Some(_) => return Err("location.label 必须是字符串".to_string()),
            };
            Ok(Some(Some(preferences::TrackerLocation {
                workspace,
                tracker_root,
                label,
            })))
        }
        Some(_) => Err("location 必须是对象或 null".to_string()),
    }
}

fn preferences_backend_argument(
    object: &serde_json::Map<String, Value>,
) -> Result<Option<Option<String>>, String> {
    match object.get("backend") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(value)) => {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                Ok(Some(None))
            } else {
                Ok(Some(Some(trimmed.to_string())))
            }
        }
        Some(_) => Err("backend 必须是字符串或 null".to_string()),
    }
}

fn snapshot_page_argument(object: &serde_json::Map<String, Value>) -> Result<usize, String> {
    match object.get("page") {
        None | Some(Value::Null) => Ok(1),
        Some(Value::Number(number)) => number
            .as_u64()
            .filter(|value| (1..=100_000).contains(value))
            .map(|value| value as usize)
            .ok_or_else(|| "page 必须是正整数".to_string()),
        Some(_) => Err("page 必须是正整数".to_string()),
    }
}

fn refresh_argument(object: &serde_json::Map<String, Value>) -> Result<bool, String> {
    match object.get("refresh") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err("refresh 必须是布尔值".to_string()),
    }
}

fn allow_position_keys(
    object: &serde_json::Map<String, Value>,
    extra: &[&str],
) -> Result<(), String> {
    let mut allowed = vec!["workspace", "trackerRoot", "backend"];
    allowed.extend_from_slice(extra);
    allow_keys(object, &allowed)
}

fn allow_keys(object: &serde_json::Map<String, Value>, allowed: &[&str]) -> Result<(), String> {
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("未知参数：{key}"));
        }
    }
    Ok(())
}

fn required_string(
    object: &serde_json::Map<String, Value>,
    key: &str,
    max_chars: usize,
) -> Result<String, String> {
    let value = object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{key} 必须是字符串"))?;
    if value.trim().is_empty() || value.chars().count() > max_chars {
        return Err(format!("{key} 必须为 1..={max_chars} 个字符"));
    }
    Ok(value.to_string())
}

fn optional_string(
    object: &serde_json::Map<String, Value>,
    key: &str,
    max_chars: usize,
) -> Result<Option<String>, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => {
            if value.chars().count() > max_chars {
                return Err(format!("{key} 超过最大长度 {max_chars}"));
            }
            Ok(Some(value.clone()))
        }
        Some(_) => Err(format!("{key} 必须是字符串")),
    }
}

fn optional_string_list_option(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<Vec<String>>, String> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => {
            if items.len() > 256 {
                return Err(format!("{key} 最多 256 项"));
            }
            let mut result = Vec::new();
            for item in items {
                let value = item
                    .as_str()
                    .ok_or_else(|| format!("{key} 只能包含字符串"))?;
                if value.chars().count() > 512 {
                    return Err(format!("{key} 项过长"));
                }
                result.push(value.to_string());
            }
            Ok(Some(result))
        }
        Some(_) => Err(format!("{key} 必须是字符串数组")),
    }
}

impl Plugin for Deck {
    const CAPABILITIES: &'static [&'static str] = CAPABILITIES;

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match self.dispatch(name, arguments) {
            Ok(text) => ToolOutcome::text(text),
            Err(error) => ToolOutcome::error(error),
        }
    }

    fn status(&self) -> Option<String> {
        Some(format!(
            "deck {}; backend={}; workspace={}; tracker_root={}; read_only={}",
            env!("CARGO_PKG_VERSION"),
            self.config.backend,
            self.config
                .workspace
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "(per-call)".to_string()),
            self.config
                .tracker_root
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "(auto)".to_string()),
            self.config.read_only
        ))
    }
}

fn validate_backend_config(config: &Config) -> Result<(), String> {
    let registry = BackendRegistry::builtin();
    if registry.available().iter().any(|id| id == &config.backend) {
        return Ok(());
    }
    Err(format!(
        "未知 deck 后端：{}；可用后端：{}",
        config.backend,
        registry.available().join("、")
    ))
}

fn check_config() -> ExitCode {
    let Some(path) = std::env::var("SVCD_CONFIG")
        .ok()
        .filter(|value| !value.is_empty())
    else {
        eprintln!("deck: no config to check: SVCD_CONFIG is unset");
        return ExitCode::FAILURE;
    };
    match Config::check(Path::new(&path)).and_then(|config| {
        validate_backend_config(&config)?;
        Ok(config)
    }) {
        Ok(config) => {
            println!("{}", config.summary());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("deck: {error}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--check-config") {
        return check_config();
    }
    let context = Context::from_env();
    let config = match Config::load_runtime(context.config_path(), context.plugin_dir()) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("deck: {error}");
            return ExitCode::FAILURE;
        }
    };
    log_info!("starting deck service");
    let deck = Deck::new(config).with_paths(context.temp_dir(), context.data_dir());
    serve(context, deck);
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_workspace(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "deck-main-test-{name}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(path.join(".scratch/alpha/issues")).expect("workspace dirs");
        fs::write(
            path.join(".scratch/alpha/map.md"),
            "# Alpha 地图\n\n## Notes\n",
        )
        .expect("map");
        fs::write(
            path.join(".scratch/alpha/issues/01-one.md"),
            "---\ntitle: 一\nstatus: open\n---\n\n# 一\n\n正文\n",
        )
        .expect("issue");
        path
    }

    fn call_json(deck: &mut Deck, name: &str, arguments: &Value) -> Value {
        match deck.call(name, arguments) {
            ToolOutcome::Text(text) => serde_json::from_str(&text).expect("json"),
            ToolOutcome::Error(error) => panic!("{name} failed: {error}"),
            ToolOutcome::Blob { .. } => panic!("unexpected blob"),
        }
    }

    fn call_error(deck: &mut Deck, name: &str, arguments: &Value) -> String {
        match deck.call(name, arguments) {
            ToolOutcome::Error(error) => error,
            _ => panic!("{name} should fail"),
        }
    }

    #[test]
    fn declared_capabilities_match_the_manifest() {
        let mut declared = svcd_plugin::declared_capabilities(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/package/manifest.json"
        ))
        .expect("read manifest");
        declared.sort();
        let mut implemented: Vec<String> = Deck::CAPABILITIES
            .iter()
            .map(|name| name.to_string())
            .collect();
        implemented.sort();
        assert_eq!(declared, implemented);
    }

    #[test]
    fn capabilities_cover_snapshot_detail_map_comments_and_writes() {
        let workspace = temp_workspace("capabilities");
        let mut config = Config::default();
        config.workspace = Some(workspace.clone());
        let mut deck = Deck::new(config);
        let snapshot = call_json(&mut deck, SNAPSHOT, &json!({}));
        assert_eq!(snapshot["backend"], "local-markdown");
        assert_eq!(snapshot["efforts"][0]["slug"], "alpha");
        let snapshot = call_json(&mut deck, SNAPSHOT, &json!({"trackerRoot": ""}));
        assert_eq!(snapshot["efforts"][0]["slug"], "alpha");
        let snapshot = call_json(&mut deck, SNAPSHOT, &json!({"backend": "local-markdown"}));
        assert_eq!(snapshot["backend"], "local-markdown");
        let backends = call_json(&mut deck, LIST_BACKENDS, &json!({}));
        let backend_ids: Vec<_> = backends["backends"]
            .as_array()
            .expect("backends")
            .iter()
            .map(|item| item["id"].as_str().expect("backend id"))
            .collect();
        assert_eq!(
            backend_ids,
            [
                "local-markdown",
                "gitee-issues",
                "github-issues",
                "gitlab-issues"
            ]
        );
        let directories = call_json(
            &mut deck,
            LIST_DIRECTORIES,
            &json!({"path": env!("CARGO_MANIFEST_DIR")}),
        );
        assert!(directories["entries"]
            .as_array()
            .expect("directories")
            .iter()
            .any(|item| item["name"] == "src"));
        let snapshot = call_json(
            &mut deck,
            SNAPSHOT,
            &json!({"workspace": workspace, "trackerRoot": ".scratch"}),
        );
        assert_eq!(snapshot["efforts"][0]["slug"], "alpha");
        let id = snapshot["efforts"][0]["issues"][0]["id"]
            .as_str()
            .expect("issue id")
            .to_string();

        let detail = call_json(&mut deck, ISSUE_DETAIL, &json!({"id": id}));
        assert_eq!(detail["title"], "一");
        assert_eq!(detail["isOpen"], true);
        let comments = call_json(&mut deck, ISSUE_COMMENTS, &json!({"id": id}));
        assert_eq!(comments["comments"].as_array().expect("comments").len(), 0);
        let map = call_json(&mut deck, MAP_TICKETS, &json!({"effort": "alpha"}));
        assert_eq!(map["tickets"].as_array().expect("tickets").len(), 1);

        let initialized = call_json(
            &mut deck,
            INIT_TRACKER,
            &json!({"effort": "beta", "title": "Beta 地图"}),
        );
        assert_eq!(initialized["effort"], "beta");
        assert_eq!(initialized["path"], ".scratch/beta");
        let beta = call_json(&mut deck, MAP_TICKETS, &json!({"effort": "beta"}));
        assert_eq!(beta["tickets"].as_array().expect("tickets").len(), 0);

        let created = call_json(
            &mut deck,
            ISSUE_CREATE,
            &json!({
                "effort": "alpha",
                "title": "新票",
                "body": "正文",
                "labels": ["x"],
                "blockedBy": ["01"]
            }),
        );
        assert_eq!(created["status"], "ok");
        let created_id = created["data"]["url"]
            .as_str()
            .expect("created url")
            .to_string();
        assert_eq!(created["data"]["key"], "2");
        assert_eq!(
            created["data"]["blockedBy"]
                .as_array()
                .expect("blocked")
                .len(),
            1
        );
        let updated = call_json(
            &mut deck,
            ISSUE_UPDATE,
            &json!({"id": created_id, "status": "done", "labels": ["done"]}),
        );
        assert_eq!(updated["status"], "done");
        assert_eq!(updated["isOpen"], false);
        let comment = call_json(
            &mut deck,
            COMMENT_ADD,
            &json!({"id": created_id, "body": "评论", "author": "bob"}),
        );
        assert_eq!(comment["author"], "bob");

        assert!(call_error(&mut deck, SNAPSHOT, &json!({"extra": true})).contains("未知参数"));
        assert!(
            call_error(&mut deck, ISSUE_DETAIL, &json!({"id": "../escape.md"}))
                .contains("超出工作区")
        );
        assert!(call_error(&mut deck, ISSUE_UPDATE, &json!({"id": id})).contains("至少需要"));
        assert!(call_error(&mut deck, "unknown", &json!({})).contains("unknown tool"));
        let _ = fs::remove_dir_all(workspace);
    }

    #[test]
    fn workspace_argument_overrides_config_and_read_only_is_enforced() {
        let workspace = temp_workspace("readonly");
        let mut config = Config::default();
        config.read_only = true;
        let mut deck = Deck::new(config);
        let snapshot = call_json(
            &mut deck,
            SNAPSHOT,
            &json!({"workspace": workspace.to_string_lossy()}),
        );
        assert_eq!(snapshot["writable"], false);
        assert_eq!(snapshot["capabilities"]["write"], false);
        let rejected = call_json(
            &mut deck,
            ISSUE_CREATE,
            &json!({
                "workspace": workspace.to_string_lossy(),
                "effort": "alpha",
                "title": "不能写"
            }),
        );
        assert_eq!(rejected["status"], "unsupported");
        assert!(rejected["text"].as_str().unwrap_or("").contains("只读"));
        let _ = fs::remove_dir_all(workspace);
    }

    #[test]
    fn agent_tools_cover_context_list_get_patch_report_and_map_flow() {
        let workspace = temp_workspace("agent-tools");
        let data_dir = temp_workspace("agent-tools-data");
        let mut config = Config::default();
        config.workspace = Some(workspace.clone());
        let mut deck = Deck::new(config).with_paths(None, Some(&data_dir));
        let context = call_json(&mut deck, CONTEXT, &json!({}));
        assert_eq!(context["status"], "ok");
        assert_eq!(context["data"]["maps"][0]["key"], "alpha");
        let howto = context["data"]["howto"].as_str().unwrap_or("");
        assert!(howto.contains("本地 Markdown 建票契约"), "{howto}");
        assert!(howto.contains("kind=spec-ticket"), "{howto}");
        assert!(howto.contains("part_of"), "{howto}");

        let listed = call_json(
            &mut deck,
            ISSUE_LIST,
            &json!({"state": "open", "type": "map", "labels": ["wayfinder:map"], "query": "Alpha"}),
        );
        assert_eq!(listed["status"], "ok");
        assert_eq!(listed["data"]["rows"].as_array().expect("rows").len(), 0);
        let listed = call_json(
            &mut deck,
            ISSUE_LIST,
            &json!({"state": "open", "type": "map"}),
        );
        // 测试工作区的 map 没有标签，仍能按类型列出。
        assert_eq!(listed["data"]["total"], 1);

        let got = call_json(&mut deck, ISSUE_GET, &json!({"key": "1", "body": "full"}));
        assert_eq!(got["status"], "ok");
        assert_eq!(got["data"]["title"], "一");
        assert!(got["data"]["bodyDigest"].as_str().is_some());

        let created = call_json(
            &mut deck,
            ISSUE_CREATE,
            &json!({
                "kind": "map-ticket",
                "parentKey": "alpha",
                "label": "wayfinder:task",
                "title": "地图工单",
                "sessionId": "s1"
            }),
        );
        assert_eq!(created["status"], "ok");
        let auto_route = call_json(&mut deck, WORK_ROUTE, &json!({"sessionId": "s1"}));
        assert_eq!(auto_route["data"]["total"], 1, "写工具应自动记录工作路线");
        assert_eq!(
            auto_route["data"]["groups"][0]["items"][0]["action"],
            "create"
        );
        let child_key = created["data"]["key"]
            .as_str()
            .expect("child key")
            .to_string();
        let patched = call_json(
            &mut deck,
            ISSUE_PATCH,
            &json!({
                "key": child_key,
                "progress": {"percent": 40, "note": "做到一半"},
                "originalWords": {"text": "原话", "source": "本会话"},
                "comment": "进展评论",
                "addLabels": ["backend"]
            }),
        );
        assert_eq!(patched["status"], "ok");
        let got = call_json(
            &mut deck,
            ISSUE_GET,
            &json!({"key": child_key, "comments": 5}),
        );
        assert!(got["data"]["body"].as_str().unwrap_or("").contains("40%"));
        assert!(got["data"]["body"].as_str().unwrap_or("").contains("原话"));
        assert_eq!(
            got["data"]["comments"].as_array().expect("comments").len(),
            1
        );
        assert!(got["data"]["labels"]
            .as_array()
            .expect("labels")
            .iter()
            .any(|v| v == "backend"));

        let reported = call_json(
            &mut deck,
            ISSUE_REPORT,
            &json!({"key": child_key, "sessionId": "s1", "note": "处理中"}),
        );
        assert_eq!(reported["status"], "ok");
        let route = call_json(&mut deck, WORK_ROUTE, &json!({"sessionId": "s1"}));
        assert_eq!(route["data"]["total"], 1);
        assert_eq!(route["data"]["groups"][0]["currentSession"], true);

        let linked = call_json(
            &mut deck,
            MAP_LINK,
            &json!({"key": child_key, "blockedBy": ["1"]}),
        );
        assert_eq!(linked["status"], "ok");
        let got = call_json(&mut deck, ISSUE_GET, &json!({"key": child_key}));
        assert_eq!(got["data"]["blockedBy"][0]["key"], "1");

        let plan = call_json(
            &mut deck,
            MAP_PLAN_CREATE,
            &json!({
                "title": "Beta 计划",
                "effort": "beta-plan",
                "planId": "p1",
                "children": [
                    {"key": "A", "title": "先做研究", "kind": "map-ticket", "label": "wayfinder:research"},
                    {"key": "B", "title": "再做实施", "kind": "map-ticket", "label": "wayfinder:task"}
                ],
                "edges": [{"from": "B", "to": "A", "type": "blocked-by"}]
            }),
        );
        assert_eq!(plan["status"], "ok");
        let map_key = plan["data"]["map"]["key"]
            .as_str()
            .expect("map key")
            .to_string();
        let snap = call_json(&mut deck, MAP_SNAPSHOT, &json!({"key": map_key}));
        assert_eq!(snap["status"], "ok");
        assert_eq!(
            snap["data"]["children"].as_array().expect("children").len(),
            2
        );
        let second = call_json(
            &mut deck,
            MAP_PLAN_CREATE,
            &json!({"title": "Beta 计划", "planId": "p1"}),
        );
        assert_eq!(second["data"]["map"]["key"], map_key);
        let probe = call_json(&mut deck, PROBE, &json!({}));
        assert_eq!(probe["status"], "ok");

        let _ = fs::remove_dir_all(workspace);
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn nested_requirement_is_in_snapshot_and_scoped_keys_resolve() {
        let workspace = temp_workspace("nested-tools");
        let nested = workspace.join(".scratch/pdf-edit/zh-font-edit");
        fs::create_dir_all(nested.join("issues")).expect("nested dirs");
        fs::write(
            nested.join("spec.md"),
            "# 中文文字字体路径\n\nStatus: open\n",
        )
        .expect("nested spec");
        fs::write(
            nested.join("issues/01-first.md"),
            "---\ntitle: 嵌套票\nstatus: open\n---\n\n# 嵌套票\n",
        )
        .expect("nested issue");
        let data_dir = temp_workspace("nested-tools-data");
        let mut config = Config::default();
        config.workspace = Some(workspace.clone());
        let mut deck = Deck::new(config).with_paths(None, Some(&data_dir));

        let snapshot = call_json(&mut deck, SNAPSHOT, &json!({}));
        let nested_effort = snapshot["efforts"]
            .as_array()
            .expect("efforts")
            .iter()
            .find(|effort| effort["slug"] == "pdf-edit/zh-font-edit")
            .expect("nested effort in snapshot");
        assert_eq!(nested_effort["spec"]["title"], "中文文字字体路径");

        let map = call_json(
            &mut deck,
            MAP_TICKETS,
            &json!({"effort": "pdf-edit/zh-font-edit"}),
        );
        assert_eq!(map["title"], "中文文字字体路径");
        assert_eq!(
            map["tickets"][0]["id"],
            ".scratch/pdf-edit/zh-font-edit/issues/01-first.md"
        );

        let got = call_json(
            &mut deck,
            ISSUE_GET,
            &json!({"key": "pdf-edit/zh-font-edit/1"}),
        );
        assert_eq!(got["status"], "ok");
        assert_eq!(got["data"]["title"], "嵌套票");
        let reported = call_json(
            &mut deck,
            ISSUE_REPORT,
            &json!({"key": "pdf-edit/zh-font-edit/1", "sessionId": "s1"}),
        );
        assert_eq!(reported["status"], "ok");

        let created = call_json(
            &mut deck,
            ISSUE_CREATE,
            &json!({
                "kind": "spec-ticket",
                "effort": "zh-font-edit",
                "parentKey": "#zh-font-edit/spec",
                "title": "别名父票创建",
                "sessionId": "s1"
            }),
        );
        assert_eq!(created["status"], "ok", "{created}");
        assert_eq!(
            created["data"]["parentKey"], "pdf-edit/zh-font-edit/spec",
            "{created}"
        );
        assert!(created["data"]["url"]
            .as_str()
            .unwrap_or("")
            .starts_with(".scratch/pdf-edit/zh-font-edit/issues/"));
        let spec = call_json(&mut deck, ISSUE_GET, &json!({"key": "zh-font-edit/spec"}));
        assert_eq!(spec["status"], "ok", "{spec}");
        assert_eq!(
            spec["data"]["children"].as_array().expect("children").len(),
            2
        );
        let conflict = call_json(
            &mut deck,
            ISSUE_CREATE,
            &json!({
                "kind": "spec-ticket",
                "effort": "other-effort",
                "parentKey": "pdf-edit/zh-font-edit/spec",
                "title": "目录冲突"
            }),
        );
        assert_eq!(conflict["status"], "unsupported");
        assert!(conflict["text"].as_str().unwrap_or("").contains("不一致"));

        let _ = fs::remove_dir_all(workspace);
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn spec_close_guard_requires_tickets_closed_and_comment() {
        let workspace = temp_workspace("spec-close-guard");
        let spec_dir = workspace.join(".scratch/req");
        fs::create_dir_all(spec_dir.join("issues")).expect("spec dirs");
        fs::write(
            spec_dir.join("spec.md"),
            "---\ntitle: 收口规格\nstatus: open\n---\n\n# 收口规格\n",
        )
        .expect("spec");
        let data_dir = temp_workspace("spec-close-guard-data");
        let mut config = Config::default();
        config.workspace = Some(workspace.clone());
        let mut deck = Deck::new(config).with_paths(None, Some(&data_dir));

        let empty = call_json(
            &mut deck,
            ISSUE_PATCH,
            &json!({"key": "req/spec", "close": true, "comment": "逐张核对通过"}),
        );
        assert_eq!(empty["status"], "unsupported");
        assert!(empty["text"]
            .as_str()
            .unwrap_or("")
            .contains("还没有实施票"));

        let created = call_json(
            &mut deck,
            ISSUE_CREATE,
            &json!({
                "kind": "spec-ticket",
                "parentKey": "req/spec",
                "title": "实施票一"
            }),
        );
        assert_eq!(created["status"], "ok", "{created}");
        let child_key = created["data"]["key"].as_str().expect("child").to_string();
        let open = call_json(
            &mut deck,
            ISSUE_PATCH,
            &json!({"key": "req/spec", "close": true, "comment": "逐张核对通过"}),
        );
        assert_eq!(open["status"], "unsupported");
        assert!(open["text"].as_str().unwrap_or("").contains("没关"));

        let closed_child = call_json(
            &mut deck,
            ISSUE_PATCH,
            &json!({"key": child_key, "close": true}),
        );
        assert_eq!(closed_child["status"], "ok", "{closed_child}");
        let no_comment = call_json(
            &mut deck,
            ISSUE_PATCH,
            &json!({"key": "req/spec", "close": true}),
        );
        assert_eq!(no_comment["status"], "unsupported");
        assert!(no_comment["text"]
            .as_str()
            .unwrap_or("")
            .contains("comment"));

        let closed = call_json(
            &mut deck,
            ISSUE_PATCH,
            &json!({"key": "req/spec", "close": true, "comment": "逐张核对通过"}),
        );
        assert_eq!(closed["status"], "ok", "{closed}");
        let detail = call_json(&mut deck, ISSUE_GET, &json!({"key": "req/spec"}));
        assert_eq!(detail["data"]["state"], "closed");
        let text = fs::read_to_string(spec_dir.join("spec.md")).expect("closed spec");
        assert!(text.contains("逐张核对通过"), "{text}");

        let _ = fs::remove_dir_all(workspace);
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn preferences_are_shared_through_plugin_data() {
        let data_dir = temp_workspace("preferences-data");
        let mut deck = Deck::new(Config::default()).with_paths(None, Some(&data_dir));
        let saved = call_json(
            &mut deck,
            PREFERENCES_SET,
            &json!({
                "workspace": "D:\\work\\proj",
                "location": {
                    "workspace": "D:/work/other",
                    "trackerRoot": ".scratch",
                    "label": "D:/work/other/.scratch"
                },
                "backend": "github-issues"
            }),
        );
        assert_eq!(saved["location"]["workspace"], "D:/work/other");
        assert_eq!(saved["backend"], "github-issues");
        let mut second_client = Deck::new(Config::default()).with_paths(None, Some(&data_dir));
        let loaded = call_json(
            &mut second_client,
            PREFERENCES_GET,
            &json!({"workspace": "D:\\work\\proj"}),
        );
        assert_eq!(loaded["location"]["trackerRoot"], ".scratch");
        assert_eq!(loaded["backend"], "github-issues");
        assert!(matches!(
            second_client.call(
                PREFERENCES_SET,
                &json!({"workspace": "D:\\work\\proj", "backend": "missing"})
            ),
            ToolOutcome::Error(_)
        ));
        let cleared = call_json(
            &mut second_client,
            PREFERENCES_SET,
            &json!({"workspace": "D:\\work\\proj", "location": null, "backend": null}),
        );
        assert!(cleared["location"].is_null());
        assert!(cleared["backend"].is_null());
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn check_config_loads_and_rejects_bad_config() {
        let workspace = temp_workspace("config");
        let path = workspace.join("config.json");
        fs::write(
            &path,
            r#"{"backend":"local-markdown","workspace":".","tracker_root":".scratch","read_only":true}"#,
        )
        .expect("config");
        let config = Config::check(&path).expect("config");
        assert_eq!(config.tracker_root.as_deref(), Some(Path::new(".scratch")));
        assert!(config.read_only);
        let auto = Config::parse(r#"{"backend":"auto"}"#, &path).expect("slug accepted");
        let error = validate_backend_config(&auto).expect_err("auto rejected");
        assert!(error.contains("未知 deck 后端"), "{error}");
        for backend in [
            "local-markdown",
            "github-issues",
            "gitlab-issues",
            "gitee-issues",
        ] {
            let config = Config::parse(&format!(r#"{{"backend":"{backend}"}}"#), &path)
                .expect("known backend");
            validate_backend_config(&config).expect("registered backend allowed");
        }
        let bogus = Config::parse(r#"{"backend":"bogus"}"#, &path).expect("slug accepted");
        let error = validate_backend_config(&bogus).expect_err("unknown backend rejected");
        assert!(error.contains("未知 deck 后端"), "{error}");
        fs::write(&path, r#"{"backend":"bad value"}"#).expect("bad config");
        assert!(Config::check(&path).is_err());
        let _ = fs::remove_dir_all(workspace);
    }
}
