# plugin-store — 插件商店

一个 Rust 插件：读取 CI 生成的富目录 `docs/plugins.json`（读不到时回退 `docs/plugins.md`），只显示当前设备平台可安装的包，支持按名称搜索、每页 50 个、下载后安装。

## 界面

- 设备平台与 device id 来自宿主 GET /api/v1/compat（plugin-manager 的同一份 HostFacts）；
  只显示 platform 精确匹配的包，没有「全部平台」开关。
- 包名带 device 标识时按 device 过滤：优先解析文件名
  <id>-<version>-<platform>-<device>.spk 的平台后后缀（`id` 是插件的 ASCII 身份；`name` 只是显示名），也兼容 device 放在包名/文件名
  version 两侧的写法；只有宿主的 device id 相同才显示，无标识视为该 platform 的通用包。
  当前 docs 生成器也已支持平台后的 device 后缀，避免设备包在列表里被丢掉。
- **同一插件同一版本的两个包是一行，不是两行**（#350）：设备包与通用包共用一个 `id`、一个版本号，宿主也只有一个安装槽，所以 `variants` 折进同一行的下拉里（「通用」/「sr6110 专用」）。默认选中哪个：宿主报的已装变体优先（`GET /api/v1/services` 每行的 `devices`，就是清单的 `compat.devices`），其次是操作员刚选的，再次是本机 device 对应的包，最后是通用包；换变体等于用另一个包重装同一个槽。目录里同名同版本的另一行会因此消失。
- 每页固定 50 条；搜索只匹配插件名，输入即筛（250 ms 防抖）。
- 已安装版本低于目录版本时，操作列显示「升级」；相同或更高时显示「已安装」并禁用。名字后面只在装了**别的**版本时标「已安装 x.y.z」，与目录同版本时不再重复标（操作列已经说明）。
- 插件商店自己也在列表里，带「自己」标记。它的「升级」会下载自己的新包并交给宿主替换：宿主停掉旧进程后由页面启动新版本并自动刷新。升级期间本页的安装任务会随旧进程消失，其他标签页会收到任务清空。
- 列表来自本地缓存或内置快照，启动后先在后台刷新；「刷新列表」只触发后台任务，不会卡住页面。
- 顶部状态通知（列表已更新、刷新失败、安装结果等）最多 10 秒后自动消失，不会一直占着页面。
- 安装按钮先由插件下载 .spk 到数据目录，再通过宿主现成的 API 安装并启动：

      package_blob  ->  宿主把文件变成 $blob
      GET  /api/v1/disk?id={id}           装之前问空间（旧版占用 + 新包大小）
      GET  /api/v1/blobs/{id}             取回字节
      DELETE /api/v1/blobs/{id}           字节到手后立刻释放宿主那份
      POST /api/v1/plugins                与 management 页面相同的安装入口
      POST /api/v1/services/{id}/start    首装不自启，装完启动

  插件不调 CLI、不自起 HTTP、不碰宿主 socket；签名和平台校验仍由 svcd 完成。
- **装到哪个目录不弹框**：只有一份插件根（或就只有默认根）时没有可选项；多根时宿主自己按
  「装得下且剩余空间最小」挑（svcd 的 `plugins_dir` 列表）。页面从不提示选路径。
- **唯一会弹的框是空间不够**（升级时新版都放不下，只能先卸载旧版）：文案固定为
  「空间不够，需要先卸载旧版再安装 / 升级时旧版还在，新版 X 放不进来：现在空闲 Y，
  旧版还占 Z，卸载旧版后可用空间约 F，再安装新版；建议先导出备份，如果升级失败，
  重新上传安装。」三个按钮：取消、导出、卸载并安装。导出走 `GET /api/v1/export/{id}/spk`，
  由宿主流式生成下载（不占设备磁盘）；卸载并安装先 `DELETE /api/v1/plugins/{id}`（不 purge，
  配置保留）再走正常安装。`GET /api/v1/disk?id=` 的 `plugin.bytes` 是旧版占用，
  `freeBytes` 是那一卷的空闲；旧版已经算在已用空间里，所以升级只要 `freeBytes >= 新包`
  就直接装（宿主把旧版挪到一边保留回滚）；只有 `freeBytes < 新包` 但
  `freeBytes + 旧版 >= 新包` 才弹，卸载也装不下则直接报「空间不够」。

