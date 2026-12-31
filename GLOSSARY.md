# GridCraft 插件词汇表（GLOSSARY）

本仓库（svcd 插件 `gridcraft`）里反复出现的说法，按「我们说的这个词 = 代码里的什么东西」
整理。代码与文档凡用这些词，都指这里的意思。

## 上游与产物

- **上游**：开源电子表格 [storytold/gridcraft](https://github.com/storytold/gridcraft)，版本钉死
  `v0.20.0`。
- **prebuild 资产**：上游 release 里的大体积发布产物——`gridcraft-web-0.20.0.zip`（WebASM 站）
  与三份带 CLI 的平台包（Windows portable zip / Linux tar.gz / macOS universal cli zip）。
  它们在 `prebuild.json` 里钉了 name / sha256 / size，不进版本库。
- **WebASM 站**：上游 Web build，浏览器内纯前端（打开/保存本地文件），构成插件的界面。
- **摊平（flatten）**：把 web zip 唯一的顶层目录剥掉，成员直接落到 `package/payload/web`
  根。必须摊平是因为宿主注入的 `<base href>` 会把子目录下的相对引用打成 404。
- **prebuild 缓存**：`.cache/prebuild/<version>/`，取回过的资产的本地副本，命中时不联网。

## 能力面

- **能力（capability）**：`package/manifest.json` 的 `capabilities[].name`，也就是宿主能
  调用的名字。本插件共 29 项。
- **模板能力**：`ping` / `state` / `bootstrap`，由 `webxui-app-runtime` 提供，语义不变。
- **bridge（桥）**：`src/bridge.rs`。管 CLI 解析、常驻会话生命周期与重试语义的那一层。
  能力的每一次上游调用都经过它。
- **薄封装（wrapper）**：23 个与上游 MCP 工具同名的能力（`read_range`、`set_cell`、…）。
  参数就是上游工具的参数，不再套 `{tool, arguments}`。
- **`call` / `tools`**：`tools` 动态列出上游工具面；`call` 是通用透传
  `{tool, arguments?, timeout_ms?}`。
- **`batch`**：插件侧的一次多步调用——同一个 MCP 会话里串行转发最多 256 步，逐项返回，
  **非原子**（已成功的项不回滚）。
- **effect**：能力声明里的 `read` / `write`。决定宿主侧的策略，也是重试分类的依据
  （只读可重试一次，写类不重试）。
- **上游工具面**：上游 `tools/list` 报出来的工具（v0.20.0 是 22 个）。
- **`agent_folders`**：上游 v0.20.0 里还没有的工具，由插件自己回答本插件的读/写根。

## 会话与错误

- **常驻会话**：插件进程内那一个长期活着的 `gridcraft-cli mcp` 子进程，一条 stdio JSON-RPC
  2.0 管道，启动时先说 `initialize` 握手。
- **管道断 / Broken**：会话的管道断了或子进程没了。只读调用会在新子进程里重试一次，写类
  不重试（可能已执行）。
- **超时**：单次调用越过 `timeout_ms`。一律不重试，并丢掉这个会话。
- **上游 JSON-RPC 错误**：协议层的抱怨（如未知工具名），会话还活着，不重启也不重试。
- **未知工具名**：不在上游工具面里的名字。不转发，报错回显名字 + 近似候选 + 可用清单。

## 文件边界

- **读根 / 写根**：`read_roots`（有序，可多个）与 `write_root`（一个）。留空时是
  `<插件>/data/read` 与 `<插件>/data/write`，首次启动创建。
- **边界（enforce）**：`src/roots.rs`。把请求交给上游之前拦住越界路径，并把相对路径按对应
  根解析成绝对路径。上游 v0.20.0 自己不拦，所以这条边界是插件守的。
- **越界**：解析后不在允许的根里的路径。直接拒绝，不落盘、不发给上游。

## 结果形状

- **blob / `$blobPath`**：大结果不以内联 JSON 交回，而是写到宿主 temp 的 `incoming/` 下，
  返回 `{ $blobPath, name, mimeType }`，宿主把它收进内容寻址存储。
- **incoming**：`$SVCD_TEMP_DIR/incoming/`，宿主唯一接受插件写 blob 的子目录。
- **内联上限**：`MAX_INLINE_RESULT_BYTES`（900 KiB）。低于它的结果仍走 JSON 文本。
- **`stateWarning`**：最近工作簿没写进后端 `state` 时加在返回体里的警告；主能力仍然成功。

## 状态与持久化

- **state / `state.json`**：后端 `state` 能力写的那份文件（插件 data 下的
  `state/state.json`）。业务持久化只走它，不用全局状态桥。
- **recent（最近工作簿）**：`state.json` 里的 `/recent`——`{path, opened_at, root}` 的列表，
  最多 20 条、按时间倒序、只存路径与时间；`open_workbook` / `save_workbook` /
  `new_workbook` 成功后 upsert（同 `path` + `root` 去重并置顶）。

## 打包与交付

- **spk**：svcd 的插件包格式，由宿主按 `package/` 打成；`package/manifest.json` 是声明，
  `package/payload/` 是载荷（`web/`、`bin/`、`icons/`），`package/NOTICE-gridcraft.md` 是归属。
- **ui.type / ui.entry**：manifest 里描述自带 UI 的两个字段。宿主只把 `web` / `gui` 当成
  可打开的页面类型，所以 `ui.type = web`（0.1.0 写过 `static`，能过打包校验但安装后没有
  UI 入口）；`ui.entry` 是**相对 `payload/web/`** 的入口文件名 `index.html`（宿主拼成
  `payload/web/index.html`，带前缀会拼两次而 404）。
- **icons**：manifest 里声明的图标路径，本项目是 `payload/icons/gridcraft.png`（构建期从上游
  web zip 的 `.ico` 里抽出的最大一张 PNG）。
- **版本目录不可变**：七牛镜像的 `prebuild/gridcraft/<version>/` 一旦存在就拒绝覆盖；要换
  内容就发新版本。
- **七牛镜像**：桶内 prefix `prebuild/gridcraft`，由 `scripts/prebuild_mirror.py` 上传，带
  `SHA256SUMS` 与 `manifest.json`，上传后回读校验 size/sha256。
