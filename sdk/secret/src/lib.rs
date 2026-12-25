//! 共享的秘钥库：文件格式、AES-256-GCM 加解密、`${secret:组.项}` 表达式。
//!
//! `secret` 组件写这个库（把配置页里填的明文加密进 vault 文件），`openai` / `mcp`
//! 读这个库（在加载配置时把 `${secret:…}` 换成明文）。两边用的是同一份代码，所以
//! 格式和派生方式不会漂。
//!
//! vault 文件一行一个 `<组>.<项>=v1:<base64(nonce||ciphertext||tag)>`；主密钥来自
//! `key_file`（文件内容去掉首尾空白就是主密钥），派生 `SHA-256("svcd-secret-v1:" + 主密钥)`。
//!
//! 路径不在每个组件里各写一份：`secret` 组件保存配置时写一份 `locations.json`
//! （`<cores>/secret/data/locations.json`），其他组件按它找 vault 和 key。也支持用
//! `SVCD_SECRET_VAULT` / `SVCD_SECRET_KEY_FILE` 覆盖（测试和排查用）。

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use aes_gcm::aead::{rand_core::RngCore, Aead, OsRng};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use base64::Engine as _;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const VERSION: &str = "v1:";
/// 组描述用的保留项名。
pub const DESC: &str = "desc";
/// 这些名字在 `get` 的返回里是结构字段，配置项不能叫它们。
pub const RESERVED: &[&str] = &["id", DESC, "description"];
/// 配置页里代表「已保存，保留原值」的占位符。
pub const MASK: &str = "********";

/// vault 与主密钥文件的位置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locator {
    pub vault: PathBuf,
    pub key_file: PathBuf,
}

impl Locator {
    /// 显式路径优先；否则读 `secret` 组件写下的 `locations.json`；再否则用默认布局。
    pub fn discover() -> Result<Locator, String> {
        if let (Some(vault), Some(key_file)) = (
            std::env::var_os("SVCD_SECRET_VAULT").filter(|value| !value.is_empty()),
            std::env::var_os("SVCD_SECRET_KEY_FILE").filter(|value| !value.is_empty()),
        ) {
            return Ok(Locator {
                vault: PathBuf::from(vault),
                key_file: PathBuf::from(key_file),
            });
        }
        let plugin_dir = std::env::var_os("SVCD_PLUGIN_DIR")
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                "找不到 secret 组件：宿主没有提供 SVCD_PLUGIN_DIR，也设不了 SVCD_SECRET_VAULT"
                    .to_string()
            })?;
        let secret_dir = find_secret_dir(Path::new(&plugin_dir)).ok_or_else(|| {
            "找不到 secret 组件：SVCD_PLUGIN_DIR 没有可用的 secret 目录".to_string()
        })?;
        let locator_file = secret_dir.join("data").join("locations.json");
        if let Ok(text) = fs::read_to_string(&locator_file) {
            let value: Value = serde_json::from_str(&text)
                .map_err(|error| format!("{}: {error}", locator_file.display()))?;
            let vault = value.get("vault").and_then(Value::as_str);
            let key_file = value.get("key_file").and_then(Value::as_str);
            if let (Some(vault), Some(key_file)) = (vault, key_file) {
                return Ok(Locator {
                    vault: PathBuf::from(vault),
                    key_file: PathBuf::from(key_file),
                });
            }
        }
        Ok(Locator {
            vault: secret_dir.join("data").join("secrets.env"),
            key_file: secret_dir.join("data").join("master.key"),
        })
    }

    pub fn write(&self, secret_dir: &Path) -> Result<(), String> {
        let data = secret_dir.join("data");
        fs::create_dir_all(&data)
            .map_err(|error| format!("创建 {} 失败：{error}", data.display()))?;
        let path = data.join("locations.json");
        let body = serde_json::json!({
            "vault": self.vault.display().to_string(),
            "key_file": self.key_file.display().to_string(),
        })
        .to_string();
        write_private(&path, body.as_bytes())
    }
}

