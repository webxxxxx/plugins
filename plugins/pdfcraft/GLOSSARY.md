# PdfCraft 术语表

只收本项目里会反复出现、且容易被理解歪的词。每条给「是什么」与「不是什么」。

## 上游

**上游 / upstream**
指开源项目 [storytold/pdfcraft](https://github.com/storytold/pdfcraft)，本项目钉住 `v0.23.2`。本项目不重实现 PDF 引擎：所有读写 PDF 的事情都交给上游的 CLI 与 WebASM 站。

**`pdfcraft-cli`**
上游发布的无头命令行二进制。本项目只取无头 CLI，不取桌面 GUI（`pdfcraft.exe`、`portable.txt`）。包内落位是 `package/payload/bin/pdfcraft-cli`（Windows 加 `.exe`）。

**`pdfcraft`（插件后端）**
本项目自己的 Rust 后端二进制，`build.json` 的 `artifact`，manifest `exec.path` 指向 `payload/bin/pdfcraft`（Windows `pdfcraft.exe`）。**它与上游 CLI 是两个不同的二进制**，名字相近但落位不同，`prepare_payload.py` 在清空旧落位时必须保住它。

## 能力面

**能力面**
`package/manifest.json` 的 `capabilities` 数组，也就是宿主看到的调用面。**19 项** = 3 模板 + 3 桥 + 13 薄封装；上限 32。

**模板能力**
`ping` / `state` / `bootstrap`，由 `webxui-app-runtime` 提供，本项目原样保留。

**桥能力**
`tools` / `call` / `batch`。桥 = 「让上游百量级工具全都能被调到」的那一层：`tools` 动态列工具表，`call` 透传任意工具，`batch` 在一次会话里串行多步。

**薄封装（wrapper）**
把上游某个**同名工具**直接暴露成本插件的一个能力（参数即上游同名工具的参数，不再套 `{tool, arguments}`）。只有经过无头实测确认能调的高频工具才做薄封装——所以是「精选」而不是「逐个包」。实测定稿 13 项。

**`--compact`**
上游 `mcp` 的一个开关，会让 `tools/list` 只列约十个核心工具 + `tool_search` / `tool_call`。**本项目不传它**：那与「全部能力可见」冲突。

**`--headless`（能力感知）**
上游 README 写的无头用法带 `--headless`，但**实测 v0.23.2 的 `mcp` 不认这个开关**（`unknown option --headless`，exit 1）。所以本项目解析 CLI 时先问一次 `mcp --help`，帮助里出现才传——钉住的 v0.23.2 不传，将来认它的版本仍会带上。

**blob / `$blobPath`**
宿主控制帧上限 1 MiB。图像内容块与 >1 MiB 的 JSON 结果写到宿主 temp 的 `incoming/`，返回值里给一个 `$blobPath` 让调用方去取，不走控制帧。

## 文件边界

**读根 / 写根（read root / write root）**
配置里的 `read_roots`（有序多个）与 `write_root`（一个）。分别映射成上游的 `--automation-read-root` / `--automation-write-root`。**写根不授予读权限，读根不授予写权限**；都留空时用 `<插件>/data/read`、`<插件>/data/write`，不是「不受限」。

**越界判定只在上游（upstream-plus-resolve）**
插件只把根解成绝对路径、把请求里的相对路径解成绝对路径；**判不判越界由上游做**，上游的拒绝文案（`automation path rejected: outside the write root <root>: <path>`）原样透传。插件不自己拦一遍。

## prebuild 与镜像

**prebuild 资产**
构建前需要从上游取回的四个归档：Windows 便携 zip（只取 `pdfcraft-cli.exe` 与许可）、Linux tar.gz、macOS universal zip、WebASM 站 zip。摘要钉在 `prebuild.json`。

**`prebuild.json`**
资产摘要的唯一事实来源：`version` / `release_base` / `sums_sha256` / `cli[]`（3 条，macOS universal 一条覆盖两支架构）/ `web`。`--pin` 核对上游 `SHA256SUMS.txt` 后回写它。

**`--pin`**
`scripts/prebuild_mirror.py` 的子模式：逐资产核对上游 `SHA256SUMS.txt`（它自身的摘要也钉在 `prebuild.json`），核对不过就**什么都不写**。

**`<基址>`**
七牛镜像域名的占位写法。**域名按凭据对待**：仓库文本、票面、验收记录、日志里一律写 `<基址>`；实际值只经 `PDFCRAFT_PREBUILD_BASE`（取件）或 `QINIU_DOMAIN`（上传/列桶）进子进程环境。

**public-read（匿名只读）**
镜像域名公开匿名只读：构建期取件与回读只做普通 `GET` / `HEAD`，**不需要也不注入任何 `QINIU_*` 凭据**；凭据只在上传与列桶时用。

**版本目录不可变**
镜像布局是 `prebuild/pdfcraft/<version>/`（本项目 `<基址>/prebuild/pdfcraft/v0.23.2/`）。目录里的 `manifest.json` 已存在就**非零退出、一个对象都不写**——已发布的版本目录不许被覆盖。

**镜像清单（`manifest.json`）与 `SHA256SUMS`**
上传后镜像目录里额外生成的两个对象，与四个资产一起构成 7 个对象；`verify` 用它们与 `prebuild.json` 交叉核对。

**`PDFCRAFT_SKIP_PREBUILD=1`**
跳过下载与落位，只写一个最小提示页到 `package/payload/web/index.html`，仍然编译 Rust 后端。用于没有网络/没有镜像的本机开发。

## 自带 UI

**自带 UI（self-hosted UI）**
项目形态是 `self_hosted_ui: true`：UI 不由 WebXUI 的 Svelte 模板产出，而是把上游 WebASM 静态站直接摊平进 `package/payload/web`。所以**不建 `webxui/pages/*.svelte`、不跑 Vite**。

**摊平（flatten）**
WebASM zip 里所有成员共享一个顶层目录（`pdfcraft-web-0.23.2/`）；摊平 = 去掉这层，把成员直接落在 `package/payload/web/` 根下。

**`<base href>` 注入**
宿主打开插件界面时会往页面注入 `<base href="/plugin-ui/<id>/<token>/">`。站内引用因此必须是相对路径（`./xxx`），且入口必须在 `payload/web` 根——否则整棵树 404。

**`ui.entry`**
manifest 的 `ui = {"type":"web","entry":"index.html"}`：`entry` 相对 `payload/web/`，不带 `payload/` 前缀（宿主会自己拼）。

## 状态

**`state.recent`**
`state` 能力里记录的最近文档：`{recent:[{path, opened_at, root}]}`，同 `path`+`root` 去重置顶、**最多 20 条**、按时间倒序。只存路径与时间，不存 PDF 内容。`state` 写失败只打日志并带 `stateWarning`，不阻塞主能力。

## 构建产物

**`.spk`**
插件包（tar），几百 MB 级。包里应有 `manifest.json`、`config.schema.json`、`config/config.json`、`NOTICE-pdfcraft.md`、`payload/bin/pdfcraft(.exe)`、`payload/bin/pdfcraft-cli(.exe)`、`payload/icons/pdfcraft.ico`、`payload/third-party/pdfcraft/*`、`payload/web/**`；**不该有** `src/`、`target/`、`out/`、`.cache/`、`webxui/`、`node_modules/`、桌面 GUI `pdfcraft.exe`。
