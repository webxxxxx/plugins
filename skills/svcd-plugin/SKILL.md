---
name: svcd-plugin
description: 创建或修改 svcd .spk 插件时用的执行手册：先选语言与运行形态，再脚手架、写能力/配置/生命周期，最后打未签名包、安装验证并准备 PR。包含 AI 最容易踩的边界和最短验收命令。
---

# svcd 插件：AI 快速开发手册

这是一份**执行手册**，不是完整规范。按顺序做，每节都有完成判据；需要细节时按本文 §11 跳读 `README.md` 对应章节。宿主语义以 `plugin-manager` 源码为准；文档与源码冲突时，以源码为准并回头修文档。

执行顺序：**§1 决策 → §2 脚手架 → §3–§5 manifest/能力 → §6–§7 配置/生命周期 → §8 构建安装验收 → §9 PR**。不要跳过 §8 就宣称完成。

## 0. 三条硬约束

1. **协议由服务型 SDK 私有持有，日志/调试写 stderr。** Rust SDK 的 `serve`/`multiplex::serve` 启动时接管协议句柄并把公共 stdout 重定向到 stderr；子进程不再继承协议。日志用 `log_*!`，shell 用 `echo >&2`。C/shell/PowerShell 协议壳目前仍直接使用标准流。
2. **`package/` 是唯一打包根，打包器不过滤文件。** `src/`、`Cargo.toml`、`target/`、`dist/`、`.gitkeep` 放进去就会进 `.spk`。
3. **插件不自己起面向用户的 HTTP/WebSocket 入口，也不直连其他插件。** UI 由宿主反代到 `/plugin-ui/<id>/`；跨服务能力调用只走宿主 `svcd.call` 桥（core 或其他插件均可，不能调自己，按 spawn 票据鉴权）。内部本机预览例外须在其 README 记录安全边界。

另外：插件默认是一个**前台进程**，不能自我 daemonize；入口脚本准备完要 `exec` 真正的服务，不要“看护脚本 + 本体”两层。

## 1. 先做 6 个决策（不要先写代码）

| 问题 | 选择 | 默认/规则 |
| --- | --- | --- |
| 这是“能力插件”还是“服务包装”？ | 能力插件 / 服务包装 | 有 `tools/call` 能力 → 能力插件；只是把一个常驻服务包起来 → 服务包装 |
| 语言 | `rust` / `c` / `shell` / `powershell` / `script` | 能力复杂、要 JSON/UI → Rust；简单服务/CLI → shell；Windows → powershell；跨家族又不想编译 → script |
| 有没有页面？ | `--ui headerless` / `web` / `gui` | 没页面用 headerless；有页面用 web；桌面 WebView 用 gui |
| 协议 | `1` / `3` | 默认 **1**；只有需要 `/raw` 二进制流才用 3 |
| 就绪方式 | `notify` / `exec` / `port` | 有 SDK 协议循环 → notify；无通道服务 → exec；网络守护进程 → port |
| 能力怎么投递？ | 通道 handler / `capabilities[].hook` | notify 用 handler；exec/port 用 hook；一个能力只能选一种 |
| 配置/生命周期 | 不需要 / 需要 | 有配置就加模板 + schema + `configCheck`；只有准备/收尾才加 lifecycle |

快速默认：**Rust + 协议 1 + headerless + notify**。只加需求要求的东西；不要为了“完整”预装 blob/file/raw/生命周期。

## 2. 脚手架（唯一推荐入口）

在仓库根：

```bash
plugin-tools template my-plugin \
  --lang rust \
  --platforms x86_64-unknown-linux-musl \
  --ui headerless \
  --desc "one-line description" \
  --dir plugins
```

- 交互式：`plugin-tools template my-plugin`，先选平台再选语言。
- 非交互：`--platforms` 和 `--lang` 必须给全；stdin 不是终端时不会提问。
- 平台只认 7 个三元组：`x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`、`armv7-unknown-linux-musleabihf`、`x86_64-unknown-linux-gnu`、`x86_64-pc-windows-msvc`、`aarch64-apple-darwin`、`x86_64-apple-darwin`。
- 语言可用范围：全 unix → `rust/c/shell/powershell`；全 Windows → `rust/c/powershell`；跨家族 → `rust/c/script`。
- `--conf <file>` 可把参数写进 JSON；命令行优先。`--force` 覆盖已存在目录。
- 生成目录推荐在仓库的 `plugins/<id>`；Rust 模板创建时会把 `sdk/rust/` 复制进工程并把 `Cargo.toml` 指向 `sdk/rust`，因此生成到仓库外也能独立构建（仓库里手写的插件仍用 `../../sdk/rust`）。

