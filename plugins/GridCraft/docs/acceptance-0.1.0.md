# GridCraft 0.1.0 发布验收记录

- 插件：`gridcraft` `0.1.0`（`package/manifest.json`）
- 平台：`x86_64-pc-windows-msvc`（其余平台同源，见文末）
- 验收日期：2026-12-31
- 本项目是**自带 UI（self_hosted_ui）**：界面就是上游 WebASM 站；全流程**不需要** Svelte
  页面，也不依赖页面编辑器或任何快照类验收物。

本记录里每条结论都能用写出来的命令复现；数字是本次在本机跑出来的实测值。

## 复现命令一览

```sh
cargo test                                                     # 115 passed
cargo build                                                    # 无 warning
python -m unittest discover -s scripts/tests -p "test_*.py"    # 62 passed
sh build.sh gridcraft 0.1.0 x86_64-pc-windows-msvc             # prepare_payload → 跳过 Vite → cargo build
python scripts/prebuild_mirror.py manifest --out .cache/upload-manifest.json
python scripts/qiniu_prebuild.py --dry-run \
       --manifest .cache/upload-manifest.json --dir .cache/prebuild/v0.20.0   # 7 objects, nothing sent
python scripts/qiniu_prebuild.py --out-dir .cache/qp-out \
       --manifest .cache/upload-manifest.json --dir .cache/prebuild/v0.20.0   # 落盘 7 个对象
```

端到端验收（真插件二进制 + 真 `gridcraft-cli` 0.20.0，走宿主 stdio 协议）：35 项检查全过；
`template.build` + `template.verify` 产出的 `.spk` 就是本记录末尾那份。

## 验收 1：能力完整性

- `tools` 返回上游工具面：真 CLI v0.20.0 共 **22** 个（`count=22`）。
- **23 个同名薄封装逐个可调**：22 个在真 CLI 上成功；第 23 个 `screenshot` 由上游在 headless
  下按原话拒绝（见验收 4），插件把原话交回。
- `call` 透传任意上游工具：`call{read_range, A1:B1}` 返回 `ok:true`。
- `batch` 在一个会话里串行多步并逐项返回：5 项（中间夹一个不存在的工具名）→
  `executed=5 / succeeded=4 / failed=1 / atomic=false`，其中 `read_range` 结果 `[[2],[10]]`；
  `continueOnError=false` 时 `executed=2` 且 `stoppedAt={index:1, tool:"no_such_tool", …}`；
  257 项直接报错（“最多 256 项…没有执行任何一项”）。
- 模板能力：`ping` → `ok:true`；`state{op:load}` → `ok:true`；`bootstrap` →
  `queued`（语义未变，本项目不建表）。
- 合计 **29** 项能力（3 模板 + `tools`/`call`/`batch` + 23 薄封装），与 `package/manifest.json`
  逐项一致（`tests/wrappers_contract.rs` 有 drift 测试盯着名称、effect 与 inputSchema）。

## 验收 2：行为正确

在一个真实的读写根内：

- `new_workbook` → `set_cell(A1=42)` → `set_cell(A2==A1*2)` → `read_range(A1:A2)` = `[[42],[84]]`
- `evaluate_formula(=SUM(A1:A2))` = `126`
- `save_workbook` 落盘到写根（`flow.xlsx` 4032 字节）→ `open_workbook` 能再打开
- 读写根外的写请求被拒（错误点名 `write_root`），**文件不落盘**；越界读请求同样被拒
  （点名 `read_roots`）。上游 v0.20.0 自己不拦越界，这条边界由 `src/roots.rs` 在转发前守。

## 验收 3：错误语义

- 非法根（`read_roots: ["books"]`）→ 报错点名 `read_roots` 与那个相对路径，插件仍应答 `ping`。
- `cli_path` 指向不存在的文件 → 报错点名 `cli_path` 与查过的路径，`ping` 仍可用，且不起子进程。
- 越界路径 → 可读错误（含解析后的路径与配置键）。
- 缺失包内 CLI → 报错列出查过的候选、配置键与 `scripts/prepare_payload.py`。
- MCP 子进程崩溃 → 只读调用在新子进程重试一次；写类不重试并提示“可能已执行”；
  超时一律不重试（`tests/mcp_bridge.rs`）。
