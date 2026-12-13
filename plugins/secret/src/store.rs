//! 秘钥文件：一行一组配置项，值用 AES-256-GCM 加密。
//!
//! ```text
//! # 注释行忽略
//! ds.desc=v1:<base64>
//! ds.key=v1:<base64>
//! ds.url=v1:<base64>
//! intern.key=v1:<base64>
//! intern.url=v1:<base64>
//! ```
//!
//! 点号前面是**组 id**，后面是**配置项名**：`secret.get("ds")` 返回 `key`、`url` 两项。
//! 一组的描述存在 `ds.desc` 里（同样加密），取的时候单独拿出来，不和配置项混在一起。

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use aes_gcm::aead::{rand_core::RngCore, Aead, OsRng};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use base64::Engine as _;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

/// 组描述用的保留项名。
pub const DESC: &str = "desc";
/// 这些名字留给 `get` 的返回结构，配置项不能叫它们。
pub const RESERVED: &[&str] = &["id", DESC, "description"];
const VERSION: &str = "v1:";

pub struct Store {
    path: PathBuf,
    /// 组 → 项名 → 密文
    groups: BTreeMap<String, BTreeMap<String, String>>,
}

/// `get` 解开之后的一组配置。
pub struct Resolved {
    pub description: Option<String>,
    pub items: BTreeMap<String, String>,
}

impl Store {
    pub fn load(path: &Path) -> Result<Store, String> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(format!("读取 {} 失败：{error}", path.display())),
        };
        let groups = parse(&text).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(Store {
            path: path.to_path_buf(),
            groups,
        })
    }

    /// 原子写：先写 `.tmp` 再改名；Unix 下权限 0600。
    pub fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("创建 {} 失败：{error}", parent.display()))?;
        }
        let tmp = self.path.with_extension("env.tmp");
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
            file.write_all(self.render().as_bytes())
                .map_err(|error| format!("写入 {} 失败：{error}", tmp.display()))?;
            file.sync_all()
                .map_err(|error| format!("刷新 {} 失败：{error}", tmp.display()))?;
        }
        fs::rename(&tmp, &self.path)
            .map_err(|error| format!("替换 {} 失败：{error}", self.path.display()))
    }

    pub fn render(&self) -> String {
        let mut out = String::from(
            "# svcd secret store v1：值都是 AES-256-GCM 加密的，手改会让那一行失效；\n\
             # 用 secret.set 写，一行一个 <组>.<项>=v1:<base64>。\n",
        );
        for (group, items) in &self.groups {
            for (item, sealed) in items {
                out.push_str(&format!("{group}.{item}={sealed}\n"));
            }
        }
        out
    }

    pub fn group_ids(&self) -> Vec<&str> {
        self.groups.keys().map(String::as_str).collect()
    }

    /// 项名列表；`desc` 是组描述的内部项，不对外算一项。
    pub fn item_names(&self, id: &str) -> Option<Vec<&str>> {
        self.groups.get(id).map(|items| {
            items
                .keys()
                .filter(|name| name.as_str() != DESC)
                .map(String::as_str)
                .collect()
        })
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

    /// 解开一组的全部配置项（`desc` 单独取成 `description`）。
    pub fn reveal(&self, master: &str, id: &str) -> Result<Resolved, String> {
        let items = self
            .groups
            .get(id)
            .ok_or_else(|| format!("没有 id 为 {id:?} 的秘钥组；已有：{}", self.describe_ids()))?;
        let mut resolved = BTreeMap::new();
        for (name, sealed) in items {
            if name == DESC {
                continue;
            }
            let value = open(master, sealed)
                .map_err(|error| format!("组 {id:?} 的 {name} 解密失败：{error}"))?;
            resolved.insert(name.clone(), value);
        }
        Ok(Resolved {
            description: self.description(master, id)?,
            items: resolved,
        })
    }

    /// 写入/合并一组。返回这组现在有多少项（不含 desc）。
    pub fn set(
        &mut self,
        master: &str,
        id: &str,
        description: Option<&str>,
        items: &Map<String, Value>,
        replace: bool,
    ) -> Result<usize, String> {
        let mut sealed = if replace {
            BTreeMap::new()
        } else {
            self.groups.get(id).cloned().unwrap_or_default()
        };
        if let Some(description) = description {
            if description.is_empty() {
                sealed.remove(DESC);
            } else {
                sealed.insert(DESC.to_string(), seal(master, description)?);
            }
        }
        for (name, value) in items {
            let name = name.trim();
            if !valid_item(name) {
                return Err(format!(
                    "配置项名 {name:?} 只能用字母、数字、_ 和 .，最长 64"
                ));
            }
            if RESERVED.contains(&name) {
                return Err(format!(
                    "配置项名 {name:?} 是保留字：{}",
                    RESERVED.join(", ")
                ));
            }
            let value = value
                .as_str()
                .ok_or_else(|| format!("{id}.{name} 的值必须是字符串"))?;
            sealed.insert(name.to_string(), seal(master, value)?);
        }
        let count = sealed.keys().filter(|name| *name != DESC).count();
        if sealed.is_empty() {
            self.groups.remove(id);
        } else {
            self.groups.insert(id.to_string(), sealed);
        }
        let _ = count;
        Ok(count)
    }

    /// 删掉一组，返回删了多少项。
    pub fn remove(&mut self, id: &str) -> usize {
        self.groups.remove(id).map(|items| items.len()).unwrap_or(0)
    }

    fn describe_ids(&self) -> String {
        let ids: Vec<&str> = self.group_ids();
        if ids.is_empty() {
            "(空)".to_string()
        } else {
            ids.join(", ")
        }
    }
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
                "第 {number} 行不是本插件写的格式（值要 {VERSION}…）"
            ));
        }
        groups
            .entry(group.to_string())
            .or_default()
            .insert(item.to_string(), value.to_string());
    }
    Ok(groups)
}