生成后先验收：

```bash
cd plugins/my-plugin
test -f package/manifest.json && test -f build.json && test -f .plugin.json
find . -maxdepth 1 \( -name target -o -name dist -o -name out \) -print
# 无输出才对

plugin-tools units
```

**完成判据**：三件套存在、没有构建产物、`units` 能列出一行一个包。

### 2.1 如果只要协议 1（模板 Rust 默认是 3）

模板 Rust 默认 `protocol: 3` + `multiplex::serve`。不需要 raw 时，切到更简单的协议 1，**manifest 和 `main.rs` 必须同时改**：

1. `package/manifest.json`：`"protocol": 1`；
2. `src/main.rs`：删掉 `multiplex`/`RawPlugin`，改为 `serve(Context::from_env(), app)`；
3. `Cargo.toml` 依赖不变；
4. 重新 `cargo test`。

不要出现“manifest 写 1、代码跑 multiplex”或反向的漂移。

## 3. 最小标准插件（Rust，协议 1）

`package/manifest.json`：

```json
{
  "schema": 1,
  "id": "my-plugin",
  "name": "我的插件",
  "version": "0.1.0",
  "desc": "一句话说明",
  "protocol": 1,
  "exec": {
    "path": "payload/bin/my-plugin",
    "ready": "notify"
  },
  "capabilities": [
    {
      "name": "echo",
      "desc": "回显一条消息",
      "inputSchema": {
        "type": "object",
        "properties": { "message": { "type": "string" } },
        "required": ["message"],
        "additionalProperties": false
      }
    }
  ]
}
```

可选 `agentExtensions` 字段指向固定文件 `payload/web/agent-extensions.json`（须在 `files[]`），用于向 Agent 声明 `panel` / `content` / `interactive` 扩展；详细契约见 `README.md` §5.4.1，启用状态由 Agent 管理，不要把扩展配置重复写进 Agent 配置。

`src/main.rs`：

```rust
use serde_json::Value;
use svcd_plugin::{log_info, serve, Context, Exit, Plugin, ToolOutcome};

struct App;

impl Plugin for App {
    const CAPABILITIES: &'static [&'static str] = &["echo"];

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        match name {
            "echo" => {
                let message = arguments
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("(no message)");
                ToolOutcome::text(message)
            }
            other => ToolOutcome::error(format!("unknown tool: {other}")),
        }
    }
}

fn main() -> Exit {
    log_info!("starting");
    serve(Context::from_env(), App)
}
```

构建与验包：

```bash
plugin-tools build --platform x86_64-unknown-linux-musl
plugin-tools check dist/my-plugin-0.1.0-x86_64-unknown-linux-musl.spk
```

**完成判据**：`build` 产出 `dist/*.spk`，`check` 退出码为 0（`plugin verify --json` 的 `ok` 为 `true`；未签名时 `signature: missing` 正常）。

模板底部的 `declared_capabilities` 测试建议保留：它断言 `CAPABILITIES` 与 `package/manifest.json` 一致。重写 `main.rs` 时不要顺手删掉这个测试；不能保留时至少手工核对能力清单。

## 4. 能力实现速查

### 4.1 Rust

