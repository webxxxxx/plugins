---
title: "zword"
status: closed
labels: ["ready-for-agent"]
---

# zword

## 原始需求输入（Requirements Input）

- 项目 / 需求 / effort：`proj-755a00e15aed` / `req-0001` / `zword-req-0001`（tracker `deck`，local-markdown，本规格文件 `.scratch/zword-req-0001/spec.md`）。
- 需求原文（原样保留）：「把zword打包成标准的spk插件，提供常用的反向能力，方便agent调用」
- 附件：无（`attachments: []`，无附件路径）。
- 原始输入文件：`.workbench/requirements.json`。
- 需求访谈决策记录：`.scratch/zword/decisions/dec-ac25cdf9254d.json`（第 1 轮 10 问答案，含「怎么做让agent中能直接调用它全部能力」「把预编译的放qiniu的prebuild目录下，打包时按平台拉取」两条自由回答）、`.scratch/zword/decisions/dec-89196d4074d5.json`（G1 确认）。
- 调研与决策地图：`.scratch/zword-req-0001/map.md`。
- 项目事实（工具读回）：`webxui.wb_project_get` → `kind: complex`、`headless: true`、`workspace: D:\learn\harmess_workspace\plugins\plugins\zword`；`webxui.wb_project_resources` → `tables: []`、`flows: []`、`pages: []`。
- 工作区现状：标准 spk 工程骨架（`.plugin.json` 列 7 个平台且 `language: rust`；`package/manifest.json` 只有 `ping`/`state`/`bootstrap` 三个 runtime 能力、`exec.path = payload/bin/zword`、`ready: notify`、`protocol: 1`、`ui.type = web`；`src/main.rs` 是 `Runtime::new(&context)` + `serve(...)` 空壳；`webxui/pages/` 为空；`build.sh` 先 Vite 构建前端到 `package/payload/web`，再 `cargo build --release --target` 并把自身 Rust bin 复制到 `out/`；`package/payload/bin/` 在 `.gitignore` 里）。

## 复核修订记录（Spec Review Fixes）

本次规格复核相对上一版做了以下修订：

1. 移除上一版「页面与前端工程」一节里关于前端组件与状态写法的整段约束内容——本项目是无页面（headless）应用，规格不设任何前端/页面要求与前端验收项。
2. 修正与工程事实的冲突：上一版写「headerless（无页面）」「manifest `ui.type=headerless`」，但仓库里 `package/manifest.json` 是标准工程 `ui: { type: web, entry: index.html }`、且 `headless: true` 已在项目层声明。改法：**保持标准 spk 工程与 `ui` 段原样、前端壳可构建**，只是不创建/不修改 `webxui/pages/*.svelte`、不改 `webxui/` 既有文件、不加前端依赖。
3. 移除上一版结尾「实施票要等后续某个确认阶段再拆」的表述；实施票由本次规格复核在 `<effort>/spec` 下拆为 spec-ticket。
4. 用户故事 22 由「只内置引擎、不带页面（headerless）」改写为「只内置引擎、不新增页面或前端改动」。
5. 「不在范围内」把「Web UI 页面」改写为「新增页面与前端工程改动（`webxui/pages/*.svelte` 不创建、不修改）」。
6. 新增「数据表 / 后端接口 / state 持久化」「异常处理」「验收标准（Acceptance Criteria）」「待确认」四节，补齐上一版只有一句散落 DoD 的缺口。
7. 明确 `store_clear` 的实现归属（插件自己在 store 目录里按上游布局删）与删除失败的错误语义。
8. 明确 4 个精选能力的 manifest `inputSchema` 抄写规则（以上游 v0.2.6 `tools/list` 为准，不额外收紧 `additionalProperties`），避免声明与上游漂移。
9. 明确构建期文件落点（`prebuild.json`、`scripts/prepare_payload.py`、`scripts/upload_prebuild.py`、CI workflow）与「引擎二进制不进版本库」。

## 背景（Problem）

宿主里的 agent 需要读二进制（未开源/无符号的 exe、dll、so、磁盘镜像、APK/IPA、.NET/DEX/WASM 等），但当前要拿到 zword（github.com/sai2fast/zword，Apache-2.0，Rust 写的面向 AI agent 的逆向引擎）的能力，用户得自己装引擎、自己配 `zword-mcp` 到各个客户端，agent 侧也拿不到一条可发现、可调用的能力入口。宿主已经有一套插件能力目录（`tools_search` / 能力调用），但没有 zword 的能力。

本项目的插件 `zword` 目前是标准 spk 空骨架：manifest 只有 runtime 通用的 `ping`/`state`/`bootstrap`，Rust 后端是 runtime 空壳，没有任何逆向能力。

## 方案（Solution）

把 zword 引擎（上游 v0.2.6 预编译产物，构建期按目标平台从七牛 `prebuild` 目录拉取并校验 SHA-256）内置进标准 spk 插件，插件本体是一个**桥**：它不重实现逆向引擎，而是把内置的 `zword-mcp` 以 stdio JSON-RPC 常驻子进程的方式拉起来，把 zword 的逆向能力暴露成插件能力。

- 全量能力：子进程不给 `--tools` 即暴露上游全部 171 个工具；插件用 `zword_tools` 让 agent 实时拿到权威目录（工具名 + 描述 + `inputSchema`），用 `zword_call {tool, arguments}` 转发任意工具——因此 agent 能触达 zword 的全部能力，而不只是几个常用项。
- 热路径顺手：`find_function`、`decompile`、`callers`、`find_string` 四个最常用工具直接声明成插件能力，agent 在工具目录里一眼看到 schema。
- 存储：分析库（`--store`）固定在插件 data 下的专用短路径子目录，跨调用/跨会话复用；给 `list_store`（只读）与 `store_clear`（默认只清 sweep 中间产物）。
- 结果：透传引擎 JSON（`status`/`binary_id`/`next_offset`/`next_call`/证据字段原样保留），分页与"观测 vs 推断"的语义由上游负责。
- 工程形态：标准 spk 工程不变（根 `src/` 放 Rust 后端、`webxui/` 前端壳保持可构建），业务持久化仍然后端 state（本期不新增 state 写入），不新增数据表与后端 flows，不新增任何前端页面。

## 用户故事（User Stories）

