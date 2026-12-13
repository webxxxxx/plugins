//! secret：本地加密的分组密钥，供 flow 按 id 取用。
//!
//! 一组是一行 `<组>.<项>=v1:<base64>`，值用 AES-256-GCM 加密；主密钥在插件设置里
//! （或 `SVCD_SECRET_KEY`）。插件只做四件事：`get` 解开一组、`list` 列组与项名、
//! `set` 写入/合并、`delete` 删组。它不联网、不写日志里的明文。

mod config;
mod store;

use std::path::PathBuf;
use std::process::ExitCode;

use serde_json::{json, Map, Value};
use svcd_plugin::{log_info, oneshot, serve, Context, Plugin, ToolOutcome};

use config::Config;
use store::Store;

const GET: &str = "get";
const LIST: &str = "list";
const SET: &str = "set";
const DELETE: &str = "delete";
const CAPABILITIES: &[&str] = &[GET, LIST, SET, DELETE];

struct Secret {
    config: Config,
    /// `<plugin>/data`：相对 `file` 从这里解析。
    data_dir: Option<PathBuf>,
}

impl Plugin for Secret {
    const CAPABILITIES: &'static [&'static str] = CAPABILITIES;

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            GET => self.get(arguments),
            LIST => self.list(arguments),
            SET => self.set(arguments),
            DELETE => self.delete(arguments),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }

    fn status(&self) -> Option<String> {
        let path = self
            .config
            .store_path(self.data_dir.as_deref())
            .map(|path| path.display().to_string())
            .unwrap_or_else(|error| format!("({error})"));
        let groups = match self.store() {
            Ok(store) => store.group_ids().len(),
            Err(_) => 0,
        };
        Some(format!(
            "secret {}; {groups} 组; {path}",
            env!("CARGO_PKG_VERSION")
        ))
    }
}

impl Secret {
    fn store(&self) -> Result<Store, String> {
        let path = self.config.store_path(self.data_dir.as_deref())?;
        Store::load(&path)
    }

    fn master(&self) -> Result<String, String> {
        self.config.master_key()
    }

    /// 解开一组：`id` / `description` 是结构字段，配置项同时平铺在顶层，
    /// 所以 `secret.get(id).url` 和 `secret.get(id).items.url` 都行。
    fn get(&self, arguments: &Value) -> ToolOutcome {
        let id = match required_id(arguments) {
            Ok(id) => id,
            Err(error) => return ToolOutcome::error(error),
        };
        let master = match self.master() {
            Ok(master) => master,
            Err(error) => return ToolOutcome::error(error),
        };
        let store = match self.store() {
            Ok(store) => store,
            Err(error) => return ToolOutcome::error(error),
        };
        let resolved = match store.reveal(&master, &id) {
            Ok(resolved) => resolved,
            Err(error) => return ToolOutcome::error(error),
        };
        let mut out = Map::new();
        out.insert("id".to_string(), json!(id));
        out.insert(
            "description".to_string(),
            resolved
                .description
                .map(Value::String)
                .unwrap_or(Value::Null),
        );
        out.insert(
            "items".to_string(),
            Value::Object(
                resolved
                    .items
                    .iter()
                    .map(|(name, value)| (name.clone(), Value::String(value.clone())))
                    .collect(),
            ),
        );
        // 平铺：`secret.get(id).url`
        for (name, value) in &resolved.items {
            out.insert(name.clone(), Value::String(value.clone()));
        }
        ToolOutcome::text(Value::Object(out).to_string())
    }

    /// 列组：只给 id、描述和项名，**不返回任何值**。
    fn list(&self, arguments: &Value) -> ToolOutcome {
        reject_unknown(arguments, &[]).ok();
        let store = match self.store() {
            Ok(store) => store,
            Err(error) => return ToolOutcome::error(error),
        };
        if store.group_ids().is_empty() {
            return ToolOutcome::text(json!({ "groups": [] }).to_string());
        }
        let master = match self.master() {
            Ok(master) => master,
            Err(error) => return ToolOutcome::error(error),
        };
        let mut groups = Vec::new();
        for id in store.group_ids() {
            let description = match store.description(&master, id) {
                Ok(description) => description,
                Err(error) => return ToolOutcome::error(error),
            };
            groups.push(json!({
                "id": id,
                "description": description,
                "keys": store.item_names(id).unwrap_or_default(),
            }));
        }
        ToolOutcome::text(json!({ "groups": groups }).to_string())
    }

