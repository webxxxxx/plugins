# ADR 0001：DeckCraft 的自带 UI 与无头桥

- 状态：已采纳（需求 `deckcraft-req-0001`，插件版本 `0.1.0`）
- 范围：插件形态、浏览器入口、上游资产落位、文件边界

## 背景

DeckCraft 是上游 `storytold/deckcraft` `v0.21.0`，发布产物里有三样对本插件有用：

1. 一个 WebASM 静态站（`deckcraft-web-0.21.0.zip`）—— 浏览器里能直接编辑/演示稿件；
2. 一个带 `mcp` 子命令的 CLI（`deckcraft-cli(.exe)`）—— 能在**无窗口**下用 MCP 操作文稿；
3. 三个平台的 CLI 归档与 `SHA256SUMS.txt`。

要把它们做成一个标准 svcd 插件，得同时回答四个问题。下面记为什么这么答。

## 决定 1：WebASM 站占 `package/payload/web` 根，`ui.entry` 写 `index.html`、`ui.type` 写 `web`

**决定。** 把 `deckcraft-web-0.21.0.zip` 的顶层目录剥掉，摊平到 `package/payload/web` 根；
manifest 声明 `ui = {"type": "web", "entry": "index.html"}`。

**为什么。**

- 宿主打开插件界面时给每个 HTML 注入 `<base href="/plugin-ui/<id>/<token>/">`。站要是留在
  web zip 的 `deckcraft-web-0.21.0/` 子目录里，`<base>` 之下所有相对资源都会 404 —— 所以必须
  摊平，让 `index.html` 就在 `payload/web` 根上。
- `ui.entry` 是**相对 `payload/web/`** 的入口文件名。写成 `payload/web/index.html` 会被宿主再拼
  一次（变成 `payload/web/payload/web/index.html`），同样全 404。
- `ui.type` 必须是 `web`。写成 `static` 打包器能过，但宿主不认 —— 装好以后插件列表里没有可点的
  界面（GridCraft 0.1.0 踩过的坑，这里刻意复述一遍）。

**代价与护栏。** 摊平时要核对 `index.html` 的资源引用：遇到根绝对路径（`/x.js` 这种）改写成
相对并记进构建日志（v0.21.0 实测全是 `./` 开头的相对引用，无需改写）。`tests/self_hosted_ui.rs`
把「入口在根 + 引用全相对 + 引用的文件都在树里」钉成断言，`tests/manifest_contract.rs` 钉住
`ui.type` / `ui.entry` / `exec.path` 的形状。

## 决定 2：自带 UI 模式下跳过 Vite，但**不删** `payload/web`

**决定。** `build.sh` 的顺序固定为 `scripts/prepare_payload.py` → 前端步骤 → `cargo build` →
拷产物到 `out/`。没有 `webxui/pages/*.svelte` 时只跳过 Vite，绝不 `rm -rf package/payload/web`。

**为什么。** 模板原本的 `build.sh` 在「无页面 / headless」分支里有一句
`rm -rf "$HERE/package/payload/web"` —— 那是给「前端什么都不产出」的项目用的。本项目的前端
产物恰恰是 `prepare_payload.py` 摊平出来的 WebASM 站：照原样执行会把自带 UI 删掉，打包能过，
装好以后 `ui.entry` 404。所以把清空逻辑收进 `prepare_payload.py`（只清上游资产：`payload/web`
与 `payload/bin/deckcraft-cli*`，**不碰**插件自己的 `payload/bin/deckcraft(.exe)`），`build.sh`
只负责「准备 → 跳过前端 → 编译」。

**代价与护栏。** `tests/build_script.rs` 真跑一遍 `sh build.sh`（`DECKCRAFT_SKIP_PREBUILD=1`），
断言日志顺序、`payload/web/index.html` 还在、`payload/bin/deckcraft(.exe)` 没被清掉；另有静态断言
禁止 `build.sh` 出现 `rm -rf … package/payload/web` 与任何 `pnpm install` / `npm install` /
`npx`（运行时不依赖 Node）。`build.json` 一个字节都没改。

## 决定 3：只做无头会话，且把文件边界交给上游 automation 根（`headless-only` + `upstream-plus-resolve`）

