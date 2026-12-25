//! Node-free A2UI renderer.
//!
//! The Svelte compiler, the repo's `compileSurface` AOT bundle, the Svelte 5
//! server runtime and the component sources are all embedded in this binary and
//! run inside a QuickJS-NG VM (`rquickjs`). No Node process, no build step and
//! no filesystem dependency at runtime: a snapshot goes in, a complete HTML
//! document (inline CSS, no JS) comes out.
//!
//! The VM lives on one dedicated thread because QuickJS is single-threaded and
//! the Svelte compiler recurses deeply on real pages; the thread gets a 32 MiB
//! stack and an 8 MiB QuickJS stack. Capabilities talk to it over a channel, so
//! the plugin's own worker pool can call `render` concurrently.
//!
//! Assets are copied from the WebxUI repository; see `assets/PROVENANCE.md`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::{Ctx, Error as JsError, Function, Module, Object, Runtime};

use crate::components;

/// Prebuilt UMD Svelte compiler (`svelte@5.60.2`), the same asset the WebxUI
/// AOT spike measured.
pub const COMPILER_JS: &str = include_str!("../assets/svelte-compiler.js");
/// Editor-side UI Pack 源码编译器（Svelte + sucrase，Node-free）。
const UI_PACK_COMPILER_JS: &str = include_str!("../assets/ui-pack-compiler.js");
/// WebxUI's real `compileSurface` + `webxuiCatalog` bundled as an IIFE.
const AOT_BUNDLE_JS: &str = include_str!("../assets/aot-bundle.js");
/// 导出管线（plan + 组装）的 IIFE，由 webxui 的 scripts/build-export-plan.mjs 产出。
const EXPORT_PLAN_JS: &str = include_str!("../assets/export-plan.js");
/// 共享编辑内核（webxui 仓库 src/edit-core 打包产物）。
const EDIT_CORE_JS: &str = include_str!("../assets/edit-core.js");
/// 浏览器运行时三件套（IIFE），由 webxui 的 scripts/build-export-assets.mjs 产出。
pub const WX_RUNTIME_JS: &str = include_str!("../assets/wx-runtime.js");
pub const WX_HELPERS_JS: &str = include_str!("../assets/wx-helpers.js");
/// 按命名空间拆分的 helpers（JSON: name -> IIFE），导出时只拼页面用到的部分。
const WX_HELPER_PARTS_JSON: &str = include_str!("../assets/wx-helpers-parts.json");
/// 构建期预编译并 minify 的内置组件客户端模块（JSON: name -> {code}）。
const COMPONENT_CLIENT_JSON: &str = include_str!("../assets/component-client.json");
pub const WX_BOOT_JS: &str = include_str!("../assets/wx-boot.js");
/// 首屏后加载四个脚本的小 loader（JSON 配置在 #wx-scripts）。
pub const WX_LOADER_JS: &str = include_str!("../assets/wx-loader.js");
/// Self-contained Svelte 5 server runtime (`svelte/internal/server` + `svelte/server`).
const SERVER_RUNTIME_JS: &str = include_str!("../assets/svelte-server.js");
/// The components' TypeScript helper modules, already transformed to ESM.
const SERVER_HELPERS_JS: &str = include_str!("../assets/server-helpers.js");
/// Design tokens + responsive rules shared by every page.
pub(crate) const BASE_CSS: &str = include_str!("../assets/base.css");

/// The same document prelude the builder's `renderDocumentShell` emits: reset,
/// box-sizing, and the `#app` sizing contract the components assume.
const PAGE_PRELUDE_CSS: &str = "html,body{height:100%}body{margin:0;background:var(--wx-color-bg);color:var(--wx-color-text)}*,*::before,*::after{box-sizing:border-box}#app{height:100%}#app{position:relative}#app{overflow-x:hidden}#app>*{min-height:100%}wx-island{display:contents}";
const SERVER_MODULE: &str = "svelte-server";
const SERVER_SHIM_MODULE: &str = "svelte-server-shim";

/// edit-core 的 JS 分发桥：集中把方法名映射到共享内核函数，Rust 只传 JSON。
const EDIT_CORE_BRIDGE: &str = r#"
globalThis.__wx_edit_call = function (method, payload) {
  var req = JSON.parse(payload);
  var baseCatalog = WXEditCore.activeCatalog();
  var catalog =
    req.components && req.components.length
      ? WXEditCore.catalogWithDrafts(baseCatalog, req.components)
      : baseCatalog;
  var scope = req.scopeIds || ["root"];
  switch (method) {
    case "applyEditPatch":
      return JSON.stringify(WXEditCore.applyEditPatch(req.snapshot, req.ops || [], catalog, scope));
    case "applyRefineProposal":
      return JSON.stringify(WXEditCore.applyRefineProposal(req.snapshot, req.proposal, req.acceptedItemIds || [], scope, catalog));
    case "compileExpressRefineItem":
      return JSON.stringify(WXEditCore.compileExpressRefineItem(req.snapshot, scope, catalog, req.item));
    case "validateRefineProposals":
      return JSON.stringify(WXEditCore.validateRefineProposals(req.snapshot, req.proposals || [], scope, catalog));
    case "parseRefineResponse":
      return JSON.stringify(WXEditCore.parseRefineResponse(req.text, req.format || "express"));
    case "decompileExpressSelection":
      return JSON.stringify(WXEditCore.decompileExpressSelection(req.snapshot, scope, catalog));
    case "parseResponsiveProfile":
      return JSON.stringify(WXEditCore.parseResponsiveProfile(req.profile));
    case "diffSnapshots":
      return JSON.stringify(WXEditCore.diffSnapshots(req.before, req.after));
    case "snapshotFingerprint":
      return JSON.stringify(WXEditCore.snapshotFingerprint(req.snapshot));
    case "refineFeatureSkill":
      return JSON.stringify(WXEditCore.refineFeatureSkill(req.format || "express", req.capabilities || []));
    case "capabilitySummary":
      return JSON.stringify(WXEditCore.capabilitySummary(req.capabilities || []));
    case "trimSnapshotForRefine":
      return JSON.stringify(WXEditCore.trimSnapshotForRefine(req.snapshot, req.selectedIds || [], catalog));
    case "expressSignatures":
      return JSON.stringify(WXEditCore.expressSignatures(catalog));
    case "refineSystemPrompt":
      return JSON.stringify(
        (req.format === "ops" ? WXEditCore.opsSystemPrompt : WXEditCore.expressSystemPrompt)(
          catalog,
          req.capabilities || []
        )
      );
    case "refineUserText":
      return JSON.stringify(
        WXEditCore.refineUserText(
          Object.assign({}, req.input, { catalog: catalog }),
          req.format || "express"
        )
      );
    case "prepareRefineResponse": {
      var prepared = WXEditCore.prepareRefineResponse(
        Object.assign({}, req.input, { catalog: catalog }),
        req.format || "express",
        req.text || ""
      );
      return JSON.stringify(prepared);
    }
    case "modelContent":
      return JSON.stringify(WXEditCore.messageContent(req.response));
    case "refineCorrection":
      return JSON.stringify(WXEditCore.refineCorrection(req.format || "express"));
    case "refineRepair":
      return JSON.stringify(
        WXEditCore.refineRepair(req.format || "express", req.reason || "")
      );
    case "parseComponentDrafts":
      return JSON.stringify(WXEditCore.parseComponentDrafts(req.components || [], baseCatalog));
    default:
      throw new Error("unknown edit-core method: " + method);
  }
};
"#;

const MODULE_BOOTSTRAP: &str = "\
globalThis.__WX_MODULES = globalThis.__WX_MODULES || {};\n\
globalThis.__wxModuleSource = (name) => {\n\
  const source = globalThis.__WX_MODULES[name];\n\
  if (typeof source !== \"string\") throw new Error(\"missing module \" + name);\n\
  return source;\n\
};\n";

fn helper_parts() -> &'static HashMap<String, String> {
    static PARTS: OnceLock<HashMap<String, String>> = OnceLock::new();
    PARTS.get_or_init(|| serde_json::from_str(WX_HELPER_PARTS_JSON).unwrap_or_default())
}

/// 扫导出产物里的 `wx/helpers/<name>`，只拼这些命名空间的 IIFE。
/// 任何未知名字都返回 `None`，调用方回退整包，避免产物缺模块。
pub fn helpers_for_export(files: &[(String, String)]) -> Option<String> {
    const PREFIX: &str = "wx/helpers/";
    let mut used = BTreeSet::new();
    for (_, content) in files {
        let mut rest = content.as_str();
        while let Some(index) = rest.find(PREFIX) {
            rest = &rest[index + PREFIX.len()..];
            let end = rest
                .find(|ch: char| !ch.is_ascii_alphanumeric())
                .unwrap_or(rest.len());
            if end > 0 {
                used.insert(rest[..end].to_string());
            }
            rest = &rest[end..];
        }
    }
    if used.is_empty() {
        return None;
    }
    let parts = helper_parts();
    let mut bundle = String::new();
    for name in used {
        let part = parts.get(&name)?;
        bundle.push_str(part);
        bundle.push('\n');
    }
    Some(bundle)
}

/// `svelte` resolves to these in server compiles; `$effect`/lifecycle are
/// browser-only, so no-ops are correct here.
const SERVER_SVELTE_SHIM: &str = "\
import { getContext, hasContext, setContext } from \"svelte/internal/server\";\n\
export { getContext, hasContext, setContext };\n\
export const onMount = () => {};\n\
export const onDestroy = () => {};\n\
export const untrack = (fn) => fn();\n\
export const tick = () => Promise.resolve();\n";

/// A packaged demo page. `snapshot` is the A2UI surface fed to the renderer.
pub struct PageDef {
    pub name: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub url: &'static str,
    pub snapshot: &'static str,
}

pub const PAGES: &[PageDef] = &[
    PageDef {
        name: "contact-form",
        title: "联系我们",
        summary: "表单、双向绑定与提交动作",
        url: "ui/contact-form.html",
        snapshot: include_str!("../assets/snapshots/contact-form.json"),
    },
    PageDef {
        name: "services",
        title: "服务概览",
        summary: "图表、审批、列表与条件渲染",
        url: "ui/services.html",
        snapshot: include_str!("../assets/snapshots/services.json"),
    },
    PageDef {
        name: "chat-card",
        title: "聊天卡片",
        summary: "对话气泡、头像与消息列表",
        url: "ui/chat-card.html",
        snapshot: include_str!("../assets/snapshots/chat-card.json"),
    },
];

pub fn page(name: &str) -> Option<&'static PageDef> {
    PAGES.iter().find(|page| page.name == name)
}

#[derive(Debug)]
pub struct RenderOutput {
    pub html: String,
    /// 只含 `#app` 内的 SSR 片段，导出时喂给 `WXExport.assemblePage`。
    pub body: String,
    pub title: String,
    pub css_bytes: usize,
    /// 内联到整页的 CSS 文本（导出时复用同一份，避免 SSR 与页面样式分叉）。
    pub css_text: String,
    pub body_bytes: usize,
    pub components: String,
    pub css_missing: usize,
    pub ms: f64,
}