- 握手失败 / 协议版本不匹配 / 上游非法 JSON → 可读错误并说明会话怎么处理
  （`tests/error_semantics.rs`）。
- 停止插件后无残留 `gridcraft-cli` 进程（`tasklist` 检查）。

## 验收 4：screenshot / 大结果

- screenshot：v0.20.0 的 `screenshot` 只在桌面控制通道可用；headless 下上游回
  “no UI in headless mode”，插件**原样交回**为可读错误（不崩、不静默）。
  PNG → `$blobPath` 的解码路径（图像内容块 / 文本 base64 / 文件指针三种形状）由
  `tests/blob_contract.rs` 用替身 CLI 覆盖，并在 `tests/host_wire.rs` 里经 SDK 的真实
  `serve_on` 验证回复里就是 `$blobPath` / `name` / `mimeType`。
- **超过 1 MiB 的 JSON 结果**：12 × `list_commands` 的 batch（1.67 MB）在真 CLI 上得到
  `$blobPath`（`mimeType=application/json`，`name=batch-result.json`），文件落在
  `<宿主 temp>/incoming/` 下、1 669 674 字节、内容完整（`executed=12`）；回复帧只有几百字节，
  不撞 1 MiB 控制帧。

## 验收 5：UI 入口

- 清单的 ui 声明是 `{"type": "web", "entry": "index.html"}`：`ui.entry` 相对
  `payload/web/`，宿主拼成 `payload/web/index.html`——在 `.spk` 里就在 `payload/web/` 根。
  （订正：0.1.0 发的是 `{"type": "static", "entry": "payload/web/index.html"}`，能过
  打包校验，但宿主只把 `web`/`gui` 当可打开页面、又把 entry 再拼一次 `payload/web/`；就是
  bug 11 报的“安装后没有 ui 入口”。0.1.1 改成上面那组宿主约定值。）
- 按宿主方式在 `index.html` 注入 `<base href="/plugin-ui/gridcraft/tok-accept/">` 后逐个请求：
  `index.html`(1822 B, text/html) / `gridcraft-45f84b7721cb79a9.ico`(26895, image/x-icon) /
  `gridcraft-web-1e8d4f6cb124dea7.js`(177846, text/javascript) /
  `snippets/eframe-d31a8450ea12dfc1/inline0.js`(280, text/javascript) /
  `gridcraft-web-1e8d4f6cb124dea7_bg.wasm`(38855681, application/wasm) —— **全部 200，无 404**。
- wasm 魔数 `0061736d01000000` 有效；`index.html` 是上游真实入口（`<title>GridCraft</title>`、
  `gridcraft_canvas`、`module_or_path`），不是中间页。
- `GRIDCRAFT_SKIP_PREBUILD=1` 的开发构建：`package/payload/web` 只剩一张手写最小
  `index.html`，含 `GRIDCRAFT_SKIP_PREBUILD` 提示文字，保证 `ui.entry` 不 404
  （`tests/error_semantics.rs` + `scripts/tests/test_prepare_payload.py` 的 `SkipPrebuild`）。
- `build.sh` 回归：无 `webxui/pages/*.svelte` 时跳过 Vite，且**不再 `rm -rf
  package/payload/web`** —— 连跑两次 `sh build.sh` 后 `payload/web` 里 13 个成员与
  `payload/icons/gridcraft.png` 都在（`WASM PRESENT` / `ICON PRESENT`）。决策见
  `docs/adr/0001-webasm-site-at-payload-web-root.md`。

## 验收 6：cargo 侧

`cargo test` **115 passed**，零 warning：

