//! secret：系统组件形态的本地加密密钥。
//!
//! 配置页是唯一编辑器（分组 + 每组多个配置项）。保存时宿主会用候选配置跑一次
//! `--check-config`：这里把明文值加密进 vault 文件、把候选里的值改写成 `********`、
//! 写下 vault/key 的位置，然后退出 0——宿主把改写后的候选落盘，所以配置里没有明文。
//!
//! 运行时只有两个只读能力：`get`（按 id 取整组）和 `list`（组与项名）。
//! `openai` / `mcp` 不调能力，它们用 `svcd-secret` 库把配置里的 `${secret:组.项}`
//! 展开成明文。

mod config;

use std::path::PathBuf;
use std::process::ExitCode;

use serde_json::{json, Map, Value};
use svcd_plugin::{oneshot, Context, Plugin, ToolOutcome};
use svcd_secret::Vault;

use config::Config;

const GET: &str = "get";
const LIST: &str = "list";
const CAPABILITIES: &[&str] = &[GET, LIST];

struct Secret {
    config: Config,
    plugin_dir: PathBuf,
}

impl Plugin for Secret {
    const CAPABILITIES: &'static [&'static str] = CAPABILITIES;

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            GET => self.get(arguments),
            LIST => self.list(arguments),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }

    fn status(&self) -> Option<String> {
        let locator = self.config.locator(&self.plugin_dir);
        let groups = Vault::load(&locator.vault)
            .map(|vault| vault.group_ids().len())
            .unwrap_or(0);
        Some(format!(
            "secret {} · {} 组 · {}",
            env!("CARGO_PKG_VERSION"),
            groups,
            locator.vault.display()
        ))
    }
}

impl Secret {
    fn vault(&self) -> Result<(String, Vault), String> {
        let locator = self.config.locator(&self.plugin_dir);
        let master = svcd_secret::read_master(&locator.key_file)?;
        let vault = Vault::load(&locator.vault)?;
        Ok((master, vault))
    }

    fn get(&self, arguments: &Value) -> ToolOutcome {
        let object = match arguments.as_object() {
            Some(object) => object,
            None => return ToolOutcome::error("参数必须是一个对象"),
        };
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if id.is_empty() {
            return ToolOutcome::error("缺 id：要取哪一组（例如 ds / intern）");
        }
        let (master, vault) = match self.vault() {
            Ok(pair) => pair,
            Err(error) => return ToolOutcome::error(error),
        };
        let resolved = match vault.reveal(&master, id) {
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
        let items: Map<String, Value> = resolved
            .items
            .iter()
            .map(|(name, value)| (name.clone(), Value::String(value.clone())))
            .collect();
        out.insert("items".to_string(), Value::Object(items.clone()));
        // 平铺：secret.get(id).url 直接可用
        for (name, value) in items {
            out.insert(name, value);
        }
        ToolOutcome::text(Value::Object(out).to_string())
    }

    fn list(&self, _arguments: &Value) -> ToolOutcome {
        let (master, vault) = match self.vault() {
            Ok(pair) => pair,
            Err(error) => return ToolOutcome::error(error),
        };
        if vault.is_empty() {
            return ToolOutcome::text(json!({ "groups": [] }).to_string());
        }
        let mut groups = Vec::new();
        for id in vault.group_ids() {
            let description = match vault.description(&master, id) {
                Ok(description) => description,
                Err(error) => return ToolOutcome::error(error),
            };
            groups.push(json!({
                "id": id,
                "description": description,
                "keys": vault.item_names(id).unwrap_or_default(),
            }));
        }
        ToolOutcome::text(json!({ "groups": groups }).to_string())
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--check-config") {
        return check_config();
    }
    let context = Context::from_env();
    let plugin_dir = match config::plugin_dir() {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("secret: {error}");
            return ExitCode::FAILURE;
        }
    };
    let config_path = context
        .config_path()
        .map(PathBuf::from)
        .or_else(|| Some(plugin_dir.join("config")));
    let secret = Secret {
        config: match Config::load(config_path.as_deref()) {
            Ok(config) => config,
            Err(error) => {
                eprintln!("secret: 配置有问题：{error}");
                return ExitCode::FAILURE;
            }
        },
        plugin_dir,
    };
    let Some(capability) = args.first() else {
        eprintln!(
            "secret: 这是工具型系统组件，没有常驻进程；用法：secret <{}>（或 --check-config）",
            CAPABILITIES.join("|")
        );
        return ExitCode::from(2);
    };
    if !CAPABILITIES.contains(&capability.as_str()) {
        eprintln!(
            "secret: unknown capability {capability}; expected one of: {}",
            CAPABILITIES.join(", ")
        );
        return ExitCode::from(2);
    }
    match oneshot(secret, capability) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let line = format!("secret.{capability}: {error}");
            println!("{line}");
            eprintln!("secret: {line}");
            ExitCode::FAILURE
        }
    }
}

/// 宿主保存配置前跑这个：校验形状 → 把明文加密进 vault → 把候选改写成 `********`。
fn check_config() -> ExitCode {
    let Some(path) = std::env::var("SVCD_CONFIG")
        .ok()
        .filter(|value| !value.is_empty())
    else {
        eprintln!("secret: no config to check: SVCD_CONFIG is unset");
        return ExitCode::FAILURE;
    };
    match import_candidate(&path) {
        Ok(summary) => {
            println!("{path}: {summary}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("secret: {error}");
            ExitCode::FAILURE
        }
    }
}

fn import_candidate(path: &str) -> Result<String, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let value: Value =
        serde_json::from_str(&text).map_err(|error| format!("{path}: invalid JSON: {error}"))?;
    let config = config::parse_value(&value).map_err(|error| format!("{path}: {error}"))?;
    let plugin_dir = config::plugin_dir()?;
    let locator = config.locator(&plugin_dir);
    let summary = config.import(&locator, &plugin_dir)?;
    let masked = config::mask(&value);
    let body = serde_json::to_string_pretty(&masked)
        .map_err(|error| format!("序列化配置失败：{error}"))?;
    std::fs::write(path, body + "\n").map_err(|error| format!("{path}: {error}"))?;
    Ok(summary)
}
