//! 配置页上的内容：密钥文件、vault 文件，以及分组/配置项。
//!
//! 这个组件是 **core 工具包**（`kind: core`、`modes: ["tool"]`）：没有常驻进程，
//! 每次调用读一次配置。配置页是唯一的编辑器——保存时 `--check-config` 把明文值
//! 加密进 vault，并把候选配置里的值改写成 `********`，所以落盘的配置里没有明文。

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use svcd_secret::{valid_group, valid_item, Locator, RESERVED};

const ALLOWED_KEYS: &[&str] = &["key_file", "vault_file", "groups"];
const ALLOWED_GROUP_KEYS: &[&str] = &["id", "description", "items"];
const ALLOWED_ITEM_KEYS: &[&str] = &["key", "value"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    /// 主密钥文件；空 = `<plugin>/data/master.key`（不存在时保存会生成一把）。
    pub key_file: String,
    /// vault 文件；空 = `<plugin>/data/secrets.env`。
    pub vault_file: String,
    pub groups: Vec<Group>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Group {
    pub id: String,
    pub description: String,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Item {
    pub key: String,
    /// 明文（保存时加密）或 `********`（保留 vault 里已有的值）。
    pub value: String,
}

impl Config {
    pub fn load(path: Option<&Path>) -> Result<Config, String> {
        let Some(path) = path else {
            return Ok(Config::default());
        };
        match std::fs::read_to_string(path) {
            Ok(text) => parse(&text).map_err(|error| format!("{}: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(error) => Err(format!("{}: {error}", path.display())),
        }
    }

    /// 解析出 vault / 主密钥的实际路径：空值落在 `<plugin>/data` 下，相对路径也从那里算。
    pub fn locator(&self, plugin_dir: &Path) -> Locator {
        let data = plugin_dir.join("data");
        let resolve = |value: &str, default: &str| {
            let value = value.trim();
            let path = Path::new(if value.is_empty() { default } else { value });
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                data.join(path)
            }
        };
        Locator {
            vault: resolve(&self.vault_file, "secrets.env"),
            key_file: resolve(&self.key_file, "master.key"),
        }
    }

    /// 把配置页里的明文值加密进 vault，并把候选配置改写成 `********`。
    ///
    /// 配置页是唯一真源：vault 里多出来的组/项会被删掉。返回值是给 stderr 的摘要。
    pub fn import(&self, locator: &Locator, plugin_dir: &Path) -> Result<String, String> {
        let master = svcd_secret::load_or_create_master(&locator.key_file)?;
        let existing = svcd_secret::Vault::load(&locator.vault)?;
        let mut vault = svcd_secret::Vault::load(&locator.vault)?;
        let mut kept = Vec::new();
        let mut written = 0usize;
        for group in &self.groups {
            let mut items = Vec::new();
            for item in &group.items {
                let value = if item.value.trim().is_empty() || item.value == svcd_secret::MASK {
                    match existing.get(&master, &group.id, &item.key) {
                        Ok(value) => {
                            kept.push(format!("{}.{}", group.id, item.key));
                            value
                        }
                        Err(_) if item.value == svcd_secret::MASK => {
                            return Err(format!(
                                "{}.{} 写着已保存（********），但 vault 里没有这个值：请填一次明文",
                                group.id, item.key
                            ))
                        }
                        // 空值 = 这一项还没填，跳过
                        Err(_) => continue,
                    }
                } else {
                    written += 1;
                    item.value.clone()
                };
                items.push((item.key.clone(), value));
            }
            let description = group.description.trim();
            vault.put_group(
                &master,
                &group.id,
                if description.is_empty() {
                    None
                } else {
                    Some(description)
                },
                &items,
                true,
            )?;
        }
        // 配置页删掉的组/项，vault 里也不留
        let structure: Vec<(String, Vec<String>)> = self
            .groups
            .iter()
            .map(|group| {
                (
                    group.id.clone(),
                    group.items.iter().map(|item| item.key.clone()).collect(),
                )
            })
            .collect();
        vault.retain(&structure);
        vault.save()?;
        locator.write(plugin_dir)?;
        Ok(format!(
            "{} 组 / {} 项（本次写入明文 {written} 项，沿用 {} 项）→ {}",
            self.groups.len(),
            self.groups.iter().map(|g| g.items.len()).sum::<usize>(),
            kept.len(),
            locator.vault.display()
        ))
    }
}

/// configCheck 时宿主把 cwd 设成 `<plugin>/<version>`，只给 `SVCD_DATA_DIR`；
/// 运行期则有 `SVCD_PLUGIN_DIR`。
pub fn plugin_dir() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var_os("SVCD_PLUGIN_DIR").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    let cwd = std::env::current_dir().map_err(|error| format!("cwd: {error}"))?;
    cwd.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| format!("{} 不像 <plugin>/<version>", cwd.display()))
}

pub fn parse(text: &str) -> Result<Config, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|error| format!("invalid JSON: {error}"))?;
    parse_value(&value)
}

