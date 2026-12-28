//! Node-free A2UI renderer.
//!
//! The Svelte compiler runtime (no AOT build/export).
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

pub const COMPILER_JS: &str = include_str!("../assets/svelte-compiler.js");
/// Editor-side UI Pack 源码编译器（Svelte + sucrase，Node-free）。
const UI_PACK_COMPILER_JS: &str = include_str!("../assets/ui-pack-compiler.js");
/// WebxUI's real `compileSurface` + `webxuiCatalog` bundled as an IIFE.
/// 导出管线（plan + 组装）的 IIFE，由 webxui 的 scripts/build-export-plan.mjs 产出。
/// 共享编辑内核（webxui 仓库 src/edit-core 打包产物）。
const EDIT_CORE_JS: &str = include_str!("../assets/edit-core.js");
/// 浏览器运行时三件套（IIFE），由 webxui 的 scripts/build-export-assets.mjs 产出。
/// 按命名空间拆分的 helpers（JSON: name -> IIFE），导出时只拼页面用到的部分。
/// 构建期预编译并 minify 的内置组件客户端模块（JSON: name -> {code}）。
/// 首屏后加载四个脚本的小 loader（JSON 配置在 #wx-scripts）。
/// Self-contained Svelte 5 server runtime (`svelte/internal/server` + `svelte/server`).
/// The components' TypeScript helper modules, already transformed to ESM.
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


/// 扫导出产物里的 `wx/helpers/<name>`，只拼这些命名空间的 IIFE。
/// 任何未知名字都返回 `None`，调用方回退整包，避免产物缺模块。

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

enum Job {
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
    /// 编辑内核调用：method + JSON 请求，返回 JSON 文本。
    EditCore {
        method: String,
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



    /// 预热：`full=false` 只装编译器（预览页的导入组件要用），`full=true`
    /// 再把 SSR/导出那一层装上。失败只回报，不改变任何状态。
    #[allow(dead_code)]

    /// 预热单个 worker：后台按 worker 起线程，N 个 VM 才能并行装编译栈。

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

}

fn engine_loop(rx: Receiver<Job>, paths: components::Paths) {
    let mut worker: Option<Worker> = None;
    let mut catalog: Option<components::Catalog> = None;
    let mut renders = 0u64;
    let mut last_ms = 0.0;
    let mut last_error: Option<String> = None;
    loop {
        let job = match rx.recv_timeout(Duration::from_millis(4)) {
            Ok(job) => job,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match job {
            Job::Status { reply } => {
                let _ = reply.send(EngineStatus {
                    ready: worker.is_some(),
                    server_ready: false,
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
            Job::Module { name, runtime_base, reply } => {
                let result = ensure_worker(&mut worker, &paths)
                    .and_then(|worker| worker.module(&name, &runtime_base));
                let _ = reply.send(result);
            }
            Job::UiPackCompile { input, reply } => {
                let result = ensure_worker(&mut worker, &paths)
                    .and_then(|worker| worker.ui_pack_compile(&input));
                let _ = reply.send(result);
            }
            Job::Validate { source, catalog, reply } => {
                let result = ensure_worker(&mut worker, &paths)
                    .and_then(|worker| worker.validate(&source, &catalog));
                let _ = reply.send(result);
            }
            Job::EditCore { method, request, reply } => {
                let result = ensure_worker(&mut worker, &paths)
                    .and_then(|worker| worker.edit_core_call(&method, &request));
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
    /// 导入组件 manifest（编辑内核使用）。
    imported_components: String,
    css_cache: HashMap<String, String>,
    /// Svelte compiler evaluated into the context (the 869 KB bundle).
    compiler: bool,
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

        let components = catalog.sources();
        let _ = plugins_root;
        let imported_components = catalog.imported_manifest();
        Ok(Self {
            _runtime: runtime,
            context,
            catalog,
            components,
            imported_components,
            css_cache: HashMap::new(),
            compiler: false,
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

    /// SSR tier. `render_in` imports whatever the page uses from `__WX_MODULES`,
    /// so every component is compiled here — but only when a render happens, not
    /// when the preview page merely asks for the component list.

    /// 后台预热的一小片：最多花 `budget`，返回是否已经全部就绪。真正的渲染走
    /// `ensure_server`，两者共用同一条待编译队列，已经编过的不会重编。

    /// One-time SSR scaffolding: bootstrap, helpers, server runtime sources and
    /// the queue of components still to compile.

    /// Compile queued components for the server, honouring an optional time
    /// budget. Returns true when the queue is empty.

    /// Last SSR step: evaluate the server runtime and expose `__wx_render`.

    /// Export tier: the plan bundle behind `WXExport.planForSnapshot` and
    /// `WXExport.assemblePage`.

    /// 用 AOT bundle 生成页面 Svelte 源码、组件名与初始 dataModel。

    /// 生成一页 AOT 源码输入；调用 export-plan bundle 里的 sourcePageForAot。

    /// 装载共享编辑内核与导入组件 catalog，并安装 JS 分发函数。
    fn ensure_edit_core(&mut self) -> Result<(), String> {
        if self.edit_core {
            return Ok(());
        }
        let imported = self.imported_components.clone();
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


/// 导出一页：算岛计划 → 带占位 SSR → 组装产物文件。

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