| API | 用途 |
| --- | --- |
| `serve(ctx, plugin)` | 协议 1 循环、工作池、取消、自动 ping/status/shutdown；启动时接管协议 stdio（私有句柄，公共流重定向） |
| `serve_parallel(ctx, plugin)` | 同上，但 `ParallelPlugin::call(&self)` 不拿插件锁，多个 worker 真正并行 |
| `oneshot_parallel(plugin, cap)` | 双模式（service+tool）里 `ParallelPlugin` 的一次性入口 |
| `multiplex::serve(ctx, plugin)` | 协议 3；需实现 `RawPlugin`（串行） |
| `multiplex::serve_parallel(ctx, plugin)` | 协议 3 并行；需实现 `ParallelRawPlugin`（`raw(&self)`） |
| `Plugin::CAPABILITIES` | 必须等于 manifest 的 `capabilities[].name`；模板有 drift test |
| `Plugin::call(name, args)` | 能力实现；返回 `ToolOutcome` |
| `Plugin::call_cancellable(cancel, name, args)` | 带取消令牌的能力实现；默认转给 `call` |
| `CallCancel::is_cancelled()` / `sleep(d)` | 宿主取消这条调用（超时）或服务停止时触发 |
| `ToolOutcome::{text, error, Blob}` | 文本 / 错误 / `$blobPath` 大结果 |
| `Context::{config_json, config_path, data_dir, temp_dir, cancel}` | 配置、目录、取消令牌 |
| `BackgroundRuntime::new(&context)` | 常驻/幂等后台任务；`spawn(kind, key, work)` 不占能力调用线程 |
| `Context::peer()` + `Peer::call(service, capability, args)` | 调已注册服务的能力（core 或其他插件，不能调自己）；返回能力值；无票据时 `Unavailable`，默认 60s 插件侧超时 |
| `emit(method, params)` | 推送 SSE/WS |
| `log_info!/warn!/error!` | 只写 stderr |
| `blob_argument` / `BlobWriter` | `$blob` 输入 / 大结果输出 |
| `file_argument` / `FileArg::open` | `$file` 文件包，按 part 流式读 |
| `Cancel::ticker` / `TaskCancel::sleep` | 后台周期任务/等待；必须观察取消 |

规则：

- handler 在线程池里，`Plugin` 被 `Mutex` 串行化；不要把十几秒阻塞或长任务放在能力里，用 `BackgroundRuntime`（返回 accepted + task_id）或宿主调用作业；不要用裸线程绕过插件锁。
- 要真正并行（不同数据库、不同文件各自跑）就实现 `ParallelPlugin` + `serve_parallel`：
  `call(&self)`、无插件级锁，4 个 worker 同时进；代价是插件必须 `Sync`，可变状态得自己锁。
  需要独占会话的（MCP 连接、懒加载模型缓存）留在 `Plugin`，别硬转。
- 会等待的能力（子进程、轮询）覆盖 `call_cancellable` 并观察 `CallCancel`：宿主在调用
  超时/取消时发 `notifications/cancelled`，不响应就一直占着一个 worker 直到自己跑完。
- 并发度可用环境变量调：`SVCD_PLUGIN_WORKERS`（1..64，默认 4）、`SVCD_PLUGIN_QUEUE`
  （1..4096，默认 64）。服务继承 daemon 环境，hook 环境不继承。
- 用户输入不要 `unwrap()`；缺参返回 `ToolOutcome::error`。
- `Context::config_json` **只解析 JSON**；TOML/YAML 自己用 crate。
- 能力名和 manifest 必须一一对应；改一处同步另一处。

### 4.2 Shell / C / PowerShell / script

| 场景 | 选择 | 最小写法 |
| --- | --- | --- |
| 包装已有 CLI/服务 | shell | `handle() { case "$1" in ... esac; }` + `svcd_plugin_serve handle` |
| Windows 服务/脚本 | powershell | `Invoke-SvcdPlugin -Handler {…} -Capabilities @(…)` |
| 极小原生、简单参数 | C | `svcd_serve(&ctx, handle, NULL, caps)` |
| unix + windows 各一份脚本 | script | `platforms/<name>.sh` + `.ps1`，两份实现同一组能力 |

共同规则：

- Shell 的 `$2` 是**原样 arguments JSON**，没有解析器；复杂 JSON 换 Rust。
- C 的 `svcd_string` 是扁平扫描器；复杂 JSON 换 Rust。
- Shell 的 `svcd_config_get` 只读扁平字符串；PowerShell 的 `Get-SvcdConfig` 只解析 JSON。
- C/shell/PowerShell 只有协议 1，没有 raw/协议 3。
- 脚本 hook 必须声明 `interpreter`；`sh` 不要写 `version`，PowerShell 不要写 `version`。

### 4.3 服务包装形态（不是能力插件）

服务包装不需要协议循环：

```json
{
  "protocol": 1,
  "interpreter": { "name": "sh" },
  "exec": {
    "path": "payload/bin/demo.sh",
    "args": ["start"],
    "ready": "exec"
  },
  "lifecycle": {
    "stop": { "path": "payload/bin/demo.sh", "args": ["stop"] },
    "status": { "path": "payload/bin/demo.sh", "args": ["status"] }
  },
  "capabilities": []
}
```

