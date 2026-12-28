//! Export a project as an editable Svelte source project that builds the same
//! AOT artifacts as the editor's AOT export (wx-island, AMD-lite chunks and the
//! classic wx-* runtime).
//!
//! The build tooling and AOT runtime source live in the project under src/aot,
//! so npm run build needs nothing from the plugin after export.

use std::collections::HashMap;
use std::fs;

use serde_json::{json, Value};

use crate::assets;
use crate::components::{self, Paths};
use crate::engine::{self, Engine};
use crate::files;
use crate::pages;

const KIT_FILE: &str = "source-kit.json";

struct SourcePageSummary {
    name: String,
    route: String,
    title: String,
}

pub fn build_entries(
    paths: &Paths,
    engine: &Engine,
    id: &str,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let kit = load_kit(paths)?;
    let document = files::get(paths, id)?;
    let raw_pages = document
        .get("pages")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| "项目没有 pages 数组".to_string())?;
    if raw_pages.is_empty() {
        return Err("项目没有页面，不能导出源码".to_string());
    }

    let mut names = Vec::new();
    for page in &raw_pages {
        let name = page
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "页面缺少 name".to_string())?;
        pages::validate_name(name)?;
        names.push(name.to_string());
    }
    let entry_name = if names.iter().any(|name| name == "index") {
        "index".to_string()
    } else {
        names[0].clone()
    };
    let mut link_files: HashMap<String, String> = HashMap::new();
    link_files.insert(String::new(), "index.html".to_string());
    for name in &names {
        let file = if name == &entry_name {
            "index.html".to_string()
        } else if name == "index" {
            "page-index.html".to_string()
        } else {
            format!("{name}.html")
        };
        link_files.insert(name.clone(), file);
    }

    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for (rel, value) in kit
        .get("files")
        .and_then(Value::as_object)
        .ok_or_else(|| "source-kit.json 缺少 files".to_string())?
    {
        let text = value
            .as_str()
            .ok_or_else(|| format!("source-kit.json 的 {rel} 不是文本"))?;
        entries.push((format!("src/{rel}"), text.as_bytes().to_vec()));
    }
    for component in components::load(paths)?.imported() {
        entries.push((
            format!("src/components/{}.svelte", component.name),
            component.source.as_bytes().to_vec(),
        ));
    }
    entries.push((
        "src/aot/base.css".to_string(),
        engine::BASE_CSS.as_bytes().to_vec(),
    ));

    let tokens = document.get("tokens").map(Value::to_string);
    let mut theme_css: Option<String> = None;
    let prefix = format!("/f/{id}/assets/");
    let mut referenced_assets = Vec::new();
    let mut summaries = Vec::new();

    for (index, page) in raw_pages.iter().enumerate() {
        let name = &names[index];
        let title = page
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(name)
            .to_string();
        let route = if name == &entry_name {
            "/".to_string()
        } else if name == "index" {
            "/page-index".to_string()
        } else {
            format!("/{name}")
        };
        let mut snapshot = page
            .get("snapshot")
            .cloned()
            .ok_or_else(|| format!("页面 {name} 缺 snapshot"))?;
        rewrite_page_links(&mut snapshot, &link_files);
        rewrite_asset_nodes(&mut snapshot, &prefix, &mut referenced_assets);
        let request = json!({
            "snapshot": snapshot.to_string(),
            "pageName": name,
            "shellComponentDir": "../../components",
            "islandComponentDir": "../../../components",
            "responsive": page.get("responsive").map(Value::to_string),
            "tokens": tokens,
        });
        let result_text = engine
            .source_page_for_aot(&request.to_string())
            .map_err(|error| format!("生成页面 {name} 的 AOT 源码失败：{error}"))?;
        let result: Value = serde_json::from_str(&result_text)
            .map_err(|error| format!("解析页面 {name} 的 AOT 源码失败：{error}"))?;

        let shell = result
            .get("shell")
            .and_then(Value::as_object)
            .ok_or_else(|| format!("页面 {name} 缺少 shell"))?;
        let shell_source = shell
            .get("source")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("页面 {name} 缺少 shell.source"))?;
        let component_name = shell
            .get("componentName")
            .and_then(Value::as_str)
            .unwrap_or("Page");
        entries.push((
            format!("src/pages/{name}/page.svelte"),
            shell_source.as_bytes().to_vec(),
        ));

        let mut config_islands = Vec::new();
        for island in result
            .get("islands")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let source_id = island
                .get("sourceId")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("页面 {name} 的岛缺少 sourceId"))?;
            if source_id.contains('/') || source_id.contains('\\') || source_id.contains("..") {
                return Err(format!("页面 {name} 的岛 id 不合法：{source_id}"));
            }
            let source = island
                .get("source")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("页面 {name} 的岛 {source_id} 缺少源码"))?;
            entries.push((
                format!("src/pages/{name}/islands/{source_id}.svelte"),
                source.as_bytes().to_vec(),
            ));
            let mut config = json!({
                "id": island.get("id").and_then(Value::as_str).unwrap_or(source_id),
                "sourceId": source_id,
                "rootId": island.get("rootId").and_then(Value::as_str).unwrap_or(""),
                "strategy": island.get("strategy").and_then(Value::as_str).unwrap_or("load"),
                "source": format!("islands/{source_id}.svelte"),
            });
            if let Some(media) = island.get("media") {
                config["media"] = media.clone();
            }
            config_islands.push(config);
        }

        let mut config = json!({
            "name": name,
            "route": route,
            "title": title,
            "componentName": component_name,
            "islands": config_islands,
        });
        if let Some(lifecycle) = result.get("lifecycle") {
            if !lifecycle.is_null() {
                config["lifecycle"] = lifecycle.clone();
            }
        }
        let config_text = format!(
            "import type {{ AotPageConfig }} from \"../../aot/page-config\";\n\nexport default {} satisfies AotPageConfig;\n",
            serde_json::to_string_pretty(&config)
                .map_err(|error| format!("序列化页面 {name} 的配置：{error}"))?
        );
        entries.push((
            format!("src/pages/{name}/page.config.ts"),
            config_text.into_bytes(),
        ));

        let data = result.get("data").cloned().unwrap_or_else(|| json!({}));
        let data_text = format!(
            "export const initialData: Record<string, unknown> = {};\n",
            serde_json::to_string_pretty(&data)
                .map_err(|error| format!("序列化页面 {name} 的数据：{error}"))?
        );
        entries.push((format!("src/data/{name}.ts"), data_text.into_bytes()));

        if let Some(sprite) = result.get("sprite").and_then(Value::as_str) {
            if !sprite.is_empty() {
                entries.push((
                    format!("src/pages/{name}/sprite.html"),
                    sprite.as_bytes().to_vec(),
                ));
            }
        }
        if let Some(css) = result.get("responsiveCss").and_then(Value::as_str) {
            if !css.is_empty() {
                entries.push((
                    format!("src/pages/{name}/responsive.css"),
                    css.as_bytes().to_vec(),
                ));
            }
        }
        if theme_css.is_none() {
            if let Some(css) = result.get("themeCss").and_then(Value::as_str) {
                if !css.is_empty() {
                    theme_css = Some(css.to_string());
                }
            }
        }
        summaries.push(SourcePageSummary {
            name: name.clone(),
            route,
            title,
        });
    }

    if let Some(css) = theme_css {
        entries.push(("src/aot/theme.css".to_string(), css.into_bytes()));
    }

    referenced_assets.sort();
    referenced_assets.dedup();
    let asset_dir = assets::assets_dir(paths, id);
    for stored in referenced_assets {
        let path = asset_dir.join(&stored);
        let bytes = fs::read(&path)
            .map_err(|error| format!("读取资源 {stored} 失败（{}）：{error}", path.display()))?;
        entries.push((format!("public/media/{stored}"), bytes));
    }

    entries.push((
        "package.json".to_string(),
        package_json(&kit)?.into_bytes(),
    ));
    entries.push(("tsconfig.json".to_string(), TS_CONFIG.as_bytes().to_vec()));
    entries.push((
        ".gitignore".to_string(),
        b"node_modules/\ndist/\n.aot-cache/\n".to_vec(),
    ));
    entries.push((
        "README.md".to_string(),
        readme(&document, id, &summaries).into_bytes(),
    ));
    Ok(entries)
}

