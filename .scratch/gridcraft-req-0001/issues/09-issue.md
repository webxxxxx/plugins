---
id: 09-issue
title: 文档、许可与归属
status: closed
labels: [ready-for-agent]
blocked_by: [4, 8]
part_of: gridcraft-req-0001/spec
---

# 文档、许可与归属

## Parent

GridCraft（`gridcraft-req-0001/spec`）。

## What to build

交付物自带说明与归属：重写 README（能力表 **29 项**（3 模板 + 23 薄封装 + tools/call/batch）、配置键与文件边界、自带 UI/WebASM 入口与 payload/web 根约定、构建与七牛镜像流程、许可与体积说明）、`changelog.json` 加 0.1.0 条目、仓库内 `GLOSSARY.md` 与一条 ADR（为何 WebASM 占 payload/web 根、自带 UI 模式下为何跳过 Vite 构建但不删 payload/web）；随包 `package/NOTICE-gridcraft.md`（MIT OR Apache-2.0 归属与商标说明），并从上游取 app 图标放 `payload/icons`（取不到则省略 icons）。

## Acceptance criteria

- [ ] README 能力表逐项列齐 29 项（含 effect），与 manifest 一致
- [ ] README 写清配置键、文件边界、自带 UI 入口、构建与七牛镜像、许可与体积
- [ ] `changelog.json` 有 0.1.0 条目（spk 化 + MCP 桥 + WebASM 入口 + prebuild 镜像）
- [ ] `GLOSSARY.md` 与 ADR 已存在，ADR 覆盖 payload/web 根与跳过 Vite 不删 payload/web 两条决定
- [ ] `package/NOTICE-gridcraft.md` 随包；图标能取到则放 `payload/icons`，取不到则 manifest 不写 icons
- [ ] 文档中不出现「需补 Svelte 页面/原型/G2 快照」之类的不符合项

## Blocked by

- #4 23 个同名薄封装与 manifest 能力清单同步
- #8 七牛 prebuild 上传与镜像发布流程

## Comments

### comment 1
<!-- deck:at_ms=1798733415399 -->

verified

### comment 2
<!-- deck:at_ms=1798733415399 -->

workbench verification: build_ok=true, tests_ok=true; 《文档、许可与归属》—— README 重写为交付态：一句定位 + 29 项能力表（3 模板 + tools/call/batch + 23 个同名薄封装，逐项写 name、effect、做什么；表由 package/manifest.json 生成，测试保证与 manifest 逐项一致）、batch 语义（非原子/不回滚、continueOnError 默认 true、256 上限）、大结果与 $blobPath、state 里的 /recent、6 个配置键表（cli_path / read_roots / write_root / timeout_ms 60000·1..300000 / extra_args / env）、文件边界与根规则（默认 <插件>/data/read、/write；显式根必须是已存在绝对目录，不自动创建外部目录；越界写不落盘）、自带 UI 入口（payload/web/index.html，为何必须摊平到 payload/web 根——宿主注入的 <base href> 会让子目录全 404）、构建顺序（prepare_payload → 有 pages/*.svelte 才跑 Vite、本项目跳过 Vite 且不删 payload/web → cargo build；GRIDCRAFT_SKIP_PREBUILD=1 只写最小提示页）、prebuild 与七牛镜像（prebuild.json、GRIDCRAFT_PREBUILD_BASE、镜像布局、本地自检、上传变量表、目录不可变、CI）、许可与体积（MIT OR Apache-2.0、NOTICE、商标、~67 MB spk 构成），以及两套测试命令。新增 GLOSSARY.md（上游与产物、摊平、能力/薄封装/桥、会话与重试语义、文件边界、blob/incoming、state/recent、spk/ui.entry/icons、不可变版本目录等词条）。新增 docs/adr/0001-webasm-site-at-payload-web-root.md：记下两条决定——① WebASM 站摊平到 payload/web 根（宿主给每个 HTML 注入 <base href="/plugin-ui/<id>/<token>/">，放子目录静态资源全 404；上游本就保证相对 URL），含摊平时的绝对引用改写规则说明；② 纯 WebASM 模式跳过 Vite 构建但不删 payload/web（那目录是 prepare_payload 的产物，模板原来的 rm -rf 会把界面删掉、让 ui.entry 404），并说明 SKIP_PREBUILD 占位页断不是可发布的包。changelog.json 加 0.1.0 条目（spk 化 / MCP 桥 / 29 能力 / WebASM 入口 / blob / recent / prebuild 镜像）。package/NOTICE-gridcraft.md 补图标行（从上游 web zip 里 favicon 的 .ico 中最大那张 PNG 原样抽出，未重画）并保留 MIT OR Apache-2.0 归属、ArtCraft 商标豁免与体积说明。图标落地：scripts/prepare_payload.py 新增 extract_icon()（解析 .ico 容器，取最大的 PNG 载荷写 package/payload/icons/gridcraft.png，实测 9021 字节 256×256），clear_payload() 一并清 payload/icons，缺 .ico 直接报错（因为 manifest 声明了 icons）；.gitignore 补 package/payload/icons/；package/manifest.json 加 icons {png: payload/icons/gridcraft.png}。测试：python -m unittest → 58 passed（新增 test_docs_contract.py 14 条：能力表与 manifest 一致（含 29 项、23 个薄封装、batch 非原子）、配置键/边界/UI 入口/镜像/许可章节都写到了、文档中无「需补 Svelte 页面/原型/G2 快照」之类措辞、0.1.0 changelog 提 spk/MCP/WebASM/prebuild、GLOSSARY 收词、ADR 覆盖两条决定、NOTICE 有许可与商标、manifest 图标与构建抽出的命名一致；test_prepare_payload 夹具改成真 .ico（带 PNG 条目）并加 3 条图标用例：抽出最大 PNG / 清旧图标 / 缺 .ico 报错）；cargo test → 115 passed 未回退。真用例（真上游 web zip + 真有 CLI）：prepare_payload 抽出 payload/icons/gridcraft.png（9021 字节，PNG 魔数校验）；template.build → .spk 17 文件（新增 payload/icons/gridcraft.png），template.verify ok:true、capabilities 29 项、warnings:[]（证明宿主打包器接受 icons 字段）；解包确认包内 manifest 保留 icons、NOTICE 随包且含商标与 payload/icons 行。备注：icons 用 png 而非 ico（从 .ico 里抽出的 256×256 PNG 是真 PNG，商店目录友好）；SKIP_PREBUILD 开发构建没有图标，因此那种构建本就不可装箱（也没有 CLI 与 WebASM）。