#[derive(Debug, Default)]
pub struct EngineStatus {
    /// The QuickJS worker exists (catalog is loaded, compiler may still load).
    pub ready: bool,
    /// Every compile tier is in the context: renders no longer pay for a cold
    /// start.
    pub server_ready: bool,
    pub renders: u64,
    pub last_ms: f64,
    pub last_error: Option<String>,
    pub components: usize,
}

/// What `components` reports to the editor/workbench.
pub struct EngineList {
    pub builtin: Vec<String>,
    pub imported: Vec<serde_json::Value>,
    pub components: usize,
}

/// Client modules for one imported component: implementation + generated
/// adapter + scoped CSS. Runtime specifiers are already absolute URLs.
pub struct ModuleOutput {
    pub implementation: String,
    pub adapter: String,
    pub css: String,
}

/// `page_export(format=svelte)` 的编译产物。
pub struct CompileSourceOutput {
    pub component: String,
    pub source: String,
    pub data: String,
}

enum Job {
    Render {
        snapshot: String,
        title: Option<String>,
        responsive: Option<String>,
        tokens: Option<String>,
        reply: Sender<Result<RenderOutput, String>>,
    },
    Status {
        reply: Sender<EngineStatus>,
    },
    Reload {
        reply: Sender<Result<(), String>>,
    },
    List {
        reply: Sender<Result<EngineList, String>>,
    },
    Module {
        name: String,
        runtime_base: String,
        reply: Sender<Result<ModuleOutput, String>>,
    },
    /// 编译宿主已安装的 SPK UI Pack：输入 JSON，输出编译后的 pack JSON。
    UiPackCompile {
        input: String,
        reply: Sender<Result<String, String>>,
    },
    Validate {
        source: String,
        catalog: serde_json::Value,
        reply: Sender<Result<(), String>>,
    },
    /// Load a compile tier without a caller waiting on a page.
    Warm {
        full: bool,
        reply: Sender<Result<(), String>>,
    },
    Export {
        snapshot: String,
        name: String,
        route: String,
        title: Option<String>,
        responsive: Option<String>,
        tokens: Option<String>,
        navigation: Option<String>,
        reply: Sender<Result<Vec<(String, String)>, String>>,
    },
    /// 编辑内核调用：method + JSON 请求，返回 JSON 文本。
    EditCore {
        method: String,
        request: String,
        reply: Sender<Result<String, String>>,
    },
    /// 导出页面 Svelte 源码（compileSurface）。
    CompileSource {
        snapshot: String,
        reply: Sender<Result<CompileSourceOutput, String>>,
    },
    /// 生成 AOT 源码工程的一页：壳、岛、计划、sprite 与页面级 CSS。
    SourcePage {
        request: String,
        reply: Sender<Result<String, String>>,
    },
}

/// Handle to the renderer threads. QuickJS is single-threaded, so the pool is
/// N independent VMs: multi-page exports compile pages in parallel through it.
#[derive(Clone)]
pub struct Engine {
    txs: Arc<Vec<Sender<Job>>>,
    next: Arc<AtomicUsize>,
}

impl Engine {
    pub fn spawn(paths: components::Paths) -> Result<Self, String> {
        Self::spawn_pool(paths, 1)
    }

    /// `WEBXUI_ENGINE_WORKERS`（1..=8）决定导出并发；默认 2，单核机器退回 1。
    pub fn worker_count() -> usize {
        std::env::var("WEBXUI_ENGINE_WORKERS")
            .ok()
            .and_then(|value| value.trim().parse::<usize>().ok())
            .map(|count| count.clamp(1, 8))
            .unwrap_or_else(|| {
                let cpus = thread::available_parallelism()
                    .map(|n| n.get())
                    .unwrap_or(1);
                if cpus >= 2 {
                    2
                } else {
                    1
                }
            })
    }

    pub fn spawn_pool(paths: components::Paths, workers: usize) -> Result<Self, String> {
        let workers = workers.clamp(1, 8);
        let mut txs = Vec::with_capacity(workers);
        for index in 0..workers {
            let (tx, rx) = mpsc::channel();
            let thread_paths = paths.clone();
            thread::Builder::new()
                .name(format!("webxui-engine-{index}"))
                .stack_size(32 * 1024 * 1024)
                .spawn(move || engine_loop(rx, thread_paths))
                .map_err(|error| format!("spawn renderer thread: {error}"))?;
            txs.push(tx);
        }
        Ok(Self {
            txs: Arc::new(txs),
            next: Arc::new(AtomicUsize::new(0)),
        })
    }

    pub fn workers(&self) -> usize {
        self.txs.len()
    }

    /// 轮询派发：多页导出天然分摊到不同 VM。
    fn send(&self, job: Job) -> Result<(), String> {
        let index = self.next.fetch_add(1, Ordering::Relaxed) % self.txs.len();
        self.txs[index]
            .send(job)
            .map_err(|_| "渲染线程已退出".to_string())
    }

    pub fn render(&self, snapshot: &str, title: Option<&str>) -> Result<RenderOutput, String> {
        self.render_with(snapshot, title, None, None)
    }

    /// 预览/导出带页面响应式 profile；不传时保持原有 AOT 产物。
    pub fn render_with(
        &self,
        snapshot: &str,
        title: Option<&str>,
        responsive: Option<&str>,
        tokens: Option<&str>,
    ) -> Result<RenderOutput, String> {
        let (reply, rx) = mpsc::channel();
        self.send(Job::Render {
            snapshot: snapshot.to_string(),
            title: title.map(str::to_string),
            responsive: responsive.map(str::to_string),
            tokens: tokens.map(str::to_string),
            reply,
        })?;
        rx.recv().map_err(|_| "渲染线程没有应答".to_string())?
    }

    /// 预热：`full=false` 只装编译器（预览页的导入组件要用），`full=true`
    /// 再把 SSR/导出那一层装上。失败只回报，不改变任何状态。
    #[allow(dead_code)]
    pub fn warm(&self, full: bool) -> Result<(), String> {
        for index in 0..self.workers() {
            self.warm_worker(index, full)?;
        }
        Ok(())
    }

    /// 预热单个 worker：后台按 worker 起线程，N 个 VM 才能并行装编译栈。
    pub fn warm_worker(&self, index: usize, full: bool) -> Result<(), String> {
        let Some(tx) = self.txs.get(index) else {
            return Ok(());
        };
        let (reply, rx) = mpsc::channel();
        tx.send(Job::Warm { full, reply })
            .map_err(|_| "渲染线程已退出".to_string())?;
        rx.recv().map_err(|_| "渲染线程没有应答".to_string())?
    }

    pub fn status(&self) -> EngineStatus {
        let (reply, rx) = mpsc::channel();
        if self.send(Job::Status { reply }).is_err() {
            return EngineStatus::default();
        }
        rx.recv().unwrap_or_default()
    }

    /// Drop the worker so the next request re-reads component sources from disk.
    pub fn reload(&self) -> Result<(), String> {
        let (reply, rx) = mpsc::channel();
        self.send(Job::Reload { reply })?;
        rx.recv().map_err(|_| "渲染线程没有应答".to_string())?
    }

    pub fn list(&self) -> Result<EngineList, String> {
        let (reply, rx) = mpsc::channel();
        self.send(Job::List { reply })?;
        rx.recv().map_err(|_| "渲染线程没有应答".to_string())?
    }

    pub fn module(&self, name: &str, runtime_base: &str) -> Result<ModuleOutput, String> {
        let (reply, rx) = mpsc::channel();
        self.send(Job::Module {
            name: name.to_string(),
            runtime_base: runtime_base.to_string(),
            reply,
        })?;
        rx.recv().map_err(|_| "渲染线程没有应答".to_string())?
    }

    /// Compile one installed SPK UI Pack in a QuickJS worker.
    pub fn ui_pack_compile(&self, input: &str) -> Result<String, String> {
        let (reply, rx) = mpsc::channel();
        self.send(Job::UiPackCompile {
            input: input.to_string(),
            reply,
        })?;
        rx.recv().map_err(|_| "渲染线程没有应答".to_string())?
    }

    /// 把一页导出成产物文件集合（路径, 内容）；写盘与打包由调用方负责。
    pub fn export_page(
        &self,
        snapshot: &str,
        name: &str,
        route: &str,
        title: Option<&str>,
    ) -> Result<Vec<(String, String)>, String> {
        self.export_page_with(snapshot, name, route, title, None, None, None)
    }

    /// 导出带页面响应式 profile；sidecar CSS 由 AOT bundle 追加到页面 CSS。
    pub fn export_page_with(
        &self,
        snapshot: &str,
        name: &str,
        route: &str,
        title: Option<&str>,
        responsive: Option<&str>,
        tokens: Option<&str>,
        navigation: Option<&str>,
    ) -> Result<Vec<(String, String)>, String> {
        let index = self.next.fetch_add(1, Ordering::Relaxed) % self.txs.len();
        self.export_page_with_on(index, snapshot, name, route, title, responsive, tokens, navigation)
    }

    /// 固定派发到某个 worker。单页预览必须钉在一个 VM 上，否则每次导出轮询到
    /// 另一个 VM，组件编译缓存（QuickJS 进程内）永远命不中，页页重编译。
    pub fn export_page_with_on(
        &self,
        index: usize,
        snapshot: &str,
        name: &str,
        route: &str,
        title: Option<&str>,
        responsive: Option<&str>,
        tokens: Option<&str>,
        navigation: Option<&str>,
    ) -> Result<Vec<(String, String)>, String> {
        let (reply, rx) = mpsc::channel();
        let tx = self
            .txs
            .get(index % self.txs.len())
            .ok_or_else(|| "导出 worker 不存在".to_string())?;
        tx.send(Job::Export {
            snapshot: snapshot.to_string(),
            name: name.to_string(),
            route: route.to_string(),
            title: title.map(str::to_string),
            responsive: responsive.map(str::to_string),
            tokens: tokens.map(str::to_string),
            navigation: navigation.map(str::to_string),
            reply,
        })
        .map_err(|_| "渲染线程已退出".to_string())?;
        rx.recv().map_err(|_| "渲染线程没有应答".to_string())?
    }

    pub fn validate(&self, source: &str, catalog: &serde_json::Value) -> Result<(), String> {
        let (reply, rx) = mpsc::channel();
        self.send(Job::Validate {
            source: source.to_string(),
            catalog: catalog.clone(),
            reply,
        })?;
        rx.recv().map_err(|_| "渲染线程没有应答".to_string())?
    }

    /// 调共享编辑内核（QuickJS 里的 WXEditCore）；返回已解析的 JSON 值。
    pub fn edit_call(&self, method: &str, request: &serde_json::Value) -> Result<serde_json::Value, String> {
        let (reply, rx) = mpsc::channel();
        self.send(Job::EditCore {
            method: method.to_string(),
            request: request.to_string(),
            reply,
        })?;
        let text = rx.recv().map_err(|_| "渲染线程没有应答".to_string())??;
        serde_json::from_str(&text).map_err(|error| format!("编辑内核返回了非法 JSON：{error}"))
    }

    /// 页面的 Svelte 源码与初始数据；复用 AOT bundle 的 compileSurface，不需要 Node。
    pub fn compile_source(&self, snapshot: &str) -> Result<CompileSourceOutput, String> {
        let (reply, rx) = mpsc::channel();
        self.send(Job::CompileSource {
            snapshot: snapshot.to_string(),
            reply,
        })?;
        rx.recv().map_err(|_| "渲染线程没有应答".to_string())?
    }