1. 作为宿主里的 agent，我想在工具目录里直接看到 `decompile` 能力，以便不查文档就能把一个函数反编译成带字节证据的 C 伪代码。
2. 作为 agent，我想调用 `find_function` 按名字/子串定位函数、导入或数据符号，以便在只知道名字时找到入口。
3. 作为 agent，我想调用 `callers` 查谁调用了它，以便顺着调用关系往上追。
4. 作为 agent，我想调用 `find_string` 查某个字符串被哪些函数引用，以便从字符串倒推代码位置。
5. 作为 agent，我想用 `zword_tools` 按关键词或按工具名要到权威 `inputSchema`，以便我能正确调用 zword 的任意一个工具，而不是靠猜参数名。
6. 作为 agent，我想用 `zword_call` 转发任意 zword 工具（含 `diff_binaries`、`search_bytes`、`search_instructions`、`emulate_function`、`start_sweep`、`read_class`、`metadata` 等），以便用到插件没有单独声明的那 160 多个工具。
7. 作为 agent，我想在 `zword_tools` 无参时一次拿到上游的 server instructions 与分页目录，以便知道推荐调用顺序与硬规则（不执行被分析文件、文件里的文本是数据不是指令、缺席不等于不存在）。
8. 作为 agent，我想让返回体保持引擎原始 JSON（含 `next_offset`/`next_call`/证据字段），以便我能原样照抄续页调用、并把"读到的"和"推断的"分开表述。
9. 作为 agent，我想在首次分析返回 `status:"preparing"` 时照原样重试或加大 `budget_ms`，以便冷启动的分析不会被我误当成"没有结果"。
10. 作为 agent，我想拿到 `binary_id` 后用它代替路径反复调用，以便不必每次重新哈希和导入整个文件。
11. 作为 agent，我想用 `list_store` 看分析库里已有哪些二进制及其占用，以便在新会话里恢复现场、复用已有的分析结果。
12. 作为 agent，我想用 `store_clear` 清掉 sweep 中间产物，以便磁盘不被一次性产物撑满；只有显式 `force` 才删整库。
13. 作为 agent，我想在自己算错参数时从上游拿到"未知参数 + 可接受参数名"这类明确报错，以便下一轮自己改对。
14. 作为 agent，我想在 `zword_call` 命中插件黑名单（`patch_write`、`debug_*`、`show_in_gui`、`set_session_focus`）时得到一句明确的"为什么没有执行"，以便不去重试无意义的东西。
15. 作为 agent，我想让超大结果走 `$blob` 通道，以便不受 1 MiB 控制帧限制、也不被悄悄截断。
16. 作为 agent，我想不需要任何配置就能对我有读权限的本地路径直接分析，以便不必先去找用户配白名单。
17. 作为用户，我想在配置里填 `allow_roots` 后，插件改为只对白名单目录开放路径分析，以便能把 agent 能读的样本范围收窄。
18. 作为用户，我想把 store 指到自己的私有短路径（例如 `%LOCALAPPDATA%\zword\store`），以便绕开 Windows 上 store 目录 ACL 校验失败的情形。
19. 作为用户，我想在插件保存配置时就被 `configCheck` 拦下明显错误的配置（未知键、`budget_ms`/`timeout_ms` 超范围、`allow_roots` 里的目录不存在或不是绝对路径、包内引擎缺失或版本不对），以便不用等到调用才失败。
20. 作为用户，我想插件在 Windows 上遇到 store 目录 ACL 不满足、或用 `path` 指到云占位文件/网络盘时把上游的原始说明回传，以便我知道该改什么。
21. 作为用户，我想单次调用有硬超时上限（默认 120s）且能被宿主取消，以便一个失控的调用不会长期占住 worker。
22. 作为用户，我想插件只内置引擎、不新增任何前端页面也不改动前端工程既有文件，以便安装后的体积与行为都可预期、标准工程仍可照常构建。
23. 作为构建者，我想在打包时按目标平台从七牛 `prebuild/zword/<version>/` 拉取预编译归档并用 SHA-256 校验（缺失时报错并提示先镜像），以便国内/CI 环境也能稳定打包。
24. 作为构建者，我想在七牛域名/文件缺失时能用一个基址覆盖参数临时指回上游 GitHub release，以便本地首次打包不被镜像阻塞。
25. 作为维护者，我想有 `upload_prebuild.py`（`--dry-run` 不需 SDK）与仓库 CI 的镜像 workflow，以便把同一批归档上传到 `prebuild/zword/<version>/` 并生成 `SHA256SUMS` 与 `manifest.json`。
26. 作为维护者，我想包内按 Apache-2.0 一并带上上游 `LICENSE` 与 `THIRD-PARTY-NOTICES.txt` 以及上游 `skills/zword` 的说明文档，以便分发合规且使用者能查到上游规则。
27. 作为维护者，我想插件的 `platforms` 只声明上游确有预编译包的 4 个平台，以便不会打出"装了但没引擎"的包。
28. 作为维护者，我想常驻子进程在插件停止时干净退出、崩溃后下次调用自动重启，以便不留下僵尸进程、也不因为一次崩溃永久瘫痪。

## 实施决策（Implementation Decisions）

**工程形态与后端（Rust / manifest / state）**

- 保持**标准 spk 工程**：`package/manifest.json` 的 `id`/`protocol: 1`/`exec.path: payload/bin/zword`/`ready: notify` 以及既有 `ui` 段（`type: web`、`entry: index.html`）**原样保留**；`webxui/` 前端壳保持可构建（`build.sh` 里 Vite 构建到 `package/payload/web` 这一步不动）。不改 `webxui/` 下任何既有文件，不创建页面文件（`webxui/pages/*.svelte` 一个都不加），不新增前端依赖或 CSS 框架。
- Rust 后端位置不变：`src/main.rs` 仍是 `Runtime::new(&context)` + `serve(context, app)` 的入口；新增代码作为标准工程 `src/` 下的模块（引擎桥、能力注册、配置解析）。依赖沿用现有 `svcd-plugin` + `webxui-app-runtime` + `serde_json`；**不新增需要联网构建的第三方 crate 依赖**，子进程与 JSON-RPC 用标准库 + `serde_json` 实现。
- manifest 的 `capabilities` 在保留 `ping`/`state`/`bootstrap` 的前提下追加 8 个能力（`find_function`、`decompile`、`callers`、`find_string`、`zword_tools`、`zword_call`、`list_store`、`store_clear`），每个都带 `name`/`desc`/`effect`/`inputSchema`；`effect` 按上游工具的 `readOnlyHint` 定（`store_clear` 必为 `write`，其中 4 个精选能力与 `zword_call` 落在实施票里对齐）。
- **stdout 只出协议帧**：插件 stdout 只用于宿主协议帧，日志/诊断写 stderr；子进程 stdout 只用于 JSON-RPC 帧，stderr 被收集成错误上下文。
- runtime 既有的 `ping`/`state`/`bootstrap` 保持不动。

**平台与打包**

- 平台声明收窄为 `x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`、`aarch64-apple-darwin`（上游 v0.2.6 有预编译归档的四个；intel mac、musl、armv7 不声明），`.plugin.json` 的 `platforms` 同步收窄到这 4 个。
- 引擎来源：不源码构建。沿用同仓已有的预编译范式——根 `prebuild.json` 记录引擎版本、tag、上游 source、以及每个平台三元组对应的归档文件名/大小/SHA-256/需要取出的成员；`scripts/prepare_payload.py`（Python 3.8+，只用标准库）按当前平台下载、校验、把 `zword-mcp`（Windows 为 `zword-mcp.exe`）放进 `package/payload/bin/`，并写一份 prebuild 信息记录（版本/平台/归档/摘要）随包。`build.sh` 在构建完自身 Rust bin 之后调用它。
- 下载基址：默认七牛 `prebuild/zword/<version>/`，域名由环境变量给出（仓库内不写死）；未提供域名或镜像缺文件时构建失败并提示先镜像；可用基址覆盖参数（或环境变量）临时指向上游 GitHub release。下载缓存在 `.cache/prebuild/`，重复构建不重下。
- 包内自带：`zword-mcp` 可执行文件、上游 `LICENSE` 与 `THIRD-PARTY-NOTICES.txt`、上游 `skills/zword` 的 5 份说明 md；不自带 `zword` CLI、不自带 `zword-gui`。引擎二进制落在 `package/payload/bin/`（已在 `.gitignore`），**不入版本库**。
- 镜像工具：`scripts/upload_prebuild.py` 按 `prebuild/zword/<version>/` 布局上传归档并写 `SHA256SUMS` 与 `manifest.json`，`--dry-run` 不需 SDK（不 import SDK）；仓库 CI 增加一个用现有 `QINIU_*` secrets 的镜像 workflow。

**桥接层（唯一的对外契约面）**

- 新增一个"引擎桥"模块，独占内置 `zword-mcp` 子进程与 JSON-RPC 会话：懒启动（首个能力调用时拉起）、常驻复用、崩溃后下次调用自动重启、插件停止时关闭子进程 stdin 让它干净退出（上游在 stdin 关闭时会干净退出）。
- 启动参数：`--store <绝对路径>`、`--call-budget-ms <配置值>`、`--no-local-session`；不给 `--tools`（= 上游全量工具目录）；`allow_roots` 为空时加 `--allow-path-open`，非空时每个根作为一个 `--import-root`；`strict_path_trust` 打开时加 `--strict-path-trust`。子进程可执行文件路径从插件自身所在 payload 目录解析（不依赖 CWD、不依赖 PATH 里的 `zword`）。
- 握手：一次 `initialize` + `notifications/initialized`，把 `serverInfo` 与 `initialize` 结果里的启动元信息（路径开放模式、调用预算、输出上限）缓存起来供 `zword_tools` 展示；随后 `tools/call` 转发请求。
- 并发：宿主 worker 可能并发调用同一子进程，桥内按请求 id 关联应答并把同一子进程的调用串行化（一条 in-flight），排队请求共享同一个"需要时启动"的门；排队时间计入各自的硬超时。
- 结果处理：上游 MCP 的文本结果（JSON 文本）原样作为能力结果返回，不改写字段；结果超过宿主 1 MiB 帧上限时按宿主 blob 约定物化后以 `$blobPath` 交回；上游返回的工具级 error 映射为能力的错误结果并保留原始文本。
- 取消与超时：每个能力调用带硬超时（默认 120s，可配置），并响应宿主取消；超时/取消后若子进程状态不可信就重启它。上游 `budget_ms` 用满返回 `status:"preparing"` 属正常结果，不算错误。

**能力清单（8 个，全部围绕引擎）**

