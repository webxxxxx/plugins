//! Deck：独立 SPK 的本地优先 tracker 后端。
//! 领域模型与能力层不绑定 GitHub；本地 Markdown/git 适配器通过 TrackerBackend 接缝接入。

mod backend;
mod browse;
mod config;
mod domain;
mod local_git;
mod local_markdown;
mod markdown;
mod markdown_write;
mod preferences;
mod workspace;

use serde_json::Value;
use std::path::Path;
use std::process::ExitCode;
use svcd_plugin::{log_info, serve, Context, Plugin, ToolOutcome};

use backend::{BackendRegistry, CommentAdd, IssueCreate, IssueUpdate, TrackerBackend};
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

const CAPABILITIES: &[&str] = &[
    SNAPSHOT,
    ISSUE_DETAIL,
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
                allow_position_keys(object, &[])?;
                serde_json::to_value(backend.snapshot()?)
            }
            ISSUE_DETAIL => {
                allow_position_keys(object, &["id"])?;
                let id = required_string(object, "id", MAX_ARG_CHARS)?;
                serde_json::to_value(backend.issue_detail(&id)?)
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
            ISSUE_CREATE => {
                allow_position_keys(
                    object,
                    &[
                        "effort",
                        "title",
                        "body",
                        "labels",
                        "type",
                        "blockedBy",
                        "status",
                        "partOf",
                    ],
                )?;
                let request = IssueCreate {
                    effort: required_string(object, "effort", 256)?,
                    title: required_string(object, "title", 256)?,
                    body: optional_string(object, "body", MAX_BODY_BYTES)?,
                    labels: optional_string_list(object, "labels")?,
                    issue_type: optional_string(object, "type", 128)?,
                    blocked_by: optional_string_list(object, "blockedBy")?,
                    status: optional_string(object, "status", 128)?,
                    part_of: optional_string(object, "partOf", 256)?,
                };
                serde_json::to_value(backend.issue_create(&request)?)
            }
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
                    "local-git" => "本地 Git",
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
        let workspace = match object.get("workspace") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) => Some(value.as_str()),
            Some(_) => return Err("workspace 必须是字符串".to_string()),
        };
        let tracker_root = match object.get("trackerRoot") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) => Some(value.as_str()),
            Some(_) => return Err("trackerRoot 必须是字符串".to_string()),
        };
        let backend = match object.get("backend") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) => Some(value.as_str()),
            Some(_) => return Err("backend 必须是字符串".to_string()),
        };
        self.registry
            .select_with_options(&self.config, workspace, tracker_root, backend)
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

fn optional_string_list(
    object: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Vec<String>, String> {
    Ok(optional_string_list_option(object, key)?.unwrap_or_default())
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
    let config = match Config::load(context.config_path()) {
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
        assert_eq!(backend_ids, ["local-markdown", "local-git"]);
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
        let created_id = created["id"].as_str().expect("created id").to_string();
        assert_eq!(created["number"], 2);
        assert_eq!(
            created["blockedByIds"].as_array().expect("blocked").len(),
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
        let error = call_error(
            &mut deck,
            ISSUE_CREATE,
            &json!({
                "workspace": workspace.to_string_lossy(),
                "effort": "alpha",
                "title": "不能写"
            }),
        );
        assert!(error.contains("只读"), "{error}");
        let _ = fs::remove_dir_all(workspace);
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
                "backend": "local-git"
            }),
        );
        assert_eq!(saved["location"]["workspace"], "D:/work/other");
        assert_eq!(saved["backend"], "local-git");
        let mut second_client = Deck::new(Config::default()).with_paths(None, Some(&data_dir));
        let loaded = call_json(
            &mut second_client,
            PREFERENCES_GET,
            &json!({"workspace": "D:\\work\\proj"}),
        );
        assert_eq!(loaded["location"]["trackerRoot"], ".scratch");
        assert_eq!(loaded["backend"], "local-git");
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
        for backend in ["local-markdown", "local-git"] {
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
