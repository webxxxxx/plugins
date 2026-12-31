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

- `ui.entry = payload/web/index.html`，在 `.spk` 里就在 `payload/web/` 根。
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
| `tests/manifest_contract.rs` | 7 | `ui.entry`、`ui.type`、`modes`、能力清单与 `Plugin::CAPABILITIES` 一致、Capabilities 表 |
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
- 打包后的 `manifest.json` 保留 `ui.entry = payload/web/index.html`、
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
`packaging=standard`，`platform=x86_64-pc-windows-msvc`）。**共尝试 5 次，全部在后台任务里
失败**，错误逐字相同：

```
工作区发布检查未通过：
项目没有可导出的页面：请先新建页面
```

| # | 调用 | 参数 | 后台任务 | 结果 |
|---|---|---|---|---|
| 1 | `webxui.publish_workspace` | workspace=本 worktree | `bg-1798733551988-3` | failed，同上错误 |
| 2 | `webxui.publish`（别名） | workspace=本 worktree | `bg-1798733604560-4` | failed，同上错误 |
| 3 | `webxui.publish_workspace` | workspace=项目主工作区 | `bg-1798733671047-5` | failed，同上错误 |
| 4 | `webxui.publish_workspace` | workspace=项目主工作区 + `project_id=proj-07f1dfd86473` | `bg-1798733674518-6` | failed，同上错误 |
| 5 | `webxui.publish`（别名） | workspace=项目主工作区 + `project_id=proj-07f1dfd86473` | `bg-1798733687337-7` | failed，同上错误 |

现场事实（可复现）：

- 已装 WebXUI **0.3.211**（`svcd_services`）；`wb_project_get` 显示
  `kind=complex`、`self_hosted_ui=true`、`workspace=D:\learn\harmess_workspace\plugins\plugins\GridCraft`。
- `wb_releases_list` → `releases: []`、`total: 0`（没有任何发布记录落地）。
- 主工作区（master，含 1–9 号票）与本 worktree 的 `build.sh` / `package/manifest.json` /
  `scripts/prepare_payload.py` / `src/*` 内容完全一致（仅 CRLF 差异），所以这不是"源码不同"
  导致的；把 `.cache/prebuild/v0.20.0` 的 5 个对象（sha256 与 `prebuild.json` 一致）复制进主
  工作区后重试，仍是同一条错误。
- 主工作区从零下载不可行：`release-assets.githubusercontent.com` 在本机不可达
  （`curl: (7) Failed to connect ... after 2240 ms`，而 `github.com` 返回 200），因此缓存是
  必需的输入。
- 错误来自发布检查把本项目当作"0 页项目"（自带 UI 项目本来就没有 WebXUI 管理的页面），
  5 次调用都没进到标准 spk 发布分支。按"平台工具报错不继续在平台内部排查"的约束，没有继续
  深挖平台内部，也**没有**用一个占位页面去糊弄这条检查——那与自带 UI 约束直接冲突。

发布尝试没有影响已核对过的产物：

- 可直接发布的包：`dist/gridcraft-0.1.0-x86_64-pc-windows-msvc.spk`，67 351 552 字节，
  sha256 `dc8d4adc563b1084a7e350cc76f05ce447412cf70722db4e4da21cf43b7743e2`，
  由 `template.build` + `template.verify`（`ok:true`、`warnings:[]`、29 capabilities）产出，
  内容即"验收 8"的清单。发布链路不跑 Svelte 前端构建：`build.sh` 在无 `webxui/pages/*.svelte`
  时跳过 Vite，包里没有任何 Svelte 页面产物。
- 待平台/用户决定：升级或修复 WebXUI 自带 UI 项目的发布检查（让它走标准 spk 分支），
  或由平台侧接受 `dist/` 里这份已校验的 `.spk` 作为 0.1.0 产物。
- 其它平台（`x86_64-unknown-linux-gnu`、`x86_64-apple-darwin`、`aarch64-apple-darwin`）的
  CLI 资产同样钉在 `prebuild.json` 并进了镜像清单；本次只真装箱了 Windows 一个平台。
- 上游版本钉死 `v0.20.0`；镜像版本目录 `prebuild/gridcraft/v0.20.0/` 不可变。