## 详情

- 列表优先读 `docs/plugins.json`（和 `docs/plugins.md` 同一份 CI 产物），读不到时回退 Markdown。JSON 行可带 `icon`、`name`（显示名）、`desc`、`ui`、`author`、`publisher`、`homepage`、`detailUrl`、`license`；老目录没有这些字段也能照常列出和安装。
- 图标取包清单的 `icons`（优先 `png`，其次 `svg`），发布 CI 复制到 `docs/icons/`，目录里写相对路径。没有图标时按 `ui` 选内置默认图：有网页/GUI 用 `default-ui.svg`，无 UI 用 `default-headless.svg`；默认图也加载失败才显示插件名首字母。
- 点行或「详情」打开详情：显示名、id/版本/平台/变体、作者、发布者、许可和详细说明。发布者来自签名 key 的归属，安装时宿主仍验签。
- 「项目主页」「问题反馈」在详情头部，不跟着长说明滚下去；问题反馈按 `homepage`（没有就退回发布包下载地址）推导出 GitHub 仓库的 `/issues`，非 GitHub 或没有仓库信息时不显示。
- 工具栏可按「全部 / 已安装 / 未安装」筛选。筛选在页面里做：先读完目录再分页，页码和「共 N 个」按筛选后的结果算，不会只筛当前页。窄屏下每个插件是一张独立卡片（各自的圆角、描边、投影），版本/大小/平台各占一行，详情与安装按钮占满一行，不再需要横向滚动。
- 详细说明由插件进程抓取 `detailUrl`：只允许 https；解析到私网/环回/链路本地地址一律拒绝；最多 3 次重定向且每次重查；响应最多 256 KiB、连接 5s/读取 10s；只接受 Markdown/纯文本，HTML 页面拒绝。结果缓存 1 小时，失败时用上一次成功的缓存并标注。
- Markdown 在页面里按白名单用 DOM 构造渲染：原始 HTML 只当文本，链接只留 http(s)、新标签打开，图片只留 https；不使用 `innerHTML`。
- 没有 `detailUrl` 的插件不显示说明区；抓取失败显示错误。说明过长被截断时提示去看「项目主页」。

## 数据与下载

列表有两个来源，由配置里的 `catalog_source` 选优先级：GitHub 的 `docs/plugins.md`
（下面那串地址）或七牛空间根目录的 `index.json`（`qiniu_base`）。选中的先问，另一个排在它后面
当兜底——所以 `qiniu_base` 写错或 GitHub 不可达时，商店退化到另一份列表，而不是变成空页。

GitHub 这份的地址按顺序尝试，取**第一个不比手里这份旧**的：

1. https://raw.githubusercontent.com/webxxxxx/plugins/main/docs/plugins.md
2. https://raw.githack.com/webxxxxx/plugins/main/docs/plugins.md
3. https://cdn.statically.io/gh/webxxxxx/plugins/main/docs/plugins.md
4. https://cdn.jsdelivr.net/gh/webxxxxx/plugins@main/docs/plugins.md
5. https://fastly.jsdelivr.net/gh/webxxxxx/plugins@main/docs/plugins.md
6. https://gcore.jsdelivr.net/gh/webxxxxx/plugins@main/docs/plugins.md
7. https://github.com/webxxxxx/plugins/raw/refs/heads/main/docs/plugins.md

raw 排第一：它给的就是分支当前内容，没有配额。2、3 是两个无状态的 raw 代理，GitHub 不通时
它们通常还能用。jsDelivr 放在最后：它的分支地址按 `max-age=604800` 缓存一周，实测即便发布
流程调了 `purge.jsdelivr.net` 清理，它仍可能继续发一周前的表（有时干脆 301 回 raw）——
留着它只是「别的源全都不通时至少还有一份旧表」。

