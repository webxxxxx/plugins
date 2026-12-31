# svcd 插件开发手册

这个仓库放的是 **svcd 插件**：插件源码、五种语言的模板、协议 SDK、打包工具链，以及一批可以直接对照的真实实现。宿主（负责启动、监督、反代 UI、暴露 MCP 的 `svcd`）在另一个仓库：<https://github.com/webxxxxx/plugin-manager>。

这份 README 是一份按顺序执行的开发手册：

1. 准备工具链；
2. 从模板创建项目；
3. 理解 `.spk` 的打包模型和运行模型；
4. 写能力、配置、生命周期钩子和浏览器 UI；
5. 本地构建未签名包，安装到本机宿主上测试；
6. 跑检查、提交 PR。

读完之后，你应该能独立完成一个“能被宿主安装、启动、调用、显示、配置、停止”的插件。想快速执行时先看 [`skills/svcd-plugin/SKILL.md`](skills/svcd-plugin/SKILL.md) 的决策表和验收命令；用 AI 创建 WebXUI 页面看 [`skills/webxui/SKILL.md`](skills/webxui/SKILL.md)；把预构建包镜像到七牛看 [`skills/qiniu-prebuild/SKILL.md`](skills/qiniu-prebuild/SKILL.md)；完整细节和边界在本 README。发布与镜像流程在 [`docs/release.md`](docs/release.md)。

阅读路线：

- 只想先跑通一个包：§1 → §2 → §9；
- 开始写代码：§3 → §4 → §5 → §6；
- 要配置表单/生命周期：§7 / §8；
- 准备提交：§10 → §11。

---

## 0. 先建立正确的模型

### 0.1 一个插件是什么

一个 `.spk` 是**未压缩的 ustar 包**：`manifest.json` 是第一项，`signature.json` 是第二项，其余按路径排序。解包后至少包含：

```
manifest.json          包清单（打包器生成，带 files[]、platform、签名信息）
signature.json         Ed25519 签名（发布包有；本地未签名包没有）
payload/bin/...        被监督的入口程序
payload/lib/...        可选：随包的 SDK 副本
payload/web/...        可选：浏览器页面
config/...             可选：配置模板
config.schema.json     可选：配置表单 schema
icons/...              可选：包图标
```

宿主把插件当成一个**被监督的常驻进程**：

```
浏览器 / MCP 客户端 / CLI
          │
          ▼
        svcd
   ┌──────┼───────────────┬──────────────────┐
   │      │               │                  │
 stdio   lifecycle      /plugin-ui/<id>/     config / configCheck
   │      │               │                  │
   └──► 你的插件进程（exec）◄──────────────────┘
```

- 你的代码是 `exec` 指向的那个进程；宿主负责 spawn、就绪探测、崩溃重启、停止、日志轮转。
- 协议通道是宿主给的 stdio 管道：协议 1 是 JSON-RPC NDJSON，协议 3 是带 stream 的分帧。服务型 Rust SDK 在 `serve`/`multiplex::serve` 启动时把协议流复制为私有、不可继承的句柄，并把公共 stdin/stdout 改为惰性流（见 §0.2）；wire 形状不变。
- UI 是包里的静态文件，由宿主反代到 `/plugin-ui/<id>/...`。**插件不提供面向用户的 HTTP/WebSocket 入口服务**；本机内部预览（如 webxui `/p`）是受控例外，安全边界见对应插件 README。
- 配置由宿主管理：包里的 `config` 是模板，活动副本在 `<插件安装目录>/config`；保存前宿主会跑 `configCheck`。
- 生命周期钩子不是“第二个进程”，而是宿主在固定时点运行的一次性动作。

### 0.2 三条最容易让包失效的边界

**协议由服务型 SDK 私有持有，业务日志写 stderr。** Rust SDK 的 `serve`/`multiplex::serve` 启动时把协议流复制为私有、不可继承的句柄，并把公共 stdin/stdout 改为惰性流（stdin 空设备、stdout 指向 stderr）；子进程打印或继承标准流不会污染协议，插件自己的 `print` 也不会写入协议。日志仍走 stderr（`log_info!` / `log_warn!` / `log_error!`；shell 用 `echo ... >&2`）。`oneshot`/能力 hook 是另一套契约：stdin 收参数、stdout 是结果，不经过接管。C、PowerShell 与 shell 协议壳也已接管协议通道。

**`package/` 是唯一打包根，打包器不过滤任何文件。** `src/`、`Cargo.toml`、`target/`、`dist/`、`.gitkeep` 只要放进 `package/`，就会进 `.spk`。源码和构建配置必须留在它外面。

**插件不自己起面向用户的 HTTP/WebSocket 入口，也不直连其他插件。** 单端口对外模型由宿主独占；跨服务能力调用只走宿主 `svcd.call` 桥（core 或其他插件均可，不能调自己，按 spawn 票据鉴权）。页面只能调本插件的 `/rpc`，访问其他服务由插件代理。内部预览服务（如 webxui 的 `/p`）是受控本机例外，不作为插件间通信通道，安全边界见对应插件 README。

### 0.3 仓库里有什么

| 路径 | 作用 |
| --- | --- |
| `sdk/rust` | Rust SDK：协议壳 crate `svcd-plugin`（协议循环、线程池、取消令牌、MCP 返回形状、blob/file）与 WebXUI 运行时子 crate `webxui-app-runtime` |
| `sdk/llm` | 共享模型 provider 协议层 crate `svcd-llm`：消息/工具/事件类型、provider 配置与生成选项、模型元数据及 Chat Completions 等 API 适配 |
| `sdk/c` | C SDK：单头文件协议壳 `svcd_plugin.h` 与 WebXUI 运行时 `webxui_app_runtime.h` |
| `sdk/shell` | POSIX sh 协议壳 `svcd-plugin.sh` |
| `sdk/powershell` | PowerShell SDK：协议壳 `SvcdPlugin.ps1` 与 WebXUI 运行时 `WebXuiAppRuntime.ps1` |
| `sdk/web` | 浏览器 ESM toolkit `plugin-ui.mjs`：invoke / SSE / WS / 上传下载 / 宿主请求 / 调用作业（`runJob` 等） |
| `templates/{rust,c,shell,powershell,script,app}` | 五种语言模板加复合应用工程模板（`app`）；`plugin-tools template` 从这些目录生成项目 |
| `templates/webxui/{common,frontends,backends}` | WebXUI 项目模板（ADR-0165）：公共阶段提示词；前端模板（默认 `svelte`：`frontend.json`、`project/`、提示词）；后端模板（默认 `rust`，另有 `c`、`powershell`：`backend.json`、`project/`、提示词，可声明 `vendor` SDK 文件）。由 `plugin-tools` 编译期嵌入，WebXUI 创建项目时前端/后端独立选择，默认 Svelte + Rust；不是 `plugin-tools template --lang` 的语言模板 |
| `samples/hello-*` | 四份等价的手写参考实现（Rust / C / Shell / PowerShell），同一组五能力 |
| `plugins/<id>` | 真实插件；每个插件的 `package/` 是唯一打包根 |
| `flows/` | 跨插件的 `flow/2.0` 工作流（目前有 `poster-from-brief`：openai + mcp + photocraft 出海报） |
| `tools/cli` | 单二进制工具链 `plugin-tools`：template / build / units / dev / devkey / sync / check |
| `tools/cross-env.sh` | 目标三元组到交叉工具链的唯一表 |
| `tools/pack.sh` | 在 docker 里构建打包（给 `build.sh` 的信号是 `SVCD_DOCKER=1`） |
| `tools/tag.py` | 发布打 tag、改版本 |
| `tools/check-shell.py` / `check-vendor.py` | 仓库守卫：脚本换行/可执行位、vendor 里不许提交二进制 |
| `skills/svcd-plugin/SKILL.md` | 给 AI/开发者的快速执行手册：决策表、脚手架、验收命令、失败速查 |
| `skills/webxui/SKILL.md` | 给 AI 的 WebXUI 页面创建手册：项目/页面/草稿、语义 ops、预览导出与失败处理 |
| `skills/qiniu-prebuild/SKILL.md` | 把预构建包镜像到七牛 `prebuild/<project>/<version>/` 的通用 Skill：自包含工具、manifest、dry-run、凭据/CI 与回读验证 |

模板是唯一真源。`samples/hello-*` 是手写参考实现，不要为了迁就样例去改模板；由模板生成的项目也不要在模板目录里手改。复合应用工程（`--lang app`）是静态 UI + flow 定义 + 依赖 `.spk` 的工程，见 §9.2 的构建过程说明和 ADR-0008。WebXUI 项目模板独立放在 `templates/webxui/`，不由 `plugin-tools template` 消费，见 ADR-0165；新增前端/后端模板只需增加 `frontends/<id>/` 或 `backends/<id>/` 并按需重建 plugin-tools/template core/WebXUI。

---

## 1. 准备工具链

### 1.1 你需要什么

最低配置：

- **Git** 和一个终端。Windows 建议用 Git Bash；仓库里的 `tools/*.sh` 和 CI 都按 bash/sh 写。
- **Rust stable**（`cargo` / `rustc`）：`plugin-tools` 本身是 Rust 二进制；Rust 插件也用它。
- **宿主 `svcd`**：本地安装测试需要它。`plugin-tools build` 只负责编排，真正的 `plugin bundle` / `plugin verify` 来自宿主。
- 目标语言的前置：C 插件需要 `cc`；shell 插件目标机需要 `sh`；PowerShell 插件需要 `powershell`（Windows）或 `pwsh`（Linux/macOS）。

可选：

- Python 3：跑 `tools/check-shell.py`、`tools/check-vendor.py`、`tools/config-check-test.sh`、`tools/tag.py`。
- Docker：用 `tools/pack.sh` 在容器里构建，避免本机装交叉工具链。
- 交叉工具链：见 §9.7。

### 1.2 克隆仓库

```bash
git clone https://github.com/webxxxxx/plugins.git
cd plugins
git switch -c feat/my-plugin
```

如果要走 PR 流程，先 fork，再把 `origin` 指到自己的 fork，`upstream` 指到上游：

```bash
git remote rename origin upstream
git remote add origin git@github.com:<你的账号>/plugins.git
```

### 1.3 构建 `plugin-tools`

在仓库根执行：

```bash
cargo build --release --manifest-path tools/cli/Cargo.toml
export PATH="$PWD/tools/cli/target/release:$PATH"
```

Windows PowerShell：

```powershell
cargo build --release --manifest-path tools/cli/Cargo.toml
$env:PATH = "$PWD\tools\cli\target\release;$env:PATH"
```

验证：

```bash
plugin-tools
plugin-tools --help
```

`plugin-tools` 自身不依赖外部 Node/Python 或解释器；它读取模板、执行 `build.json`、调用宿主的 `plugin bundle` / `plugin verify`。标准 WebXUI 后端工程（Rust/C/PowerShell 标准脚本）在 `build` 时可用内嵌 QuickJS 构建前端（`--frontend auto|quickjs|vite`，默认 `auto`），再执行对应后端 `build.sh` 的后端步骤；QuickJS 不支持的页面（例如第三方 npm 依赖）在有 pnpm 时回退 Vite；其 crate 也供 `template` core 与 WebXUI 共用。

### 1.4 准备宿主的 `plugin` 入口

`plugin-tools` 默认在 `PATH` 里找名为 `plugin`（Windows 为 `plugin.exe`）的可执行文件。宿主是 multicall 二进制：同一个文件按 `argv[0]` 分派成 `svcd` / `svc` / `plugin` / `mcp`。所以**文件名必须是 `plugin`**，不能直接指向叫 `svcd` 的文件。

如果机器上已经装好 svcd：

```bash
mkdir -p "$HOME/.local/bin"
cp "$(command -v svcd)" "$HOME/.local/bin/plugin"
export PATH="$HOME/.local/bin:$PATH"
```

Windows：

```powershell
New-Item -ItemType Directory -Force "$env:USERPROFILE\bin" | Out-Null
Copy-Item (Get-Command svcd).Source "$env:USERPROFILE\bin\plugin.exe"
$env:PATH = "$env:USERPROFILE\bin;$env:PATH"
```

如果还没装宿主，直接构建一份：

```bash
git clone https://github.com/webxxxxx/plugin-manager.git "$HOME/src/plugin-manager"
cargo build --release --manifest-path "$HOME/src/plugin-manager/Cargo.toml"
mkdir -p "$HOME/.local/bin"
cp "$HOME/src/plugin-manager/target/release/svcd" "$HOME/.local/bin/plugin"
export PATH="$HOME/.local/bin:$PATH"
```

验证：

```bash
plugin
```

也可以用 `SVCD_PLUGIN_BIN` 指定绝对路径，但同样要保证它是以 `plugin` 名字被调用的副本：

```bash
export SVCD_PLUGIN_BIN="$HOME/.local/bin/plugin"
```

### 1.5 启动宿主

本地开发用 user mode 即可，不需要 root：

```bash
svcd --install --no-service     # 装到当前用户目录，不注册系统服务
export PATH="$HOME/.local/share/svcd/bin:$PATH"
svcd start
svcd status
```

控制台默认在 <http://127.0.0.1:8787/>。插件安装、启动、停止、日志都通过这个 daemon 的控制通道完成；`plugin verify` 和 `plugin bundle` 是本地命令，不需要 daemon。

---

## 2. 从模板创建插件

### 2.1 交互式

在仓库根执行：

```bash
plugin-tools template my-plugin
```

它会先列出 7 个目标三元组让你选（可多选），再按平台集合给出可选语言（`rust` / `c` / `shell` / `powershell` / `script` / `app`，其中 `app` 是复合应用工程）。选择结果会写进 `.plugin.json`，后续 `build` 默认按这个集合构建。

### 2.2 非交互式（脚本/AI 推荐）

一次给全参数：

```bash
plugin-tools template my-plugin \
  --platforms x86_64-unknown-linux-musl,x86_64-pc-windows-msvc \
  --lang rust \
  --ui web \
  --desc "my first svcd plugin" \
  --dir plugins
```

stdin 不是终端时不会提问：缺 `--platforms` 或 `--lang` 会直接报错并列出允许集。参数规则：

| 参数 | 说明 |
| --- | --- |
| `--platforms <a,b>` | 逗号分隔的目标三元组；必须是下面 7 个之一 |
| `--lang <id>` | `rust` / `c` / `shell` / `powershell` / `script`；可选项由平台集合决定 |
| `--ui <kind>` | `headerless` / `web` / `gui`；缺省 `headerless` |
| `--desc <text>` | 清单里的 `desc` |
| `--dir <path>` | 生成到哪，相对当前目录，默认 `plugins` |
| `--template-repo <local\|git>` | 模板来源；默认从当前目录向上找本仓库 |
| `--refresh` | 强制重新 clone 模板仓库（git 地址时） |
| `--conf <json>` | 从 JSON 读参数，命令行优先 |
| `--force` / `--no-force` | 覆盖已存在目录 |

`--conf` 示例：

```json
{
  "dir": "plugins",
  "lang": "script",
  "platforms": ["x86_64-unknown-linux-musl", "x86_64-pc-windows-msvc"],
  "desc": "wireguard plugin",
  "ui": "web",
  "force": false
}
```

```bash
plugin-tools template my-plugin --conf /tmp/my-plugin.json
```

### 2.3 平台与语言的组合规则

目标三元组只有这 7 个：

```
x86_64-unknown-linux-musl
aarch64-unknown-linux-musl
armv7-unknown-linux-musleabihf
x86_64-unknown-linux-gnu
x86_64-pc-windows-msvc
aarch64-apple-darwin
x86_64-apple-darwin
```

语言的可用范围由平台集合决定：

| 平台集合 | 可用语言 |
| --- | --- |
| 全 unix（Linux / macOS） | `rust` / `c` / `shell` / `powershell`（`pwsh`） |
| 全 Windows | `rust` / `c` / `powershell` |
| 跨 OS 家族 | `rust` / `c` / `script` |

`rust` / `c` 是一个二进制管所有平台；`shell` 到不了 Windows；`powershell` 在 unix 上叫 `pwsh`，且需要目标机装了 PowerShell；`script` 为 unix 生成 POSIX sh、为 Windows 生成 PowerShell，一个清单管两个家族。

### 2.4 UI 形态

`--ui` 直接对应清单的 `ui.type`：

| 值 | 生成物 | 清单 |
| --- | --- | --- |
| `headerless` | 不带页面 | `{"type":"headerless"}`，没有 `entry` |
| `web` | 带 `package/payload/web/index.html` 和 `plugin-ui.mjs` | `{"type":"web","entry":"index.html"}` |
| `gui` | 与 `web` 相同文件，桌面 WebView 复用 | `{"type":"gui","entry":"index.html"}` |