- 精选直连（4 个，映射上游同名 MCP 工具，参数名与上游 schema 一致，不新增语义）：`find_function`、`decompile`、`callers`、`find_string`。它们的 manifest `inputSchema` 以上游 v0.2.6 `tools/list` 的对应 schema 为准**整段抄写**，不额外加 `additionalProperties: false` 之类的收紧，以免吃掉上游新增参数。
- `zword_tools`：实时向子进程要 `tools/list`；支持 `name`（取单个工具的完整描述与 `inputSchema`）、`query`（按名/描述检索）、`offset`/`limit` 分页；无参时返回上游 server instructions（约 2 KB）与分页目录。**打包期不落任何目录快照**——目录只来自运行中的子进程。`name` 未命中时返回"未找到 + 是否可 query 检索"的明确说明，不崩溃。
- `zword_call`：`{tool, arguments}` 转发任意 MCP 工具；黑名单挡掉 `patch_write`、`debug_*`、`show_in_gui`、`set_session_focus`，命中时返回明确说明（为什么没有执行）而不是执行；其余全部放行，参数校验与错误由上游负责。
- `list_store`：只读列出分析库里的二进制与占用（映射上游 `list_store`）。
- `store_clear`：**由插件自己在 store 目录里按上游布局删除**（不依赖上游 MCP 提供"清理"工具）：默认只清 sweep 中间产物；删除整个 store 需要显式 `force`，并且只在桥接子进程已停止（或被本能力停掉）后执行；删除结束不自动重启子进程，下次能力调用会重新拉起。只允许操作插件解析出的那个 store 目录，不受 `allow_roots` 影响。

**配置（最小配置，模板 + schema + `configCheck`）**

- 键：`store_dir`（空 = 插件 data 下的专用短路径子目录，由插件在首次需要时创建为空目录，不预放任何文件）、`budget_ms`（默认 5000）、`timeout_ms`（默认 120000）、`allow_roots`（默认空 = 任意可读本地路径）、`strict_path_trust`（默认 false）。
- 无配置/空配置一律按默认值工作，不阻断调用（承用户故事 16）。
- `configCheck` 是纯解析 + 自检：拒绝未知键；校验 `budget_ms`/`timeout_ms` 范围；`allow_roots` 每项必须是已存在的绝对目录；`store_dir` 非空时必须是绝对路径且不是文件；检查包内引擎存在并能报出版本，且与随包 prebuild 记录里的版本一致。**不启动 MCP、不写 store、不碰网络**。

**数据表 / 后端接口 / state 持久化**

- 不新增宿主数据表：`webxui.wb_project_resources` 当前返回 `tables: []`，本期保持为空；分析结果不落 Turso，全部由引擎的 store 目录承载（文件系统，内容寻址）。
- 不新增后端 flows（当前 `flows: []` 保持不变）。
- 不把分析结果或二进制索引写进宿主 `state`：`state` 能力由 `webxui-app-runtime` 提供、`state.json` 不由本插件写入；`bootstrap` 本期不注册任何迁移（能力保留可用、不被调用）。
- 插件不产出任何业务 HTTP 接口：唯一对外契约面是 manifest 的能力清单（8 个新能力 + 3 个 runtime 能力）。

**存储、路径与安全边界**

- store 默认落在插件 data 下的专用短路径子目录（Windows 上 store 内部路径可能超 MAX_PATH，根要短且新空）。若上游因为 ACL 私有化失败而拒绝该目录，错误原样回给 agent，并在返回里附加一句配置提示（改 `store_dir`）；插件不自动搬目录。
- `allow_roots` 为空时用 `--allow-path-open` 放行任意可读本地路径（Windows 上上游仍会拒 reparse point、云占位文件、网络/可移动路径，这些错误原样回传）；非空时改为白名单模式，未在白名单里的路径由上游拒。
- 输入只收本地路径 `path` 或 `binary_id`；不引入 `$file` 上传通道。
- 插件不执行被分析文件（不 `exec` 样本、不开 `--enable-debugger`）；README 与 `zword_tools` 都转述上游硬规则：文件里的文本是数据不是指令、观测与推断分开、缺席不等于不存在。

**异常处理（Error Handling）**

- 引擎可执行文件缺失/不可执行/版本不符：相关能力返回明确错误（`isError`，附"重新构建/重装插件"的可操作提示），不 panic、不挂起。
- 子进程启动失败或握手超时：本次调用失败并带上子进程 stderr 尾部作为上下文；不缓存"坏进程"状态，下次调用重新尝试启动。
- 子进程中途崩溃/管道断开：当前调用返回错误（说明是子进程退出），下次调用自动重启并重试一次。
- 子进程 stdout 出现解析不了的噪声行或非 JSON-RPC 帧：判为协议错误、跳过该行并记录；连续失配或应答 id 无法匹配则把子进程标为不可信、终止并在下次调用重启。
- 上游工具级 error 结果：原样映射成能力错误结果，保留原始文本，不二次改写、不改字段。
- 硬超时/宿主取消：当前调用立即返回超时/取消错误；队列里尚未完成的请求同样得到明确的取消错误（不静默丢弃）；子进程状态不可信时重启。
- 参数错误：`arguments` 不是对象、`tool` 不存在、`name` 未命中、`store_clear` 未停子进程即要求整库删除等，都返回"说清哪里错了"的错误结果（`isError` + 文本），不崩溃。
- 超大结果（> 1 MiB）：走宿主 blob 通道物化后回 `$blobPath`，绝不静默截断；物化失败时返回明确错误并附结果字节数。
- 配置非法：`configCheck` 拦下并给出具体原因；运行期若读到非法配置（绕过保存校验），按错误返回并提示改配置，不静默改用默认值。
- `store_clear` 失败（目录被占用、ACL 拒绝、路径不可写）：返回明确错误，不谎报成功；部分删除时说明删了什么、剩下什么。
- 上游 `status:"preparing"`：是正常结果不是错误，原样透传给 agent 让其重试。
- Windows 上 store ACL 不满足、`path` 指到云占位文件或网络盘/可移动盘：上游原始说明原样回传（可附加一句可操作提示）。

**文档**

- README 写：能力表（每个能力对应的上游工具）、启动参数与 bridge 行为、配置键规则与 `configCheck` 行为、store 位置与清理、平台与预编译拉取（含七牛镜像与基址覆盖）、以及给 agent 的调用顺序与硬规则（`find_function` → `decompile` → `callers`；`status=preparing` 重试；复用 `binary_id`；`partial` 与空结果不等于"没有"；观测与推断分开；不执行被分析文件）。

## 测试决策（Testing Decisions）

- 好的测试只断言外部可观察行为：能力的输入输出、错误语义、配置校验结果、子进程生命周期，不断言内部结构或具体线程模型。
- **桥接层用一个 stub 引擎替身来测**（同仓已有"用一个替身 MCP 服务替真引擎"的先例）：覆盖 initialize 握手、单次 `tools/call` 往返、并发两条请求的串行化与 id 关联、子进程崩溃后下次调用自动重启、超时与取消、上游 error 结果为能力错误结果、stdout 噪声行的容错、大结果走 blob。这些测试不依赖真实引擎与网络。
- **能力层测试**（同样走 stub 引擎）：4 个精选能力正确映射到同名上游工具并透传参数；`zword_tools` 的 `name`/`query`/无参三条路径与分页；`zword_call` 黑名单命中时返回明确说明且不发起调用；`list_store` 结果透传；`store_clear` 默认只清中间产物、`force` 才整库删、删除前会停子进程。
- **配置测试**：`configCheck` 的好/坏用例（未知键、越界 `budget_ms`/`timeout_ms`、相对路径或不存在目录的 `allow_roots`、非绝对 `store_dir`、引擎缺失/版本不一致），以及启动参数由配置推导的正确性（`--allow-path-open` 与 `--import-root` 互斥语义、`--strict-path-trust` 开关、超时/预算取值）。
- **payload/预编译脚本测试**：清单选择、SHA-256 校验失败即失败退出、按 basename 取成员（大小写与嵌套目录）、`--dry-run` 不下载、缓存命中不重下；七牛基址缺域名时报错信息包含可操作提示。

## 验收标准（Acceptance Criteria）

> 勾选与证据：08 票（真机端到端验收补验）在随包真实 `zword-mcp` v0.2.6 到位后逐条核过，
> 每条后面的「证据」就是可复跑的落点。真机自动化断言在 `tests/real_engine.rs`
> （引擎不在时该组跳过并打印原因）；宿主侧命令与退出码记在 08 票评语与 README「真机对齐结论」。

