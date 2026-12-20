//! 扩展类型注册表。
//!
//! 新增一种扩展类型 = 新增一个 [`ExtensionKindSpec`] 模块并在
//! [`ExtensionKindRegistry::builtin`] 里注册；注册表和设置页本身不认识具体类型。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtensionKindSpec {
    pub id: String,
    pub label: String,
    pub description: String,
    pub permissions: Vec<String>,
}

impl ExtensionKindSpec {
    fn new(id: &str, label: &str, description: &str, permissions: &[&str]) -> ExtensionKindSpec {
        ExtensionKindSpec {
            id: id.to_string(),
            label: label.to_string(),
            description: description.to_string(),
            permissions: permissions.iter().map(|value| value.to_string()).collect(),
        }
    }

    pub fn allows_permission(&self, permission: &str) -> bool {
        self.permissions.iter().any(|value| value == permission)
    }

    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "label": self.label,
            "description": self.description,
            "permissions": self.permissions,
        })
    }
}

pub struct ExtensionKindRegistry {
    kinds: BTreeMap<String, ExtensionKindSpec>,
}

impl ExtensionKindRegistry {
    /// panel / content / interactive 作为独立类型模块登记。
    pub fn builtin() -> Self {
        let mut registry = ExtensionKindRegistry {
            kinds: BTreeMap::new(),
        };
        for spec in [
            ExtensionKindSpec::new(
                "content",
                "内容渲染",
                "按内容单元匹配并渲染回复中的富内容，例如流程图与公式。",
                &[],
            ),
            ExtensionKindSpec::new(
                "panel",
                "面板",
                "在 Agent 中以独立 iframe 挂载来源插件的页面。",
                &[
                    "context.read",
                    "composer.insert",
                    "file.open",
                    "file.reveal",
                ],
            ),
            ExtensionKindSpec::new(
                "interactive",
                "交互",
                "在回复中渲染可提交的结构化交互，例如单选/多选提问。",
                &[],
            ),
        ] {
            registry
                .register(spec)
                .expect("built-in extension kinds are unique");
        }
        registry
    }

    pub fn register(&mut self, spec: ExtensionKindSpec) -> Result<(), String> {
        if spec.id.trim().is_empty()
            || !spec.id.chars().all(|character| {
                character.is_ascii_lowercase()
                    || character.is_ascii_digit()
                    || character == '_'
                    || character == '-'
            })
        {
            return Err(format!("扩展类型 id 非法：{}", spec.id));
        }
        if self.kinds.contains_key(&spec.id) {
            return Err(format!("扩展类型重复注册：{}", spec.id));
        }
        self.kinds.insert(spec.id.clone(), spec);
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<&ExtensionKindSpec> {
        self.kinds.get(id)
    }

    pub fn list_json(&self) -> Vec<Value> {
        self.kinds
            .values()
            .map(ExtensionKindSpec::to_json)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_kinds_cover_the_three_contracts_and_reject_duplicates() {
        let mut registry = ExtensionKindRegistry::builtin();
        assert!(registry.get("content").is_some());
        assert!(registry.get("panel").is_some());
        assert!(registry.get("interactive").is_some());
        assert!(registry
            .get("panel")
            .expect("panel")
            .allows_permission("composer.insert"));
        assert!(!registry
            .get("content")
            .expect("content")
            .allows_permission("file.open"));
        let error = registry
            .register(ExtensionKindSpec::new("panel", "重复", "", &[]))
            .expect_err("duplicate");
        assert!(error.contains("重复注册"), "{error}");
    }
}