fn load_kit(paths: &Paths) -> Result<Value, String> {
    let path = paths.web.join(KIT_FILE);
    let text = fs::read_to_string(&path).map_err(|error| {
        format!(
            "读取源码模板 {} 失败：{error}；请重新同步 WebXUI 编辑器与 source-kit",
            path.display()
        )
    })?;
    serde_json::from_str(&text).map_err(|error| format!("解析 {} 失败：{error}", path.display()))
}

fn package_json(kit: &Value) -> Result<String, String> {
    let dependencies = kit.get("dependencies").cloned().unwrap_or_else(|| json!({}));
    let dev_dependencies = kit
        .get("devDependencies")
        .cloned()
        .unwrap_or_else(|| json!({}));
    serde_json::to_string_pretty(&json!({
        "name": "webxui-aot-source",
        "private": true,
        "type": "module",
        "scripts": {
            "build": "tsx src/aot/build.ts",
            "preview": "vite preview --outDir dist --host 127.0.0.1"
        },
        "engines": { "node": ">=20.19" },
        "dependencies": dependencies,
        "devDependencies": dev_dependencies
    }))
    .map_err(|error| format!("生成 package.json 失败：{error}"))
}

fn readme(document: &Value, id: &str, pages: &[SourcePageSummary]) -> String {
    let name = document
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(id);
    let routes = pages
        .iter()
        .map(|page| format!("- {} {} → src/pages/{}/page.svelte", page.title, page.route, page.name))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        r#"# {name}

可编辑的 WebXUI AOT 源码工程。页面壳和交互岛都是真实 Svelte 组件，样式、资源与运行时也是源码；构建产物与编辑器的 AOT 导出保持同一结构（wx-island、页级 chunk、wx-* 运行时）。

## 开发与构建

    npm install
    npm run build
    npm run preview

npm run build 会先生成 SSR 页面，再把页面壳与交互岛编译成经典脚本 chunk，输出到 dist/。dist/index.html、assets/p-<page>.css、assets/p-<page>-anchor.js 和 assets/wx-*.js 就是可直接部署或与 AOT zip 对照的产物。

## 页面

{routes}

- 页面壳在 src/pages/<page>/page.svelte；交互岛在 src/pages/<page>/islands 下，岛列表与路由在 page.config.ts。
- 初始数据在 src/data/<page>.ts。
- 组件与运行时源码在 src/components、src/a2ui、src/shared、src/forms、src/runtime。
- AOT 构建器在 src/aot，项目级设置（MPA/SPA 导航、输出目录）在 src/aot/config.ts。
- 根主题与基础 CSS 在 src/aot/base.css；项目自定义主题（如有）在 src/aot/theme.css。
- 静态资源放在 public/ 下，会原样复制到 dist/ 根。

## 修改提示

页面壳里的 wx-island 占位由 page.config.ts 的岛列表解释；增删岛时同时更新 page.svelte、page.config.ts 与 islands 源码。页面动作与函数调用由 AOT 运行时统一派发 wx-action / a2ui-action / wx-function-call 事件，业务代码监听这些事件即可。

本目录是导出快照，不会自动同步回 WebXUI 项目。"#
    )
}