页面由宿主反代，不是插件自己的 HTTP 服务。后面 §6.6 讲前端怎么写。

### 2.5 生成出来的目录

Rust 模板（其余语言结构等价，入口文件不同）：

```
plugins/my-plugin/
├── .plugin.json             项目身份：name / language / platforms
├── build.json               构建配方
├── Cargo.toml               Rust 依赖（path 指向随工程复制的 sdk/rust）
├── sdk/rust/                模板创建时从模板仓库复制的 SDK（可独立构建）
├── README.md                模板说明
├── src/main.rs              你的代码
└── package/                 唯一打包根
    ├── manifest.json        手写源清单
    └── payload/
        ├── bin/             构建产物落点（git 忽略）
        └── web/             UI（--ui web/gui 时存在）
            ├── index.html
            └── plugin-ui.mjs
```

`script` 项目还会生成：

```
platforms/
├── my-plugin.sh             Unix 侧实现
├── my-plugin.ps1            Windows 侧实现
├── lib/svcd-plugin.sh       Unix 侧 SDK 副本
├── lib/SvcdPlugin.ps1       Windows 侧 SDK 副本
├── unix.json                unix 家族的 interpreter + exec
└── windows.json             windows 家族的 interpreter + exec
```

`platforms/` 是**构建时的覆盖层**，不进包；构建时只把当前平台家族需要的脚本和 SDK 副本复制进 `package/payload/`。

生成后先确认三件事：

```bash
cd plugins/my-plugin
test -f package/manifest.json && test -f build.json && test -f .plugin.json
find . -maxdepth 1 \( -name target -o -name dist -o -name out \) -print
```

`find` 没有输出才对：生成目录里不应该带构建产物。构建产物后续由 `plugin-tools build` 生成，并在 `.gitignore` 里忽略。

### 2.6 模板从哪来

`plugin-tools template` 默认从当前目录向上找本仓库的 `templates/`。也可以显式指定：

```bash
plugin-tools template my-plugin \
  --template-repo . \
  --lang rust \
  --platforms x86_64-unknown-linux-musl
```

git 地址会按 URL 缓存在临时目录；`--refresh` 强制重新 clone。`PLUGIN_TOOLS_REPO` 环境变量在没有 `--template-repo` 时生效。

---

## 3. 项目文件与打包模型

### 3.1 `.plugin.json`：项目身份

这是**项目**的元数据，不是包清单。生成的 `.plugin.json` 长这样：

```json
{
  "name": "my-plugin",
  "language": "rust",
  "platforms": [
    "x86_64-unknown-linux-musl",
    "x86_64-pc-windows-msvc"
  ]
}
```

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `name` | 是 | 必须等于 `package/manifest.json` 的 `id`；CI 会检查 |
| `language` | 是 | `rust` / `c` / `shell` / `powershell` / `script` |
| `platforms` | 是 | 这个项目本地构建/发布构建的平台集合 |
| `ci.platforms` | 否 | 发布矩阵的窄集合；不写就用 `platforms` |
| `toolchains` | 否 | 发布 CI 需要额外安装的工具链；`rust` 项目默认有 `["rust"]`，shell 调 Go 内核写 `["go"]` |
| `variants` | 否 | 同一三元组再出一个设备专用包；见 §5.6 |

显示名（中文名）写在 `package/manifest.json` 的 `name`，不要写进 `.plugin.json`。命令与文件名只认 `id`。

### 3.2 `build.json`：构建配方

Rust 模板：

```json
{
  "build": {
    "command": ["cargo", "build", "--release", "--target", "{platform}"],
    "artifact": "target/{platform}/release/{name}"
  }
}
```

C 模板：

```json
{
  "build": {
    "command": [
      "{cc}", "-std=c11", "-O2", "-Wall", "-Wextra",
      "-o", "out/{name}", "src/main.c"
    ],
    "artifact": "out/{name}"
  }
}
```

Shell / PowerShell / script 模板：

```json
{ "build": null }
```

规则：

- `build.command` 在**项目根**执行，非空数组；`build.artifact` 必填。
- 占位符：`{name}` 是插件 **id**（不是显示名），`{version}` 是清单版本，`{platform}` 是目标三元组，`{device}` 是设备变体（通用包为空串），`{cc}` 是 C 编译器（`$CC` 优先，否则 `gcc`）。
- `build.env` 可选，按 `"*"` 或具体三元组分层；命令运行时还会拿到 `SVCD_DEVICE`。
- `build.kind` 可选：`"core"` 表示这个包是**宿主托管的系统组件**（装到 `data/cores`、只升级、不进插件列表），缺省 `plugin`。它只影响目录行的 `kind`；包本身仍是同一种 .spk，清单里写 `kind` 会被拒装。
- 构建完成后，`artifact` 会被复制到 `package/payload/bin/`；上一个平台留下的同名产物（`demo` ↔ `demo.exe`）会先被清掉，避免两个架构一起进包。
- Windows 上如果产物名是 `<exec 文件名>.exe`，构建会在**副本**里把 `exec.path` 改成实际文件名；源 `package/manifest.json` 不变。
- `build: null` 表示没有编译步骤。Shell/PowerShell 脚本本身已经在 `package/` 里，直接打包。

`build.json` 没有语言分支：驱动只执行你写的命令。加语言不需要改工具，只要在 `templates/<lang>/` 放模板并写一份 `build.json`。

Rust 模板创建时会把模板仓库的 `sdk/rust/` 复制到工程内，并把 `Cargo.toml` 的依赖改写成
`path = "sdk/rust"`，所以用 `--dir` 生成到仓库外也能直接构建；仓库里手写的插件仍用
`../../sdk/rust` 直接指向仓库 SDK。模板目录本身（`templates/rust/`）仍写 `../../sdk/rust`，
由生成步骤改写。

### 3.3 `package/manifest.json`：包清单

这是手写的**源清单**。打包器会：

- 计算 `files[]`（路径、大小、sha256、mode）；
- 写入 `platform`（目标三元组）；
- 生成 `signature.json`（签名时）；
- 固化为 `schema: 1`。

所以源清单里**不要写** `platform`、`files[]`、`signature.json`，它们是派生字段。

源清单的核心结构：

```json
{
  "schema": 1,
  "id": "my-plugin",
  "name": "我的插件",
  "version": "0.1.0",
  "desc": "一句话说明",
  "protocol": 1,
  "exec": { "path": "payload/bin/my-plugin", "ready": "notify" },
  "capabilities": []
}
```

后面 §5 逐字段讲约束。

#### `minSvcd`：声明宿主最低版本

如果插件用到了**某个 svcd 版本才引入的清单特征**（例如 `tray.items` 是 0.1.76 才有的），在源清单里加：

```json
"minSvcd": "0.1.77"
```

- 值必须是 `x.y.z`，不带 `v`（写 `v0.1.77` 会被拒绝）。
- 宿主在反序列化清单之前先读它；自身版本低于声明值时直接拒绝安装：
  `plugin requires svcd >= 0.1.78; this daemon is 0.1.77 — upgrade svcd first`。
  这样老宿主不会先在某个新字段上报 `unknown field`。
- 只有**旧宿主无法正确运行该插件**时才提升；普通字段变更或旧宿主能忽略的改动不需要动它。
- 这条 preflight 从 0.1.77 起才有；更老的宿主会忽略 `minSvcd`，行为与没有声明相同（仍可能报 `unknown field`，商店需要按此字段过滤）。
- 发布前手写确定：`tools/tag.py` 只 bump `version`，不会推导 `minSvcd`；它会随清单一起进 `.spk`。

### 3.4 `platforms/`：按平台覆盖清单

`package/manifest.json` 只写**所有平台共享**的字段。需要按平台换入口、解释器或生命周期时，在项目根放：

```
platforms/unix.json           unix 家族（Linux / macOS）
platforms/windows.json        Windows 家族
platforms/<三元组>.json       单个平台的例外层
```

合并顺序：

```
package/manifest.json
  → platforms/<家族>.json
  → platforms/<三元组>.json
```

每一层都是同一个扁平 JSON 对象，规则只有三条：

- 同名顶层键**整段替换**（`lifecycle` 是一个键，要么全写，要么不写）；
- `null` 表示删除这个键；
- `id` / `version` 不许改（它们决定产物名和发布线）。

例子：同一个插件在 Windows 用 PowerShell 入口，在 unix 用 sh 入口：

```json
// platforms/unix.json
{
  "interpreter": { "name": "sh" },
  "exec": { "path": "payload/bin/demo.sh", "ready": "notify" }
}
```

```json
// platforms/windows.json
{
  "interpreter": {
    "name": "powershell",
    "args": ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]
  },
  "exec": { "path": "payload/bin/demo.ps1", "ready": "notify" }
}
```

`platforms/` 里还能直接放入口脚本：`.sh` 归 unix，`.ps1` / `.cmd` / `.bat` 归 windows；构建时只把当前平台的脚本复制到 `payload/bin/`。`platforms/lib/` 是同一规则的 SDK 副本目录，构建时进 `payload/lib/`。所以 Linux 包里不会带 `SvcdPlugin.ps1`。

`platforms/` 文件名只认 7 个三元组和 `unix` / `windows`，别的名字构建直接报错——没人会读到的覆盖文件就是拼错了。

### 3.5 `package/` 里到底放什么

```
package/
├── manifest.json
├── config/                 配置模板（可选）
├── config.schema.json      配置表单（可选）
├── icons/                  图标（可选）
└── payload/
    ├── bin/                入口和随包二进制
    ├── lib/                SDK 副本（shell/powershell）
    └── web/                UI 静态文件
```

必须遵守：

- 源码、`Cargo.toml`、`build.json`、`.plugin.json`、`vendor/`、`target/`、`dist/` 都在 `package/` **外面**。
- 入口脚本在 git 里要有可执行位（100755）。包里的 mode 来自源文件，发布流水线只会收紧，不会补上。用 `git update-index --chmod=+x path/to/script`；`tools/check-shell.py` 会检查。
- 脚本之间互相调用时写成 `sh "$HERE/x.sh"`，不要依赖可执行位。
- 随包的 SDK 副本不要手改；改 `sdk/` 后跑 `plugin-tools sync`。它只刷新插件已经带着的副本，不会给不用 toolkit 的页面新增文件。

### 3.6 构建单元、变体与设备

`plugin-tools units` 是“这个项目会产出哪些包”的唯一答案：

```bash
plugin-tools units
```

```text
x86_64-unknown-linux-musl		my-plugin-0.1.0-x86_64-unknown-linux-musl.spk
aarch64-unknown-linux-musl		my-plugin-0.1.0-aarch64-unknown-linux-musl.spk
```

`--json` 会带 `overlay` 字段（`variants/<unit>/`）。

同一个三元组要出“通用包 + 设备专用包”时，在 `.plugin.json` 写：

```json
{
  "variants": [
    {
      "device": "sr6110",
      "platforms": ["aarch64-unknown-linux-musl"]
    }
  ]
}
```

构建会为每个平台出通用包，再为变体额外出一个包：

- 变体包的 `compat.devices` 由构建写进那一份清单，**不要写在 base manifest 里**（否则通用包也被锁死）；
- 产物名追加 `-<device>`，例如 `my-plugin-0.1.0-aarch64-unknown-linux-musl-sr6110.spk`；
- 变体专属文件放 `variants/<device>/`，目录结构和 `package/` 相同；通用包用 `variants/universal/`；
- `build.json` 能拿到 `{device}` 和 `SVCD_DEVICE`，用来挑该拷哪个二进制；
- `build --platform <t>` 不带 `--device` 只打通用包；`build --device <id>` 只打变体。

两个包共用 `id` 和版本号，所以宿主上只有一个安装槽；商店把它们折成一行、行内选变体。

---

## 4. 运行模型：宿主怎么跑你的插件

### 4.1 被监督的永远是 `exec`

manifest 的 `exec` 是唯一的被监督进程。它必须是**前台**进程，不能自我 daemonize。常见形态：

- Rust / C：编译出的二进制直接跑协议循环；
- Shell：入口脚本准备完资源后 `exec` 真正的服务，例如 `exec "$HERE/meow" run`；
- PowerShell：入口脚本调用 `Invoke-SvcdPlugin`。

不要写“看护脚本 + 本体”两层。脚本准备完就 `exec` 掉自己：

```sh
# 错误：服务成了子进程，ps 里有两个进程，宿主停的是脚本
service --foreground &

# 正确：脚本变成服务本体，pid 不变，退出码和进程组都属于服务
exec "$HERE/service" --foreground
```

### 4.2 三种就绪方式

`exec.ready` 决定宿主怎么判断“起来了”：

| 值 | 判定 | 有无协议通道 | 能力怎么投递 |
| --- | --- | --- | --- |
| `notify`（缺省） | 在协议通道上收到第一个合法应答（通常是 `svcd.ping`） | 有 | SDK 的 handler 回答 `tools/call` |
| `exec` | spawn 成功即就绪 | 无 | 每个能力必须声明 `hook` |
| `port` | 宿主能连上 `exec.port` | 无 | 每个能力必须声明 `hook` |

`ready: port` 还要写：

```json
"exec": {
  "path": "payload/bin/myd",
  "ready": "port",
  "port": 7893,
  "probe_addr": "127.0.0.1"
}
```

- `port` 必填，1..65535；`probe_addr` 只能是 IP 字面量，默认 `127.0.0.1`。
- `exec` / `port` 不能声明协议通道能力；`capabilities[].hook` 只能给它们用。

最常见的启动失败：**脚本插件没写 `"ready": "exec"`**。缺省是 `notify`，宿主会等 `svcd.ping`，而脚本根本没有协议循环，于是 `plugin start` 超时。只用 shell 包装一个常驻进程时，明确写 `ready: "exec"`。

### 4.3 协议 1 与协议 3

| 项 | 协议 1 | 协议 3 |
| --- | --- | --- |
| 帧 | 一行一个 JSON（NDJSON） | `u32 len \| u32 stream_id \| payload` |
| JSON-RPC | 宿主给的 stdio 管道（Rust SDK 服务入口私有接管） | stream 0 |
| raw 流 | 没有 | stream ≥ 1，配给 `/raw` WebSocket 订阅者 |
| SDK | `svcd_plugin::serve` | `svcd_plugin::multiplex::serve` |
| 适用 | 只调用 + 推送 | 调用 + 推送 + 二进制流 |

协议 2 是历史上的长度前缀 JSON 帧，宿主还能读，但当前 SDK/模板不提供实现；新插件只选 **1** 或 **3**。

协议 3 的关流走控制流：stream `0xFFFFFFFF` 的 payload 是 `{"op":"close","stream":N}`。宿主在 `/raw` 订阅者离开时发给插件（触发 `raw_closed`）；插件用 `Streams::close(stream)` 发它，宿主把该 WebSocket 干净关闭（1000）。本地 close 之后该流立刻拒后续帧（`SendError::Closed`）；往已被宿主关掉的流写数据，宿主会回一个 close，而不是静默丢弃。

raw 单帧默认 1 MiB（宿主 `ws_raw_max_bytes`）。宿主调大过就用 `multiplex::serve_with(..., Limits { raw_frame_max, .. })` 对齐；否则 SDK 放行、宿主仍会丢。写侧有界队列满时返回 `SendError::Busy`，不要阻塞读循环；宿主发来的 raw 帧在插件落后超过 64 帧时会被丢掉，raw 本身不保证送达。

两种协议共享同一套方法：

| 方法 | 谁回答 |
| --- | --- |
| `svcd.ping` | SDK 自动回 `{"ok":true}`，不要自己实现 |
| `svcd.status` | SDK 调 `Plugin::status()`（shell 是 `svcd_status`）；C/PowerShell 固定 `running` |
| `svcd.shutdown` | SDK 自动回 `null` 并退出 |
| `tools/call` | SDK 校验能力名后交给你的 handler |
| 其他通知 | 没有 `id` 的通知不回复 |

结果形状固定：

```json
{
  "content": [{ "type": "text", "text": "结果文本" }],
  "isError": false
}
```

错误码：`-32700` 解析失败、`-32601` 方法不存在、`-32602` 未知能力、`-32603` 过载。单帧上限 1 MiB；超过的请求会被拒。

Rust SDK 的调用处理在线程池里，读循环继续处理 ping/status/shutdown；协议 3 还有一条 raw 线程和一条写线程。插件对象被 `Mutex` 串行化，所以 handler 不要做十几秒的阻塞工作。

### 4.4 能力只有一种投递方式

一个能力要么走**协议通道**，要么走**一次性 hook**，不能两者都声明：

