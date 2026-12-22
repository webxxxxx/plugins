//! Export a project as a readable SvelteKit source project.
//!
//! Every page is compiled into a .svelte component; the project ships the
//! component library source, styles, assets and a standard SvelteKit config
//! with adapter-static. Running the build prerenders each route to static HTML.

use std::fs;

use serde_json::{json, Map, Value};

use crate::assets;
use crate::components::{self, Paths};
use crate::engine::Engine;
use crate::files;
use crate::pages;

const KIT_FILE: &str = "source-kit.json";
const SVELTEKIT_VERSION: &str = "^2.70.4";
const ADAPTER_STATIC_VERSION: &str = "^3.0.11";

struct CompiledPage {
    name: String,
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

    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for (rel, value) in kit
        .get("files")
        .and_then(Value::as_object)
        .ok_or_else(|| "source-kit.json 缺少 files".to_string())?
    {
        let text = value
            .as_str()
            .ok_or_else(|| format!("source-kit.json 的 {rel} 不是文本"))?;
        entries.push((format!("src/lib/{rel}"), text.as_bytes().to_vec()));
    }
    for component in components::load(paths)?.imported() {
        entries.push((
            format!("src/lib/components/{}.svelte", component.name),
            component.source.as_bytes().to_vec(),
        ));
    }

    let prefix = format!("/f/{id}/assets/");
    let mut referenced_assets = Vec::new();
    let mut compiled_pages = Vec::new();

    for (index, page) in raw_pages.iter().enumerate() {
        let name = &names[index];
        let title = page
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(name)
            .to_string();
        let mut snapshot = page
            .get("snapshot")
            .cloned()
            .ok_or_else(|| format!("页面 {name} 缺 snapshot"))?;
        rewrite_asset_nodes(&mut snapshot, &prefix, &mut referenced_assets);
        let compiled = engine.compile_source(&snapshot.to_string())?;
        let uses_data = compiled.source.contains("data = $bindable()");
        entries.push((
            format!("src/lib/pages/{name}.svelte"),
            compiled.source.as_bytes().to_vec(),
        ));

        let page_json = json_string(name);
        let title_json = json_string(&title);
        let route = if name == &entry_name {
            "src/routes/+page.svelte".to_string()
        } else {
            format!("src/routes/{name}/+page.svelte")
        };
        let wrapper = if uses_data {
            let initial: Value = serde_json::from_str(&compiled.data)
                .map_err(|error| format!("{name} 的 dataModel 不是 JSON：{error}"))?;
            let pretty = serde_json::to_string_pretty(&initial)
                .map_err(|error| format!("序列化 {name} 的 dataModel：{error}"))?;
            entries.push((
                format!("src/lib/data/{name}.ts"),
                format!("export const initialData: Record<string, unknown> = {pretty};\n")
                    .into_bytes(),
            ));
            ROUTE_WITH_DATA
                .replace("__PAGE__", name)
                .replace("__PAGE_JSON__", &page_json)
                .replace("__TITLE_JSON__", &title_json)
        } else {
            ROUTE_WITHOUT_DATA
                .replace("__PAGE__", name)
                .replace("__PAGE_JSON__", &page_json)
                .replace("__TITLE_JSON__", &title_json)
        };
        entries.push((route, wrapper.into_bytes()));
        compiled_pages.push(CompiledPage {
            name: name.clone(),
            title,
        });
    }

    referenced_assets.sort();
    referenced_assets.dedup();
    let asset_dir = assets::assets_dir(paths, id);
    for stored in referenced_assets {
        let path = asset_dir.join(&stored);
        let bytes = fs::read(&path)
            .map_err(|error| format!("读取资源 {stored} 失败（{}）：{error}", path.display()))?;
        entries.push((format!("static/media/{stored}"), bytes));
    }