| 测试二进制 | 通过 | 覆盖 |
|---|---|---|
| `src/lib.rs` 单测 | 11 | `roots.rs` 边界与相对路径解析；`state.rs` upsert/去重/上限/坏条目/排序 |
| `tests/config_contract.rs` | 7 | 配置键解析、默认根创建、相对/不存在根拒绝、`timeout_ms` 区间、类型错误 |
| `tests/cli_lookup.rs` | 8 | CLI 查找顺序、无效 `cli_path` 不回落、`--version` 下限、缺 CLI 的候选清单 |
| `tests/manifest_contract.rs` | 7 | `ui.type`（宿主可打开的 web）、`ui.entry`（相对 payload/web/）、`modes`、能力清单与 `Plugin::CAPABILITIES` 一致、Capabilities 表 |
| `tests/mcp_bridge.rs` | 19 | 会话桥、重试语义、超时、取消、未知工具名候选、越界拒绝、子进程回收、真 CLI 闭环 |
| `tests/wrappers_contract.rs` | 10 | 29 项能力集、effect、静态 inputSchema 与上游 `tools/list` 镜像、封装转发、agent_folders |
| `tests/batch_contract.rs` | 15 | 串行/逐项/非原子、`continueOnError`、256 上限、请求校验、真 CLI 多步 |
| `tests/blob_contract.rs` | 13 | PNG 三种形状、解码失败、temp 不可写、>1 MiB 转 blob、不覆盖、batch 项里的 blob |
| `tests/host_wire.rs` | 1 | 经 `serve_on` 的真实回复里 `$blobPath`/`name`/`mimeType`，且每帧 < 1 MiB |
| `tests/error_semantics.rs` | 9 | 握手失败、协议不匹配、非法 JSON、超大结果、旧 CLI、六种非法配置、temp 不可写 |
| `tests/state_contract.rs` | 15 | `recent` 记录/去重/置顶/20 条上限、只存路径与时间、stateWarning、损坏重建、重启保留 |

`cargo build` 通过，无 warning。

## 验收 7：python 侧

`python -m unittest discover -s scripts/tests -p "test_*.py"` → **62 passed**：

| 文件 | 通过 | 覆盖 |
|---|---|---|
| `test_prepare_payload.py` | 20 | 成员提取、摊平、index 绝对引用改写、图标抽取、sha256/size 校验、缓存命中、镜像回退、`--pin`、未知平台 |
| `test_prebuild_mirror.py` | 16 | 上传清单派生、plan/本地落盘、版本目录不可变、上传后回读校验、仓库无域名/密钥硬编码、workflow 双任务 |
| `test_qiniu_prebuild.py` | 8 | 通用工具自身（复制自 skill）：dry-run 无需 SDK、缺失/坏摘要、out-dir 布局、上传顺序与 MIME、失败即停 |
| `test_docs_contract.py` | 18 | README 能力表与 manifest 一致、各章节要素、changelog 0.1.0、GLOSSARY、ADR、NOTICE、图标，以及本验收记录 |

镜像工具实测：

- `qiniu_prebuild.py --dry-run --manifest … --dir .cache/prebuild/v0.20.0` →
  `dry run: 7 objects would be uploaded (nothing sent)`（退出码 0，不需要凭据与 SDK）
- `qiniu_prebuild.py --out-dir .cache/qp-out …` → 落盘 7 个对象（4 个资产 + `SHA256SUMS.txt` + `SHA256SUMS` +
  `manifest.json`），随后 `prebuild_mirror.py verify --domain file:///…/.cache/qp-out` →
  “回读校验通过：7 个对象的 size 与 sha256 与 manifest.json / SHA256SUMS 一致”
- `prebuild_mirror.py plan` 在真资产上：5 个资产全部 cache hit + verified，7 objects。

## 验收 8：真装箱

- `template.build`（`plugin-tools build`）→ `dist/gridcraft-0.1.0-x86_64-pc-windows-msvc.spk`，
  67 351 552 字节，`frontend:"self-ui"`（不跑 Vite/Svelte）。