- `ready: notify` 的通道插件：能力由 SDK 的 handler 回答，**不许**写 `capabilities[].hook`；
- `ready: exec` / `port` 的无通道插件：**每个**能力都必须写 `hook`，否则这个工具永远答不上来。

无通道插件示例：

```json
{
  "exec": { "path": "payload/bin/myd", "ready": "exec" },
  "capabilities": [
    {
      "name": "status",
      "desc": "读取状态",
      "inputSchema": { "type": "object", "properties": {} },
      "hook": { "path": "payload/bin/myd", "args": ["status"], "timeout": 10 }
    }
  ]
}
```

钩子的语义在 §8.6 详述。

### 4.5 一个进程、一条主线程

路由器上的内存预算很紧，默认形态是**一个插件一个进程**。四条规矩：

1. **被监督的进程就是本体**，不要“看护脚本 + 本体”两层。
2. 原本让看护循环做的事，放到生命周期钩子或主循环里：
   - 迁移、播种数据、生成配置、校验 → `lifecycle.start`；
   - 起来之后才能做的动作（等端口、挂路由/防火墙） → `lifecycle.started`；
   - 收尾 → `lifecycle.stop`；
   - 周期任务 → 自己的主循环。
3. **周期任务用“一拍”入口，不要 `&`**。每 N 秒跑一次的动作提供 `--once`，由主循环调用；不带参数手跑时才进循环。这样稳定态永远只有一个进程，也不会留下孤儿。
4. **能力 hook 只改状态**。要按新配置重来，返回 `{"restart":true}` 让页面调 `ui.restartSelf()`；hook 里不要起进程或杀进程组。

线程预算：

- `ready: notify` 的 Rust 插件：SDK 开 1 条读线程 + 4 条工作线程（队列 64）+ 协议 3 的写线程/raw 线程；
- `ready: exec` / `port`：没有协议循环，主线程只有你的一条；
- 阻塞等待放进生命周期钩子（各有自己的 timeout），不要放进主循环。

验证：

```bash
ls /proc/<pid>/task | wc -l          # exec 插件应接近 1
ps -e -o pid,ppid,args | grep <id>   # 稳定态只应看到本体
```

### 4.6 宿主注入的环境

插件进程和生命周期/能力 hook 只拿到三个目录变量：

| 变量 | 用途 |
| --- | --- |
| `SVCD_PLUGIN_DIR` | 插件安装目录，包含版本目录、`config`、`data/` |
| `SVCD_LOG_DIR` | 日志根；**不要自己写日志文件**，用 stderr |
| `SVCD_TEMP_DIR` | 临时根；blob 结果写到 `incoming/` |
| `SVCD_SELF_BIND` | 仅 core 包：宿主自监听地址 `host:port`，供运行期回环兜底 |

工作目录是 `SVCD_PLUGIN_DIR`。插件**拿不到** `SVCD_CONFIG_DIR` / `SVCD_DATA_DIR`（守护进程自己的配置/数据根）——这是有意的隔离。自己的状态一律写 `<SVCD_PLUGIN_DIR>/data/`。

生命周期/能力 hook 也遵守这份环境；`SVCD_PLUGIN_ID` / `SVCD_PLUGIN_VERSION` / `SVCD_ACTION` 是**安装/卸载 hook** 的契约，不是 lifecycle 的，不要在 lifecycle 里依赖。`SVCD_STOP_REASON` / `SVCD_LAST_EXIT` 只在 `stop` 里出现。

---

## 5. Manifest 参考（schema 1）

> 注意两个不同的 `schema`：
>
> - 清单顶层的 `schema` 恒为 **1**，由打包器盖章；
> - `config.schema.json` 里的 `schema` 是**配置表单**的版本，新插件写 **2**。
>
> 两者没有关系。

### 5.1 顶层字段总表

| 字段 | 必填 | 约束 |
| --- | --- | --- |
| `schema` | 是 | 只能是 `1`；打包器会覆盖成 1 |
| `id` | 源清单可省略，包内必须有 | `[a-z0-9][a-z0-9_-]{0,63}`，不能是 `svc` / `svcd`；省略时打包器取项目目录名 |
| `name` | 是 | 显示名，1..128 字符，不能有控制字符；可以中文 |
| `version` | 是 | 恰好三段十进制数字：`X.Y.Z` |
| `desc` | 是 | 一句话描述 |
| `author` | 否（发布建议写） | `{name, url?}`；`name` 1..128；`url` 绝对 http(s) |
| `homepage` | 否（发布建议写） | 项目主页，绝对 http(s)，≤2048 字符，无空白 |
| `detailUrl` | 否（发布建议写） | 商店抓取 Markdown 的地址，**仅 https**，≤2048 |
| `license` | 否（发布建议写） | SPDX 短名，1..64 字符 |
| `platform` | 打包器写 | 目标三元组；源清单不要写 |
| `protocol` | 是 | `1` / `2` / `3`；新插件用 1 或 3 |
| `exec` | 是 | 被监督进程；见 §5.2 |
| `interpreter` | 否 | 脚本解释器；见 §5.2 |
| `lifecycle` | 否 | `start` / `started` / `stop` / `status`；至少声明一个动作；见 §8 |
| `remain_after_exit` | 否 | 一次性服务；见 §5.7 |
| `dependencies` | 否 | 依赖的服务 id 数组 |
| `capabilities` | 否 | 能力数组；见 §5.3 |
| `config` | 否 | 配置模板路径；见 §5.4 |
| `configSchema` | 否 | 配置表单文件；见 §7 |
| `configCheck` | 否 | 跨字段语义校验；见 §7.7 |
| `agentExtensions` | 否 | Agent 扩展声明指针；固定为 `payload/web/agent-extensions.json`，见 §5.4.1 |
| `ui` | 否 | `{type, entry?}`；见 §5.5 |
| `icons` | 否 | `{png?, ico?, icns?, svg?}`；见 §5.5 |
| `tray` | 否 | 桌面托盘项，**一个对象**；可用 `items[]` 声明多个菜单动作；见 §5.5 |
| `hooks` | 否 | 安装/卸载 hook，不是 lifecycle；见 §8.9 |
| `compat` | 否 | `{devices: [...]}`；见 §5.6 |
| `files` | 打包器写 | 源清单不要写 |
| `signature.json` | 打包器写 | 源清单不要写 |

### 5.2 `exec` 与 `interpreter`

`exec` 必填 `path`，路径是包内相对路径，且必须在 `files[]` 里。可选字段：

```json
"exec": {
  "path": "payload/bin/my-plugin",
  "args": ["run"],
  "env": { "MY_FLAG": "1" },
  "ready": "notify"
}
```

| 字段 | 说明 |
| --- | --- |
| `path` | 包内相对路径；必须存在于包内 |
| `args` | 传给入口的参数数组 |
| `env` | 额外的环境变量；不要放秘密（包是明文） |
| `ready` | `notify`（缺省） / `exec` / `port` |
| `port` | 仅 `ready: "port"`；1..65535 |
| `probe_addr` | 仅 `ready: "port"`；IP 字面量，默认 `127.0.0.1` |

`interpreter` 用于脚本 payload：

```json
"interpreter": {
  "name": "sh",
  "args": []
}
```

需要版本约束时写数字约束（例如 Python 插件）：

```json
"interpreter": { "name": "python", "version": ">=3.10,<4" }
```

| 字段 | 规则 |
| --- | --- |
| `name` | PATH 上的裸命令名，不能带路径或空格 |
| `args` | 解释器参数；例如 PowerShell 的 `["-NoProfile","-ExecutionPolicy","Bypass","-File"]` |
| `version` | 可选数字约束；省略时只校验存在，不执行版本探测 |

注意：

- 声明了 `interpreter`，就**必须真的有脚本 payload**；全是原生二进制时声明解释器会被拒。
- **lifecycle / capability hook 如果是脚本，manifest 必须声明 `interpreter`**；加载时脚本 hook 找不到解释器会直接拒绝。`exec` 本身可以靠 shebang 直接跑，但为了让 hooks 和跨平台行为一致，脚本插件建议始终声明。
- `sh` **不要写 `version`**：Debian 的 `sh` 是 dash，`--version` 会报错，安装会被拒。
- PowerShell：Windows 写 `powershell`；Linux/macOS 写 `pwsh`。**不要写 `version`**（`powershell --version` 不是合法参数，探测会失败）。
- Windows 上解释器必须是 `.exe` / `.com`；`.cmd` / `.bat` 不会被当作解释器，避免 spawn 依赖 shell。
- Python 3 的 Windows Store 占位符可能是 0 字节存根；用 `python` 或 `py`，别写 `python3`。

### 5.3 `capabilities`

每个能力是 MCP 面上的一个工具，工具名是 `<id>.<capability>`：

```json
{
  "name": "echo",
  "desc": "回显一条消息",
  "inputSchema": {
    "type": "object",
    "properties": {
      "message": { "type": "string" }
    },
    "required": ["message"],
    "additionalProperties": false
  },
  "outputSchema": {
    "type": "object",
    "properties": { "message": { "type": "string" } },
    "required": ["message"]
  }
}
```

| 字段 | 必填 | 规则 |
| --- | --- | --- |
| `name` | 是 | 非空；不能以 `svc.` 开头；不能是 `start`；同一插件内唯一 |
| `desc` | 是 | 给 MCP 客户端和 UI 看的说明 |
| `inputSchema` | 是 | JSON Schema；会投影进 MCP `tools/list` |
| `outputSchema` | 否 | 只做声明/投影；不写 = 未声明，`{}` = 任意 |
| `hook` | 否 | 仅无通道插件；见 §4.4 / §8.6 |

关键事实：

- **宿主不会按 `inputSchema` 校验参数**。它只是把 schema 声明给客户端；真正的参数检查在你的 handler 里。缺参、类型不对要返回明确错误，不要 panic。
- **`outputSchema` 不会在运行期校验返回值**。它只影响 MCP 的 `tools/list` 投影。返回结构化 JSON 文本时才值得声明。
- `inputSchema` / `outputSchema` 必须是合法 JSON；`additionalProperties: false` 是本仓库的惯例，能避免客户端塞未知字段。
- 能力名和代码分支必须一一对应。Rust 模板自带 `cargo test` 做 drift 检查；shell/PowerShell/script 没有编译期检查，改一处必须同步另一处。

### 5.4 `config` / `configSchema` / `configCheck`

```json
{
  "config": "config/config.toml",
  "configSchema": "config.schema.json",
  "configCheck": {
    "path": "payload/bin/my-plugin",
    "args": ["--check-config"]
  }
}
```

- `config` 是**配置模板**，必须在 `files[]` 里。宿主安装时把它复制到 `<插件目录>/config`，用户编辑的是活动副本；模板更新时宿主会写 `config.new` 提示。
- `configSchema` 是配置表单文件，必须在 `files[]` 里，且必须是**独立文件**（不能等于 `config`）。不写时宿主按 `<config>.schema.json`，再按 `config.schema.json` 找。
- `configCheck` 只有 `{path, args}` 两个字段；`path` 必须在 `files[]` 里，并且必须声明了 `config`。详见 §7.7。

### 5.4.1 `agentExtensions` 与 Agent 扩展清单

插件可声明由 Agent 发现并管理的扩展（`panel` / `content` / `interactive`）；宿主只校验并索引声明，启用状态由 Agent 的「设置 → 扩展」管理，插件自己的配置仍归插件/扩展 UI。

```json
{
  "agentExtensions": "payload/web/agent-extensions.json"
}
```

- `agentExtensions` 必须固定指向 `payload/web/agent-extensions.json`，该文件要在 `files[]` 里；`kind` 仍是宿主路由字段，不用来表达扩展类型。
- 清单文件 JSON 形状：`{"protocol": 1, "extensions": [{"id", "title", "type", "entry", "permissions", "description?", "icon?", "model?"}]}`；`id` 为插件内唯一 slug（全局 id 为 `<pluginId>/<extensionId>`），`entry` 相对 `payload/web/` 且目标文件必须登记在 `files[]`，`type` 当前约定 `panel` / `content` / `interactive`；`model` 只收结构化 `syntax` 列表，不接受任意系统提示。
- 宿主在安装/启动扫描时解析并缓存摘要，通过插件列表/清单接口暴露；插件列表图标右下角出现 Agent 扩展角标，悬停与详情展示扩展 id、类型、权限。Agent 侧 `extensions.json` 只保存启用状态，不重复保存插件配置。
- 宿主校验入口见 plugin-manager 的 `src/manage/model/agent_extensions.rs`；扩展类型与运行时由 Agent 插件解释。
- 新增一种扩展：先为扩展类型新增独立模块并注册（Agent 的 `src/extensions/kinds/<type>.rs` + 前端对应宿主模块），再新增扩展模块目录（入口文件与可选渲染器）并在 `agent-extensions.json` 添加一条 `type` 指向该类型的声明；不改核心注册表或设置页表单，插件自己的配置留在来源插件/扩展页面。
- `panel` 扩展可声明可选 `placement`（`topbar` / `sidebar` / `drawer` / `composer`，缺省 `topbar`）决定 Agent 入口挂载位置（顶栏按钮、侧栏按钮、右侧抽屉边缘入口或输入框上方工具条）；入口由 Agent 在独立 iframe 中加载来源插件的 `/plugin-ui/<id>/<token>/` 页面，面板 JS 不注入 Agent 主 DOM（同源沙箱是宿主 `/plugin-ui/<id>/<token>/rpc` 令牌/cookie 校验所需）。iframe 消息桥协议 v1 使用 `{source, version, type, ...}`：Agent→面板 `init`/`theme`/`context`，面板→Agent `ready`/`insertPrompt`/`newSession`/`openFile`/`revealPath`/`notify`/`close`；`insertPrompt`/`newSession` 需 `composer.insert`、`openFile` 需 `file.open`、`revealPath` 需 `file.reveal`，`context.read` 控制会话/工作区是否下发，消息按来源/版本/字段/大小与权限白名单校验。
- `interactive` 扩展用于回复里的受控交互：当前内置 `question` 扩展用 `question` 围栏输出 JSON 题目（`id`、`title`、`multiple?`、`options[{id,label}]`，可选 `recommendation: {selected:[optionId...]}`，合法推荐是当前选项 id、单选恰好一个、多选至少一个；畸形推荐只被忽略不丢题），原位置渲染单选/多选控件；下一轮 `chat` 可无文字但必须携带 `interaction_responses`（仅 `kind`、`interactionId`、`sourceMessageIndex`、`selected` option id），后端按来源 assistant 消息校验并持久化到用户消息 metadata，只把受控选择结果序列化给模型。前端提交/已答状态由交互核心状态存储管理：待提交选择持久化到 `localStorage`（虚拟列表重建、切换会话、页面重载和更早分页窗口可恢复），已答状态按用户消息 metadata 重放，fork/rewind/裁剪后清理失效来源；新增评分/表单等交互只需注册新 interaction kind 模块与清单，不改 chat 协议与核心存储。

### 5.5 `ui` / `icons` / `tray`

`ui`：

```json
"ui": { "type": "web", "entry": "index.html" }
```

- `type` 只认 `web` / `gui` / `headerless`；
- `web` / `gui` 的页面文件在 `package/payload/web/`，`entry` 默认 `index.html`，必须在 `files[]` 里；
- `headerless` 没有 `entry`；
- 页面由宿主反代到 `/plugin-ui/<id>/<token>/`，不要硬编码绝对路径。

`icons`：

```json
"icons": { "svg": "payload/icons/icon.svg" }
```

- 格式只认 `png` / `ico` / `icns` / `svg`，每种一张，值是包内路径；
- 文件必须存在且非空；单张 ≤1 MiB，总计 ≤2 MiB；
- 桌面打包器用 png/ico/icns；网页商店优先 png，没有 png 时用 svg；
- **目录（商店）另有更紧的上限：单张 ≤256 KiB**。`docs/index.json` 生成时超限的图标只会打一行 warning 然后整条跳过，商店里那条记录就退回默认占位图；选中第一种格式后不会退而试第二种，所以 png 超限时写一张小 svg 也救不回来。图标按实际显示尺寸给（列表 40–52 px，2× 屏 120 px 够用），120×120 的调色板 PNG 只有 6 KB 上下；
- 不做转格式/转尺寸，作者自备合适尺寸。

`tray`（桌面客户端可选；每个插件一个 `tray` 对象，内部可声明多个菜单动作）：

桌面客户端会为**每个**声明了 `tray` 的插件各建一个托盘图标；同一个图标下的右键菜单由 `items` 声明。两种形式共用同一个 `tray` 键，不能混用。