    /// 生成 AOT 源码工程的一页；返回 JSON（见 WXExport.sourcePageForAot）。
    pub fn source_page_for_aot(&self, request: &str) -> Result<String, String> {
        let (reply, rx) = mpsc::channel();
        self.send(Job::SourcePage {
            request: request.to_string(),
            reply,
        })?;
        rx.recv().map_err(|_| "渲染线程没有应答".to_string())?
    }
}

fn engine_loop(rx: Receiver<Job>, paths: components::Paths) {
    let mut worker: Option<Worker> = None;
    // The component catalog is what `/api/components` needs; it is far cheaper
    // than the QuickJS worker and must not wait for it.
    let mut catalog: Option<components::Catalog> = None;
    let mut renders = 0u64;
    let mut last_ms = 0.0;
    let mut last_error: Option<String> = None;
    // 后台预热请求：一轮只跑一小片，交互请求随时插队。
    let mut warm: Option<Sender<Result<(), String>>> = None;

    loop {
        if let Some(reply) = warm.take() {
            let result = ensure_worker(&mut worker, &paths)
                .and_then(|worker| worker.warm_tick(Duration::from_millis(80)));
            match result {
                Ok(true) => {
                    let _ = reply.send(Ok(()));
                }
                // Not done yet: keep the ticket and look for jobs first.
                Ok(false) => warm = Some(reply),
                Err(error) => {
                    last_error = Some(error.clone());
                    let _ = reply.send(Err(error));
                }
            }
        }
        let job = match rx.recv_timeout(Duration::from_millis(4)) {
            Ok(job) => job,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match job {
            Job::Render {
                snapshot,
                title,
                responsive,
                tokens,
                reply,
            } => {
                let result = ensure_worker(&mut worker, &paths).and_then(|worker| {
                    worker.render_with(
                        &snapshot,
                        title.as_deref(),
                        responsive.as_deref(),
                        tokens.as_deref(),
                    )
                });
                match result {
                    Ok(output) => {
                        renders += 1;
                        last_ms = output.ms;
                        last_error = None;
                        let _ = reply.send(Ok(output));
                    }
                    Err(error) => {
                        last_error = Some(error.clone());
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Job::Export {
                snapshot,
                name,
                route,
                title,
                responsive,
                tokens,
                navigation,
                reply,
            } => {
                let result = ensure_worker(&mut worker, &paths).and_then(|worker| {
                    worker.export_with(
                        &snapshot,
                        &name,
                        &route,
                        title.as_deref(),
                        responsive.as_deref(),
                        tokens.as_deref(),
                        navigation.as_deref(),
                    )
                });
                match result {
                    Ok(files) => {
                        last_error = None;
                        let _ = reply.send(Ok(files));
                    }
                    Err(error) => {
                        last_error = Some(error.clone());
                        let _ = reply.send(Err(error));
                    }
                }
            }
            Job::Status { reply } => {
                let _ = reply.send(EngineStatus {
                    ready: worker.is_some(),
                    server_ready: worker.as_ref().map_or(false, |worker| worker.server),
                    renders,
                    last_ms,
                    last_error: last_error.clone(),
                    components: worker.as_ref().map_or(0, |worker| worker.components.len()),
                });
            }
            Job::Reload { reply } => {
                worker = None;
                catalog = None;
                let _ = reply.send(Ok(()));
            }
            Job::List { reply } => {
                let result = ensure_catalog(&mut catalog, &paths).map(|catalog| EngineList {
                    builtin: catalog.builtin_names(),
                    imported: catalog
                        .imported()
                        .iter()
                        .map(|component| components::summary(component))
                        .collect(),
                    components: catalog.components.len(),
                });
                let _ = reply.send(result);
            }
            Job::Warm { full, reply } => {
                if full {
                    // Sliced: the loop compiles a few components per tick so
                    // /api/components and real renders never queue behind it.
                    warm = Some(reply);
                } else {
                    let result = ensure_worker(&mut worker, &paths)
                        .and_then(|worker| worker.ensure_compiler());
                    if let Err(error) = &result {
                        last_error = Some(error.clone());
                    }
                    let _ = reply.send(result);
                }
            }
            Job::Module {
                name,
                runtime_base,
                reply,
            } => {
                let result = ensure_worker(&mut worker, &paths)
                    .and_then(|worker| worker.module(&name, &runtime_base));
                let _ = reply.send(result);
            }
            Job::UiPackCompile { input, reply } => {
                let result = ensure_worker(&mut worker, &paths)
                    .and_then(|worker| worker.ui_pack_compile(&input));
                let _ = reply.send(result);
            }
            Job::Validate {
                source,
                catalog,
                reply,
            } => {
                let result = ensure_worker(&mut worker, &paths)
                    .and_then(|worker| worker.validate(&source, &catalog));
                let _ = reply.send(result);
            }
            Job::EditCore {
                method,
                request,
                reply,
            } => {
                let result = ensure_worker(&mut worker, &paths)
                    .and_then(|worker| worker.edit_core_call(&method, &request));
                let _ = reply.send(result);
            }
            Job::CompileSource { snapshot, reply } => {
                let result = ensure_worker(&mut worker, &paths)
                    .and_then(|worker| worker.compile_source(&snapshot));
                let _ = reply.send(result);
            }
            Job::SourcePage { request, reply } => {
                let result = ensure_worker(&mut worker, &paths)
                    .and_then(|worker| worker.source_page_for_aot(&request));
                let _ = reply.send(result);
            }
        }
    }
}

/// `WEBXUI_ENGINE_TRACE=1` prints how long each compile tier took to load.
fn trace(label: &str, started: Instant) {
    if std::env::var_os("WEBXUI_ENGINE_TRACE").is_some() {
        eprintln!(
            "[webxui] {label} tier ready in {} ms",
            started.elapsed().as_millis()
        );
    }
}

fn ensure_catalog<'a>(
    slot: &'a mut Option<components::Catalog>,
    paths: &components::Paths,
) -> Result<&'a components::Catalog, String> {
    if slot.is_none() {
        *slot = Some(components::load(paths)?);
    }
    Ok(slot.as_ref().expect("catalog was initialized above"))
}

fn ensure_worker<'a>(
    slot: &'a mut Option<Worker>,
    paths: &components::Paths,
) -> Result<&'a mut Worker, String> {
    if slot.is_none() {
        *slot = Some(Worker::new(paths)?);
    }
    Ok(slot.as_mut().expect("worker was initialized above"))
}

struct Worker {
    /// Kept alive for as long as the context is used.
    _runtime: Runtime,
    context: rquickjs::Context,
    catalog: components::Catalog,
    components: HashMap<String, String>,
    /// AOT/export 注册用的 catalog：导入组件 + SPK UI Pack 组件。
    aot_components: String,
    /// 其中声明 ssr:false 的 pack 组件类型，导出计划强制成 only 岛。
    client_only_components: Vec<String>,
    css_cache: HashMap<String, String>,
    /// Svelte compiler evaluated into the context (the 869 KB bundle).
    compiler: bool,
    /// AOT bundle plus the imported-component manifest `WebxuiAot` resolves.
    aot: bool,
    /// SSR tier: bootstrap, helpers, server runtime, components compiled.
    server: bool,
    /// SSR scaffolding is in the context; `pending` still needs compiling.
    server_setup: bool,
    /// Components not yet compiled for the server, popped in budgeted slices.
    pending: Vec<String>,
    /// Export tier: the plan bundle behind `WXExport.planForSnapshot`.
    export: bool,
    /// 共享编辑内核 WXEditCore 已载入。
    edit_core: bool,
    /// Node-free UI Pack 编译器已载入。
    ui_pack_compiler: bool,
}

impl Worker {
    fn new(paths: &components::Paths) -> Result<Self, String> {
        Self::new_with_plugins(paths, crate::ui_packs::plugins_root_from_env())
    }