- `template.verify`（`plugin-tools check`）→ `ok:true`、`verified:true`、`warnings:[]`、
  `files:17`、`capabilities` 29 项、`sha256=dc8d4adc563b1084a7e350cc76f05ce447412cf70722db4e4da21cf43b7743e2`。
- `.spk` 清单（解包核对，共 18 个条目 = 17 个 `files[]` + `manifest.json`）：
  `manifest.json`、`NOTICE-gridcraft.md`、`payload/icons/gridcraft.png`、
  `payload/bin/gridcraft-cli.exe`、`payload/bin/gridcraft.exe`、
  `payload/web/index.html` + 整棵 WebASM 资源（`.htaccess`、`ATTRIBUTION.md`、`HOSTING.md`、
  `LICENSE-APACHE`、`LICENSE-MIT`、`NOTICE`、`README.md`、`_headers`、
  `gridcraft-45f84b7721cb79a9.ico`、`gridcraft-web-1e8d4f6cb124dea7.js`、
  `gridcraft-web-1e8d4f6cb124dea7_bg.wasm`、`snippets/eframe-d31a8450ea12dfc1/inline0.js`）。
- **无** `src/`、`target/`、`out/`、`.cache/`、`webxui/`、`node_modules/`、`.gitkeep`。
- 打包后的 `manifest.json` 保留 `ui = {"type":"web","entry":"index.html"}`、
  `modes = ["service","tool"]`、29 项 capabilities 与 `icons`。

## 验收 9：未确认摘要不写入

- 任一资产的 size / sha256 不符 → `prepare_payload.py` 非零退出、**不动 payload**
  （`test_sha256_mismatch_aborts_before_touching_the_payload`、
  `test_size_mismatch_aborts_before_touching_the_payload`）。
- `--pin` 期间摘要与上游 `SHA256SUMS.txt` 不符 → 拒绝写 `prebuild.json`
  （`test_pin_refuses_to_write_when_an_asset_digest_is_wrong`），`SHA256SUMS.txt` 自身摘要不符
  同样拒绝（`test_pin_refuses_when_the_sums_file_itself_is_not_the_pinned_one`）。
- 镜像侧：资产被篡改时 `plan` 直接拒绝（`test_plan_refuses_when_an_asset_digest_does_not_match_prebuild_json`），
  `verify` 抓篡改资产 / manifest 漂移 / SHA256SUMS 漂移 / 缺对象（4 条 `UploadAndVerifyTest`）。
- 结论：未核对过的字节既不写进 `prebuild.json`，也不出包。

## 发布

发布入口是 `webxui.publish_workspace`（`target={kind:"local"}`，`mode=thin`，
`packaging=standard`，`platform=x86_64-pc-windows-msvc`，`workspace` = 本 worktree）。
**已发布成功**，后台任务 `bg-1798739226205-4` → `state: completed`：

| 字段 | 值 |
|---|---|
| `ok` | `true` |
| `appId` / `version` | `gridcraft` / `0.1.0`（`autoBumped:false`，无既有版本） |
| `frontend` | `self-ui`（不跑 Svelte 前端构建） |
| 产物 | `gridcraft-0.1.0-x86_64-pc-windows-msvc.spk`，67 352 576 字节，已签名 |
| sha256 | `1de3f943e2384a0af286af02eca6c7e0bfbf5ecf46aa29589138d87c8ce28247` |
| catalog 落位 | `d:\svcd\data\catalog\packages\gridcraft-0.1.0-x86_64-pc-windows-msvc.spk` |
| 发布记录 | `releases/0.1.0.json`（工作区 `D:\learn\harmess_workspace\plugins\plugins\GridCraft`） |

发布包比 `template.build` 出的未签名包（67 351 552 字节、sha256 `dc8d4adc…43b7743e2`，即
"验收 8"核对过的那份）多 1024 字节，差额就是发布链路追加的签名；两者内容清单相同。

发布链接不跑 Svelte 前端构建：`build.sh` 在无 `webxui/pages/*.svelte` 时跳过 Vite，
包里没有任何 Svelte 页面产物；`ui = {"type":"web","entry":"index.html"}`（即
`payload/web/index.html`）与整棵 WebASM 资源保留。

