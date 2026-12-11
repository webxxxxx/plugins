# Obscura

输入一个网址和层数，插件用 [Obscura](https://github.com/h4ckf0r0day/obscura)
执行页面里的 JavaScript，再把渲染后的 HTML、CSS、图片等保存到本地。页面之间的
链接会改写成**相对路径**，断网后用浏览器直接打开入口文件就能离线跳转；插件页面
还可以直接下载打包好的离线网站和截图。

- 插件本身是 Rust 原生二进制，**不依赖 Python / Node / Chromium 等第三方运行时**。
- Obscura 以官方原生可执行文件随包分发（`payload/bin/obscura-engine`，
  Windows 为 `obscura-engine.exe`），由插件通过子进程调用；页面渲染、JS 执行、
  截图都在本机完成。
- 配置（线程数、队列大小、保存位置等）来自包内 `manifest.json` 声明的
  `config` / `configSchema`，在宿主控制台的插件配置页修改。

## 平台

| 平台 | 状态 | 说明 |
| --- | --- | --- |
| `x86_64-unknown-linux-gnu` | 支持 | Obscura 官方 Linux 包要求 glibc 2.35+ |
| `aarch64-unknown-linux-gnu` | 支持 | Linux ARM64，官方包同样是 glibc 2.35+ |
| `x86_64-apple-darwin` | 支持 | macOS Intel |
| `aarch64-apple-darwin` | 支持 | macOS Apple Silicon |
| `x86_64-pc-windows-msvc` | 支持 | Windows x64；包内带 `vcruntime140*.dll` |
| Alpine / musl、armv7、32 位 Windows | 不支持 | Obscura 官方没有这些构建；不是插件壳子能补的 |

包内 Obscura 固定为 `0.2.9`，每个平台的官方归档都在构建时校验 SHA-256。
Linux 运行环境还需要系统 CA 证书；截图使用包内 Noto Sans SC，不要求宿主机
预装中文字体。

## 构建

在目标平台（或对应的 CI runner）上、仓库根目录：

```bash
# Linux / WSL
cd plugins/obscura
plugin-tools build --platform x86_64-unknown-linux-gnu --key ~/.svcd-dev/dev.pem

# macOS Intel / Apple Silicon
plugin-tools build --platform x86_64-apple-darwin --key ~/.svcd-dev/dev.pem
plugin-tools build --platform aarch64-apple-darwin --key ~/.svcd-dev/dev.pem

# Windows x64
plugin-tools build --platform x86_64-pc-windows-msvc --key C:/Users/you/.svcd-dev/dev.pem
```

`build.sh` 会从 Obscura `v0.2.9` release 下载当前平台的归档到
`out/obscura-cache/`，校验 SHA-256 后放进 `package/payload/bin/`；同时下载
Noto Sans SC 到 `package/payload/fonts/`。官方包约 65–78 MB，首次构建另需下载
字体约 18 MB。

`aarch64-unknown-linux-gnu` 推荐在 ARM Linux 上原生构建；在 x86_64 上交叉编译
壳子需要 `aarch64-linux-gnu-gcc`（Debian/Ubuntu: `gcc-aarch64-linux-gnu`）。
这里下载的是 Obscura 的**官方预编译引擎**，不是从 Obscura 源码编译 V8；官方
Linux 包依赖 glibc，Windows 包依赖 VC runtime，不能做成纯静态 musl 包。

## 安装和打开

```bash
plugin install dist/obscura-0.1.0-x86_64-unknown-linux-gnu.spk
plugin start obscura
# 控制台 → 插件 → Obscura → 打开
```

首装默认不自启；`plugin start` 后再打开页面。

## 页面怎么用

1. 填起始网址（只接受 `http` / `https`）。
2. 选爬取层数。层数**含起始页**：`1` 只抓当前页，`2` 抓当前页和它直接链接的
   同源页面，依此类推；页面上限受配置 `max_depth` 约束。
3. 点「开始抓取」。任务在插件进程里后台运行，关掉页面不会停止。
4. 完成后可以点「下载离线网站」，浏览器会拿到一个以任务 id 命名的 zip；或者
   直接打开保存位置里的入口文件。
5. 截图区选择视口 / 整页 / 滚动逐屏，点「截图当前网址」；截图完成后点
   「下载截图」保存 PNG（多张时是一个 `screenshots.zip`）。

入口规则：起始页若正好是 `index.html`，入口就是它；否则任务根下会生成一个
`open.html`，用 meta refresh 指向起始页，直接打开它即可离线进入。

起始 URL 如果是 HTTP 重定向（301/302/303/307/308），插件会先解析跳转链，最多
**3 次**；最终地址作为抓取起点和落盘路径，页面里的相对链接也按最终地址解析。
超过 3 次、循环跳转或跳到非 http(s) 地址会记任务失败，状态里的 `final_url`
会显示最终地址（没有跳转时该字段省略）。重定向解析使用独立 HTTP 请求，不带页面
登录 Cookie；需要登录后才会跳转的站点可能解析不到最终地址。

## 配置

配置文件模板在 `package/config/config.json`，表单定义在
`package/config.schema.json`；安装后活动副本是 `<插件目录>/config`。
配置在每次「开始抓取」时重新读取，改完不需要重启插件，但正在跑的任务使用启动时
的快照。

| 键 | 默认 | 说明 |
| --- | --- | --- |
| `threads` | `2` | 并发抓取页面的线程数，也是同时运行的 Obscura 进程数；1..16 |
| `queue_size` | `256` | 待抓取 URL 队列上限；满了以后新链接不再入队，计入 `dropped_links` |
| `output_root` | `mirrors` | 保存位置。相对路径按 `<插件目录>/data` 解析；留空即 `data/mirrors`；可写绝对路径 |
| `max_pages` | `500` | 一次任务最多抓取的页面数 |
| `max_depth` | `5` | 页面可选层数的上限（1..10） |
| `page_timeout_secs` | `60` | 单页渲染/导航超时；超时杀掉 Obscura 进程并记页面失败 |
| `asset_timeout_secs` | `20` | 静态资源单请求超时 |
| `wait_until` | `networkidle0` | 抓取传给 Obscura 的 `--wait-until`：`domcontentloaded` / `load` / `networkidle2` / `networkidle0`；截图固定用 `load`，避免大站等网络空闲超时 |
| `wait_secs` | `3` | 传给 Obscura 的 `--wait`，等待条件满足后再固定等这么多秒；`0` 表示用自适应等待 |
| `sync_wait_secs` | `15` | `crawl_files` 最多等待抓取完成的时间；超时返回当前文件并置 `complete=false`，上限 25 |
| `download_assets` | `true` | 下载 CSS / 图片 / 脚本 / 字体并改写；关闭后只保存 HTML 与页面链接 |
| `max_asset_bytes` | `10485760` | 单个资源上限；超限保留绝对 URL |
| `max_total_mib` | `2048` | 单次任务的页面 + 资源总写入上限 |
| `obscura_path` | `payload/bin/obscura-engine` | 引擎路径，相对路径按当前版本目录解析；仅用于换引擎 |
| `font_dirs` | `[]` | 传给 `obscura serve --font-dir` 的字体目录列表，最多 8 个；留空用包内 `payload/fonts`；相对路径按当前版本目录解析 |
| `allow_private_network` | `true` | 允许抓取 loopback / 局域网 / link-local 地址；只抓公网时可关闭（Obscura 默认 SSRF 防护会拦截本机） |

保存目录结构：

```
<output_root>/
├── <host>-<日期>-<时间>-<毫秒>/
│   ├── job.json            # 状态、配置快照、错误与统计
│   ├── pages.json          # 已保存页面的 URL -> 文件
│   ├── open.html           # 起始页不在 index.html 时的入口
│   ├── index.html          # 按 URL 路径落盘的页面：/ -> index.html
│   ├── a/b/sub.html        # /a/b/sub.html 保持原路径层级
│   ├── docs/index.html     # /docs/ -> docs/index.html
│   ├── assets/css/style-<hash>.css
│   ├── assets/img/logo-<hash>.png
│   ├── assets/js/app-<hash>.js
│   ├── assets/font/…
│   └── assets/media/…
└── screenshots/            # screenshot 能力的输出
```

## 抓取与改写规则

- 只抓与起始 URL **同源**（scheme + host + port）的页面；跨域链接保留为绝对地址。
- 每一页只保存一次；带查询串的 URL 有独立文件名，不会互相覆盖。
- 页面里的 `<base>` 会被移除，但它的值参与了 URL 解析；CSP meta 会移除，避免
  本地资源被线上策略拦截。
- 资源属性（`img/src`、`script/src`、`link[rel=stylesheet|icon]`、`source/srcset`、
  `video/poster`、`embed`、`object`、`use` 等）会按类型下载到 `assets/css`、`assets/img`、
  `assets/js`、`assets/font`、`assets/media`、`assets/other`，并改写为相对路径；
  CSS 的 `url(...)` / `@import` 和 `<style>` 块也会改写。
- 页面链接（`a`、`area`、`iframe`、`frame`、meta refresh）在**全部抓取结束后**统一
  处理：只把成功保存的页面改成相对路径；没保存的（超出层数、失败、队列满）恢复
  成绝对 URL，避免离线打开时跳到不存在的本地文件。
- 保存失败、资源失败和丢弃的链接都在状态里计数；`job.json` 可事后查看。

已知边界：

- 资源下载使用独立 HTTP 客户端，不共享 Obscura 页面的 Cookie / 登录态；需要
  登录鉴权的资源可能保留线上地址。
- 最终 URL（重定向后）拿不到，页面按请求 URL 落盘；依赖重定向后相对路径的
  站点可能出现链接偏差。
- `<form>` 的 action 保持线上地址；离线页面不能真正提交表单。
- `<style>` 块和外部 CSS 会改写；内联 `style="..."` 属性暂不改写。
- 页面里的脚本会保留（动态内容已经渲染进 HTML），离线执行时依赖线上 API 的脚本
  可能报错，但不会影响静态内容浏览。
- 截图的 `scroll` 模式按 `height` 逐屏 clip 取图，不会真的派发滚动事件；依赖
  滚动懒加载的图片/区块可能不在截图里。
- Obscura 的 CSS/Web API 覆盖仍在演进，长尾样式和平台字体栅格化可能与 Chromium
  有差异。

## 下载

页面上的两个按钮走宿主的 blob 下载通道，不会把绝对路径暴露给浏览器：

| 能力 | 输入 | 输出 |
| --- | --- | --- |
| `download_site` | `{job_id?}` | 已完成任务的输出目录打包成 `<job_id>.zip` |
| `download_screenshots` | `{files: string[]}` | 单张直接返回 PNG；多张返回 `screenshots.zip` |
| `clear` | `{}` | 清空保存位置下所有截图与离线站点；任务运行中拒绝 |

`download_site` 只接受当前/最近任务，任务运行中会拒绝；包内包含 `job.json`、
`pages.json`、页面和资源，不包括 `screenshots/`。总大小受宿主 blob 上限
512 MiB 约束，超过时返回错误。`download_screenshots` 只接受
`<output_root>/screenshots/` 下的真实文件（会做 canonicalize 校验）。

## 能力（MCP / RPC）

| 能力 | 输入 | 输出 |
| --- | --- | --- |
| `crawl_start` | `{url, depth}` | 任务状态 JSON；立即返回，后台抓取 |
| `crawl_status` | `{job_id?}` | 当前/指定任务状态；无任务时返回 `idle` 与当前配置 |
| `crawl_cancel` | `{job_id?}` | 取消后状态；已保存页面保留并完成链接相对化 |
| `crawl_files` | `{url, depth, refresh?}` | 等待抓取完成（最多 `sync_wait_secs`），返回输出目录内全部文件的**绝对路径** |
| `screenshot` | `{url, mode?, width?, height?, max_screens?}` | 截图并返回 PNG 绝对路径；`viewport` 第一屏、`full` 整页、`scroll` 按 clip 逐屏 |
| `download_site` | `{job_id?}` | 离线网站 zip 的 blob |
| `download_screenshots` | `{files}` | 单张 PNG 或多张 `screenshots.zip` 的 blob |
| `clear` | `{}` | 清空保存位置；返回删除项数与失败项 |

`crawl_files` 的返回示例：

```json
{
  "job_id": "example.com-20261211-120000-123",
  "state": "succeeded",
  "complete": true,
  "final_url": "https://example.com/home",
  "output_dir": "/var/lib/svcd/plugins/obscura/data/mirrors/example.com-…",
  "files": ["/var/lib/.../a/b/sub.html", "/var/lib/.../assets/css/style-abc.css", "…"],
  "page_files": ["/var/lib/.../index.html", "…"],
  "pages_saved": 4,
  "pages_failed": 0,
  "assets_saved": 2,
  "bytes": 123456,
  "errors": []
}
```

- `files` 是输出目录里所有普通文件的绝对路径（包含 `job.json` / `pages.json` / `open.html`），
  按路径排序；`page_files` 只筛出 HTML。
- 能力调用在 SDK 里串行，`crawl_files` 等待期间其它能力调用会排队；默认等待 15 秒，
  超时就返回当前进度，不会丢任务。长任务建议用 `crawl_start` + `crawl_status` 轮询，
  完成后再调 `crawl_files` 取列表（会直接复用已完成任务）。
- `refresh=true` 会忽略已完成的同参数任务重新抓取；有任务正在运行时返回错误。

### 截图参数

| 参数 | 默认 | 说明 |
| --- | --- | --- |
| `url` | 必填 | http / https 页面 |
| `mode` | `viewport` | `viewport` 只留第一屏；`full` 整页一张；`scroll` 按 `height` 逐屏 clip |
| `width` | `1920` | 320..3840；同时设置 CDP 视口宽度，页面会按此宽度重新排版 |
| `height` | `1080` | 200..4320；视口/单屏高度 |
| `max_screens` | `3` | 1..20；仅 `scroll` 模式使用 |

`scroll` 返回 `files` 数组（每屏一张），最后一张可能不足 `height`。所有截图在
`<output_root>/screenshots/` 下，文件名带主机与时间；同一批多张时追加 `-01`、`-02`。
截图通过临时 `obscura serve` 的 CDP 完成：`Emulation.setDeviceMetricsOverride`
设视口。`viewport` 用视口截图，`full` 用 `captureBeyondViewport` 拿整页；
`scroll` 用 `Page.getLayoutMetrics` 数屏后按 `clip` 逐屏取，避免大页面整页
栅格化超时。进程退出后才返回，最长按 `min(page_timeout_secs, 25)` 秒控制。

截图默认加载包内 `payload/fonts`（Noto Sans SC），中文页面不会渲染成方框；
返回的 `font_dirs` 字段列出本次实际传给 `--font-dir` 的目录。要换字体，在配置
`font_dirs` 里写目录路径（按顺序加载）；留空即使用包内字体。

## 测试

```bash
cd plugins/obscura
cargo test                 # 43 个单元测试：URL 映射、CSS/HTML 改写、深度/队列/并发、配置、截图切分、下载打包、重定向上限
```

端到端（需要 Linux 和已下载的 Obscura 引擎）：

```bash
scripts/smoke.sh           # 起本地页面，跑抓取、离线下载、三种截图和字体
```

## 许可

插件代码：Apache-2.0。随包分发的 Obscura 是独立进程，采用 Apache-2.0；全文见
`payload/licenses/Obscura-LICENSE`。Obscura 内嵌 V8 等第三方组件，来源与版本见
`payload/licenses/THIRD-PARTY-NOTICES.md`。截图字体 Noto Sans SC 采用 SIL OFL 1.1，
全文见 `payload/licenses/NotoSansSC-OFL.txt`。