pub fn parse_value(value: &Value) -> Result<Config, String> {
    let root = value
        .as_object()
        .ok_or_else(|| "配置的根必须是一个 JSON 对象".to_string())?;
    reject_unknown(root, ALLOWED_KEYS, "")?;
    let mut config = Config {
        key_file: optional_string(root, "key_file", "")?,
        vault_file: optional_string(root, "vault_file", "")?,
        groups: Vec::new(),
    };
    let groups = match root.get("groups") {
        None | Some(Value::Null) => &[] as &[Value],
        Some(Value::Array(items)) => items.as_slice(),
        Some(_) => return Err("groups 必须是数组".to_string()),
    };
    for (index, group) in groups.iter().enumerate() {
        let path = format!("groups[{index}]");
        let group = group
            .as_object()
            .ok_or_else(|| format!("{path} 必须是对象"))?;
        reject_unknown(group, ALLOWED_GROUP_KEYS, &path)?;
        let id = group
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if !valid_group(&id) {
            return Err(format!("{path}.id 只能用字母、数字、_、-，最长 64"));
        }
        if config.groups.iter().any(|group: &Group| group.id == id) {
            return Err(format!("{path}.id {id:?} 重复了"));
        }
        let description = group
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let items = match group.get("items") {
            None | Some(Value::Null) => &[] as &[Value],
            Some(Value::Array(items)) => items.as_slice(),
            Some(_) => return Err(format!("{path}.items 必须是数组")),
        };
        let mut parsed = Vec::new();
        for (item_index, item) in items.iter().enumerate() {
            let item_path = format!("{path}.items[{item_index}]");
            let item = item
                .as_object()
                .ok_or_else(|| format!("{item_path} 必须是对象"))?;
            reject_unknown(item, ALLOWED_ITEM_KEYS, &item_path)?;
            let key = item
                .get("key")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string();
            if !valid_item(&key) {
                return Err(format!(
                    "{item_path}.key 只能用字母、数字、_、.、-，最长 64"
                ));
            }
            if RESERVED.contains(&key.as_str()) {
                return Err(format!(
                    "{item_path}.key {key:?} 是保留字：{}",
                    RESERVED.join(", ")
                ));
            }
            if parsed.iter().any(|item: &Item| item.key == key) {
                return Err(format!("{item_path}.key {key:?} 在组里重复了"));
            }
            let value = match item.get("value") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(value)) => value.clone(),
                Some(_) => return Err(format!("{item_path}.value 必须是字符串")),
            };
            parsed.push(Item { key, value });
        }
        config.groups.push(Group {
            id,
            description,
            items: parsed,
        });
    }
    Ok(config)
}

/// 把值全部改写成 `********`，其余键原样保留。
pub fn mask(value: &Value) -> Value {
    let mut out = value.clone();
    if let Some(groups) = out.get_mut("groups").and_then(Value::as_array_mut) {
        for group in groups {
            if let Some(items) = group.get_mut("items").and_then(Value::as_array_mut) {
                for item in items {
                    if let Some(object) = item.as_object_mut() {
                        object.insert(
                            "value".to_string(),
                            Value::String(svcd_secret::MASK.to_string()),
                        );
                    }
                }
            }
        }
    }
    out
}

fn reject_unknown(root: &Map<String, Value>, allowed: &[&str], path: &str) -> Result<(), String> {
    for key in root.keys() {
        if !allowed.contains(&key.as_str()) {
            let prefix = if path.is_empty() {
                String::new()
            } else {
                format!("{path}: ")
            };
            return Err(format!(
                "{prefix}unknown key {key}; allowed keys: {}",
                allowed.join(", ")
            ));
        }
    }
    Ok(())
}

fn optional_string(root: &Map<String, Value>, key: &str, path: &str) -> Result<String, String> {
    match root.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(value)) => Ok(value.clone()),
        Some(_) => Err(if path.is_empty() {
            format!("{key} 必须是字符串")
        } else {
            format!("{path}.{key} 必须是字符串")
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config() -> Config {
        parse_value(&json!({
            "groups": [
                {"id": "ds", "description": "DeepSeek",
                 "items": [{"key": "url", "value": "https://api.example/v1"},
                           {"key": "key", "value": "sk-1"}]}
            ]
        }))
        .expect("config")
    }

    #[test]
    fn the_template_parses_and_is_empty() {
        let config = parse(include_str!("../package/config/config.json")).expect("template");
        assert!(config.groups.is_empty());
        assert!(config.vault_file.is_empty());
    }

    #[test]
    fn a_group_with_items_parses() {
        let config = config();
        assert_eq!(config.groups.len(), 1);
        assert_eq!(config.groups[0].id, "ds");
        assert_eq!(config.groups[0].items[1].value, "sk-1");
    }

    #[test]
    fn bad_names_and_duplicates_are_rejected() {
        for groups in [
            json!([{"id": "Bad Id", "items": []}]),
            json!([{"id": "a"}, {"id": "a"}]),
            json!([{"id": "a", "items": [{"key": "description", "value": "x"}]}]),
            json!([{"id": "a", "items": [{"key": "x", "value": 1}]}]),
            json!([{"id": "a", "items": [{"key": "x"}, {"key": "x"}]}]),
        ] {
            let error = parse_value(&json!({ "groups": groups })).expect_err("bad");
            assert!(!error.is_empty());
        }
    }

    #[test]
    fn masking_rewrites_every_value() {
        let masked = mask(&json!({
            "groups": [{"id": "ds", "items": [{"key": "url", "value": "https://x"}]}]
        }));
        assert_eq!(masked["groups"][0]["items"][0]["value"], svcd_secret::MASK);
    }

    #[test]
    fn the_locator_defaults_under_the_plugin_data_dir() {
        let locator = config().locator(Path::new("/plugin"));
        assert_eq!(locator.vault, Path::new("/plugin").join("data/secrets.env"));
        assert_eq!(
            locator.key_file,
            Path::new("/plugin").join("data/master.key")
        );

        let config = parse_value(&json!({"vault_file": "custom.env"})).expect("config");
        let locator = config.locator(Path::new("/plugin"));
        assert_eq!(locator.vault, Path::new("/plugin").join("data/custom.env"));
    }
}
