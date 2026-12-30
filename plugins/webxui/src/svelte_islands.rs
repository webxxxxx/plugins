//! 编辑器 Shadow DOM 画布用的页面 island bundle。
//!
//! 主应用仍由 `svelte_build` 的普通 Vite 构建产出；这里只额外导出一个
//! `mountPage(name, target)` 模块，供编辑器把单个页面挂到 ShadowRoot。
//! 临时入口/配置只落在被忽略的 `dist` 下，不修改任何 tracked 项目文件。

use std::fs;
use std::path::Path;

use serde_json::{json, Value};

const ENTRY_FILE: &str = ".webxui-island-entry.ts";
const CONFIG_FILE: &str = ".webxui-island-vite.config.ts";

const ENTRY: &str = r#"import { mount, unmount } from "svelte";
import "../app.css";
import { pages } from "../lib/pages";

type MountablePage = Parameters<typeof mount>[0];

export function mountPage(name: string, target: HTMLElement): () => void {
  const Page = pages[name] ?? pages.home;
  if (Page === undefined) throw new Error(`页面不存在：${name}`);
  const component = mount(Page as MountablePage, { target });
  return () => unmount(component);
}
"#;

const CONFIG: &str = r#"import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { fileURLToPath } from "node:url";
import { resolve } from "node:path";

const here = fileURLToPath(new URL(".", import.meta.url));

export default defineConfig({
  root: resolve(here, ".."),
  base: "./",
  plugins: [svelte()],
  build: {
    outDir: "dist/islands",
    emptyOutDir: true,
    assetsInlineLimit: 100000000,
    lib: {
      entry: resolve(here, ".webxui-island-entry.ts"),
      formats: ["es"],
      fileName: "island",
    },
    rolldownOptions: {
      output: { codeSplitting: false },
    },
  },
});
"#;

pub(crate) fn entry_source() -> &'static str {
    ENTRY
}

pub(crate) fn config_source() -> &'static str {
    CONFIG
}

fn failure(message: &str) -> Value {
    json!({
        "ok": false,
        "stage": "island",
        "error": message,
    })
}

fn cleanup(root: &Path) {
    let dist = root.join("dist");
    let _ = fs::remove_file(dist.join(ENTRY_FILE));
    let _ = fs::remove_file(dist.join(CONFIG_FILE));
}

/// 构建 island bundle；返回的 `js`/`css` 只包含文本，不含任何 Node 路径。
pub(crate) fn build(root: &Path) -> Value {
    let pages = root.join("lib").join("pages.ts");
    if !pages.is_file() {
        return failure(&format!(
            "island 画布需要标准项目入口 {}；当前项目缺少它",
            pages.display()
        ));
    }
    let app_css = root.join("app.css");
    if !app_css.is_file() {
        return failure(&format!(
            "island 画布需要标准项目样式 {}；当前项目缺少它",
            app_css.display()
        ));
    }
    let dist = root.join("dist");
    if let Err(error) = fs::create_dir_all(&dist) {
        return failure(&format!("创建 {} 失败：{error}", dist.display()));
    }
    if let Err(error) = fs::write(dist.join(ENTRY_FILE), ENTRY) {
        return failure(&format!("写入 island 入口失败：{error}"));
    }
    if let Err(error) = fs::write(dist.join(CONFIG_FILE), CONFIG) {
        cleanup(root);
        return failure(&format!("写入 island 配置失败：{error}"));
    }
    let output = crate::svelte_pages::run_pnpm(
        root,
        &[
            "exec",
            "vite",
            "build",
            "--config",
            "dist/.webxui-island-vite.config.ts",
        ],
    );
    cleanup(root);
    let output = match output {
        Ok(output) => output,
        Err(error) => return failure(&error),
    };
    let mut result = crate::svelte_pages::command_result("island", &output);
    if !output.status.success() {
        return result;
    }
    let js_path = dist.join("islands").join("island.js");
    let css_path = dist.join("islands").join("island.css");
    let js = match fs::read_to_string(&js_path) {
        Ok(value) => value,
        Err(error) => return failure(&format!("读取 {} 失败：{error}", js_path.display())),
    };
    let css = match fs::read_to_string(&css_path) {
        Ok(value) => value,
        Err(error) => return failure(&format!("读取 {} 失败：{error}", css_path.display())),
    };
    result["js"] = json!(js);
    result["css"] = json!(css);
    result["bytes"] = json!({ "js": js.len(), "css": css.len() });
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "webxui-islands-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn bridge_entry_and_config_are_self_contained() {
        assert!(entry_source().contains("export function mountPage"));
        assert!(entry_source().contains("../lib/pages"));
        assert!(entry_source().contains("../app.css"));
        assert!(config_source().contains("outDir: \"dist/islands\""));
        assert!(config_source().contains("codeSplitting: false"));
    }

    #[test]
    fn missing_standard_files_fail_without_writing_into_project() {
        let root = temp_dir("missing");
        let result = build(&root);
        assert_eq!(result["ok"], json!(false));
        assert_eq!(result["stage"], json!("island"));
        assert!(result["error"].as_str().unwrap().contains("pages.ts"));
        assert!(!root.join("dist").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