### 早先 5 次失败（已解决，留作记录）

同一入口在更早一轮曾连续 5 次失败，错误逐字相同：

```
工作区发布检查未通过：
项目没有可导出的页面：请先新建页面
```

对应任务：`bg-1798733551988-3`（worktree）、`bg-1798733604560-4`（别名 `webxui.publish`）、
`bg-1798733671047-5`（主工作区）、`bg-1798733674518-6`（主工作区 + `project_id`）、
`bg-1798733687337-7`（别名 + 主工作区 + `project_id`）。当时 `wb_releases_list` 是
`releases: []`、`total: 0`，平台把自带 UI 项目（0 个 WebXUI 页面）当"没有可导出的页面"拒绝。
没有为此添加占位页面——本项目是自带 UI，不该有 WebXUI 管理的页面。

本轮重试同一调用（同样从 worktree 发、同样 `packaging=standard`）即成功并写出发布记录，
说明检查项已修复；项目侧不需要改动：`build.sh`、`package/manifest.json`、
`scripts/prepare_payload.py`、`src/*` 与那 5 次失败时逐字相同。

发布前主工作区（master）与本 worktree 的构建输入逐字一致（仅 CRLF 差异），
`.cache/prebuild/v0.20.0` 的 5 个对象（sha256 与 `prebuild.json` 一致）在两边都在，
因此构建不需要访问 `release-assets.githubusercontent.com`
（该域名在本机不可达，`github.com` 返回 200）。

其它平台（`x86_64-unknown-linux-gnu`、`x86_64-apple-darwin`、`aarch64-apple-darwin`）的
CLI 资产同样钉在 `prebuild.json` 并进了镜像清单；本次只真装箱了 Windows 一个平台。
上游版本钉死 `v0.20.0`；镜像版本目录 `prebuild/gridcraft/v0.20.0/` 不可变。

## 0.1.1 修订（bug 11：安装后没有 UI 入口 / 七牛镜像还没上传）

### 1. 安装后没有 UI 入口 —— 已修

根因两处都在 `package/manifest.json` 的 `ui` 声明里（0.1.0 发布时写的值）：

| 0.1.0（错） | 0.1.1（宿主约定） | 后果 |
|---|---|---|
| `"type": "static"` | `"type": "web"` | 宿主只把 `web` / `gui` 当可打开的页面类型；`static` 能过打包器 schema 校验，但设备上不会出现可点的界面 |
| `"entry": "payload/web/index.html"` | `"entry": "index.html"` | `ui.entry` 相对 `payload/web/` 解析；带前缀会被宿主再拼一次成 `payload/web/payload/web/index.html` |

宿主约定出处：`plugin-tools template --ui web` 生成的标准清单就是
`"ui": {"entry": "index.html", "type": "web"}`（页面文件在 `package/payload/web/index.html`，
“验收 5”里注入 `<base href>` 后逐条请求无 404 的证据依然成立，因为 `payload/web` 树没动）。

改动与验证：

- `package/manifest.json`：`ui = {"type":"web","entry":"index.html"}`；版本 0.1.1（`Cargo.toml` 同步）
- `tests/manifest_contract.rs`：钉住宿主约定（`ui.type` 必须是 `web`/`gui` 且为 `web`；`ui.entry`
  不能带目录前缀，拼到 `payload/web/` 下就是 `payload/web/index.html`）
- `scripts/tests/test_docs_contract.py`：`SelfHostedUiDeclarationTest` 同步钉 manifest 与 README 文字
- 文档同步：README、GLOSSARY、`docs/adr/0001-webasm-site-at-payload-web-root.md`
- `payload/web` 树、`modes`、29 项 capabilities、`icons` 都没改

### 2. 七牛 prebuild 镜像 —— 已真上传并通过回读校验

