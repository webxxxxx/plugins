//! 扩展目录：内置清单 + 宿主插件目录接口返回的外部声明。
//!
//! 目录只缓存归一后的记录，不直接做网络/磁盘查询；刷新由运行时在启动、
//! 手动刷新或宿主状态变化时调用 [`ExtensionCatalog::replace_external`]。

use std::collections::BTreeMap;

use serde_json::Value;

use super::descriptor::{
    parse_builtin_manifest, parse_host_extensions, ExtensionRecord, EMBEDDED_MANIFEST,
};

/// 宿主 `svcd.services` 投影里一条声明了扩展的插件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostPluginExtensions {
    pub id: String,
    pub version: String,
    pub enabled: bool,
    pub extensions: Value,
}

#[derive(Clone, Debug)]
pub struct ExtensionCatalog {
    builtins: Vec<ExtensionRecord>,
    external: Vec<ExtensionRecord>,
    warnings: Vec<String>,
}

impl ExtensionCatalog {
    /// 读取编译进二进制的内置扩展清单。
    pub fn load_builtin() -> Result<Self, String> {
        Self::from_builtins_json(EMBEDDED_MANIFEST.as_bytes())
    }

    /// 从任意内置清单字节构造（测试可注入不同内置扩展）。
    pub fn from_builtins_json(bytes: &[u8]) -> Result<Self, String> {
        let mut builtins = parse_builtin_manifest(bytes)?;
        builtins.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(ExtensionCatalog {
            builtins,
            external: Vec::new(),
            warnings: Vec::new(),
        })
    }

    /// 用宿主列表替换外部声明缓存；返回目录是否发生变化。
    pub fn replace_external(&mut self, mut plugins: Vec<HostPluginExtensions>) -> bool {
        plugins.sort_by(|left, right| left.id.cmp(&right.id));
        plugins.dedup_by(|left, right| left.id == right.id);
        let mut warnings = Vec::new();
        // 扩展短 id 全局唯一：内置扩展优先，其次按插件 id 排序先到先得。
        // 避免克隆 Agent 的插件（如 agent-test）重复声明同一组扩展，在设置页出现重复卡片。
        let mut seen: BTreeMap<String, String> = self
            .builtins
            .iter()
            .map(|record| (record.extension_id.clone(), record.plugin_id.clone()))
            .collect();
        let mut by_id: BTreeMap<String, ExtensionRecord> = BTreeMap::new();
        for plugin in plugins {
            if plugin.id == "agent" || plugin.id == "agent-test" {
                // 生产 Agent 和 Agent Test 的扩展分别来自各自的内置清单，不读取宿主自我声明。
                continue;
            }
            match parse_host_extensions(
                &plugin.id,
                &plugin.version,
                plugin.enabled,
                &plugin.extensions,
            ) {
                Ok(records) => {
                    for record in records {
                        if let Some(existing) = seen.get(&record.extension_id) {
                            warnings.push(format!(
                                "扩展 id 冲突：{}（已有来源 {}，忽略来源 {}）",
                                record.id, existing, record.plugin_id
                            ));
                            continue;
                        }
                        seen.insert(record.extension_id.clone(), record.plugin_id.clone());
                        by_id.insert(record.id.clone(), record);
                    }
                }
                Err(error) => {
                    warnings.push(format!("读取插件 {} 的扩展声明失败：{error}", plugin.id));
                }
            }
        }
        let external: Vec<ExtensionRecord> = by_id.into_values().collect();
        let changed = external != self.external;
        self.external = external;
        self.warnings = warnings;
        changed
    }

    pub fn records(&self) -> impl Iterator<Item = &ExtensionRecord> {
        self.builtins.iter().chain(self.external.iter())
    }

    pub fn contains(&self, id: &str) -> bool {
        self.records().any(|record| record.id == id)
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }
}