脚本 `start` 里准备好资源后 `exec` 真正的服务；`stop` 在进程消失后只收尾；`status` 输出 probe 文本。**不要**给这种插件写 `ready: notify`（会等 ping 到超时）。

### 4.4 Web UI

`--ui web` 会带 `package/payload/web/` 和 `plugin-ui.mjs`：

```js
import { pluginUI } from './plugin-ui.mjs';
const ui = pluginUI();

const text = await ui.invoke('echo', { message: 'hi' });
const r = await ui.invokeResult('create_report');   // 保留 structuredContent
ui.subscribe({ onMessage(method, params) {} });      // SSE ./events
await ui.restartSelf();                             // 改完启动配置后让宿主重启
```

- 用相对路径（`fetch('rpc')`），不要硬编码 `/plugin-ui/<id>/`。
- 写宿主 `/api/v1` 的写请求要 `X-Svcd-Csrf: 1` + `credentials:'same-origin'`；`hostRequest`/`restartSelf` 已处理。
- 大对象走 `uploadBlob` / `uploadFilePackage` + `blobArg` / `fileArg`，不要塞 JSON 帧。

### 4.5 大对象

| 级别 | 上限 | 参数 | 结果 |
| --- | --- | --- | --- |
| blob | 512 MiB | `{"$blob": id}` → `{$blob, path, size}` | `$blobPath` |
| file 包 | 16 GiB | `{"$file": id}` → `{$file, dir, manifest, size, name, mimeType}` | 按 part 流式读 |

单帧 1 MiB；大对象永远不要内联进 JSON。`FileArg::open()` 顺序读 part；`BlobWriter::create` 写 `incoming/`。

## 5. Manifest 速查（schema 1）

必须写：

| 字段 | 规则 |
| --- | --- |
| `schema` | 只能是 `1`；打包器盖章 |
| `id` | `[a-z0-9][a-z0-9_-]{0,63}`，不能是 `svc`/`svcd`；省略时取项目目录名 |
| `name` | 显示名，1..128，可以中文 |
| `version` | `X.Y.Z` 三段数字 |
| `desc` | 一句话 |
| `protocol` | `1` 或 `3`；`2` 是旧格式，不要选 |
| `exec` | `path` 必须在 `files[]` 里；`ready` 是 notify/exec/port |
| `capabilities` | 每项 `name`/`desc`/`inputSchema`；`outputSchema` 可选 |

按需写：

| 字段 | 规则 |
| --- | --- |
| `interpreter` | 脚本 payload；`name` 是裸名；`sh`/`powershell` 不要写 `version` |
| `lifecycle` | 至少一个动作；`start`/`started`/`stop`/`status`；见 §7 |
| `config` / `configSchema` / `configCheck` | 见 §6 |
| `dependencies` | 依赖的服务 id 数组；宿主在 `start` 前检查，缺依赖拒绝启动；core 已安装即满足 |
| `ui` | `{type: web|gui|headerless, entry?}`；页面在 `payload/web/` |
| `icons` | `{png|ico|icns|svg: 包内路径}`；单张 ≤1 MiB，总计 ≤2 MiB；进商店目录时单张 ≤256 KiB |
| `tray` | 一个对象；legacy `{name, command, default?}` 或 menu `{name, items:[...], default?, state?}`；items 1..16 |
| `author` / `homepage` / `detailUrl` / `license` | 发布建议写全；`detailUrl` 仅 https |
| `compat` | `{devices:[…]}`；含 `.ko` 必须写；`variants` 在 `.plugin.json` |

不要写 `platform` / `files[]` / `signature.json`，它们是打包器生成的。包上限 512 MiB、4096 个文件。

`tray` 有两种形式，不能混用：

- **legacy**（无 `items`）：`command` 必填，是唯一下拉项；`default` 是双击 shell 命令，省略时 `svc ui --plugin <id>`；不能有 `state`。
- **menu**（有 `items`）：一层扁平菜单，`items` 1..16，按声明顺序显示；每项恰好一种投递：
  - `call`：调用已声明的 `<id>.<call>`；`args` 是 JSON 对象（≤4096 字节）；`start` 默认 `true`，先调 `<id>.start`（45s）再调能力（30s），`false` 则插件未运行就失败；
  - `action`：内置 `open`（需要可打开的 web/gui 页面）或 `stop`（永不启动），不能进 `group`；
  - `command`：shell 逃生口（cwd 版本目录，环境带 `SVCD_PLUGIN_ID` / `SVCD_PLUGIN_DIR`）。