/// 从一个组件的 `SVCD_PLUGIN_DIR` 推出 secret 组件目录的候选。
///
/// 新安装把 secret 放在 `<data>/cores/secret`；普通插件在
/// `<data>/plugins/<id>`，核心组件在 `<data>/cores/<id>`。旧的
/// `<data>/plugins/secret` 仍作为兼容候选保留。
fn secret_dir_candidates(plugin_dir: &Path) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let Some(parent) = plugin_dir.parent() else {
        return candidates;
    };
    let plugins_layout = parent.file_name().is_some_and(|name| name == "plugins");
    if plugins_layout {
        if let Some(data_root) = parent.parent() {
            candidates.push(data_root.join("cores").join("secret"));
        }
        candidates.push(parent.join("secret"));
    } else {
        candidates.push(parent.join("secret"));
        if let Some(data_root) = parent.parent() {
            let candidate = data_root.join("cores").join("secret");
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
    }
    candidates
}

fn find_secret_dir(plugin_dir: &Path) -> Option<PathBuf> {
    let candidates = secret_dir_candidates(plugin_dir);
    candidates
        .iter()
        .find(|dir| dir.join("data").join("locations.json").is_file())
        .or_else(|| {
            candidates
                .iter()
                .find(|dir| dir.join("data").join("master.key").is_file())
        })
        .cloned()
        .or_else(|| candidates.into_iter().next())
}

/// 一个 vault：组 → 项 → 密文。
pub struct Vault {
    path: PathBuf,
    groups: BTreeMap<String, BTreeMap<String, String>>,
}

impl Vault {
    pub fn load(path: &Path) -> Result<Vault, String> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(format!("读取 {} 失败：{error}", path.display())),
        };
        let groups = parse(&text).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(Vault {
            path: path.to_path_buf(),
            groups,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    pub fn group_ids(&self) -> Vec<&str> {
        self.groups.keys().map(String::as_str).collect()
    }

    /// 项名（不含组描述）。
    pub fn item_names(&self, id: &str) -> Option<Vec<&str>> {
        self.groups.get(id).map(|items| {
            items
                .keys()
                .filter(|name| name.as_str() != DESC)
                .map(String::as_str)
                .collect()
        })
    }

    pub fn has_item(&self, id: &str, item: &str) -> bool {
        self.groups
            .get(id)
            .map(|items| items.contains_key(item))
            .unwrap_or(false)
    }

    /// 取一个值：解密失败会点名是哪一组哪一项。
    pub fn get(&self, master: &str, id: &str, item: &str) -> Result<String, String> {
        let sealed = self
            .groups
            .get(id)
            .and_then(|items| items.get(item))
            .ok_or_else(|| {
                let keys = self.item_names(id).unwrap_or_default().join(", ");
                format!("没有 {id}.{item}；该组的项：{keys}")
            })?;
        open(master, sealed).map_err(|error| format!("{id}.{item} 解密失败：{error}"))
    }

    pub fn description(&self, master: &str, id: &str) -> Result<Option<String>, String> {
        let Some(items) = self.groups.get(id) else {
            return Ok(None);
        };
        match items.get(DESC) {
            Some(sealed) => open(master, sealed).map(Some),
            None => Ok(None),
        }
    }

    /// 整组解密（`desc` 单独返回）。
    pub fn reveal(&self, master: &str, id: &str) -> Result<Resolved, String> {
        let items = self.groups.get(id).ok_or_else(|| {
            format!(
                "没有 id 为 {id:?} 的秘钥组；已有：{}",
                if self.groups.is_empty() {
                    "(空)".to_string()
                } else {
                    self.group_ids().join(", ")
                }
            )
        })?;
        let mut resolved = BTreeMap::new();
        for (name, sealed) in items {
            if name == DESC {
                continue;
            }
            resolved.insert(name.clone(), open(master, sealed)?);
        }
        Ok(Resolved {
            description: self.description(master, id)?,
            items: resolved,
        })
    }

    /// 一组替换成给定的明文（配置页保存时用）。
    pub fn put_group(
        &mut self,
        master: &str,
        id: &str,
        description: Option<&str>,
        items: &[(String, String)],
        replace: bool,
    ) -> Result<(), String> {
        let mut sealed = if replace {
            BTreeMap::new()
        } else {
            self.groups.get(id).cloned().unwrap_or_default()
        };
        sealed.remove(DESC);
        if let Some(description) = description {
            if !description.is_empty() {
                sealed.insert(DESC.to_string(), seal(master, description)?);
            }
        }
        for (name, value) in items {
            sealed.insert(name.clone(), seal(master, value)?);
        }
        if sealed.is_empty() {
            self.groups.remove(id);
        } else {
            self.groups.insert(id.to_string(), sealed);
        }
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> usize {
        self.groups.remove(id).map(|items| items.len()).unwrap_or(0)
    }

    /// 把 vault 里、配置里已经没有的组/项删掉（配置页是唯一真源）。
    pub fn retain(&mut self, groups: &[(String, Vec<String>)]) {
        self.groups
            .retain(|id, _| groups.iter().any(|(group, _)| group == id));
        for (id, items) in groups {
            if let Some(current) = self.groups.get_mut(id) {
                current.retain(|name, _| name == DESC || items.contains(name));
            }
        }
    }

    pub fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
        }
        write_private(&self.path, self.render().as_bytes())
    }

    pub fn render(&self) -> String {
        let mut out = String::from(
            "# svcd secret store v1：值都是 AES-256-GCM 加密的，手改会让那一行失效；\n\
             # 配置页是唯一真源，一行一个 <组>.<项>=v1:<base64>。\n",
        );
        for (group, items) in &self.groups {
            for (item, sealed) in items {
                out.push_str(&format!("{group}.{item}={sealed}\n"));
            }
        }
        out
    }
}

