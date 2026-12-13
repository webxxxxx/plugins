# Turso

把 [Turso Database](https://github.com/tursodatabase/turso)（原 libSQL / limbo，
SQLite 兼容的嵌入式数据库）包成 svcd 插件：用 `sql` 执行语句，用 `tables` /
`describe` / `info` 看结构和库状态，还带一个网页版的数据库查看器（左侧表和
视图、右侧分页表格、底部 SQL 控制台）。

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

### `rows`

按页取一张表（或视图）的行，返回 JSON 而不是排版文本，网页查看器就是用这个
画表格的：

```json
{ "table": "users", "limit": 100, "offset": 200 }
```

```json
{ "columns": ["id", "name"], "rows": [[1, "alice"], [2, null]], "total": 3, "limit": 100, "offset": 0 }
```

- 行由 SQLite 自己序列化（`json_group_array(json_array(...))`），所以字符串里
  带 `|` 不会串列，数字/`NULL` 保持类型；`total` 是这张表的总行数，供翻页；
- BLOB 在 JSON 里放不下，显示成 `[blob N bytes]`；需要内容就自己用 `sql`
  配合 `hex()` 取；
- `limit` 1..1000（默认 100），`offset` ≥ 0；表名只接受字母、数字、下划线，
  和 `describe` 一致；
- 每一行还带一个 `rowid`（放在 `rowids` 里，和 `rows` 一一对应），`editable`
  说明这张表能不能就地改；取不到 rowid 时返回空 `rowids` 和 `editable: false`。

### `databases`

列出查看器能切过去的库：插件 `data/` 下的 `.db` / `.sqlite` / `.sqlite3`（最多两
层，跳过 `tmp/`），再加上配置里那个库（它在 data 外面时就给绝对路径）：

```json
{ "default": "main.db", "data_dir": "/…/turso/data", "databases": [{ "file": "main.db", "path": "…", "size": 8192 }] }
```

`file` 就是其它能力 `database` 参数要的值：相对路径从 data 目录解析，绝对路径
原样使用。

### `update_row`

按 rowid 改一行的若干列：

```json
{ "table": "users", "rowid": 2, "changes": { "name": "bob", "score": null } }
→ { "table": "users", "rowid": 2, "updated": 1 }
```

值只能是字符串、数字、布尔或 `null`：插件把它转成 SQL 字面量（字符串里的 `'` 会
写成 `''`），列名按标识符引用，所以值里带 `;`、引号或注释也只是一段文本。列必须
已经存在，否则报错而不是悄悄拼出一个新赋值。`updated` 是 `changes()` 的结果。

### `insert_row`

```json
{ "table": "users", "values": { "name": "carol", "score": 3.5 } }
→ { "table": "users", "rowid": 3 }
```

`values` 省略或为空时插入一行默认值（`INSERT INTO t DEFAULT VALUES`），返回
`last_insert_rowid()`。NOT NULL 且没有默认值的列必须给值，否则引擎自己报错。

### `delete_row`

```json
{ "table": "users", "rowid": 2 }
→ { "table": "users", "rowid": 2, "deleted": 1 }
```

### `query`

执行一条 SELECT，把结果按 JSON 返回，查看器直接画成表格：

```json
{ "sql": "SELECT round, count(*) AS n FROM poster_rounds GROUP BY round", "limit": 200 }
→ { "columns": ["round", "n"], "rows": [[1, 12], [2, 8]], "limit": 200, "offset": 0 }
```

- 只接受单条 SELECT（可以带 `WITH`）：语句会被包成 `SELECT * FROM (<sql>)`，
  `INSERT`/`UPDATE`/`CREATE` 或分号拼起来的脚本都会在包装层报语法错误，所以
  不会出现「跑两遍」；
- 列名来自一次 `LIMIT 1` 的 `pretty` 探测（SQLite 没有通用的一行转 JSON 的
  函数），探测没有行时返回 `columns: []` 和 `empty: true`；
- **单表 SELECT 可以改**：没有 `DISTINCT`、聚合、JOIN、`GROUP BY` 的
  `SELECT … FROM <表> [WHERE|ORDER BY|LIMIT]` 会被改写成
  `SELECT rowid, … FROM <表> …`，返回 `rowids`、`editable: true` 和基表名
  `table`，查看器因此能直接改/删查询结果里的行；
- 其它查询（多表、聚合、视图、`WITH`）取不到 rowid：`rowids: null`、
  `editable: false`，只读；
- `limit` 1..1000（默认 200）。

## 网页查看器

插件声明了 `ui: web`，控制台里打开这个插件的界面就是查看器：

- 右上「数据库」下拉列出 `databases` 找到的库（带文件大小），选一个就切过去；
  最后一项「自定义路径…」可以填绝对路径，或 data 目录下的相对路径。选择记在
  `localStorage`，刷新页面还在。
- 左栏列出表和视图，可以按名字筛选；默认选中上次看的那张。
- 右栏是分页表格：列头带 `describe` 拿到的类型，`NULL` 灰斜体、
  `[blob N bytes]` 也是灰的，单元格悬停能看完整长文本；每页 50/100/200 行，
  底部显示 `当前页 / 总页数`。
- **改行**：双击单元格进入编辑，`Enter` 保存、`Esc` 取消，输入 `NULL` 置空；
  数字列填非数字会先在本地拦下（不然 SQLite 只回一句 datatype mismatch）。
  行尾「删除」删整行（会弹确认），工具栏「＋ 新增行」弹出按列生成的表单，
  留空的列用默认值、`NULL` 表示空值。改/增/删都是真写库，走的分别是
  `update_row` / `insert_row` / `delete_row`。
- **查询**：底部 SQL 控制台 `Ctrl/⌘ + Enter` 或点「运行」；`SELECT`/`WITH`
  的结果**直接画到上面的表格里**（标题变成「查询结果」）。单表查询的结果同样
  能双击改、行尾删（改完自动重跑这条 SQL，免得 `WHERE`/`ORDER BY` 变了还显示
  旧值）；多表/聚合/视图的查询只读，会写明原因。回到左侧点表就切回整表视图；
  其它语句（DDL/DML）按 `pretty` 排版显示在输出面板里，写语句执行后会刷新
  表列表、当前页和库大小。
- 「结构」按钮把当前表的 `describe` 结果打到输出面板；输出面板右上角「关闭」
  可以收起来。

页面没有自己的 HTTP 服务，走宿主反代的 `/plugin-ui/<id>/<token>/`，能力调用
走同目录的 `./rpc`；`plugin-ui.mjs` 是 `sdk/web/` 的 vendor 副本，用
`plugin-tools sync` 刷新。数据库文件始终留在宿主，浏览器只拿当前这一页的行。

## 构建

在目标平台（或对应的 CI runner）上、仓库根目录：

```bash
cd plugins/turso
plugin-tools build --platform x86_64-unknown-linux-gnu --key ~/.svcd-dev/dev.pem
plugin-tools check dist/turso-0.4.0-x86_64-unknown-linux-gnu.spk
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
plugin install dist/turso-0.4.0-x86_64-unknown-linux-gnu.spk
plugin start turso
svc logs turso --lines 100
```

网页查看器在控制台的插件卡片上点「打开界面」即可（见上一节）；不改页面的
话，`capabilities` 也能在“能力”页逐个调用。tool 模式不用先 `plugin start`，
宿主会直接起一次短命进程。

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
