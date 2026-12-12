# Turso

把 [Turso Database](https://github.com/tursodatabase/turso)（原 libSQL / limbo，
SQLite 兼容的嵌入式数据库）包成 svcd 插件：用 `sql` 执行语句，用 `tables` /
`describe` / `info` 看结构和库状态。

- 引擎是 Turso 官方的 `tursodb` CLI，随包分发在 `payload/bin/`，宿主不需要预装
  SQLite、Python 或任何运行时。
- 数据库文件默认落在插件的 `data/` 目录（`main.db`），**升级/重装版本不会丢**；
  也可以把 `db` 配成绝对路径，或调用时用 `database` 参数临时换库。
- 插件本身是 Rust 协议壳，**不常驻数据库连接**：每次调用起一个 `tursodb`
  子进程，跑完就退。这样插件崩溃、升级都不会留下半写的事务或 WAL。

## 平台

| 平台 | 状态 | 说明 |
| --- | --- | --- |
| `x86_64-unknown-linux-gnu` | 支持 | 官方 `tursodb`，glibc |
| `aarch64-unknown-linux-gnu` | 支持 | 官方 `tursodb`，ARM64 glibc |
| `x86_64-pc-windows-msvc` | 支持 | 官方 `tursodb.exe` |
| `x86_64-apple-darwin` | 支持 | macOS Intel |
| `aarch64-apple-darwin` | 支持 | macOS Apple Silicon |
| musl（`x86_64` / `aarch64`）、armv7 | 不支持 | Turso 官方只发 gnu / macOS / Windows 包，musl 与 armv7 要从源码编 |

包内 Turso 固定为 `0.8.4`，每个平台的官方归档都在构建时校验 SHA-256。

## 配置

`package/config/config.json` 是模板，控制台按 `config.schema.json` 渲染表单：

| 键 | 默认 | 说明 |
| --- | --- | --- |
| `db` | `main.db` | 数据库文件。相对路径从 `<plugin>/data` 解析，绝对路径原样使用 |
| `format` | `list` | `tursodb` 的结果排版：`list`（`a|b`）、`pretty`（框线表格）、`line`（每列一行） |
| `timeout` | `30` | 单条 SQL 的墙钟上限（1..300 秒），超时进程被终止 |

改配置后重启插件生效；保存前宿主会用 `--check-config` 校验：配置能解析、
`tursodb` 在包里找得到。

## 能力

服务模式和 tool 模式共用同一套实现；tool 模式由宿主起一次短命进程
（`turso <capability>`，参数走 stdin），服务模式走常驻协议循环。

### `sql`

```json
{ "sql": "SELECT id, name FROM users ORDER BY id", "format": "pretty" }
```

返回 `tursodb` 的文本输出（不做二次 JSON 包装）。写语句也一样：

```json
{ "sql": "CREATE TABLE users(id INTEGER PRIMARY KEY, name TEXT); INSERT INTO users(name) VALUES('alice');" }
```

可选参数：`format`（`list` / `pretty` / `line`，覆盖配置）、`database`（临时换库）。

### `tables`

列出当前库里的表和视图：

```json
{}
```

### `describe`

看一张表的列定义，表名只接受字母、数字、下划线：

```json
{ "table": "users" }
```

### `info`

引擎版本、数据库路径、文件大小、表数量：

```json
{}
```

## 构建

在目标平台（或对应的 CI runner）上、仓库根目录：

```bash
cd plugins/turso
plugin-tools build --platform x86_64-unknown-linux-gnu --key ~/.svcd-dev/dev.pem
plugin-tools check dist/turso-0.1.0-x86_64-unknown-linux-gnu.spk
```

`build.sh` 从 Turso `v0.8.4` release 下载当前平台的归档到 `out/turso-cache/`，
校验 SHA-256 后把 `tursodb` 放进 `package/payload/bin/`，再把 MIT 许可证全文
放到 `package/payload/licenses/TURSO-LICENSE.md`；随后编译本仓库的 Rust 壳。

- 归档约 8–10 MB，首次构建需要联网；重复构建命中缓存，不会重下。
- `aarch64-unknown-linux-gnu` 在 x86_64 上交叉编译壳子需要
  `aarch64-linux-gnu-gcc`；引擎本身就是官方 ARM64 包，不参与编译。
- macOS 的包在 `macos-15` runner 上构建；Windows 的 zip 解压优先用 `unzip`，
  没有就退到 PowerShell `Expand-Archive`（Git Bash 的 GNU tar 不认 zip，
  也会把 `D:/...` 当成远程主机）。

## 安装和打开

```bash
plugin install dist/turso-0.1.0-x86_64-unknown-linux-gnu.spk
plugin start turso
svc logs turso --lines 100
```

没有页面，`capabilities` 在控制台的“能力”页逐个调用即可；tool 模式不用先
`plugin start`，宿主会直接起一次短命进程。

## 说明与限制

- **服务模式并行**：Turso 是 `ParallelPlugin`（`serve_parallel`），能力体外面没有插件级
  互斥锁，4 个 worker 可以同时跑 4 条调用；不同 db 完全独立，各自起 `tursodb` 进程、
  各自文件锁，不会互相排队。队列深度 64，满了返回 `-32603`。
- **同一 db 串行**：`tursodb` 对数据库文件是**独占**锁（连两个读都会报
  `File is locked by another process`），所以插件按 db 路径加一把自己的锁：同一个库的
  调用排队，不同库继续并行。排队也看取消令牌和 `timeout`，不会无限等。
- **tool 模式串行**：清单里 `concurrent: false`，宿主会把同一个包的 hook 调用串行化；
  每次调用仍是独立进程，跑完就退。
- **取消**：宿主调用超时（或主动取消）会发 `notifications/cancelled`；插件收到后直接
  杀掉这次调用的 `tursodb` 子进程并返回 `the call was cancelled`，不会留一个跑满
  `timeout` 的引擎进程。
- **临时目录**：`tursodb` 的大排序/连接会往 `TMP` 写临时文件；插件把
  `TMP`/`TEMP`/`TMPDIR` 指到 `<plugin>/data/tmp`，因为 hook 环境是清空的（Windows 只留
  `SystemRoot`/`WINDIR`），系统临时目录在那边不可写。
- **大结果**：单帧 1 MiB。`SELECT` 返回很大的结果集时用 `LIMIT` 分页，或把结果
  写成文件再用其它插件读取；插件目前不产出 `$blob`。
- **没有权限模型**：数据库文件的权限就是这次调用的权限，插件不区分读写用户；
  需要只读时把文件权限设成只读，或用 `turso` 之外的只读副本。
- **不联网**：插件不开端口、不调 Turso 云；`tursodb` 只操作本地文件。
- 引擎升级要改 `build.sh` 里的 `TURSO_VERSION` 与各平台 SHA-256，并重跑一次
  五个平台的构建验证。

## 许可

本插件（协议壳）MIT。包内的 `tursodb` 来自 Turso Database，同样 MIT，
许可证全文随包放在 `payload/licenses/TURSO-LICENSE.md`。