pub struct Resolved {
    pub description: Option<String>,
    pub items: BTreeMap<String, String>,
}

fn parse(text: &str) -> Result<BTreeMap<String, BTreeMap<String, String>>, String> {
    let mut groups: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (index, raw) in text.lines().enumerate() {
        let number = index + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, value) = line
            .split_once('=')
            .ok_or_else(|| format!("第 {number} 行缺少 '='"))?;
        let name = name.trim();
        let value = value.trim();
        let (group, item) = name
            .split_once('.')
            .ok_or_else(|| format!("第 {number} 行 {name:?} 不是 <组>.<项> 的形式"))?;
        if !valid_group(group) || !valid_item(item) {
            return Err(format!("第 {number} 行 {name:?} 的名字不合法"));
        }
        if !value.starts_with(VERSION) {
            return Err(format!(
                "第 {number} 行不是本组件写的格式（值要 {VERSION}…）"
            ));
        }
        groups
            .entry(group.to_string())
            .or_default()
            .insert(item.to_string(), value.to_string());
    }
    Ok(groups)
}

pub fn valid_group(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub fn valid_item(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    {
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&tmp)
            .map_err(|error| format!("写入 {} 失败：{error}", tmp.display()))?;
        file.write_all(bytes)
            .map_err(|error| format!("写入 {} 失败：{error}", tmp.display()))?;
        file.sync_all()
            .map_err(|error| format!("刷新 {} 失败：{error}", tmp.display()))?;
    }
    fs::rename(&tmp, path).map_err(|error| format!("替换 {} 失败：{error}", path.display()))
}

/// 主密钥文件：不存在就生成一把（32 字节 hex），存在就读它（去首尾空白）。
pub fn load_or_create_master(key_file: &Path) -> Result<String, String> {
    match fs::read_to_string(key_file) {
        Ok(text) => {
            let key = text.trim().to_string();
            if key.is_empty() {
                return Err(format!("{} 是空的", key_file.display()));
            }
            Ok(key)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut bytes = [0u8; 32];
            OsRng.fill_bytes(&mut bytes);
            let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            if let Some(parent) = key_file.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
            }
            write_private(key_file, hex.as_bytes())?;
            Ok(hex)
        }
        Err(error) => Err(format!("读取 {} 失败：{error}", key_file.display())),
    }
}

/// 只读：消费者用，主密钥文件不存在时报错而不是偷偷造一把。
pub fn read_master(key_file: &Path) -> Result<String, String> {
    let text = fs::read_to_string(key_file)
        .map_err(|error| format!("读取主密钥 {} 失败：{error}", key_file.display()))?;
    let key = text.trim();
    if key.is_empty() {
        return Err(format!("主密钥文件 {} 是空的", key_file.display()));
    }
    Ok(key.to_string())
}

