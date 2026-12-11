# Lightpanda 离线镜像

输入一个网址和层数，插件用 [Lightpanda](https://github.com/lightpanda-io/browser)
把页面里的 JavaScript 执行完，再把渲染后的 HTML、CSS、图片等保存到本地。页面之间
的链接会改写成**相对路径**，断网后用浏览器直接打开入口文件就能离线跳转。

- 插件本身是 Rust 原生二进制，**不依赖 Python / Node 等第三方解释器**。
- Lightpanda 以官方原生可执行文件随包分发（`payload/bin/lightpanda-engine`），
  由插件通过子进程调用；页面渲染与抓取都在本机完成。
- 配置（线程数、队列大小、保存位置等）来自包内 `manifest.json` 声明的
  `config` / `configSchema`，在宿主控制台的插件配置页修改。

## 平台

| 平台 | 状态 |
| --- | --- |
| `x86_64-unknown-linux-gnu` | 支持；Lightpanda 官方提供 x86_64 Linux 构建 |
| Windows | **不支持原生运行**：Lightpanda 没有 Windows 二进制。可在 WSL 里以 Linux 包安装 |
| macOS / arm64 Linux | 当前未打包；引擎有对应官方构建，可另开平台 |

包内引擎固定为 Lightpanda `1.0.7`，构建时校验 SHA-256。

运行环境不是“任意 Linux”：引擎是 x86-64 ELF，要求 glibc ≥ 2.35（插件壳子要求
2.34），并依赖系统的 `libc` / `libm` / `libgcc_s`。Alpine 等 musl 环境、ARM64、
Windows/macOS 原生都不能直接运行；HTTPS 还需要系统的 CA 证书。发版包只声明
`x86_64-unknown-linux-gnu`，宿主平台必须匹配。截图使用包内 Noto Sans SC，
不要求宿主机预装中文字体。

## 构建与安装

在 Linux（或 WSL）里、仓库根目录：

```bash
# 先构建宿主的 plugin 入口（或者用已安装的 plugin）
cargo build --release

cd plugins/lightpanda
plugin-tools build --platform x86_64-unknown-linux-gnu --key ~/.svcd-dev/dev.pem
```

`build.sh` 会下载固定的 Lightpanda 1.0.7 到 `out/lightpanda-cache/`，校验后放进
`package/payload/bin/lightpanda-engine`；同时下载固定版本的 Noto Sans SC 字体到
`package/payload/fonts/`，两处都会校验 SHA-256，缓存不会进包。首次构建约下载
77 MB 引擎 + 18 MB 字体。

安装和启动：

```bash
plugin install dist/lightpanda-0.1.0-x86_64-unknown-linux-gnu.spk
plugin start lightpanda
# 控制台 → 插件 → Lightpanda 离线镜像 → 打开
```

首装默认不自启；`plugin start` 后再打开页面。

## 页面怎么用

1. 填起始网址（只接受 `http` / `https`）。
2. 选爬取层数。层数**含起始页**：`1` 只抓当前页，`2` 抓当前页和它直接链接的
   同源页面，依此类推；页面上限受配置 `max_depth` 约束。
3. 点「开始抓取」。任务在插件进程里后台运行，关掉页面不会停止。
4. 进度区显示已保存页面、队列/在飞、失败页面、资源和写入量；完成后显示保存
   位置与入口文件，可复制路径。

入口规则：起始页若正好是 `index.html`，入口就是它；否则任务根下会生成一个
`open.html`，用 meta refresh 指向起始页，直接打开它即可离线进入。

## 配置

配置文件模板在 `package/config/config.json`，表单定义在
`package/config.schema.json`；安装后活动副本是 `<插件目录>/config`。
配置在每次「开始抓取」时重新读取，改完不需要重启插件，但正在跑的任务使用启动时
的快照。

| 键 | 默认 | 说明 |
| --- | --- | --- |
| `threads` | `2` | 并发抓取页面的线程数，也是同时运行的 Lightpanda 进程数；1..16 |
| `queue_size` | `256` | 待抓取 URL 队列上限；满了以后新链接不再入队，计入 `dropped_links` |
| `output_root` | `mirrors` | 保存位置。相对路径按 `<插件目录>/data` 解析；留空即 `data/mirrors`；可写绝对路径 |
| `max_pages` | `500` | 一次任务最多抓取的页面数 |
| `max_depth` | `5` | 页面可选层数的上限（1..10） |
| `page_timeout_secs` | `60` | 单页渲染超时；超时杀 Lightpanda 进程并记页面失败 |
| `asset_timeout_secs` | `20` | 静态资源单请求超时 |
| `wait_until` | `networkidle` | 传给 Lightpanda 的 `--wait-until`：`load` / `domcontentloaded` / `networkalmostidle` / `networkidle` / `done` |
| `wait_ms` | `3000` | 传给 Lightpanda 的 `--wait-ms`，等待条件满足后再多等一会儿 |
| `sync_wait_secs` | `15` | `crawl_files` 最多等待抓取完成的时间；超时返回当前文件并置 `complete=false`，上限 25（宿主单次调用约 30 秒） |
| `download_assets` | `true` | 下载 CSS / 图片 / 脚本 / 字体并改写；关闭后只保存 HTML 与页面链接 |
| `max_asset_bytes` | `10485760` | 单个资源上限；超限保留绝对 URL |
| `max_total_mib` | `2048` | 单次任务的页面 + 资源总写入上限 |
| `lightpanda_path` | `payload/bin/lightpanda-engine` | 引擎路径，相对路径按插件目录解析；仅用于换引擎 |
| `render_fonts` | `[]` | 截图额外加载的字体文件列表（TrueType / OpenType / TTC，最多 8 个）；留空用包内 Noto Sans SC，相对路径按当前版本目录解析；显式路径不存在会报错 |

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

- 资源下载使用独立 HTTP 客户端，不共享 Lightpanda 页面的 Cookie / 登录态；需要
  登录鉴权的资源可能保留线上地址。
- Lightpanda 的最终 URL（重定向后）拿不到，页面按请求 URL 落盘；依赖重定向后
  相对路径的站点可能出现链接偏差。
- `<form>` 的 action 保持线上地址；离线页面不能真正提交表单。
- `<style>` 块和外部 CSS 会改写；内联 `style="..."` 属性暂不改写。
- 页面里的脚本会保留（动态内容已经渲染进 HTML），离线执行时依赖线上 API 的脚本
  可能报错，但不会影响静态内容浏览。
- 截图的 `scroll` 模式是对整页渲染结果做本地切分，不会真的派发滚动事件；依赖滚动
  懒加载的图片/区块可能不在整页图里。`width` 只裁剪输出，不改变 Lightpanda 的
  布局宽度。

## 能力（MCP / RPC）

| 能力 | 输入 | 输出 |
| --- | --- | --- |
| `crawl_start` | `{url, depth}` | 任务状态 JSON；立即返回，后台抓取 |
| `crawl_status` | `{job_id?}` | 当前/指定任务状态；无任务时返回 `idle` 与当前配置 |
| `crawl_cancel` | `{job_id?}` | 取消后状态；已保存页面保留并完成链接相对化 |
| `crawl_files` | `{url, depth, refresh?}` | 等待抓取完成（最多 `sync_wait_secs`），返回输出目录内全部文件的**绝对路径**；超时返回当前文件并置 `complete=false`，之后重复调用会复用同一任务 |
| `screenshot` | `{url, mode?, width?, height?, max_screens?}` | 截图并返回 PNG 绝对路径；`viewport` 第一屏、`full` 整页、`scroll` 按单屏高逐屏切、最多 `max_screens` 张 |

`crawl_files` 的返回示例：

```json
{
  "job_id": "example.com-20261211-120000-123",
  "state": "succeeded",
  "complete": true,
  "output_dir": "/var/lib/svcd/plugins/lightpanda/data/mirrors/example.com-…",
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

返回 JSON 的关键字段：`state`（`running` / `succeeded` / `failed` / `cancelled`）、
`pages_saved`、`pages_failed`、`queued`、`in_flight`、`dropped_links`、`assets_saved`、
`output_dir`、`entry`、`errors`、`config`。同一时刻只运行一个任务；已有任务在跑时
再次 `crawl_start` 会返回错误。

### 截图参数

| 参数 | 默认 | 说明 |
| --- | --- | --- |
| `url` | 必填 | http / https 页面 |
| `mode` | `viewport` | `viewport` 只留第一屏；`full` 整页一张；`scroll` 按 `height` 逐屏切 |
| `width` | `1920` | 320..3840；输出裁剪宽度。Lightpanda 仍按默认布局宽度渲染，不会重新排版 |
| `height` | `1080` | 200..4320；视口/单屏高度 |
| `max_screens` | `3` | 1..20；仅 `scroll` 模式使用 |

`scroll` 返回 `files` 数组（每屏一张），最后一张可能不足 `height`。所有截图在
`<output_root>/screenshots/` 下，文件名带主机与时间；同一批多张时追加 `-01`、`-02`。
截图是同步能力，Lightpanda 进程退出后才返回，最长按 `min(page_timeout_secs, 25)`
秒控制，避免撞上宿主单次调用超时。

截图默认加载包内的 `payload/fonts/NotoSansSC-VF.ttf`（Noto Sans SC），所以中文
页面不会渲染成方框；返回的 `render_fonts` 字段列出本次实际传给
`lightpanda fetch --render-font` 的字体。要用自己的字体，在配置 `render_fonts`
里写文件路径（按顺序加载，排在前面的优先）；留空即使用包内字体。

## 测试

```bash
cd plugins/lightpanda
cargo test                 # 41 个单元测试：URL 映射、CSS/HTML 改写、深度/队列/并发、配置、截图切分
```

端到端（需要 Lightpanda 引擎和 Linux）：

```bash
scripts/smoke.sh           # 构建、起本地页面、跑一次抓取并检查离线链接
```

## 许可

插件代码：Apache-2.0。随包分发的 Lightpanda 是独立进程，采用 AGPL-3.0；全文见
`payload/licenses/Lightpanda-LICENSE`。截图字体 Noto Sans SC 采用 SIL OFL 1.1，
全文见 `payload/licenses/NotoSansSC-OFL.txt`。来源与版本见
`payload/licenses/THIRD-PARTY-NOTICES.md`。
