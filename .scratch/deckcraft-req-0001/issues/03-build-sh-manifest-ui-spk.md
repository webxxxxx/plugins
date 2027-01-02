---
id: 03-build-sh-manifest-ui-spk
title: build.sh 回归 + manifest ui 入口 + 真装箱 .spk 全链路验证
status: closed
labels: [ready-for-agent]
blocked_by: [1, 2]
part_of: deckcraft-req-0001/spec
---

# build.sh 回归 + manifest ui 入口 + 真装箱 .spk 全链路验证

## 范围

把「自带 UI 的 spk 包」这条端到端链路先打通（自带 UI = 上游 WebASM 静态站占 `package/payload/web` 根），并修掉模板 `build.sh` 会删掉自带 UI 的回归。

1. **`build.sh` 回归**（允许修改）：顺序固定为
   `scripts/prepare_payload.py` → 前端步骤（**无 `webxui/pages/*.svelte` 时只跳过 Vite，绝不 `rm -rf "$HERE/package/payload/web"`，也不得覆写已摊平的树**；`WEBXUI_NO_WEB_UI=1` 与 `.workbench/project.json` 的 `headless` 判定保留）→ `cargo build --release --target <platform>` → 拷产物到 `out/`（`out/{name}` 语义不变）。
   运行时不依赖 Node / pnpm；`DECKCRAFT_SKIP_PREBUILD=1` 仍能编出 Rust 后端并留下最小提示页。
2. **`build.json` 不改**：仍是 `["sh","build.sh","{name}","{version}","{platform}"]` + `artifact: out/{name}`。
3. **manifest 的 `ui`**：`package/manifest.json` 加 `"ui": {"type": "web", "entry": "index.html"}` —— `entry` 相对 `payload/web/` 且**不带前缀**（写 `payload/web/index.html` 会被宿主再拼一次）；`type` 必须是 `web`，**不能用 `static`**（打包器能过但宿主不认，GridCraft 0.1.0 的 bug 11）。
   `icons`：能从上游取到 app 图标就放 `payload/icons` 并照 WordCraft 先例形状声明（先例在工作区外的 `plugins/WordCraft`，只读参考）；**取不到就省略 `icons` 字段，不编造**。
4. **真装箱**：`plugin-tools build` + `check` 出 `.spk`；已确认的 4 个三元组都要能构建（`x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu`、`x86_64-apple-darwin`、`aarch64-apple-darwin`）。
   `.spk` 必含：`package/payload/web/index.html` 与整棵 WebASM 资源、`package/payload/bin/deckcraft-cli(.exe)`、`package/payload/bin/deckcraft(.exe)`、`package/manifest.json`（含 `ui` 与 capabilities）、`package/NOTICE-deckcraft.md`。
   `.spk` 必**不含**：`src/`、`target/`、`out/`、`.cache/`、`webxui/`、`node_modules/`、`.gitkeep` 之类多余文件。

## 明确不做

- 不建 `webxui/pages/*.svelte`、不做 Svelte 控制台、不跑前端构建。
- 不删自带 UI 交付：`package/payload/web/index.html` 与 manifest 的 `ui.entry` 就是验收对象。
- 本票**不要求 capabilities 已完整**：桥与薄封装由后续票补齐；本票先让打包链路在模板能力（`ping`/`state`/`bootstrap`）上端到端跑通，最终 capabilities 一致性由后续票的 drift 测试盯着。
- 不创建发布记录、不调用 `webxui.publish_workspace`（发布属于后续 flow 阶段）。

## 验收标准

1. 在**没有** `webxui/pages/*.svelte` 的前提下跑一遍 `build.sh`：`package/payload/web/index.html` 与摊平后的资源仍在（未被执行 `rm -rf`），且 `payload/bin/deckcraft(.exe)`（插件后端）与 `payload/bin/deckcraft-cli(.exe)`（上游 CLI）共存、互不覆盖。
2. 构建日志能看出顺序为 `prepare_payload.py` → 跳过 Vite → `cargo build` → 拷到 `out/`。
3. `build.json` 未改。
4. 至少一个平台的 `.spk` 用 `plugin-tools build` + `check` 产出并通过检查；4 个三元组的构建都能跑（本机可得平台实跑，不可得平台给出构建记录）。
5. 解包核对 `.spk` 内容清单（必含/必不含两栏逐条核对）；`manifest.json` 的 `ui.entry == "index.html"` 且 `type == "web"`。
6. `DECKCRAFT_SKIP_PREBUILD=1` 构建出的 `.spk` 里 `payload/web/index.html` 仍存在（最小提示页），`ui.entry` 不 404。