fn derive(master: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"svcd-secret-v1:");
    hasher.update(master.as_bytes());
    hasher.finalize().into()
}

pub fn seal(master: &str, plain: &str) -> Result<String, String> {
    let cipher = Aes256Gcm::new_from_slice(&derive(master))
        .map_err(|error| format!("主密钥不可用：{error}"))?;
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let sealed = cipher
        .encrypt(Nonce::from_slice(&nonce), plain.as_bytes())
        .map_err(|_| "加密失败".to_string())?;
    let mut bytes = nonce.to_vec();
    bytes.extend_from_slice(&sealed);
    Ok(format!(
        "{VERSION}{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

pub fn open(master: &str, stored: &str) -> Result<String, String> {
    let payload = stored
        .strip_prefix(VERSION)
        .ok_or_else(|| format!("值的格式不是本组件的（要 {VERSION}…）"))?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .map_err(|error| format!("base64 解不开：{error}"))?;
    if bytes.len() < 13 {
        return Err("密文太短".to_string());
    }
    let (nonce, ciphertext) = bytes.split_at(12);
    let cipher = Aes256Gcm::new_from_slice(&derive(master))
        .map_err(|error| format!("主密钥不可用：{error}"))?;
    let plain = cipher
        .decrypt(Nonce::from_slice(nonce), ciphertext)
        .map_err(|_| "解密失败：主密钥可能不对，或这一行被改过".to_string())?;
    String::from_utf8(plain).map_err(|_| "解密结果不是 UTF-8".to_string())
}

/// 把字符串里的 `${secret:组.项}` 全部换成明文。没有表达式时原样返回。
pub fn expand_str(text: &str, locator: &Locator) -> Result<String, String> {
    if !text.contains("${secret:") {
        return Ok(text.to_string());
    }
    let mut vault: Option<(String, Vault)> = None;
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${secret:") {
        out.push_str(&rest[..start]);
        let after = &rest[start + "${secret:".len()..];
        let end = after
            .find('}')
            .ok_or_else(|| format!("表达式没有闭合：{}", &rest[start..]))?;
        let reference = after[..end].trim();
        let (group, item) = reference
            .split_once('.')
            .ok_or_else(|| format!("表达式要写成 ${{secret:组.项}}：${{secret:{reference}}}"))?;
        if vault.is_none() {
            let master = read_master(&locator.key_file)?;
            vault = Some((master, Vault::load(&locator.vault)?));
        }
        let (master, store) = vault.as_ref().expect("loaded");
        out.push_str(&store.get(master, group.trim(), item.trim())?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// 把一份配置文本读成 JSON 并展开表达式。
///
/// 找不到 secret 组件 / 定位器时原样返回：调用方（如未注入 `SVCD_PLUGIN_DIR` 的
/// `configCheck`）只查形状，真正解析不了的地方由后续校验或运行期暴露。
pub fn expand_document(text: &str) -> Result<Value, String> {
    let mut value: Value =
        serde_json::from_str(text).map_err(|error| format!("invalid JSON: {error}"))?;
    if let Ok(locator) = Locator::discover() {
        expand_json(&mut value, &locator)?;
    }
    Ok(value)
}

/// 递归展开 JSON 里的每个字符串（对象键不动）。
pub fn expand_json(value: &mut Value, locator: &Locator) -> Result<(), String> {
    match value {
        Value::String(text) => {
            *text = expand_str(text, locator)?;
        }
        Value::Array(items) => {
            for item in items {
                expand_json(item, locator)?;
            }
        }
        Value::Object(map) => {
            for (_, item) in map.iter_mut() {
                expand_json(item, locator)?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "svcd-secret-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("dir");
        dir
    }

    #[test]
    fn secret_dir_resolves_core_from_plugin_and_core_layouts() {
        let base = temp_dir("locations");
        let secret = base.join("cores").join("secret");
        fs::create_dir_all(secret.join("data")).expect("secret data");
        fs::write(secret.join("data").join("locations.json"), "{}").expect("locations");
        let plugin_dir = base.join("plugins").join("agent");
        fs::create_dir_all(&plugin_dir).expect("plugin dir");
        assert_eq!(find_secret_dir(&plugin_dir), Some(secret.clone()));

        let core_dir = base.join("cores").join("openai");
        fs::create_dir_all(&core_dir).expect("core dir");
        assert_eq!(find_secret_dir(&core_dir), Some(secret));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn secret_dir_keeps_legacy_plugin_location() {
        let base = temp_dir("legacy");
        let legacy = base.join("plugins").join("secret");
        fs::create_dir_all(legacy.join("data")).expect("legacy data");
        fs::write(legacy.join("data").join("master.key"), "key").expect("master");
        let plugin_dir = base.join("plugins").join("web-search");
        fs::create_dir_all(&plugin_dir).expect("plugin dir");
        assert_eq!(find_secret_dir(&plugin_dir), Some(legacy));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn seal_and_open_round_trip() {
        let sealed = seal("master", "sk-123").expect("seal");
        assert!(sealed.starts_with("v1:"));
        assert_eq!(open("master", &sealed).expect("open"), "sk-123");
        assert!(open("other", &sealed).unwrap_err().contains("解密失败"));
    }

    #[test]
    fn a_vault_round_trips_and_expands_expressions() {
        let dir = temp_dir("vault");
        let vault_path = dir.join("secrets.env");
        let key_path = dir.join("master.key");
        let master = load_or_create_master(&key_path).expect("key");
        let mut vault = Vault::load(&vault_path).expect("load");
        vault
            .put_group(
                &master,
                "ds",
                Some("DeepSeek"),
                &[
                    ("key".to_string(), "sk-secret".to_string()),
                    ("url".to_string(), "https://api.example/v1".to_string()),
                ],
                true,
            )
            .expect("put");
        vault.save().expect("save");

        let locator = Locator {
            vault: vault_path.clone(),
            key_file: key_path.clone(),
        };
        assert_eq!(
            expand_str("${secret:ds.key}", &locator).expect("expand"),
            "sk-secret"
        );
        assert_eq!(
            expand_str("Bearer ${secret:ds.key} @ ${secret:ds.url}", &locator).expect("expand"),
            "Bearer sk-secret @ https://api.example/v1"
        );
        let error = expand_str("${secret:ds.nope}", &locator).expect_err("missing");
        assert!(error.contains("没有 ds.nope"), "{error}");
        let error = expand_str("${secret:ds}", &locator).expect_err("no dot");
        assert!(error.contains("组.项"), "{error}");

        let mut value = serde_json::json!({
            "api_key": "${secret:ds.key}",
            "headers": {"Authorization": "Bearer ${secret:ds.key}"},
            "count": 3
        });
        expand_json(&mut value, &locator).expect("json");
        assert_eq!(value["api_key"], "sk-secret");
        assert_eq!(value["headers"]["Authorization"], "Bearer sk-secret");
        assert_eq!(value["count"], 3);
    }

    #[test]
    fn a_missing_key_file_fails_loudly() {
        let dir = temp_dir("missing");
        let error = read_master(&dir.join("nope.key")).expect_err("missing");
        assert!(error.contains("读取主密钥"), "{error}");
    }

    #[test]
    fn retain_drops_what_the_config_page_removed() {
        let dir = temp_dir("retain");
        let master = "m";
        let mut vault = Vault::load(&dir.join("v.env")).expect("load");
        vault
            .put_group(
                master,
                "ds",
                None,
                &[
                    ("a".to_string(), "1".to_string()),
                    ("b".to_string(), "2".to_string()),
                ],
                true,
            )
            .expect("put");
        vault
            .put_group(
                master,
                "gone",
                None,
                &[("x".to_string(), "9".to_string())],
                true,
            )
            .expect("put");
        vault.retain(&[("ds".to_string(), vec!["a".to_string()])]);
        assert_eq!(vault.group_ids(), vec!["ds"]);
        assert_eq!(vault.item_names("ds"), Some(vec!["a"]));
    }
}
