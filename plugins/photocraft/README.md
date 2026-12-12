# photocraft · PhotoCraft 无头 MCP 桥

把 [PhotoCraft](https://github.com/storytold/photocraft)（Rust 写的开源 Photoshop 重实现）的
无头 MCP 会话包成 svcd 插件：文档打开/保存/导出、引擎命令、后台任务和预览都变成宿主能力，
flow 里可以像调普通能力一样调用。

插件本身是一个**桥**，不重实现图像引擎：它启动

```sh
photocraft-cli mcp --headless \
  --automation-read-root <read root> \
  --automation-read-root <read root> \
  --automation-write-root <write root>
```

然后通过子进程的 stdin/stdout 说 MCP（换行分隔的 JSON-RPC）。子进程的 stderr 直接继承，
所以 PhotoCraft 的警告（缺字体、内存上限、任务进度）会出现在插件日志里。

## 前置条件

- **PhotoCraft v0.24.0+**。`--headless` 和 `agent_folders` 从 v0.24.0 开始有；更老的版本
  `--check-config` 会直接拒绝。
- `photocraft-cli` 可执行文件。插件**不打包**它（每个平台的桌面包 150–200 MB，塞进 `.spk`
  会超过很多设备的 `/data` 预算），按下面的顺序查找：
  1. 配置里的 `cli_path`；
  2. `PHOTOCRAFT_CLI` 环境变量；
  3. `PATH` 里的 `photocraft-cli`；
  4. 各平台默认安装位置：
     - Windows：`%LOCALAPPDATA%\Programs\ArtCraft\PhotoCraft\photocraft-cli.exe`、
       `%ProgramFiles%\ArtCraft\PhotoCraft\photocraft-cli.exe`、
       `%ProgramFiles%\PhotoCraft\photocraft-cli.exe`；
     - macOS：`/Applications/PhotoCraft.app/Contents/MacOS/photocraft-cli`；
     - Linux：`/usr/bin/photocraft-cli`、`/usr/local/bin/photocraft-cli`。

从源码装 CLI（不需要桌面窗口也能跑无头 MCP）：

```sh
cargo install --path apps/photocraft-cli --locked
photocraft-cli --version
```

Linux 的 `.deb`/`.rpm` 已经带 `/usr/bin/photocraft-cli`；Windows 的 MSI/便携 zip、macOS 的
`.dmg` 也带 CLI，见 [PhotoCraft 的 MCP 文档](https://photocraft.im/guides/mcp-cli)。

## 配置

活动配置是 `<插件安装目录>/config`，模板在 `package/config/config.json`：

```json
{
  "cli_path": "",
  "read_roots": [],
  "write_root": "",
  "timeout_ms": 60000,
  "gpu": "auto",
  "extra_args": [],
  "env": "{}"
}
```

| 键 | 规则 |
| --- | --- |
| `cli_path` | 空 = 自动查找。非空时可以是绝对路径，也可以是 `PATH` 里的名字。 |
| `read_roots` | 有序的**已存在绝对目录**列表，每个对应一个 `--automation-read-root`。留空 = `<插件>/data/read`（首次启动创建）。 |
| `write_root` | **已存在的绝对目录**，保存/导出只能落在这里。留空 = `<插件>/data/write`（首次启动创建）。 |
| `timeout_ms` | 单次 MCP 调用上限，1..=300000，默认 60000。`call` 能力的 `timeout_ms` 可逐次覆盖。 |
| `gpu` | `auto`（不加参数）/ `on`（`--gpu`）/ `off`（`--no-gpu`）。 |
| `extra_args` | 追加到 `mcp --headless` 之后。不能放 `mcp`、`--headless`、`--bridge`、`--automation-*`、`--control*`，这些由插件管理。 |
| `env` | 字符串对象，或 JSON 对象字符串（表单按 text 编辑）；追加/覆盖子进程环境。 |

`--check-config`（宿主保存配置时调用）会做这些事，**不启动 MCP**：

- 解析配置、拒绝未知键和相对根目录；
- 找到 CLI；
- 跑 `photocraft-cli --version`，要求 ≥ 0.24.0。

根目录是不是已存在由 PhotoCraft 自己再校验一次：它启动时会 canonicalize 每个根，缺失、
不是目录、不是绝对路径都会启动失败，不会悄悄丢掉。

## 能力

所有能力都直接映射到 PhotoCraft 的 MCP 工具；参数名与 MCP schema 一致。

| 能力 | MCP 工具 | 说明 |
| --- | --- | --- |
| `tools` | `tools/list` | 列出当前工具清单（自动翻页）。 |
| `call` | 任意 | `{tool, arguments, timeout_ms?}`，给没有单独封装的新工具用。 |
| `command_list` | `command_list` | 发现命令、参数文档、当前是否可执行。 |
| `command_run` | `command_run` | 执行一个命令；`wait: false` 返回 job id。 |
| `command_batch` | `command_batch` | 顺序执行最多 256 步；不是原子事务。 |
| `doc_new` | `doc_new` | 新建文档（默认 1920×1080 RGB 8-bit 白）。 |
| `doc_open` | `doc_open` | 从读根打开文件。 |
| `doc_inspect` | `doc_inspect` | 图层树、历史、选区、活动图层。 |
| `doc_save` | `doc_save` | 保存；省略 `path` 只适用于 PSD/PSB/`.pcraft` 原格式。 |
| `doc_export` | `doc_export` | 导出为另一种格式。 |
| `doc_close` | `doc_close` | 关闭文档。 |
| `doc_place` | `doc_place` | 把读根里的文件作为嵌入智能对象放入。 |
| `render_preview` | `render_preview` | 展平 PNG 预览，返回 `$blob`（见下）。 |
| `session_list` | `session_list` | 已打开文档和活动索引。 |
| `agent_folders` | `agent_folders` | 本次会话的读/写根。 |
| `jobs_list` | `jobs_list` | 后台任务进度。 |
| `jobs_cancel` | `jobs_cancel` | 取消一个或全部后台任务。 |

### 预览是 `$blob`，不是 data URL

`render_preview` 的 MCP 结果是一个 PNG 内容块。插件把它解码后写进宿主 temp 的 `incoming/`，
按 `$blobPath` 交回宿主物化——这样不受 1 MiB 控制帧限制，预览图也能被控制台的
`$blob` 查看器直接显示。超过 1 MiB 的 JSON 结果同样走 blob。

## 文件访问边界

- 读：`read_roots`，按顺序找；相对路径用正斜杠。只有“文件不存在”才尝试下一个根，
  权限、路径逃逸、解码错误会直接失败。
- 写：只有 `write_root`；`doc_save`/`doc_export`/多文件导出都只能落在这里。
- 写根不授予读权限，读根也不授予写权限。
- 插件不解析文档路径，只把根目录原样传给 CLI；真正的路径检查在 PhotoCraft 里。

这是有意的：一个 flow 能读的目录，应该在插件配置里写清楚，而不是让桥自己去推断。

## flow 示例

```text
doc_new {width: 1920, height: 1080, background: "#ffffff"}
  → command_batch {steps: [
      {id: "layer.new.layer", params: {name: "Ink"}},
      {id: "filter.blur.gaussianBlur", params: {radius: 4}}
    ]}
  → doc_export {path: "out/cover.png", format: "png"}
  → render_preview {max_side: 1600}
```

长任务（滤镜、Content-Aware Fill、Photomerge）用 `command_run {wait: false}` 拿 job id，
再 `jobs_list` / `jobs_cancel`；不要用一个大 `timeout_ms` 死等。

## 构建与验收

```sh
cd plugins/photocraft
cargo test                     # 配置、MCP 握手/超时/图片 blob/check-config
plugin-tools build --platform x86_64-pc-windows-msvc
plugin-tools check dist/photocraft-0.1.0-x86_64-pc-windows-msvc.spk
```

交叉编：

```sh
SVCD_DOCKER=1 plugin-tools build --platform x86_64-unknown-linux-gnu
```

`build.sh` 复用仓库的 `tools/cross-env.sh`，没有 C 依赖；Windows 目标在非 Windows 宿主上
需要 `cargo-xwin` 或 `SVCD_DOCKER=1`。

测试用一个 `stub-mcp` 子进程覆盖协议，不依赖真的 PhotoCraft；真机验收需要本机装好
v0.24.0+ 的 CLI。

## 说明与限制

- **只做无头模式**。`ui_inspect` / `ui_screenshot` / `ui_pointer` 这些桥接模式工具不在能力表里；
  真要用可以走 `call`，但无头会话会拒绝它们。
- 插件进程是常驻的 MCP 客户端；子进程在**第一次能力调用时**启动，之后复用。读类能力在管道断开时
  会在新子进程上重试一次；写类能力不自动重试（命令可能已经执行），下一次调用再重启。超时一律
  不重试。
- 插件不开任何网络端口：MCP 走 stdio，和 PhotoCraft 的 `--headless` 一样。
- `--check-config` 会跑一次 `--version` 子进程；如果 CLI 是一个会卡住的包装脚本，5 秒后判失败。
- 能力入参受宿主 1 MiB 控制帧限制；图片/PSD 这类大对象用读根里的文件路径，不要塞进 `params`。
- Linux 的桥包是静态链接（x86_64 gnu / aarch64 musl），但 PhotoCraft CLI 是 glibc 构建：
  在 Alpine 这类纯 musl 宿主上 CLI 跑不起来，请换 glibc 发行版。
- MCP stdio 客户端改编自本仓库的 [`plugins/mcp`](../mcp)，按单服务器场景裁剪；改协议行为时
  两边要一起看。

## 许可

本插件（桥代码）Apache-2.0。PhotoCraft 是 MIT / Apache-2.0 双许可；CLI 由用户单独安装，
不随本包分发。