fn valid_group(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn valid_item(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
}

/// 主密钥 → 32 字节 AES 密钥。域分离字符串写死，改版本要换前缀。
fn derive(master: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"svcd-secret-v1:");
    hasher.update(master.as_bytes());
    hasher.finalize().into()
}

/// `明文 → v1:<base64(nonce||ciphertext||tag)>`。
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

/// 密文 → 明文。主密钥不对时 GCM 校验失败，这里报「可能不对」而不是返回垃圾。
pub fn open(master: &str, stored: &str) -> Result<String, String> {
    let payload = stored
        .strip_prefix(VERSION)
        .ok_or_else(|| format!("值的格式不是本插件的（要 {VERSION}…）"))?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "secret-store-{tag}-{}-{}.env",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ))
    }

    #[test]
    fn seal_and_open_round_trip() {
        let sealed = seal("master", "sk-123").expect("seal");
        assert!(sealed.starts_with("v1:"), "{sealed}");
        assert_ne!(sealed, "v1:sk-123");
        assert_eq!(open("master", &sealed).expect("open"), "sk-123");
    }

    #[test]
    fn a_wrong_master_key_fails_loudly() {
        let sealed = seal("master", "sk-123").expect("seal");
        let error = open("other", &sealed).expect_err("wrong key");
        assert!(error.contains("解密失败"), "{error}");
    }

    #[test]
    fn the_same_value_encrypts_differently() {
        let a = seal("master", "same").expect("a");
        let b = seal("master", "same").expect("b");
        assert_ne!(a, b, "nonce 每次都要新");
    }

    #[test]
    fn a_group_round_trips_through_the_file() {
        let path = temp_path("roundtrip");
        let mut store = Store::load(&path).expect("load");
        let items = json!({"key": "sk-abc", "url": "https://api.example/v1"});
        let count = store
            .set(
                "master",
                "ds",
                Some("DeepSeek 官方"),
                items.as_object().expect("object"),
                false,
            )
            .expect("set");
        assert_eq!(count, 2);
        store.save().expect("save");

        let text = fs::read_to_string(&path).expect("read");
        assert!(text.contains("ds.key=v1:"), "{text}");
        assert!(!text.contains("sk-abc"), "明文不能落盘：{text}");

        let reloaded = Store::load(&path).expect("reload");
        let resolved = reloaded.reveal("master", "ds").expect("reveal");
        assert_eq!(
            resolved.items.get("key").map(String::as_str),
            Some("sk-abc")
        );
        assert_eq!(
            resolved.items.get("url").map(String::as_str),
            Some("https://api.example/v1")
        );
        assert_eq!(resolved.description.as_deref(), Some("DeepSeek 官方"));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn merge_and_replace_differ() {
        let mut store = Store::load(&temp_path("merge")).expect("load");
        store
            .set(
                "m",
                "g",
                None,
                json!({"a": "1", "b": "2"}).as_object().unwrap(),
                false,
            )
            .expect("first");
        store
            .set(
                "m",
                "g",
                None,
                json!({"a": "9"}).as_object().unwrap(),
                false,
            )
            .expect("merge");
        let resolved = store.reveal("m", "g").expect("reveal");
        assert_eq!(resolved.items.get("a").map(String::as_str), Some("9"));
        assert_eq!(resolved.items.get("b").map(String::as_str), Some("2"));

        store
            .set("m", "g", None, json!({"c": "3"}).as_object().unwrap(), true)
            .expect("replace");
        let resolved = store.reveal("m", "g").expect("reveal");
        assert_eq!(resolved.items.len(), 1);
        assert_eq!(resolved.items.get("c").map(String::as_str), Some("3"));
    }

    #[test]
    fn reserved_and_bad_names_are_rejected() {
        let mut store = Store::load(&temp_path("names")).expect("load");
        for name in ["id", "desc", "description", "bad name", ""] {
            let items = json!({ name: "x" });
            let error = store
                .set("m", "g", None, items.as_object().unwrap(), false)
                .expect_err("name");
            assert!(error.contains("配置项名"), "{name}: {error}");
        }
    }

    #[test]
    fn a_hand_edited_line_is_refused() {
        let error = parse("ds.key=plaintext\n").expect_err("plain");
        assert!(error.contains("不是本插件写的格式"), "{error}");
        let error = parse("ds.key\n").expect_err("no equals");
        assert!(error.contains("缺少 '='"), "{error}");
        let error = parse("nokey=v1:abc\n").expect_err("no dot");
        assert!(error.contains("<组>.<项>"), "{error}");
    }

    #[test]
    fn comments_and_blank_lines_are_ignored() {
        let groups = parse("# 注释\n\nds.key=v1:abc\n").expect("parse");
        assert_eq!(groups["ds"]["key"], "v1:abc");
    }

    #[test]
    fn removing_a_group() {
        let mut store = Store::load(&temp_path("remove")).expect("load");
        store
            .set(
                "m",
                "g",
                None,
                json!({"a": "1", "b": "2"}).as_object().unwrap(),
                false,
            )
            .expect("set");
        assert_eq!(store.remove("g"), 2);
        assert_eq!(store.remove("g"), 0);
        assert!(store.group_ids().is_empty());
    }
}