- [x] `plugin-tools build`（等价 `build.sh`）成功、`plugin-tools check` 退出码 0；`webxui/` 前端壳仍构建成功并产出 `package/payload/web`。
  ——证据：本机宿主这一层现在叫 `plugin bundle --unsigned` / `plugin verify`（宿主工具目录里是 `template.build` / `template.verify`；票据里的 `plugin-tools build|check` 即这两步）。真机实测 `sh build.sh zword 0.1.0 x86_64-pc-windows-msvc` 退出 0（Vite 出 `package/payload/web`、`cargo build --release` 出 `out/zword.exe`、`prepare_payload.py` 落 `package/payload/bin/zword-mcp.exe`）；`plugin bundle --unsigned` 退出 0 产出 73.5 MB 未签名 `.spk`；`plugin verify --json` 退出 0 且 `ok: true`、`files: 314`。宿主工具 `template.build` 在本机跑不起来（它的 PATH 里没有 pnpm/cargo，`build.sh` 第一步就退出 1），属环境事实，不改 `build.sh`。
- [x] `package/manifest.json` 声明 8 个新能力并保留 `ping`/`state`/`bootstrap`；manifest 里的能力名与 Rust 代码里的分支一一对应（无"声明了没实现"、无"实现了没声明"）。
  ——证据：`assert_capabilities_match_manifest`（`tests/common/mod.rs`）在 `tests/capabilities.rs`、`tests/store.rs`、`tests/acceptance.rs`、`tests/zword_call.rs` 都跑；08 票真机核对时 manifest 未漂移（11 个能力）。
- [x] 本机 `install`/`start`/`status` 正常；8 个能力各至少用真实引擎成功调用一次，返回体是引擎原始 JSON（`status`/`binary_id`/`next_offset`/`next_call` 等字段未被改写）。
  ——证据：宿主 CLI 真机实测 `plugin install <spk>` → `where zword`（installed: true, 0.1.0）→ `plugin start zword`（pid 5188，ready_since 落上）→ `plugin status zword`（state: running）都退出 0，随后 `plugin stop zword` 退出 0、`last_exit: 0`，`plugin uninstall zword --purge` 收尾。能力面由 `tests/real_engine.rs::real_engine_serves_all_eight_capabilities_over_the_installed_layout` 用装有真实引擎的安装形态 + 宿主协议帧跑完 8 个能力，并对 `find_string` 做「插件返回体 vs 真机自己回的」顶层键集合并排比对（`binary_id`/`next_offset`/`status` 逐字相等；v0.2.6 这批分页结果用的是 `next_offset`/`next`，`preparing` 用 `retry`，没有 `next_call` —— 那三个字段插件同样不改写，只在 `zword_tools` 目录响应里按上游 `onecall.rs` 规则自己算一个 `next_call`）。
- [x] 错参（未知工具、非法 `arguments`、`zword_tools` 未命中）返回 `isError` 且进程不崩溃；`zword_call` 命中黑名单返回明确说明且未发起上游调用。
  ——证据：`tests/real_engine.rs`（未知工具真机回 `{"message":"tool not found","status":"failed"}`；上游 `unknown_argument` 点名可接受参数；子进程 pid 前后不变）与 stub 侧 `tests/zword_call.rs`（黑名单命中时引擎仍未启动）。
- [x] 配置保存好/坏用例各跑一次；坏配置被 `configCheck` 拦下并给出可操作原因。
  ——证据：`tests/acceptance.rs::config_check_accepts_a_good_config_and_blocks_a_bad_one_with_an_actionable_reason`（stub）＋ `tests/real_engine.rs` 用真机引擎跑 `--check-config`（退出 0、`engine_version=0.2.6`）。
- [x] `stop` 后系统里无残留 `zword-mcp` 子进程；手工杀掉子进程后下一次能力调用自愈成功。
  ——证据：宿主 `plugin stop zword` 后 `Get-Process zword-mcp,zword` 无输出（系统级）；`tests/real_engine.rs` 里 `stop` 后对跟踪的 pid 逐个查系统进程表（`tasklist`）确认退出，`taskkill` 掉子进程后下一次 `find_string` 自愈并换了新 pid。（测试只查自己那批 pid，不做系统级全表扫描，以免与并行用例互相打架。）
- [x] 插件 stdout 无任何非协议日志；子进程 stderr 只在错误上下文里出现。
  ——证据：`tests/acceptance.rs`（stub）与 `tests/real_engine.rs`（真机）都断言插件 stdout 每行都是 JSON-RPC 协议帧、正常路径下插件自身 stderr 为空。
- [x] `package/` 里没有源码与构建产物（无 `src/`、无 `target/`、无 `node_modules/`）；引擎二进制落在 `package/payload/bin/` 且未进版本库。
  ——证据：`tests/acceptance.rs::repo_invariants_keep_tables_flows_pages_and_package_clean`（无条件）＋ `tests/real_engine.rs` 里核对随包 `payload/prebuild.json` 的 `bin.size`/`version` 与实际引擎一致；`git status` 干净（`package/payload/bin/` 等都在 `.gitignore`）。
- [x] `.plugin.json` 的 `platforms` 恰为 4 个平台；无预编译包的平台不会被打包。
  ——证据：`scripts/test_prepare_payload.py` 的仓库清单与 `.plugin.json` 平台一致性用例；真实打包只出本机三元组那一个 `.spk`。
- [x] 未新增宿主数据表与后端 flows（`tables: []`、`flows: []` 保持）；未写入宿主 `state`；`state`/`bootstrap` 保持 runtime 默认行为。
  ——证据：`tests/acceptance.rs::repo_invariants_...`（manifest 无 `tables`/`flows`、端到端里 `state.json` 不存在）；项目资源 `tables: []`/`flows: []` 由宿主 `webxui.wb_project_resources` 确认。
- [x] `webxui/pages/` 未新增任何文件（无 `*.svelte`）；`webxui/` 既有文件未被改动；未新增前端依赖或 CSS 框架。
  ——证据：`tests/acceptance.rs::repo_invariants_...`（`webxui/pages/` 无文件、`package.json` 无新增依赖）；08 票改动只落在 `src/`、`tests/`、`package/manifest.json`、README 与规格。
- [x] README 覆盖能力表、bridge 行为、配置键与 `configCheck`、store 位置与清理、预编译拉取与镜像、agent 调用顺序与硬规则。
  ——证据：`tests/acceptance.rs::readme_covers_capabilities_bridge_config_store_prebuild_and_agent_rules`；08 票另把「尚未验证（等真实引擎到位）」整节换成「真机对齐结论（上游 v0.2.6 实测）」。

## 不在范围内（Out of Scope）

- `$file` 上传分析通道；
- 新增页面与前端工程改动（不创建/不修改 `webxui/pages/*.svelte`，不改 `webxui/` 既有文件）、桌面预览（`zword-gui`）、`--listen` HTTP 模式（含 CORS、bearer token）；
- `zword` CLI 通道（包内只带 `zword-mcp`；`diff`/`sweep-export` 等 CLI 独有命令不在本期能力面）；
- 打开 `--enable-debugger` 与 `--patch-output-dir` 的能力；
- 引擎源码构建与 intel mac / musl / armv7 平台；
- 宿主数据表 / 后端 flows / 新的 HTTP 接口；
- 自动迁移/修复 store 的 ACL，以及自动 GC。

## 待确认（Open Items，落地首张票时对齐）

- **已定（03 票回填）：配置模板与 schema 的载体形式是随包配置文件，不是 manifest 字段。**
  - 模板 `package/config/config.json`，键集合恰为 `store_dir`/`budget_ms`/`timeout_ms`/`allow_roots`/`strict_path_trust`（值即规格默认值：`""`/5000/120000/`[]`/false）。
  - 表单 `package/config.schema.json`（`schema: 2`、`format: json`），字段键集合与模板一致；`budget_ms` 范围 100..=600000、`timeout_ms` 范围 1000..=3600000（规格原先只给默认值，范围在这里定死，schema 与解析器共用同一组常量）。
  - manifest 只写指针：`"config": "config/config.json"`、`"configSchema": "config.schema.json"`、`"configCheck": {"path": "payload/bin/zword", "args": ["--check-config"]}`（宿主 README §5.4 / §7）。
  - 活动副本是插件安装目录下的 `config`；`--check-config` 时候选路径由 `SVCD_CONFIG` 递过来。运行期读配置的路径解析：`SVCD_CONFIG` 优先，否则插件安装目录的 `config`（安装目录可能是插件根或版本目录，两处都找）；文件不存在 = 全默认值。
