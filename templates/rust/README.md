# __NAME__ — Rust 插件模板

只写核心逻辑：协议、并发、就绪探针、MCP 返回形状、取消令牌都在 `sdk/rust` 里。

## 布局

```
package/                  ← 打包根。里面有什么，包里就有什么（packer 不做过滤）
├── manifest.json         ← 手写；schema 为 1，id 是 ASCII 身份，name 是显示名
├── payload/bin/          ← cargo 产物落到这里（git 忽略）
└── payload/web/          ← 可选 UI，宿主反代到 /plugin-ui/<id>/
src/main.rs               ← 你的代码
```

`manifest.json` 的字段分工，记这一条就够：

- `id` 是身份：`[a-z0-9][a-z0-9_-]{0,63}`，不能是 `svc`。安装目录、日志、`<id>.<能力>` 工具名、
  `/plugin-ui/<id>/` 都用它，所以只能 ASCII；模板里默认就是项目名，不写时打包器也取项目目录名。
- `name` 只是显示名：任意 UTF-8，想写中文就写中文，留空则等于 `id`。
- `capabilities[].outputSchema` 可选：只做声明与 MCP `tools/list` 投影，不做运行期校验
  （不写 = 未声明，`{}` = 任意）。本模板的 `stats` 返回 JSON，所以给了一个真实的对象 schema。
- `icons` 可选：`{"png"|"ico"|"icns": "<包内路径>"}`；`plugin-tools build` 会先校验文件存在且非空。
- `platform` / `files[]` / `signature.json` 由打包器盖章，源清单里不要写。

`build.json` 里的 `{name}` 展开成插件 **id**（不是显示名），默认等于项目名；把 `id` 改成
别的值时，记得同步 `command` 与 `artifact` 里的路径。

源码必须留在 `package/` 之外。`plugin bundle` 会无差别递归整个目录，放进去的
`src/`、`Cargo.toml`、`target/` 都会被打进 `.spk`。

创建工程时（`plugin-tools template` 或 core 组件 `template.create`）会把模板仓库的
`sdk/rust/` 复制到工程内的 `sdk/rust/`，并把 `Cargo.toml` 改成 `path = "sdk/rust"`，
所以工程在仓库外也能独立构建；模板源目录本身仍写 `../../sdk/rust`，由生成步骤改写。

## 协议 3：一条管道上的调用、推送与 raw

模板的 `manifest.json` 写 `"protocol": 3`，`src/main.rs` 用 `multiplex::serve`。帧格式是
`u32 len | u32 stream_id | payload`：

- **stream 0** 还是那套 JSON-RPC：`svcd.ping`、`svcd.status`、`svcd.shutdown`、`tools/call`、
  `notifications/*`。宿主在 stream 0 上发 ping，插件在同一条流上回；SSE 与 `/ws` 都从这里来。
- **stream ≥ 1** 是不透明字节，宿主按 stream 配给 `/raw` 的 WebSocket 订阅者。插件永远不知道
  谁在订阅，只知道「从哪条 stream 收到了帧」——所以回帧就用收到的那条 stream。

插件作者只实现两个 trait：`Plugin`（能力）与 `RawPlugin`（`raw` / `raw_closed`）。

写侧不会把读循环拖住：`Streams::send(stream, bytes)` 进有界写队列，满了返回
`SendError::Busy`（重试或丢，别阻塞）；超过上限的帧在写头之前就被拒，不会出现半帧。
上限：stream 0 是 1 MiB（宿主 `CALL_FRAME_MAX`）；raw 默认 1 MiB（`ws_raw_max_bytes`），
宿主调大过就用 `multiplex::serve_with(..., Limits { raw_frame_max, .. })`。

**关流走控制流。** stream `0xFFFFFFFF` 带 `{"op":"close","stream":N}`：订阅者离开时宿主发给
插件（`raw_closed`），插件也能用 `Streams::close(stream)` 主动结束一条流——模板收完一帧、
回完三帧后就 close，页面的 WebSocket 会收到 1000 关闭。close 之后这条流立刻拒后续帧，
往死流写的迟到数据会被宿主回一个 close，而不是静默丢掉。