    /// 写一组：默认合并，`replace: true` 整组替换。值只收字符串。
    fn set(&self, arguments: &Value) -> ToolOutcome {
        let id = match required_id(arguments) {
            Ok(id) => id,
            Err(error) => return ToolOutcome::error(error),
        };
        let items = match arguments.get("items") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(map)) => map.clone(),
            Some(_) => {
                return ToolOutcome::error("items 必须是一个对象：{项名: 字符串值}".to_string())
            }
        };
        let description = match arguments.get("description") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => Some(text.as_str()),
            Some(_) => return ToolOutcome::error("description 必须是字符串".to_string()),
        };
        if items.is_empty() && description.is_none() {
            return ToolOutcome::error("items 和 description 至少要给一个".to_string());
        }
        let replace = arguments
            .get("replace")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let master = match self.master() {
            Ok(master) => master,
            Err(error) => return ToolOutcome::error(error),
        };
        let mut store = match self.store() {
            Ok(store) => store,
            Err(error) => return ToolOutcome::error(error),
        };
        let count = match store.set(&master, &id, description, &items, replace) {
            Ok(count) => count,
            Err(error) => return ToolOutcome::error(error),
        };
        if let Err(error) = store.save() {
            return ToolOutcome::error(error);
        }
        let keys = store.item_names(&id).unwrap_or_default();
        let description = match store.description(&master, &id) {
            Ok(description) => description,
            Err(error) => return ToolOutcome::error(error),
        };
        log_info!("set {id}: {count} 项");
        ToolOutcome::text(
            json!({ "id": id, "description": description, "keys": keys, "count": count })
                .to_string(),
        )
    }

    /// 删一组。删不需要主密钥。
    fn delete(&self, arguments: &Value) -> ToolOutcome {
        let id = match required_id(arguments) {
            Ok(id) => id,
            Err(error) => return ToolOutcome::error(error),
        };
        let mut store = match self.store() {
            Ok(store) => store,
            Err(error) => return ToolOutcome::error(error),
        };
        let removed = store.remove(&id);
        if removed == 0 {
            return ToolOutcome::error(format!("没有 id 为 {id:?} 的秘钥组"));
        }
        if let Err(error) = store.save() {
            return ToolOutcome::error(error);
        }
        log_info!("delete {id}: {removed} 项");
        ToolOutcome::text(json!({ "id": id, "removed": removed }).to_string())
    }
}

fn required_id(arguments: &Value) -> Result<String, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "参数必须是一个对象".to_string())?;
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if id.is_empty() {
        return Err("缺 id：要取哪一组（例如 ds / intern）".to_string());
    }
    Ok(id.to_string())
}

fn reject_unknown(arguments: &Value, allowed: &[&str]) -> Result<(), String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "参数必须是一个对象".to_string())?;
    for key in object.keys() {
        if key != "id" && !allowed.contains(&key.as_str()) {
            return Err(format!("未知参数 {key}"));
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--check-config") {
        return check_config();
    }
    let context = Context::from_env();
    let config_path = context
        .config_path()
        .map(PathBuf::from)
        .or_else(config::config_path);
    let secret = Secret {
        config: match Config::load(config_path.as_deref()) {
            Ok(config) => config,
            Err(error) => {
                eprintln!("secret: 配置有问题：{error}");
                return ExitCode::FAILURE;
            }
        },
        data_dir: context.data_dir().map(PathBuf::from),
    };
    if let Some(capability) = args.first() {
        if CAPABILITIES.contains(&capability.as_str()) {
            return match oneshot(secret, capability) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    let line = format!("secret.{capability}: {error}");
                    println!("{line}");
                    eprintln!("secret: {line}");
                    ExitCode::FAILURE
                }
            };
        }
    }
    serve(context, secret);
    ExitCode::SUCCESS
}

/// 宿主保存配置前会带着候选文件跑一次：只校验形状，不读秘钥文件、不碰主密钥。
fn check_config() -> ExitCode {
    let Some(path) = std::env::var("SVCD_CONFIG")
        .ok()
        .filter(|value| !value.is_empty())
    else {
        eprintln!("secret: no config to check: SVCD_CONFIG is unset");
        return ExitCode::FAILURE;
    };
    let result = std::fs::read_to_string(&path)
        .map_err(|error| format!("{path}: {error}"))
        .and_then(|text| config::parse(&text).map_err(|error| format!("{path}: {error}")));
    match result {
        Ok(config) => {
            println!("{path}: {}", config.summary());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("secret: {error}");
            ExitCode::FAILURE
        }
    }
}
