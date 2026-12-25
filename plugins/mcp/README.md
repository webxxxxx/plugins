# mcp · MCP 出站客户端

宿主托管的 **core 包**：把外部 MCP server（Streamable HTTP 或 stdio）的工具暴露成宿主能力
`mcp.tools` / `mcp.call`。与普通插件同一种 `.spk`，但装进 `data/cores/`，只在
「设置 → 系统组件」里看到与升级，不进插件列表。

设计依据：[plugin-manager ADR-0050](https://github.com/webxxxxx/plugin-manager/blob/main/docs/adr/0050-core-capabilities-are-host-managed-packages.md)
（core 包由宿主托管）与 [ADR-0051](https://github.com/webxxxxx/plugin-manager/blob/main/docs/adr/0051-plugin-reply-projection.md)
（插件回复投影；`mcp.call` 返回解包后的能力值）。宿主侧接线在
[plugin-manager#615](https://github.com/webxxxxx/plugin-manager/issues/615)，本包只做客户端。

## 安装与升级

- 发布产物：`mcp-<version>-<target>.spk`，`build.json` 的 `kind: "core"` 让 catalog 行渲染成
  「系统组件」。宿主按安装域判定信任，清单里不写 `kind`。
- 预装由宿主的 `flow` 构建从 release 拉取并验签；没有商店也能用。
- 手动安装：`plugin install mcp-<version>-<target>.spk --core`。
- 只支持升级，没有启停与卸载；配置保存在 `<data>/cores/mcp/config`，升级保留。
- 改配置后宿主重启组件使其生效；`configCheck` 失败时保留 last-good。

## 配置

活动配置是一个 JSON 文件（模板 `package/config/config.json` 安装时复制到
`<data>/cores/mcp/config`）：

```json
{
  "servers": [
    {
      "name": "gh",
      "transport": "http",
      "url": "https://example.com/mcp",
      "headers": { "Authorization": "Bearer …" },
      "timeout_ms": 30000
    },
    {
      "name": "filesystem",
      "transport": "stdio",
      "command": "/usr/local/bin/some-mcp-server",
      "args": ["--stdio"],
      "env": {}
    }
  ],
  "cache_ttl_s": 300
}
```

`servers` 是数组：宿主的 config schema v2 没有动态键对象，map 出不了表单。
map 形状不再接受；模板与表单都写数组。

| 键 | 规则 |
| --- | --- |
| `servers` | 数组；每项带 `name`，必须匹配 `[a-z0-9][a-z0-9_-]{0,63}` 且不重复。空数组合法；调用时报告可操作的错误。 |
| `transport` | `"http"` 或 `"stdio"`，必填。 |
| `url` | 仅 `http`：必填，只接受 http/https。 |
| `headers` | 仅 `http`：字符串对象，随每个请求发送；凭据放这里。表单里把它存成 JSON 对象字符串，解析器两种形状都收。保留头（`Content-Type`、`Accept`、`Mcp-Session-Id`、`MCP-Protocol-Version`）不能覆盖。 |
| `command` | 仅 `stdio`：必填，子进程可执行文件路径或 PATH 里的名字。 |
| `args` | 仅 `stdio`：字符串数组。 |
| `env` | 仅 `stdio`：字符串对象，追加/覆盖到子进程环境；凭据放这里。表单同样按 JSON 对象字符串处理。 |
| `timeout_ms` | 单次请求超时，1..=300000，缺省 30000。`mcp.call` 的 `timeout_ms` 参数可单次覆盖。 |
| `cache_ttl_s` | 工具清单缓存秒数，0..=86400，缺省 300；0 表示不缓存。 |

配置里的字符串也支持 `${secret:组.项}`（`secret` 系统组件的值），在加载配置时展开：
`headers` / `env` / `url` 里放凭据就不用把 key 明文写在 mcp 配置里。

```json
{ "servers": [{ "name": "gh", "transport": "http", "url": "https://example.com/mcp",
                "headers": { "Authorization": "Bearer ${secret:gh.key}" } }] }
```

组/项不存在时整次调用失败并点名，不会带着空凭据去连。

未知键会被 `configCheck` 点名为拼写错误，而不是静默忽略。`--check-config` 只做形状校验，不联网；
`${secret:组.项}` 与运行期走同一条展开路径（宿主在 configCheck 时也提供 `SVCD_PLUGIN_DIR`）；
找不到 secret 组件时表达式保持原样，由后续形状校验或实际连接暴露问题。保存期的回环校验由宿主 #615 负责，运行期由本包兜底（见下）。

配置表单（schema v2）展开 `servers` 数组和 `cache_ttl_s`；`headers` / `env` 用 text 字段编辑，
内容是 JSON 对象字符串（界面会遮挡）。运行期也接受手写的对象形状，但表单读取只认字符串，
所以对象形状的条目请用原文编辑器。编辑器入口见 plugin-manager#616。

## 能力

### `mcp.servers`

入参 `{}`，出参 `{ "servers": [{ "name", "transport", "timeout_ms" }], "cache_ttl_s": 300 }`；
只返回 server 标识与传输类型，不返回 URL/headers/env/command 等可能含凭据的字段。上层插件可用它把宿主已配置的 MCP server 分配给项目。

### `mcp.tools`

入参 `{ server, refresh? }`，出参：

```json
{ "tools": [ { "name": "search", "desc": "…", "inputSchema": { } } ] }
```

- 外部 `tools/list` 的分页 cursor 会全部走完（最多 128 页 / 10000 个工具）。
- 清单按 **(server, 鉴权指纹)** 缓存：指纹覆盖 url/command/args/env/headers，换 token、改 URL
  都会让旧清单失效；`refresh: true` 强制重取。缓存最多 32 个 server，按取回时间淘汰最旧。
- 缓存是进程内的，不落盘；重启组件即清空。

### `mcp.call`

入参 `{ server, tool, arguments, timeout_ms? }`；`arguments` 必填且必须是对象（工具无参数时传 `{}`）。
返回值是**解包后的能力值**，与宿主对插件回复的投影同规则：

1. `structuredContent` 非 null → 用它；
2. 单个 text 块能解析成 JSON → 给解析后的值，否则给字符串；
3. 多块 → `{ "content": [ … ] }`；
4. 空结果 → `null`。

外部工具的 `isError: true` 回**插件错误**（文本带 server 与 tool），不是成功值。

投影值序列化后超过 1 MiB（留 4 KiB 信封余量）时写 `$blob`，不截断：结果写在
`$SVCD_TEMP_DIR/incoming/` 下，由宿主物化到内容寻址存储。

## 回环拒绝

MCP server 不能是 svcd 自己。运行期检查：

- 注入的自监听地址：环境变量 `SVCD_SELF_BIND`（#615 定的名字），`host:port`；也接受 URL 或
  逗号/空白分隔的多个地址。
- 若目标 URL 的 host/port 命中该地址，且路径是 `/api/v1` 或 `/plugin-ui` 前缀，拒绝并点名
  server 与目标。**`/mcp` 面明确不算回环**（#1169 决定）；端口相同但路径是别的面不算回环；
  外部 server 恰好暴露同名 `flow.*` 工具不算回环。
- server 名命中保留 id（`svc`、`svcd`、`mcp`）时拒绝；`local` 不是保留名。
- 没有注入地址时无法知道宿主端口，运行期不凭空猜；保存期校验（#615）仍是第一道闸。

## 凭据

- 凭据只放在本包配置：HTTP 用 `headers`，stdio 用 `env`。**永远不进 flow 定义**，包不落第二份。
- `config.schema.json` 的 `secret` 只是界面遮挡，不是保密边界；`GET /config`、导出备份、
  `editconfig --print` 都是明文。
- 日志与错误文本不回显 header/env 的值；错误只点名该改哪个配置键。

## 失败类别

| 情况 | 文本里有什么 |
| --- | --- |
| server 未配置 | server 名 + 已配置列表 + 去 `servers` 加一条 |
| server 名是保留 id | 名字 + 改名 |
| 回环 | server + 目标 URL + “不能是 svcd 自己” |
| 鉴权失败（401/403） | server + 状态码 + 该 server 项的 `headers` |
| 超时 | server + tool（如适用）+ 毫秒数 + 调大 `timeout_ms` |
| 取消 | server + tool（如适用）+ `cancelled`；会话保留，可继续调用 |
| 未知工具 | server + tool + `mcp.tools` 提示 |
| 外部工具 isError | server + tool + 外部文本 |
| 协议错误 | server + 哪个响应不合法（非 JSON、缺 content、SSE 提前结束等） |
| 结果过大但无 temp | 写 blob 失败原因 |
| 配置错误 | JSON 路径 + 允许键 + 改 `config` 后重启 |

不使用空成功：任何一类都回 `ToolOutcome::Error`，flow step 记 `ImplementationError`。

## 并发与取消

- **按 server 独立串行**：组件以 `ParallelPlugin` 提供服务；不同 server 可并行，同一 server
  内 `mcp.tools` 与 `mcp.call` 共享一个串行执行队列（同一 MCP 会话不并发、stdio 单 receiver
  不抢回复）。`mcp.servers` 与 `status` 查询不等待正在进行的调用；配置重读与并发的
  session 更新由每个 server 的状态锁保护。
- **超时/取消不丢会话**：请求超时或显式取消不回收会话，保留 `Mcp-Session-Id` 和 stdio
  子进程；只有传输/协议失效、组件停止或配置变更才重建/关闭。配置指纹仍覆盖 `timeout_ms`，
  改超时会换会话。
- **尽力取消**：超时或收到取消（`notifications/cancelled`）时向上游当前请求发
  `notifications/cancelled`（HTTP 与 stdio 都发，带原请求 id 与原因），迟到响应丢弃；
  同一会话的后续调用照常可用。
- **关闭**：HTTP 会话关闭时尽力发带认证头与 `Mcp-Session-Id` 的 `DELETE`（容忍
  204/404/405，不走会握手的普通请求）；stdio 关闭仍杀子进程。

## 传输

- **Streamable HTTP**（主路径）：每个 JSON-RPC 消息一个 POST；`Accept: application/json,
  text/event-stream`；响应是 SSE 时读到带本请求 id 的 `message` 事件为止；`initialize` /
  `notifications/initialized` 握手，`Mcp-Session-Id` 与会话过期后的单次重连；`tools/list`
  分页；`tools/call`。请求在独立线程用 `ureq` 完成，调用线程轮询取消令牌与截止时间；
  超时/取消发通知后等该请求返回（迟到结果丢弃）再释放该 server 的槽位。
- **stdio**（第二传输）：子进程 + 换行分帧，同一套握手；stderr 继承给宿主日志；会话关闭
  （组件正常停止、配置变更或传输失效）或退出时杀子进程；请求超时/取消只发取消通知，
  子进程保留；SIGKILL 由宿主杀进程组回收。不把聊天级通知当作回复；响应按 id 匹配，
  超时后的迟到 id 会被跳过。

## 平台

`.plugin.json` 与其它 Rust 插件一致，出七份包：

`x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`、
`armv7-unknown-linux-musleabihf`、`x86_64-unknown-linux-gnu`、
`x86_64-pc-windows-msvc`、`aarch64-apple-darwin`、`x86_64-apple-darwin`。

macOS 是两份按架构分的包，**不是 universal2**：插件工程的 `.plugin.json` 只接受三元组，出不了
`universal2-apple-darwin`。宿主的预装矩阵若按 universal2 找包，会按缺包回退手动/商店安装；
不会发一个在另一半 mac 上跑不起来的包。Linux 侧没有 `aarch64-unknown-linux-gnu` 的交叉工具链
（`tools/cross-env.sh` 只覆盖 musl），所以 gnu 只出 x86_64。

## 实现记录与取舍

- **同步 HTTP + 轻量 SSE 读取，而不是官方 `rmcp`**：`svcd-plugin` 的 `ParallelPlugin::call`
  在同步 worker 线程里跑，`rmcp` 是 tokio/async；引整套 async 运行时只为一个出站客户端不
  划算，也把七平台交叉编译的面放大。这里用 `ureq`（仓库已有先例）承担 HTTP/TLS，SSE 只按
  事件流读 `event:`/`data:` 行——正是票面允许的回退路径。stdin/stdout 分帧、握手、分页、
  缓存、并发队列、取消通知与失败分类都有测试。
- **结果投影在包里做一遍**：SDK 的 `ToolOutcome` 只有 text/blob，没有 `structuredContent`；
  把投影值序列化回文本，宿主按同一条规则解析，得到与外部结果一致的能力值。
- **能力 effect**：`mcp.servers` 与 `mcp.tools` 声明为 `read`，`mcp.call` 声明为 `write`/非幂等；
  flow 只按 manifest 的 effect 决定缓存/重试，`mcp.tools` 仅刷新本包工具清单缓存。
- **servers 是数组**：v2 表单没有动态 map 键，所以列表用数组、每项带 `name`；map
  形状会被 configCheck 拒绝。
- **headers/env 在表单里是 JSON 文本**：v2 没有动态键对象，凭据字段用 text + 遮挡表示；
  解析器同时接受原生对象。

## 开发

```sh
cd plugins/mcp
cargo test          # 单元 + 集成（stub Streamable HTTP server、stub stdio server）
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```

打包与安装验收（在仓库根）：

```sh
plugin-tools build plugins/mcp --platform x86_64-unknown-linux-gnu   # 或按 CI 的平台矩阵
plugin verify dist/mcp-*-<target>.spk
plugin install dist/mcp-*-<target>.spk --core
```

集成测试用两个 stub server：`tests/support/mod.rs` 里每个请求一个线程的 HTTP server，和
`src/bin/stub_stdio.rs` 这个真实的 stdio 子进程（可写协议日志）。它们覆盖正常、未知
server/tool、鉴权、超时、取消通知与迟到响应、会话复用/`DELETE`、不同 server 并行与同
server 串行、体积超限、回环、SSE、分页与 `refresh`。

## 已知限制

- 不做 OAuth 授权流程；需要 OAuth 的 server 由用户把静态 token 放进 `headers`。
- 不支持 server → client 的 sampling / roots / elicitation 请求；遇到时回 JSON-RPC `-32601`，
  不阻塞调用。
- 工具清单缓存是进程内、按 server 名 + 指纹；多实例宿主各有一份。
- 超过 64 MiB 的单个响应直接报错，不物化（宿主帧与内存边界；1 MiB 以上走 blob）。
- HTTP 请求超时或取消时，底层阻塞读可能要等到上游返回或读超时才结束；这期间该 server
  的执行槽仍被占用，同一 server 的下一个 `mcp.tools` / `mcp.call` 会等待（不同 server 不受
  影响）。stdio 由独立读线程接收，取消后可立即复用会话。

## 0.1.7

- `tools/list` 投影结果保留 `annotations`（如 `readOnlyHint`），供上层 agent 分类只读/写工具。

## 0.1.10

- 按 server 独立串行执行：不同 server 并行，同一 server 的 `mcp.tools` 与 `mcp.call` 排队，
  `mcp.servers` 与 `status` 不被长调用阻塞。
- 请求超时/取消不再回收 MCP 会话（保留 `Mcp-Session-Id` 与 stdio 子进程）；HTTP 会话关闭时
  尽力发带认证头与 `Mcp-Session-Id` 的 `DELETE`。
- 实现尽力取消：超时或 `notifications/cancelled` 时向上游发 MCP `notifications/cancelled`
  （HTTP 与 stdio），迟到响应丢弃，迟到 id 跳过。
