# ADR-0179：WebXUI 项目设置收口与无页面项目原型入口修复

- 状态：Accepted（2026-12-31）
- 关联 issue：#264
- 关联 ADR：ADR-0015（工作台 UI）、ADR-0176/0177（项目级自动审批与工具自动审批）、ADR-0178（question 渲染与事件）
- 关联代码：`plugins/webxui/package/payload/web/{workbench.html,workbench.js,workbench-model.mjs,workbench-prototype.mjs,projects/app.js}`、`scripts/workbench-ui-test.mjs`。后端复用现有 `wb_project_rename`、`wb_project_create`、`wb_project_auto_approval_get/set`，不新增 Agent 或宿主协议。

## 背景与现场事实

用户提出三项相互关联的整理：

1. 复杂项目应该使用 Agent 的“编程模式”预设，但这个参数目前无法从 WebXUI 调 `agent.chat`/`session_set_options` 按会话传入；Agent 只有全局 `preset_activate`，当前 active 预设为 `standard`，直接切换会影响所有 Agent 会话。用户确认本轮**不接 coding preset**，保持 Agent UI 里手动切换全局预设，本轮只做项目设置与页面入口整理。
2. 工作台项目头部的“自动审批”入口（`wb-auto-approval`）只编辑自动审批设置；项目创建时的“快速交付”（`skip_review`）在 `workbench.html` 创建表单和主应用 `projects/app.js` 复杂项目创建表单各有一份，主应用的“重命名项目”弹框里还有一份无页面应用/快速交付字段；入口分散，用户容易认为创建后不可改。
3. 原型需求下拉框仍未改：`renderPrototypePageList` 在无需求时创建 `请先创建需求` 的 `<option>` 并显示下拉框；headless 项目也仍渲染该选择器和原型页签（只把新增按钮禁用并改 meta 文本）。用户希望“无页面应用/自带 payload UI、不需要原型”的项目直接使用无页面应用模式，不再显示无意义的原型入口。

现场 GridCraft（工作区 `D:\learn\harmess_workspace\plugins\plugins\GridCraft`，项目 `proj-07f1dfd86473`）登记为 `kind=complex`、`headless=false`、`skip_review=true`，因无 `webxui/pages/*.svelte` 在原型阶段失败。WebXUI 的 `headless` 语义是“不生成/不要求 WebXUI 管理的 Svelte 页面”，并不禁止插件包自带 payload/WebASM UI；因此该类项目应使用 `headless=true`，跳过原型/G2。

## 决策

1. **把复杂项目设置收进工作台“项目设置”**：工作台头部的“自动审批”按钮改为“项目设置”（简单项目仍隐藏），打开原自动审批弹框的扩展版。弹框包含“项目形态与交付”与原有自动审批两部分：
   - 快速交付：`skip_review`，跳过完成核对与 code review；
   - 无页面应用：`headless`，跳过原型/G2，适用于自带 payload UI、无 WebXUI Svelte 页面的项目；
   - 保留 G1/G2/G4、question 阶段和 Agent 工具自动审批的全部既有字段与语义。
   保存时用当前项目标题调 `wb_project_rename` 写 `headless/skip_review`（仅在值变化时；历史空标题记录因能力要求 `title` 必填而回退为项目 id），再调 `wb_project_auto_approval_set`；headless 勾选时 G2 禁用并强制保存为 false；保存后刷新项目并在必要时切换页签。自动审批仍存宿主项目注册记录；`headless/skip_review` 仍存项目注册记录与 `.workbench/project.json`，不引入新存储。
2. **创建时不再提供快速交付**：工作台创建表单和主应用复杂项目创建表单都移除“快速交付”，`projectCreateArgs` 不再拼 `skip_review`；新项目默认 `skip_review=false`，创建后在工作台“项目设置”中开启。保留创建时的“无页面应用”，它决定初始工程是否生成前端模板；创建后也可在项目设置里修改。主应用“重命名项目/修改项目信息”弹框只负责标题（复杂项目的设置统一到工作台），避免同一项目出现多套设置入口。
3. **修复原型入口与空需求下拉框**：
   - 复杂项目 `headless=true` 时隐藏“原型设计”页签、需求选择器和相关操作；若当前激活页签是 `prototype`，切回 `requirement`。切回非 headless 时恢复显示。
   - 复杂项目非 headless 且没有任何需求（也没有未归属原型页）时，隐藏需求下拉框和新增按钮，显示“去创建需求”按钮与空态说明；点击后切到需求页并打开新增需求编辑器。删除把“请先创建需求”当 `<option>` 的实现。
   - 有需求或未归属原型时保持现有需求选择器与状态文案；已有原型页在切到 headless 后不自动删除，但不再通过原型页签展示。
   - 简单项目仍不进入原型阶段；删除占位 option 后，其原型面板也隐藏需求选择器与新增按钮（不显示“去创建需求”），只保留“简单项目不进入原型阶段”说明与空态。
