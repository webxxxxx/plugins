//! Prompt 资源解析、pin 快照与模板变量渲染（ADR-0187 §6）。

use super::state::PromptRef;
use crate::plugin::*;

pub(crate) const MAX_PROMPT_NAME_CHARS: usize = 128;

#[derive(Clone, Debug)]
pub(crate) struct PromptError {
    pub class: &'static str,
    pub detail: String,
}

impl PromptError {
    fn new(class: &'static str, detail: impl Into<String>) -> Self {
        Self {
            class,
            detail: detail.into(),
        }
    }
}

impl AgentPlugin {
    pub(crate) fn prompts_root(&self) -> PathBuf {
        self.prompts_root
            .lock()
            .expect("prompts root lock poisoned")
            .clone()
    }

    pub(crate) fn plugin_version(&self) -> String {
        self.plugin_version
            .lock()
            .expect("plugin version lock poisoned")
            .clone()
    }

    /// 测试/本地运行覆盖 prompt 根目录；生产默认从 `<version>/payload/bin/agent` 推导。
    #[cfg(test)]
    pub(crate) fn set_prompts_root(&self, root: PathBuf) {
        *self
            .prompts_root
            .lock()
            .expect("prompts root lock poisoned") = root;
    }

    #[cfg(test)]
    pub(crate) fn set_plugin_version_for_test(&self, version: &str) {
        *self
            .plugin_version
            .lock()
            .expect("plugin version lock poisoned") = version.to_string();
    }
}

fn valid_name_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.')
}

pub(crate) fn valid_id(raw: &str) -> bool {
    let mut chars = raw.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    raw.len() <= 64
        && (first.is_ascii_lowercase() || first.is_ascii_digit())
        && chars.all(|character| {
            character.is_ascii_lowercase()
                || character.is_ascii_digit()
                || character == '_'
                || character == '-'
        })
}

fn valid_version(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '+' | '-')
        })
}

fn valid_sha(raw: &str) -> bool {
    raw.len() == 64 && raw.chars().all(|character| character.is_ascii_hexdigit())
}

/// prompt 文件名 stem：去掉可选的 `.md`，只允许 ASCII 字母数字与 `_`/`-`/`.`，不含路径分隔符。
pub(crate) fn normalize_prompt_name(raw: &str) -> Result<String, PromptError> {
    let trimmed = raw.trim();
    let stem = trimmed.strip_suffix(".md").unwrap_or(trimmed);
    if stem.is_empty()
        || stem.chars().count() > MAX_PROMPT_NAME_CHARS
        || stem.starts_with('.')
        || stem.contains("..")
        || !stem.chars().all(valid_name_char)
    {
        return Err(PromptError::new(
            "prompt_invalid_ref",
            format!("prompt 文件名不合法：{raw:?}（只允许字母数字与 _ - .，且不能含路径）"),
        ));
    }
    Ok(stem.to_string())
}

fn prompt_file_path(root: &Path, name: &str) -> PathBuf {
    root.join(format!("{name}.md"))
}

fn snapshot_path(data_dir: &Path, reference: &PromptRef) -> PathBuf {
    data_dir
        .join("prompts")
        .join(&reference.plugin)
        .join(&reference.name)
        .join(&reference.version)
        .join(format!("{}.md", reference.sha256))
}

fn validate_ref(reference: &PromptRef) -> Result<String, PromptError> {
    if !valid_id(&reference.plugin) {
        return Err(PromptError::new(
            "prompt_invalid_ref",
            format!("prompt.plugin 不合法：{:?}", reference.plugin),
        ));
    }
    if !valid_version(&reference.version) {
        return Err(PromptError::new(
            "prompt_invalid_ref",
            format!("prompt.version 不合法：{:?}", reference.version),
        ));
    }
    if !valid_sha(&reference.sha256) {
        return Err(PromptError::new(
            "prompt_invalid_ref",
            format!("prompt.sha256 必须是 64 位 hex：{:?}", reference.sha256),
        ));
    }
    normalize_prompt_name(&reference.name)
}