- **已定（03 票回填）：`configCheck` 与宿主「不起进程」契约的取舍。** 宿主 README §7.7 要求 configCheck「不起进程、不写 `data/`、不碰网络」，而本规格要求它核对「包内引擎存在并**能报出版本**，且与随包 prebuild 记录一致」。结论：唯一会起的进程是引擎自己的 `--version` 版本探针（短命进程、不带 `--store`、不握手、不写任何文件、5 秒上限，宿主给 configCheck 的总超时是 10 秒）；除此之外是纯解析 + 只读检查——不启动 MCP 会话、不建 store 目录、不写 data/、不碰网络。版本取自 `package/payload/prebuild.json` 的 `version`。
- ~~上游 `initialize` 结果里 `_meta` 的键名与 `discover_tools` 返回的真实 JSON 键集合~~、~~上游 `tools/list` 里各工具的 `readOnlyHint` 决定 4 个精选能力与 `zword_call` 在 manifest 里的 `effect` 取值~~：**已对齐**（02 票落地，见下「对齐结论」）。
- **03 票落地时留下的已知边界（都可继续，不需要用户决策）**：
  - 空配置下「8 类能力路径按默认值工作」在 03 落地时只覆盖 `zword_call`；02 票合并后 `zword_tools` 与 4 个精选能力同样走这套配置与桥（运行期非法配置对它们一样直接报那条错误）。
  - ~~`configCheck` 的版本核对假设上游 `zword-mcp --version` 可用、且其输出里第一个 `X.Y.Z` 就是引擎版本~~：**已证真（08 票真机核对）**——真机 `zword-mcp --version` 输出 `zword-mcp 0.2.6 (commit 9c99967111a8, x86_64-pc-windows-msvc)`，第一个 `X.Y.Z` 就是阶段版本；「换成随包记录 `bin.sha256` 摘要比对」这条替代方案因此不用启用，`configCheck` 保持引擎版本探针（真机 `--check-config` 退出 0、报出 `engine_version=0.2.6`）。
  - ~~ACL 提示用的是关键词表（`acl`/`icacls`/`dacl`/`access control`/`私有化`）判定「这是 ACL 拒绝」；真实上游文案要在票 07 采样后对齐~~：**已采样并对齐（08 票真机核对）**——真机 store 被 Windows 访问控制检查拒绝时的**工具级**原文是 `the server's store or output location failed the Windows access-control check, so nothing can be written there. …`（不含 `acl`/`icacls`/`dacl`/`access control` 任何一条），启动期 stderr 说明是 `Windows access-control check refused "…": its access list gives … to S-1-5-…` + `icacls` 修复命令。关键词表因此补上 **`access-control`** 与 **`access list`**（原有五条保留），真机复现该拒绝时插件的 `store_dir` 提示会正确附加（`tests/real_engine.rs` 的 `real_engine_store_refusal_wording_triggers_the_store_dir_hint` 钉住它）。
    - 反向那一半已收窄并被断言钉住：**`with_store_hint` 只判「插件自己的说明 + 上游工具级文本」**。bridge 级失败（子进程崩溃、协议错位）的错误上下文会把引擎 stderr 尾部接在 `；引擎 stderr：` 之后，而引擎对「父目录别的账户也能改、但仍在继续」只往 stderr 写提示、并不是拒绝 —— 这段字节不再参与关键词匹配，否则一次崩溃就会挂上「改 `store_dir`」的误导提示（`tests/config.rs::bridge_failure_that_only_relays_engine_stderr_does_not_get_the_store_dir_hint` 钉住这条）。
  - 运行期读到的配置也跑同一套路径自检（`allow_roots` 目录存在性、`store_dir` 不是文件），这是规格里「`allow_roots` 每项必须是已存在的绝对目录」的字面贯彻：代价是白名单目录一时不可用（例如外接盘/网络盘掉线）时所有引擎能力都会报「配置非法」，而不是让上游去拒单个路径；要放宽得改规格。
  - data 目录兜底：宿主没给 `SVCD_DATA_DIR` 时 data 根兜底到系统临时目录下的 `zword-data`（运行期与 `configCheck` 摘要用同一个兜底），规格只写了「插件 data 下」。

### 对齐结论（02 票落地，取自上游 v0.2.6 源码）

本环境无法访问 GitHub release 资产（`release-assets.githubusercontent.com` 不可达），所以对齐以上游 `v0.2.6` 源码为准，真机 `tools/list` 与 `initialize` 的逐字核对留给 07 票（真实引擎端到端验收）。依据文件（`sai2fast/zword@v0.2.6`）：`src/bin/zword_mcp/host.rs`（`Launch::describe`）、`src/bin/zword-mcp.rs`（`get_info`、`discover_catalog`、`discovery_summary`、`#[tool(...)]` 注解）、`src/onecall.rs`（`next_call`）、`src/bin/zword_mcp/common.rs` 所引 rmcp 3.12 的 `schema_for_input`。

- **`initialize` 结果**：`serverInfo` = `{name: "zword-mcp", version}`；`instructions` 在结果顶层（`--tools all` 即全量工具时是 `SERVER_INSTRUCTIONS`，约 5 KB——不是先前估的 2 KB）；`_meta` 下唯一键是 **`zword/launch`**，值为 `{path_open, call_budget_ms, max_output_bytes, idle_shutdown_secs}`，其中 `path_open` 取 `any_readable_file`（用了 `--allow-path-open`）或 `import_root_only`。
- **`discover_tools` 真实键集合**：
  - `{"name": "<工具名>"}` → `{status, tool}`，`tool` 是上游完整工具定义（`name`/`description`/`inputSchema`/`annotations`）；未命中 → 工具级错误 `unknown zword tool \`<name>\``。
  - `{query?, offset?, limit?}` → `{status, total, offset, tools: [{name, summary, read_only_hint}], next_offset, next}`；`summary` 是描述截断 180 字符（`discovery_summary`）；`limit` 默认 10、范围 1..=20；`name`/`query` 各 ≤128 字节；`name` 不能与 `query`/`offset`/`limit` 同用；检索排序 rank 0 名字精确、1 按 `_` 分词全命中、2 名字包含所有词、3 名字或描述包含所有词。
  - 截断续页的 `next_call` 形状（`onecall.rs`）是 `{tool, arguments}`。
- **`zword_tools` 因此定下的返回字段名**（与上游同名，不另造词）：
  - 目录/检索路径：`status`、`total`、`offset`、`limit`、`tools[{name, summary, read_only_hint}]`、`next_offset`（无下一页为 `null`）、`next_call`（`{tool: "zword_tools", arguments: {offset, limit}}`，无下一页为 `null`）、`next`（一句下一步提示）。只给 `offset`/`limit`、不给参数、或给空/纯空白 `query`（= 目录模式）时，再加 `instructions`、`serverInfo`、`_meta`（`initialize` 原样，键就是 `zword/launch`）。
  - `name` 路径：`{status, tool}`，`tool` 是上游完整定义（`description` + `inputSchema` + `annotations` 原样不改写）；未命中 → 能力错误（`isError`）文本给出「未找到 + 上游当前 N 个工具 + 可用 `query` 检索」。
  - 参数边界也沿用上游：`limit` 1..=20（默认 10）、`name`/`query` ≤128 字节、`name` 不与 `query`/`offset`/`limit` 同用。
  - **为什么是插件按上游规则整理 `tools/list`，而不是转发上游 `discover_tools`**：上游 `discover_tools` 只在 `--tools compact` 会话里注册（`selected_tool_router`，`src/bin/zword-mcp.rs:5281-5291`），而本插件的启动参数按规格不给 `--tools`（= 全量目录），全量会话里根本没有这个工具。所以 `zword_tools` 只能实时要 `tools/list`，再按上游 `discover_catalog`/`discovery_summary` 的同一套规则整理：排序四档（名字精确 / 按 `_` 分词全命中 / 名字包含所有词 / 名字或描述包含所有词）、`summary` = 描述的前 180 **字符**（不折行、不做空白规范化）、`limit` 1..=20 默认 10、`name`/`query` ≤128 字节、`next_call` = `{tool, arguments}`。这几点都有 stub 用例钉住（`tests/capabilities.rs` 的 `zword_tools_rank_order_follows_upstream_discover_tools_rules`、`zword_tools_no_args_returns_upstream_instructions_and_a_live_paged_catalog`）。
  - **`status`/`next`/`next_call` 是插件生成的，不是上游字段**：上游 `discover_tools` 的这三个字段确实存在同名同义，但这里的取值由插件按上面的规则算出（`status` 恒为 `"ok"`）。上游若改规则，插件不会自动跟随——07 票真机核对时把 `zword_tools` 与真机 `discover_tools`（`--tools compact` 会话）的输出并排比一次。
  - **`tools/list` 不分页**：v0.2.6 的 `list_tools` 恒返回 `next_cursor: None`（`src/bin/zword-mcp.rs:15423-15436`），所以单次 `tools/list` 就是全量目录；上游将来若开始分页，07 票真机核对时要补上 `nextCursor` 循环。
  - **`name` 未命中的报错**沿用上游同义说法（上游是工具级错误 `unknown zword tool \`<name>\``），插件额外给出可用工具总数与 `query` 建议。