**legacy 单命令形式**（没有 `items`）：

```json
"tray": {
  "name": "打开面板",
  "command": "svc ui --plugin my-plugin",
  "default": "svc ui --plugin my-plugin"
}
```

- `command` 必填，是唯一的右键菜单项；`default` 是双击时执行的 shell 命令行，省略时是 `svc ui --plugin <id>`；两者都是非空、≤2048 字符、无 NUL；
- 这一形式不能写 `items`，也不能写 `state`；
- `name` 是菜单标签和托盘 tooltip。

**菜单形式**（有 `items`，可多条动作）：

```json
"tray": {
  "name": "WireGuard",
  "default": "tun",
  "state": "tray_state",
  "items": [
    {
      "id": "off",
      "label": "关闭",
      "call": "mode",
      "args": { "mode": "off" },
      "group": "mode",
      "checked": true
    },
    {
      "id": "tun",
      "label": "TUN",
      "call": "mode",
      "args": { "mode": "tun" },
      "group": "mode"
    },
    { "id": "open", "label": "打开面板", "action": "open" },
    { "id": "stop", "label": "停止", "action": "stop" }
  ]
}
```

- `name` 是托盘 tooltip；非空，≤64 字符，无控制字符。
- `items` 是**一层扁平菜单**（没有子菜单），按声明顺序显示，1..16 项；每项 `id` 匹配 `[a-z][a-z0-9_-]{0,31}`，同一菜单内唯一；`label` 非空、≤64 字符、无控制字符。
- 每项必须**恰好一种投递**：`call`、`action`、`command` 三选一。
- `call`：必须是 `capabilities[].name` 里已声明的能力；点击时调用 `<id>.<call>`，`args` 是可选的 JSON 对象（≤4096 字节），省略为 `{}`。`start` 可选，默认 `true`：先调 `<id>.start`（45 秒），再调能力（30 秒）；`start: false` 时插件未运行则这次点击失败，不会自动启动。`args` / `start` 只能和 `call` 一起用。
- `action`：桌面客户端内置动作，只认 `open` / `stop`。`open` 打开插件窗口，要求 manifest 有 `ui`（实际要能打开页面，所以用 `web`/`gui`；`headerless` 没有页面）；`stop` 停止插件，永不启动。内置动作不能加入 `group`。
- `command`：shell 逃生口；在插件版本目录执行，环境带 `SVCD_PLUGIN_ID` / `SVCD_PLUGIN_DIR`，stdio 丢弃；不要求插件在运行。非空、≤2048 字符、无 NUL。
- `group`：单选组，匹配 `[a-z][a-z0-9_-]{0,31}`；`checked` 只能和 `group` 一起用，同一组最多一个 `checked`。`checked` 只是初始提示；桌面客户端自己维护点击后的选中状态。`call` / `command` 项可以进组，`action` 项不能。
- `default`：菜单形式里必须是某个 item 的 `id`；省略时，有可打开页面（`web`/`gui`）的插件双击打开 UI，没有页面的插件双击第一项。legacy 形式的 `default` 是 shell 命令行，省略时是 `svc ui --plugin <id>`。
- `state`：可选能力名，必须已在 `capabilities[]` 声明，且菜单至少有一个分组项。桌面客户端以空参数调用它，期望返回 `{"checked": {"<group>": "<item id>"}}`（直接结果、`structuredContent` 或文本 JSON 都可以）；在启动、托盘动作后和慢定时器上刷新，未知 group/item 会被忽略；插件不在运行时读取失败按空处理，保留当前选择。适合“当前模式”这类需要和插件真实状态同步的勾选组。

### 5.6 `compat` 与设备变体

```json
"compat": {
  "devices": ["sr6110"]
}
```

- `devices` 非空，≤64 个，id 必须合法且不重复；
- 含 `.ko` 内核模块的包**必须**声明 `compat.devices`，否则打包器直接拒绝——内核模块只对某一代内核/固件有效；
- 声明了 `compat` 的包，产物名追加列表第一个 id；商店按这个后缀识别设备；
- 同一三元组既要通用包又要设备包时，用 `.plugin.json` 的 `variants`（§3.6），不要把 `compat` 写进 base manifest。

### 5.7 `remain_after_exit`：一次性服务

默认 `false`。显式写 `true` 时，被监督的 `exec` 被当作一次性工作：

- 成功退出 0 后服务仍报 `running`，`pid` 为空；
- `plugin start` 会重跑；
- `plugin stop` 只跑 `lifecycle.stop`；
- 非 0 退出仍按 `on-failure` 退避。

限制（安装校验和启动扫描都会拒绝）：

- 只能给**没有协议通道**的插件：`exec.ready` 必须是 `exec` 或 `port`；
- `ready: "exec"` + `protocol: 3` 仍被视为通道对端，不允许；
- 不能同时声明 `lifecycle.started`（一次性服务没有可门控的就绪实例）。

使用场景：初始化、迁移、生成证书/配置、把规则写进内核后退出。**“跑一次就结束”的动作优先用 `lifecycle.start` 或 `capabilities[].hook`**，不要为了省事把常驻服务写成一次性。

### 5.8 发布清单的归属字段

要进商店的插件，源清单必须写全：

```json
{
  "author": { "name": "webxxxxx", "url": "https://github.com/webxxxxx" },
  "homepage": "https://github.com/webxxxxx/plugins/tree/main/plugins/my-plugin",
  "detailUrl": "https://raw.githubusercontent.com/webxxxxx/plugins/main/plugins/my-plugin/README.md",
  "license": "Apache-2.0",
  "category": "tools"
}
```

- `homepage` 是项目自己的页面；商店详情页的“项目主页”来自它。
- **“问题反馈”不是独立字段**：它由 `homepage`（没有时退到下载地址）的 GitHub 仓库推出 `.../issues`。少了 `homepage`，问题反馈也没有。
- `detailUrl` 只能是 https；商店抓取并渲染 Markdown，不执行 HTML。
- `author` 是声明的归属，不是验证过的身份；`publisher` 不写进清单，由签名 key 决定。
- `license` 写 SPDX 短名（如 `Apache-2.0`）。
- `category` 可选：商城与编辑器分组/筛选用的小写 slug（`[a-z][a-z0-9-]{0,31}`），宿主只校验形态、不闭集合，`builtin` 保留给内置能力；目录只为**声明了**的行写这个字段，缺省显示为 `other`。商城把固定词表平铺成「图标 + 两字名」（工具/游戏/影音/社交/生活/理财，另有「全部」），显示名与图标由商城维护。`docs/plugins.md` 是人读表，不加分类列。
- 每个插件目录应有一份自己的 `README.md`；`detailUrl` 指向它在 `main` 上的 raw 地址，商店详情页会渲染这份 Markdown。

目录侧有一个时序：生成器只在清单版本等于已发布行的版本时才用清单里的展示字段，否则沿用上一版目录行。改完字段要跟着一次发布（或重新生成目录）才会出现在 `docs/index.json`。

目录的**数据**只有一份：`docs/index.json`（GitHub 侧）与桶根的 `index.json`（镜像侧），每行带 `kind`（`plugin` / `core`）。`docs/plugins.md` 是人读的下载表，不是数据源；`kind` 这一列排在最后，按列位置读它的老客户端仍然能读。

同一批行还派生出一份 **core 包清单**：`docs/core.json`（GitHub 侧）与桶根的 `core.json`（镜像侧）。它就是 `index.json` 的子集，只保留 `kind` 为 `core` 的行；行形状、展示字段、生成时机和镜像规则都跟 `index.json` 一致（没有 core 包时是空数组，文件照样写），只是不含 `tools` / `svcd` / `keys` 这些与包无关的段。`index.json` 仍然保留全部行，所以安装流程和已经接入的读者不受影响，core 清单是给只需要系统组件的那一侧用的。

`kind` 从包目录的 `build.json` 来（`plugins/<id>/build.json` 的 `"kind": "core"`，缺省 `plugin`）——清单不许自封 `kind`（信任由安装域推导，见 plugin-manager 的 ADR-0050），所以“这是不是一个宿主托管的 core 包”由打包描述文件回答。

### 5.9 清单校验与包上限

安装/验包阶段会检查：

- `schema` 必须是 1；`id` 必须存在且合法；`name` 合法；
- `version` 必须是 `X.Y.Z`；
- `protocol` 在 1..3；
- `exec.path`、`config`、`configSchema`、`configCheck.path`、`lifecycle.*.path`、`capabilities[].hook.path`、`icons.*`、`ui.entry`、`agentExtensions` 都必须在 `files[]` 里；
- `interpreter` 存在时必须有脚本 payload；
- `hooks.postInstall` / `preRemove` 路径必须在 `hooks/` 下并且可执行（host 校验）；
- `tray` 的 `name`、item `id`/`label`/`group`、`items` 数量、`call` 指向已声明能力、`args` 是对象且 ≤4096 字节、`action: open` 需要可打开的 `ui`、`state` 已声明且至少有一个分组项，都会在验包时检查；
- 包 ≤512 MiB，文件数 ≤4096。

未知字段通常会被忽略，但不要依赖这个行为；清单是签名契约，写进去的字段就要能解释。

---

## 6. 写能力逻辑

### 6.1 Rust（推荐）

#### 最小插件

```rust
use serde_json::{json, Value};
use svcd_plugin::{log_info, serve, Context, Exit, Plugin, ToolOutcome};

struct App {
    calls: u64,
}

impl Plugin for App {
    const CAPABILITIES: &'static [&'static str] = &["echo", "stats"];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        self.calls += 1;
        match name {
            "echo" => {
                let message = arguments
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("(no message)");
                ToolOutcome::text(message)
            }
            "stats" => ToolOutcome::text(
                json!({ "calls": self.calls, "pid": std::process::id() }).to_string(),
            ),
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }

    fn status(&self) -> Option<String> {
        Some(format!("calls={}", self.calls))
    }
}

fn main() -> Exit {
    log_info!("starting");
    serve(Context::from_env(), App { calls: 0 })
}
```

上面这个最小例子用协议 1；Rust 模板默认生成协议 3。协议 3 的写法见下一段。

`Cargo.toml` 用 path 依赖：

```toml
[dependencies]
svcd-plugin = { path = "../../sdk/rust" }
serde_json = "1"
```

#### 协议 3

把 `serve` 换成 `multiplex::serve`，并实现 `RawPlugin`（要并行就实现
`ParallelRawPlugin` —— `raw` 改 `&self` —— 并换 `multiplex::serve_parallel`）：

```rust
use svcd_plugin::multiplex::{self, RawPlugin, Streams};

impl RawPlugin for App {
    fn raw(&mut self, stream: u32, payload: &[u8], out: &Streams) {
        if let Err(error) = out.send(stream, payload) {
            log_warn!("raw stream {stream}: {error}");
        }
    }

    fn raw_closed(&mut self, stream: u32) {
        log_info!("host closed raw stream {stream}");
    }
}

fn main() -> Exit {
    multiplex::serve(Context::from_env(), App { calls: 0 })
}
```

manifest 写 `"protocol": 3`。协议 3 的 stream 0 还是同一套 JSON-RPC；stream ≥1 的字节由宿主编排给 `/raw` WebSocket 订阅者。

#### Rust SDK API

| API | 作用 |
| --- | --- |
| `serve(Context::from_env(), plugin)` | 协议 1 循环：有界工作池、取消、按 id 乱序回复 |
| `serve_parallel(Context::from_env(), plugin)` | 同上，但 `ParallelPlugin` 的能力体不加插件级锁，可真正并行 |
| `serve_on(reader, writer, ctx, plugin)` | 测试/嵌入用，不占进程 stdio（协议 1） |
| `serve_on_parallel(reader, writer, ctx, plugin)` | 同上，并行入口的测试/嵌入版本 |
| `multiplex::serve(ctx, plugin)` | 协议 3：stream 0 JSON-RPC + raw 流 |
| `multiplex::serve_parallel(ctx, plugin)` | 协议 3 并行版：`ParallelRawPlugin`，调用并行、raw 仍按序 |
| `multiplex::serve_on_parallel(reader, writer, ctx, plugin, limits)` | 同上，测试/嵌入用 |
| `multiplex::serve_with(ctx, plugin, Limits { .. })` | 显式设置 JSON/raw 单帧上限 |
| `multiplex::serve_on(reader, writer, ctx, plugin, limits)` | 测试/嵌入用，不占进程 stdio |
| `RawPlugin::raw(stream, payload, out)` | raw 帧回调（串行路径，`&mut self`） |
| `ParallelRawPlugin::raw(stream, payload, out)` | raw 帧回调（并行路径，`&self`） |
| `RawPlugin::raw_closed(stream)` | 订阅者离开/宿主关流回调 |
| `Streams::send(stream, bytes)` | 往 raw 流写帧；有界，满时 `SendError::Busy` |
| `Streams::send_json(value)` | 从 raw 回调往 stream 0 发 JSON-RPC 通知 |
| `Streams::close(stream)` | 主动结束一条 raw 流；宿主把 WebSocket 关闭（1000） |
| `Plugin::call(name, args)` | 你的能力实现（`&mut self`，`serve` 会串行化） |
| `ParallelPlugin::call(name, args)` | 无共享可变状态的能力实现（`&self`，`serve_parallel` 并行调用） |
| `Plugin::call_cancellable(cancel, ..)` / `ParallelPlugin::call_cancellable` | 带取消令牌的能力实现；默认转给 `call` |
| `CallCancel::is_cancelled()` / `sleep(d)` | 宿主 `notifications/cancelled`（调用超时/取消）或服务停止时触发 |

宿主在调用超时或取消时发 `notifications/cancelled`；SDK 按 JSON-RPC id 找到在飞调用，
只触发那一条的令牌（服务停止则触发全部）。能力拿到令牌后自己轮询、提前返回——worker
要等能力返回才空出来，所以会等待的子进程/轮询循环应该覆盖 `call_cancellable` 并观察
`CallCancel`。

`serve` 把插件放进一把 `Mutex`，4 个 worker 同一时刻只有一个在跑能力；要真正并行，
实现 `ParallelPlugin` 并用 `serve_parallel`。判断标准：能力体只读共享状态、每次调用
自己拿资源（起子进程、读文件、纯计算）。需要独占会话的（MCP 连接、懒加载模型缓存）
继续用 `Plugin`；也可以把可变状态收进插件自己的 `Mutex`，让锁的粒度由你决定。
协议 3 也一样：`multiplex::serve` 是串行路径，要实现 `ParallelRawPlugin` 并换用
`multiplex::serve_parallel`——调用走并行池，raw 帧仍在独立线程上按序处理。

并发参数：`SVCD_PLUGIN_WORKERS`（1..64，默认 4）和 `SVCD_PLUGIN_QUEUE`（1..4096，
默认 64）。服务进程继承 daemon 的环境（只有 hook 环境是清空的），在启动 `svcd` 前导出
即可；超界会被夹到边界，非法值回退默认。

每次调用的截止时间由宿主给：`Invocation.timeout` 默认 30s；硬上限由宿主 `max_timeout` 控制（当前默认 600s），到点宿主发
`notifications/cancelled`；插件侧通过 `CallCancel` 感知并提前退出，这就是这一层的
per-call deadline。
| `Plugin::status()` | `svc status` 的一行摘要 |
| `ToolOutcome::text / error` | 文本结果 / 错误结果 |
| `ToolOutcome::Blob { path, name, mime_type }` | 大结果（`$blobPath`） |
| `Context::from_env()` | 读取 `SVCD_*` 环境 |
| `Context::{id, version}` | 插件 id / 版本 |
| `Context::{config_path, config_json}` | 活动配置路径 / 按 JSON 解析 |
| `Context::{plugin_dir, data_dir, log_dir, temp_dir}` | 三个目录和 `<plugin>/data` |
| `Context::cancel()` | 取消令牌 |
| `BackgroundRuntime::new(&context)` | 常驻/幂等后台任务运行时；`spawn(kind, key, work)` 不占能力调用线程 |
| `Context::peer()` | 拿一个 `Peer`，用于调已注册服务的能力（core 或其他插件；`svcd.call`） |
| `Peer::call(service, capability, args)` | 调一个已注册服务的能力并等结果（能力值，不是 MCP 信封）；无票据时 `CallError::Unavailable` |
| `Peer::call_with_timeout(..)` | 同上，带插件侧截止时间（不传 `timeout_ms`，旧行为不变） |
| `Peer::call_with_budget(..)` / `Peer::call_with_budget_ms(..)` | 在 `svcd.call` 帧携带可选 `timeout_ms` 执行预算（`None` 保持旧形状）；插件侧安全超时 = 预算 + `CALL_SAFETY_MARGIN`（5s） |
| `CallError::{Unavailable, Unauthorized, NotCapability, Invalid, Failed, Timeout, Closed}` | 失败类别；`Failed.failure` 是宿主的重试类别 |
| `Cancel::{is_cancelled, sleep, ticker}` | 后台循环必须观察的取消 |
| `svcd_plugin::emit(method, params)` | 推送给 UI（SSE/WS） |
| `log_info! / log_warn! / log_error!` | 写 stderr |
| `declared_capabilities(path)` | 读清单能力列表，用于 drift test |
| `blob_argument(args, "input")` | 取 `$blob` 参数 |
| `BlobArg::{open, read_to_string}` | 流式/整体读 blob |
| `BlobWriter::{create, create_in, write_all, finish}` | 写大结果到 `incoming/` |
| `file_argument(args, "input")` | 取 `$file` 文件包 |
| `FileArg::{part_paths, open, read_all}` | 读 part 列表 / 顺序流式读 |
| `PartReader` | 实现 `Read`，跨 part 顺序读 |
| `FileStore` | 插件自己的持久文件（`data_dir/upload`），不是传输通道 |
| `FileStore::{new, from_context, put, get, list}` | 分块文件存储：单块 ≤512 KiB，整文件 ≤64 MiB；`put`/`get` 的 JSON 形状见 `transfer.rs` |