fn rewrite_page_links(value: &mut Value, links: &HashMap<String, String>) {
    match value {
        Value::Object(object) => {
            for (key, child) in object.iter_mut() {
                if key == "href" {
                    if let Value::String(raw) = child {
                        if let Some(target) = export_link_target(raw, links) {
                            *raw = target;
                        }
                    }
                } else {
                    rewrite_page_links(child, links);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                rewrite_page_links(item, links);
            }
        }
        _ => {}
    }
}

fn export_link_target(raw: &str, links: &HashMap<String, String>) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() || value.starts_with('#') || value.starts_with("//") {
        return None;
    }
    if let Some((scheme, _)) = value.split_once(':') {
        if !scheme.is_empty()
            && scheme
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '.' | '-'))
        {
            return None;
        }
    }
    let (before_hash, hash) = match value.split_once('#') {
        Some((head, tail)) => (head, Some(tail)),
        None => (value, None),
    };
    let path = before_hash.split('?').next().unwrap_or("");
    let path = path.strip_prefix("./").unwrap_or(path);
    if path == "index.html" {
        return Some(match hash {
            Some(tail) => format!("index.html#{tail}"),
            None => "index.html".to_string(),
        });
    }
    let name = if path == "/" {
        ""
    } else if let Some(rest) = path.strip_prefix("/p/") {
        rest
    } else if let Some(rest) = path.strip_prefix("/pages/") {
        rest
    } else if let Some(rest) = path.strip_prefix('/') {
        rest
    } else {
        path
    };
    let name = name
        .strip_suffix(".html")
        .or_else(|| name.strip_suffix(".htm"))
        .or_else(|| name.strip_suffix(".json"))
        .unwrap_or(name);
    if name.contains('/') {
        return None;
    }
    let file = links.get(name)?;
    Some(match hash {
        Some(tail) => format!("{file}#{tail}"),
        None => file.clone(),
    })
}

fn rewrite_asset_nodes(value: &mut Value, prefix: &str, names: &mut Vec<String>) {
    match value {
        Value::String(text) => *text = rewrite_asset_text(text, prefix, names),
        Value::Array(items) => {
            for item in items {
                rewrite_asset_nodes(item, prefix, names);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                rewrite_asset_nodes(item, prefix, names);
            }
        }
        _ => {}
    }
}