    fn new_with_plugins(
        paths: &components::Paths,
        plugins_root: Option<PathBuf>,
    ) -> Result<Self, String> {
        let catalog = components::load(paths)?;
        let runtime = Runtime::new().map_err(|error| format!("create QuickJS runtime: {error}"))?;
        runtime.set_max_stack_size(8 * 1024 * 1024);
        let context = rquickjs::Context::full(&runtime)
            .map_err(|error| format!("create QuickJS context: {error}"))?;
        runtime.set_loader(WebxuiResolver, WebxuiLoader);

        let mut components = catalog.sources();
        let mut client_only_components = Vec::new();
        let mut aot_manifest: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&catalog.imported_manifest()).unwrap_or_default();
        if let Some(root) = plugins_root {
            let taken_catalog: HashSet<String> = catalog
                .components
                .iter()
                .map(|component| component.name.clone())
                .collect();
            let taken_components: HashSet<String> = components.keys().cloned().collect();
            let extension = crate::aot_packs::extension(&root, &taken_components, &taken_catalog);
            for (name, source) in extension.sources {
                components.entry(name).or_insert(source);
            }
            for (name, manifest) in extension.catalog {
                aot_manifest.insert(name, manifest);
            }
            client_only_components = extension.client_only;
        }
        let aot_components = serde_json::Value::Object(aot_manifest).to_string();
        Ok(Self {
            _runtime: runtime,
            context,
            catalog,
            components,
            aot_components,
            client_only_components,
            css_cache: HashMap::new(),
            compiler: false,
            aot: false,
            server: false,
            server_setup: false,
            pending: Vec::new(),
            export: false,
            edit_core: false,
            ui_pack_compiler: false,
        })
    }

    /// The 869 KB Svelte compiler. `/api/component/<name>` (imported components
    /// on the preview page) needs exactly this and nothing else.
    fn ensure_compiler(&mut self) -> Result<(), String> {
        if self.compiler {
            return Ok(());
        }
        let started = Instant::now();
        self.context.with(|ctx| {
            ctx.eval::<(), _>(COMPILER_JS)
                .map_err(|error| format!("load Svelte compiler: {}", describe(&ctx, error)))
        })?;
        self.compiler = true;
        trace("compiler", started);
        Ok(())
    }

    /// The A2UI bundle `compileSurface` lives in, plus the imported components
    /// it has to know about. Both SSR and export need it.
    fn ensure_aot(&mut self) -> Result<(), String> {
        if self.aot {
            return Ok(());
        }
        let started = Instant::now();
        {
            let Worker {
                context,
                aot_components,
                ..
            } = self;
            context.with(|ctx| -> Result<(), String> {
                ctx.eval::<(), _>(AOT_BUNDLE_JS)
                    .map_err(|error| format!("load AOT bundle: {}", describe(&ctx, error)))?;
                ctx.globals()
                    .set("__wx_components", aot_components.clone())
                    .map_err(|error| format!("set imported catalog: {}", describe(&ctx, error)))?;
                ctx.eval::<(), _>("WebxuiAot.registerComponents(__wx_components)")
                    .map_err(|error| {
                        format!("register imported components: {}", describe(&ctx, error))
                    })?;
                Ok(())
            })?;
        }
        self.aot = true;
        trace("aot", started);
        Ok(())
    }

    /// SSR tier. `render_in` imports whatever the page uses from `__WX_MODULES`,
    /// so every component is compiled here — but only when a render happens, not
    /// when the preview page merely asks for the component list.
    fn ensure_server(&mut self) -> Result<(), String> {
        self.ensure_compiler()?;
        self.ensure_aot()?;
        if self.server {
            return Ok(());
        }
        let started = Instant::now();
        self.server_setup()?;
        self.compile_pending(None)?;
        self.server_finish()?;
        trace("server", started);
        Ok(())
    }

    /// 后台预热的一小片：最多花 `budget`，返回是否已经全部就绪。真正的渲染走
    /// `ensure_server`，两者共用同一条待编译队列，已经编过的不会重编。
    fn warm_tick(&mut self, budget: Duration) -> Result<bool, String> {
        self.ensure_compiler()?;
        self.ensure_aot()?;
        if self.server {
            return Ok(true);
        }
        self.server_setup()?;
        if !self.compile_pending(Some(budget))? {
            return Ok(false);
        }
        self.server_finish()?;
        Ok(true)
    }

    /// One-time SSR scaffolding: bootstrap, helpers, server runtime sources and
    /// the queue of components still to compile.
    fn server_setup(&mut self) -> Result<(), String> {
        if self.server_setup {
            return Ok(());
        }
        {
            let Worker { context, .. } = self;
            context.with(|ctx| -> Result<(), String> {
                ctx.eval::<(), _>(MODULE_BOOTSTRAP)
                    .map_err(|error| format!("module bootstrap: {}", describe(&ctx, error)))?;
                ctx.eval::<(), _>(SERVER_HELPERS_JS)
                    .map_err(|error| format!("load server helpers: {}", describe(&ctx, error)))?;
                let modules: Object<'_> = ctx
                    .globals()
                    .get("__WX_MODULES")
                    .map_err(|error| format!("read __WX_MODULES: {}", describe(&ctx, error)))?;
                modules
                    .set(SERVER_MODULE, SERVER_RUNTIME_JS)
                    .map_err(|error| {
                        format!("register svelte-server: {}", describe(&ctx, error))
                    })?;
                modules
                    .set(SERVER_SHIM_MODULE, SERVER_SVELTE_SHIM)
                    .map_err(|error| format!("register svelte shim: {}", describe(&ctx, error)))?;
                Ok(())
            })?;
        }
        let mut names: Vec<String> = self.components.keys().cloned().collect();
        names.sort();
        self.pending = names;
        self.server_setup = true;
        Ok(())
    }

    /// Compile queued components for the server, honouring an optional time
    /// budget. Returns true when the queue is empty.
    fn compile_pending(&mut self, budget: Option<Duration>) -> Result<bool, String> {
        let started = Instant::now();
        while let Some(name) = self.pending.pop() {
            {
                let Worker {
                    context,
                    components,
                    ..
                } = self;
                let source = components.get(&name).cloned().unwrap_or_default();
                context.with(|ctx| -> Result<(), String> {
                    let (js, _css) = compile_component(
                        &ctx,
                        &format!("{name}.svelte"),
                        &source,
                        CompileTarget::Server,
                    )?;
                    let modules: Object<'_> = ctx
                        .globals()
                        .get("__WX_MODULES")
                        .map_err(|error| format!("read __WX_MODULES: {}", describe(&ctx, error)))?;
                    modules
                        .set(format!("component:{name}"), rewrite_server_imports(&js))
                        .map_err(|error| {
                            format!("register component {name}: {}", describe(&ctx, error))
                        })?;
                    Ok(())
                })?;
            }
            if let Some(budget) = budget {
                if started.elapsed() >= budget {
                    return Ok(self.pending.is_empty());
                }
            }
        }
        Ok(true)
    }

    /// Last SSR step: evaluate the server runtime and expose `__wx_render`.
    fn server_finish(&mut self) -> Result<(), String> {
        if self.server {
            return Ok(());
        }
        {
            let Worker { context, .. } = self;
            context.with(|ctx| -> Result<(), String> {
                let (module, promise) =
                    Module::declare(ctx.clone(), SERVER_MODULE, SERVER_RUNTIME_JS)
                        .and_then(Module::eval)
                        .map_err(|error| {
                            format!("eval svelte-server: {}", describe(&ctx, error))
                        })?;
                promise
                    .finish::<()>()
                    .map_err(|error| format!("svelte-server promise: {}", describe(&ctx, error)))?;
                let render: Function<'_> = module
                    .get("render")
                    .map_err(|error| format!("read svelte render: {}", describe(&ctx, error)))?;
                ctx.globals()
                    .set("__wx_render", render)
                    .map_err(|error| format!("expose render: {}", describe(&ctx, error)))?;
                Ok(())
            })?;
        }
        self.server = true;
        Ok(())
    }

    /// Export tier: the plan bundle behind `WXExport.planForSnapshot` and
    /// `WXExport.assemblePage`.
    fn ensure_export(&mut self) -> Result<(), String> {
        self.ensure_aot()?;
        if self.export {
            return Ok(());
        }
        let started = Instant::now();
        let client_only = serde_json::to_string(&self.client_only_components)
            .unwrap_or_else(|_| "[]".to_string());
        self.context.with(|ctx| -> Result<(), String> {
            ctx.eval::<(), _>(EXPORT_PLAN_JS)
                .map_err(|error| format!("load export plan bundle: {}", describe(&ctx, error)))?;
            // 内置组件的客户端模块在构建期就编译好了；这里只注入一次，导出
            // 时 assemblePage 直接取用，冷启动不再重编 63 个组件。
            ctx.eval::<(), _>(format!(
                "globalThis.__wx_precompiled = {COMPONENT_CLIENT_JSON};"
            ))
            .map_err(|error| format!("load precompiled components: {}", describe(&ctx, error)))?;
            // 导出计划同样要认导入组件，否则报「catalog 里没有组件 X」。
            ctx.eval::<(), _>("WXExport.registerComponents(__wx_components)")
                .map_err(|error| {
                    format!(
                        "register imported components for export: {}",
                        describe(&ctx, error)
                    )
                })?;
            ctx.globals()
                .set("__wx_client_only", client_only)
                .map_err(|error| format!("set client-only components: {}", describe(&ctx, error)))?;
            ctx.eval::<(), _>("WXExport.registerClientOnlyComponents(__wx_client_only)")
                .map_err(|error| {
                    format!(
                        "register client-only components for export: {}",
                        describe(&ctx, error)
                    )
                })?;
            Ok(())
        })?;
        self.export = true;
        trace("export", started);
        Ok(())
    }

    /// 用 AOT bundle 生成页面 Svelte 源码、组件名与初始 dataModel。
    fn compile_source(&mut self, snapshot: &str) -> Result<CompileSourceOutput, String> {
        self.ensure_aot()?;
        let Worker { context, .. } = self;
        context.with(|ctx| {
            ctx.globals()
                .set("__wx_snapshot", snapshot)
                .map_err(|error| format!("set snapshot: {}", describe(&ctx, error)))?;
            let source: String = ctx
                .eval("WebxuiAot.compileSource(__wx_snapshot)")
                .map_err(|error| format!("compileSurface: {}", describe(&ctx, error)))?;
            let component: String = ctx
                .eval("WebxuiAot.compileComponentName(__wx_snapshot)")
                .map_err(|error| format!("compileComponentName: {}", describe(&ctx, error)))?;
            let data: String = ctx
                .eval("WebxuiAot.compileData(__wx_snapshot)")
                .map_err(|error| format!("compileData: {}", describe(&ctx, error)))?;
            Ok(CompileSourceOutput {
                component,
                source,
                data,
            })
        })
    }

    /// 生成一页 AOT 源码输入；调用 export-plan bundle 里的 sourcePageForAot。
    fn source_page_for_aot(&mut self, request: &str) -> Result<String, String> {
        self.ensure_export()?;
        let Worker { context, .. } = self;
        context.with(|ctx| {
            ctx.globals()
                .set("__wx_source_request", request)
                .map_err(|error| format!("set source request: {}", describe(&ctx, error)))?;
            ctx.eval("WXExport.sourcePageForAot(__wx_source_request)")
                .map_err(|error| format!("sourcePageForAot: {}", describe(&ctx, error)))
        })
    }

    /// 装载共享编辑内核与导入组件 catalog，并安装 JS 分发函数。
    fn ensure_edit_core(&mut self) -> Result<(), String> {
        if self.edit_core {
            return Ok(());
        }
        let imported = self.aot_components.clone();
        let Worker { context, .. } = self;
        context.with(|ctx| -> Result<(), String> {
            ctx.eval::<(), _>(EDIT_CORE_JS)
                .map_err(|error| format!("load edit-core bundle: {}", describe(&ctx, error)))?;
            ctx.globals()
                .set("__wx_edit_components", imported)
                .map_err(|error| format!("set edit-core components: {}", describe(&ctx, error)))?;
            ctx.eval::<(), _>("WXEditCore.registerComponents(__wx_edit_components)")
                .map_err(|error| {
                    format!("register edit-core components: {}", describe(&ctx, error))
                })?;
            ctx.eval::<(), _>(EDIT_CORE_BRIDGE)
                .map_err(|error| format!("load edit-core bridge: {}", describe(&ctx, error)))?;
            Ok(())
        })?;
        self.edit_core = true;
        Ok(())
    }

    fn edit_core_call(&mut self, method: &str, request: &str) -> Result<String, String> {
        self.ensure_edit_core()?;
        let Worker { context, .. } = self;
        context.with(|ctx| -> Result<String, String> {
            ctx.globals()
                .set("__wx_edit_method", method)
                .map_err(|error| format!("set edit method: {}", describe(&ctx, error)))?;
            ctx.globals()
                .set("__wx_edit_payload", request)
                .map_err(|error| format!("set edit payload: {}", describe(&ctx, error)))?;
            ctx.eval::<String, _>("__wx_edit_call(__wx_edit_method, __wx_edit_payload)")
                .map_err(|error| format!("edit-core {method}: {}", describe(&ctx, error)))
        })
    }

    fn render_with(
        &mut self,
        snapshot: &str,
        title: Option<&str>,
        responsive: Option<&str>,
        tokens: Option<&str>,
    ) -> Result<RenderOutput, String> {
        self.ensure_server()?;
        let Worker {
            context,
            components,
            css_cache,
            ..
        } = self;
        context.with(|ctx| {
            render_in(
                &ctx, components, css_cache, snapshot, title, responsive, tokens,
            )
        })
    }

    fn export_with(
        &mut self,
        snapshot: &str,
        name: &str,
        route: &str,
        title: Option<&str>,
        responsive: Option<&str>,
        tokens: Option<&str>,
        navigation: Option<&str>,
    ) -> Result<Vec<(String, String)>, String> {
        self.ensure_export()?;
        self.ensure_server()?;
        let Worker {
            context,
            components,
            css_cache,
            ..
        } = self;
        context.with(|ctx| {
            export_in(
                &ctx, components, css_cache, snapshot, name, route, title, responsive, tokens,
                navigation,
            )
        })
    }

    /// Compile one imported component to client modules the editor can Blob-import.
    fn module(&mut self, name: &str, runtime_base: &str) -> Result<ModuleOutput, String> {
        if !runtime_base.ends_with('/')
            || !(runtime_base.starts_with('/') || runtime_base.starts_with("http"))
        {
            return Err("runtimeBase 必须是绝对 URL 且以 / 结尾".to_string());
        }
        let catalog = self
            .catalog
            .get(name)
            .ok_or_else(|| format!("没有这个组件：{name}"))?;
        if !catalog.imported {
            return Err(format!("{name} 是内置组件，不需要运行时模块"));
        }
        let catalog = catalog.catalog.clone();
        self.ensure_compiler()?;
        let base = runtime_base.to_string();
        let Worker {
            context,
            components,
            css_cache,
            ..
        } = self;
        let source = components
            .get(name)
            .ok_or_else(|| format!("没有这个组件：{name}"))?
            .clone();
        context.with(|ctx| {
            let (implementation, _) = compile_component(
                &ctx,
                &format!("{name}.svelte"),
                &source,
                CompileTarget::Client,
            )?;
            let implementation = rewrite_runtime_imports(&implementation, &base);
            let adapter_source = components::adapter_source(name, &catalog);
            let (adapter, _) = compile_component(
                &ctx,
                &format!("{name}.adapter.svelte"),
                &adapter_source,
                CompileTarget::Client,
            )?;
            let adapter = rewrite_runtime_imports(&adapter, &base);
            let css = page_css(&ctx, name, components, css_cache)?;
            Ok(ModuleOutput {
                implementation,
                adapter,
                css,
            })
        })
    }

    fn ensure_ui_pack_compiler(&mut self) -> Result<(), String> {
        if self.ui_pack_compiler {
            return Ok(());
        }
        let started = Instant::now();
        self.context.with(|ctx| {
            ctx.eval::<(), _>(UI_PACK_COMPILER_JS)
                .map_err(|error| format!("load UI pack compiler: {}", describe(&ctx, error)))
        })?;
        self.ui_pack_compiler = true;
        trace("ui-pack-compiler", started);
        Ok(())
    }

    fn ui_pack_compile(&mut self, input: &str) -> Result<String, String> {
        self.ensure_ui_pack_compiler()?;
        self.context.with(|ctx| {
            ctx.globals()
                .set("__wx_pack_input", input.to_string())
                .map_err(|error| format!("set UI pack input: {}", describe(&ctx, error)))?;
            ctx.eval::<String, _>("WebxuiUiPack.compilePack(globalThis.__wx_pack_input)")
                .map_err(|error| format!("compile UI pack: {}", describe(&ctx, error)))
        })
    }

    /// Compile a candidate package before it is written to the data dir.
    fn validate(&mut self, source: &str, catalog: &serde_json::Value) -> Result<(), String> {
        self.ensure_compiler()?;
        let Worker { context, .. } = self;
        let adapter_source = components::adapter_source("Imported", catalog);
        context.with(|ctx| {
            compile_component(&ctx, "Imported.svelte", source, CompileTarget::Server)?;
            compile_component(&ctx, "Imported.svelte", source, CompileTarget::Client)?;
            compile_component(
                &ctx,
                "Imported.adapter.svelte",
                &adapter_source,
                CompileTarget::Client,
            )?;
            Ok(())
        })
    }
}