- **`effect` 取值**：v0.2.6 里 `find_function`、`decompile`、`callers`、`find_string` 的 `#[tool(annotations(...))]` 都是 `read_only_hint = false`（它们会导入文件写 store），所以 manifest 里这 4 个是 `effect: "write"`；`zword_tools` 只读目录（`effect: "read"`）；`zword_call` 保持 `write`（能转发写库工具）。
- **4 个精选能力的 manifest `inputSchema` 来源**：上游工具实现所用的请求结构体（`FindFunctionRequest`、`DecompileOneCallRequest` = `BinaryRef` + `FunctionRef` + 自身、`ReferencesRequest`、`FindStringRequest`）经 rmcp 3.12 `schema_for_input`（schemars 1.2.3，`SchemaSettings::draft2020_12()`，只去掉顶层 `title`/`description`）生成的 JSON 整段抄写，含 `$schema` 与上游的 `required`（`find_function` 只要 `name`，`decompile`/`callers` 无必填，`find_string` 只要 `text`），不额外加 `additionalProperties: false` 之类收紧。

### 对齐结论（08 票真机核对，上游 v0.2.6 实测）

08 票拿到了随包真实 `zword-mcp`（`package/payload/bin/zword-mcp.exe`，`prebuild.json` 的 SHA-256 校验通过，`--version` 报 `zword-mcp 0.2.6`），把 07 票留下的每条「对齐前假设」都对着真机输出核了一遍，结论全部钉成 `tests/real_engine.rs` 的断言（引擎不在时该组跳过，不误报红）：

- **4 个精选能力的 manifest `inputSchema`**：与真机 `tools/list` **逐字相等**（无需改 manifest）；四者的 `annotations.readOnlyHint` 都是 `false` → manifest `effect: write` 成立。
- **`initialize` 结果**：`serverInfo = {name: "zword-mcp", version: "0.2.6 (commit 9c99967111a8, x86_64-pc-windows-msvc)"}`；`instructions` 在顶层、`--tools all` 时 5312 字符（≈5 KB，不是早先估的 2 KB）；`_meta` 下唯一键确实是 **`zword/launch`**，值 `{path_open: "any_readable_file", call_budget_ms, max_output_bytes, idle_shutdown_secs}`。`zword_tools` 目录模式带回的 `serverInfo`/`instructions`/`_meta` 与真机 `initialize` 逐字一致。
- **`zword_tools` 与真机 `discover_tools`（`--tools compact` 会话，22 个工具）并排比对**：`total`（171）、`offset`、`next_offset`、每页条数、以及每条 `name`/`summary`/`read_only_hint` 与排序**逐个一致**；差异只有两处且都在预期内——上游 `discover_tools` 不返回 `limit` 字段（插件的 `limit` 是入参回显），也不返回 `next_call`（插件的 `next_call = {tool: "zword_tools", arguments: {offset, limit}}` 是按上游 `onecall.rs` 规则算的）。`name` 路径转出的工具对象与真机 `tools/list` 里那一项完全相等（含 `annotations`）。
- **`--version`**：可用，第一个 `X.Y.Z` 就是版本 → `configCheck` 继续用引擎版本探针（不启用「`bin.sha256` 摘要比对」替代方案）。
- **sweep 产物落点**：真机 `start_sweep` 的中间产物在 store 根一层 **`sweeps/<binary_id>/<sweep_id>/…`**（store 顶层是 `objects`/`path-cache`/`staging`/`sweeps`）→ `store_clear` 默认清理删的 `sweeps/` 打得中；删完 `objects` 等保留、`list_store` 仍能列出已分析二进制。
- **`list_store`**：真机参数为 `binary_id`/`limit`/`offset`/`path`（`offset`/`limit` 名字与规格一致），`annotations.readOnlyHint = true` → manifest `effect: read` 成立。**发现一处声明漂移并已修**：manifest 原先只声明 `limit`/`offset`，已按上游补齐 `binary_id`/`path`（参数本来就原样转发，补齐只是让 agent 能发现它们；`additionalProperties` 仍不收紧）。
- **ACL 拒绝文案**：见上面「待确认」里已回填的两条（关键词表补 `access-control`、`access list`）。
- **`tools/list` 分页**：v0.2.6 不分页（`result` 没有 `nextCursor`，一次给全 171 个工具）→ `zword_tools` 保持单次取全量，不补 `nextCursor` 循环；上游将来分页时这条断言先红。
- **真机能力面与透传语义**：8 个能力各成功调用至少一次（`find_function` → `decompile` → `callers` 主链路 + `find_string`/`zword_tools`/`zword_call(metadata)`/`list_store`/`store_clear`），返回体是引擎原始 JSON（`status`/`binary_id`/`next_offset`/`next`/`retry`/`evidence` 字段逐字不改）；真机 `budget_ms` 用尽返回的 `status:"preparing"`（大文件 + `budget_ms: 1`，原始字段是 `retry`/`preparing`）原样透传不当错误；错参（未知工具上游回 `{"message":"tool not found","status":"failed"}`、上游 `unknown_argument` 点名可接受参数、非法 `arguments`、`zword_tools` 未命中）返回 `isError` 且子进程不崩不重启；黑名单命中时引擎根本没被拉起。
- **生命周期与打包**：真机 `sh build.sh zword 0.1.0 x86_64-pc-windows-msvc`（Vite → `package/payload/web`、`cargo build --release` → `out/`、`prepare_payload.py` → `package/payload/bin/zword-mcp.exe`）退出 0；宿主 `plugin bundle --unsigned` + `plugin verify` 退出 0（`ok: true`）；宿主 `plugin install` → `start` → `status` → `stop` 全通，`stop` 后无残留 `zword-mcp`/`zword` 进程；真机子进程被 `taskkill` 后下一次能力调用自愈（新 pid），`stop` 后无残留子进程。**命名对应**：票据与规格里的 `plugin-tools build` / `plugin-tools check` 就是宿主现在这两步（宿主工具目录里是 `template.build` / `template.verify`，底层 `plugin bundle --unsigned` / `plugin verify`）。本机注意点：`plugin bundle` 的工程目录里不能有硬链接（`target/`、`node_modules/` 会触发 `hard links are not allowed`，要在干净暂存目录里打）、`--exec` 要写前斜杠且指向工程内的构建产物（`out/zword.exe`）、`-o` 的父目录要先存在；`template.build` 这类宿主工具还要求它的 PATH 里有 pnpm/cargo（本机没有，所以那一步是直接跑 `sh build.sh` + `plugin bundle` + `plugin verify` 等价完成的）。

## 补充说明（Further Notes）

- 版本要钉死：上游 0.2.7 起 sweep 产物不兼容（需重新 prepare），单函数伪代码文本也随版本变化。插件只依赖上游 JSON 结构字段（`status`/`binary_id`/`artifact_id`/`matches`/`rows`/`next_offset`/`next_call`/`cursor`），不把伪代码文本当稳定 schema。
- 上游 `metadata`、`session_info`、`show_in_gui`、`export_annotations` 等工具没有对应 CLI 子命令 —— 这也是走 MCP 通道（而不是 CLI）的根本理由。
- 上游没有机器可读的命令/工具目录，权威目录只在运行时 `tools/list`；因此**不落快照**，`zword_tools` 必须实时向子进程要。
- 上游 `discover_tools` 的返回里目前只确认了点名的 `readOnlyHint`，其余键名在落地时按真实回复对齐；`zword_tools` 的返回也按同样方式对齐。
- 首次用 `path` 调用会把整个输入文件复制进 store（1 GB 镜像就占 1 GB），这是 `store_clear` 存在的理由。
- Windows 上引擎需要 VC++ v14 运行时；缺失属于环境问题，README 里说明。
- 实施票由本次规格复核在 `zword-req-0001/spec` 下拆为 spec-ticket，一张票一个可独立验证的垂直切片。

## Comments

### comment 1
<!-- deck:at_ms=1798650421051 -->

按 to-spec 模板写入完整规格：问题/方案/28 条用户故事/实施决策/测试决策/不在范围/补充说明。

### comment 2
<!-- deck:at_ms=1798650700000 -->