- item `id` 匹配 `[a-z][a-z0-9_-]{0,31}`，`label` 1..64；`group` 是单选组，`checked` 只是初始提示，同组最多一个；`default` 必须是 item id，省略时有 web/gui 双击开 UI、无页面双击第一项。
- `state` 可选：已声明的能力名，菜单至少有一个分组项；返回 `{"checked":{"<group>":"<item>"}}`，客户端在启动、动作后和慢定时器刷新。

```json
"tray": {
  "name": "Demo",
  "default": "tun",
  "state": "tray_state",
  "items": [
    { "id": "off", "label": "关闭", "call": "mode", "args": { "mode": "off" }, "group": "mode", "checked": true },
    { "id": "tun", "label": "TUN", "call": "mode", "args": { "mode": "tun" }, "group": "mode" },
    { "id": "open", "label": "打开", "action": "open" },
    { "id": "stop", "label": "停止", "action": "stop" }
  ]
}
```

多个插件各自一个托盘图标；一个图标内可以有多个 item。优先用 `call`，`command` 只做逃生口。

能力名不能是 `start`，不能以 `svc.` 开头，同一插件内唯一。**宿主不按 `inputSchema` 校验参数**，自己的 handler 必须校验；`outputSchema` 只做 MCP 投影，不做运行期校验。

## 6. 配置：schema + configCheck

有 `config` 就按这个顺序：

1. `package/config/config.toml`（或 `.json`/`.yaml`/配置原文）作模板；
2. `package/config.schema.json` 表单；
3. manifest 写 `config`、`configSchema`、`configCheck`。

最小 schema：

```json
{
  "schema": 2,
  "title": "我的插件",
  "format": "toml",
  "fields": [
    { "key": "enabled", "label": "启用", "type": "bool", "default": true },
    { "key": "port", "label": "端口", "type": "integer", "min": 1, "max": 65535 }
  ]
}
```

约束速查：

- 顶层只允许 `schema`/`format`/`title`/`definitions`/`fields`；`format` 是 `json|toml|yaml|ini|text`。
- 节点键：`key`/`type`/`label`/`description`/`required`/`editable`/`default`/`options`/`group`/`secret`/`placeholder`/`min`/`max`/`minLength`/`maxLength`/`minItems`/`maxItems`/`separator`/`fields`/`items`/`titleKey`/`itemLabel`/`ref`。
- `key` 1..64 字节，只允许 ASCII 字母/数字/`_`/`-`；单段名，不写 `a.b`。
- `required` 只对标量；数组用 `minItems`。`maxLength` 1..1048576；`maxItems` ≥1。
- `options` 只给 enum/multi，1..256 项；`secret` 只给 string/text，且只是 UI 遮挡。
- `definitions` + `ref` 只能成 DAG；引用点只能叠 key/label/description/editable。
- 限制：schema ≤64 KiB、展开 ≤256 节点、definitions ≤64、深度 ≤8、数组元素 ≤256。
- 格式能力：json 任意嵌套；toml 对象数组元素只支持标量/标量数组；yaml 元素只能是标量/扁平映射；ini 一层 section、无数组；text 只标量。
- `type: "text"` 只在 `json`/`yaml` 可用；`toml`/`ini`/`text` 存不了一行多值。
- `default` 不写回文件；schema 非法会在打包/安装被拒；现有配置解析不了时控制台回退原文。

`configCheck` 是保存前的语义校验：

```json
"configCheck": { "path": "payload/bin/my-plugin", "args": ["--check-config"] }
```

- 候选配置在 `config.tmp.<pid>`，`SVCD_CONFIG` 指向它；cwd 是版本目录；10 秒超时。
- 环境清空，只留 `PATH`/`SystemRoot`/`WINDIR` + `SVCD_PLUGIN_ID`/`SVCD_PLUGIN_VERSION`/`SVCD_DATA_DIR`/`SVCD_CONFIG_DIR`/`SVCD_CONFIG`。
- **直接 exec，不套 interpreter**；`.sh` 靠 shebang + 100755；Windows 只能 `.exe/.cmd/.bat`。
- 退出非 0 = 拒绝；活动配置和 `config.last-good` 不动；stderr 进 409。
- 只解析：不起进程、不写 `data/`、不碰网络。
- `path` 必须在 `files[]` 里且声明了 `config`；验证用例加进 `tools/config-check-test.sh`。

