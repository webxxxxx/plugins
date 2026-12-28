//! SPK UI Pack 的 AOT 源码接入。
//!
//! 插件侧 AOT 只在核心/导入组件目录上工作；这里把已安装 UI Pack 的 catalog
//! 与源码接进来。Pack 内部依赖的 TS helper 对 Svelte AOT 不是组件，因此把
//! 它们包成 `<script module>` 的合成 Svelte 模块，并把相对 import 改成合成
//! 组件名，这样服务端渲染、导出计划和客户端 chunk 都走同一条既有管线。

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

use serde_json::{Map, Value};

use crate::ui_packs::{self, InstalledPack};

#[derive(Default)]
pub struct AotPackExtension {
    pub catalog: Map<String, Value>,
    pub sources: HashMap<String, String>,
    /// platforms.web.ssr !== true 的 pack 组件类型；AOT 计划里强制成 only 岛。
    pub client_only: Vec<String>,
}

/// 从已安装插件根目录收集可供 AOT 使用的 Pack 组件与源码。
/// `taken_components` 是核心/导入组件的实现名，`taken_catalog` 是组件名；
/// 冲突的 Pack 不会被覆盖，避免 Pack 悄悄替换基础组件。
pub fn extension(
    plugins_root: &Path,
    taken_components: &HashSet<String>,
    taken_catalog: &HashSet<String>,
) -> AotPackExtension {
    let mut result = AotPackExtension::default();
    let mut used_components = taken_components.clone();
    let mut used_catalog = taken_catalog.clone();
    for pack in ui_packs::active(plugins_root) {
        add_pack(&pack, &mut used_components, &mut used_catalog, &mut result);
    }
    result
}

fn add_pack(
    pack: &InstalledPack,
    used_components: &mut HashSet<String>,
    used_catalog: &mut HashSet<String>,
    result: &mut AotPackExtension,
) {
    let Ok(files) = ui_packs::read_sources(&pack.root) else {
        return;
    };
    let Some(modules) = pack
        .manifest
        .pointer("/platforms/web/modules")
        .and_then(Value::as_object)
    else {
        return;
    };
    let Some(catalog_components) = pack
        .manifest
        .pointer("/catalog/components")
        .and_then(Value::as_object)
    else {
        return;
    };
    let pack_ssr = pack
        .manifest
        .pointer("/platforms/web/ssr")
        .and_then(Value::as_bool)
        == Some(true);
    let Some(file_map) = files.as_object() else {
        return;
    };
    let sources: HashMap<String, String> = file_map
        .iter()
        .filter_map(|(path, content)| {
            content
                .as_str()
                .map(|text| (normalize_path(path), text.to_string()))
        })
        .collect();

    let mut ordered: Vec<(&String, &Value)> = catalog_components.iter().collect();
    ordered.sort_by(|left, right| left.0.cmp(right.0));

    let mut roots: HashMap<String, String> = HashMap::new();
    for (component_name, component) in ordered {
        if used_catalog.contains(component_name) {
            continue;
        }
        let Some(implementation) = component
            .pointer("/implementation/web")
            .and_then(Value::as_str)
        else {
            continue;
        };
        if used_components.contains(implementation) {
            continue;
        }
        let Some(source_path) = modules
            .get(implementation)
            .and_then(Value::as_str)
            .map(normalize_path)
        else {
            continue;
        };
        if !sources.contains_key(&source_path) {
            continue;
        }
        if roots
            .get(&source_path)
            .is_some_and(|existing| existing != implementation)
        {
            continue;
        }

        let mut entry = component.clone();
        if let Some(object) = entry.as_object_mut() {
            let implementation_value = object
                .entry("implementation")
                .or_insert_with(|| Value::Object(Map::new()));
            if let Some(map) = implementation_value.as_object_mut() {
                map.insert(
                    "web".to_string(),
                    Value::String(implementation.to_string()),
                );
            }
        }
        roots.insert(source_path, implementation.to_string());
        used_components.insert(implementation.to_string());
        used_catalog.insert(component_name.clone());
        if !pack_ssr {
            result.client_only.push(component_name.clone());
        }
        result.catalog.insert(component_name.clone(), entry);
    }

    if roots.is_empty() {
        return;
    }

    let pack_token = sanitize(&format!("{}_{}", pack.plugin_id, pack.pack_id));
    let mut name_by_path = roots.clone();
    let mut queue = VecDeque::new();
    let mut root_paths: Vec<String> = roots.keys().cloned().collect();
    root_paths.sort();
    for path in root_paths {
        queue.push_back(path);
    }
    let mut visited = HashSet::new();
    while let Some(path) = queue.pop_front() {
        if !visited.insert(path.clone()) {
            continue;
        }
        let Some(content) = sources.get(&path) else {
            continue;
        };
        for (_start, _end, specifier) in import_specifiers(content) {
            let Some(target) = resolve_import(&path, &specifier, &sources) else {
                continue;
            };
            if !name_by_path.contains_key(&target) {
                let name = unique_internal_name(&pack_token, &target, used_components);
                name_by_path.insert(target.clone(), name);
            }
            if !visited.contains(&target) {
                queue.push_back(target);
            }
        }
    }

    for (path, name) in &name_by_path {
        let Some(content) = sources.get(path) else {
            continue;
        };
        let rewritten = rewrite_imports(content, path, &sources, &name_by_path);
        if let Some(source) = wrap_source(path, rewritten) {
            result.sources.insert(name.clone(), source);
        }
    }
}

