# ADR 0001：WebASM 站占 payload/web 根，纯 WebASM 模式下跳过 Vite 但不删 payload/web

- 状态：已采纳（GridCraft 插件 `gridcraft` 0.1.0）
- 日期：2026-12-31

## 背景

GridCraft 上游自己就带 Web build（`gridcraft-web-0.20.0.zip`），是一个浏览器内纯前端的
WebASM 站：`index.html` + wasm-bindgen 胶水 + `.wasm` + 几个静态文件。本插件把它当作
插件界面，而不是再写一套 Svelte 控制台。

宿主打开插件界面时，会给每个 HTML 注入
`<base href="/plugin-ui/<plugin id>/<token>/">`，插件 UI 的所有相对引用都是相对这个基址
解析的。

同时，标准 spk 工程模板（ADR-0075）的 `build.sh` 是「先由 `webxui/build-frontend.sh` 把
Vite 产物构建到 `package/payload/web`，再 `cargo build`」；当项目没有 `webxui/pages/*.svelte`
时，模板会认为「无页面」并 `rm -rf package/payload/web` 后跳过前端构建。

## 决定

### 1. WebASM 站摊平到 `package/payload/web` 根，清单的 `ui.entry` 是根上的 `index.html`

上游 zip 里所有文件都在一个顶层目录 `gridcraft-web-0.20.0/` 下。构建时
（`scripts/prepare_payload.py`）把它**摊平**：剥掉这层目录，成员直接落到
`package/payload/web/` 根，`package/manifest.json` 的清单写
`"ui": {"entry": "index.html", "type": "web"}`。

2026-01-01 修订（bug 11）：0.1.0 发布时这里写的是
`{"entry": "payload/web/index.html", "type": "static"}`，装好的插件没有 UI 入口：

- 宿主只把 `web` / `gui` 当成可打开的页面类型，`static` 能过打包器 schema 校验，但
  宿主不认，设备上就没有能点的界面；
- `ui.entry` 是相对 `payload/web/` 解析的，写 `payload/web/index.html` 会被宿主再拼一次
  变成 `payload/web/payload/web/index.html`。

修好后的形状就是标准模板 `plugin-tools template --ui web` 生成的那份清单（
`{"entry": "index.html", "type": "web"}`），由 `tests/manifest_contract.rs` 与
`scripts/tests/test_docs_contract.py` 盯住。

理由：

- 宿主注入的 `<base href>` 在页面自己的目录上解析相对引用。上游 `index.html` 的引用是
  `./gridcraft-web-<hash>.js`、`./gridcraft-web-<hash>_bg.wasm`、`./snippets/...` 这类
  相对路径；如果把站放在 `payload/web/site/` 子目录而 `ui.entry` 指向
  `payload/web/site/index.html`，宿主的基址会落到不带 `site/` 的路径上，**所有静态资源
  404**。
- 上游自己在 `packaging/web/README.md` 里保证「所有 URL 都是相对路径（`public_url = "./"`）」，
  也就是它就是为「挂在任意路径前缀下」设计的，摊平到根正好对上。
- 摊平时还会核对一次 `index.html` 的资源引用：发现根绝对路径（`/x.js`）就改写成相对
  路径并记进构建日志（ADR 记录这条改写规则的存在，但 v0.20.0 的 `index.html` 全是相对
  路径，实际上没改写任何东西）。

### 2. 纯 WebASM 模式下跳过 Vite 构建，但**不删** `package/payload/web`

`build.sh` 的 `WEB_UI` 判定保留（`WEBXUI_NO_WEB_UI=1`、`headless` 项目、没有
`webxui/pages/*.svelte` 都算无页面），无页面时仍然跳过 `webxui/build-frontend.sh`，
不要求 Node/pnpm。**但不再执行 `rm -rf package/payload/web`**。

理由：

- 模板原来那行 `rm -rf` 的本意是「没有前端产物就别留旧文件」。在本项目里
  `package/payload/web` 是 `scripts/prepare_payload.py` 的**产物**（刚摊平好的 WebASM 站），
  删掉它等于把插件界面删了——`ui.entry` 会 404，装好的插件打开是一张空白页。
- 构建顺序因此固定为：`prepare_payload.py` → 跳过 Vite（若确实有 `webxui/pages/*.svelte`
  则照模板构建）→ `cargo build`。
- 本项目的 `webxui/` 工程保持原样但不建业务页面（不建 `webxui/pages`、不做 Svelte 控制台），
  所以「跳过 Vite」是常态而不是临时状态。

推论：`GRIDCRAFT_SKIP_PREBUILD=1` 的开发构建里 `prepare_payload.py` 只写一张手写的最小
`package/payload/web/index.html` 提示页（说明 prebuild 缺失），保证 `ui.entry` 不 404；
它没有 wasm、没有 CLI、没有图标，不是可发布的包。

## 影响

- `package/payload/web` 与 `package/payload/icons` 是构建产物，进 `.gitignore`；仓库里
  不 vendor 上游文件。
- 摊平与 `index.html` 引用核对由 `scripts/prepare_payload.py` 负责，有单测覆盖
  （成员提取、摊平、绝对引用改写、图标抽取、sha256/size 校验、缓存命中）。
- 真装箱验收确认 `.spk` 里有 `payload/web/index.html` 与整棵 WebASM 资源，且在宿主注入
  `<base href="/plugin-ui/gridcraft/<token>/">` 后所有静态资源请求都是 200。