    entries.push((
        "package.json".to_string(),
        package_json(&kit)?.into_bytes(),
    ));
    entries.push(("vite.config.ts".to_string(), VITE_CONFIG.as_bytes().to_vec()));
    entries.push(("svelte.config.js".to_string(), SVELTE_CONFIG.as_bytes().to_vec()));
    entries.push(("tsconfig.json".to_string(), TS_CONFIG.as_bytes().to_vec()));
    entries.push(("src/app.d.ts".to_string(), APP_D_TS.as_bytes().to_vec()));
    entries.push(("src/app.html".to_string(), APP_HTML.as_bytes().to_vec()));
    entries.push(("src/app.css".to_string(), APP_CSS.as_bytes().to_vec()));
    entries.push(("src/routes/+layout.ts".to_string(), LAYOUT_TS.as_bytes().to_vec()));
    entries.push(("src/routes/+layout.svelte".to_string(), LAYOUT_SVELTE.as_bytes().to_vec()));
    entries.push(("src/lib/host.ts".to_string(), HOST_TS.as_bytes().to_vec()));
    entries.push((".gitignore".to_string(), b"node_modules/\n.svelte-kit/\nbuild/\n".to_vec()));
    entries.push(("static/.gitkeep".to_string(), Vec::new()));
    entries.push((
        "README.md".to_string(),
        readme(&document, id, &compiled_pages).into_bytes(),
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
    let mut dev_dependencies = kit
        .get("devDependencies")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_else(Map::new);
    dev_dependencies.insert(
        "@sveltejs/kit".to_string(),
        json!(SVELTEKIT_VERSION),
    );
    dev_dependencies.insert(
        "@sveltejs/adapter-static".to_string(),
        json!(ADAPTER_STATIC_VERSION),
    );
    serde_json::to_string_pretty(&json!({
        "name": "webxui-source-app",
        "private": true,
        "type": "module",
        "scripts": {
            "dev": "vite dev",
            "build": "vite build",
            "preview": "vite preview"
        },
        "engines": { "node": ">=20.19" },
        "dependencies": dependencies,
        "devDependencies": dev_dependencies
    }))
    .map_err(|error| format!("生成 package.json 失败：{error}"))
}

fn readme(document: &Value, id: &str, pages: &[CompiledPage]) -> String {
    let name = document
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(id);
    let routes = pages
        .iter()
        .map(|page| {
            format!(
                "- {} ({}): src/lib/pages/{}.svelte",
                page.title.replace('\n', " "),
                page.name,
                page.name
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        r#"# {name}

由 WebXUI 导出的可编辑 SvelteKit 源码工程。页面是真正的 Svelte 组件，组件、样式和资源都可以直接修改。

## 开发与构建

    npm install
    npm run dev
    npm run build
    npm run preview

构建使用 SvelteKit + adapter-static，先预渲染每个路由为静态 HTML，再生成客户端资源，产物在 build/ 目录。

## 页面

{routes}

## 目录

- src/routes/+page.svelte、src/routes/<page>/+page.svelte：页面路由与标题，绑定初始数据。
- src/lib/pages/：每个页面由 A2UI 视图编译出的可编辑 .svelte 组件。
- src/lib/data/：各页面初始 dataModel（TypeScript 模块）。
- src/lib/components/、src/lib/a2ui/、src/lib/shared/、src/lib/runtime/：组件与运行时辅助源码。
- src/lib/styles/：token、响应式与交互 CSS；src/app.css 是全局基础样式。
- src/lib/host.ts：动作与函数调用入口，默认打印日志；接入自己的后端时改这里。
- static/media/：页面引用的资源。

本目录是编辑器的导出快照，不会自动同步回 WebXUI 项目。"#
    )
}

fn json_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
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
            out.push_str("/media/");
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

const ROUTE_WITH_DATA: &str = r##"<script lang="ts">
  import Page from "$lib/pages/__PAGE__.svelte";
  import { initialData } from "$lib/data/__PAGE__";
  import { createPageHost } from "$lib/host";

  let data = $state(structuredClone(initialData));
  const host = createPageHost(__PAGE_JSON__);
  const title = __TITLE_JSON__;
</script>

<svelte:head>
  <title>{title}</title>
</svelte:head>

<Page bind:data={data} onAction={host.onAction} onFunctionCall={host.onFunctionCall} />
"##;

const ROUTE_WITHOUT_DATA: &str = r##"<script lang="ts">
  import Page from "$lib/pages/__PAGE__.svelte";
  import { createPageHost } from "$lib/host";

  const host = createPageHost(__PAGE_JSON__);
  const title = __TITLE_JSON__;
</script>

<svelte:head>
  <title>{title}</title>
</svelte:head>

<Page onAction={host.onAction} onFunctionCall={host.onFunctionCall} />
"##;

const HOST_TS: &str = r##"type ActionSource = { surfaceId: string; sourceComponentId: string };

/** 页面动作与函数调用入口；接入自己的后端时改这里。 */
export function createPageHost(surfaceId: string) {
  return {
    onAction(
      name: string,
      context: Record<string, unknown> | undefined,
      source?: ActionSource,
    ): void {
      console.info("[webxui:" + surfaceId + "] action", name, context, source);
    },
    onFunctionCall(
      name: string,
      args: Record<string, unknown>,
      source?: ActionSource,
    ): unknown {
      console.warn("[webxui:" + surfaceId + "] function call is not implemented", name, args, source);
      return undefined;
    },
  };
}
"##;

const LAYOUT_TS: &str = r##"export const prerender = true;
"##;

const LAYOUT_SVELTE: &str = r##"<script lang="ts">
  import "$lib/styles/tokens.generated.css";
  import "$lib/styles/responsive.css";
  import "$lib/styles/interactions.css";
  import "../app.css";

  let { children } = $props();
</script>

{@render children()}
"##;

const APP_HTML: &str = r##"<!doctype html>
<html lang="zh-CN">
  <head>
    <meta charset="utf-8" />
    <link rel="icon" href="data:," />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    %sveltekit.head%
  </head>
  <body data-sveltekit-preload-data="hover">
    <div style="display: contents">%sveltekit.body%</div>
  </body>
</html>
"##;

const APP_CSS: &str = r##"html,
body {
  margin: 0;
  min-height: 100%;
}

body {
  background: var(--wx-color-bg);
  color: var(--wx-color-text);
  font-family: var(--wx-font-sans);
}

#app {
  min-height: 100vh;
}
"##;

const VITE_CONFIG: &str = r##"import { sveltekit } from "@sveltejs/kit/vite";
import { defineConfig } from "vite";

export default defineConfig({ plugins: [sveltekit()] });
"##;

const TS_CONFIG: &str = r##"{
  "extends": "./.svelte-kit/tsconfig.json",
  "compilerOptions": {
    "allowJs": true,
    "checkJs": false,
    "esModuleInterop": true,
    "forceConsistentCasingInFileNames": true,
    "resolveJsonModule": true,
    "skipLibCheck": true,
    "sourceMap": true,
    "strict": true,
    "moduleResolution": "bundler"
  }
}
"##;

const APP_D_TS: &str = r##"declare global {
  namespace App {}
}

export {};
"##;

const SVELTE_CONFIG: &str = r##"import adapter from "@sveltejs/adapter-static";
import { vitePreprocess } from "@sveltejs/vite-plugin-svelte";

export default {
  preprocess: vitePreprocess(),
  kit: {
    adapter: adapter({
      pages: "build",
      assets: "build",
      fallback: undefined,
      precompress: false,
      strict: true,
    }),
  },
};
"##;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn builds_sveltekit_project_entries() {
        let base = components::resolve_paths_for_selftest().expect("web root");
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default();
        let data = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!(
                "webxui-svelte-source-{}-{unique}",
                std::process::id()
            ));
        let paths = Paths {
            web: base.web,
            data: data.clone(),
        };
        std::fs::create_dir_all(&data).expect("data dir");
        let home = json!({
            "name": "home",
            "title": "首页",
            "snapshot": {
                "surfaceId": "home",
                "catalogId": "https://webxui.dev/catalogs/webxui/v1",
                "dataModel": { "title": "你好" },
                "components": [
                    { "id": "root", "component": "Column", "children": ["title", "logo"] },
                    { "id": "title", "component": "Text", "text": { "path": "/title" } },
                    { "id": "logo", "component": "Image", "src": "/f/demo/assets/logo.svg", "alt": "标志" }
                ]
            }
        });
        let about = json!({
            "name": "about",
            "title": "关于",
            "snapshot": {
                "surfaceId": "about",
                "catalogId": "https://webxui.dev/catalogs/webxui/v1",
                "dataModel": {},
                "components": [
                    { "id": "root", "component": "Column", "children": ["about-text"] },
                    { "id": "about-text", "component": "Text", "text": "关于页面" }
                ]
            }
        });
        files::save(&paths, "demo", None, &[home, about], None, None).expect("save");
        let asset_dir = assets::assets_dir(&paths, "demo");
        std::fs::create_dir_all(&asset_dir).expect("assets dir");
        std::fs::write(asset_dir.join("logo.svg"), "<svg></svg>").expect("asset");
        let engine = Engine::spawn(paths.clone()).expect("engine");
        let entries = build_entries(&paths, &engine, "demo").expect("source export");
        let find = |name: &str| {
            entries
                .iter()
                .find(|(path, _)| path == name)
                .map(|(_, bytes)| String::from_utf8_lossy(bytes).to_string())
        };
        assert!(find("src/routes/+page.svelte").is_some(), "missing entry route");
        assert!(find("src/routes/about/+page.svelte").is_some(), "missing about route");
        assert!(find("src/lib/pages/home.svelte").is_some(), "missing compiled page");
        assert!(find("src/lib/components/Text.svelte").is_some(), "missing component source");
        let page_source = find("src/lib/pages/home.svelte").expect("page source");
        assert!(page_source.contains("/media/logo.svg"), "{page_source}");
        assert!(!page_source.contains("/f/demo/assets/"), "{page_source}");
        let asset = entries
            .iter()
            .find(|(path, _)| path == "static/media/logo.svg")
            .expect("missing static asset");
        assert_eq!(asset.1, b"<svg></svg>");
        let route = find("src/routes/+page.svelte").expect("route");
        assert!(route.contains("$lib/pages/home.svelte"), "{route}");
        assert!(route.contains("$lib/data/home"), "{route}");
        assert!(route.contains("bind:data"), "{route}");
        let about_route = find("src/routes/about/+page.svelte").expect("about route");
        assert!(!about_route.contains("bind:data"), "{about_route}");
        assert!(find("src/lib/data/home.ts").is_some(), "missing home data module");
        let package = find("package.json").expect("package.json");
        assert!(package.contains("@sveltejs/kit"), "{package}");
        assert!(package.contains("@sveltejs/adapter-static"), "{package}");
        let svelte_config = find("svelte.config.js").expect("svelte config");
        assert!(svelte_config.contains("adapter-static"), "{svelte_config}");
        let layout_ts = find("src/routes/+layout.ts").expect("layout ts");
        assert!(layout_ts.contains("prerender = true"), "{layout_ts}");

        if let Some(dump) = std::env::var_os("WEBXUI_SVELTE_EXPORT_DIR") {
            let root = PathBuf::from(dump);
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