插件侧还有两道保险：请求带 `Cache-Control` / `Pragma: no-cache`；抓回来的表如果每一行都
不比手里这份新（`catalog::is_older`，按 `x.y.z` 数值比较），就跳过这个源去问下一个，
全都不行才报「返回的列表比当前这份旧」。所以镜像再旧也只会让列表停在较新的那一份上。

不用 GitHub Releases API 当数据源：它和 raw 是同一张网（不通的时候一起不通，不解决可达性），
未认证调用还有每小时 60 次的配额，而 `docs/plugins.md` 本来就是从那些 release 生成的，
走 API 只是把同一份数据重新解析一遍。

成功结果写到插件自己的数据目录 `$SVCD_PLUGIN_DIR/data/catalog.md`，6 小时后后台再刷新；首次启动/离线时用编译时嵌入的 docs/plugins.md 快照。插件目录优先取宿主导出的 `SVCD_PLUGIN_DIR`，没有就按运行中的 payload 路径往上推（`<插件>/<版本>/payload/bin/<exe>` 往上四级）——插件进程只拿 `SVCD_PLUGIN_DIR` / `SVCD_LOG_DIR` / `SVCD_TEMP_DIR` 三个目录；手动运行二进制时退到系统临时目录。页面顶部的「列表」会显示这条在线结果来自哪个域名。

下载的 .spk 暂存在插件数据目录的 temp 下：`$SVCD_PLUGIN_DIR/data/temp/`，传输文件按任务命名（`<包名>.<任务号>.download`），完成后才改名成共享的 `<包名>.spk` 缓存；交给宿主时用 rename 移进 `$SVCD_TEMP_DIR/incoming`（同一文件系统，不再占第二份 15 MiB；跨设备才降级复制，失败会删掉半成品）。安装结束（成功或失败）就删除——它是传输暂存而不是仓库，小容量卷上留一份十几 MiB 的失败包会把盘占满，重试时重新下载。下载中或下载完成待安装时，居中的安装进度弹框上的「删除」会停止下载、删掉对应的 .spk 并清空任务状态；「收起」只关掉弹框，下载和安装在后台继续，右下角的进度按钮可以再次打开；已经交给宿主安装（installing）后不能删除。收尾只删自己任务的文件：一个被删掉的任务不会碰到下一次下载的字节（#18——共享的 `.part` 被前一个任务删掉时，新下载会在 100% 报 `...spk: No such file or directory`）。进程启动时清掉残留的 `.download` / `.part`，缓存包保留。

交给宿主的顺序是「先取字节、再放掉宿主那份、然后才判空间」：包从下载目录移进宿主 temp 成为 `sha256:` blob 后，页面先把字节读进浏览器、`DELETE /api/v1/blobs/{id}` 释放宿主那份，再 `GET /api/v1/disk?id=` 判空间，最后把字节 POST 给 `/api/v1/plugins`。顺序不能反：blob 还在时量出来的 `freeBytes` 正好少一个包，够装的升级会被判成装不下；判空间之前失败的路径（拒绝、卸载失败、读 blob 失败）也必须在 `finally` 里释放 blob，否则包在 `<data>/temp/files/` 里挂到 `temp_retention_secs`（默认两小时），页面上点「删除」也清不掉它（#19）。下载**之前**也会先判一次（`entry.size_bytes`），免得一个装不下的包先吃掉一整份空间；升级判空间的两档是「新旧都放得下 → 直接装」和「卸掉旧版就放得下 → 弹框」，只有连卸载之后都不够才直接拒绝。

判空间的除了目标根，还有两块**装包的必经卷**：下载目录（`$SVCD_PLUGIN_DIR/data/temp`，也就是商店自己所在根的卷）和宿主 temp（`tempFreeBytes`）。包先落到第一块，跨卷交接再复制一份到第二块，两块都要放得下整包；同卷时交接是 rename，不占第二份。下载卷按「整包」判，升级的「卸载并安装」会把旧版字节算进去（卸载发生在下载之前）；临时卷只在宿主说它和下载卷不是同一块卷（`tempVolume`）时才判。缺 `volume` / `tempVolume` 的老宿主只判下载卷，不误拒。