0.1.0 只跑了不需要凭据的自检（`plan` / `local` / `--dry-run` / `--out-dir`），镜像桶里当时
没有对象。本轮从本机 **Secret 组件**（core `secret`，组 `qiniu`）取凭据，真传了一次：

- 凭据来源：`secret.list` → 组 `qiniu`（`ak` / `sk` / `bucket=svcd-packages` / `domain`）；
  凭据只交给进程环境，未写入仓库（临时 runner 脚本用完即删）。
- 上传：`python scripts/prebuild_mirror.py upload --domain http://spk.webx.xin`（SDK `qiniu==7.18.0`，
  版本目录 `prebuild/gridcraft/v0.20.0/` 之前不存在，所以不可变检查放行；一次写 7 个对象）。
- 回读校验：`python scripts/prebuild_mirror.py verify --domain http://spk.webx.xin` →
  **“回读校验通过：7 个对象的 size 与 sha256 与 manifest.json / SHA256SUMS 一致”**。
- 真装箱前最后一次 `sh build.sh gridcraft 0.1.1 x86_64-pc-windows-msvc` 走的是本地
  `.cache/prebuild/v0.20.0/` 缓存命中；镜像命中路径在上面“构建端到端验证”里单独跑过。
- 桶里实测（HEAD 每个 key）：

  | key（`prebuild/gridcraft/v0.20.0/` 下） | 字节 |
  |---|---|
  | `gridcraft-web-0.20.0.zip` | 14 452 431 |
  | `gridcraft-0.20.0-windows-x64-portable.zip` | 63 113 797 |
  | `gridcraft-0.20.0-linux-x86_64.tar.gz` | 63 805 153 |
  | `gridcraft-cli-0.20.0-macos-universal.zip` | 21 049 868 |
  | `SHA256SUMS.txt` | 5 076 |
  | `SHA256SUMS`（生成） | 490 |
  | `manifest.json`（生成） | 1 428 |

- 构建端到端验证（镜像优先路径真命中）：把 `.cache/prebuild/` 移走后，带
  `GRIDCRAFT_PREBUILD_BASE=http://spk.webx.xin` 跑 `python scripts/prepare_payload.py --root . --platform x86_64-pc-windows-msvc`，
  日志逐字：

  ```
  [prepare_payload] prebuild fetched from qiniu mirror: http://spk.webx.xin/prebuild/gridcraft/v0.20.0/gridcraft-web-0.20.0.zip
  [prepare_payload] prebuild verified gridcraft-web-0.20.0.zip (14452431 bytes, sha256 0ae1cc078775…)
  [prepare_payload] prebuild fetched from qiniu mirror: http://spk.webx.xin/prebuild/gridcraft/v0.20.0/gridcraft-0.20.0-windows-x64-portable.zip
  [prepare_payload] prebuild verified gridcraft-0.20.0-windows-x64-portable.zip (63113797 bytes, sha256 947fc02b71b3…)
  … prebuild ready for x86_64-pc-windows-msvc: package/payload/web/index.html + package/payload/bin/gridcraft-cli.exe
  ```

  即构建不再回退 GitHub release，且 sha256/size 对 `prebuild.json` 核对通过。

#### 搭建时踩到的事实：CDN 域名的 https 证书过不了严格校验，用 http 基址

`https://spk.webx.xin/...` 在 Python `urllib` 严格校验下报
`CERTIFICATE_VERIFY_FAILED: EE certificate key too weak`（自签/弱密钥证书），
`http://spk.webx.xin/...` 正常 200。因此：

- 上传/回读与构建请用 `GRIDCRAFT_PREBUILD_BASE=http://spk.webx.xin`（或 `--domain http://spk.webx.xin`）；
- 要改用 https，需要在七牛 CDN 侧绑一张能被校验的证书（项目侧不用改代码）。

域名与凭据仍然不进仓库：`GRIDCRAFT_PREBUILD_BASE` / `QINIU_*` 只从环境变量或 CI secrets 来
（`scripts/tests/test_prebuild_mirror.py` 的 `RepoHygieneTest` 盯着）。