#### 插件调其他服务（`svcd.call`）

插件进程可以调任意已注册服务的能力（core 或其他插件；不能调自己），见 ADR-0050 的 2026-12-18 修订。先取 `Peer`，再把它放进插件结构：

```rust
let context = Context::from_env();
let peer = context.peer();
serve(context, App { peer });

// 能力实现里
match self.peer.call("store", "search", json!({ "kind": "plugin" })) {
    Ok(value) => ToolOutcome::text(value.to_string()),
    Err(error) => ToolOutcome::error(error.to_string()),
}
```

宿主在 spawn 时发 `SVCD_PLUGIN_TOKEN`，Rust SDK 的 `Context::from_env` 读出后立即从进程环境移除（`Peer` 在内存里持有），C/PowerShell/shell 协议壳没有 Peer、启动时也同样清除，子进程不会继承票据；票据只活这一次 spawn。没有票据（手跑、core 服务）一律 `Unavailable`。默认 60s 插件侧超时，宿主自己还有调用超时；需要显式执行预算时用 `call_with_budget` / `call_with_budget_ms`，帧里携带可选 `timeout_ms`（旧调用不传时请求/结果形状不变），插件侧安全网按预算 + 5s 余量等待。`CallError::Failed.failure` 是宿主的重试类别。`result` 是宿主按 ADR-0051 投影后的能力值：插件/slot/hook 目标的 MCP 信封已由宿主解包，`isError:true` 会变成 JSON-RPC 错误帧，插件不需要再判断 `content`/`isError`。完整错误码表见 plugin-manager 的 `docs/plugin-bridge.md`。

线程与上限：

- `WORKER_THREADS = 4`，`QUEUE_DEPTH = 64`；队列满时 `-32603`；
- 单帧 1 MiB；`STOP_BUDGET = 9s`，宿主 10 秒后强杀；
- `Plugin` 被 `Mutex` 串行化；长能力/常驻后台职责用 `BackgroundRuntime`（或宿主调用作业）承载并立即返回，不要用裸线程绕过插件锁；
- `Context::config_json` **只解析 JSON**；TOML/YAML 配置请自己用对应 crate。

#### 错误、日志与 panic

- 可预期的失败用 `ToolOutcome::error("原因")`，不要 `panic!`、不要 `unwrap()` 用户输入。
- 日志走 `log_*!`（stderr）；协议由 SDK 私有通道写，公共 stdout 已被重定向，不要依赖它传数据。
- SDK 安装了 panic hook，panic 会写 stderr；但 panic 仍会中止 handler，能返回错误就返回错误。

#### 后台任务与推送

常驻或幂等后台职责用 `BackgroundRuntime`，不要自己裸起线程承载任务：

```rust
use svcd_plugin::BackgroundRuntime;

let tasks = BackgroundRuntime::new(&context);
let task = tasks.spawn("ticker", Some("tick-5s"), |task| {
    while !task.cancel.sleep(Duration::from_secs(5)) {
        svcd_plugin::emit("notifications/message", json!({ "type": "tick" }));
    }
    Ok(json!({"ok": true}))
})?;
// 长能力返回 {accepted:true, task_id: task.id, state:"running"}，实际工作留给后台任务。
```

长能力不应在能力调用线程里同步等待：立即返回 `accepted + task_id`，或使用宿主调用作业；否则 `Plugin` 的全局锁会挡住同插件其他能力（含 `on_pause` 回调）。宿主的 UI 订阅队列有界（512 条），慢客户端会丢最旧的；`emit` 不会阻塞插件。

#### 大对象

见 §6.7。

### 6.2 Shell

Shell 模板把已有命令包装成能力，协议循环在 `package/payload/lib/svcd-plugin.sh`。

```sh
#!/bin/sh
set -u

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$HERE/../lib/svcd-plugin.sh"

handle() {
    # $1 = 能力名，$2 = 原样 arguments JSON 字符串
    case "$1" in
    uname)
        uname -a
        ;;
    date)
        printf '{"utc":"%s"}\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ")"
        ;;
    *)
        echo "unknown tool: $1" >&2
        return 1
        ;;
    esac
}

svcd_plugin_serve handle
```

| API | 作用 |
| --- | --- |
| `svcd_plugin_serve <handler>` | 协议循环；自动应答 ping/status/shutdown |
| `<handler> <name> <args-json>` | 你的能力；stdout 是结果，非 0 退出即 `isError` |
| `svcd_notify <method> <json>` | 推送 |
| `svcd_status` | 覆盖它给 `svc status` 提供摘要 |
| `svcd_config_get <key>` | 读活动配置里的一个扁平字符串字段 |
| `svcd_now` | 当前 epoch 秒 |
| `svcd_json_numbers <file> <key>` | 从 JSON 文件里抓某个 key 的所有整数 |
| `svcd_field / svcd_field_first / svcd_raw_field` | 从扁平 JSON 帧里取字段 |
| `svcd_json_escape` | 转义 JSON 字符串 |
| `SVCD_BLOB_PATH` / `SVCD_BLOB_NAME` / `SVCD_BLOB_MIME` | 返回大结果：设置它们，stdout 不会被当作文本 |

限制：

- POSIX sh 没有 JSON 解析器；`arguments` 是原样字符串。扁平字符串参数可以用 `svcd_field`，复杂 JSON 请换 Rust。
- 日志一律 `echo ... >&2`；协议由 SDK 私有描述符持有，handler 的 stdout 是结果文本。
- handler 在**子 shell**里执行（每次调用重新执行入口脚本，协议描述符已关闭），stdout 被临时文件捕获；handler 设置的 `SVCD_BLOB_PATH` / `SVCD_BLOB_NAME` / `SVCD_BLOB_MIME` 经元数据临时文件回传，`svcd_notify` 写到 fd 4 的临时通知文件，由父 shell 转交协议流。跨调用状态写 `<插件目录>/data/`；需要父 shell 进程号时用 `SVCD_PLUGIN_PID`。
- 脚本里的兄弟脚本用 `sh "$HERE/x.sh"` 调用，不要依赖可执行位。
- `sh` 解释器不要写 `version`。

### 6.3 C

单头文件 `sdk/c/svcd_plugin.h`，编译进你的二进制：

```c
#include "svcd_plugin.h"

static svcd_outcome handle(const char *name, const char *args_json, void *user) {
    (void)user;
    if (strcmp(name, "echo") == 0) {
        char *message = svcd_string(args_json, "message");
        svcd_outcome outcome = svcd_text(message == NULL ? "" : message);
        free(message);
        return outcome;
    }
    return svcd_error("unknown tool");
}

int main(void) {
    static const char *const capabilities[] = { "echo", NULL };
    svcd_context context;
    svcd_context_init(&context);
    return svcd_serve(&context, handle, NULL, capabilities);
}
```

| API | 作用 |
| --- | --- |
| `svcd_serve(&ctx, handler, user, capabilities)` | 协议循环；自动应答 ping/status/shutdown |
| `svcd_handler(name, args_json, user)` | 你的能力实现 |
| `svcd_text(text)` / `svcd_error(text)` | 结果 |
| `svcd_blob(path, name, mime)` | 大结果（`$blobPath`） |
| `svcd_context_init(&ctx)` | 读 `SVCD_*` 环境 |
| `svcd_log(level, fmt, ...)` | 写 stderr |
| `svcd_notify(method, params_json)` | 推送 |
| `svcd_string(json, key)` | 取扁平字符串字段（调用方 `free`） |
| `svcd_raw_value(json, key)` | 取嵌套对象/数组的原始 JSON |
| `svcd_read_file(path, &size)` | 整文件读入 |
| `svcd_json_numbers(json, key, out, max)` | 从 JSON 文本里抓某个 key 的所有整数（文件内容要先读进来） |
| `svcd_incoming_path(&ctx, name, out, size)` | 生成 `incoming/` 下的唯一路径 |
| `svcd_now()` | epoch 秒 |

限制：

- 头文件是**扁平 JSON 扫描器**，不是通用解析器；需要真解析 JSON 就换 Rust。
- 没有 raw / 协议 3；C 模板固定协议 1。
- `svcd.status` 固定 `running`，没有 status 回调。
- 协议由 SDK 私有通道持有；日志用 `svcd_log`（stderr）。

### 6.4 PowerShell

```powershell
. "$PSScriptRoot/../lib/SvcdPlugin.ps1"

$Capabilities = @('echo', 'info')

function Invoke-SvcdCapability {
    param(
        [Parameter(Mandatory = $true)][string]$Name,
        $Arguments
    )

    switch ($Name) {
        'echo' {
            $message = $Arguments.message
            if ([string]::IsNullOrEmpty($message)) {
                return @{ Text = 'echo: missing "message"'; Error = $true }
            }
            return @{ Text = [string]$message; Error = $false }
        }
        'info' {
            $body = [ordered]@{
                edition = [string]$PSVersionTable.PSEdition
                version = [string]$PSVersionTable.PSVersion
            }
            return @{ Text = ($body | ConvertTo-Json -Compress); Error = $false }
        }
        default {
            return @{ Text = "unknown tool: $Name"; Error = $true }
        }
    }
}

Write-SvcdLog 'info' 'starting'
Invoke-SvcdPlugin -Handler ${function:Invoke-SvcdCapability} -Capabilities $Capabilities
```

| API | 作用 |
| --- | --- |
| `Invoke-SvcdPlugin -Handler {…} -Capabilities @(…)` | 协议循环 |
| handler `param($Name, $Arguments)` | 你的能力实现 |
| 返回字符串 | 文本结果 |
| 返回 `@{Text=…;Error=$true}` | 错误结果 |
| 返回 `@{BlobPath=…;Name=…;MimeType=…}` | 大结果 |
| `Write-SvcdLog 'info' '…'` | 写 stderr |
| `Send-SvcdNotification -Method … -Params …` | 推送 |
| `Get-SvcdContext` | 读 `SVCD_*` 环境（含 `TempDir`） |
| `Get-SvcdConfig $Context` | 读活动配置（按 JSON 解析！） |
| `New-SvcdIncomingPath -Name …` | 生成 `incoming/` 下的唯一路径 |
| `Get-SvcdFileParts $File` | `$file` 包的 part 路径列表 |

`interpreter.name` 在 Windows 写 `powershell`，Linux/macOS 写 `pwsh`；不要写 `version`。PowerShell 5.1 就够用。

### 6.5 `script`：一个清单，两个后端

`script` 项目把同一组能力写两遍：

```
platforms/my-plugin.sh      POSIX sh
platforms/my-plugin.ps1     PowerShell
platforms/lib/...           两份 SDK 副本
platforms/unix.json         unix 的 interpreter + exec
platforms/windows.json      windows 的 interpreter + exec
package/manifest.json       共享的 id/name/version/protocol/ui/capabilities
```

构建时：

1. 把 `platforms/unix.json`（再叠三元组覆盖）并入清单；
2. 只把当前家族需要的脚本/SDK 复制进 `payload/`；
3. 打包。

两边必须对齐 `capabilities[]`：`<name>.sh` 的 `case` 和 `<name>.ps1` 的 `switch` 都要覆盖清单里的每个能力。没有编译期检查，改一处就同步另一处。

### 6.6 浏览器 UI

页面放在 `package/payload/web/`，由宿主反代到 `/plugin-ui/<id>/<token>/`。用相对路径，不要写死 `/plugin-ui/<id>/`。页面 URL 里的 UI token 过期或随宿主重启失效时，`plugin-ui.mjs` 收到 RPC 的 HTTP 401 会通过 `POST /api/v1/plugins/<id>/ui-token` 重新申请 token 并重载当前页面（保留查询串与 hash）；token 申请失败时仍抛出原来的 HTTP 401。需要超过同步 30 秒预算的长调用用 `startJob`/`waitJob`/`getJob`/`cancelJob`/`runJob`（宿主调用作业，ADR-0072；本地 AbortSignal 只停止等待，不隐式取消宿主作业）。改 `sdk/web/plugin-ui.mjs` 后运行 `plugin-tools sync` 更新各插件副本。

```html
<script type="module">
  import { pluginUI } from './plugin-ui.mjs';

  const ui = pluginUI();

  const text = await ui.invoke('echo', { message: 'hi' });
  const result = await ui.invokeResult('create_report'); // 保留 structuredContent
  const socket = ui.subscribeWebSocket({
    onMessage(method, params) { /* 服务端推送 */ },
  });
  await socket.invoke('stats'); // 同一条 WS 上发 tools/call

  const meta = await ui.uploadBlob(file);
  const big = await ui.uploadFilePackage(file);
  await ui.invoke('count_text', { input: ui.blobArg(meta.id) });
  await ui.invoke('get_file_info', { input: ui.fileArg(big.id) });
  await ui.downloadBlob(meta.id, { filename: 'x.bin' });

  // 改完自己的启动配置后，让宿主停整组 → start → 重新 spawn
  await ui.restartSelf();
</script>
```

| API | 作用 |
| --- | --- |
| `ui.invoke(name, args, {timeoutMs})` | `POST ./rpc`，返回文本；`isError` 时抛 `PluginRpcError`（带 `code` / `data`） |
| `ui.invokeResult(name, args)` | 返回完整结果：`text` / `isError` / `content` / `structuredContent` / `raw` |
| `ui.url(path)` | 包内静态资源的绝对 URL |
| `ui.http.text/json(path, init)` | 取 `payload/web/` 下的静态文件 |
| `ui.subscribe({onMessage,onReset,onError})` | SSE `./events`；断线自动带 `Last-Event-ID` 续传 |
| `ui.subscribeWebSocket({onMessage,onOpen,onClose,onReset})` | WebSocket `./ws`；`socket.invoke()` 可在同一连接上调用能力 |
| `ui.uploadBlob(file)` | 整体上传，≤512 MiB |
| `ui.uploadBlobResumable(file, {uploadId,onProgress})` | 分片/续传上传 blob |
| `ui.uploadFilePackage(file, {name,mimeType})` | 文件包上传，≤16 GiB |
| `ui.abortUpload(kind, uploadId)` | 取消分片会话 |
| `ui.downloadBlob(id, {filename})` / `ui.downloadFile(id, ...)` | 下载；支持 Range/流式 |
| `ui.blobArg(id)` / `ui.fileArg(id)` | 生成 `{$blob:id}` / `{$file:id}` 参数 |
| `ui.hostRequest(path, init)` | 调宿主 `/api/v1/...`，自动带 cookie 和 CSRF 标记 |
| `ui.restartSelf(id?)` | `POST /api/v1/services/<id>/restart`，让宿主重启本插件 |

通道：

| 通道 | 路径 | 说明 |
| --- | --- | --- |
| 方法调用 | `POST ./rpc` | JSON-RPC `tools/call` |
| SSE | `./events` | 服务端推送；宿主保留 256 条环形缓冲，带 `Last-Event-ID` 续传；窗口外的先收到 `event: reset` |
| WebSocket | `./ws` | 双向：推送 + 同一连接上的 `tools/call` |
| raw | `./raw` | 协议 3 的 raw 字节；WebSocket 二进制帧 |

写宿主 API 时注意 CSRF：宿主只认同源 `Origin` + `X-Svcd-Csrf: 1`。`hostRequest` / `restartSelf` 已经处理；手写 `fetch('/api/v1/...')` 要带：