4. **语义边界**：`skip_review/headless` 的修改对之后启动或重启的流程生效，已经在运行的 flow 使用启动时的 `input` 快照，不追溯改写。自动审批仍按当前项目策略在下一次检查生效。切换到 headless 不会删除已有 `webxui/pages` 文件；切回非 headless 时沿用现有 `wb_project_rename` 的脚手架恢复逻辑。
5. **编码预设（编程模式）不在本轮接入**：WebXUI 不传 preset、不调用 `preset_activate`；Agent 预设继续在 Agent UI 中全局切换。若未来要按项目/会话隔离 coding，另行设计 Agent 会话级 preset。
6. **刷新读回的配套修复**：真实宿主会在插件 UI HTML 前注入 `<base href="/plugin-ui/webxui/<token>/">`。原 `writeHashProject` 用相对 URL 只写 `#project=…`，在 `<base>` 下会把页面路径从 `workbench.html` 改到 token 根目录，刷新后进入项目页而不是工作台。现改为用 `new URL(next, location.href).href` 解析 hash 目标，保留当前文档路径；只影响独立工作台的地址栏同步，嵌入模式仍不写 hash。
7. **测试与文档**：更新工作台 UI 单测和主应用创建/重命名字段断言，增加项目设置/创建表单/原型入口源码断言与 `prototypeEntryPolicy` 纯逻辑单测；用真实宿主浏览器验证设置保存、headless 隐藏原型入口、空需求“去创建需求”路径与页面恢复。同步 WebXUI README、技能参考、runbook §144；后端不新增能力，相关 Rust 全量测试不回归。

## 取舍与边界

- 这轮把“无页面应用”定义保持为 WebXUI 页面维度的 headless，不新增第三种“payload UI 模式”，避免复制一套流程分支；插件自带 UI 由插件包自身负责，WebXUI 只跳过 Svelte 原型/G2。
- 主应用“修改项目信息”不再能改无页面应用/快速交付，入口集中到工作台项目设置；创建时仍可先选 headless，因为那会决定模板与脚手架，之后修改走项目设置。
- 快速交付/无页面应用的保存由两个既有能力顺序完成，不是跨文件事务：项目形态保存成功而自动审批保存失败时，界面保留错误提示并可在下一次保存重试；不新增后端事务协议。
- 不接入 Agent coding preset，因此复杂项目的编程模式仍由 Agent 全局预设决定；这一点在 README/ADR 中明确，不假装存在按项目参数。
- 设置变更对进行中的 flow 不追溯；用户需要在无页面应用修正后重启/续跑需求流程以走新的路由。

## 验证方式

- JS：`node --check`、`workbench-ui-test.mjs` 全部通过；断言创建弹框不含快速交付、项目设置弹框含 `wb-settings-headless`/`wb-settings-skip-review`、`autoApprovalSettings` 仍正确、headless 隐藏页签/空需求隐藏下拉框与“去创建需求”按钮的源码断言。
- WebXUI：相关 Rust 测试（自动审批、项目 rename/headless、发布/工作台）与完整 `cargo test --bin webxui` 不回归。
- 真实宿主浏览器（Edge + Playwright）：临时复杂项目验证
  1. 创建弹框没有“快速交付”，创建后默认 `skip_review=false`；
  2. 工作台头部入口为“项目设置”，弹框含快速交付/无页面应用/自动审批；修改三项保存、刷新页面后读回一致；
  3. 勾选无页面应用保存后，原型页签与原型需求下拉框隐藏，自动审批 G2 为 false；
  4. 非 headless、无需求项目：原型下拉框与新增按钮隐藏，显示“去创建需求”，点击进入需求编辑器；创建需求后下拉框出现；
  5. 临时项目、session、工作区清理，原活动 Agent 会话与全局自动审批不变。
- 构建安装 WebXUI SPK，记录版本、哈希、PID；合并 main 后再跑完整测试与生产验证，清理 worktree。

## 后续修订（ADR-0180，2026-12-31）

本 ADR 关于“headless 只表示没有 WebXUI Svelte 页面、插件包自带 payload/WebASM UI 不受影响”的结论与发布实现不符：`standard_project::prepare_build` 在 headless 时会删除 manifest `ui` 并注入 no-UI wrapper 删除 `package/payload/web`，`frontend_pack` 对无 Svelte 页面的标准工程也会走 no-UI 预构建。因此 headless 不能用于自带 WebASM/payload UI 的 GridCraft 类项目。

ADR-0180 新增独立 `self_hosted_ui`（自带 UI）字段与项目设置开关：与 headless 互斥，跳过 Svelte 原型/G2，但保留 `package/payload/web` 与 manifest `ui.entry`，并使用 `*-self-ui.md` 提示词。headless 的原义（无 UI，打包不声明 ui 并移除 web payload）保持不变。本文其余设置收口、创建表单与原型下拉框决策仍有效，字段说明以 ADR-0180 为准。

## 后续修订（ADR-0182，2027-01-01）

项目设置继续作为复杂项目的唯一交付设置入口；原“快速交付（skip_review）”在界面更名为“质量检查”并反转勾选方向（勾选=保留 code review 与完成核对），后端字段仍为 `skip_review`。新增“极速模式（fast_mode）”项目开关：强制串行、直接使用 `/implement`、实施需求时直接创建一张开发票并从 development 启动；创建表单仍不下发 skip_review/fast_mode，极速模式与质量检查均在创建后的工作台项目设置中修改。G2 在极速模式下与 headless/self_hosted_ui 一样禁用并强制清空。

另按 ADR-0182 修订第 4 条语义边界：`start_stage` 与 `skip_review` 的 flow 完成核对输入在启动时固化，已启动 flow 不重排阶段；但 `skip_review` 的新票开发提示、`headless`/`self_hosted_ui`/`fast_mode` 的原型跳过守卫以及极速模式的新票串行策略会在后续检查或派发时读取当前项目设置，影响之后的新票派发与检查。已有 execution 保留记录的 worktree/会话模式。因此旧文“已经在运行的 flow 使用启动 input 快照、不追溯改写”只适用于启动阶段与 flow 完成核对输入，不覆盖后续新票派发与项目形态守卫。