装到哪个根由宿主说：`GET /api/v1/disk` 的 `manualInstallRoot` 打开且插件根多于一个时，页面在判完空间后弹一次「选择安装位置」。每行是一个根，显示路径、空闲空间、这个根已装几个插件；空闲空间是 `null` 的根（卷没挂上）照样列出来但不能选，装不下的根也不能选，已经装过的插件只有它记录里的那个根能选（换根宿主会 409）。默认选中宿主本来会选的那个：已装插件是记录里的根，新装是装得下的最小空闲根——直接点确认就等于旧行为。确认后 POST 是 `/api/v1/plugins?root=<选中的根>&strategy=replace`。开关关、只有一个根、或者老宿主没有这个字段：不弹框、请求不带 `root`，宿主自己选。一次安装只问一次——下载前的预检和下载后的交接共用同一个选择（`rootChoice`），任务结束、删除或失败时清掉。上传的字节由宿主流式解进 staging，压缩包本身不落盘，所以磁盘峰值是一份包，不是两份。下载顺序：

1. 直接下载（自动跟随 GitHub release 的 302）；
2. 如果 release-assets.githubusercontent.com 被 DNS 污染/无法连接，查询 Cloudflare/Google DNS-over-HTTPS 得到真实地址，用固定 resolver 重试；TLS 仍按原主机名校验；
3. 可选的镜像模板：PLUGIN_STORE_MIRROR，例如
   PLUGIN_STORE_MIRROR=https://gh.example/{url}，{url} 会替换为原始下载地址。

下载完成后仍由宿主验签，第三方镜像无法绕过签名。

### 宿主 install job 的下载

宿主 `/api/v1/installs` 不通过浏览器取字节：它调用 `download({kind:"plugin", name, version, platform, device})`，插件把包直接写到 `$SVCD_TEMP_DIR/incoming/<包名>`，返回 `{job, path}`；`download_status` 返回同一 job 的进度与 path，`download_cancel` 取消并删除目标文件。宿主拿到 path 后自己验签/平台/空间并用 `plugin.install` 安装，完成后调 `download_cancel` 清掉 store 的任务槽。旧的 `install`/`install_status`/`package_blob` 仍给商店页使用；商店页切到宿主 job 后删除。

### 命令行批量下载

同一个二进制也能把 `docs/plugins.md` 里的包全部拉到 `dist/`，供本地安装或归档：

```bash
cargo run --release --manifest-path plugins/plugin-store/Cargo.toml -- download
```

它直接调用上面的 `net::download`，所以代理、DoH 回退和 `PLUGIN_STORE_MIRROR` 都会生效。默认读 `docs/plugins.md`、写 `dist/`；已存在文件跳过，`--force` 重下，`--dry-run` 只看清单，`--manifest` / `--output` 可换路径。`--only meow` 只下这个插件的包，`--only <完整文件名>` 只下一个包；不区分大小写，可重复。

## 配置

安装时宿主把包里的 `config/config.json` 复制成插件的活动配置，并用 `SVCD_CONFIG` 指给插件。
之后用宿主的命令编辑，改完 `plugin restart plugin-store` 生效：

```bash
plugin editconfig plugin-store --print           # 看当前值
plugin editconfig plugin-store --file cfg.json   # 整体替换
plugin editconfig plugin-store --reset           # 回到模板
```

```json
{
  "catalog_source": "github",
  "gitee_base": "https://gitee.com/webxxxxx/plugins",
  "qiniu_base": "",
  "github_token": "github_pat_…",
  "release_cache_minutes": 15
}
```

- `catalog_source`：`github`、`gitee` 或 `qiniu`，决定先问哪一份列表，默认 `github`。另一个来源不会消失，
  只排在后面兜底。`gitee` 读 Gitee 镜像里的 `docs/plugins.json`，并把目录里的 GitHub 详情/主页/
  作者链接改写成 Gitee 地址——网络里 GitHub 全不通时，列表和详情都还能用。`qiniu` 同样改写这些
  显示链接：七牛只放列表（`index.json`）和包，不放源码树与 README，所以列表/下载走七牛，
  详情/主页/作者仍指向 Gitee。