fn set_tokens(ctx: &Ctx<'_>, tokens: Option<&str>) -> Result<(), String> {
    ctx.globals()
        .set("__wx_tokens", tokens.unwrap_or("null").to_string())
        .map_err(|error| format!("set tokens: {}", describe(ctx, error)))?;
    Ok(())
}

fn set_responsive(ctx: &Ctx<'_>, responsive: Option<&str>) -> Result<(), String> {
    let (ids, profile) = match responsive {
        Some(json) => {
            let value: serde_json::Value = serde_json::from_str(json)
                .map_err(|error| format!("解析响应式 profile: {error}"))?;
            let ids: Vec<String> = value
                .get("components")
                .and_then(serde_json::Value::as_object)
                .map(|components| components.keys().cloned().collect())
                .unwrap_or_default();
            (
                serde_json::to_string(&ids).map_err(|error| format!("序列化响应式 id: {error}"))?,
                json.to_string(),
            )
        }
        None => ("null".to_string(), "null".to_string()),
    };
    ctx.globals()
        .set("__wx_responsive", ids)
        .map_err(|error| format!("set responsive ids: {}", describe(ctx, error)))?;
    ctx.globals()
        .set("__wx_responsive_profile", profile)
        .map_err(|error| format!("set responsive profile: {}", describe(ctx, error)))?;
    Ok(())
}

fn render_in(
    ctx: &Ctx<'_>,
    components: &HashMap<String, String>,
    css_cache: &mut HashMap<String, String>,
    snapshot: &str,
    title: Option<&str>,
    responsive: Option<&str>,
    tokens: Option<&str>,
) -> Result<RenderOutput, String> {
    let started = Instant::now();
    let modules: Object<'_> = ctx
        .globals()
        .get("__WX_MODULES")
        .map_err(|error| format!("read __WX_MODULES: {}", describe(ctx, error)))?;

    ctx.globals()
        .set("__wx_snapshot", snapshot)
        .map_err(|error| format!("set snapshot: {}", describe(ctx, error)))?;
    set_responsive(ctx, responsive)?;
    set_tokens(ctx, tokens)?;
    let source: String = ctx
        .eval("WebxuiAot.compileSource(__wx_snapshot)")
        .map_err(|error| format!("compileSurface: {}", describe(ctx, error)))?;
    let data: String = ctx
        .eval("WebxuiAot.compileData(__wx_snapshot)")
        .map_err(|error| format!("compileData: {}", describe(ctx, error)))?;
    let component: String = ctx
        .eval("WebxuiAot.compileComponentName(__wx_snapshot)")
        .map_err(|error| format!("compileComponentName: {}", describe(ctx, error)))?;
    let used: String = ctx
        .eval("WebxuiAot.compileComponents(__wx_snapshot)")
        .map_err(|error| format!("compileComponents: {}", describe(ctx, error)))?;

    let (page_js, _page_css) = compile_component(
        ctx,
        &format!("{component}.svelte"),
        &source,
        CompileTarget::Server,
    )?;
    let page_js = rewrite_server_imports(&page_js);
    // A stable name keeps the module registry bounded; the page module is
    // re-declared and re-evaluated on every render.
    let module_name = format!("page:{component}");
    modules
        .set(module_name.clone(), page_js.clone())
        .map_err(|error| format!("register page: {}", describe(ctx, error)))?;

    let module = Module::declare(ctx.clone(), module_name, page_js)
        .map_err(|error| format!("declare page: {}", describe(ctx, error)))?;
    let (module, promise) = module
        .eval()
        .map_err(|error| format!("eval page: {}", describe(ctx, error)))?;
    promise
        .finish::<()>()
        .map_err(|error| format!("page promise: {}", describe(ctx, error)))?;
    let page: Function<'_> = module
        .get("default")
        .map_err(|error| format!("read page component: {}", describe(ctx, error)))?;

    ctx.globals()
        .set("__wx_page", page)
        .map_err(|error| format!("set page: {}", describe(ctx, error)))?;
    ctx.globals()
        .set("__wx_data", data)
        .map_err(|error| format!("set data: {}", describe(ctx, error)))?;
    let rendered: Object<'_> = ctx
        .eval(
            "(function () {\n\
               const data = JSON.parse(__wx_data);\n\
               const noop = () => {};\n\
               const out = __wx_render(__wx_page, { props: { data, onAction: noop, onFunctionCall: noop } });\n\
               return { head: out.head, body: out.body };\n\
             })()",
        )
        .map_err(|error| format!("render: {}", describe(ctx, error)))?;
    let body: String = rendered
        .get("body")
        .map_err(|error| format!("read body: {}", describe(ctx, error)))?;

    // 预置样式必须进 CSS 文件本身：导出站点只链接 p-<page>.css，不再有内联 <style>。
    // 其中 wx-island{display:contents} 让岛像透明包裹层，按钮等直接参与父级 flex，
    // 否则导出后岛元素成了 flex item，组件被挤成内容宽度（预览正常、AOT 变窄）。
    let mut css = format!(
        "{PAGE_PRELUDE_CSS}\n{BASE_CSS}\n{}",
        page_css(ctx, &used, components, css_cache)?
    );
    if tokens.is_some() {
        let theme: String = ctx
            .eval("WebxuiAot.themeCssFor(__wx_tokens)")
            .map_err(|error| format!("生成变量 CSS: {}", describe(ctx, error)))?;
        if !theme.is_empty() {
            css.push('\n');
            css.push_str(&theme);
        }
    }
    if responsive.is_some() {
        let sidecar: String = ctx
            .eval("WebxuiAot.responsiveCssFor(__wx_snapshot, __wx_responsive_profile)")
            .map_err(|error| format!("生成响应式 CSS: {}", describe(ctx, error)))?;
        if !sidecar.is_empty() {
            css.push('\n');
            css.push_str(&sidecar);
        }
    }
    let css_missing = scoped_classes(&body)
        .into_iter()
        .filter(|token| !css.contains(token))
        .count();
    let title = title
        .map(str::to_string)
        .or_else(|| snapshot_title(snapshot))
        .unwrap_or_else(|| component.clone());
    let html = document(&title, &css, &body);
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let css_text = css.clone();
    Ok(RenderOutput {
        css_text,
        css_bytes: css.len(),
        body_bytes: body.len(),
        body: body.clone(),
        html,
        title,
        components: used,
        css_missing,
        ms,
    })
}

/// 导出一页：算岛计划 → 带占位 SSR → 组装产物文件。
fn export_in(
    ctx: &Ctx<'_>,
    components: &HashMap<String, String>,
    css_cache: &mut HashMap<String, String>,
    snapshot: &str,
    name: &str,
    route: &str,
    title: Option<&str>,
    responsive: Option<&str>,
    tokens: Option<&str>,
    navigation: Option<&str>,
) -> Result<Vec<(String, String)>, String> {
    ctx.globals()
        .set("__wx_snapshot", snapshot)
        .map_err(|error| format!("set snapshot: {}", describe(ctx, error)))?;
    let plan: String = ctx
        .eval("WXExport.planForSnapshot(__wx_snapshot)")
        .map_err(|error| format!("导出计划失败: {}", describe(ctx, error)))?;
    // aot-bundle 读的是「岛提示数组」，而 planForSnapshot 返回的是对象。
    // 岛 id 必须和 assemblePage 的清单键一致（都带页面名）：SSR 占位上的
    // data-id 与 #wx-islands 对不上时 loader 会静默跳过，页面就永远没有交互。
    let plan_value: serde_json::Value =
        serde_json::from_str(&plan).map_err(|error| format!("解析导出计划: {error}"))?;
    let hints = plan_value
        .get("islands")
        .and_then(serde_json::Value::as_array)
        .map(|islands| {
            serde_json::Value::Array(
                islands
                    .iter()
                    .map(|island| {
                        let mut island = island.clone();
                        if let Some(id) = island.get("id").and_then(serde_json::Value::as_str) {
                            let namespaced = format!("{name}:{id}");
                            if let Some(object) = island.as_object_mut() {
                                object.insert(
                                    "id".to_string(),
                                    serde_json::Value::String(namespaced),
                                );
                            }
                        }
                        island
                    })
                    .collect(),
            )
        })
        .unwrap_or_else(|| serde_json::json!([]))
        .to_string();
    ctx.globals()
        .set("__wx_islands", hints.as_str())
        .map_err(|error| format!("set islands: {}", describe(ctx, error)))?;

    let output = render_in(
        ctx, components, css_cache, snapshot, title, responsive, tokens,
    )?;

    let meta = serde_json::json!({
        "name": name,
        "route": route,
        "title": output.title,
    })
    .to_string();
    let request = serde_json::json!({
        "snapshot": snapshot,
        "responsive": responsive,
        "plan": plan,
        "body": output.body,
        "css": output.css_text,
        "page": serde_json::from_str::<serde_json::Value>(&meta).unwrap_or_default(),
        "assets": {
            "runtime": "assets/wx-runtime.js",
            "helpers": "assets/wx-helpers.js",
            "boot": "assets/wx-boot.js",
            "loader": "assets/wx-loader.js",
        },
        // 岛 chunk 里的 r("wx/<Name>") 需要每个组件的客户端模块。
        "components": components,
        "navigation": navigation,
    })
    .to_string();
    ctx.globals()
        .set("__wx_export_request", request.as_str())
        .map_err(|error| format!("set request: {}", describe(ctx, error)))?;

    let files_json: String = ctx
        .eval("WXExport.assemblePage(JSON.parse(__wx_export_request))")
        .map_err(|error| format!("组装产物失败: {}", describe(ctx, error)))?;

    let parsed: Vec<serde_json::Value> =
        serde_json::from_str(&files_json).map_err(|error| format!("解析产物清单: {error}"))?;
    Ok(parsed
        .into_iter()
        .filter_map(|value| {
            let path = value.get("path")?.as_str()?.to_string();
            let content = value.get("content")?.as_str()?.to_string();
            Some((path, content))
        })
        .collect())
}