## 依赖

`1`（`.plugin.json` 平台矩阵 + ignore）、`2`（`prepare_payload.py` 与 `prebuild.json`）。

## 验证方式

`sh build.sh deckcraft 0.1.0 <platform>` 实跑 + 解包 `.spk` 核对清单；把构建日志关键行与 `.spk` 内容清单写进验收记录。
环境依赖：`plugin-tools`、Rust 工具链、对应平台目标；构建前需完成上游资产下载（`prepare_payload.py` 成功）。

## Comments

### comment 1
<!-- deck:at_ms=1798864580429 -->

完成并验证（commits baf9934 + 84f88d4）。改动：build.sh 顺序固定为 scripts/prepare_payload.py → 前端步骤（无 webxui/pages/*.svelte 时只跳过 Vite，绝不 rm -rf package/payload/web，WEBXUI_NO_WEB_UI 与 .workbench/project.json 的 headless 判定保留）→ cargo build --release --target <platform> → 拷产物到 out/{name}；build.json 未改（命令形状与 artifact: out/{name} 由测试钉住）；package/manifest.json 加 ui = {"type":"web","entry":"index.html"}（entry 不带前缀、type 不是 static）与 icons = {"ico":"payload/icons/deckcraft.ico"}（图标取自上游 web zip 里的 deckcraft-b8fcbb36ecec0385.ico，未修改）。验证与证据：① sh build.sh deckcraft 0.1.0 x86_64-pc-windows-msvc 实跑，日志顺序为 prepare_payload（cache hit → verified 两份资产 → flattened 12 web member(s) → placed payload/bin/deckcraft-cli.exe）→ "WebXUI headless/no-page project: skipping frontend build … keeping package/payload/web as prepared" → cargo build → cp 到 out/deckcraft.exe；② plugin-tools build --dir . --platform x86_64-pc-windows-msvc --out out/deckcraft-0.1.0.spk → ok=true, files=16, size=184115200；plugin-tools check out/deckcraft-0.1.0.spk → "DeckCraft 0.1.0 / id: deckcraft / platform: x86_64-pc-windows-msvc (host match: yes) / files: 16 / signature: missing"；③ 解包核对 .spk 内容 16 项：manifest.json、NOTICE-deckcraft.md、payload/bin/deckcraft-cli.exe、payload/bin/deckcraft.exe、payload/icons/deckcraft.ico、payload/web/index.html + 整棵 WebASM 资源（js/wasm/ico/_headers/.htaccess/snippets/NOTICE/LICENSE-*/README/HOSTING）；无 src/、target/、out/、.cache/、webxui/、node_modules/、.gitkeep；④ DECKCRAFT_SKIP_PREBUILD=1 路径由 tests/build_script.rs 真跑断言：payload/web/index.html 仍存在（最小提示页）、payload/bin/deckcraft(.exe) 未被清掉且内容不变、out/ 产出后端二进制；⑤ tests/self_hosted_ui.rs 4 条：入口在 payload/web 根（没有 deckcraft-web-0.21.0/ 子目录）、入口页所有 src/href 都是相对路径、每个被引用文件都在 payload/web 下存在、占位页是纯手写 HTML；⑥ cargo test → 141 passed / 0 failed（build_script 4、manifest_contract 10、self_hosted_ui 4）。未验证风险：只有 Windows 目标实跑打包，linux-gnu 与两个 macOS 三元组未实跑（平台矩阵已写入 .plugin.json 与 prebuild.json）；WebASM 站在真实 svcd 控制台里点开未实机验证（本机无运行中的控制台），改为静态核对注入 <base href> 后的相对引用。证据见 docs/acceptance-0.1.0.md §2。