fn normalize_path(path: &str) -> String {
    let mut value = path.replace('\\', "/");
    while let Some(rest) = value.strip_prefix("./") {
        value = rest.to_string();
    }
    value
}

fn sanitize(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "pack".to_string()
    } else {
        trimmed.to_string()
    }
}

fn unique_internal_name(
    pack_token: &str,
    path: &str,
    used: &mut HashSet<String>,
) -> String {
    let stem = Path::new(path)
        .file_stem()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| "module".to_string());
    let base = format!("WxPack_{pack_token}_{}", sanitize(&stem));
    let mut candidate = base.clone();
    let mut suffix = 1;
    while used.contains(&candidate) {
        candidate = format!("{base}_{suffix}");
        suffix += 1;
    }
    used.insert(candidate.clone());
    candidate
}

fn wrap_source(path: &str, source: String) -> Option<String> {
    if path.ends_with(".svelte") {
        Some(source)
    } else if path.ends_with(".ts") {
        Some(format!(
            "<script module lang=\"ts\">\n{source}\n</script>\n"
        ))
    } else if path.ends_with(".js") {
        Some(format!(
            "<script module>\n{source}\n</script>\n"
        ))
    } else {
        None
    }
}

fn import_specifiers(source: &str) -> Vec<(usize, usize, String)> {
    let bytes = source.as_bytes();
    let mut result = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if matches_keyword(bytes, index, b"from") {
            let mut cursor = index + 4;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if let Some((start, end)) = quoted_span(bytes, cursor) {
                result.push((start, end, source[start..end].to_string()));
                index = end + 1;
                continue;
            }
        }
        if matches_keyword(bytes, index, b"import") {
            let mut cursor = index + 6;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if let Some((start, end)) = quoted_span(bytes, cursor) {
                result.push((start, end, source[start..end].to_string()));
                index = end + 1;
                continue;
            }
        }
        index += 1;
    }
    result
}