- `gitee_base`：Gitee 仓库地址，默认 `https://gitee.com/webxxxxx/plugins`；必须是
  `https://gitee.com/<owner>/<repo>`（只写账号页不够，后面要拼 `/raw/main/...`）。
  **包下载地址仍取目录里的 `url` 字段**；当前 Gitee 镜像只同步代码和 `docs/`，没有 release
  附件，所以 Gitee 源解决的是列表/图标/详情，下载仍走 GitHub 或你自己的代理。
- `qiniu_base`：七牛空间的公开域名，例如 `https://dl.example.com`（`http` 和 `https` 都行，
  末尾斜杠可有可无，粘 `…/index.json` 也认）。只有配了它，七牛来源才存在；配了 `qiniu_base`
  却仍留 `catalog_source: "github"`，七牛就只是 GitHub 全都不通时的最后一条路。
  用 `http` 时解析规则跟着 base 走：base 是 http，索引里的 http 链接就放行（并记一条警告）；
  base 是 https，索引里出现 http 链接会被拒绝——抓列表走的是 https，就不该把下载降级回明文。
  包本身有签名，http 能保证"字节没被换"，保证不了"目录没被改"；能开证书就别停在 http。
- `github_token`：只读 PAT（读公开 release，`public_repo` 就够）。留空表示不认证。
  宿主写入的活动配置在 Linux 上是 0640；插件不会把 token 打进日志、错误文案或 `search` 结果。
- `release_cache_minutes`：`search(kind="core")` 结果的重用窗口，默认 15，上限 1440；
  设 0 表示每次检查都带 `If-None-Match` 校验。

优先级：配置文件 > `GITHUB_TOKEN` > `GH_TOKEN` > `<插件目录>/data/github-token`。配置文件给服务
安装用，环境变量留给临时调试。配置解析失败只记一条警告，插件仍按默认值继续跑。

所有 JSON 来源共用 `catalog.json` 缓存，Markdown 兜底写 `catalog.md`；启动时优先读配置所选来源的
缓存，读不到再读另一份。所以切换来源不会让页面先空一次，也不会把两种格式喂给同一个解析器。
`search(kind="plugin")` 结果里的 `catalog_source` 回显当前选择，`source_url` 回显这份列表实际来自哪个地址。

切到 Gitee 的一步操作：

```bash
plugin editconfig plugin-store --print > cfg.json
# 编辑 cfg.json：catalog_source=gitee；需要换镜像时再改 gitee_base
plugin editconfig plugin-store --file cfg.json
plugin restart plugin-store
```

切到七牛的一步操作（改完 `plugin restart plugin-store`）：

```bash
plugin editconfig plugin-store --print > cfg.json   # 拿到当前值
# 编辑 cfg.json：catalog_source=qiniu、qiniu_base=https://你的空间域名
plugin editconfig plugin-store --file cfg.json
plugin restart plugin-store
```

## 自升级查询：search(kind="core") + download

svcd 自己不链 TLS，检查与下载 svcd 本体由 plugin-store 代劳。`search(kind="core")`
查的是 `webxxxxx/plugin-manager` 的最新**稳定** release（prerelease/draft 直接拒绝），
`repo` 省略时就用它；`download(kind="core")` 按精确文件名取一个资产，每次一个 blob。

来源跟着 `catalog_source` 走：配成 `qiniu` 时先读七牛 `index.json` 的 `svcd[]`
（`svcd_sums_url` 指向根目录的 `SHA256SUMS`），镜像里没有 `svcd` 小节才退回 GitHub，
退回会记一条 `log_warn!`。镜像这一路不带 `github_token`——那不是 GitHub 的域名，
PAT 不该出现在那里。

```jsonc
// 1) 只查：返回全部资产与校验清单是否存在，不产生下载流量
search({ "kind": "core" })
-> {
     "kind": "core",
     "tag": "v0.1.5",
     "version": "0.1.5",
     "assets": [
       { "name": "SHA256SUMS", "size": 767 },
       { "name": "svcd-0.1.5-x86_64-pc-windows-msvc.zip", "size": 1234567 }
     ],
     "sumsAsset": "SHA256SUMS"      // 没有就是 null，宿主据此拒绝升级
   }

// 2) 按精确文件名取一个文件；每个调用只回一个 blob
download({ "kind": "core", "asset": "SHA256SUMS" })
download({ "kind": "core", "asset": "svcd-0.1.5-x86_64-pc-windows-msvc.zip" })
-> { "$blobPath": "…", "name": "…", "mimeType": "application/octet-stream" }
```