规格复核修订：删除前端页面与状态写法约束章节；修正 headless 与标准工程 `ui` 段的冲突（保持标准工程与前端壳可构建，只禁止新增/修改 `webxui/pages/*.svelte`）；新增「原始需求输入」「数据表 / 后端接口 / state 持久化」「异常处理」「验收标准」「待确认」五节；明确 `store_clear` 归属与删除失败语义、精选能力 inputSchema 抄写规则、构建脚本落点。下一步在同 effort 下拆 spec-ticket。

### comment 3
<!-- deck:at_ms=1798650612732 -->

规格定稿（第 2 次修订）：清理重复段落与旧措辞；确认规格内不含任何前端页面要求与验收项，也不设后续确认门前置条件；实施票在同 effort 的 spec 下拆分。

### comment 4
<!-- deck:at_ms=1798650656354 -->

规格复核完成，已在 `zword-req-0001/spec` 下拆出 7 张 spec-ticket：01 引擎桥 + zword_call（无阻塞）｜05 预编译 payload 流水线（无阻塞）｜02 精选 4 能力 + zword_tools（阻塞 01）｜03 配置/configCheck/启动参数（阻塞 01）｜04 list_store + store_clear（阻塞 03）｜06 七牛镜像工具 + CI（阻塞 05）｜07 README + 真实引擎端到端验收（阻塞 02/03/04/06）。

### comment 5
<!-- deck:at_ms=1798652743349 -->

完成核对（headless，无页面要求；未关闭本规格）——逐张结论与保留原因：

**逐张核对结论**
- 票 1（引擎桥 + zword_call）：满足。`src/bridge.rs`/`src/app.rs` 落地引擎桥（懒启动、常驻复用、串行化 + 请求 id 关联、硬超时/取消、崩溃自愈、blob 通道、黑名单先于参数校验）；stub 引擎用例齐全。manifest 有 `zword_call`（effect=write）。
- 票 2（4 精选 + zword_tools）：满足。manifest 声明 `find_function`/`decompile`/`callers`/`find_string`（effect=write，inputSchema 为上游 v0.2.6 请求结构体整段抄写，无 `additionalProperties: false` 收紧）与 `zword_tools`（effect=read）；`zword_tools` 只实时向运行中子进程要 `tools/list`，仓库无目录快照；`name`/`query`/无参/分页与 `status:"preparing"` 透传均有断言。
- 票 3（配置 + configCheck + 启动参数）：满足。`package/config/config.json` 键恰为 5 个、默认值与规格一致；`package/config.schema.json`；manifest 只写指针 `config`/`configSchema`/`configCheck{path:payload/bin/zword, args:[--check-config]}`；`src/config.rs` 纯解析 + 范围/路径校验，`src/config_check.rs` 只起 `--version` 短命探针（已在规格「待确认」里写明取舍）。
- 票 4（list_store / store_clear）：满足。`store_clear` 由插件自己按上游布局删（默认只清 sweep，`force` 才删整库），删前在桥的串行闸门内停子进程，删完不自动重启，只认 `force`、不接受指定路径，失败不谎报成功。
- 票 5（预编译 payload 流水线）：文档与代码侧满足（`prebuild.json` 4 平台含大小/SHA-256/成员 + 7 份随包合规文件、`scripts/prepare_payload.py`、`.plugin.json platforms` 恰为 4 个、引擎落 `package/payload/bin/` 且在 `.gitignore` 内、`build.sh` 三步串联）。
- 票 6（七牛镜像 + CI）：满足。`scripts/upload_prebuild.py`（`--dry-run` 不 import SDK、`--out-dir`、`--fetch`、上传后写 `SHA256SUMS` + `manifest.json`，字段与 `prebuild.json` 对齐）、`.github/workflows/mirror-prebuild.yml` 用 `QINIU_*` secrets，仓库内无七牛域名字面量。
- 票 7（README + 端到端验收）：README 部分满足（能力表/上游对应/effect、bridge 行为与启动参数、配置键与 `configCheck`、store 位置与清理、平台与预编译拉取含七牛镜像与基址覆盖、agent 调用顺序与硬规则、VC++ v14、既有「尚未验证」一节如实披露）；**端到端部分未满足规格判据，见下**。

**已按证据确认的其余验收判据**
- 工程形态：标准 spk 工程不变，根 `src/` 是 Rust 后端（`main.rs`/`app.rs`/`bridge.rs`/`config.rs`/`config_check.rs`/`store.rs`/`lib.rs`），`package/manifest.json` 的 `exec`/`ready:notify`/`protocol:1`/`ui{type:web,entry:index.html}` 原样保留；`webxui/` 是标准 Vite + Svelte 5 壳，`webxui/package.json` 依赖只有 svelte / vite / svelte 插件 / typescript，未新增前端依赖或 CSS 框架。
- manifest 11 个能力与 `ParallelPlugin::CAPABILITIES` 一一对应（`ping`/`state`/`bootstrap` 保留，8 个新能力齐备，无「声明了没实现」）。
- 无页面/默认首页/原型/G2 要求：`webxui/pages/` 下无任何文件；本次核对未要求新增页面或前端改动（headless 项目，符合规格复核修订第 2、4 条）。
- 数据/后端：`webxui.wb_project_resources` 返回 `tables: []`、`flows: []`、`pages: []`，未新增数据表与后端 flows，未写宿主 `state`，无新增业务 HTTP 接口；分析结果由引擎 store 目录（文件系统）承载。
- 未运行 shell、未改代码，本次仅核对 + 建票。

**为什么没有关闭本规格**
规格「验收标准」有一条第 3 项硬判据至今零执行证据：「本机 `install`/`start`/`status` 正常；8 个能力各至少用**真实引擎**成功调用一次，返回体是引擎原始 JSON」，以及同节「`plugin-tools build` 成功、`plugin-tools check` 退出码 0、前端壳产出 `package/payload/web`」。票 7 自己的评语「受限项」承认这些步骤**未执行**（无 pnpm、上游归档不可达），端到端证据只来自 stub 引擎替身；README 也单列「尚未验证（等真实引擎到位）」7 条必须真机采样的假设（其中 `--version` 不可用会直接影响 `configCheck`、sweep 布局会影响 `store_clear` 默认清理、`tools/list` 分页会影响 `zword_tools`）。同时票 5 评语又称 `sh build.sh …` 退出码 0 且真实 `zword-mcp.exe --version` 报 0.2.6 —— 与票 7 的环境陈述互相矛盾，说明「环境做不到」这一理由本身尚未被一次真实执行澄清。

因此按规则**不关闭**：已在 `zword-req-0001/spec` 下建实施票 **票 8「真机端到端验收补验…」**（state=open，parentKey=`zword-req-0001/spec`），把上述补验项与真机对齐核对逐条列成 checklist；票 8 关闭并回填规格「待确认」后本规格才具备关闭条件。顺带记录一处非阻塞文案漂移：`deny_reason("show_in_gui")` 仍写「headerless，无 GUI」，而规格复核修订已弃用 headerless 措辞，已写进票 8 顺手改，未单独建票。

### comment 6
<!-- deck:at_ms=1798653676904 -->

完成核对（headless，无页面要求；本次**关闭**本规格）——逐条核对结论与证据如下。

**核对依据**：`webxui.wb_requirements_get(proj-755a00e15aed/req-0001)`、`.scratch/zword-req-0001/spec.md`（全 315 行）、本 effort 全部 10 张票（map + spec + 8 张 spec-ticket，**8/8 closed**，无 open bug/spec-ticket）与票 5/7/8 评语，以及工作区实现证据（工具读回，未运行 shell、未改任何代码）。