```js
await fetch('/api/v1/services/my-plugin/restart', {
  method: 'POST',
  credentials: 'same-origin',
  headers: { 'X-Svcd-Csrf': '1' },
});
```

漏了就是 `403 cookie writes require Origin and X-Svcd-Csrf`。

`restartSelf()` 的内部就是让宿主执行 `stop → start → 重新 spawn`；能力 hook 只改状态，重启由页面发起。

### 6.7 大对象：`$blob` 与 `$file`

控制帧上限 1 MiB，所以大对象从不进 JSON。宿主有两级传输面：

| 级别 | 上限 | 参数形状 | 说明 |
| --- | --- | --- | --- |
| blob | 512 MiB | `{"$blob": id}` → `{$blob, path, size}` | 单个对象；整体上传或分片会话；下载支持 Range |
| file 包 | 16 GiB | `{"$file": id}` → `{$file, dir, manifest, size, name, mimeType}` | parts + manifest；id 是整文件 SHA-256；最多 10000 个 part |

输入：

```rust
// Rust
let blob = blob_argument(arguments, "input")?;       // Option<BlobArg>
let file = file_argument(arguments, "input")?;       // Option<FileArg>
```

```sh
# Shell：$2 是原样 arguments JSON，自己没有解析器；复杂输入建议 Rust
```

```c
// C
char *path = svcd_string(args_json, "path");
```

输出：

```rust
let mut writer = BlobWriter::create(&context, "report.txt", "text/plain")?;
writer.write_all(body.as_bytes())?;
writer.finish()   // ToolOutcome::Blob
```

宿主会校验路径在 `SVCD_TEMP_DIR/incoming/` 内、算 SHA-256、落成 blob、删暂存文件，并把结果替换成 `resource_link` + `structuredContent.$blob`。所以 UI 要用 `invokeResult()` 才能拿到 id：

```js
const r = await ui.invokeResult('create_report');
await ui.downloadBlob(r.structuredContent.$blob, { filename: 'report.txt' });
```

边界：

- blob 会话和 file 会话不通用；拿 blob 的 id 去打 file 的 part 接口会 409，反之亦然。
- `$file` 不是 `$blob` 的别名；它们是两个层级。
- 临时文件默认 2 小时 TTL。
- 读文件包要按 part 顺序流式读，不要整个读进内存；`FileArg::open()` 返回的 `PartReader` 实现了 `Read`。
- `FileStore` 是插件自己的长期文件（`data_dir/upload`），不是和调用方传大对象的通道。

---

## 7. 配置表单与 configCheck

### 7.1 文件放在哪

```
package/config/config.toml       配置模板
package/config.schema.json       配置表单（可选）
```

manifest：

```json
"config": "config/config.toml",
"configSchema": "config.schema.json"
```

解析顺序：

1. 显式 `configSchema`；
2. 否则 `<config>.schema.json`（例如 `config/config.toml.schema.json`）；
3. 否则 `config.schema.json`。

`configSchema` 必须在 `files[]` 里，且必须是独立文件（不能等于 `config`）。没有 schema 的插件行为不变，仍然是原文编辑器。

### 7.2 v2 的树模型

```json
{
  "schema": 2,
  "title": "动态 DNS",
  "format": "toml",
  "definitions": {
    "Provider": {
      "type": "object",
      "fields": [
        { "key": "zone", "label": "根域名", "type": "string", "required": true },
        { "key": "token", "label": "Token", "type": "string", "secret": true }
      ]
    }
  },
  "fields": [
    {
      "key": "scheduler",
      "label": "调度",
      "type": "object",
      "fields": [
        { "key": "cron", "label": "cron", "type": "string", "default": "0 */5 * * * *" }
      ]
    },
    {
      "key": "provider",
      "label": "服务商",
      "type": "array",
      "minItems": 1,
      "titleKey": "zone",
      "items": { "ref": "Provider" }
    }
  ]
}
```

节点只有三种：标量、`object`（必带 `fields`）、`array`（必带 `items`）。`key` 是**单段名**，嵌套由结构表达；不要写 `a.b` 或 `a.0.b`。

v1 的扁平字段清单（`a.b`、`a.0.b`）仍能解析并归一化成树；新插件直接写 `schema: 2`。

### 7.3 顶层与节点键

顶层只允许这些键：

| 键 | 规则 |
| --- | --- |
| `schema` | 1 或 2；新插件写 2 |
| `format` | `json` / `toml` / `yaml` / `ini` / `text`，必填 |
| `title` | 可选，≤128 字符 |
| `definitions` | 可选，对象；≤64 个定义 |
| `fields` | 可选，数组 |

每个节点只允许这些键：

| 键 | 适用 | 规则 |
| --- | --- | --- |
| `key` | 全部 | 1..64 字节，只允许 ASCII 字母、数字、`_`、`-`；同一级唯一 |
| `type` | 全部 | `string` / `text` / `bool` / `enum` / `multi` / `integer` / `number` / `object` / `array` |
| `label` | 全部 | ≤128 字符 |
| `description` | 全部 | ≤4096 字符，显示在控件下方，也进 `?` tip |
| `required` | 标量 | 布尔；只对标量有效，数组用 `minItems` |
| `editable` | 全部 | 默认 `true`；`false` 时表单只读、不提交 |
| `default` | 标量/标量数组 | 只做占位与必填判断，**不写回文件** |
| `options` | `enum` / `multi` | 必填；1..256 项；字符串或 `{value,label}`；值非空、≤128、无控制字符、不重复 |
| `group` | 标量 | 只影响表单分组；同组字段进同一张卡 |
| `secret` | `string` / `text` | 仅界面遮挡，**不是保密边界** |
| `placeholder` | 全部 | ≤1024 字符 |
| `min` / `max` | `integer` / `number` | 有限数字；`min <= max` |
| `minLength` / `maxLength` | `string` / `text` | `maxLength` 1..1048576；`minLength <= maxLength` |
| `minItems` / `maxItems` | `array` | `maxItems` 至少 1；`minItems <= maxItems` |
| `separator` | `multi` | 默认 `,`；≤8 字符；不能含换行/CR/NUL；只对 `multi` |
| `fields` | `object` | 必填、非空；子字段同一级 key 唯一 |
| `items` | `array` | 必填；元素是节点 |
| `titleKey` | `array` | 必须是元素对象里的**标量**字段名，用作卡片标题 |
| `itemLabel` | `array` | 卡片标题模板，支持 `{index}`，≤128 |
| `ref` | 节点 | 引用 `definitions`；可写 `Provider` 或 `#/definitions/Provider` |

引用规则：

- 引用只能成 DAG；成环、悬空引用、未知键都会被拒绝；
- 引用点只能叠 `key` / `label` / `description` / `editable`；
- 引用点再叠 `type` / `default` 直接报错；
- `ref` 节点不能同时带其它构建键。

### 7.4 类型与格式能力

| `format` | 能表达 | 数组 |
| --- | --- | --- |
| `json` | 任意嵌套 | 对象数组、标量数组都能整组重写 |
| `toml` | 表、`[[array]]`、单行内联数组 | 对象数组整组重写；元素字段只支持标量和标量数组；元素里再嵌对象/对象数组时增删/重排会拒绝（提示“暂不支持”） |
| `yaml` | 块映射、`- ` 块序列 | 元素只能是标量或扁平映射；元素里再嵌结构时表单不可用，改走原文 |
| `ini` | 一层 `[section]` | 不支持数组；section 里只能是标量 |
| `text` | 一行一个 `KEY=value` | 不支持数组；`multi` 用 `separator` 连成一行；值里含分隔符或换行会被拒 |

补充：

- `type: "text"` 只在 `json` / `yaml` 里可用；`toml` / `ini` / `text` 存不了一行多值。
- `ini` 最多一层 section；`object` 里不能再放 `object` / `array`。
- `text` 只支持标量；键名就是 `KEY`，大小写敏感。
- TOML 的 `[[array]]`、YAML 的 `- ` 序列在重写时替换整块内容，**块内注释会丢**；要保守就少在这些块里写注释。
- 适配器只改命中的键，其它行原样保留；但整组重写是例外。

### 7.5 校验、默认值与回退

校验分两遍：

- **本地**先拦本次改动字段的必填、类型、`min`/`max`、`minLength`/`maxLength`、`minItems`/`maxItems`、`options`，以及数组增删后的长度；没提交的必填字段不拦，部分保存不会被别的分组卡住。
- **服务端**按同样规则再校验一次，错误用点号路径回报（`provider.0.zone`）。

其他规则：

- `default` 不物化：没写进文件的键仍然是缺省，别指望保存后它出现在配置里。
- `secret` 只是 UI 遮挡：`GET /config/{id}`、`editconfig --print`、导出备份里都是明文。
- `editable: false` 只读、不提交；给宿主或插件自己写的字段用。
- 跨字段语义（`kind` 和凭据对不对得上、需要 A 的源有没有配 B、端口冲突）写 `configCheck`，不要硬塞进 schema。
- schema 本身非法，打包/安装会被拒；**控制台回退原文**通常是因为现有配置文件解析不了或格式能力不够，不是 schema 非法。

表单打不开时回退原文并显示原因，常见触发：

- YAML 锚点 / 多文档 / 块标量 / 根是数组 / 数组元素里嵌结构；
- TOML 内联表 / 多行数组 / 点号键；
- JSON 根不是对象；
- INI 重复键；
- 文件不是 UTF-8；
- 适配器不支持的结构（例如 text/ini 里放数组）。

`config.schema.json` 本身还有上限：≤64 KiB；展开后 ≤256 个节点；`definitions` ≤64；嵌套深度 ≤8；配置里的数组实际元素 ≤256。

### 7.6 `format` 与数组的实践建议

- 新插件优先 `json` 或 `toml`；需要嵌套对象数组时 `json` 最省心。
- `text`/`ini` 只适合简单扁平配置。
- 要支持数组增删，元素里不要再嵌对象/数组；否则用户只能改原文。
- 改配置模板的键、范围、可选值时，同步改 schema；schema 和模板会一起签名、一起安装校验。

### 7.7 `configCheck`：跨字段语义

schema 管不了“`kind=cloudflare` 时必须有 token”“四个必填项是不是真填了”“端口范围是否冲突”。这些写进清单：

```json
"configCheck": {
  "path": "payload/bin/my-plugin",
  "args": ["--check-config"]
}
```

宿主契约（`plugin-manager` 的 `manage/ops/config.rs`）：

- 只在**替换活动配置之前**跑：候选先落成 `config.tmp.<pid>`，`SVCD_CONFIG` 指向它，cwd 是版本目录；
- 超时 10 秒；stdout 丢掉，stderr 进 409 响应正文；
- 退出码非 0 = 拒绝这次修改；活动配置和 `config.last-good` 一个字不动；
- 环境是清空的，只留 `PATH` / `SystemRoot` / `WINDIR` 和 `SVCD_PLUGIN_ID` / `SVCD_PLUGIN_VERSION` / `SVCD_DATA_DIR` / `SVCD_CONFIG_DIR` / `SVCD_CONFIG`；
- 宿主**不传 `SVCD_PLUGIN_DIR`**；想找包自己的位置用 `current_exe()` 往上推，别依赖它；
- 路径**直接 exec，不套 `interpreter`**。`.sh` 靠 shebang（git 里要 100755）；Windows 上只能是 `.exe` / `.cmd` / `.bat`；用 PowerShell 写的校验跑不起来，把逻辑放进随包的二进制；
- `configCheck.path` 必须在 `files[]` 里（安装期查），并且必须声明了 `config`；
- `args` 里放子命令，路径一律走 `SVCD_CONFIG`，别写死模板路径；
- Windows 上 exec 二进制会改名成 `.exe`，`plugin-tools` 打包时会连 `configCheck.path` 一起改（只改正好同名的那一条）。

校验程序**只解析**：

- 不起进程、不写 `data/`、不碰网络；
- 不建目录、不改配置、不生成密钥/证书；
- 能顺手做的事也别做——它跑在用户点“保存”的那一刻，失败要能马上重来。

示例（shell）：

```sh
do_check() {
    [ -f "$SVCD_CONFIG" ] || {
        echo "配置文件不存在：$SVCD_CONFIG" >&2
        return 1
    }
    # 在这里只读 SVCD_CONFIG、做语义校验；不要写 data/，不要起服务
    # 失败时把原因写到 stderr 并 return 非 0
    echo "ok"
}

case "${1:-}" in
check) do_check ;;
esac
```

验收：`tools/config-check-test.sh` 对每个插件断言“好配置过 / 坏配置被拒且 stderr 有原因 / 只读 `SVCD_CONFIG` / 没有副作用”。新插件要加进这个脚本；模板是一张待填表的（如 ddns/sshfs），原样模板被拒也是预期，错误要指到该填哪一项。

---

## 8. 生命周期钩子

> 这一节说 manifest 的 `lifecycle`。安装/卸载 hook（`hooks.postInstall` / `preRemove`）是另一套，见 §8.9。

### 8.1 一次启动的顺序

```
plugin start
  │
  ├─ lifecycle.start        准备动作：必须退出；非零/超时 = 本次启动失败
  │
  ├─ spawn exec             被监督进程
  │
  ├─ 就绪判定               notify: ping / exec: spawn / port: connect
  │
  ├─ lifecycle.started      就绪之后、Running 之前；失败 = 本次启动失败
  │
  └─ Running
```

停止：

```
stop 请求 / 崩溃 / 正常退出
  │
  ├─ 宿主终止进程            Unix: 组 SIGTERM → 10s → SIGKILL；Windows: 直接强杀
  │
  ├─ 进程消失
  │
  ├─ lifecycle.stop         收尾；拿 SVCD_STOP_REASON / SVCD_LAST_EXIT
  │
  └─ Stopped
```

`lifecycle.status` 只在 `svc status` 探针时运行，不参与启动/停止。

### 8.2 `lifecycle.start`

- 每次 spawn `exec` 之前跑一次；
- **必须退出**；常驻进程不能放这里；
- 非零退出或超时 = 本次启动失败，`exec` 不 spawn；
- 失败后会跑 `stop`（原因 `start-failed`）清理现场；
- 必须幂等：迁移、播种、生成配置、校验，重复跑不能出错；
- 典型内容：迁移旧数据、创建目录、生成默认配置、检查依赖。

如果 `start` 一直不退出，日志会提示：把它放到 `exec.args` 里，而不是 `lifecycle.start`。

### 8.3 `lifecycle.started`

- 就绪之后、Running 之前跑一次；
- 失败 = 本次启动失败：宿主停整组、跑 `stop`、按 `restart` 退避；
- **每次 spawn 都会重跑**（`plugin start`、`plugin restart`、崩溃重试），所以必须幂等；
- 典型内容：等端口真正监听、挂路由/防火墙、注册到别处；
- 不能和 `remain_after_exit` 同时声明（一次性服务没有可门控的就绪实例）。

### 8.4 `lifecycle.stop`

- 进程消失**之后**才跑；终止权归宿主，**不要在 stop 里杀进程或等它退出**；
- 正常停止、`shutdown`、崩溃、正常退出、启动失败，每条路径都会跑；
- `SVCD_STOP_REASON` 取值：

  | 值 | 含义 |
  | --- | --- |
  | `stop` | 显式 stop（含 restart 的停止半程） |
  | `shutdown` | 守护进程整体退出 |
  | `crash` | 进程异常退出，会按退避重试 |
  | `exit` | 进程正常退出，不再回来 |
  | `start-failed` | 这次实例从没可用过（start/spawn/started/就绪超时） |

- `SVCD_LAST_EXIT`：只有 `crash` / `exit` 是退出码，其它是 `none`；
- 只做收尾：撤全局规则、删 pidfile、按停止原因降级；必须幂等；
- 不要按 pidfile 发信号：强杀/断电留下的 pid 可能已被系统复用，按它发信号就是误伤；
- stop 的退出码只进日志，不会改变状态机；但收尾失败仍然要写清楚。

### 8.5 `lifecycle.status`

- 只在 `svc status` 探针时运行；
- stdout 成为 probe 文本（多行会合并）；
- 非零退出只会在 probe 文本后追加状态，不会让服务失败；
- 默认 5 秒，最大 30 秒；
- 输出一行 JSON 或短文本即可，例如：

```sh
do_status() {
    if running; then
        printf '{"running":true,"pid":%s,"port":%s}\n' "$(cat "$PIDFILE")" "$PORT"
    else
        printf '{"running":false,"port":%s}\n' "$PORT"
    fi
}
```

### 8.6 钩子的默认值与执行环境