- 宿主侧流程：`search(kind="core")` 拿版本与资产清单 → 按 target 后缀挑归档、`sumsAsset`
  为 null 直接拒绝 → `download(kind="core")` 分别取归档与 `SHA256SUMS` → 用 SUMS 里该行
  的 sha256 校验归档 → 才走 `svcd upgrade --file`。
- `download` 的结果只有 blob，**不带** `tag`/`version`/`assets`；元数据一律来自
  `search(kind="core")`。`asset` 必须是 `assets[].name` 里的精确名字，未知名字报错并列出候选。
- 列出可下载的资产（GitHub 标记为 `uploaded` 且带文件名/大小/下载地址的那些）；单文件超过
  256 MiB 直接拒绝，不截断。
- 查询带 `User-Agent: plugin-store/<version>`，匿名配额 60 次/小时；403/429 只有在
  确实是限流（剩余 0、HTTP 429，或文案含 rate limit/abuse）时才报限流，否则报「拒绝访问」，
  都给出可读错误而不是裸 403。
- 认证：读取顺序是**配置文件里的 `github_token`** → `GITHUB_TOKEN` → `GH_TOKEN` →
  插件数据目录下的 `github-token`（一行文本，建议 0600）。有 token 就带
  `Authorization: Bearer …`，配额从匿名 60 次/小时提到 5000 次/小时；token 只发给
  `api.github.com`，不写日志。401 明确报「token 无效或被吊销」，不会静默退回匿名。
- 缓存：第一次成功查询把响应体、`ETag` 和写入时间存进 `<插件目录>/data/release-cache.json`
  （按 URL 区分）。`release_cache_minutes`（默认 15 分钟）内的重复查询**不发请求**，直接从
  磁盘回；超出窗口才带 `If-None-Match`，GitHub 的 304 不计配额。窗口设 0 表示每次都校验。
- 下载复用直连 + DoH 回退与代理，但**不走** `PLUGIN_STORE_MIRROR`：那个前缀代理可以决定插件包，
  不该再无条件决定 svcd 的字节。走七牛那条是显式选择（`catalog_source`），代价见下：镜像同时
  提供字节和 `SHA256SUMS`，它能决定「升到哪一版」，伪造不了字节。版本不缓存，每次升级都重新查、
  重新下；失败时清掉 `.part`。`download` 不读缓存，永远取最新字节。
- 不做签名；校验链由宿主用 `SHA256SUMS` 的 sha256 完成，插件只负责把字节交回。

本地手测（2026-11-23，Windows）：

- `cargo test -- --ignored`：真网用例 `finds_the_latest_stable_release_of_the_daemon`
  在共享出口 IP 上命中了 GitHub 匿名限流，返回可读错误
  `GitHub API 限流（HTTP 403）：API rate limit exceeded ...；本小时剩余 0 次；配额重置于 ...`；
  配额可用时该用例会断言 `sumsAsset == "SHA256SUMS"` 且资产多于一个。
- 归档字节往返由 `downloads_an_asset_into_the_incoming_directory_byte_for_byte`
  用本地 HTTP 假 transport 覆盖：下载文件与响应体逐字节一致，`.part` 已清理，路径在
  `incoming/` 下；不依赖外网。限流响应另有一条本地假 403 用例，直接驱动 `net::fetch_json`
  验证 `x-ratelimit-*` 头与可读文案。