enum CompileTarget {
    Client,
    Server,
}

impl CompileTarget {
    fn generate(self) -> &'static str {
        match self {
            Self::Client => "client",
            Self::Server => "server",
        }
    }
}

/// Compile one `.svelte` source with Svelte's compiler inside QuickJS.
/// Returns `(js, css)`.
fn compile_component(
    ctx: &Ctx<'_>,
    filename: &str,
    source: &str,
    target: CompileTarget,
) -> Result<(String, String), String> {
    let code = format!(
        "(function (source, filename, generate) {{\n\
           try {{\n\
             const result = svelte.compile(source, {{ generate: generate, filename: filename }});\n\
             return {{ ok: true, code: result.js.code,\n\
                      css: result.css ? result.css.code : \"\" }};\n\
           }} catch (error) {{\n\
             return {{ ok: false, message: String((error && error.message) || error),\n\
                      name: String((error && error.name) || \"\") }};\n\
           }}\n\
         }})({}, {}, {})",
        js_string(source),
        js_string(filename),
        js_string(target.generate()),
    );
    let object: Object<'_> = ctx
        .eval(code)
        .map_err(|error| format!("compile wrapper: {}", describe(ctx, error)))?;
    let ok: bool = object
        .get("ok")
        .map_err(|error| format!("read compile result: {}", describe(ctx, error)))?;
    if !ok {
        let name: String = object.get("name").unwrap_or_default();
        let message: String = object.get("message").unwrap_or_default();
        return Err(format!("{name}: {message}"));
    }
    let code: String = object
        .get("code")
        .map_err(|error| format!("read compiled code: {}", describe(ctx, error)))?;
    let css: String = object.get("css").unwrap_or_default();
    Ok((code, css))
}

/// Per-page CSS: walk the components the snapshot actually uses (including
/// nested component imports), compile those for the client, and sum their
/// scoped CSS. Cached across renders.
fn page_css(
    ctx: &Ctx<'_>,
    used: &str,
    components: &HashMap<String, String>,
    cache: &mut HashMap<String, String>,
) -> Result<String, String> {
    let roots: Vec<String> = used
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    let mut css = String::new();
    for name in component_closure(&roots, components)? {
        if let Some(cached) = cache.get(&name) {
            css.push_str(cached);
            continue;
        }
        let source = components
            .get(&name)
            .ok_or_else(|| format!("unknown component: {name}"))?;
        let (_js, component_css) = compile_component(
            ctx,
            &format!("{name}.svelte"),
            source,
            CompileTarget::Client,
        )?;
        // Cache the exact block that is appended, so a warm render is
        // byte-identical to a cold one.
        let block = format!("{component_css}\n");
        cache.insert(name, block.clone());
        css.push_str(&block);
    }
    Ok(css)
}

/// Component dependency closure from Svelte imports (`./Calendar.svelte`,
/// `../components/Calendar.svelte`).
fn component_closure(
    roots: &[String],
    components: &HashMap<String, String>,
) -> Result<Vec<String>, String> {
    let mut seen = HashSet::new();
    let mut order = Vec::new();
    let mut stack: Vec<String> = roots.to_vec();
    while let Some(name) = stack.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let source = components
            .get(&name)
            .ok_or_else(|| format!("unknown component: {name}"))?;
        for dep in svelte_component_imports(source) {
            if !seen.contains(&dep) {
                stack.push(dep);
            }
        }
        order.push(name);
    }
    Ok(order)
}

fn svelte_component_imports(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in source.lines() {
        let Some(end) = line.find(".svelte\"") else {
            continue;
        };
        let Some(start) = line[..end].rfind('"') else {
            continue;
        };
        let spec = &line[start + 1..end + ".svelte".len()];
        if !(spec.starts_with("./") || spec.starts_with("../components/")) {
            continue;
        }
        if let Some(name) = spec
            .rsplit('/')
            .next()
            .and_then(|name| name.strip_suffix(".svelte"))
        {
            out.push(name.to_string());
        }
    }
    out
}

fn scoped_classes(html: &str) -> Vec<&str> {
    let mut classes = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("class=\"") {
        let value_start = start + "class=\"".len();
        let Some(end) = rest[value_start..].find('"') else {
            break;
        };
        let value = &rest[value_start..value_start + end];
        classes.extend(
            value
                .split_whitespace()
                .filter(|token| token.starts_with("svelte-")),
        );
        rest = &rest[value_start + end + 1..];
    }
    classes
}

fn snapshot_title(snapshot: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(snapshot).ok()?;
    let title = value.get("dataModel")?.get("title")?.as_str()?;
    (!title.is_empty()).then(|| title.to_string())
}

fn document(title: &str, css: &str, body: &str) -> String {
    format!(
        "<!doctype html>\n\
         <html lang=\"zh-CN\">\n\
         <head>\n\
         <meta charset=\"UTF-8\" />\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\" />\n\
         <title>{}</title>\n\
         <style>{}</style>\n\
         </head>\n\
         <body>\n\
         <div id=\"app\">{}</div>\n\
         </body>\n\
         </html>\n",
        escape_html(title),
        css,
        body,
    )
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

struct WebxuiResolver;

impl Resolver for WebxuiResolver {
    fn resolve<'js>(
        &mut self,
        _ctx: &Ctx<'js>,
        base: &str,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        if matches!(name, "svelte/server" | "svelte/internal/server") {
            return Ok(SERVER_MODULE.to_string());
        }
        if name == "svelte" {
            return Ok(SERVER_SHIM_MODULE.to_string());
        }
        // Component helper modules (`src/components/*.ts`) are plain ESM under
        // `helpers:<path>`; components reach them with relative specifiers.
        if name.starts_with('.') {
            if base.starts_with("component:") {
                return Ok(format!(
                    "helpers:{}",
                    resolve_relative_path("components", name, false)
                ));
            }
            if let Some(path) = base.strip_prefix("helpers:") {
                return Ok(format!(
                    "helpers:{}",
                    resolve_relative_path(path, name, true)
                ));
            }
        }
        Ok(name.to_string())
    }
}