| 动作 | 默认超时 | 最大 | stdout | stderr |
| --- | --- | --- | --- | --- |
| `start` | 30s | 300s | 丢弃 | `<id>-hooks.log` |
| `started` | 15s | 300s | 丢弃 | `<id>-hooks.log` |
| `stop` | 10s | 300s | 丢弃 | `<id>-hooks.log` |
| `status` | 5s | 30s | probe 文本 | 丢弃 |

- 每个动作可写 `path` / `args` / `env` / `timeout`；`timeout` 单位是秒，范围 1..最大，0 会被拒。
- 钩子路径是包内相对路径，必须在 `files[]` 里；可以用同一个脚本带不同 `args`。
- 钩子以 `SVCD_PLUGIN_DIR` 为 cwd，拿到 `SVCD_PLUGIN_DIR` / `SVCD_LOG_DIR` / `SVCD_TEMP_DIR`；没有 `SVCD_CONFIG`，活动配置按 `<SVCD_PLUGIN_DIR>/config` 找。
- 脚本 hook 必须在 manifest 声明 `interpreter`，否则加载时拒绝；解释了就统一走 `interp + args + [script] + action_args`。
- 钩子只拿到三个目录变量；`SVCD_PLUGIN_ID` / `SVCD_PLUGIN_VERSION` / `SVCD_ACTION` 是安装/卸载 hook 的，不要在这里依赖。

### 8.7 完整例子

manifest：

```json
"exec": {
  "path": "payload/bin/demo.sh",
  "args": ["run"],
  "ready": "exec"
},
"interpreter": { "name": "sh" },
"lifecycle": {
  "start": {
    "path": "payload/bin/demo.sh",
    "args": ["prepare"],
    "timeout": 60
  },
  "started": {
    "path": "payload/bin/demo.sh",
    "args": ["started"],
    "timeout": 90
  },
  "stop": {
    "path": "payload/bin/demo.sh",
    "args": ["stop"],
    "timeout": 20
  },
  "status": {
    "path": "payload/bin/demo.sh",
    "args": ["status"],
    "timeout": 10
  }
}
```

脚本：

```sh
#!/bin/sh
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
PLUGIN_DIR=${SVCD_PLUGIN_DIR:-$(CDPATH= cd -- "$HERE/../../.." && pwd)}
DATA="$PLUGIN_DIR/data"
CONFIG="$PLUGIN_DIR/config"

prepare() {
    mkdir -p "$DATA"
    # 迁移/生成配置；必须幂等，失败 return 非 0
}

started() {
    # 进程已经起来；等端口/挂规则。失败即本次启动失败。
}

stop() {
    case "${SVCD_STOP_REASON:-stop}" in
    crash)  echo "last exit: ${SVCD_LAST_EXIT:-none}" >&2 ;;
    exit)   echo "clean exit: ${SVCD_LAST_EXIT:-none}" >&2 ;;
    start-failed) : ;;
    esac
    rm -f "$DATA/run.pid"
    # 不杀进程；进程已经不在
}

status() {
    printf '{"ok":true}\n'
}

case "${1:-}" in
prepare) prepare ;;
started) started ;;
stop)    stop ;;
status)  status ;;
*)       echo "usage: $0 prepare|started|stop|status" >&2; exit 2 ;;
esac
```

### 8.8 能力 hook（无通道插件）

`ready: exec` / `port` 没有协议通道，每个能力用 `capabilities[].hook` 投递：

```json
{
  "name": "save_settings",
  "desc": "保存设置",
  "inputSchema": { "type": "object", "properties": { "mode": { "type": "string" } } },
  "hook": {
    "path": "payload/bin/my-plugin",
    "args": ["hook", "save_settings"],
    "timeout": 10
  }
}
```

语义：

- 宿主每次 `tools/call` 起一次这个动作；
- `arguments` 以 JSON 对象写进 stdin，然后关闭 stdin；
- **stdout 原文就是这次调用的文本结果**（去掉末尾换行），不解析 JSON；
- stderr 进 `<id>-hooks.log`；
- 退出码非 0、超时、取消都是这次调用失败，不是服务失败；
- 默认 10 秒，最大 300 秒；每个服务最多 4 个并发 hook 调用；
- 结果超过契约内联上限算失败，不截断；
- 只能改状态：写 state、改配置受管键，然后返回；需要重启时按约定输出 `{"restart":true}`，由页面解析后调 `ui.restartSelf()`。宿主不解析这个 JSON。

### 8.9 安装/卸载 hook（不要和 lifecycle 混淆）

manifest 顶层：

```json
"hooks": {
  "postInstall": "hooks/post-install",
  "preRemove": "hooks/pre-remove"
}
```

- 路径必须在 `hooks/` 下，是可执行文件；脚本要有 shebang；安装/卸载时运行；
- 60 秒超时；stdout/stderr 都进 `<id>-hooks.log`；
- 环境是清空的：`PATH`、`SystemRoot`/`WINDIR`、`SVCD_PLUGIN_ID`、`SVCD_PLUGIN_VERSION`、`SVCD_PLUGIN_DIR`（版本目录的父目录）、`SVCD_ACTION`（`post-install` / `pre-remove`）、`SVCD_DATA_DIR`、`SVCD_CONFIG_DIR`；
- 嵌入式构建默认拒绝带 hooks 的包；`plugin install --allow-hooks` 放行；
- 不是生命周期钩子，不参与启动/停止。

### 8.10 反模式

| 反模式 | 后果 |
| --- | --- |
| `lifecycle.start` 里起常驻进程 | 动作永不退出，启动超时 |
| `stop` 里 `kill` 自己的进程 | 进程早没了；可能误伤复用 pid |
| `started` 不幂等 | 崩溃重试/restart 时重复挂规则 |
| 脚本 hook 不声明 `interpreter` | 加载时被拒 |
| hook 里起子进程 | hook 退出后子进程成孤儿 |
| hook 里改完配置直接重启服务 | 抢宿主的进程组；应该让页面调 `restartSelf` |
| 把周期任务写成常驻子 shell | 稳定态多一个进程，父进程死后变孤儿 |

---

## 9. 本地构建、未签名安装与测试

这一节覆盖最常见的开发闭环：**本机编译 → 打未签名 `.spk` → 安装到本机宿主 → 启动/调用/配置/看日志 → 停止/卸载**。

### 9.1 一次性打开宿主开关

未签名包要求宿主配置里允许：

```ini
# Linux: ~/.config/svcd/svcd.conf
# Windows: %APPDATA%\svcd\svcd.conf
allow_insecure_install = on
```

改完重启 daemon：

```bash
svcd restart
```

说明：

- 这个开关只影响“验签”这一步；结构校验（manifest、平台、路径、大小）不放松。
- 有签名的包照常验签；只有未签名或未信任 key 的包才走回退。
- 没有单次安装的命令行开关；开关必须留在配置里，事后可查。
- 生产机器不要开；正式分发用发布钥签名。

### 9.2 构建未签名包

在插件目录内，直接指定本机三元组。常见本机值：

```bash
# Linux x86_64
plugin-tools build --platform x86_64-unknown-linux-musl
# Windows x86_64
plugin-tools build --platform x86_64-pc-windows-msvc
# macOS Apple Silicon
plugin-tools build --platform aarch64-apple-darwin
```

也可以先看项目会产出什么：

```bash
plugin-tools units
```

产物在：

```
plugins/my-plugin/dist/my-plugin-0.1.0-<platform>.spk
```

`plugin-tools build` 不带 `--platform` 会按 `.plugin.json` 的 `platforms` 全部构建。Rust 配方用 `cargo build --target`，缺 target/linker 会直接报错；**C 配方用 `{cc}`，交叉编译要自己提供 `CC` 和对应工具链**，工具不会替你猜，也不会检查产物架构。本地开发建议始终显式 `--platform`，交叉构建按 §9.2 后半段走 `tools/cross-env.sh`。

构建过程：

1. 读取 `package/manifest.json`；
2. 按 `platforms/` 合并出这个平台的清单；
3. 执行 `build.json` 的命令；
4. 把 `artifact` 复制到 `package/payload/bin/`；
5. 调宿主 `plugin bundle`，产物写 `dist/`，未签名；
6. 调 `plugin verify`（结果只打印，不阻断）。

复合应用工程（`WebXUI` 导出的应用、`--lang app` 模板）走同一条构建：`package/manifest.json` 不写外层 `exec`，`package/flows/*.json` 是自带 flow 定义，依赖组件 `.spk` 按平台放在 `platforms/<triple>/components/`，`platforms/<triple>.json` 写该平台的引用锁（`components[]` 的 id/version/platform/device/sha256）。`plugin-tools build` 会把对应平台的组件复制进暂存包的 `package/components/`，再交给宿主 `plugin bundle` 聚合能力、flow 与配置 tabs；默认打**精简包**，`--fat` 或 `.plugin.json` 的 `"bundle": "fat"` 打**完整包**（`--stage` 时在 stage 根写 `bundle` 标记，供 CI 签名 job 保留同一形态）。完整/精简的差别只在最终 `.spk`：精简包只带引用锁，完整包把依赖载荷解到 `payload/components/<dep>/`。应用工程的 `build.json` 可以写 `{"build": null}`。

交叉编译不要自己拼工具链。先装目标三元组的工具链：

```bash
eval "$(sh tools/cross/install.sh <triple>)"   # 只处理三个 musl 目标；下载到 ~/.svcd-cross
```

CI 里脚本会把同样的变量写进 `$GITHUB_ENV` / `$GITHUB_PATH`，后续步骤直接可用。构建脚本里统一 `. "$REPO/tools/cross-env.sh"` 再 `svcd_cross_apply "$PLATFORM"`；`tools/cross-env.sh` 是三元组到交叉工具链的唯一表，不要手拼 `CC` / `AR` / `CARGO_TARGET_*_LINKER`。

本机零安装打包用：

```bash
sh tools/pack.sh my-plugin x86_64-unknown-linux-musl
```

它在 docker 里跑构建，需要 docker 和一个叫 `plugin` 的 svcd 副本（multicall 按 `argv[0]` 分派）。

打包器自己（`plugin-tools`）是**在宿主机上**跑的：摊单元、起容器、收产物都在宿主机，只有真正编译那一步进 docker。所以 `pack.sh` 放在 `bin/plugin-tools` 的那份副本固定编成静态 musl——容器镜像的 glibc 比宿主机新也不影响启动（动态副本在 Debian 12 上会报 `GLIBC_2.39 not found`）。副本缺失、比源码旧、或跟本机库对不上时会自动重编；想用手上已有的：

```bash
PLUGIN_TOOLS=/path/to/plugin-tools sh tools/pack.sh my-plugin x86_64-pc-windows-msvc
```

### 9.3 验证包

```bash
plugin-tools check dist/my-plugin-0.1.0-x86_64-unknown-linux-musl.spk
```

它等价于：

```bash
plugin verify dist/my-plugin-0.1.0-x86_64-unknown-linux-musl.spk
```

未签名包的预期输出里有：

```
signature: missing (keyId: -, trusted: false)
```

这是正常的。`plugin verify --json` 的 `ok` 只表示包自身完整（清单、文件哈希、签名结构），不表示已信任或平台匹配：

```bash
plugin verify dist/my-plugin-0.1.0-x86_64-unknown-linux-musl.spk --json
```

重点看：

- `ok: true`；
- `id` 是 ASCII；
- `displayName` 是清单里的 `name`；
- `platform` 与目标一致；
- `signature.state` / `signature.trusted` 是事实，不是安装结论；
- `host.matchesHost` 是否是本机。

`plugin verify` 不要求平台等于本机，也不要求 key 在 `trust.d`；真正的安装会严格检查平台、兼容设备和信任。

### 9.4 安装与启动

确保 daemon 在跑，然后：

```bash
plugin install dist/my-plugin-0.1.0-x86_64-unknown-linux-musl.spk
plugin start my-plugin
```

- **首装不会自启**，必须 `plugin start`。
- 安装默认策略是 `replace`，也可以 `--strategy keep-old`；`--root <dir>` 指定插件根（必须在宿主 `plugins_dir` 里）。
- 带安装 hooks 的包在嵌入式构建上要 `--allow-hooks`。
- 未签名的包在 `allow_insecure_install` 关闭时会被拒，典型错误是 `signature.json must be the second entry`。

查看状态：

```bash
plugin status my-plugin
plugin status my-plugin --json
svc list
```

启动失败先看日志：

```bash
svc logs my-plugin --lines 200
svc logs my-plugin --follow
```

日志文件：

- 插件 stderr：`<logs>/<id>.log`；
- 生命周期/能力 hook：`<logs>/<id>-hooks.log`；
- 安装/卸载 hook：也是 `<id>-hooks.log`。

### 9.5 在控制台里调用

打开 <http://127.0.0.1:8787/>，找到插件，点“打开”。宿主会现签一个 1 小时有效的 UI token，地址形如：

```
http://127.0.0.1:8787/plugin-ui/my-plugin/<token>/
```

在页面里调用能力。没有 UI 的插件可以用 MCP 客户端，或直接对页面/RPC 发请求；开发期最省事的是先用 UI 验证后端，再看协议。

如果声明了 `tray`，用 `svc ui` 打开桌面客户端验证托盘：图标是否出现、菜单项顺序、`call` 项是否调用了能力、`action: open` 是否打开窗口、`state` 分组勾选是否刷新。托盘是桌面客户端能力，服务器/无桌面环境不会显示。

### 9.6 配置与配置校验

```bash
plugin editconfig my-plugin --print       # 打印活动配置
plugin editconfig my-plugin --file ./candidate.toml
plugin editconfig my-plugin --reset       # 回到包内模板
```

- `--file` 会触发 `configCheck`；失败时活动配置和 `config.last-good` 不变；
- 保存成功后活动副本在 `<插件目录>/config`；
- 配置模板更新时，宿主会写 `config.new` 提示；
- 表单页走 `GET/PUT /api/v1/config/<id>/form`，校验规则见 §7。

### 9.7 停止与卸载

```bash
plugin stop my-plugin
plugin uninstall my-plugin
```

- `plugin stop` 走宿主终止：Unix 进程组 `SIGTERM` → 10 秒 → `SIGKILL`；Windows 直接强杀。`lifecycle.stop` 在进程消失后运行。
- `plugin uninstall` 默认保留 `data/` 和配置；`--purge` 删除。
- 升级/重装用 `plugin install` 新包，策略默认 `replace`；先 stop 还是让安装处理，按宿主提示来。

### 9.8 签名开发包（可选，但更接近发布）

未签名包依赖 `allow_insecure_install`。想验证签名/信任链，用自己的开发钥：

```bash
plugin-tools devkey
# 产物：~/.svcd-dev/dev.pem（私钥）和 ~/.svcd-dev/dev.pub（公钥）

plugin-tools build --platform x86_64-unknown-linux-musl --key ~/.svcd-dev/dev.pem
svc trust add ~/.svcd-dev/dev.pub
plugin verify dist/my-plugin-0.1.0-x86_64-unknown-linux-musl.spk
plugin install dist/my-plugin-0.1.0-x86_64-unknown-linux-musl.spk
plugin start my-plugin
```

- `plugin bundle` 默认用私钥文件名做 keyId；`dev.pem` 的 keyId 是 `dev`，所以公钥要命名为 `dev.pub`。
- 信任根在 `<config>/trust.d/<keyId>.pub`。
- `plugin verify` 应显示 `signature: valid (keyId: dev, trusted: true)`。
- 开发钥只用于本机自测，不要提交、不要用于发布。

### 9.9 `plugin-tools dev` 一条龙

```bash
plugin-tools dev --platform x86_64-unknown-linux-musl
```

它等于：

1. 构建并打包；
2. `plugin install <本机平台的 spk>`；
3. `plugin start <id>`。

仍然需要宿主 `allow_insecure_install`（未签名时）或信任开发钥（带 `--key`）。宿主二进制通过 `plugin` 或 `SVCD_PLUGIN_BIN` 找。

### 9.10 不装宿主，直接冒烟协议 1

协议 1 可以直接喂 stdin（只适用于验证 handler/ping；协议 3 的二进制帧不适合手搓）：

```bash
cd plugins/my-plugin
SVCD_PLUGIN_DIR="$PWD/package" \
SVCD_PLUGIN_ID=my-plugin \
SVCD_PLUGIN_VERSION=0.1.0 \
./package/payload/bin/my-plugin <<'EOF'
{"jsonrpc":"2.0","id":1,"method":"svcd.ping"}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"echo","arguments":{"message":"hi"}}}
{"jsonrpc":"2.0","id":3,"method":"svcd.shutdown"}
EOF
```

预期：第一行 `{"ok":true}`，第二行文本结果，第三行 `null` 后退出。这个方式只验证协议循环和 handler，不验证宿主注入的目录、配置、UI、生命周期。