**决定。** 插件进程内常驻 `deckcraft-cli mcp --headless --automation-read-root <dir>…
--automation-write-root <dir>`；**不**连正在运行的桌面窗口（不读 `agents.json` /
`agent-connection.json`，不用 `--connect`）；**不**做插件侧越界判定，只把相对的 `path` 按根解成
绝对路径。

**为什么。**

- 无头是唯一能保证「装上就能用」的形态：驱动桌面窗口要求用户安装桌面版、打开窗口、在设置里
  打开 「AI agents」，还要读那一堆本轮会话文件。操作员据此确认只做 `headless-only`。
- 上游 v0.21.0 的根旗标是硬约束，而且最危险的一条是「**不给任何根 = 完全不受限**」—— 插件必须
  显式把根传下去，否则等于没有边界。读权与写权还互相独立（只给读根 = 一点都不能写），根目录
  必须已存在。
- 边界判定放在上游（`upstream-plus-resolve`）的理由：上游已经有成套的拒绝语义与可读错误
  （`automation path rejected: outside the write root …`），插件再判一遍只会产生两套不一致的规则，
  还会随上游版本漂移。插件要做的是**路径解析**：把相对 `path` 按对应根解成绝对路径再发出去，
  这样结果不依赖子进程的工作目录。

**代价与护栏。**

- `screenshot` / `call_app` 这类窗口专属工具在无头会话下必然报错：不做薄封装，只留 `call`
  可达性，报错原样透传并在 README 标注替代路径（`render_slide` / `export`）。清单由无头实测裁定
  （`impl-volunteers`），实测记录在 `docs/acceptance-0.1.0.md`。
- 插件侧仍然会报「根配置错」（相对路径、不存在），因为那属于**配置**而不是**请求**：
  提示要点出配置键，且不自动创建外部目录。
- `tests/mcp_bridge.rs` 钉住会话 argv（`--headless`、每个读根一个 flag、写根一个 flag、没有
  `--connect`）、只读重试一次 / 写类不重试 / 超时不重试、以及相对 `path` 的解析侧；
  `tests/e2e_real_cli.rs` 在真 CLI 上再确认越界写不落盘、越界错误原文透传。

## 决定 4：薄封装清单由无头实测裁定（`impl-volunteers`）

**决定。** 先接通无头会话，再逐个调用 26 个候选工具并把结论写进 manifest / README / 验收记录；
跑不通的不做薄封装。工具链是 `scripts/headless_probe.py`（可重跑）。

**为什么。** 「哪些工具需要桌面窗口」这件事只有上游知道，而它没有一份逐工具的可用性表：
`screenshot` 与 `call_app` 明确要窗口，但 `select` / `pointer` / `select_tool` / `key` / `type_text`
这类「与 UI 走同一条路径」的工具在无头下的可用性与直觉相反（实测**都可用**，因为它们在文稿模型
上生效）。按组一刀切会错杀可用工具，靠文档猜会编造事实 —— 所以让实测裁定，并把原文记下来。

**代价与护栏。** 裁定结果落在三处并互相盯着：`src/bridge.rs` 的 `WRAPPER_TOOLS`、
`package/manifest.json` 的 `capabilities`、`README.md` 的能力表。`tests/wrappers_contract.rs`
断言三方一致（24 个薄封装、`screenshot` / `call_app` 不在其中但经 `call` 可达、总数 30 ≤ 32）；
上游 `batch` 与插件侧 `batch` 同名，因此不做薄封装、只经 `call` 调用。

## 附：不在本 ADR 范围但同批定下的口径

- manifest **不声明** `config` / `configSchema` / `configCheck` / `modes`（操作员确认 `no-schema`，
  与 WordCraft / GridCraft 的最终形状一致）；配置走插件配置副本 JSON。
- `protocol: 3` / `schema: 1` / `minSvcd: 0.2.13` / `exec = {"path": "payload/bin/deckcraft",
  "ready": "notify"}` 保持模板现值，**不照抄 WordCraft 的 `protocol: 1`**（那是倒退）。
- 平台矩阵只留 4 个有上游产物的三元组：`x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu`、
  `x86_64-apple-darwin`、`aarch64-apple-darwin`（不出 musl / armv7）。