/// 解析 `worker_context`/输入里的 prompt 引用；缺字段/格式不对都明确失败。
pub(crate) fn parse_prompt_ref(value: &Value) -> Result<PromptRef, PromptError> {
    let object = value
        .as_object()
        .ok_or_else(|| PromptError::new("prompt_missing", "prompt 引用必须是对象"))?;
    let field = |key: &str| -> Result<String, PromptError> {
        object
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
            .ok_or_else(|| {
                PromptError::new(
                    "prompt_missing",
                    format!("prompt.{key} 缺失；WorkUnit 必须固定 prompt 引用"),
                )
            })
    };
    let mut reference = PromptRef {
        plugin: field("plugin")?,
        name: field("name")?,
        version: field("version")?,
        sha256: field("sha256")?,
    };
    reference.name = validate_ref(&reference)?;
    reference.sha256 = reference.sha256.to_ascii_lowercase();
    Ok(reference)
}

fn write_snapshot(data_dir: &Path, reference: &PromptRef, content: &str) -> Result<(), PromptError> {
    let path = snapshot_path(data_dir, reference);
    let parent = path
        .parent()
        .ok_or_else(|| PromptError::new("prompt_snapshot_failed", "prompt 快照路径无效"))?;
    std::fs::create_dir_all(parent)
        .map_err(|error| PromptError::new("prompt_snapshot_failed", format!("创建 prompt 快照目录失败：{error}")))?;
    write_text_atomic(&path, content)
        .map_err(|error| PromptError::new("prompt_snapshot_failed", format!("写入 prompt 快照失败：{error}")))
}

fn read_snapshot(
    data_dir: &Path,
    reference: &PromptRef,
) -> Result<Option<String>, PromptError> {
    let path = snapshot_path(data_dir, reference);
    match std::fs::read_to_string(&path) {
        Ok(content) => {
            let actual = agent_core::sha256_hex(content.as_bytes());
            if actual != reference.sha256.to_ascii_lowercase() {
                return Err(PromptError::new(
                    "prompt_hash_mismatch",
                    format!(
                        "prompt 快照内容哈希不符：{}（期望 {}，实际 {}）",
                        path.display(),
                        reference.sha256,
                        actual
                    ),
                ));
            }
            Ok(Some(content))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(PromptError::new(
            "prompt_snapshot_failed",
            format!("读取 prompt 快照失败 {}：{error}", path.display()),
        )),
    }
}

fn read_current(
    plugin: &AgentPlugin,
    plugin_id: &str,
    name: &str,
) -> Result<Option<(String, String, String)>, PromptError> {
    let root = plugin.prompts_root();
    let path = prompt_file_path(&root, name);
    match std::fs::read_to_string(&path) {
        Ok(content) => {
            let version = plugin.plugin_version();
            let sha256 = agent_core::sha256_hex(content.as_bytes());
            Ok(Some((content, version, sha256)))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(PromptError::new(
            "prompt_missing",
            format!(
                "读取插件 {plugin_id} 的 prompt 失败 {}：{error}",
                path.display()
            ),
        )),
    }
}

/// 解析当前 SPK 的 prompt 并写 pin 快照，返回固定引用（WorkUnit 创建时使用）。
pub(crate) fn resolve_current_prompt(
    plugin: &AgentPlugin,
    plugin_id: &str,
    raw_name: &str,
) -> Result<(PromptRef, String), PromptError> {
    let current_plugin = crate::config::ID;
    if plugin_id != current_plugin {
        return Err(PromptError::new(
            "prompt_plugin_forbidden",
            format!(
                "prompt 插件 {plugin_id:?} 不是当前插件 {current_plugin:?}；跨插件 prompt 读取未开放"
            ),
        ));
    }
    let name = normalize_prompt_name(raw_name)?;
    let Some((content, version, sha256)) = read_current(plugin, plugin_id, &name)? else {
        return Err(PromptError::new(
            "prompt_missing",
            format!("插件 {plugin_id} 缺少 prompt 资源：{name}.md"),
        ));
    };
    let reference = PromptRef {
        plugin: plugin_id.to_string(),
        name,
        version,
        sha256,
    };
    write_snapshot(&plugin.data_dir, &reference, &content)?;
    Ok((reference, content))
}

/// 按 WorkUnit 固定的引用解析 prompt：pin 快照优先；当前 SPK 必须版本与哈希同时匹配。
pub(crate) fn resolve_pinned_prompt(
    plugin: &AgentPlugin,
    reference: &PromptRef,
) -> Result<String, PromptError> {
    let current_plugin = crate::config::ID;
    if reference.plugin != current_plugin {
        return Err(PromptError::new(
            "prompt_plugin_forbidden",
            format!(
                "prompt 插件 {:?} 不是当前插件 {current_plugin:?}；跨插件 prompt 读取未开放",
                reference.plugin
            ),
        ));
    }
    let name = validate_ref(reference)?;
    let normalized = PromptRef {
        plugin: reference.plugin.clone(),
        name: name.clone(),
        version: reference.version.clone(),
        sha256: reference.sha256.to_ascii_lowercase(),
    };
    if let Some(content) = read_snapshot(&plugin.data_dir, &normalized)? {
        return Ok(content);
    }
    let Some((content, version, sha256)) = read_current(plugin, &reference.plugin, &name)? else {
        return Err(PromptError::new(
            "prompt_missing",
            format!(
                "prompt 资源 {} 缺失（固定版本 {} / 哈希 {}），且无 pin 快照",
                name, reference.version, reference.sha256
            ),
        ));
    };
    if version != normalized.version {
        return Err(PromptError::new(
            "prompt_version_mismatch",
            format!(
                "prompt {name} 固定版本 {} 与当前插件版本 {version} 不符，且无 pin 快照；不静默回退",
                normalized.version
            ),
        ));
    }
    if sha256 != normalized.sha256 {
        return Err(PromptError::new(
            "prompt_hash_mismatch",
            format!(
                "prompt {name} 固定哈希 {} 与当前文件哈希 {sha256} 不符，且无 pin 快照；不静默回退",
                normalized.sha256
            ),
        ));
    }
    write_snapshot(&plugin.data_dir, &normalized, &content)?;
    Ok(content)
}

fn lookup_var<'a>(vars: &'a Value, path: &str) -> Option<&'a Value> {
    if let Some(value) = vars.get(path) {
        return Some(value);
    }
    let mut current = vars;
    for part in path.split('.') {
        current = current.get(part)?;
    }
    Some(current)
}