### 9.11 本地验收清单

在提交 PR 前至少跑：

```bash
# 1. 在仓库根跑共享测试
cargo test --locked --manifest-path sdk/rust/Cargo.toml
cargo test --locked --manifest-path sdk/llm/Cargo.toml
cargo test --locked --manifest-path tools/cli/Cargo.toml
cargo test --locked --manifest-path samples/hello-rust/Cargo.toml

# 2. 进入插件目录，跑插件自己的测试
cd plugins/my-plugin
cargo test                    # Rust；其他语言跳过

# 3. 构建 + 验包
plugin-tools build --platform <本机三元组>
plugin-tools check dist/<产物>.spk

# 4. 安装 + 启动 + 调用 + 配置 + 日志
plugin install dist/<产物>.spk
plugin start <id>
plugin status <id>
svc logs <id> --lines 200
# 在控制台打开页面，逐个调用能力；有配置就再走一遍 editconfig/form

# 5. 停止 / 卸载
plugin stop <id>
plugin uninstall <id>

# 6. 仓库守卫（回到仓库根；有 shell/vendor/configCheck 时）
cd -
python tools/check-shell.py
python tools/check-vendor.py
sh tools/config-check-test.sh
```

### 9.12 常见本地失败

| 症状 | 原因 / 处理 |
| --- | --- |
| `plugin install` 报 `signature.json must be the second entry` | 未签名包 + `allow_insecure_install` 没开；改配置并 `svcd restart` |
| `plugin start` 超时 | 脚本插件没写 `"ready": "exec"`；缺省 `notify` 会等 ping |
| 启动后 `ps` 里多一个 `sh` | 入口脚本没 `exec` 掉自己，或周期任务用了 `&` |
| 页面 `403 cookie writes require Origin and X-Svcd-Csrf` | 手写 `/api/v1` 写请求漏了 `X-Svcd-Csrf: 1` |
| `status` 报 running 但没在跑 | pidfile 里的 pid 被复用；认进程要 `kill -0` + `/proc/<pid>/cmdline` 对一下 |
| MCP 里有工具，调用报错 | manifest 能力与代码分支漂移 |
| 包在目标机装不上 | `platform` 与本机三元组不等；或设备不匹配 `compat.devices` |
| Windows 启动 `exit=9009` | `interpreter.name` 写了 `python3`（0 字节存根）；用 `python` / `py` |
| Debian 装不上 | 给 `sh` 写了 `interpreter.version`；dash 的 `--version` 会报错 |
| 包里出现源码 | 源码/占位文件放进了 `package/` |
| 设备日志 `Permission denied` | 入口脚本在 git 里没有可执行位；`git update-index --chmod=+x` |
| 本机打包找不到 `cc` / `<triple>-gcc` | 没走 `tools/cross-env.sh`，或交叉工具链没装 |
| 配置页打开原文 | 配置文件解析不了或格式能力不够；看 §7.5 的回退原因 |
| 数组增删报“暂不支持” | TOML/YAML 数组元素里还有嵌套对象/数组；改原文或换 JSON |
| 托盘图标不出现 / 菜单被跳过 | `tray.name`/`items` 不合法；`action: "open"` 但没有可打开的 web/gui；`call`/`state` 指向未声明能力 |
| 托盘点击失败 | `start: false` 且插件没运行；`call` 能力返回错误；菜单形式的 `default` 不是 item id |
| 改了 SDK 但插件没变 | vendored 副本没同步；`plugin-tools sync` |
| UI 的 `/raw` 连不上 | 插件不是 `protocol: 3`，或还在用协议 1 的 `serve` |

---

## 10. CI、提交与 PR

### 10.1 先跑本地门禁

至少：

```bash
# Rust 项目：格式化和测试（在插件目录内）
cargo fmt --check
cargo test                   # Rust 模板会检查能力清单

plugin-tools build --platform <本机三元组>
plugin-tools check dist/*.spk
```

如果你的插件有：

- **shell 脚本**：`python tools/check-shell.py`（语法、CRLF、payload 入口的 100755）；
- **vendor 源码/预编译件**：`python tools/check-vendor.py`；
- **configCheck**：把用例加进 `tools/config-check-test.sh` 并跑它；
- **生命周期脚本**：`sh tools/lifecycle-test.sh`（Linux；验证 stop 不杀进程、status 不认复用 pid）；
- **跨平台**：逐个 `plugin-tools build --platform <triple>`，或在 docker 里 `sh tools/pack.sh <plugin> <platform...>`。

### 10.2 提交

仓库使用 Conventional Commits 风格，并在标题末尾带 issue 号（有的话）：

```bash
git add plugins/my-plugin
git commit -m "feat(my-plugin): add my plugin (#123)"
```

只提交源码、清单、模板页面、必要的测试；不要提交 `dist/`、`target/`、`out/`、`node_modules/`、私钥、构建出来的二进制。`vendor/` 只放源码；预编译件只能放 `vendor/prebuilt/<triple>/` 或 `variants/<unit>/`，并带 `SHA256SUMS`。

### 10.3 推送并开 PR

```bash
git push -u origin feat/my-plugin

gh pr create \
  --title "feat(my-plugin): add my plugin" \
  --body "$(cat <<'EOF'
## 做了什么
- 新增 `plugins/my-plugin`：...
- 能力：...

## 怎么验证
- `plugin-tools build --platform ...`
- `plugin-tools check ...`
- 安装/启动/调用/配置/停止

## 关联
Closes #123
EOF
)"
```

如果仓库要求先有 issue，先 `gh issue create` 并在 PR 里写 `Closes #<n>`。开完 PR 后看检查：

```bash
gh pr checks --watch
```

### 10.4 CI 会跑什么

| 工作流 | 触发 | 内容 |
| --- | --- | --- |
| `test.yml` | PR / push main | SDK、工具链、Rust 样例测试；仓库守卫（shell/vendor/矩阵）；五种语言各脚手架一次 |
| `build.yml` | PR / push main | 构建宿主 `plugin` CLI，打包并 `verify` 每份样例；脚手架冒烟 |
| `release.yml` | PR 改 `plugins/**`、`sdk/**`、`templates/**`、`tools/cli/**`、`.github/workflows/release.yml` | 只构建改动过的插件；改 `sdk`/`templates`/工具链时回退到全部插件；PR 只构建校验，不发布 |

要点：

- 新增/修改 `plugins/<id>/**` 会命中 release 工作流的 PR 构建；
- CI 用 `cargo --locked` 的地方，`Cargo.lock` 必须同步；Rust 插件版本变更时 `tools/tag.py` 会一起改 `Cargo.toml`/`Cargo.lock`；
- 模板冒烟会检查生成的 manifest 是 schema 1、`id` 合法、web toolkit 已 vendor、shell 不会带 PowerShell SDK、`script` 的 SDK 在 `platforms/lib/` 而不是 `package/`。

### 10.5 评审清单

提交前自己按这张表过一遍：

- [ ] `id` 是 ASCII、合法、不是 `svc`/`svcd`，并且和 `.plugin.json` 的 `name` 一致；
- [ ] `capabilities[].name` 与代码分支一一对应；
- [ ] `inputSchema` 和 handler 的参数检查一致；错误返回 `isError`，不 panic；
- [ ] `package/` 里没有源码、`Cargo.toml`、`target/`、`.gitkeep`；
- [ ] 入口脚本有可执行位；脚本之间用 `sh "$HERE/x.sh"`；
- [ ] 协议由 SDK 私有通道持有（Rust）；日志写 stderr；子进程不继承协议句柄；
- [ ] `exec.ready` 与插件形态匹配（脚本常驻用 `exec`，协议插件用 `notify`）；
- [ ] 有 `config` 就有 `configCheck`；schema 与模板的键、范围、可选值同步；
- [ ] 生命周期钩子幂等，`start` 会退出，`stop` 不杀进程；
- [ ] 平台差异写在 `platforms/`，没有为平台加启动壳；
- [ ] 归属字段（`author`/`homepage`/`detailUrl`/`license`）写全；
- [ ] `plugin-tools build` + `plugin-tools check` + 本机安装/启动/调用/停止都通过。

### 10.6 发布不是 PR 的一部分

PR 只做构建校验。发布由维护者在 `main` 上打 tag：

```bash
python tools/tag.py store-ui patch        # <plugin>-v*
python tools/tag.py all patch              # v*
```

完整发布、签名、七牛/Gitee 镜像、macOS 构建开关见 [`docs/release.md`](docs/release.md)。不要在自己的 PR 里改版本号或打 tag，除非维护者明确要求。

---

## 11. 边界与限制

这些是产品边界，不是“暂时没写”：

| 做不到 | 说明 |
| --- | --- |
| 插件之间直连/自建能力通道 | 只能经宿主 `svcd.call` 桥（core 或其他插件，不能调自己，按 spawn 票据鉴权）；daemon socket 只有管理方法 |
| 插件自起面向用户的 HTTP/WebSocket 入口 | 单端口对外模型由宿主独占；UI 走宿主反代。本机内部预览等受控例外必须在其 README 记录安全边界（如 webxui 预览） |
| 宿主级定时调度 | 没有 cron；定时器在进程内，重启归零 |
| 权限隔离 | 插件以安装者权限运行；隔离是未决问题 |
| 跨目标构建靠工具自动猜 | `plugin-tools build --platform` 只改清单盖章和 `build.json` 的 `{platform}`；工具链表在 `tools/cross-env.sh`，交叉工具链要自己装 |
| raw 在协议 1 里 | 只有协议 3 有 `/raw`；C/shell/PowerShell SDK 没有 raw |
| 大对象塞 JSON 帧 | 单帧 1 MiB；大对象走 `$blob` / `$file` |

其他约束：

- **依赖保持最小**：Rust 插件与 SDK 只用 `serde` / `serde_json` / `base64`（SDK 传输分块）；shell 只用 POSIX。SDK 不提供 HTTP 客户端、数据库或调度器。`plugins/agent/core` 的 `agent-core` 是按 Spec #964 单独批准的核心库例外，使用 tokio / reqwest 等库内依赖，不加入 SDK；插件壳/打包完成后，插件二进制仍遵守该依赖约定。
- **agent-core 是库，agent 插件是壳**：`plugins/agent/core` 仍是 `agent-core` 库；`plugins/agent` 现在是可安装的 `agent` SPK 插件（Rust 服务壳 + WebXUI 工作台 + 会话/审批/SSE 闭环）。插件构建和安装见 `plugins/agent/README.md`。
- **agent-core 可通过宿主调用 SPK 工具插件**：`SvcdPluginClient` 通过 `POST /api/v1/call` 调用已安装插件能力；`PluginTool` 把能力适配为 `Tool`，`PluginTool::web_search` / `web_fetch` 分别对应 `web-search.search` / `web-fetch.fetch`，`CoreConfig::with_web_plugin_tools` 一次注册；需要本机 svcd 正在运行，回环默认免密，LAN 或启用密码时用 `with_password`。
- **agent-core 默认提供模型可见的 `subagent` 工具**：模型可派发 read/write 子代理；read 默认共享父会话 workspace，write 必须提供独立 worktree/workspace 并由子代理取得写租约；结果以 JSON 回传 `output`、`session_id`、`workspace`、`access`、`usage` 与事件摘要。`ToolContext` 携带可选 `SubagentSpawner`，会话执行工具时注入；原有 `Session::spawn_subagent` 运行时保持不变。
- **不要手改 vendored 副本**：`package/payload/lib/svcd-plugin.sh`、`payload/web/plugin-ui.mjs`、`src/svcd_plugin.h` 都是 `sdk/` 的副本；改完 `sdk/` 跑 `plugin-tools sync`。
- **不要提交二进制**：`vendor/` 里放源码，打包时编译；预编译件只能放 `vendor/prebuilt/<triple>/` 或 `variants/<unit>/` 并带 `SHA256SUMS`。
- **不要把显示名写进 `id`**：目录名、日志名、MCP 工具名、`/plugin-ui/<id>/` 都用 `id`；中文只能放 `name`。
- **不要依赖 `SVCD_CONFIG` 在 lifecycle 里存在**：lifecycle 只有三个目录变量；配置在 `<SVCD_PLUGIN_DIR>/config`。

---

## 12. 参考实现

| 插件 | 看什么 |
| --- | --- |
| [`samples/hello-rust`](samples/hello-rust) | 手写参考：五能力、配置、日志、后台任务、SSE/WS、raw、blob/file、drift test |
| [`samples/hello-c`](samples/hello-c) | 单头文件 C SDK 的等价实现 |
| [`samples/hello-shell`](samples/hello-shell) | POSIX sh + awk 的等价实现 |
| [`samples/hello-powershell`](samples/hello-powershell) | PowerShell 的等价实现 |
| [`plugins/ddns`](plugins/ddns) | TOML 配置、v2 schema、`configCheck`、协议 1、headerless |
| [`plugins/hysteria`](plugins/hysteria) | shell + 外部 Go 内核、`lifecycle.stop/status`、独立 `configCheck` 二进制 |
| [`plugins/meow`](plugins/meow) | 最复杂的真实插件：web UI、capability hook、完整 lifecycle、平台覆盖、证书/规则/自愈 |
| [`plugins/store`](plugins/store)（kind=core） / [`plugins/store-ui`](plugins/store-ui) | 宿主托管的目录/下载与发布后端（联网/本地目录、私有签名、GitHub/Gitee 提交/PR）+ `ready: notify` 的界面插件（web UI、经 `svcd.call` 代理） |
| [`plugins/template`](plugins/template)（kind=core） | tool 模式的模板工具链：内置模板/SDK、全部模板创建、经宿主 `plugin bundle` 的未签名构建与校验 |
| [`plugins/agent`](plugins/agent) | 编程 agent SPK 插件：agent-core 会话、工具审批、SSE 事件与参考 DSH 的 WebXUI 工作台 |
| [`plugins/webxui`](plugins/webxui) | 内嵌 Svelte 编译器的 WebXUI 编辑器：无 Node 的 A2UI 渲染、组件 zip 导入、页面保存、独立预览、AOT 导出与接入 template/store 的发布闭环；标准工程的无 Node 前端构建经 plugin-tools 的 QuickJS 完成 |
| [`plugins/sshd`](plugins/sshd) / [`plugins/sshfs`](plugins/sshfs) | shell 常驻服务、`exec`、`lifecycle.stop/status`、`configCheck` |
| [`plugins/wireguard`](plugins/wireguard) | 设备变体、`compat.devices`、web UI、跨平台脚本 |
| [`plugins/webbind`](plugins/webbind) | 单设备 `compat.devices` 的挂载型插件 |
| [`plugins/lightpanda`](plugins/lightpanda) | 原生引擎随包分发（无解释器）、动态页面离线镜像、链接相对化、`crawl_files` 返回绝对路径、视口/滚动截图 |
| [`plugins/obscura`](plugins/obscura) | 跨平台官方预编译引擎、CDP 视口/整页/滚动截图、重定向最多 3 次、UI 直接下载离线网站 zip/截图 |
| [`plugins/web-search`](plugins/web-search) | tool 模式 DeepSeek Search API 搜索插件：`web-search.search` 能力、多查询合并、来源引用与外部内容提示 |
| [`plugins/web-fetch`](plugins/web-fetch) | tool 模式匿名 HTTP(S) 抓取插件：`web-fetch.fetch` 能力、同源重定向、HTML 转 Markdown、字节/字符上限 |

辅助文档：

- [`skills/svcd-plugin/SKILL.md`](skills/svcd-plugin/SKILL.md)：AI 快速执行手册（决策表、脚手架、验收命令、失败速查）；
- [`skills/webxui/SKILL.md`](skills/webxui/SKILL.md)：AI 使用 WebXUI 插件创建/修改页面、表与导出的执行手册（能力与 ops 参考在 [skills/webxui/REFERENCE.md](skills/webxui/REFERENCE.md)）；
- [`skills/qiniu-prebuild/SKILL.md`](skills/qiniu-prebuild/SKILL.md)：七牛预构建包镜像通用 Skill（manifest 校验、`SHA256SUMS`/`manifest.json`、dry-run、上传与 CI 集成）；
- [`GLOSSARY.md`](GLOSSARY.md)：术语（id、显示名、协议 3、控制流等）；
- [`docs/adr/`](docs/adr/)：本仓库的架构决策；
- [`docs/release.md`](docs/release.md)：发布、签名、镜像；
- 宿主文档：<https://github.com/webxxxxx/plugin-manager>（`docs/plugin-blob.md`、`docs/core-selection-spec.md`、ADR-0002/0006/0034/0035）。