C / shell / PowerShell 模板仍只支持协议 1 的 JSON 线；raw 只有 Rust SDK 有。

Rust SDK 的服务入口（`serve` / `serve_parallel` / `multiplex::serve*`）在启动时把宿主给的
协议 stdio 复制为私有、不可继承的句柄，并把公共 stdin/stdout 改为惰性流（stdout 指向 stderr）；
子进程不会再继承协议，业务 `println!` 也不会污染协议。日志仍走 stderr；`oneshot`/能力 hook
的 stdin/stdout 契约不变。其他语言 SDK 仍直接使用标准流，迁移前需自行断开子进程 stdio。

## 命令（在仓库根或插件目录内都行）

```bash
plugin-tools template <name> --lang rust --ui web   # 只创建项目（--ui headerless 不带页面）
plugin-tools build                                 # 构建 + 打包（默认本机三元组，未签名）
plugin-tools build --platform aarch64-unknown-linux-musl
plugin-tools build --key ~/.svcd-dev/dev.pem       # 打成签名包
plugin-tools dev                    # 打包 + 安装 + 启动
plugin-tools check dist/<id>-<version>-<triple>.spk
cargo test                                   # 清单与代码的能力清单是否一致
```

`plugin bundle` 需要一把签名钥；默认用 `~/.svcd-dev/dev.pem`（`plugin-tools devkey` 生成一次），
也可以用 `--key` 指定。

多平台构建会执行 `cargo build --target <triple>`；先 `rustup target add <triple>`，
musl 目标还要链接器 —— 仓库里的 `tools/cross/install.sh <triple>` 会下 musl.cc 的工具链
并把 `CARGO_TARGET_<TRIPLE>_LINKER`、`CC`、`PATH` 一并准备好（CI 里写 `$GITHUB_ENV` /
`$GITHUB_PATH`，本地打印 `export` 行）。模板自带的 workflow 已经在 musl 平台上调它。

## 验证（当前实现的两个限制）

`plugin verify` 目前做两件超出"包自洽性"的判断，都会挡流水线：

1. **要求签名钥在 `trust.d`** —— 本机先跑一次 `svc trust add ~/.svcd-dev/dev.pub` 才验得过；
   CI runner 上没有 trust.d，所以门禁里要先导入发布公钥。
2. **要求 `manifest.platform` 等于本机三元组** —— `platform mismatch: package aarch64-…, host x86_64-…`。
   也就是**交叉产物在本机验不了**，而 x86 runner 恰恰要产出并验证 aarch64 / Windows 包。

这两条都要放宽成"只报事实、不判结论"：输出 `platform` 与 `signature.state`，另给
`--expect-platform <triple>` 与 `--require-trust` 让调用方自己决定严格程度。在那之前，
`plugin-tools check` 只对本机三元组的包有效。


## 开发机前置

```toml
# svcd.conf —— 仅开发机，改完重启 svcd
allow_insecure_install = on
```

本地包用开发钥签名，开发钥不在 `trust.d` 里，靠这个开关放行。**生产机器不要开。**

## 七个会咬人的点

1. `package/` 是唯一打包根，packer 不过滤任何文件。
2. `.spk` 必须输出到打包根之外，否则 packer 直接拒绝。
3. 包内脚本不许自建日志文件，一律写 stderr——svcd 接走后按 1 MiB 轮转。
4. 插件默认常驻；无通道插件（`ready: exec` / `port`）可以写 `"remain_after_exit": true` 声明一次性——`exec` 成功退出 0 后保持 `running`、`pid` 为空，`plugin start` 重跑；不能和 `lifecycle.started` 同用。跑一次的动作优先用 `lifecycle.start` 或 `capabilities[].hook`；现有七个插件都不是一次性。
5. 首装默认不自启，装完必须 `plugin start`（`plugin-tools dev` 已代做）。
6. 含 `.ko` 的包必须声明 `--compat <device>`，否则验包拒。
7. `capabilities` 只在 `ready: "notify"` 时可用；改成 `exec` 就要把能力清单一起删。