- 安装收尾：`a_failed_install_drops_the_downloaded_package` 断言失败报告后 `.spk` 与本任务的 `.download`（含 `.part`） 都不在了，且更新任务的文件原样保留。
- 删除重下（#18）：`a_deleted_download_does_not_break_the_next_one` 用分块放行的本地服务器复现「下载中删除 → 立刻重下」，断言第二个任务走到 `ready` 而不是 `...spk: No such file or directory (os error 2)`；`startup_clears_transfers_but_keeps_the_cache` 覆盖启动清理。
- 空间与选根的判断（页面里的 `diskPlan` → `spacePlan` / `placePlan` / `rootRows`）有一条不依赖浏览器的用例：
  `node plugins/plugin-store/tests/disk-plan.mjs`（`test` 工作流会跑）。它从页面源码里抽出真实函数，用假 `fetch` 跑
  十七种情形：单根/多根/哪都不够、设备上的升级（旧版 15.7 MiB、空闲 17.5 MiB → 弹框）、
  两份额度都够、连新包都装不下、老宿主没有 `/api/v1/disk` 时不拦安装；开关关或只有一个根不弹框；
  开关开时默认选装得下的最小根、升级留在记录里的根、卷没挂上的根不会被选中、一次安装只问一次、取消即取消。
  选根弹框本身也对着一个最小假 DOM 跑（行、禁用原因、预选、确认、取消），`rootRows` 的
  「放不下 / 没挂上 / 换根要先卸载」三种原因各有断言。注入验证：POST 里去掉 `root`、去掉一次安装结束后的
  记忆清理、忽略开关、把默认根改成「最大空闲」，都能让它变红。页面结构改了标记位置时它会直接报错，
  而不是悄悄什么都没测。
- 失败提示只报真实原因（#21）：\`package_blob\` 插件侧报错时 \`invokeResult\` 不抛异常，旧代码只看
  \`structuredContent.\$blob\`，于是任何原因都变成「宿主没有返回安装包 blob」；现在 \`isError\` 直接把插件的话
  抛出来。报失败前还会问一次宿主（\`GET /api/v1/services\`）：这个插件的版本已经是目标版本就当成功——
  自升级在 POST 之后就把包搬走了，重试再叫 \`package_blob\` 只会得到「文件还没有下载完成」，那不该被报成失败。
- 认证与缓存：`an_etag_turns_a_repeated_check_into_a_cached_304`、
  `a_configured_token_is_sent_as_a_bearer_header`、`a_token_file_is_read_trimmed_and_never_beats_the_environment`
  与 `a_rate_limited_answer_points_at_the_token_file` 都用本地 TCP 假服务器覆盖，
  断言实际发出的 `If-None-Match` / `Authorization` 头与落到错误文案里的 token 路径。
- 构建：`plugin-tools build --platform x86_64-pc-windows-msvc` 产出
  `dist/plugin-store-<version>-x86_64-pc-windows-msvc.spk`（未签名本地包），`plugin verify`
  返回 `ok: true`、`signature.state: "missing"`；发布包需在发布流程里用发布钥签名。

## 构建

    # 仓库根目录；需要宿主 plugin 在 PATH，或设置 SVCD_PLUGIN_BIN
    plugin-tools build --platform x86_64-pc-windows-msvc
    cargo test

发布时按 .plugin.json 的 7 个平台各自构建。build.rs 会：

- 把 docs/plugins.md 复制成编译期快照（include_str!）；
- 把 cargo 的 TARGET 写进 SVCD_PLUGIN_TARGET，作为设备过滤依据。

## 边界

- 目录格式只认 `docs/plugins.md` 的 Markdown 表和七牛的 `index.json`（`schema: 1`）；表头、缺字段、
  下载地址不是 https 的 `.spk` 都会拒绝解析并保留旧缓存。
- 目录里没有 Windows 包时，Windows 上的默认页是空的，这是正确结果。
- platform 与文件名 device 后缀是列表侧过滤；manifest 里完整的 compat.devices 仍会在安装时由 svcd 再次校验。
- 安装包必须已签名并被宿主的 trust.d 信任；未签名包需要开发机的 allow_insecure_install = on。
  发布包的签名 keyId 是 `signing`，公钥文件必须叫 `signing.pub`。发布公钥由 `svcd --install`
  写到 `<config>/trust.d/signing.pub`，商店自己不再分发公钥。
- 插件不能更新自己（页面会拒绝 plugin-store 自身的安装），避免安装过程中把自己重启掉。