/// 从 `svcd.services`（或 `/api/v1/services`）的投影里提取扩展声明。
///
/// 只读取 `services` / `cores` / `packages` 中真正带 `agentExtensions` 的插件行，
/// 非扩展插件与 core 包直接跳过。
pub fn host_plugins_from_services(value: &Value) -> Vec<HostPluginExtensions> {
    let mut plugins: Vec<HostPluginExtensions> = Vec::new();
    for group in ["services", "cores", "packages"] {
        let Some(items) = value.get(group).and_then(Value::as_array) else {
            continue;
        };
        for item in items {
            let summary = item.get("summary").unwrap_or(item);
            let Some(id) = summary.get("id").and_then(Value::as_str) else {
                continue;
            };
            if id == "agent" || id == "agent-test" {
                continue;
            }
            if summary
                .get("kind")
                .and_then(Value::as_str)
                .is_some_and(|kind| kind == "core")
            {
                continue;
            }
            let Some(extensions) = summary.get("agentExtensions") else {
                continue;
            };
            let count = extensions.get("count").and_then(Value::as_u64).unwrap_or(0);
            let has_items = extensions
                .get("extensions")
                .and_then(Value::as_array)
                .is_some_and(|items| !items.is_empty());
            if count == 0 || !has_items {
                continue;
            }
            plugins.push(HostPluginExtensions {
                id: id.to_string(),
                version: summary
                    .get("version")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                enabled: summary
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                extensions: extensions.clone(),
            });
        }
    }
    plugins
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extensions::descriptor::SourceKind;
    use serde_json::json;

    const BUILTIN: &[u8] = br#"{
      "protocol": 1,
      "extensions": [
        {"id":"builtin-a","type":"content","entry":"extensions/a.js","model":{"syntax":[{"language":"a","description":"a sample"}]}}
      ]
    }"#;

    #[test]
    fn builtin_and_external_share_the_same_record_shape() {
        let mut catalog = ExtensionCatalog::from_builtins_json(BUILTIN).expect("builtin");
        let changed = catalog.replace_external(vec![HostPluginExtensions {
            id: "deck".into(),
            version: "0.2.0".into(),
            enabled: true,
            extensions: json!({
                "protocol": 1,
                "count": 1,
                "types": ["panel"],
                "permissions": ["context.read"],
                "extensions": [{
                    "id": "board",
                    "qualifiedId": "deck/board",
                    "title": "任务板",
                    "type": "panel",
                    "entry": "index.html",
                    "permissions": ["context.read"]
                }]
            }),
        }]);
        assert!(changed);
        let records: Vec<_> = catalog.records().collect();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].id, "agent/builtin-a");
        assert_eq!(records[0].source.kind, SourceKind::Builtin);
        assert_eq!(
            records[0].source.version.as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(records[1].id, "deck/board");
        assert_eq!(records[1].source.kind, SourceKind::Plugin);
        assert_eq!(records[1].source.enabled, Some(true));
        // 相同外部声明再次刷新不应制造无意义变化。
        let same = catalog.replace_external(vec![HostPluginExtensions {
            id: "deck".into(),
            version: "0.2.0".into(),
            enabled: true,
            extensions: json!({
                "protocol": 1,
                "count": 1,
                "types": ["panel"],
                "permissions": ["context.read"],
                "extensions": [{
                    "id": "board",
                    "qualifiedId": "deck/board",
                    "title": "任务板",
                    "type": "panel",
                    "entry": "index.html",
                    "permissions": ["context.read"]
                }]
            }),
        }]);
        assert!(!same);
    }

    #[test]
    fn duplicate_extension_ids_in_one_plugin_are_ignored_with_a_warning() {
        let mut catalog = ExtensionCatalog::from_builtins_json(BUILTIN).expect("builtin");
        catalog.replace_external(vec![HostPluginExtensions {
            id: "deck".into(),
            version: "0.2.0".into(),
            enabled: true,
            extensions: json!({
                "protocol": 1,
                "count": 2,
                "extensions": [
                    {"id": "dup", "type": "panel", "entry": "a.html"},
                    {"id": "dup", "type": "panel", "entry": "b.html"}
                ]
            }),
        }]);
        let records: Vec<_> = catalog
            .records()
            .filter(|record| record.plugin_id == "deck")
            .collect();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].entry, "a.html");
        assert!(catalog
            .warnings()
            .iter()
            .any(|warning| warning.contains("扩展 id 冲突")));
    }

    #[test]
    fn external_extension_conflicting_with_builtin_is_ignored_with_a_warning() {
        let mut catalog = ExtensionCatalog::from_builtins_json(BUILTIN).expect("builtin");
        catalog.replace_external(vec![HostPluginExtensions {
            id: "clone".into(),
            version: "0.1.0".into(),
            enabled: true,
            extensions: json!({
                "protocol": 1,
                "count": 2,
                "extensions": [
                    {"id": "builtin-a", "type": "content", "entry": "a.js"},
                    {"id": "extra", "type": "content", "entry": "b.js"}
                ]
            }),
        }]);
        let records: Vec<_> = catalog.records().collect();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].id, "agent/builtin-a");
        assert_eq!(records[1].id, "clone/extra");
        assert!(catalog
            .warnings()
            .iter()
            .any(|warning| warning.contains("扩展 id 冲突")
                && warning.contains("clone/builtin-a")));
    }

    #[test]
    fn agent_test_declarations_are_ignored() {
        let mut catalog = ExtensionCatalog::from_builtins_json(BUILTIN).expect("builtin");
        let changed = catalog.replace_external(vec![HostPluginExtensions {
            id: "agent-test".into(),
            version: "0.1.0".into(),
            enabled: true,
            extensions: json!({
                "protocol": 1,
                "count": 1,
                "extensions": [
                    {"id": "builtin-a", "type": "content", "entry": "a.js"}
                ]
            }),
        }]);
        assert!(!changed);
        assert_eq!(catalog.records().count(), 1);
        assert!(catalog.warnings().is_empty());
    }

    #[test]
    fn host_services_projection_only_takes_extended_plugins() {
        let value = json!({
            "services": [
                {"summary": {"id":"agent","kind":"plugin","version":"0.41.31","enabled":true,"agentExtensions":{"count":1,"extensions":[{"id":"x","type":"content","entry":"x.js"}]}}},
                {"summary": {"id":"agent-test","kind":"plugin","version":"0.1.0","enabled":true,"agentExtensions":{"count":1,"extensions":[{"id":"x","type":"content","entry":"x.js"}]}}},
                {"summary": {"id":"plain","kind":"plugin","version":"1.0.0","enabled":true}},
                {"summary": {"id":"deck","kind":"plugin","version":"0.2.0","enabled":false,"agentExtensions":{"count":1,"extensions":[{"id":"board","type":"panel","entry":"index.html"}]}}}
            ],
            "cores": [{"summary": {"id":"mcp","kind":"core","enabled":true,"agentExtensions":{"count":1,"extensions":[{"id":"x","type":"content","entry":"x.js"}]}}}],
            "packages": [{"summary": {"id":"toolpkg","kind":"plugin","version":"0.1.0","enabled":true,"agentExtensions":{"count":1,"extensions":[{"id":"t","type":"content","entry":"t.js"}]}}}]
        });
        let plugins = host_plugins_from_services(&value);
        let ids: Vec<&str> = plugins.iter().map(|plugin| plugin.id.as_str()).collect();
        assert_eq!(ids, vec!["deck", "toolpkg"]);
        assert!(!plugins[0].enabled);
        assert_eq!(plugins[1].version, "0.1.0");
    }
}