## 7. 生命周期：只在需要时加

启动顺序：

```
lifecycle.start → spawn exec → 就绪 (notify/exec/port) → lifecycle.started → Running
```

停止：

```
宿主终止进程 → 进程消失 → lifecycle.stop → Stopped
```

| 动作 | 语义 | 默认/最大 | 允许失败? |
| --- | --- | --- | --- |
| `start` | 每次 spawn 前的前置准备，必须退出 | 30s / 300s | 非零/超时 = 启动失败，跑 stop |
| `started` | 就绪后、Running 前的门控；每次 spawn 重跑，必须幂等 | 15s / 300s | 失败 = 启动失败，跑 stop |
| `stop` | 进程消失后的收尾 | 10s / 300s | 退出码只进日志，不改变状态 |
| `status` | `svc status` 探针 | 5s / 30s | 非零只追加 probe 文本 |

规则：

- 钩子路径在 `files[]`，可同一脚本不同 `args`；脚本 hook 必须声明 `interpreter`。
- 环境只有 `SVCD_PLUGIN_DIR`/`SVCD_LOG_DIR`/`SVCD_TEMP_DIR`；cwd 是插件目录；没有 `SVCD_CONFIG`（配置在 `<SVCD_PLUGIN_DIR>/config`）。
- `stop` 额外拿 `SVCD_STOP_REASON`（`stop|shutdown|crash|exit|start-failed`）和 `SVCD_LAST_EXIT`（仅 crash/exit 有值）。
- 不要在 `stop` 里杀进程/等进程；进程已经不在，pid 可能被复用。
- 不要把常驻进程放 `lifecycle.start`；它必须退出。
- `started` 崩溃重试也会跑；不幂等就重复挂规则。
- 能力 hook 只给 `ready: exec/port` 的无通道插件；每次调用起一次进程，args 写 stdin，stdout 是文本结果（不解析 JSON），默认 10s/最大 300s，最多 4 并发。hook 只改状态；要重启让页面调 `ui.restartSelf()`。
- `hooks.postInstall`/`preRemove` 是另一套安装/卸载 hook（`hooks/` 下、60s、需要 `--allow-hooks` 的嵌入式构建），不要和 lifecycle 混淆。

## 8. 本地构建、未签名安装、验收

一次性宿主开关（开发机）：

```ini
# Linux: ~/.config/svcd/svcd.conf
# Windows: %APPDATA%\svcd\svcd.conf
allow_insecure_install = on
```

改完 `svcd restart`。这个开关只放宽验签；结构/平台校验不放松。

闭环：

```bash
cd plugins/my-plugin
plugin-tools build --platform <本机三元组>
plugin-tools check dist/<id>-<version>-<triple>.spk

plugin install dist/<id>-<version>-<triple>.spk
plugin start <id>
plugin status <id>
svc logs <id> --lines 200
# 控制台打开 UI，逐个调用能力
plugin editconfig <id> --print        # 有配置时
plugin stop <id>
plugin uninstall <id>
```

要点：

- 首装不自启，必须 `plugin start`。
- 未签名包被拒时，错误通常是 `signature.json must be the second entry`；检查开关并重启 daemon。
- `plugin-tools check` 只做包自身校验；`signature.trusted` / `platform` 是事实，不等于可安装。
- 签名自测：`plugin-tools devkey` → `build --key ~/.svcd-dev/dev.pem` → `svc trust add ~/.svcd-dev/dev.pub` → install。
- `plugin-tools dev` 会 build + install + start；仍需要上面的开关或信任开发钥。
- 不要只跑 `cargo test` 就宣称完成；至少走完 `check` + `install` + `start` + 一次能力调用 + `stop`。

最小完成判据（Definition of Done）：

- [ ] `plugin-tools build` 成功，`plugin-tools check` 退出码为 0；
- [ ] 本机安装、启动、`plugin status` 正常；
- [ ] 每个能力至少调用一次，错误参数返回 `isError` 而不是崩溃；
- [ ] 有配置则保存一次，`configCheck` 好/坏用例都试过；
- [ ] 有生命周期则 start/stop 各跑一次，stop 后没有残留进程/规则；
- [ ] 有托盘则用 `svc ui` 打开桌面客户端，至少点一次菜单项；`call` 能启动并调用，`state` 分组能刷新；
- [ ] `package/` 没有源码/构建产物；脚本有可执行位；协议/日志分流（Rust 由 SDK 接管）；子进程不污染协议；
- [ ] manifest 能力与代码分支一致。