fn matches_keyword(bytes: &[u8], index: usize, keyword: &[u8]) -> bool {
    if index + keyword.len() > bytes.len() || &bytes[index..index + keyword.len()] != keyword {
        return false;
    }
    if index > 0 && is_ident_byte(bytes[index - 1]) {
        return false;
    }
    true
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

fn quoted_span(bytes: &[u8], start: usize) -> Option<(usize, usize)> {
    let quote = *bytes.get(start)?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let mut end = start + 1;
    while end < bytes.len() {
        if bytes[end] == quote && bytes[end - 1] != b'\\' {
            return Some((start + 1, end));
        }
        end += 1;
    }
    None
}

fn resolve_import(
    from_path: &str,
    specifier: &str,
    sources: &HashMap<String, String>,
) -> Option<String> {
    let clean = specifier
        .split(['?', '#'])
        .next()
        .unwrap_or(specifier);
    if !(clean.starts_with("./") || clean.starts_with("../")) {
        return None;
    }
    let mut parts: Vec<&str> = from_path.split('/').collect();
    parts.pop();
    for segment in clean.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    let base = parts.join("/");
    let candidates = [
        base.clone(),
        format!("{base}.svelte"),
        format!("{base}.ts"),
        format!("{base}.js"),
        format!("{base}.svelte.ts"),
    ];
    candidates.into_iter().find(|candidate| {
        is_supported_source(candidate) && sources.contains_key(candidate)
    })
}

fn is_supported_source(path: &str) -> bool {
    path.ends_with(".svelte") || path.ends_with(".ts") || path.ends_with(".js")
}

fn rewrite_imports(
    source: &str,
    from_path: &str,
    sources: &HashMap<String, String>,
    names: &HashMap<String, String>,
) -> String {
    let ranges = import_specifiers(source);
    if ranges.is_empty() {
        return source.to_string();
    }
    let mut out = String::with_capacity(source.len());
    let mut last = 0;
    for (start, end, specifier) in ranges {
        let Some(target) = resolve_import(from_path, &specifier, sources) else {
            continue;
        };
        let Some(name) = names.get(&target) else {
            continue;
        };
        out.push_str(&source[last..start]);
        out.push_str("./");
        out.push_str(name);
        out.push_str(".svelte");
        last = end;
    }
    out.push_str(&source[last..]);
    out
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(tag: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "webxui-aot-packs-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        fs::create_dir_all(&path).expect("temp root");
        path
    }

    fn write_file(path: &std::path::Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        fs::write(path, content).expect("write");
    }

    fn install_pack(root: &std::path::Path) {
        let plugin = root.join("alpha");
        let version = plugin.join("1.0.0");
        write_file(&plugin.join("current"), "1.0.0");
        write_file(&plugin.join("enabled"), "");
        write_file(
            &version.join("manifest.json"),
            &serde_json::json!({
                "schema": 1,
                "id": "alpha",
                "version": "1.0.0",
                "uiPacks": ["payload/web/pack/manifest.json"],
                "capabilities": []
            })
            .to_string(),
        );
        let pack = version.join("payload").join("web").join("pack");
        write_file(
            &pack.join("manifest.json"),
            &serde_json::json!({
                "format": "webxui-ui-pack/1",
                "id": "pack-aot",
                "version": "1.0.0",
                "catalog": {
                    "components": {
                        "PackCard": {
                            "props": { "label": { "type": "string" } },
                            "implementation": { "web": "PackCard" }
                        },
                        "PackFilePreview": {
                            "props": {},
                            "implementation": { "web": "PackFilePreview" }
                        }
                    }
                },
                "platforms": {
                    "web": {
                        "modules": {
                            "PackCard": "components/PackCard.svelte",
                            "PackFilePreview": "components/FilePreview.svelte"
                        },
                        "entry": "entry.ts",
                        "ssr": false
                    }
                }
            })
            .to_string(),
        );
        write_file(
            &pack.join("components/PackCard.svelte"),
            r#"<script lang="ts">
  import Row from "./Row.svelte";
  import { labelOf } from "./label.ts";
  let { label = "card" } = $props();
</script>
<div class="pack-card"><Row text={labelOf(label)} /></div>
"#,
        );
        write_file(
            &pack.join("components/Row.svelte"),
            "<script>\n  let { text = \"\" } = $props();\n</script>\n<span class=\"pack-row\">{text}</span>\n",
        );
        write_file(
            &pack.join("components/FilePreview.svelte"),
            "<div class=\"pack-file-preview\">preview</div>\n",
        );
        write_file(
            &pack.join("components/label.ts"),
            "export function labelOf(value: string): string { return value.toUpperCase(); }\n",
        );
        write_file(
            &pack.join("entry.ts"),
            "export const ready: boolean = true;\n",
        );
    }

    #[test]
    fn collects_pack_components_and_rewrites_dependencies() {
        let root = temp_root("sources");
        install_pack(&root);
        let taken_components: HashSet<String> = ["Row", "FilePreview"].into_iter().map(str::to_string).collect();
        let taken_catalog: HashSet<String> = ["Row", "FilePreview"].into_iter().map(str::to_string).collect();
        let extension = extension(&root, &taken_components, &taken_catalog);

        assert!(extension.catalog.contains_key("PackCard"));
        assert!(extension.client_only.iter().any(|name| name == "PackCard"));
        assert!(extension.catalog.contains_key("PackFilePreview"));
        assert!(!extension.catalog.contains_key("Row"));
        assert!(!extension.catalog.contains_key("FilePreview"));
        assert!(extension.sources.contains_key("PackCard"));
        assert!(extension.sources.contains_key("PackFilePreview"));
        assert!(!extension.sources.contains_key("Row"));
        assert!(!extension.sources.contains_key("FilePreview"));

        let card = extension.sources.get("PackCard").expect("card source");
        assert!(card.contains("pack-card"));
        assert!(card.contains("\"./"));
        assert!(card.contains(".svelte\""));
        assert!(!card.contains("\"./Row.svelte\""));
        assert!(!card.contains("\"./label.ts\""));

        let helper = extension
            .sources
            .values()
            .find(|source| source.starts_with("<script module lang=\"ts\">") && source.contains("labelOf"))
            .expect("helper module");
        assert!(helper.starts_with("<script module lang=\"ts\">"));
        assert!(helper.contains("export function labelOf(value: string)"));
    }

    #[test]
    fn skips_pack_components_that_conflict_with_existing_names() {
        let root = temp_root("conflict");
        install_pack(&root);
        let taken_components: HashSet<String> = ["PackCard"].into_iter().map(str::to_string).collect();
        let taken_catalog: HashSet<String> = ["PackCard"].into_iter().map(str::to_string).collect();
        let extension = extension(&root, &taken_components, &taken_catalog);

        assert!(!extension.catalog.contains_key("PackCard"));
        assert!(!extension.sources.contains_key("PackCard"));
    }
}