/// 仅支持 `{{name}}` / `{{a.b}}` 变量；缺失变量明确失败，其他模板语法不解释。
pub(crate) fn render_prompt(template: &str, vars: &Value) -> Result<String, PromptError> {
    let mut output = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        output.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            output.push_str(&rest[start..]);
            return Ok(output);
        };
        let inner = after[..end].trim();
        let valid_var = !inner.is_empty()
            && inner
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.'));
        if !valid_var {
            output.push_str(&rest[start..start + 2 + end + 2]);
            rest = &after[end + 2..];
            continue;
        }
        let Some(value) = lookup_var(vars, inner) else {
            return Err(PromptError::new(
                "prompt_variable_missing",
                format!("prompt 变量 {inner:?} 缺失于 input.vars"),
            ));
        };
        match value {
            Value::String(text) => output.push_str(text),
            other => output.push_str(&other.to_string()),
        }
        rest = &after[end + 2..];
    }
    output.push_str(rest);
    Ok(output)
}

impl AgentPlugin {
    /// `prompt_resolve` 能力：解析当前 SPK prompt 并固定版本/hash（会写 pin 快照）。
    pub(crate) fn prompt_resolve_capability(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "name" | "plugin") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "name must be a non-empty string".to_string())?;
        let plugin_id = match object.get("plugin") {
            None | Some(Value::Null) => crate::config::ID.to_string(),
            Some(Value::String(value)) if !value.trim().is_empty() => value.trim().to_string(),
            Some(_) => return Err("plugin must be a non-empty string".to_string()),
        };
        let (reference, _content) =
            resolve_current_prompt(self, &plugin_id, name).map_err(|error| error.detail)?;
        Ok(json!({
            "ok": true,
            "prompt": reference,
        })
        .to_string())
    }
}