fn rewrite_asset_text(text: &str, prefix: &str, names: &mut Vec<String>) -> String {
    if !text.contains(prefix) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find(prefix) {
        out.push_str(&rest[..index]);
        let tail = &rest[index + prefix.len()..];
        let end = tail
            .char_indices()
            .find(|(_, ch)| {
                matches!(
                    ch,
                    '"' | '\'' | ' ' | ')' | '(' | '?' | '#' | '\n' | '\r' | '\t' | '<' | '>'
                )
            })
            .map(|(offset, _)| offset)
            .unwrap_or(tail.len());
        let stored = &tail[..end];
        if assets::valid_stored(stored) {
            out.push_str("media/");
            out.push_str(stored);
            names.push(stored.to_string());
        } else {
            out.push_str(prefix);
            out.push_str(stored);
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

const TS_CONFIG: &str = r##"{
  "compilerOptions": {
    "target": "ES2022",
    "module": "ESNext",
    "moduleResolution": "Bundler",
    "allowJs": true,
    "strict": true,
    "skipLibCheck": true,
    "noEmit": true,
    "resolveJsonModule": true,
    "types": ["node"]
  },
  "include": ["src/**/*.ts"]
}
"##;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exports_editable_aot_source_project() {
        let base = components::resolve_paths_for_selftest().expect("web root");
        let data = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!(
                "webxui-aot-source-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|value| value.as_nanos())
                    .unwrap_or_default()
            ));
        let paths = Paths {
            web: base.web,
            data: data.clone(),
        };
        std::fs::create_dir_all(&data).expect("data dir");

        let mut contact: Value =
            serde_json::from_str(include_str!("../assets/snapshots/contact-form.json"))
                .expect("contact snapshot");
        if let Some(root) = contact
            .get_mut("components")
            .and_then(Value::as_array_mut)
            .and_then(|components| {
                components
                    .iter_mut()
                    .find(|item| item.get("id").and_then(Value::as_str) == Some("root"))
            })
        {
            if let Some(children) = root.get_mut("children").and_then(Value::as_array_mut) {
                children.push(json!("logo"));
            }
        }
        if let Some(components) = contact.get_mut("components").and_then(Value::as_array_mut) {
            components.push(json!({
                "id": "logo",
                "component": "Image",
                "src": "/f/demo/assets/logo.svg",
                "alt": "标志"
            }));
        }
        let services: Value =
            serde_json::from_str(include_str!("../assets/snapshots/services.json"))
                .expect("services snapshot");
        let page1 = json!({
            "name": "contact-form",
            "title": "联系我们",
            "snapshot": contact
        });
        let page2 = json!({
            "name": "services",
            "title": "服务",
            "snapshot": services
        });
        files::save(&paths, "demo", None, &[page1, page2], None, None).expect("save");
        let asset_dir = assets::assets_dir(&paths, "demo");
        std::fs::create_dir_all(&asset_dir).expect("assets dir");
        std::fs::write(asset_dir.join("logo.svg"), "<svg><rect/></svg>").expect("asset");

        let engine = Engine::spawn(paths.clone()).expect("engine");
        let entries = build_entries(&paths, &engine, "demo").expect("source export");
        let find = |name: &str| {
            entries
                .iter()
                .find(|(path, _)| path == name)
                .map(|(_, bytes)| String::from_utf8_lossy(bytes).to_string())
        };
        assert!(find("src/aot/build.ts").is_some(), "missing AOT builder");
        assert!(find("src/aot/runtime/runtime-entry.ts").is_some(), "missing runtime source");
        assert!(find("src/aot/base.css").is_some(), "missing AOT base CSS");
        assert!(find("src/aot/config.ts").is_some(), "missing AOT project config");
        assert!(find("src/components/Button.svelte").is_some(), "missing component source");
        assert!(find("src/pages/contact-form/page.svelte").is_some(), "missing page shell");
        assert!(
            find("src/pages/contact-form/islands/i1.svelte").is_some(),
            "missing island source"
        );
        assert!(find("src/data/contact-form.ts").is_some(), "missing data module");
        assert!(
            find("src/pages/contact-form/page.config.ts").is_some(),
            "missing page config"
        );
        let config = find("src/pages/contact-form/page.config.ts").expect("page config");
        assert!(config.contains("AotPageConfig"), "{config}");
        assert!(config.contains("\"route\": \"/\""), "{config}");
        let package = find("package.json").expect("package.json");
        assert!(package.contains("tsx src/aot/build.ts"), "{package}");
        assert!(package.contains("\"vite\""), "{package}");
        assert!(package.contains("\"tsx\""), "{package}");
        let html = find("public/media/logo.svg").expect("missing media asset");
        assert!(html.contains("<svg"), "{html}");

        if let Some(dump) = std::env::var_os("WEBXUI_AOT_SOURCE_DIR") {
            let root = std::path::PathBuf::from(dump);
            std::fs::create_dir_all(&root).expect("dump dir");
            for (entry_path, bytes) in &entries {
                let target = root.join(entry_path);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).expect("dump parent");
                }
                std::fs::write(&target, bytes).expect("dump file");
            }
        }
        let _ = std::fs::remove_dir_all(&data);
    }
}