/// Resolve a relative specifier against a module path. When `base_is_file` is
/// true the last segment is the module filename and is replaced; otherwise the
/// base is a directory (components' helpers live next to `src/components`).
fn resolve_relative_path(base: &str, name: &str, base_is_file: bool) -> String {
    let mut parts: Vec<&str> = base.split('/').filter(|part| !part.is_empty()).collect();
    if base_is_file {
        parts.pop();
    }
    for segment in name.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

struct WebxuiLoader;

impl Loader for WebxuiLoader {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js, Declared>> {
        let source_fn: Function<'js> = ctx.globals().get("__wxModuleSource")?;
        let source: String = source_fn.call((name,))?;
        Module::declare(ctx.clone(), name, source)
    }
}

/// Svelte component imports are emitted as `"../components/X.svelte"` (pages)
/// or `"./X.svelte"` (components importing components). Point both at the
/// stable `component:X` module names the loader serves.
/// Rewrite the bare Svelte specifiers a compiled component imports to the
/// editor's stable runtime entry URLs. The editor builds those entries in the
/// same Vite pass, so they share one Svelte runtime instance.
fn rewrite_runtime_imports(code: &str, base: &str) -> String {
    let mut out = code.to_string();
    for (specifier, target) in [
        ("svelte/internal/client", "svelte-internal-client.js"),
        (
            "svelte/internal/init-operations",
            "svelte-internal-init-operations.js",
        ),
        (
            "svelte/internal/disclose-version",
            "svelte-internal-disclose-version.js",
        ),
        ("svelte/internal", "svelte-internal.js"),
        ("svelte-a2ui", "svelte-a2ui.js"),
        ("webxui/runtime", "webxui-runtime.js"),
        ("svelte", "svelte.js"),
    ] {
        for quote in ['"', '\''] {
            out = out.replace(
                &format!("{quote}{specifier}{quote}"),
                &format!("{quote}{base}{target}{quote}"),
            );
        }
    }
    out
}

fn rewrite_server_imports(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    for line in code.lines() {
        let mut rewritten = line.to_string();
        if let Some(end) = line.find(".svelte\"") {
            if let Some(start) = line[..end].rfind('"') {
                let spec = &line[start + 1..end + ".svelte".len()];
                if spec.starts_with("./") || spec.starts_with("../components/") {
                    if let Some(name) = spec.rsplit('/').next() {
                        if let Some(name) = name.strip_suffix(".svelte") {
                            rewritten = line
                                .replace(&format!("\"{spec}\""), &format!("\"component:{name}\""));
                        }
                    }
                }
            }
        }
        out.push_str(&rewritten);
        out.push('\n');
    }
    out
}

fn describe(ctx: &Ctx<'_>, error: JsError) -> String {
    match error {
        JsError::Exception => {
            let value = ctx.catch();
            let text = value
                .as_object()
                .and_then(|object| object.get::<_, String>("message").ok())
                .or_else(|| value.as_string().and_then(|s| s.to_string().ok()))
                .unwrap_or_else(|| "exception".to_string());
            text
        }
        other => other.to_string(),
    }
}

fn js_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            other if (other as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", other as u32));
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn dev_paths(data: PathBuf) -> components::Paths {
        components::Paths {
            web: Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("package")
                .join("payload")
                .join("web"),
            data,
        }
    }

    fn test_engine() -> Engine {
        Engine::spawn(dev_paths(
            std::env::temp_dir().join(format!("webxui-test-{}", std::process::id())),
        ))
        .expect("engine thread")
    }

    #[test]
    fn precompiled_component_clients_cover_the_builtins() {
        let map: HashMap<String, serde_json::Value> =
            serde_json::from_str(COMPONENT_CLIENT_JSON).expect("component client map");
        assert!(map.len() >= 60, "内置组件预编译表不应为空");
        for (name, entry) in &map {
            let code = entry
                .get("code")
                .and_then(|value| value.as_str())
                .unwrap_or("");
            assert!(!code.is_empty(), "{name} 的预编译代码为空");
        }
    }

    #[test]
    fn ui_pack_compiler_runs_in_quickjs() {
        let engine = test_engine();
        let input = serde_json::json!({
            "files": {
                "entry.ts": "import { label } from \"./helper.ts\";\ninterface Demo { value: string }\nconst demo: Demo = { value: label };\nexport const result: Demo = demo;\n",
                "helper.ts": "export const label: string = \"pack\";\n",
                "Card.svelte": "<script lang=\"ts\">\n  let { title = \"Card\" }: { title?: string } = $props();\n</script>\n<div>{title}</div>\n"
            },
            "pack": {
                "format": "webxui-ui-pack/1",
                "id": "demo",
                "version": "1.2.3",
                "catalog": {
                    "components": {
                        "Card": {
                            "props": { "title": { "type": "string" } },
                            "implementation": { "web": "Card" }
                        }
                    }
                },
                "platforms": {
                    "web": {
                        "modules": { "Card": "Card.svelte" },
                        "entry": "entry.ts"
                    }
                }
            },
            "runtimeBase": "http://127.0.0.1:9/rt/",
            "pluginId": "demo-plugin"
        });
        let output = engine
            .ui_pack_compile(&input.to_string())
            .expect("compile UI pack");
        let value: serde_json::Value = serde_json::from_str(&output).expect("compile result JSON");
        assert_eq!(value["id"], "demo");
        assert_eq!(value["version"], "1.2.3");
        assert_eq!(value["pluginId"], "demo-plugin");
        let card = value["modules"]["Card"]["code"].as_str().expect("Card module");
        assert!(card.contains("http://127.0.0.1:9/rt/svelte"));
        let entry = value["entry"]["code"].as_str().expect("entry module");
        assert!(entry.contains("demo"));
        assert!(entry.contains("data:text/javascript"));
        assert!(value["cacheKey"].as_str().unwrap_or("").starts_with("ui-pack:demo-plugin:demo:1.2.3:"));
    }

    #[test]
    fn export_helpers_only_include_referenced_namespaces() {
        assert_eq!(helper_parts().len(), 47, "47 个 helpers 命名空间都要有分包");
        let files = vec![(
            "assets/p-test-anchor.js".to_string(),
            "r(\"wx/helpers/layout\"); r(\"wx/helpers/style\");".to_string(),
        )];
        let bundle = helpers_for_export(&files).expect("subset");
        assert!(bundle.contains("wx/helpers/layout"));
        assert!(bundle.contains("wx/helpers/style"));
        assert!(!bundle.contains("wx/helpers/markdown"));
    }

    #[test]
    fn unknown_helper_namespace_falls_back_to_full_bundle() {
        let files = vec![(
            "assets/p-test-anchor.js".to_string(),
            "r(\"wx/helpers/not-a-real-helper\");".to_string(),
        )];
        assert!(helpers_for_export(&files).is_none());
    }

    #[test]
    fn listing_components_does_not_boot_the_worker() {
        let engine = test_engine();
        let list = engine.list().expect("list");
        assert!(list.components > 0);
        assert!(
            !engine.status().ready,
            "listing components must not create the QuickJS worker"
        );
    }

    #[test]
    fn warming_early_keeps_rendering_correct() {
        let engine = test_engine();
        engine.warm(false).expect("warm the compiler");
        engine.warm(true).expect("warm the SSR tier");
        assert!(
            engine.status().server_ready,
            "warm(true) must finish the tier"
        );
        let output = engine
            .render(page("services").expect("services").snapshot, None)
            .expect("render after warm");
        assert!(output.html.contains("服务概览"));
        assert_eq!(output.css_missing, 0);
    }

    #[test]
    fn renders_the_contact_form_snapshot_without_node() {
        let engine = test_engine();
        let page = page("contact-form").expect("contact-form page");
        let output = engine.render(page.snapshot, None).expect("render");
        assert!(output.title.contains("联系我们"), "title: {}", output.title);
        assert!(output.html.contains("联系我们"));
        assert!(output.html.contains("<div id=\"app\">"));
        assert!(output.html.contains("svelte-"), "scoped classes expected");
        assert_eq!(output.css_missing, 0, "tree-shaken CSS lost scoped classes");
        assert!(
            output.components.contains("Button"),
            "{}",
            output.components
        );
        assert!(output.ms > 0.0);
    }

    #[test]
    fn renders_an_inline_snapshot_and_custom_title() {
        let engine = test_engine();
        let snapshot = r#"{
          "surfaceId": "tiny",
          "catalogId": "https://webxui.dev/catalogs/webxui/v1",
          "dataModel": { "title": "内联快照" },
          "components": [
            { "id": "root", "component": "Column", "children": ["text"] },
            { "id": "text", "component": "Text", "text": { "path": "/title" } }
          ]
        }"#;
        let output = engine.render(snapshot, Some("自定义标题")).expect("render");
        assert_eq!(output.title, "自定义标题");
        assert!(output.html.contains("内联快照"));
        assert!(output.html.contains("<title>自定义标题</title>"));
    }

    #[test]
    fn bad_snapshot_returns_an_error_instead_of_panicking() {
        let engine = test_engine();
        let error = engine.render("{}", None).expect_err("must fail");
        assert!(!error.is_empty());
        let output = engine
            .render(page("services").expect("services").snapshot, None)
            .expect("render after failure");
        assert!(output.html.contains("服务概览"));
    }

    #[test]
    fn rendering_the_same_page_twice_is_stable() {
        let engine = test_engine();
        let page = page("chat-card").expect("chat-card page");
        let first = engine.render(page.snapshot, None).expect("first render");
        let second = engine.render(page.snapshot, None).expect("second render");
        assert_eq!(first.html, second.html, "same snapshot, same document");
        assert_eq!(second.css_missing, 0);
    }

    /// 装一个导入组件包；返回它的数据目录，供渲染/导出测试复用。
    fn install_status_pill(tag: &str) -> components::Paths {
        let dir = std::env::temp_dir().join(format!("webxui-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let entry = r#"<script>
  let { label = "ok" } = $props();
</script>
<span class="wx-imported-pill">{label}</span>
<style>.wx-imported-pill { color: rgb(21, 128, 61); }</style>
"#;
        let manifest = serde_json::json!({
            "format": components::PACKAGE_FORMAT,
            "name": "StatusPill",
            "title": "状态徽标",
            "catalog": {
                "props": { "label": { "type": "string", "required": true } },
                "slots": {}
            },
            "entry": "StatusPill.svelte"
        });
        let package = components::Package {
            name: "StatusPill".to_string(),
            title: "状态徽标".to_string(),
            description: None,
            catalog: manifest["catalog"].clone(),
            source: entry.to_string(),
            files: [
                (
                    "component.json".to_string(),
                    manifest.to_string().into_bytes(),
                ),
                ("StatusPill.svelte".to_string(), entry.as_bytes().to_vec()),
            ]
            .into_iter()
            .collect(),
        };
        let paths = dev_paths(dir);
        components::install(&paths, &package).expect("install");
        paths
    }

    #[test]
    fn exported_site_wires_islands_to_component_modules() {
        let engine = test_engine();
        let contact = page("contact-form").expect("contact-form");
        let files: HashMap<String, String> = engine
            .export_page(contact.snapshot, "contact-form", "/", None)
            .expect("export")
            .into_iter()
            .collect();
        let html = files.get("index.html").expect("index.html");
        // 岛的 data-id 必须和 #wx-islands 的键一致，否则 loader 静默跳过、页面永远没交互。
        assert!(
            html.contains("data-id=\"contact-form:i1\""),
            "island placeholder ids are not namespaced"
        );
        assert!(
            html.contains("\"contact-form:i1\":{\"chunk\""),
            "manifest keys must match the placeholder data-id"
        );
        let anchor = files
            .iter()
            .find(|(path, _)| path.contains("-anchor"))
            .map(|(_, content)| content)
            .expect("anchor chunk");
        // 岛的 r("wx/TextField") 必须有注册者，否则运行时抛「模块未注册」。
        assert!(
            anchor.contains("__wx.define(\"wx/TextField\""),
            "component modules are missing from the anchor chunk"
        );
    }

    #[test]
    fn exported_site_carries_project_theme_css() {
        let engine = test_engine();
        let contact = page("contact-form").expect("contact-form");
        let tokens = serde_json::json!({
            "$schema": "webxui/tokens-2",
            "version": 2,
            "name": "test-theme",
            "breakpoints": {},
            "defaultTheme": "light",
            "collections": [{
                "id": "color",
                "token": "color",
                "css": "color",
                "modes": ["light", "dark"],
                "default": "light",
                "variables": {
                    "bg": { "type": "color", "values": { "light": "#ffffff", "dark": "#000000" } }
                }
            }],
            "themes": {
                "light": { "color": "light", "colorScheme": "light" },
                "dark": { "color": "dark", "colorScheme": "dark" }
            }
        })
        .to_string();
        let files: HashMap<String, String> = engine
            .export_page_with(
                contact.snapshot,
                "theme-contact",
                "/",
                None,
                None,
                Some(tokens.as_str()),
                None,
            )
            .expect("theme export")
            .into_iter()
            .collect();
        let css = files
            .iter()
            .find(|(path, _)| path.ends_with(".css") && path.contains("theme-contact"))
            .map(|(_, content)| content)
            .expect("page css");
        assert!(
            css.contains("--wx-color-bg: #ffffff"),
            "light theme vars missing"
        );
        assert!(
            css.contains(r#"[data-theme="dark"]"#),
            "dark theme block missing"
        );
        assert!(
            css.contains("--wx-color-bg: #000000"),
            "dark theme value missing"
        );
    }

    #[test]
    fn exported_site_can_enable_soft_document_navigation() {
        let engine = test_engine();
        let contact = page("contact-form").expect("contact-form");
        let files: HashMap<String, String> = engine
            .export_page_with(
                contact.snapshot,
                "spa-contact",
                "/",
                None,
                None,
                None,
                Some("soft-document"),
            )
            .expect("spa export")
            .into_iter()
            .collect();
        let html = files.get("index.html").expect("index.html");
        assert!(
            html.contains(r#"data-wx-nav="soft-document""#),
            "soft navigation mode is not written to the document root"
        );
        assert!(
            html.contains("data-wx-swap") || html.contains("wx-boot.js"),
            "soft navigation boot is missing"
        );
    }

    #[test]
    fn exported_site_carries_responsive_sidecar() {
        let engine = test_engine();
        let contact = page("contact-form").expect("contact-form");
        let responsive = serde_json::json!({
            "version": 1,
            "breakpoints": { "tablet": 899, "mobile": 639 },
            "components": { "root": { "tablet": { "gap": 4 } } }
        })
        .to_string();
        let files: HashMap<String, String> = engine
            .export_page_with(
                contact.snapshot,
                "responsive-contact",
                "/",
                None,
                Some(responsive.as_str()),
                None,
                None,
            )
            .expect("responsive export")
            .into_iter()
            .collect();
        let html = files.get("index.html").expect("index.html");
        assert!(
            html.contains(r#"data-wx-r="root""#),
            "responsive component root is not tagged in SSR output"
        );
        let css = files
            .iter()
            .find(|(path, _)| path.ends_with(".css") && path.contains("responsive-contact"))
            .map(|(_, content)| content)
            .expect("page css");
        assert!(
            css.contains("@media (max-width: 899px)"),
            "sidecar media rule missing"
        );
        assert!(
            css.contains(r#"[data-wx-r="root"]"#),
            "sidecar selector missing"
        );
    }

    /// 回归：插件里的 AOT catalog 是生成产物（assets/aot-bundle.js）。改了
    /// WebXUI catalog 却没重新生成时，编辑器能编辑、一导出就报「没有声明 prop」。
    /// 这里用 Button.label 当探针：catalog 过期时 compileSurface 会直接失败。
    #[test]
    fn bundled_catalog_knows_current_component_props() {
        let engine = test_engine();
        let snapshot = serde_json::json!({
            "surfaceId": "button-label",
            "catalogId": "https://webxui.dev/catalogs/webxui/v1",
            "dataModel": { "rows": [{ "name": "第一行" }, { "name": "第二行" }] },
            "components": [
                { "id": "root", "component": "Column", "children": ["save", "list", "dialog"] },
                {
                    "id": "save",
                    "component": "Button",
                    "label": "保存",
                    "action": { "event": { "name": "save" } }
                },
                {
                    "id": "list",
                    "component": "VirtualList",
                    "itemHeight": 32,
                    "height": 160,
                    "children": { "path": "/rows", "componentId": "row-tpl" }
                },
                { "id": "row-tpl", "component": "Text", "text": { "path": "$item/name" } },
                {
                    "id": "dialog",
                    "component": "Modal",
                    "title": "提示",
                    "trigger": "dialog-trigger",
                    "content": "dialog-content"
                },
                { "id": "dialog-trigger", "component": "Text", "text": "打开对话框" },
                { "id": "dialog-content", "component": "Text", "text": "对话框内容" }
            ]
        })
        .to_string();
        let files: HashMap<String, String> = engine
            .export_page(&snapshot, "button-label", "/", None)
            .expect("catalog 里没有 Button.label：先重新生成 assets/aot-bundle.js")
            .into_iter()
            .collect();
        let html = files.get("index.html").expect("index.html");
        assert!(
            html.contains("保存"),
            "Button.label 没有渲染进导出的 HTML，检查 server-helpers.js 是否同步更新"
        );
        assert!(
            html.contains("第一行"),
            "VirtualList 模板没有渲染进导出的 HTML，AOT 的模板槽位可能又坏了"
        );
        assert!(
            html.contains("打开对话框"),
            "Modal 的 trigger 没有渲染，组件 helper 依赖图可能在 declare page 阶段就断了"
        );
    }

    #[test]
    fn export_plan_accepts_imported_components() {
        let paths = install_status_pill("export-imported");
        let engine = Engine::spawn(paths).expect("engine thread");
        let snapshot = serde_json::json!({
            "surfaceId": "imported-page",
            "catalogId": "https://webxui.dev/catalogs/webxui/v1",
            "dataModel": { "label": "已导入" },
            "components": [
                { "id": "root", "component": "Column", "children": ["pill", "field"] },
                { "id": "pill", "component": "StatusPill", "label": { "path": "/label" } },
                { "id": "field", "component": "TextField", "label": "名字", "value": { "path": "/label" } }
            ]
        })
        .to_string();
        let files: HashMap<String, String> = engine
            .export_page(&snapshot, "imported-page", "/", Some("导入组件"))
            .expect("export with an imported component")
            .into_iter()
            .collect();
        assert!(files.contains_key("index.html"));
        let anchor = files
            .iter()
            .find(|(path, _)| path.contains("-anchor"))
            .map(|(_, content)| content)
            .expect("anchor chunk");
        // 导入组件的客户端模块也要进 chunk，否则 r("wx/StatusPill") 直接抛。
        assert!(
            anchor.contains("__wx.define(\"wx/StatusPill\""),
            "imported component module is missing from the anchor chunk"
        );
        // 写盘：浏览器验收用（hydrate 成功才说明导出站点真有交互）。
        let out = std::env::temp_dir().join("webxui-export-imported-out");
        let _ = fs::remove_dir_all(&out);
        for (path, content) in &files {
            let target = out.join(path);
            if let Some(parent) = target.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(target, content);
        }
    }

    #[test]
    fn imported_component_renders_in_ssr_and_compiles_for_the_browser() {
        let paths = install_status_pill("imported");

        let engine = Engine::spawn(paths).expect("engine thread");
        let snapshot = serde_json::json!({
            "surfaceId": "imported",
            "catalogId": "https://webxui.dev/catalogs/webxui/v1",
            "dataModel": { "label": "已导入" },
            "components": [
                { "id": "root", "component": "StatusPill", "label": { "path": "/label" } }
            ]
        });
        let output = engine
            .render(&snapshot.to_string(), None)
            .expect("render imported");
        assert!(output.html.contains("已导入"), "{}", output.html);
        assert!(output.html.contains("wx-imported-pill"));
        assert!(output.components.contains("StatusPill"));
        assert_eq!(output.css_missing, 0);

        let module = engine
            .module("StatusPill", "http://127.0.0.1/editor/rt/")
            .expect("component module");
        assert!(module.implementation.contains("svelte-internal-client.js"));
        assert!(module.adapter.contains("__IMPL__"));
        assert!(module.adapter.contains("webxui-runtime.js"));
        assert!(module.css.contains("wx-imported-pill"));
    }


    fn write_test_file(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        fs::write(path, content).expect("write");
    }

    fn install_aot_pack(ssr: bool, browser_only: bool) -> PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "webxui-aot-pack-plugin-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let plugin = root.join("alpha");
        let version = plugin.join("1.0.0");
        write_test_file(&plugin.join("current"), "1.0.0");
        write_test_file(&plugin.join("enabled"), "");
        write_test_file(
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
        write_test_file(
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
                        }
                    }
                },
                "platforms": {
                    "web": {
                        "modules": { "PackCard": "components/PackCard.svelte" },
                        "entry": "entry.ts",
                        "ssr": ssr
                    }
                }
            })
            .to_string(),
        );
        let card_source = if browser_only {
            r#"<script lang="ts">
  import Row from "./Row.svelte";
  import { labelOf } from "./label.ts";
  let { label = "card" } = $props();
  const href = new URL("pack.css", document.baseURI).href;
</script>
<div class="pack-card"><a href={href}><Row text={labelOf(label)} /></a></div>
"#
        } else {
            r#"<script lang="ts">
  import Row from "./Row.svelte";
  import { labelOf } from "./label.ts";
  let { label = "card" } = $props();
</script>
<div class="pack-card"><Row text={labelOf(label)} /></div>
"#
        };
        write_test_file(&pack.join("components/PackCard.svelte"), card_source);
        write_test_file(
            &pack.join("components/Row.svelte"),
            "<script>\n  let { text = \"\" } = $props();\n</script>\n<span class=\"pack-row\">{text}</span>\n",
        );
        write_test_file(
            &pack.join("components/label.ts"),
            "export function labelOf(value: string): string { return value.toUpperCase(); }\n",
        );
        write_test_file(&pack.join("entry.ts"), "export const ready: boolean = true;\n");
        root
    }

    #[test]
    fn aot_export_includes_ui_pack_components_and_helpers() {
        let root = install_aot_pack(false, true);
        let paths = dev_paths(std::env::temp_dir().join(format!(
            "webxui-aot-pack-data-{}",
            std::process::id()
        )));
        let plugin_root = root.clone();
        let files = std::thread::Builder::new()
            .name("webxui-aot-pack-test".to_string())
            .stack_size(32 * 1024 * 1024)
            .spawn(move || -> Result<Vec<(String, String)>, String> {
                let mut worker = Worker::new_with_plugins(&paths, Some(plugin_root))?;
                assert!(
                    worker.client_only_components.iter().any(|name| name == "PackCard"),
                    "pack component should be client-only: {:?}",
                    worker.client_only_components
                );
                let snapshot = serde_json::json!({
                    "surfaceId": "pack-page",
                    "catalogId": "https://webxui.dev/catalogs/webxui/v1",
                    "dataModel": { "label": "aot" },
                    "components": [
                        { "id": "root", "component": "Column", "children": ["card", "field"] },
                        { "id": "card", "component": "PackCard", "label": { "path": "/label" } },
                        { "id": "field", "component": "TextField", "label": "名字", "value": { "path": "/label" } }
                    ]
                });
                worker.export_with(
                    &snapshot.to_string(),
                    "pack-page",
                    "/",
                    Some("Pack AOT"),
                    None,
                    None,
                    None,
                )
            })
            .expect("spawn export thread")
            .join()
            .expect("export thread");
        let _ = fs::remove_dir_all(&root);
        let files = files.expect("export with UI pack component");
        let html = files
            .iter()
            .find(|(path, _)| path.ends_with(".html"))
            .map(|(_, content)| content)
            .expect("html file");
        assert!(
            !html.contains("class=\"pack-card\""),
            "ssr:false pack component must not be SSR'd: {html}"
        );
        assert!(
            html.contains("data-strategy=\"only\""),
            "pack island should be client-only: {html}"
        );
        let script: String = files
            .iter()
            .filter(|(path, _)| path.ends_with(".js"))
            .map(|(_, content)| content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            script.contains("__wx.define(\"wx/PackCard\""),
            "pack component module is missing from the exported scripts: {:?}",
            files.iter().map(|(path, _)| path).collect::<Vec<_>>()
        );
    }

    #[test]
    fn aot_export_ssr_pack_components_when_the_pack_allows_ssr() {
        let root = install_aot_pack(true, false);
        let paths = dev_paths(std::env::temp_dir().join(format!(
            "webxui-aot-pack-ssr-data-{}",
            std::process::id()
        )));
        let plugin_root = root.clone();
        let files = std::thread::Builder::new()
            .name("webxui-aot-pack-ssr-test".to_string())
            .stack_size(32 * 1024 * 1024)
            .spawn(move || -> Result<Vec<(String, String)>, String> {
                let mut worker = Worker::new_with_plugins(&paths, Some(plugin_root))?;
                let snapshot = serde_json::json!({
                    "surfaceId": "pack-ssr-page",
                    "catalogId": "https://webxui.dev/catalogs/webxui/v1",
                    "dataModel": { "label": "ssr" },
                    "components": [
                        { "id": "root", "component": "Column", "children": ["card"] },
                        { "id": "card", "component": "PackCard", "label": { "path": "/label" } }
                    ]
                });
                worker.export_with(
                    &snapshot.to_string(),
                    "pack-ssr-page",
                    "/",
                    Some("Pack SSR"),
                    None,
                    None,
                    None,
                )
            })
            .expect("spawn export thread")
            .join()
            .expect("export thread");
        let _ = fs::remove_dir_all(&root);
        let files = files.expect("export with SSR pack component");
        let html = files
            .iter()
            .find(|(path, _)| path.ends_with(".html"))
            .map(|(_, content)| content)
            .expect("html file");
        assert!(html.contains("class=\"pack-card\""), "pack component was not SSR'd");
        assert!(html.contains("SSR"), "pack TS helper output missing: {html}");
    }

    #[test]
    fn title_is_html_escaped() {
        assert_eq!(escape_html("<b>&\""), "&lt;b&gt;&amp;&quot;");
    }
}