## 9. 提交 PR 前

```bash
# 仓库根
cargo test --locked --manifest-path sdk/rust/Cargo.toml
cargo test --locked --manifest-path tools/cli/Cargo.toml
python tools/check-shell.py        # 有 shell
python tools/check-vendor.py       # 有 vendor
sh tools/config-check-test.sh      # 有 configCheck
sh tools/lifecycle-test.sh         # 有 lifecycle（Linux）

# 插件目录
cargo fmt --check && cargo test    # Rust
plugin-tools build --platform <本机三元组>
plugin-tools check dist/*.spk
```

提交/PR：

```bash
git add plugins/my-plugin
git commit -m "feat(my-plugin): add my plugin (#123)"
git push -u origin feat/my-plugin
gh pr create --title "feat(my-plugin): add my plugin" --body "..."
gh pr checks --watch
```

提交前自检：`id`/`name` 规范；能力清单不漂移；`package/` 干净；入口 100755；`ready` 与形态匹配；`config` 必有 `configCheck`；lifecycle 幂等；平台差异在 `platforms/`；归属字段写全。发布由维护者打 tag，不要在 PR 里改版本/打 tag。

## 10. 失败速查

| 症状 | 先查 |
| --- | --- |
| `plugin start` 超时 | 脚本插件是不是漏了 `"ready": "exec"`；notify 会等 ping |
| `ps` 里多一个 `sh` | 入口脚本没 `exec` 自己；周期任务用了 `&` |
| 包在目标机装不上 | `platform`/`compat.devices` 不匹配 |
| 未签名包装不上 | `allow_insecure_install` 没开或没重启 daemon |
| 包里有源码 | 源码/占位文件放进了 `package/` |
| `Permission denied` | 入口脚本 git 里没有 100755 |
| 能力在 MCP 有、调用报错 | manifest 与代码分支漂移 |
| 配置页回退原文 | 配置解析失败或格式能力不够；看 §6 |
| 数组增删“暂不支持” | TOML/YAML 元素里还有嵌套结构；改 JSON/原文 |
| `configCheck` 总拒绝 | 读的是 `SVCD_CONFIG` 吗；有副作用吗；stderr 有原因吗 |
| hook 加载失败 | 脚本 hook 没声明 `interpreter` |
| hook 超时 | 默认 10s/最大 300s； `started` 默认 15s |
| tray 菜单不出现/被跳过 | `name`/`items` 不合法；`action: open` 没有可打开的 web/gui；`call` 指向未声明能力 |
| tray 点击失败 | `start: false` 且插件没运行；`call` 能力报错；菜单形式的 `default` 不是 item id |
| 改了配置没生效 | 能力 hook 只改状态；页面要调 `restartSelf()` |
| `/raw` 连不上 | 插件不是协议 3，或没用 `multiplex::serve` |
| Windows `exit=9009` | `interpreter.name` 写了 `python3`；用 `python`/`py` |
| Debian 装不上 | 给 `sh` 写了 `version`；dash 不支持 `--version` |
| 改了 SDK 插件没变 | vendored 副本没同步；`plugin-tools sync` |

## 11. 需要细节时读哪里

- 完整开发手册：`README.md` §3–§10（打包模型、manifest、SDK、配置、生命周期、本地安装）。
- 参考实现：`samples/hello-rust`（五能力 + blob/file + raw + UI）、`samples/hello-c`、`samples/hello-shell`、`samples/hello-powershell`。
- 真实插件：`plugins/meow`（UI/生命周期/能力 hook）、`plugins/ddns`（schema/configCheck）、`plugins/sshd`/`sshfs`（服务包装）、`plugins/wireguard`（变体/跨平台）。
- 宿主语义：`plugin-manager` 的 `src/manage/model/manifest.rs`、`src/manage/check/verify/manifest.rs`、`src/supervise/ops/slot/`、`src/manage/ops/config.rs`。
- 发布/签名/镜像：`docs/release.md`；术语：`GLOSSARY.md`；架构决策：`docs/adr/`。

**不要在未读宿主源码的情况下猜 manifest 字段语义**；拿不准就查 `plugin-manager`，再把结论写回 `README.md` 和本文件。