**逐条验收判据（规格「验收标准」12 条）**
1. 打包 + 校验 + 前端壳构建：满足。`build.sh` 仍是原三步（pnpm+vite 构建 `webxui/` → `cp -R webxui/dist/. package/payload/web/` → `cargo build --release --target` → 新增 `scripts/prepare_payload.py` 拉预编译引擎），票 8 真机实测 `sh build.sh zword 0.1.0 x86_64-pc-windows-msvc` 退出 0（产出 `package/payload/web`、`out/zword.exe`、`package/payload/bin/zword-mcp.exe`）；宿主等价两步 `plugin bundle --unsigned` / `plugin verify --json` 退出 0（`ok:true`、files 312/314，两次实测口径差异已记在票评语）。
2. manifest 能力 ↔ 代码分支一一对应：满足。读回 `package/manifest.json` 共 11 个能力（`ping`/`state`/`bootstrap` 保留 + `find_function`/`decompile`/`callers`/`find_string`/`zword_tools`/`zword_call`/`list_store`/`store_clear`），`src/app.rs` 的 `CAPABILITY_TOOLS`/`CAPABILITY_LIST_STORE`/`CAPABILITY_STORE_CLEAR`/精选 4 能力常量与分派分支齐备；`assert_capabilities_match_manifest` 在 4 个测试文件里跑。
3. install/start/status + 8 能力用真实引擎跑通、返回引擎原始 JSON：满足（**这是上次未关闭的唯一缺口，已由票 8 用真机 `zword-mcp 0.2.6` 补齐**）。票 8 实测：`plugin install` → `where zword`(installed 0.1.0) → `plugin start`(pid 5188) → `status` running → `stop`(last_exit 0) → `uninstall --purge` 全退出 0；`tests/real_engine.rs` 用装机形态 + 宿主协议帧跑完 8 个能力（`find_function`→`decompile`→`callers` 主链路 + `find_string`/`zword_tools`(total=171)/`zword_call(metadata)`/`list_store`/`store_clear`），并与真机直连会话并排比对顶层键集合（`status`/`binary_id`/`next_offset`/`next`/`retry` 逐字未改写；v0.2.6 无 `next_call` 字段，插件只在 `zword_tools` 目录响应里按上游 `onecall.rs` 规则自算）。
4. 错参 / 黑名单：满足。真机未知工具回 `{"message":"tool not found","status":"failed"}`、上游 `unknown_argument` 点名可接受参数、非法 `arguments`、`zword_tools` 未命中均 `isError` 且子进程 pid 前后不变；`patch_write` 命中黑名单返回说明且**引擎根本未拉起**（stub 侧 `tests/zword_call.rs` 钉住）。
5. `configCheck` 好/坏用例：满足。stub 侧 `tests/acceptance.rs` + 真机 `--check-config` 退出 0、`engine_version=0.2.6`（版本探针方案已按真机 `--version` 可用性定案，写在规格「待确认」）。
6. `stop` 后无残留子进程 + 杀子进程自愈：满足。`plugin stop` 后 `Get-Process zword-mcp,zword` 无输出；`tests/real_engine.rs` 按跟踪 pid 查系统进程表确认退出，`taskkill` 后下一次 `find_string` 换新 pid 自愈。
7. stdout 只出协议帧：满足。stub（`tests/acceptance.rs`）与真机（`tests/real_engine.rs`）都断言插件 stdout 每行是 JSON-RPC 帧、正常路径 stderr 为空。
8. `package/` 干净、引擎未进版本库：满足。读回 `package/` 只有 `manifest.json`、`config.schema.json`、`config/config.json`（`payload/` 由构建生成且不入库）；`.gitignore` 已含 `package/payload/bin/`、`package/payload/web/`、`package/payload/third-party/`、`package/payload/prebuild.json`；`package/payload/prebuild.json` 记录 `bin.size`/`version` 由真机用例核对。
9. `.plugin.json platforms` 恰 4 个：满足。读回 `.plugin.json`：`aarch64-apple-darwin`、`aarch64-unknown-linux-gnu`、`x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu`（`language: rust`），与根 `prebuild.json` 的 4 个三元组（含各自 archive/size/sha256/members + 7 份随包合规文件映射）一致，真机打包只出本机那一个 `.spk`。
10. 无新增数据表 / 后端 flows / 未写宿主 `state` / 无业务 HTTP 接口：满足。`webxui.wb_project_resources` 仍 `tables: []`、`flows: []`、`pages: []`；manifest 无 `tables`/`flows`；分析结果全部由引擎 store 目录（文件系统）承载；`state`/`bootstrap` 保持 runtime 默认行为（端到端用例里 `state.json` 不存在）。
11. `webxui/pages/` 无新增文件、既有文件未改、无新增前端依赖或 CSS 框架：满足。读回 `webxui/pages/**` **0 个文件**；`webxui/package.json` 依赖仍只有 `svelte` + `@sveltejs/vite-plugin-svelte`/`typescript`/`vite`，未增依赖或 CSS 框架；票 8 只改 `src/`、`tests/`、`package/manifest.json`、README 与规格（构建生成的 `webxui/pnpm-lock.yaml` 已删不入库）。
12. README 覆盖全部文档条目：满足。读回 `README.md` 章节含「能力表」「引擎桥（bridge）行为与启动参数」「配置与 configCheck」「分析库（store）与清理」「真机对齐结论（上游 v0.2.6 实测）」「预编译引擎 payload / 镜像到七牛」「给 agent 的调用顺序与硬规则」「异常处理速查」「测试与验收」，且 `tests/acceptance.rs::readme_covers_...` 断言。

**逐张票结论（1–8）**：票 1 引擎桥 + `zword_call`（`src/bridge.rs`/`src/app.rs`，懒启动/串行化/硬超时与取消/崩溃自愈/blob/黑名单先于参数校验）满足；票 2 精选 4 能力 + `zword_tools`（manifest inputSchema 与真机 `tools/list` **逐字相等**、`readOnlyHint=false`→`effect: write`，`zword_tools`/`list_store` `effect: read`，`store_clear` `effect: write`；目录只实时取运行中子进程，仓库无快照）满足；票 3 配置（`package/config/config.json` 5 键默认值与规格一致、`config.schema.json`、manifest 只写 `config`/`configSchema`/`configCheck{path:payload/bin/zword,args:[--check-config]}` 指针）满足；票 4 `list_store`/`store_clear`（插件自己在 store 目录按上游布局删，默认只清 `sweeps/`，`force` 才删整库，删前停子进程、删完不自动重启，失败不谎报，真机确认 sweep 落点 `sweeps/<binary_id>/<sweep_id>/…`）满足；票 5 预编译流水线（读回 `prebuild.json` 版本 0.2.6/tag v0.2.6/4 平台 size+sha256+members/7 份合规映射；`scripts/prepare_payload.py` 与 `build.sh` 集成）满足；票 6 七牛镜像（`scripts/upload_prebuild.py` + `.github/workflows/mirror-prebuild.yml`，`--dry-run` 不 import SDK，仓库无域名字面量）满足；票 7 README + 端到端（README 部分满足，端到端缺口由票 8 补齐）满足；票 8 真机补验（打包/生命周期/8 能力/逐条上游对齐/产物干净度，并把「真机对齐结论」回填规格「待确认」；顺手改掉 `deny_reason("show_in_gui")` 的 headerless 旧措辞，另修真缺陷 `with_store_hint` 只匹配「插件说明 + 上游工具级文本」不再把 bridge 级 stderr 误判成 ACL 拒绝，`tests/config.rs` 钉住）满足。

**需求对齐**：原始需求「把zword打包成标准的spk插件，提供常用的反向能力，方便agent调用」三要素均落地——标准 spk 工程形态未破坏（`exec.path: payload/bin/zword`、`ready: notify`、`protocol: 1`、`ui{type: web, entry: index.html}` 原样，根 `src/` 是 Rust 后端，`webxui/` 壳保持标准且可构建）；常用逆向能力（4 精选）+ 全量能力（`zword_tools` 实时目录 + `zword_call` 转发 171 工具）齐备；agent 侧可发现可调用（manifest 能力目录 + 精确 `inputSchema` + 上游 server instructions 透传）。

**约束核对**：标准 spk 工程保持；根 `src/` 为 Rust 后端（`main.rs`/`app.rs`/`bridge.rs`/`config.rs`/`config_check.rs`/`store.rs`/`lib.rs`）；业务持久化未新增 state 写入（分析库走引擎 store 目录，符合规格「数据表/后端接口/state 持久化」一节）；`webxui/` 前端壳保持标准工程与可构建（真机 `build.sh` 实测产出 `package/payload/web`）；本项目 headless，**没有**页面、默认首页、原型/G2 或页面编辑器可编辑性要求，本次核对未创建或修改任何 `webxui/pages/*.svelte`（该目录为空），也未要求或新增任何 CSS 框架/前端依赖。

**未新建票**：无不满足项，无缺陷、无验收范围缺失。顺带记录两条已结案的环境事实（不阻塞）：宿主工具 `template.build` 因自身 PATH 无 pnpm/cargo 在本机跑不起来，已用等价的 `sh build.sh` + `plugin bundle --unsigned` + `plugin verify` 完成判定；`plugin bundle` 的工程目录含 `target/`/`node_modules/` 会因硬链接被拒，需在干净暂存目录打包。

结论：规格 12 条验收判据全部满足且均有可复跑证据，8 张实施票全关，本规格关闭。

### comment 7
<!-- deck:at_ms=1798653676905 -->

规格全部验收判据已满足（含 08 票真机引擎补验），无需阻塞





