# 交付工作台 v1 宿主前置与端到端运行手册

本手册对应票 14 的宿主引导/验收与新链路运行说明；当前流程与操作以 §1–§7 和 ADR-0190 为准。

> 2027-01-02 起，复杂项目交付以 [ADR-0190](adr/0190-webxui-full-delivery-flow.md) 的 `webxui.workbench.delivery` 为唯一链路；§8 起保留的是旧 pipeline/Decision/execution 时期的历史验证记录，其中提到的旧 flow、Decision、dev-run、triage、待发布与原型确认能力均已删除，当前操作以 §1–§7 和 ADR-0190 为准。

## 1. 宿主前置

- 顶层插件：`webxui`（包含 workbench 模块与 UI）、`agent`（托管会话与工具审批）、plugin-manager（flow Request/WorkUnit 协议）。
- 系统组件：`template`（构建工作区 Rust 组件）、`store`（签名发布/下载）、`turso`（表数据）、
  `openai`（complex 项目硬依赖；未配置时可降级，见规格）。
- 本机工具：`git`、Rust 工具链（组件构建）。
- 宿主配置：
  - `allow_insecure_install = true`（开发验证未签名安装；生产签名发布不需要）
  - `flow_max_runs` 调高（≥ 暂停根 run 数 + 1）
  - store 本地签名密钥（发布前按 store 文档配置）
- 技能目录：把 `agent` 包 `payload/skills/matt-pocock-skills` 与 `plugins` 仓根 `skills/`
  （svcd-plugin / WebXUI 技能）汇总到共享目录，并设 agent `skills_root` 指向它；本票未自动
  物化/写入配置，需人工或后续引导命令完成。

## 2. 健康检查

安装并启用插件后，在插件页/能力调用中执行：

```json
{"name": "wb_diagnostics", "arguments": {"project_id": "<项目 id>"}}
```

返回 `checks`（git/项目/工作区布局/agent 可达/flow `webxui.workbench.delivery` 是否注册）与 `manual` 手动前置清单；
`ok=false` 时按 `missing` 与各 check 的 `detail` 修复。诊断不会自动修改宿主配置、签名或权限。

## 2.1 全链路交付 flow（当前主线，ADR-0190）

工作台创建需求时保存入口传 `start_flow: true`，服务端启动 `webxui.workbench.delivery`；也可以显式调用 `wb_delivery_start`（`project_id`、`requirement_id`）。响应会返回 run 或 `active_run`，不会重复启动同一需求的活跃 run。阶段依次为：需求/规格（G1）→ 原型（G2，可跳过）→ 拆实施票 → 共享 worktree 开发 → 集成 → 质量检查（G4）→ 构建 → 发布。

- 人工确认、Agent 问题、工具审批与 recovery 都在 Flow 请求待办回答：首页「Flow 待办」/ WebXUI 待办页，或 Agent 受管会话内联（#313/ADR-0217：question 卡片与含 approval 的会话内「Flow 待办」面板写回同一 RequestGroup；G1–G4 gate 与 recovery 仍在 WebXUI；入口与关闭落点见 ADR-0191）；`gate` 的批准选项为 `approve`，返工为 `rework` 加 `feedback`。旧 Decision 已删除，不是待办来源。
- 托管工具审批的等待不是失败：门禁暂停时 Agent 记录 `awaiting_approval`（不显示红色拒绝错误）；操作员批准后 worker 按批准时的原参数直接执行原工具调用，不再让模型重写参数，模型随后继续同一会话（#289/ADR-0194）。审批/拒绝结果只作为内部 system 上下文，不显示为用户输入，也不回显长参数；拒绝或回退路径仍把结果交给模型调整方案。
- `wb_delivery_start` 的返回包含 `started`、`effort`、`run` 和更新后的 `requirement`；若返回 `flow_start_error`，需求已保存，可修复后重试该能力。
- 新 delivery run 启动前会自动调用 `agent.project_open {path: <项目主工作区>}` 登记 Agent 项目（新工作台项目不必手工在 Agent 添加）；失败则不启动 flow 并返回错误。旧 run 若停在 `Recovery decision for activity require` 且原因是 `managed_project_required`，取消该 run 后用 `wb_delivery_start` 重新启动（新版本会在启动前自动登记）；不要用 `mark_success` 跳过。
- 入口与待办（#286/ADR-0191）：首页 `index.html` 是唯一项目入口，项目树头部「Flow 待办」打开 `workbench.html?todo=1`；Agent 受管会话跳转带当前 `workspace`，待办专用视图关闭（X/Escape）回首页并打开对应复杂项目；独立打开 `workbench.html`（无 `embed=1` 且非 `todo=1`）重定向到首页。Flow 请求卡片只显示标题、类型/期限或历史状态与处理按钮，运行内标识在展开详情的「技术信息」区。工具审批详情只显示工具名/决定控件，参数 JSON 收在技术信息（#287/ADR-0192）。待办/历史 tab 的选中态与 `aria-selected` 随模式同步，切换刷新不占用全局忙碌态；提交成功提示为简短文案并自动消失，不显示内部 group id，错误提示保留（#290/ADR-0195）。
- 待办 question 展示（#291/ADR-0196）：多问题组折叠卡片显示「待回答 N 个问题」，展开后只显示题目标题与自定义题干；Agent 生成的选项/推荐块不再重复渲染，选项列表只出现一次并排在自由填写之前，`schema.default` 对应选项显示“推荐”徽标，多题显示 `1/N` 序号；不改 Agent question 协议与答案字段。
- WebXUI 托管会话预设固定 16 个顶层宿主工具：Deck 5 个（`deck_context`/`deck_issue_list`/`deck_issue_get`/`deck_issue_create`/`deck_issue_patch`）+ WebXUI 11 个（`svelte_build`、`svelte_file_read/write/delete/files_list`、`svelte_page_rename`、`svelte_page_screenshot`、`wb_project_get`、`wb_prototype_pages_list`、`wb_requirements_get`、`wb_tickets_list`）；`publish_workspace` 仅在 `tools_search` 目录，阶段提示词禁止 Agent 自行发布（#288/ADR-0193）。
- 自动审批运行中同步（#292/ADR-0197）：项目设置保存或读取时 WebXUI 调用 Agent `managed_policy_update {workspace, auto_approval}`，更新匹配项目根（含 worktree）的未终态托管 WorkUnit policy（保留 stage）和活动受管 gate 的 `tools.auto_approve`；本地 policy 优先于旧 flow 快照。已 pending 的审批不被自动回答，question 自动回答设置从下一 Attempt 生效。
- G1 后路由（#293/ADR-0198）：delivery flow 的 `tickets_prompt` 是原型分支与 spec 直达分支的汇合点，必须是 `join: "any"`；2027-01-02 的 DeckCraft run 因默认 `all` 在 G1 批准后把后续全部阶段误跳过并 succeeded，修复后 spec 分支应进入拆票/开发。
- 待办历史（#293/ADR-0198）：只读审批显示已通过/已拒绝/部分通过与可读决定文案；只读 question 显示完整题目、自定义题干、全部选项（已选/推荐）和自由填写答案。
- 待办历史 gate（#294/ADR-0199）：`kind=gate`（例如 G1「需求与规格确认」）同样按选择型请求渲染完整题目、`approve/rework` 选项、已选项与 `feedback` 返工意见，不再显示 `{"decision":"approve"}` JSON；选项标签优先采用 description 中的可读文案，approval 仍使用默认「批准/拒绝」。
- 待办历史顺序与完整渲染（#295/ADR-0200）：历史页拉全宿主请求后按 `(deadline, run_id, request_id/group_id)` 整体倒序，取消“加载更多历史”；question/approval/gate/recovery 四类均有明确只读分支，question/gate/recovery 的生成选项块不重复，recovery 的 command 选项与 output 可读展示，approval 的决定只在状态徽标出现，单请求组不重复标题/类型/状态。宿主不提供请求时间，旧 run 删除后的历史不能由插件恢复。
- 待办历史时间线与中文恢复标题（#298/ADR-0203）：宿主仍不提供请求创建/处理时间时，delivery 历史按 run 创建时间、阶段顺序（publish → build → quality → integrate → dev → tickets → proto → require）和 attempt 倒序；真实时间字段若存在则优先，非 delivery/未知结构保留旧顺序兜底。固定英文 `Recovery decision for activity <node>` 在展示层本地化为「<阶段>阶段恢复裁决」，不修改宿主存储标题。当前真实历史（G1、dev recovery 2/1、integrate recovery、G4、build recovery）应按 build → G4 → integrate → dev2 → dev1 → G1 显示。
- 开发按票分回合（#296/ADR-0201）：`dev` 节点改为 `wb_flow_dev_segments` 生成当前 effort 未完成实施票的有序 `segments`（按 `blocked_by` 拓扑，已关闭票不进入），每票在同一共享 worktree/session 内各起一个模型回合；单回合 `max_model_steps=128` 不再累计全部票。Agent 在步数上限时比较 worktree 指纹，有文件/提交进展才自动续跑（每票最多 4 次），无进展或耗尽续跑次数仍交回 flow recovery；不提高 128 上限、不修改宿主 flow 引擎。
- 开发票开工状态（#312/ADR-0216）：`wb_flow_dev_segments` 为每段输出 `on_start`（tool/arguments），Agent 在每段模型回合前执行确定性 hook；失败以 `segment_start_failed` 在模型回合前中止。`wb_flow_ticket_project` 将 doing 映射为 deck `claimed`（工作台“实施中”），并拒绝把 done 票由 doing/todo/blocked 重新打开；完成仍由模型 `deck_issue_patch(close=true)` 关票。
- 集成前票据提交（#297/ADR-0202）：Agent 关闭票写项目主工作区 `.scratch/.../issues/*.md`；delivery flow 在 `dev` 后新增 `dev_commit`（`wb_flow_main_commit@0`，提交全部主工作区改动）再进入 `integrate`。否则主工作区因票据状态/评论变脏，`integrate` 报“主工作区有未提交改动”并停 recovery；当前 run `run-1798861256506-3` 即因该原因失败，手工提交票据元数据后 retry 成功进入 quality。
- 阶段产物检查能力为 `wb_flow_delivery_check`（`project_id` + `requirement_id`/`effort` + stage），stage 可为 `requirement`、`prototype`、`tickets`、`development`、`quality`。它只读 deck/spec/页面与票据，不读取旧 execution/Decision/watcher。
- 开发阶段使用 `scope: "effort"` 的共享 worktree；此前由 `wb_flow_main_commit` activity 提交主工作区中的需求/原型/拆票改动。质量阶段在主工作区修复并提交，`wb_flow_delivery_check stage=quality` 要求工作区干净，G4 批准后由 flow 的 `wb_flow_build`/`wb_flow_publish` 写入发布记录。真实宿主端到端证据由 `#284` 回填。
- 需求状态由最近一条 delivery run 投影，支持 pending/blocked/queued/running/waiting（parked）/paused/stopped_failed/completed；`wb_requirement_run_action` 可暂停/继续/取消活跃 run（parked 可取消）。手动发布只保留在选择发布页，不创建旧待发布记录。

## 3. 静态/纯逻辑测试（本仓库可离线执行）

```bash
cd plugins/webxui
node scripts/workbench-ui-test.mjs       # 工作台 UI 纯逻辑
node scripts/workbench-editor-test.mjs   # 4 组 postMessage 协议
node scripts/workbench-requests-ui-test.mjs # 20 组 Flow Request 待办 UI
cargo test workbench::tests              # 领域能力测试（真实文件系统+假宿主+真实后台任务）
```

## 4. 浏览器冒烟（需要真实宿主）

```bash
# 工作台 UI：首页新建复杂项目并打开内嵌工作台 → 独立 workbench 重定向首页 →
# 待办专用视图关闭回首页打开项目 → 保存需求自动启动 delivery flow 并显示 RunView 步骤条/取消入口
# （旧 Decision 界面已删除；Flow 请求只由 delivery flow 产生，完整真实宿主端到端由 #284 跟踪）
PLUGIN_URL=http://127.0.0.1:8787/plugin-ui/webxui/<token>/ \
  node plugins/webxui/scripts/workbench-smoke.mjs

# 既有发布对话框冒烟
PLUGIN_URL=... node plugins/webxui/scripts/publish-smoke.mjs
```

Edge 路径默认 `C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe`，可用
`BROWSER_PATH` 覆盖。

## 5. simple 项目 tracer bullet

1. 在 WebXUI 项目页创建/打开 simple 项目（现有路径，不经过工作台流水线）。
2. 新建页面/表、绑定能力/flow，使用既有编辑器与发布对话框发布。
3. 验收：页面/表可用、发布产物可安装；工作台页面中 simple 项目只显示升级入口，不显示需求/
   流水线编辑。

## 6. complex 项目 dogfood 目标路径（初始验收路径；后续真实结果见 §9–§19）

1. `wb_project_create kind=complex`（或在工作台 UI 创建并确认）→ 工作区生成 `webxui/`、
   `.workbench/`、`.scratch/<slug>/` 与初始修订。
2. `wb_diagnostics` 通过 → 注册 `webxui.workbench.delivery`（启动后后台自动同步随包 workbench-flows）。
3. 在工作台保存需求（传 `start_flow: true`）或显式调用 `wb_delivery_start`；阶段依次为需求/G1 → 可选原型/G2 → 拆票 → 开发与集成 → 质量/G4 → 构建 → 发布。G1/G2/G4 在 Flow 请求中 approve/rework。
4. 核对 run 终态 `succeeded` 与 `releases/<version>.json`；发布历史可用 `wb_releases_list` 查看，回滚计划用 `wb_release_rollback_plan`。
5. 真实宿主全链路（真实登录/CSRF、模型、gate 返工、问题等待、重启恢复、取消、发布记录）由 #284 跟踪验收。

## 7. 初始未完成项（历史记录；最新完成情况见 §8–§19 与 ADR 0024）

> 下列是编写时的待办清单，部分已由后续真实宿主验证推进；不要把它当作当前状态。


- `publish_workspace` 异步任务化、真实 store 签名/本地安装/回滚重装 E2E（本地签名发布、安装/卸载、双版本回滚重装已在 §15–§17 验证；`publish`/`publish_app`/`publish_workspace` 已改为 BackgroundRuntime accepted+task_id，UI 经 `wb_tasks_get` 轮询，见 ADR 0010/0021 修订）。
- 宿主 `svcd.plugin_manifest` 传递依赖查询与 webxui 受限 `svcd.install` 权限（票 14/15 已实现，见 ADR-0025）。
- 现有 WebXUI 编辑器换绑工作区根与 iframe/postMessage 实接线。
- 流水线 flow 的端到端执行、失败/退回/重开分支、G3 真实构建/测试判定（端到端已在 §19 跑通；gate 退回/取消与 `start_stage` 条件边由票 15 补齐，见 §20；G3 仍是 value 规则门）。
- 技能目录自动物化/配置、dogfood 脚本化验收与报告（本机已手工物化 41 个 SKILL.md，自动物化/脚本化仍待）。

## 8. 真实发布验证记录（2026-12-26，本机宿主）

- 通过 canonical `webxui.publish`（`id` 模式，`target={kind:"local"}`）验证了带 flow 依赖的 simple 项目：
  `publish_plan` 返回 dependencies/flows/版本计划 → `publish` 成功，catalog 产出
  `e2e-pub3-app-0.1.0-x86_64-pc-windows-msvc.spk`（7 files，签名 `dev` valid/trusted），再次
  `publish_plan` 显示 `autoBumped:true`、`nextVersion:0.1.1`；测试包/flow/项目已清理。
- 发现两个待解决前置问题：
  1. **零依赖、零 flow 的 WebXUI 应用**导出清单既无 `exec.path` 也无 `components`/`flows`，
     `template.build` 的 `plugin bundle` 报
     `manifest is missing exec.path; a single plugin needs one, a composite app declares components[]`；
     当前需至少带一个 flow 或组件才能打包，属于 template/export 产物规则问题。
  2. catalog 旧包（如 `ddns-0.1.18`）的 capabilities 未声明 `effect`，新宿主
     `plugin bundle` 校验报 `component ddns capability status must declare effect ("read" or "write")`；
     需要重建/升级 catalog 包，不是发布接口问题。

## 9. 真实 dogfood 记录（2026-12-26）

- flow：`flow run webxui.workbench.pipeline --input '{"project_id":"..."}'`；
  `req_open → req_chat → req_watch → req_wait` 真实模型执行，watch 自动批准安全工具，`exec` 生成
  `agent.approval` Decision；人工 resolve 后 watch 自动 `apply_decision` 回写 agent；回合终态
  `callbacks → svcd.flow_run_signal` 送达 `req_wait`，flow 推进到 `gate1`，on_pause 生成 G1 Decision。
- 注意：审批 Decision 目前由脚本/人工 `wb_decisions_resolve` 解决（工作台 UI 审批/回写入口尚未接线）；
  `proto` 阶段需要 agent 先写原型工件，当前 prompt 未强制调用 `wb_artifact_put prototype`，后续需补。

## 10. 原型阶段 dogfood 记录（2026-12-26）

- `flow submit <run> <wait_id> --values '{"ok":true}'` 推进 gate1 后，`proto_open → proto_chat →
  proto_watch` 真实模型写入 `webxui.wb_artifact_put kind=prototype`（WebXUI 项目文件对象），
  回合回调 `prototype.generated` 唤醒 `proto_gen_wait`；
- `wb_editor_draft_save` 保存原型 → `wb_editor_submit` 带
  `notify{run_id, signal:"prototype.submitted", key}` 经 `svcd.flow_run_signal` 唤醒
  `proto_edit_wait` → `proto_read → proto_refine` → `gate2` 启动并生成 G2 Decision；
- 已知限制：flow 表单提交与 workbench Decision（flow.on_pause）尚未自动对账，G1/G2 Decision
  仍保持 pending（后续 §11 已补自动对账并验证）；测试 run/项目已清理。

## 11. Decision→flow submit 对账（2026-12-26）

- workbench `wb_decisions_resolve` 对带 `links.run_id/wait_id` 的 Decision（flow.on_pause 生成）自动
  调用宿主 `svcd.flow_run_submit`，将答案映射为 `{ok:true|false}`；普通 Decision 不触发。
  票 15 起改为肯定答案提交 `{ok:true, answer, feedback}`、否定答案取消旧 run 并按阶段从
  `start_stage` 重启（G4 只取消），见 ADR-0025 与 §20。
- 真实宿主验证：解决 G1 Decision 后返回 `flow_submit.ok=true`，flow 无需手动 `flow submit` 即推进到
  proto_open/proto_chat/proto_watch/proto_gen_wait。

## 12. 原型阶段模型长循环（dogfood-5，2026-12-26）

- `dogfood-5` 在 proto_chat 进入模型长循环（3.2M tokens、189 Decisions）被中止并清理；已加严
  req/proto prompt（必须写工件/票据、最多 2 页最小 snapshot、只写一次、不重试），并计划给 agent/turn
  增加 token/工具调用预算与超时取消。dev 阶段真实执行最初仍未验证（后续见 §14、§19）。

## 13. agent 长循环护栏（2026-12-26）

- 初始实现曾在 agent-core 全局写死单回合模型步数上限 64；票 15 审查后收窄为 `agent.chat` 的可选
  `max_model_steps`（缺省不限，workbench flow 三次 chat 显式传 64），超限仍以 protocol error 结束回合、
  callbacks 按失败状态通知。已部署 agent 0.41.128（167 测试 + core 27 测试通过）。
- 普通 UI 会话不传 `max_model_steps` 时不再受限；dev 阶段真实 dogfood 在护栏下重试的记录见 §14、§19。

## 14. dev 阶段 dogfood（dogfood-7，2026-12-26）

- 真实 agent 完成票据 T1/T2/T3（T4 停在 doing），`development.done` 唤醒 `dev_wait` 后
  `dev_check` 正确失败（票据未全 done），flow 停在 dev_check；随后已清理 run/项目/工作区。
- 说明 agent 已能按 dev prompt 使用 `wb_tickets_*` 循环并提交工作区改动；但 dev 回合未完成全部票据，
  全链路（dev_check 通过 → gate3_rule → gate4 → publish）仍需重试/调优。

## 15. 真实本地安装验证（2026-12-26）

- 用 unified `webxui.publish` 发布带 flow 的小应用 `e2e-install-app@0.1.0`（签名 dev valid/trusted），
  用宿主 `plugin install <spk> --strategy replace` 安装成功（`plugin list` 出现 0.1.0），
  再 `plugin uninstall e2e-install-app --purge --force` 清理成功；测试 flow/项目/catalog 包与索引
  均已移除。产物安装/卸载闭环验证通过；**回滚重装**仍需 workspace `releases/` 元数据与上一版本包
  测试（真实 store 签名与本地安装本身已通过）。

## 16. 工作区发布 + 回滚重装验证（2026-12-26）

- 临时工作区（webxui/current.json + package/flows/<app>.flow.json，flow 固定 bindings:{}）经
  `webxui.publish_plan/publish`（workspace 模式）连续发布 0.1.0/0.1.1，生成 releases/0.1.0.json 与
  0.1.1.json；`wb_release_rollback_plan` 指向 0.1.0 且 all_spk_exist=true；
- 宿主先装 0.1.1 再装 0.1.0（回滚重装/降级）列表版本正确，随后卸载；测试包/索引/项目/工作区已清理。

## 17. dogfood-8（2026-12-26）

- req 2 票据通过 req_check/gate1；G1 自动 submit；原型模型漏写 prototype 工件，proto_check 正确失败；
  已清理 run/项目。真实模型行为不稳定，需在验收中保留门禁失败路径与确定性 fixture。

## 18. 技能目录物化（2026-12-26）

- 已在本机建立共享技能目录 `D:\svcd\data\skills`：复制 agent 包 `payload/skills/matt-pocock-skills`
  （39 个 SKILL.md）与 plugins 仓 `skills/svcd-plugin`、`skills/webxui`，共 41 个 SKILL.md；
- 经 `plugin editconfig agent --file` 将 agent config 的 `skills_root` 设为 `D:/svcd/data/skills`
  （原配置备份到 `D:\svcd\backup-workbench-20261226-172853\agent-config-before-skills.json`），
  并重启 agent；`agent.state` 调用正常。诊断清单里的“共享技能目录/skills_root”前置在本机已满足。

## 19. 全链路 dogfood 成功记录（dogfood-10，2026-12-26）

- run `run-1798281591263-9` 状态 succeeded，22 个节点全部 succeeded：需求→G1→原型（含编辑器提交
  notify）→G2→开发（T1/T2 全部 done）→G3→G4（publish 答案自动 submit）；
- 修复 prompt 注入 `project_id`（`$concat` + `/input/project_id`），避免模型误用 workspace 路径；
- 66 个 Decision 全部 resolved，progress 的 requirement/prototype/development 阶段完成；
  release 仍需 G4 后执行 publish；测试项目/工作区/执行记录已清理。

## 20. code-review 修复（票 15，2026-12-26）

- 审查发现与完整决策见 `docs/adr/0025-code-review-fixes.md`；两轴共 17 项：Standards 3 硬违规 + 5 判断项，Spec 5 缺失/部分 + 1 范围蔓延 + 3 实现错误。
- 关键行为变化：
  - G1/G2 门退回：取消旧 run，从 `requirement`/`prototype` 起新根 run，`feedback` 写入新 run input 并注入阶段 prompt；G4 暂不发布只取消不重启；flow 的 `start` 节点 + `when` 条件边支持 `start_stage`，gate 推进边要求 `ok==true`。
  - `wb_editor_submit` 强制 `base_revision` CAS；`svcd.job_*` 桥调用落审计；宿主抽取 flow 归属检查 helper。
  - agent 提问经 `wb_agent_interaction_check` 幂等建 `source=agent.question` Decision，解决后由 `wb_agent_apply_decision`/watch 通过 `agent.chat {interaction_responses}` 回写（`interaction_audit` 去重）；watch 同时等待审批/待答交互。
  - 新增 `wb_decisions_suggest`；`resolver.auto=true` 有调用方建议或 rule 缺省项时自动定案并写 audit；无建议保持 pending。flow 自动定案也立即 submit/取消重启。
  - 工件内容变化把下游标 stale（`stale_by`）；新增 `wb_artifacts_graph` 与 `wb_artifacts_reconcile`（取消同项目活跃 run + 按最早受影响阶段启动新 run）。
  - 发布元数据补 `previous_release`、`releasedAt`、`gitHead`、组件 `sha256`。
  - agent 步数上限改为 `chat.max_model_steps` 可选参数（workbench flow=64），普通会话默认不限。
  - 宿主 `svcd.install` 对 webxui 仅在 `allow_insecure_install=true` 且路径在 catalog / webxui data / 工作台注册 workspace 内放行；桥与 flow target 一致审计。
  - 工作台前端改用 `--wx-*` 设计 token（独立 tokens 文件）、路由表/视图层拆分、去重状态文案、无 `!important`。
- 验证：webxui 166 测试、workbench 24；agent 167、agent-core 全部通过；plugin-manager 单元 2181 通过（含 permissions 11 / daemon bridge 20 / flow_runtime 59）；`flow validate` 通过；实机 `start_stage` 条件边测试、受限安装 flow target 拒绝审计、浏览器工作台冒烟 11/11；部署 svcd 0.2.15 + webxui 0.3.94 + agent 0.41.128。
- 已知未完成项见 ADR-0025；`tests/http/composite.rs` 一个既有失败与本次修复无关（基线可复现）。

## 21. matt 流程技能、合并提问与并发开发（2026-12-26）

后续开发/验收先读 `docs/adr/0026-workbench-matt-process-and-concurrent-dev.md`，其中固定的口径：

- 需求阶段：初始需求走 `wayfinder`；后续新增需求由 AI 在 `wayfinder` 与 `grill-with-docs` 中判断；两条路线最后都经 `to-spec`/`to-tickets`。**tracker 落点已被 §22 取代**：requirement 原文写工作台 artifact，spec/票据落到 deck tracker（不再写 spec.json/tickets.json）。
- 提问：一轮对话中所有 `question` 围栏合并为一个 `source=agent.question` Decision，工作台 UI 一次提交全部问题，后端一次 `agent.chat {interaction_responses}` 回写；agent UI 从消息 metadata 回显已答状态。
- 开发：每张已解锁 ticket 一个独立后台会话（一票一会话），已解锁票可并行；每个 ticket prompt 加载 `implement`，并按技能要求加载 `tdd` 与 `code-review`。并发只由 agent 的 `max_concurrent_sessions` 控制；`wb_dev_run` 不再接受 `max_sessions`，遇到 agent 并发拒绝时本轮停止派发，下一轮重试。
- agent UI：需求、原型与每个 ticket 会话都绑定同一工作台项目并带明确标题，会话列表中可分别打开查看全部对话记录。
- 提示词统一位置（ADR-0165 更新）：公共阶段提示词在 `templates/webxui/common/prompts/*.md`（5 阶段 × 正常/headless）；前端片段在 `templates/webxui/frontends/<id>/prompts/`（Svelte：`guidelines.md`、`prototype.md`），后端片段在 `templates/webxui/backends/<id>/prompts/guidelines.md`（`rust`、`c`、`powershell`）。由 `plugin-tools` 编译期嵌入并按项目的 frontend/backend/headless 组合（headless 不注入前端片段并拒绝 `prototype`）；`plugins/webxui/package/prompts/` 已移除。flow 用 `webxui.wb_prompt_render` 取渲染后的 prompt，Rust `ticket_start` 用同一个 renderer；改提示词要重建/安装 webxui（以及需要时 template core），不再改 flow JSON 或源码字符串。
- flow 条件分支汇合节点（`proto_open`/`dev_run`/`req_watch`）必须声明 `join:"any"`，否则 start_stage 分支或双 chat 分支会被 `all` join 判为未就绪而跳过。
- 验证：webxui 174 测试（workbench 29）、agent 168（新增技能可调用性测试）、workbench-ui 9、editor 4；flow validate 通过；本机部署 webxui 0.3.96 + agent 0.41.129；真实宿主验证了初始/新增需求 mode、prompt 渲染、wayfinder 技能注入、需求分支 `req_watch→req_wait`、无票据 `dev_run→signal→dev_wait→dev_check`、四个阶段/ticket 后台会话及标题在 `agent.sessions_list` 可见；临时探针已清理。

## 22. deck tracker 为唯一事实源（2026-12-26）

完整决策见 `docs/adr/0027-workbench-deck-tracker-single-source.md`；要点：

- 复杂项目工作区即 deck workspace，effort = 项目 slug；`.scratch/<slug>/spec.md`、`map.md`、`issues/*.md` 是唯一 tracker 数据。工作台不再读写 `artifacts/spec.json`、`tickets.json`，`wb_tickets_set`/`wb_ticket_update` 已移除。
- 工作台经宿主桥调用 deck 的 `snapshot`/`issue_get`/`issue_update`/`issue_patch`：`wb_tickets_list`、`wb_dev_*`、`wb_stage_check`、`wb_progress_get`、`wb_requirement_mode` 都读 deck 映射；实施票 = 非 wayfinder 的 issue，id = deck issue key；状态映射 `claimed→doing`、`blocked→blocked`、closed→done，其余→todo。
- `wb_dev_ticket_start` 写 deck `claimed`，`wb_dev_ticket_complete` 关闭 issue（closed，映射 done）并写验证 comment，`wb_dev_ticket_fail` 写 blocked + 失败 comment；dev execution/审计仍是工作台本机状态。
- requirement 原文/摘要仍是工作台 `requirement` artifact；`wb_artifact_get kind=spec` 映射 deck spec，`wb_artifact_put kind=spec` 明确拒绝。
- 需求提示词（`templates/webxui/common/prompts/requirement-initial.md` / `requirement-added.md`，headless 用同目录 `*-headless.md`；ADR-0165 后路径）允许并要求使用 `deck_context`、`deck_issue_create`、`deck_map_plan_create`、`deck_issue_patch` 等 deck 工具；`effort` 由 `req_mode` 注入。dev-ticket 提示词通过 `wb_dev_*` 代写 deck，不直接 `deck_issue_patch`。
- 待办角标仍只统计工作台 pending Decision；deck 的 spec/map/实施票在开发 tab 与 agent UI 的 deck「任务面板」查看（同一份文件，无需同步）。
- 不做历史迁移；旧 `spec.json`/`tickets.json` 不参与读取。`wb_diagnostics` 对复杂项目增加 `deck_tracker` required 检查。
- 验证（2026-12-26）：webxui 0.3.98 + agent 0.41.130 部署；webxui `cargo test` 176 项（workbench 31）、agent `cargo test` 169 项通过；flow `wb_flows_register` upsert 成功；真实宿主探针验证 `wb_tracker_snapshot`/`wb_requirement_mode`/`wb_stage_check`/`wb_diagnostics`，以及 `wb_dev_ticket_fail`（deck blocked + comment）与 `wb_dev_ticket_complete`（deck closed + comment、progress done、development 门通过）。agent 0.41.130 拆分 `max_loaded_sessions` 后，`wb_dev_ticket_start` 的真实 agent 会话路径验证成功（会话创建、deck claimed），并清理了会话/执行记录/项目登记/临时目录；agent UI 面板读取同一 deck snapshot。0.3.98 已移除工作台 `wb_dev_run` 的 `max_sessions` 固定并发参数/flow 输入，并发只由 agent `max_concurrent_sessions` 控制。

## 23. WebXUI 需求图片/附件（2026-12-26）

- 工作台页的“需求工件”面板支持添加图片/附件或 Ctrl+V 粘贴截图；最多 8 个，图片 ≤8MB，其他附件 ≤20MB；保存前可移除。
- requirement 工件 content 兼容旧纯文本与新 `{text, attachments:[{name,path,mime,kind,size}]}`；没有附件时仍保存纯文本。
- 新能力 `wb_artifact_attach`：接收宿主 blob，校验大小/类型后复制到 `.scratch/<slug>/attachments/<kind>/<hash>.<ext>`，返回附件元数据；随后 `wb_artifact_put` 保存 requirement，附件文件与工件一起进入同一次 git 修订。
- `wb_requirement_mode` 返回 requirement 附件清单；flow 的 `req_chat_init` / `req_chat_add` 把 `/nodes/req_mode/out/attachments` 传给 `agent.chat`。Agent 侧图片会作为视觉输入，其他文件按路径列给模型，供文件工具读取。
- 需求 initial/added prompt 要求更新 requirement 工件时保留已有 `attachments` 字段，不能删除用户附件。
- 验证：webxui `cargo test` 178 项（workbench 33）、`node scripts/workbench-ui-test.mjs` 11 项通过；真实宿主上传 blob → `wb_artifact_attach` → 保存 `{text,attachments}` → `wb_requirement_mode` 返回附件路径通过；真实宿主 `wb_pipeline_start` 启动 test 项目需求 flow 并创建“需求拆解 · test”会话通过；本机部署 webxui 0.3.100。
- 启动流程：工作台页保存需求后自动调用 `wb_pipeline_start`（需求阶段）；页面也提供“启动流程”按钮。同一项目已有 queued/running/paused run 时返回 `started:false, reason:active_run`，不重复启动；无活跃 run 时从 requirement 启动 `webxui.workbench.pipeline`。当前 WebXUI 保存需求本身不再只写工件。

## 24. 审批重复与宿主工具项目缓存修复（2026-12-26）

- **审批重复**（webxui 0.3.101）：`execution_watch` 原来先跑 `approval_check`/`interaction_check`，再回写已解决 Decision；人工刚批准、agent 尚未收到 `approve` 时，下一轮会为同一 `tool_call_id` 再开一张 pending Decision。修复：先把 resolved Decision 回写 agent，再做 pending 检查；`find_approval_decision` 对同一 `session_id + tool_call_id` 的 `pending/resolved` Decision 复用原记录（`cancelled` 除外），不再新建重复审批。已决定的历史卡仍保留为审计记录。
- **宿主工具被拒**（agent 0.41.132）：`host_tools` 默认是开的，`D:\a\test` 也在 agent 项目登记里；但 core 在构建时把 `known_projects` 固化进宿主工具目录，`project_open` 新登记外部项目后没有重建 core，导致 `ensure_workspace` 判定“宿主工具未在当前项目启用”。修复：`project_open`/`project_create`/`project_rename`/`project_migrate`/`project_delete` 成功后，若项目登记变化则重建 core（新会话使用新 core）。
- 验证：webxui 0.3.101 + agent 0.41.132 部署；webxui `cargo test` 179 项（workbench 34）、agent `cargo test` 169 项通过；真实宿主用 `agent.project_open` 新建外部项目后直接创建会话调用 `webxui.wb_project_list` 成功，不再出现“宿主工具未在当前项目启用”；test 项目重新启动需求 flow 后已能正常调用 webxui/deck 宿主工具，旧的重复/过期 Decision 已取消，当前新的 `deck.init_tracker` 写审批留给用户处理。

## 25. 图片预览、会话标题与旧会话归档（2026-12-26）

- 图片预览 480KB 不是产品策略：插件单帧 JSON 硬上限是 1 MiB（SDK `MAX_FRAME_BYTES`），原图要 base64（约 4/3）+ JSON 字段，所以旧 `file_preview` 只能直接回传约 480KB 以内的原图。agent 0.41.135 的 UI 图片预览、文件打开与下载改走 `file_blob`：插件返回宿主 blob id，浏览器从 `/api/v1/blobs/<id>` 流式读取原文件，图片用 blob URL 显示，不再受单帧限制（blob 上限 512MiB，附件上传仍按 agent/requirement 的限制）。`file_preview` 仅为兼容 API 保留，大图仍返回缩略图；agent UI 不再把预览失败误报为“图片文件已被清理”，显示真实原因。
- 旧会话重启不删除：workbench 新的 requirement/prototype 执行会先调用 `agent.session_archive` 归档同项目同阶段旧会话，旧会话保留在归档中（agent UI 默认隐藏，可切换显示），不会删除。
- 会话标题按内容生成：requirement/prototype 会话标题不再写死 `需求拆解 · 项目名`，而是取 requirement 正文首行摘要（最多 24 字）加阶段前缀，例如 `需求拆解 · 开发一个类似的todo系统`；开发票据仍使用票据标题。
- 验证：agent 0.41.135、webxui 0.3.102 部署；agent `cargo test` 169 项、webxui `cargo test` 180 项（workbench 35）通过；真实宿主对 746145 字节的需求截图调用 `file_blob` 返回 sha256 blob id，`/api/v1/blobs/<id>` 流式返回 746145 字节且与工作区原图逐字节一致，插件 UI RPC 返回 `structuredContent.$blob`；test 项目旧需求会话归档、新会话标题为 `需求拆解 · 开发一个类似的todo系统`。

## 26. 待办事件驱动与审批双端同步（2026-12-26）

- 待办疯狂刷新的根因：`execution_watch` 每轮都调用 `wb_agent_approval_check` / `wb_agent_interaction_check`，每次轮询都发 `workbench/event`；workbench 页订阅后 300ms 防抖被连续重置，于是整页反复 `loadSelected()`，`renderDecisions` 用 `replaceChildren` 重建 radio，用户无法保持选中。
- webxui 0.3.103：审批/提问 check 只在真实变化时发事件（新开 Decision、自动放行、审批回写失败；已存在 pending 不再重复发）。workbench 页收到 `agent.approval.checked` / `agent.interaction.checked` 只做 `wb_decisions_list` + 进度局部刷新；事件若含新 decision 才重绘待办，并在重绘前后保存/恢复已选 radio、checkbox 与自由文本草稿。
- agent 0.41.136：`agent.approve` 成功后发 `approval_resolved` 事件；agent UI 收到后从 `pendingApprovals` 和 DOM 移除对应审批卡。这样在 WebXUI 里批准/拒绝后，agent 面板的同一张弹框同步消失。
- 没有开启全局/会话 `auto_approve`：agent 现有 `auto_approve` 配置是有的（config 默认 false，可按会话设置），但它会让 agent 跳过审批事件，WebXUI 就不会再产生审批 Decision；当前设计是 WebXUI Decision 作为审批入口，agent 面板只保留同一审批的镜像并通过 `approval_resolved` 同步。若后面决定让工作台会话自审批，需要单独加一个显式的 workbench 配置，而不是默认打开。
- 验证：真实 workbench SSE 订阅在 6 秒内只收到 2 个事件（`agent.execution.opened` 1 次、`agent.approval.checked` 1 次），不再出现每轮持续刷新；webxui 0.3.103 + agent 0.41.136 部署；webxui `cargo test` 180 项（workbench 35）、agent `cargo test` 169 项通过。

## 27. question 只在 agent 侧出现、WebXUI 不显示（2026-12-26）

- 根因：workbench 的 `workbench.approval-watch` 是内存后台任务，webxui 插件重启会把正在运行的 watch 标成 `interrupted`（如 `plugin restarted before the task finished`）；agent 会话继续运行并输出 `question` 围栏后，没有 watch 再调用 `wb_agent_interaction_check`，所以 Decision 根本没生成，刷新页面只读已有 Decision，自然看不到。agent 临时不可用时 watch 的 `?` 也会让任务直接 `failed`。
- webxui 0.3.104：
  - watch 循环对 approval/interaction check、execution_get 的瞬时 agent 错误改为继续下一轮，不再直接退出；agent 恢复后仍能桥接 pending 审批/提问。
  - 插件启动后台线程调用 `recover_watches`：扫描 open execution，若对应 agent 会话 `running` 或仍有 pending approval/interaction，则用原 idempotency key 重新启动 watch（`interrupted`/`failed` 任务按 SDK 规则可重试）；启动时若 agent 未就绪则重试 20 次。
  - flow run 本身若因插件重启已失败，恢复 watch 只能补出 Decision/回写 answer；需要继续原流程时仍需重新启动 pipeline。
- 验证：webxui 0.3.104 部署后，test1 项目此轮 pending 的 agent question 被恢复 watch 捕获，WebXUI 出现 `agent.question` Decision “请一次回答本轮 14 个问题”，`watch:exec-c1e3763d0c22` 任务恢复为 running；webxui `cargo test` 180 项通过。

## 28. WebXUI 首页融合第一版（2026-12-27）

- 首页 `index.html` 移除“工”入口；项目树同时加载简单 `.wxui` 项目（`list_files`）与工作台项目（`wb_project_list`）。
- 项目类型用图标和 meta 区分：简单项目保留文件夹图标；复杂项目用四格图标、meta 显示“复杂”。复杂项目展开显示 `需求 / 页面 / 数据表 / 后端` 分组，简单工作台项目只显示 `页面 / 数据表`。
- 复杂项目点击后在首页主窗口内嵌 `workbench.html?embed=1&project=<id>&tab=<tab>`，不再跳走；工作台 embed 模式隐藏自身顶栏和项目侧栏，主窗口内显示四个 tab（需求 / 原型设计 / 开发 / 发布）和右侧待办按钮，待办按钮打开右侧 Decision 抽屉并显示 pending 角标。
- 新建项目弹窗支持选择简单/复杂；复杂项目要求填写工作区绝对路径并调用 `wb_project_create`；简单项目仍走原 `create_file`。打开 `.wxui` 入口不变；复杂项目从首页列表打开。
- 侧栏资源真实展开：新增只读能力 `wb_project_resources`（webxui 0.3.106），从复杂项目 `<workspace>/webxui/current.json` 读取 pages/tables、从 `package/flows/*.json` 读取后端 flows；首页展开复杂项目时显示 `页面 (N)`、`数据表 (M)`、`后端 (K)` 及对应具体条目，页面/表/flow 点击进入对应 tab 分组。
- 当前剩余：原型/发布 tab 目前是摘要/占位，等原型→开发接线和发布流程调整后接入；原型编辑器提交信号尚未接通。
- 验证：webxui 0.3.106 部署；`wb_project_resources` Rust 测试通过（pages/tables/flows 读取）；真实浏览器（Edge headless）冒烟通过：首页无“工”入口、识别 2 个复杂项目、展开子项为“需求/页面/数据表/后端”、点击项目后 iframe 显示 4 个 tab 和“待办 1”角标、切换原型 tab 可见；无 console/page error。

## 29. 拆票后移到 G2 之后与原型提交接线（2026-12-27）

- 需求阶段不再拆实施票：requirement-initial / requirement-added prompt 只要求 wayfinder + to-spec 更新 map/spec，明确不要调用 to-tickets；`wb_stage_check stage=requirement` 只检查 requirement artifact + deck spec，不再要求票据。
- G1 标签改为“确认需求与规格（G1）”；G2 标签选项改为“确认原型，复核规格并拆票”。
- G2 之后新增流程节点：`spec_open → spec_prompt → spec_chat → spec_watch → spec_done_wait(spec.reviewed) → spec_check → dev_run`。新增 `spec-review` prompt：读取 requirement + prototype，先修复 deck spec，再加载 to-tickets 建/调整 spec-ticket；`wb_stage_check stage=spec` 要求 spec + 至少一张未完成实施票；`spec_open` 使用 stage `spec`，会话标题“规格复核 · 需求摘要”，旧 spec 会话自动归档。start_stage 支持 `spec` 直接起这条复核路径。
- 原型提交接线：新增 `wb_prototype_submit` 能力，把 prototype 工件写入 `webxui/current.json`（带 base_revision CAS），从原型 execution 的 idempotency_key 解析 run_id 并发 `prototype.submitted` 信号；工作台原型 tab 增加“提交原型”按钮。这样不再需要手工拼 flow notify，G2 才能在提交后出现。
- 验证：webxui 0.3.107 部署；workbench 37 测试通过；flow fixture 断言 gate2→spec_open→spec_check→dev_run，且 gate2 不再直连 dev_run；新增 prototype/submit 测试验证 current.json 写入与 prototype.submitted 信号；需求 prompt 断言不再要求 spec-ticket。
- webxui 0.3.108：原型 tab 展示 prototype 工件的实际页面列表；发布 tab 继续展示 releases 列表。
- webxui 0.3.109：原型 tab 增加原型内容 JSON 编辑框，`wb_prototype_submit` 支持可选 `content`（编辑后的 WebXUI 项目文件覆盖 prototype 工件内容）；提交后写入 current.json 并发 prototype.submitted。当前原型的编辑/提交面是 workbench 原型 tab；可视化 WebXUI 编辑器绑定工作区草稿（ADR-0016 iframe/postMessage 接线）仍作为后续增强，不影响原型→G2→spec 复核→to-tickets→开发的流程连通性。

## 30. 多需求工作台实现（ADR-0028，工单 01/02）

- 实施票在 `.scratch/multi-requirement-workbench/`（spec 00，实施票 01–08）；01 需求记录模型、02 需求级 effort/flow、03 需求 UI、04 原型页 CRUD、05 开发 tab、06 发布、07 端到端验证、08 需求/bug 附件。
- 01（webxui 0.3.109 之后提交）：新增 `wb_requirements_list/get/create/update/delete`；`.workbench/requirements.json` 存原始需求、blocked_by、effort 等；生命周期状态从 deck spec 关闭、阻塞关系和当前 effort/flow 派生；保存不自动实施、不创建占位 effort。
- 02（webxui 0.3.110）：新增 `wb_requirements_implement`（创建需求专属 effort + 空 map/spec、设置 requirement.effort、按 requirement_id 启动 flow）与 `wb_completion_check`；flow 所有阶段节点接收 requirement_id/effort，新增 `complete_open → complete_prompt → complete_chat → complete_watch → complete_wait → complete_check`，完成后路由到 gate3_rule 或回 dev_run；`wb_requirement_mode`/`wb_stage_check`/`wb_dev_run`/`wb_dev_*`/`wb_agent_execution_open` 支持按需求 effort 作用域；prompt 增加 requirement_id/effort/requirement_body 与 spec-complete；测试覆盖实现建 effort/启动 run、阻塞需求拒绝、完成核对 done/continue_dev。
- 新建需求未实施不建占位 map/spec；`wb_requirements_implement` 时创建。需求/项目仍兼容旧的 project-slug flow 参数（缺省回退项目 slug）。
- 03（webxui 0.3.111）：需求 tab 改为多需求列表/详情/编辑表单：新增/编辑/删除、标题与原始输入、blocked_by 多选、状态徽标、实施按钮（待实施且未阻塞才可点）、相关 ticket 列表、deck 地图详情入口；新增 `wb_requirements_deck_detail` 返回该需求 effort 的 map/spec/issues 只读视图；Edge headless 冒烟通过创建/编辑/阻塞/删除与清理，无 console error。
- 04（webxui 0.3.112）：新增 `wb_prototype_pages_list`、`wb_prototype_page_save`、`wb_prototype_page_delete`；页面存 `webxui/current.json`，G2 通过时用决策钩子写 `.workbench/prototype-confirmation.json` 页面快照；页面状态按快照 hash 派生已确认/待确认，改页自动待确认；已确认且有关联票据的页面删除需 confirm；原型 tab 增加页面 CRUD 表单；workbench 40 测试通过，Edge headless 冒烟创建/编辑/删除页面通过。
- 05（webxui 0.3.113）：`wb_tickets_list` 聚合项目所有 effort 的实施票与 bug，并带 requirement_id/title/effort/unassigned；新增 `wb_work_item_create`（kind ticket/bug，直接走 deck issue_create；无需求时写入 `<project>-unassigned`，spec-ticket 先确保该 effort 有 spec；bug 沿用 deck bug 标签/类型）和 `wb_work_item_implement`（手动实施单张 ready 票启动单个会话，已认领/未解锁拒绝）；开发 tab 增加新增票据表单、类型筛选、来源需求与实施按钮；workbench 41 测试通过；Edge headless 冒烟创建 bug、类型筛选、实施按钮可用，测试数据已清理。
- 06（webxui 0.3.114）：新增 `wb_release_prepare` 返回平台/未完成/已完成票据；发布 tab 增加手动发布弹框（平台、thin/fat、本地/GitHub/Gitee 目标、未完成票警告），调用 `publish_workspace` 并轮询 `wb_tasks_get`；`publish_workspace` 成功后把当时已完成/未完成票据写入 release 元数据；手动发布独立 G4；workbench 42 测试通过；Edge headless 冒烟打开发布弹框、默认平台与无未完成票提示、关闭通过。
- 08（webxui 0.3.115）：新增 `wb_requirements_attach`（需求附件，元数据挂需求记录，文件在工作区 `.scratch/<slug>/attachments/requirement/`）、`wb_work_item_attach`（bug/实施票附件按 deck issue 的 effort+ticket 记在 `.workbench/issue-attachments.json`，文件在工作区附件区，不建独立 bug 副本）、`wb_attachment_get`（顶层能力，走宿主 blob 读取，路径限制在项目 `.scratch/<slug>/attachments/`）；`wb_tickets_list` 行带 attachments，`wb_requirements_*` 返回 attachments；需求详情与开发 tab 支持上传/查看图片预览与下载；workbench 43 测试通过；Edge headless 冒烟需求附件与 bug 附件上传、预览、清理通过。
- 09（webxui 0.3.116）：首页简单/复杂项目标题操作统一为发布、导出、重命名、删除；新增 `wb_project_rename`、`wb_project_delete`（只删登记保留工作区）、`wb_project_export`（当前 webxui/current.json 导出 .wxui）；复杂项目发布操作打开工作台发布 tab 并自动弹发布框（iframe `publish=1`）；简单项目展开只显示“页面/数据表”分组，点击分组进入带 CRUD 的页面/数据表视图；workbench 44 测试通过；Edge headless 冒烟简单/复杂标题四按钮、简单分组与 CRUD 视图、复杂发布弹框通过。
- 10（webxui 0.3.117）：项目登记增加 `headless` 无页面模式（创建/重命名弹窗可勾选）；新增 `wb_requirement_route` 在 G1 后按项目 headless 路由到 spec_open（跳过 proto/G2）或 proto_open；flow 增加 requirement_route 节点；headless 项目的原型页 CRUD/提交原型拒绝并显示“无页面应用（headless）· 跳过原型/G2”；发布准备允许空页面；workbench 45 测试通过；Edge headless 冒烟创建 headless 复杂项目、工作台原型 tab 无页面显示与按钮禁用通过。
- 11（webxui 0.3.118）：新增 `workspace_publish::packaging_decision`：无 plugin 依赖且无 flow 依赖 → standard，否则 composite；`publish_workspace` 支持 `packaging=auto/standard/composite`，强制 standard 且有依赖时报错；`publish_app` 在 standard 时走 `export_project_source` 标准单插件工程并复制 AOT 到 payload/web，composite 走原 `publish_project` 复合应用；`export_project_source` 支持无页面/无 UI 标准插件（跳过站点导出、无 `ui` 字段、build.sh 允许无前端产物）；`wb_release_prepare` 返回 packaging/plugin_dependencies/flow_dependencies，发布弹框显示检测结果并可选择 auto/standard/composite；release 元数据记录 packaging 与依赖清单；workbench 45 测试与 Edge headless 发布弹框检测冒烟通过。

## 30.1 UI 收敛（webxui 0.3.125）

- 四个工作台 tab 改为无外框标准表格：表头右侧图标新增；需求列拆为标题/说明，原型拆为标题/页面名，开发拆为编号/标题/类型；状态改为圆点+文案，待办改为无胶囊平按钮。
- 表单与编辑不再堆在列表下方：需求编辑、原型页面编辑、票据新增、手动发布、原型工件、deck 地图均为弹框；按钮在弹框底部右对齐。
- 详情改为整页详情（返回列表）：需求详情、票据详情、发布详情不再作为行下块；附件在详情页处理。
- 待办抽屉：头部固定（标题/数量/关闭），待处理与历史分成两个独立 tab，默认待处理；历史项紧凑只读并保留重开；删除“手动添加待办”入口（产品无此需求）。
- 简单项目页面/数据表视图去掉项目信息、返回项目按钮与文字操作，改为图标新增/复制，并去掉外层卡片与行卡片嵌套。
- 企业级中性色：左侧/侧栏白色、右侧主区 `#f5f6f8`、边框 `#e4e7ec`、文本 `#101828`、次文本 `#667085`、主操作 `#2563eb`；只保留一个蓝色主操作色。
- 复杂项目树按分组嵌套：页面只出现在“页面”分组下，数据表只在“数据表”下，后端分组只显示 flow。
- 项目树改为单项目展开：打开/切换项目时自动收起其他项目，启动只恢复最近选中项目展开；手动展开另一个项目同样会收起旧的（兼容清理旧 localStorage 的多 expanded）。
- 原型 tab 去掉“原型工件”入口和 JSON 弹框；待确认页面操作列增加“确认页面”，确认后该页并入 G2 确认快照、状态变已确认且确认按钮消失（新增 `wb_prototype_page_confirm`）；未选中项目图标改为中性灰，只有选中项目图标用主色。
- 原型页面编辑弹框读取 `page.page.snapshot`（列表 API 原始页面字段），修复编辑后 WebXUI 保存的 snapshot 在弹框显示为空的问题；切回工作台标签页时自动刷新项目数据（弹框打开时不刷新），确保编辑器保存后的页面列表/编辑内容及时更新。
- 原型提交入口移到待确认页面行的操作列（纸飞机图标），提交时读取 `wb_bind_workspace.content` 调 `wb_prototype_submit` 发往 flow；与确认页面并列，顶部不再提供原型工件入口。提交提示“进入 G2 审核，推进 flow”，确认提示“写入 G2 确认快照，不推进 flow”。
- 简单项目页面/数据表列表：同名标题/名称不再重复显示，行内操作图标改为无边框幽灵按钮，行 hover 高亮。
- 列表配色：左侧白、右侧 `#f5f6f8`，树选中行改为中性灰 `#eef1f5`（只保留选中文字/图标蓝色强调）；未选中图标灰色。复杂项目树只保留“需求/页面”工作台导航，移除没有对应页面的“数据表/后端”分组（此前点击会错落到开发 tab）；复杂项目数据表/后端在 WebXUI 编辑器维护，简单项目仍保留数据表管理。
- 复杂项目打开闪屏修复：工作台 iframe 在 head 内提前识别 `embed=1` 并隐藏顶栏/侧栏（不等 JS 执行），同时给 iframe 和页面设置统一 `#f5f6f8` 底色，避免空白白底闪一下；禁用 workbench.js 时验证 embed 布局仍立即生效。
- 项目树选中只高亮最末级：项目行只在直接选中项目时高亮，分组行只在选中分组时高亮，末级页面行独立高亮；点击页面叶子不再让项目/分组/叶子三行同时变灰。
- 删除复杂项目时同步清理工作台侧 agent 执行记录（`data/workbench/executions/*.json`）、同项目关联/手动创建的 agent 会话（按 `sessions_list` 的 project/workspace 匹配）和 agent 项目登记（`session_delete` + `project_delete(delete_scratch:false)`）；agent 根会话的 `session_delete` 会级联删除子会话并清理各会话的 job 快照，有会话或后台任务正在运行/停止中时拒绝删除；工作区文件（`webxui/`、`.workbench/`、`.scratch/`、组件、flow、发布记录、git）仍保留。简单项目继续由 `delete_file` 清理文件数据。
- 新建/编辑弹框文案缩短：`无页面应用（跳过原型/G2）`、`公共项目（可查看/复制表）`，避免复选框文字换行。
- 创建需求和票据（实施票/缺陷）时支持直接选择图片/截图等附件：弹框内暂存文件列表（可移除），保存后自动调用 `wb_requirements_attach` / `wb_work_item_attach` 上传并关联；创建后详情仍可继续添加/查看附件。
- 支持 Ctrl+V 粘贴截图：需求/票据创建弹框打开时粘贴图片进入待上传列表；需求/缺陷详情页打开时粘贴图片直接上传并刷新附件。粘贴的剪贴板图片无文件名时自动命名 `screenshot-<时间戳>.<ext>`。
- 需求与票据（含 bug）详情附件：图片附件按网格直接显示缩略图（多图并排），点击缩略图打开放大预览；非图片附件仍显示文件名按钮。共用 `workbench-attachments.mjs`，缩略图通过 `wb_attachment_get` 返回的 blob 地址加载。
- 详情页布局改造：详情内容居中为 920px 白色卡片，标题 22px，正文用浅灰块，附件与相关 ticket 用分隔线分组；静态资源 URL 带版本参数（当前 `?v=0.3.149`），避免浏览器继续使用旧版附件渲染。
- 图片预览改为纯图片 lightbox：深色半透明遮罩 + 居中图片 + 右上角圆形 ×，不显示文件名/下载栏；点击遮罩或 Esc 关闭。图片缩略图去掉名称文字，只显示缩略图（aria-label/title 保留可访问名称）；非图片附件仍显示文件名与下载入口。
- flow 校验与错误同步修复：pipeline flow 去掉了导致宿主 validation 拒绝的 `complete_check -> dev_run` 回边（完成节点移除，`dev_check -> gate3_rule`），删除无用的 `wb_completion_check`/`wb_prompt_render` 额外入参，`spec_open` 增加 `join:any` 让 `start_stage=spec` 重试可进入规格阶段；所有随包 flow 变更必须在启动时或 `wb_requirements_implement` 前同步。
- `wb_requirements_implement` 启动前强制同步随包 flow，同步失败直接返回错误且不创建空 agent 会话；已有 effort 或失败状态的需求允许重试：按当前 deck（spec 是否存在、是否有票据）选择 `requirement/spec/development/prototype` 起点。需求详情/列表显示最近失败 run 的错误（`flow_error`），状态为 `stopped_failed`，列表可点“重新启动流程”；`flow_active` 标记当前是否有活跃 run，避免把空闲的 spec_review/development 误判为进行中。
- agent 审批 Decision 显示真实工具名与参数摘要：`tools_call` 从 `arguments.name` 解出目标方法，`arguments.arguments` 作为参数摘要；`decision.tool_name/tool_target/tool_arguments_summary` 落盘并在待办里渲染。旧审批决策在轮询/列表时补写上下文。
- 直接去 agent 界面批准/拒绝后，WebXUI 通过 `session_audit` 的 ToolAudit 结果回写对应 pending Decision（批准/拒绝 + rationale“已在 agent 中…”）；`wb_agent_approval_check` 与 `wb_decisions_list` 都会做一次对账，解决 watcher 已停止时的历史残留。
- 失败重试门禁修正：不能仅凭 deck 里已有 spec 就判定 G2 已过（旧失败 run 可能提前建了空 spec）。非 headless 项目只有在 `.workbench/prototype-confirmation.json` 有真实页面确认快照时才允许从 spec/development 续跑；否则 `wb_requirements_implement` 从 requirement 重来。`agent.failure` Decision 解决时也会把对应票据重新排队（`blocked -> todo`），无活跃 run 时按同一门禁规则启动新 run（retry/ai 从 development，back 从 spec；没有 G2 证据一律从 requirement），而不是什么都不做。
- 降低审批轮询频率：`wb_agent_approval_check` 仍保留（发现待审批/自动审批/创建 Decision 的唯一入口），但 flow 的 watch 节点和 dev_run 的 `interval_ms` 从 250ms 调整为 1000ms，`wb_agent_execution_watch` / `wb_dev_run` 默认值也改为 1000ms；审批从 4 次/秒降为 1 次/秒。
- 审批/提问改为宿主事件总线（0.2.16 宿主 + agent 0.41.138 + webxui 0.3.159）：agent 发布 `agent.approval.requested/resolved`、`agent.question.requested/resolved`；WebXUI 订阅后触发内部 approval/question 对账并发 UI 事件；`wb_agent_approval_event` 能力、`execution_watch`/`dev_run` 的 `interaction_check` 轮询已删除。agent UI 直接回答 question 后，刷新/事件对账会取消 WebXUI 的旧 pending question Decision（reason: question answered outside WebXUI）。
- 事件丢失兜底：`wb_decisions_list` 对账与 WebXUI 启动/订阅 Reset 都会扫描本项目 open execution，补做 approval_check 和 interaction_check（找回丢失的 requested 事件）；resolved 事件丢失由 `session_audit`/`pending_approvals` 对账关闭旧 Decision。事件是通知，agent 的 pending/audit 状态仍是事实源；无订阅者时 agent 审批/提问本身不受影响。
- 弹框统一（webxui 0.3.156）：项目页与交付工作台共用 `dialogs.css` / `dialogs.mjs` 外壳，所有原生 dialog 与数据表保存前预览统一为固定头部、右上角 X、正文独立滚动、底部操作区；点击 X/遮罩/Esc 均可关闭。deck 地图详情取消文档块内层滚动，只保留弹框正文统一滚动。
- 票据详情正文（webxui 0.3.157）：新增 `wb_work_item_get`，开发 tab 打开 ticket/bug 详情时按需从 deck 取完整正文（列表仍只读摘要）。
- 附件删除移入编辑弹框（webxui 0.3.157）：需求编辑弹框显示已有附件（含图片与文件）并可逐个移除，点击保存后再生效；创建需求/票据时待上传列表继续支持移除。详情页只保留查看与添加附件，不再显示移除按钮。后端保留 `wb_requirements_attachment_remove` / `wb_work_item_attachment_remove`，无其他引用时同步清理附件文件。
- 编辑器附件缩略图（webxui 0.3.158）：需求编辑弹框的已有附件和需求/票据创建弹框的待上传附件中，图片只显示缩略图，不再显示文件名，移除 × 固定在缩略图右上角；非图片文件保留文件名与移除按钮。验证：`cargo test` 195 项通过；`workbench-ui-test` 11 项通过；Edge headless 冒烟 27 项通过（全部弹框 X/固定头部/正文滚动、编辑弹框与待上传图片缩略图及右上角 X、需求图片附件移除并保存、待上传文件移除、bug 正文显示、详情页不显示删除按钮、项目页弹框统一、无 console/page error）。
- 修复多需求流程 `req_check` 漏传需求范围：补上 `requirement_id`/`effort` 入参，`wb_stage_check` 不再回退读取旧 `artifacts/requirement.json`，避免 os error 3；加随包 flow 回归断言（webxui 0.3.160）。
- 需求会话清理：删除需求时清理该需求的执行记录，空 agent 会话直接删除、非空会话归档；重新实施前清掉上次失败留下的空会话，避免需求列表/agent UI 堆积空壳会话（webxui 0.3.161）。
- 修复 G1 提前弹出：需求/原型/规格阶段不再用 `agent.chat` 的回合结束回调发完成信号（agent 提问后回合也会结束）；改由 `wb_agent_execution_watch` 在 session 空闲且无 pending approval/question 时调用 `wb.signal_run`，flow 的 req_watch/proto_watch/spec_watch 带 run_id/signal/signal_key；chat 节点移除 callbacks，避免 grilling 未答就进入下一阶段（webxui 0.3.164）。
- 待办历史 question 勾选态：已解决 question Decision 的历史卡片按 `answer.answers`（兼容旧单题 answer.value/values）渲染已选项并禁用编辑；新增 selectedQuestionOptions 纯函数和 UI 测试（webxui 0.3.164）。
- 待办答题卡（webxui 0.3.164）：提交按钮由「一次提交全部回答」改为「提交」；多选题/单题改为题号徽标卡片（去掉题干重复 Q 前缀、多选标签、说明、选中态选项卡片），顶部显示已回答进度条，未答完禁用提交，切换待处理/历史保留作答草稿；需求/原型已确认页面删除与简单项目升级改用统一确认弹框（固定头部、右上角 X、危险操作红色按钮，取消默认聚焦），不再调用原生 confirm。
- 数据表设计器（webxui 0.3.164）：基础信息与字段表单改为内联 flex + wrap，字段行由约 5 行压缩到 1–2 行（宽屏一行、放不下自动换行）；顶部返回/保存、新增字段、字段上移/下移/删除、枚举选项添加/移除改为图标按钮并保留 title/aria-label；补字段序号、字段计数、胶囊复选开关和枚举选项区，设计器最大宽度 1120。
- 验证（webxui 0.3.164）：`cargo test` 198 项通过；`workbench-ui-test` 12 项通过；Edge headless 冒烟 30 项通过（3 题答题卡布局/去重题号/进度/禁用提交/切换筛选保留草稿、需求删除确认取消与确认、已确认原型页删除确认、原生 confirm 未调用、数据表设计器字段布局/图标按钮/类型切换/枚举选项增删/上移保留值、无 console/page error）。
- watch 写回重试：已解决的 question/approval Decision 写回 agent.chat 时，如果恰好遇到会话仍在运行而失败，旧逻辑已把 decision 记入 applied 集合导致永不重试（第二轮 9 题 WebXUI resolved 但 agent 历史未勾选/未继续的根因）；现在写回成功才记 applied，失败下一轮继续重试（webxui 0.3.164）。
- agent 界面直接回答 question 同步：读取 agent transcript 里的 interaction_responses，按 Decision.questions 组装完整 answer 并用 human 来源 resolve；旧版本已 cancel 且无 answer 的 question Decision，在 transcript 有完整答案时重开并回填，保证 WebXUI 历史显示勾选项；只有缺答案时才保持 cancel（webxui 0.3.165）。
- 历史答案卡折叠（webxui 0.3.165）：历史待办的答案卡默认折叠，点击标题行/题数展开或收起（aria-expanded + aria-controls）；展开后的卡片为只读态，选项输入全部 disabled、无 hover/pointer 反馈，不改变已选答案，重开按钮保持独立。验证：Edge headless 冒烟 35 项通过（含历史默认折叠、展开只读、点击不改变已选、收起与重开保留）。
- 待办历史只读：移除历史卡片上的「重开」按钮/回调（后端 `wb_decisions_reopen` 能力保留给运维 API，UI 不再入口），避免 agent/flow 已处理后重开会造成历史与运行态不一致（webxui 0.3.166）。
- 待办历史倒序分页：`wb_decisions_list` 支持 `history` / `order` / `offset` / `limit`，返回 `pending` / `history` 总数与 `has_more`；历史按 `updated_at_ms` 倒序，首屏 20 条；前端待处理与历史分数据，历史抽屉滚动到底部才加载下一页（同版本 0.3.167 原地更新，避免打断当前 run）。
- deck 地图/规格详情 Markdown 渲染：新增安全 DOM 渲染器 `workbench-markdown.mjs`，支持标题、段落、列表、引用、围栏代码、粗体/斜体/行内代码/链接；地图与 spec 共用该渲染；链接仅允许 http(s)/mailto/相对地址；补充解析单测（同版本 0.3.167 原地更新）。
- 原型工件与页面同步：`wb_artifact_put(kind=prototype)` 自动同步 `webxui/current.json`；原型列表在 current 为空时从 prototype 工件回填；`wb_prototype_submit` 提交后把用户编辑后的 current 回写 prototype 工件，确保 flow 的 `proto_read → proto_refine → G2` 读到提交内容；补同步/回写测试（同版本 0.3.167 原地更新）。
- watcher 恢复补发 flow 信号：插件重启后 `recover_watches` 从执行记录 `idempotency_key` 反推 run_id/signal，恢复的 watcher 继续带信号参数；若会话已空闲则直接补发完成信号，避免 flow 永久卡在 req/proto/spec wait；修复当前 proto_gen_wait 卡住和需求状态停在原型设计中（同版本 0.3.167 原地更新）。
- 原型提交入口修复：页面确认只写 G2 快照不推进 flow，之前确认后“提交原型”按钮消失导致卡在 `proto_edit_wait`；原型工具栏新增始终可见的“提交原型进入 G2”按钮（有页面时显示），复用 `wb_prototype_submit`（写 current、回写工件、发 `prototype.submitted`），单页按钮也走同一路径（同版本 0.3.167 原地更新）。
- 操作反馈 toast：工作台底部新增短时 toast（成功/失败样式、最多 3 条、自动消失）；原型提交显示“原型已提交，等待 G2 确认”，页面确认显示“页面已确认”，失败同时弹错误 toast；提交期间禁用按钮防重复点击（同版本 0.3.167 原地更新）。
- 规格复核工具检索：spec-review 提示词要求按完整能力名搜索 `webxui.wb_requirements_get` / `webxui.wb_artifact_get`，禁止用“项目上下文”泛搜；相关 webxui 能力描述补充“项目上下文/需求上下文/原型上下文”关键词，提升 tools_search 命中率（同版本 0.3.167 原地更新）。
- 规格复核读取页面：spec-review 提示词要求调用 `webxui.wb_prototype_pages_list` 看页面确认状态、调用 `webxui.wb_artifact_get` 读取 `content.pages` 并逐页对照；工具未加载时按完整名称 tools_search（同版本 0.3.167 原地更新）。
- 详情页调整：票据详情说明改用安全 Markdown 渲染；需求详情相关 ticket 可点击进入票据详情；deck 地图入口改为需求标题/ID 后的地图图标；移除需求/票据详情页的“添加图片/附件”按钮、文件 input 和详情页粘贴上传（附件只在创建/编辑弹框维护，详情只读查看）（同版本 0.3.167 原地更新）。
- deck 详情滚动优化：移除弹框 `dialog::backdrop` 的全屏 `backdrop-filter: blur`（长 Markdown 滚动时避免持续重算整屏模糊），改为纯色遮罩；同版本 0.3.167 原地更新。
- 附件缩略图：缩小为 72px 高/约 96px 列，图片统一 `object-fit: contain` 完整显示原图而不是按原始尺寸裁剪左上角（同版本 0.3.167 原地更新）。
- 审批历史状态文案：`agent.approval` 类型 resolved Decision 按 answer.value 显示“已批准”（绿色）或“已拒绝”（红色），不再统一显示“已决定”；含超时自动拒绝（webxui 0.3.167 原地更新）。
- 原型提交按钮按阶段显示：仅当存在已确认页面且仍有需求处于“原型设计中”时显示；进入 G2/开发等后续阶段自动隐藏，提交函数本身也会拒绝重复提交并 toast 提示；补纯函数测试（同版本 0.3.167 原地更新）。
- 新建项目弹框按项目类型联动：简单项目隐藏“工作区绝对路径”，复杂项目隐藏“公共项目”勾选；切换项目类型即时生效。
- 原型页面 WebXUI 编辑器工作区模式：`editor/index.html?workspace=1&project=<id>&file=<id>&page=<name>`；编辑器通过 `wb_bind_workspace` 读取工作区 `webxui/current.json`，保存通过 `wb_editor_submit` 写回并生成修订；旧插件文件模式不变。
- 验证：workbench-ui-test 11 项通过；Edge headless 冒烟验证需求表列拆分、详情页/deck 弹框、各表单弹框、待办筛选与历史、无手动添加待办、数据表新建进入表设计器（未跳票据）、工作区编辑器打开 test1 页面并写回/恢复页面标题、左右配色与树分组，无 console/page error。

## 31. 多需求工作台收口（票 07）

- 实施票 01–11 全部关闭；webxui 最终版本 0.3.118（`059b19c`）。
- 全量 `cargo test` 190 项通过；workbench 45 项；`workbench-ui-test` 11 项、`workbench-editor-test` 4 项通过。
- 浏览器冒烟均为 Edge headless：需求 CRUD/阻塞/状态/清理、原型页 CRUD/待确认、开发 bug 新建/筛选/实施按钮、附件需求/bug 上传与图片预览、发布弹框平台/票据提示、首页简单/复杂标题四按钮与复杂发布弹框、headless 项目原型禁用均通过；测试数据已清理。
- 已知限制：标准/复合 spk 的真实 store 构建、安装与运行未在本机执行（依赖检测、分支代码与发布准备已验证）；未跑真实模型的多需求并行全流程；bug 附件在 deck 面板自身尚未显示（WebXUI 内可查看）；可视化 WebXUI 编辑器绑定工作区草稿仍按 ADR-0016 后续项。

## 32. flow 轮询收敛（ADR-0030，票 #128）

- 实施（2026-12-27）：agent 新增宿主事件 `agent.session.state_changed`（回合开始 running、回合结束 idle + completed/failed/cancelled，payload 含 session_id/turn_id）；异步发布、失败只 warning、无宿主桥不发布。WebXUI 的 `host_events` 订阅该主题并增加进程内 `WorkbenchWake`，每个已识别事件及 Reset 补查后唤醒；`wb_decisions_resolve`、`wb_dev_ticket_complete`/`fail`、`wb_work_item_create`/`implement` 成功后也唤醒。
- `wb_agent_execution_watch` / `wb_dev_run` 改为立即检查 + 事件唤醒 + 低频兜底：`interval_ms` 作为兜底间隔，默认 15000ms，随包 `workbench.pipeline.json` 的 `req_watch`/`proto_watch`/`spec_watch`/`dev_run` 同步为 15000；`recover_watches` 不再强制 250ms。等待期间不发 agent/deck RPC，`max_rounds` 保留为最多唤醒/对账轮数。`wb_decisions_list`、启动/Reset 对账、session_audit、`recover_watches` 兜底全部保留；事件仍只作失效提示。
- 验证：agent `cargo test` 175 项通过；webxui `cargo test` 209 项通过；新增 agent 状态事件发布/失败隔离/无桥静默测试，webxui `WorkbenchWake`、watch 事件唤醒/取消、dev_run 票据完成事件唤醒、host_events 新 topic 唤醒、pipeline 15000 断言、workbench 事件唤醒测试；flow fixture、JSON 校验通过；`helpers.rs` 无增长（`pump_run` 提取到 `pump.rs`）。
- 宿主部署（2026-12-27）：存在暂停中的 `run-1798318887212-3`（wait_id `dev_wait#1`），按同版本原地更新 agent 0.41.138 / webxui 0.3.167，避免 binding 版本变化打断 run；部署后 `webxui` 日志确认“已订阅 agent 审批/提问/会话事件”且 `workbench watch recovery` 正常；新建后台会话跑一次无工具真实回合并删除，`webxui` 收到两次 `agent.session.state_changed`，原暂停 run 保持 `paused`/`dev_wait#1`。直接使用 agent UI 不新增 UI 通知，只多宿主总线上的回合开始/结束两次异步发布。
- 未覆盖：真实模型多需求并行全流程与页面关闭后的完整开发推进未在本轮重新 dogfood；标准/复合 spk 真实 store 构建/安装运行仍按 ADR-0028 既有缺口处理。发布版本号待暂停 run 收口后再升。

## 33. flow 停止传播与 agent 回合中断恢复（ADR-0031，票 #129）

- 实施（2026-12-27）：agent 新增 `turn-leases.json` 持久化回合租约（chat 开始写 running、pump 结束清理、启动把遗留 running 转 interrupted、删除/归档会话清理）；`session_status` 新增 `interrupted`/`interrupted_turn`；启动后异步发布 `agent.turn.interrupted`（20 次 × 250ms 重试，失败只 warning，无宿主桥不发布）；`agent.cancel` 取消 run 后清掉该会话 pending approvals。版本 0.41.139。
- WebXUI：`host_events` 订阅 7 个主题（新增 `agent.turn.interrupted`、`service.flow_run_changed`）；新增 `workbench/stop.rs` 停止协调：按 run_id（或 `<run_id>-<stage>` 幂等键；旧记录退回 project/requirement 范围）停止关联 execution/watch/dev_run、调 `agent.cancel`、取消 pending Decision、保留工作区；agent 回合中断在 req/proto/spec 阶段取消关联 flow run，在开发票据调用 `ticket_fail` 并保留 execution interrupted；`execution_watch`/`recover_watches` 检查中断与 run 停止、`dev_run` 每轮派发前回查 run；需求派生把 `cancelled`/`failed` 显示为 `stopped_failed` + `flow_error`（含 status）。`wb_agent_execution_open` 保存 `run_id`，manifest schema 与随包 pipeline 的 req/proto/spec open 同步传 `run_id`。版本 0.3.168，`minSvcd` 0.2.17。
- 验证（本地）：agent `cargo test` 182 项通过；webxui `cargo test` 217 项通过；host ADR-0079 测试见宿主 ADR。
- 真实宿主验证（2026-12-27；host 0.2.17 / agent 0.41.139 / webxui 0.3.168）：
  - 取消在飞要求阶段 run `run-1798359355701-1`：webxui 日志收到 `service.flow_run_changed`，`flow.run.stopped` 记录 execution 取消、watch 任务为空、pending Decision 取消 1 张；execution 变 `cancelled`/`flow`，agent 会话 running=false，`turn-leases.json` 清空；临时需求 `req-0004` 变 `stopped_failed` 且 `flow_error.status=cancelled`/`message=流程已取消`。
  - 强杀 agent 进程模拟回合中断（run `run-1798359471108-2`）：重启后租约转 interrupted，webxui 收到 `agent.turn.interrupted` 与 `service.flow_run_changed`，execution 标记 `interrupted`/`agent`，关联 run 取消；`session_status.interrupted=true` 并带中断 turn；临时需求已删除。
  - 带 pending approval 的 run 取消：取消后 `pending_approvals_count` 1→0、租约清空、execution cancelled；临时需求已删除。
- 宿主订阅踩坑：`known_plugin_namespaces` 必须把 `service.flow_run_changed` 也当宿主主题豁免，否则桥以未知命名空间拒绝订阅；已在 host 修复并补 bridge 测试（现场日志表现为订阅一直 `core calls are unavailable: no host token or bridge`）。
- 未覆盖：`paused(manual)`/`paused(journal_limit)`/`paused(interrupted)` 人工恢复 UI；旧版无 `run_id` dev_run 任务；旧归档会话遗留租约不自动回扫；flow 停止事件查询 host 失败时由 watcher/dev_run 下一轮兜底。

## 34. 停止原因透传与开发失败恢复入口统一（ADR-0032，票 #130）

- 实施（2026-12-27，webxui 0.3.169，host/agent 不变）：agent 中断原因统一为 `agent 回合中断`，同时写入 execution `stop_reason`、flow run 取消 reason、开发票据失败 Decision 的 `question_reason`；需求 `flow_error` 读取 `run.error.detail`（agent 中断直接显示原因，其它取消原因显示 `流程已取消：detail`，无 detail 仍为 `流程已取消`），`failed` 且来源 agent 时加 `agent 回合中断：` 前缀，并新增 `stop_source`（从关联 execution 或原因推断，缺省 `flow`）。
- 需求派生新增 `pending_failure_decision`（pending `agent.failure` Decision 经 session→execution 映射 requirement/effort/ticket/reason）；`wb_requirements_implement` 遇到 pending failure Decision 直接拒绝启动、不清理会话；前端列表/详情显示“有失败票据待处理，请先在待办中处理恢复方式”并禁用重试按钮（`workbench-model.mjs` 纯函数 + `workbench-ui-test.mjs` 覆盖）。
- 开发失败恢复统一到 Decision：`ticket_fail` 在 Decision 落盘后才 `notify_wake`；`wb_dev_run` 在 stalled 且范围内有 pending `agent.failure` Decision 时保持任务 running，不发送 `development.done` 失败信号，flow 停在 `dev_wait`；`resolve_decision` 在票据重排队/flow 对齐后才唤醒；`handle_failure_decision` 重排队后 notify，活跃 run 存在时只重排队不另起 run。
- 验证：webxui `cargo test` 220 项通过；`node scripts/workbench-ui-test.mjs` 16 项通过。真实宿主（host 0.2.17 / agent 0.41.139 / webxui 0.3.169）对临时需求强杀 agent 后，需求 `flow_error` 显示 `agent 回合中断` 且 `stop_source=agent`，execution 为 interrupted、stop_reason 为 `agent 回合中断`；临时需求已删除。审查补丁：Decision links 持久化 requirement_id/effort 作为 session 映射兜底；`awaiting_failure_decision` 读取失败按等待处理；`resolve_decision`/`wb_decisions_cancel` 保证唤醒；取消文案严格按 detail 规则；前端详情提示同步 title。
- 未覆盖：开发票据中断后等待 Decision 的完整真实宿主链路仅由单元测试覆盖；Decision 取消/解决为 cancel 后 blocked 票据仍缺 UI 手工恢复入口（不自动重排队）。

## 35. 工作台 run 步骤条与事件驱动控制（ADR-0033，票 #131）

- 实施（2026-12-27，webxui 0.3.170、minSvcd 0.2.18；依赖 host 0.2.18）：需求视图新增 `flow_run`（8 步步骤条、current_step、状态/暂停原因/等待令牌/错误）；宿主新增 `service.flow_run_progress`（按步骤可见投影签名去重发布，live-only）。WebXUI 订阅第 8 个主题，收到进度事件后 emit `workbench/event flow.run.progress`（不带 project_id、不查宿主 run、不唤醒后台 watcher），由现有前端防抖刷新当前项目；无轮询/定时器。
- 新增 `wb_requirement_run_action {project_id, requirement_id, action:"pause"|"continue"|"cancel", reason?}`：FlowHost/PeerFlowHost 接 `flow_pause`/`flow_continue`/`flow_cancel`；`active_run_for` 传播宿主错误；校验 run 归属与状态（pause 仅 running、continue 仅 paused(manual/journal_limit)、cancel 仅非终态），pause/continue 带 reason 拒绝；cancel 后端默认 `用户在工作台取消`；返回 `{accepted,run_id,action}`。
- 前端：`workbench-model.mjs` 新增 `flowRunStatusLabel`/`flowRunActions`/`flowStepStateLabel`/`flowRunPauseHint`/`flowRunStepText`；需求详情顶部渲染步骤条、run 状态、当前步骤/节点、提示与按钮（running:暂停+取消；queued:取消；paused(manual):继续+取消；paused(journal_limit):压缩并继续+取消；paused(gate/wait_input/wait/interrupted):仅取消+提示；terminal 无按钮），取消用 confirmAction；步骤/按钮带 title/aria-label/aria-current；开发步骤显示 ticket done/total；操作后 `loadSelected()` 刷新。
- 验证：host 串行单元测试 2188 passed；webxui `cargo test` 223 passed；`workbench-ui-test.mjs` 17 passed。真实宿主（host 0.2.18 / agent 0.41.139 / webxui 0.3.170）临时需求 run：WebXUI 收到 `service.flow_run_progress` 并发 `flow.run.progress`（running/paused wait/cancelled），需求 `flow_run.steps` 正确显示 requirement waiting 其余 pending、取消后 requirement cancelled；`wb_requirement_run_action` 在 paused(wait) 拒绝 pause/continue、cancel 成功并写 run.error `用户在工作台取消`；临时需求已删除，当前无活跃 run/任务。
- 未覆盖：浏览器 headless DOM 冒烟未跑（步骤与按钮逻辑由模型单测 + 真实宿主 API 验证）；真实工作流在 agent 等待窗口是 paused(wait)，pause/continue 只由单测覆盖；paused(interrupted) 的 recover/retry UI 未做。

## 36. 开发票据重试复用 retry_turn（ADR-0035，票 #133）

- 实施（2026-12-27，agent 0.41.141、webxui 0.3.171；部署顺序先 agent 后 webxui）：
  - agent `retry_turn` 支持可选 `session_id`（active 或后台会话）与 `max_model_steps`；移除仅 active 限制；`retry_last_step` 透传 max steps；UI `/retry` 无参数仍重试 active、max 缺省；`manifest.json` schema/desc 同步。
  - WebXUI `dev.rs` 新增 `execution_has_prior_dispatch`（`dispatched==true` 或 `started_at_ms` 存在）与 `call_agent_turn`：首次开发票据派发走 `agent.chat {session_id,prompt,max_model_steps:64}`；已有派发历史的重试（`dispatch_ticket` / `work_item_implement`）走 `agent.retry_turn {session_id,max_model_steps:64}`，不重复追加 `/implement` 用户消息；`ticket_start.agent_call_hint` 同步实际能力与参数。
- 验证：agent `cargo test` **184 passed**；webxui `cargo test` **224 passed**。真实宿主 agent 0.41.141/webxui 0.3.171：后台临时会话 chat 后 `user_prompts=1,messages_total=2`，`retry_turn {session_id,max_model_steps:8}` 后 `user_prompts` 仍为 1、`messages_total=3`，active 会话不变；临时会话已删除。用户 pending failure Decision 保留原状。
- 事实补充：用户会话 `session-1798320430142436702` 的 transcript 统计 turn-1 `usage=1`、turn-2 `usage=64`（64 次模型调用/assistant=64/tool=77），但用户消息只有两条；64 是单回合模型请求次数，不是用户消息或项目累计，每回合从 0 计数。`max_model_steps` 后续在 #134 改为 WebXUI 可配置（默认 64，0 不限）。
- 限制：真实模型下 WebXUI 待办 retry 的完整链路由 webxui 单测覆盖，未替用户解决其 pending Decision；既有 UI DOM md 测试与 size-lint 基线失败见 ADR-0034。

## 37. 工作台 max_model_steps 配置化（ADR-0036，票 #134）

- 实施（2026-12-27，webxui 0.3.172；agent 0.41.141 不变）：新增配置 `workbench.max_model_steps`（0..=100000，默认 64，0=不限），活动配置模板与 schema、`--check-config`、README 同步；新增 `workbench_config.rs` 与活动配置路径回退（宿主插件服务未注入 `SVCD_CONFIG`，从插件安装目录 `config` 解析，同时修复运行中 refine 配置读取回落默认的问题）。
- 作用面：开发票据 chat/retry_turn 参数与 `agent_call_hint`、交互响应 chat、主启动与 `requirements::implement` 同步 pipeline 阶段 `agent.chat` 节点（Some 写入 / None 删除 `in.max_model_steps`；改配置后下次实施或重启生效）。每回合仍由 agent-core 从 0 计数，不跨用户消息/票据/项目累计。
- 验证：webxui `cargo test` 231 passed；`--check-config` 对 10/0/非法输入分别输出对应 summary/报错；真实宿主 0.3.172：默认配置下 `get_refine_config` 返回活动值 20/300000、四个阶段 chat 节点 64；配置 10→节点全 10；配置 0→节点省略 `max_model_steps`；恢复配置→节点回 64；活动配置已还原，临时文件已删除。
- 事实：用户会话 transcript turn-1 usage=1、turn-2 usage=64（user_prompts=2）；64 是单回合模型调用数，不是项目累计。
- 限制：配置改动对已注册 flow 的阶段 chat 需下次实施/重启同步；dev/重试/交互响应即时读取；未改 agent core 计数/错误文案。

## 38. 插件重启后恢复 dev-run 任务（ADR-0037，票 #135）

- 实施（2026-12-27，webxui 0.3.173；host/agent 不变）：
  - `dev.rs` 新增 `ensure_dev_run_for_run(workbench, host, run_id)`（进程内互斥 + 运行任务前缀检查；仅对非停止、paused、`pause_node=dev_wait` 的 pipeline run 用 run input 的 project/requirement/effort 调 `dev::run {interval_ms:15000,max_rounds:28800}`）与 `recover_dev_runs(workbench, host)`（`host.list_runs` 过滤 paused，逐个 ensure，返回 recovered/skipped）。
  - `mod.rs` 导出 `recover_dev_runs`；`handle_failure_decision` 在 active_run 分支重排队后调用 ensure，结果写入 `failure_action.dev_run`；`main.rs` 启动恢复线程重试 peer 就绪后调用 recover_dev_runs 并记录 `workbench dev-run recovery: ...`。
- 现场根因：插件重启把 `workbench.dev-run` 任务标为 interrupted，flow 仍暂停在 `dev_wait` 等 `development.done`；旧恢复只恢复 execution watcher，Decision retry 看到 active run 只重排队+notify，无任务可唤醒。
- 验证：webxui `cargo test` 232 passed；新增 `recover_dev_runs_restarts_only_paused_dev_wait_runs_without_duplicates`（只恢复 dev_wait、不重复、gate/终态不恢复）；`resolved_failure_retry_requeues...` 增加 dev_wait 与 `dev_run.task_id` 断言。真实宿主 webxui 0.3.173 部署后：日志恢复 `run-1798365452661-1` 的 `workbench.dev-run`（`task_id=bg-1798369009411-1,state=running`）；execution 回到 running、session running、`user_prompts` 仍为 2（不重复追加 `/implement`），flow 在 dev_wait 等待 `development.done` 属运行中预期，随后由 dev_run 派票/发信号推进。
- 限制：只恢复 webxui.workbench.pipeline 暂停在 dev_wait 的 active run；不恢复其它阶段 watcher；不自动解决 pending Decision；不修改 `development.done` 信号契约。

## 39. 票据状态颜色区分（ADR-0038，票 #136）

- 实施（2026-12-27，webxui 0.3.174）：`workbench-model.mjs` 新增 `ticketStatusTone`（todo→warning 琥珀、doing→pending 蓝、blocked→danger 红、done→done 绿）；开发 tab 列表、票据详情状态行、需求内嵌票据行统一使用；`workbench.css` 增加 `.wb-badge.warning`（两处徽标样式）。
- 验证：`workbench-ui-test.mjs` 18 passed；webxui `cargo test` 232 passed；真实宿主安装 0.3.174 后静态资产检查通过，弹窗/列表由页面刷新后目视确认；需求自身状态颜色未改。
- 限制：无自动化浏览器截图断言；只换色不改徽标形状/文案/后端状态。

## 40. 开发票据硬隔离：每票 worktree（ADR-0039，票 #137）

- 实施（2026-12-27，agent / webxui 待发版）：agent `session_new` 支持 `active=false` 可选 `workspace`（必须是项目根内已存在目录），会话实际 workspace 绑定该路径且项目归属不变。WebXUI 新增 `workbench/worktree.rs`：开发票据 `ticket_start` 自动创建/复用 `.worktrees/<key>`（默认 effort 用票号，其它 effort 用 `<effort>-<票号>`，分支 `ticket/<key>`），基线为主工作区当前分支；自动把 `.worktrees/` 写入 `.git/info/exclude`；execution 记录 `workspace/worktree_key/worktree_path/worktree_branch/base_branch`，会话创建传给 agent；非开发阶段仍用主工作区。
- 完成入口：新增 `wb_dev_ticket_finish`（worktree 有未提交改动先 `git add -A` + commit，可选 `commit_message`；校验 verification build_ok/tests_ok；带进程内锁将票据分支 `--no-ff` 合入主分支；有 remote 则 push；关闭 deck 票据并写验证 comment；主工作区提交 tracker 状态；安全清理 worktree/本地分支；再 push tracker 提交）。`wb_dev_ticket_complete` 保留为同路径薄入口，要求 worktree 已 clean、不自动提交；无 worktree 字段的旧 execution 明确报错、不回落共享模式。
- 冲突：merge 冲突会 `git merge --abort` 保持主工作区干净并保留 worktree/branch，错误提示要求 agent 在 worktree 内 `git merge <主分支>` 解冲突提交后重试；主工作区只由 workbench 锁内写。
- 清理：成功 finish/complete 自动清理；失败/中断/待 Decision 保留复用；显式取消失败 Decision、取消流程（cancelled）或删除需求时按安全规则清理（有未提交改动或未合并提交则保留并记录 `worktree_cleanup`/`cleanup_error`）；tracker `.scratch` 始终只在主工作区。
- 测试：worktree 单元测试 4 项、workbench 81 项、webxui 全量 **237 passed**、agent 全量 **185 passed**（明细见 ADR-0039 Verification）。
- 真实宿主（2026-12-27，agent 0.41.142 + webxui 0.3.175）：临时 git 项目 + 本地 bare remote，真实 API 走通 project_create → work_item_create → ticket_start → ticket_finish：worktree/分支正确创建、`.git/info/exclude` 生效、`session_state.session_workspace` 指向 worktree、未提交文件由 finish 自动提交并合入 master、worktree/分支清理、remote master 与本地 HEAD 一致、deck 票为 done；临时项目/目录/remote 已删除。过程中确认项目已有 `.gitignore` 时不会自动补 `.workbench/*` 忽略项，真实项目需保留这些既有忽略项，否则 finish 的“主工作区 clean”检查会因 `.workbench/revision.json` 脏而拒绝。
- 限制：不做 OS 级沙箱；`full_access` 按现有权限仍可更宽访问；不新增集成 flow 节点/技能（按推荐 A）；多需求 effort 的 worktree key 使用 effort 前缀避免票号冲突。

## 41. 待办历史时间与全量展开（ADR-0040，票 #138）

- 实施（2026-12-27，WebXUI 0.3.176）：`workbench-model.mjs` 新增 `formatLocalTimestamp`、`decisionTimes`、`decisionAnswerSummary`；`workbench-view.mjs` 所有待办项显示时间行（历史创建+处理、pending 创建，本地时间到秒、title 同值）；所有非 pending 项（含无 questions 审批类）改为原生 button 展开/收起，带 `aria-expanded`/`aria-controls`；展开面板统一包含 questions 只读选项、问题/原因/状态/来源/resolver/理由/置信度/时间/答案/工具/参数摘要/AI 建议/links、history 时间线、默认折叠原始 JSON；CSS 用现有 tokens。
- 验证：`workbench-ui-test.mjs` **19 passed**；webxui 全量 `cargo test` **237 passed**；部署 0.3.176 后静态资产检查通过（含时间/展开函数与样式）+ 页面刷新目视（无自动化浏览器截图测试）。
- 限制：默认折叠不持久化；时间用浏览器本地时间；不改后端 Decision 数据结构。

## 42. 票据评论时间与评论区（ADR-0041，票 #139）

- 实施（2026-12-27，deck 0.2.43 + webxui 0.3.177）：deck `Comment` 增加可选 `at_ms`（JSON `atMs`）；本地 markdown 新评论在标题下写 `<!-- deck:at_ms=<ms> -->`，解析时剥离并回填；旧评论 None；`append_comment` 增时间参数，issue_patch/close/comment_add 等自动带当前时间；hosted 评论从 API created_at 解析。`issue_get` comments 项带 atMs；WebXUI `PeerTrackerHost::issue_get` 传 `comments: 200`；`wb_work_item_get` 新增 `comment_items`（author/body/atMs）+ `comment_count`，保留 comments 数量；票据详情所有票据新增评论区（作者/本地时间/纯文本正文，旧评论显示“时间未知”，空态“暂无评论”，verified/workbench verification 完成评论高亮+“完成”徽标，区域内部滚动）。
- 验证：deck `cargo test` 82 passed；`workbench-ui-test.mjs` 20 passed；webxui 全量 `cargo test` 237 passed；真实宿主（deck 0.2.43 + webxui 0.3.177）临时项目写 workbench failure 评论并读回 `comment_items/atMs` 与兼容的 comments 数量，临时资源已清理；页面刷新目视（无自动化浏览器截图测试）。
- 限制：旧评论不回填时间；远端无 created_at 时时间未知；评论不渲染 Markdown；不改票据列表行。

## 43. 工具调用效率提示层（ADR-0042，票 #140）

- 实施（2026-12-27，agent 0.41.143 + webxui 0.3.178）：agent 默认系统提示新增工具调用效率规则（同轮独立只读/查询放同一条回复的多个 tool_calls；有 batch 时可用；确定性多步用一条 exec/本地脚本；复用已有结果；只回判断所需摘要）。WebXUI dev-ticket.md step 2 增加对应工作台提示；复合能力 wb_dev_ticket_finish 已在 #137 落地。
- 验证：agent `cargo test` 185 passed；webxui 全量 `cargo test` 237 passed；部署 agent 0.41.143 + webxui 0.3.178 后确认安装目录 dev-ticket.md 含批量/脚本提示、agent 二进制含“工具调用效率”文本。
- 限制：提示是软引导；batch 工具另票实现（#141）；不改工具权限/审批/并发语义。

## 44. 本地 batch 元工具（ADR-0043，票 #141）

- 实施（2026-12-27，agent 0.41.144）：agent-core 新增模型可见 `batch` spec（tools/batch.rs、builtin_tools 注册）；session 层拦截展开 1..=10 个子调用，合成 ToolCall 逐个走 resolve/authorize/run（只读且并发安全子调用并行，写/非并发安全与审批串行，写/非并发调用前 flush 保持顺序）；禁止嵌套 batch；子调用未知/参数错/只读拒绝/审批拒绝作为子项错误不终止回合（取消仍中止）；Skill loaded_skills 去重、tool_references union；结果 JSON {calls}，单项约 16KiB/总 64KiB 截断 + truncated 标记；不增加 max_model_steps 计数。
- 验证：核心集成测试 `cargo test --test batch_tools` 5 passed（只读并行、写逐项审批、审批拒绝不影响其他、未知/嵌套/只读拒绝、截断）；agent 全量 `cargo test` 185 passed；部署 agent 0.41.144 后确认安装目录二进制含 batch 工具说明文本；真实模型调用行为后续观察。
- 限制：batch spec 为占位、执行由 session 特殊路径展开；审批拒绝按子项失败继续；不嵌套；不改权限/审批语义；max_model_steps 仍按模型请求计数。

## 45. dev_run 残留 pending 阻塞与需求详情继续入口（ADR-0044，票 #142）

- 现象（2026-12-27 现场）：5 票全 done，但需求显示“wait 节点 dev_wait 在 signal development.done 超时前没有等到事件”，且详情页无继续入口。
- 根因：`execution_active` 把 `session_pending=true` 的 completed execution 仍算 active；票据 2/4 旧会话结束后遗留 pending_interactions（next-ticket/next-step 问题），active_count 永不归零，dev_run 空转直到 dev_wait 7200s 超时；requirement 详情页只有列表行播放图标、无详情按钮。
- 修复（WebXUI 0.3.179）：
  - `dev.rs::execution_active` 先排除 completed/failed/cancelled/interrupted；`sync_execution` 在票据 done 且 `!running` 时即使 pending 非空也标 completed 并清 `session_pending`；`done = all_done && active_count==0` 保留。
  - `workbench-model.mjs` 新增 `requirementRetryControl(requirement)`；`workbench.html` 需求详情加 `#wb-requirement-detail-retry`；`workbench-requirements.mjs` 渲染并触发 `onImplement`；`workbench.js` 复用 `implementRequirement`（`wb_requirements_implement`，有 spec/票据时从 development 续跑）。
- 验证：UI 纯函数测试 **21 passed**；新增 workbench 测试 `dev_tick_done_ignores_stale_pending_on_completed_tickets` 通过；webxui 全量 `cargo test` **238 passed**；部署 0.3.179 后对失败需求 `req-0003` 调用 `wb_requirements_implement`，新 run 从 development 续跑，dev-run 返回 done=true/all_done=true/active=0 并发出 development.done，流程通过 dev_check/gate3，现 paused 在 gate4（wait_input），需求 flow_error 清空。
- 限制：不清除无关活跃会话的 pending；完成票据的残留 pending 仅被忽略并清 session_pending；详情继续按钮复用现有 implement stop/stage 选择，不提供任意阶段恢复。

## 46. 详情返回来源与评论样式（ADR-0045，票 #143）

- 实施（2026-12-27，WebXUI 0.3.180）：`workbench-model.mjs` 新增 sameDetail/pushDetailStack/popDetailStack；`workbench.js` 增加 `state.detailStack`（打开 requirement/ticket/release 详情时压入当前详情；backFromDetail 先 pop 恢复，栈空回项目列表；切项目/无项目/删需求清栈）；详情顶部按钮文案/aria-label 改为“返回”；评论行去掉背景/卡片边框与 `.wb-comment.completion` 绿色背景，保留“完成”绿色标签与底部分隔线。
- 验证：`workbench-ui-test.mjs` **22 passed**；webxui 全量 `cargo test` **238 passed**；部署 0.3.180 后静态检查返回文案/detailStack/评论透明背景与无 completion 绿色规则，页面刷新目视（列表→需求→票据返回需求，再返回列表；评论无背景色）。
- 限制：详情来源栈只在页面内存，刷新后无来源回列表；评论完成仅标签高亮。

## 47. 子会话运行状态与图标（ADR-0046，票 #144）

- 现象：subagent 运行中显示黄色“已中断”，有时无图标；后台化/嵌套子代理不在 pending，子会话日志末尾未收尾被 `child_session_status` 判 interrupted；前端 childTone 只处理 failed/interrupted，done 无 done 类而基础圆点后段样式为透明。
- 修复（agent 0.41.145）：core registry 新增 `open_subagent_ids()`（sessions+pending 的 Subagent→session_id），Core 暴露；agent `collect_subagent_children` 用 live 打开集合覆盖子会话 `status=running`（直接/嵌套/候选），否则沿用日志末尾 done/failed/interrupted；前端 childTone 补 running/done（蓝/绿圆点）、running 文案“运行中”，头部运行数计入 visible running children；running 子会话仍不可删除。
- 验证：agent 全量 `cargo test` 186 passed；core `--test subagent` 9 passed；UI DOM 套件 subagent naming 用例（新增 running/done 图标与头部运行点断言）通过，套件后续既有 `md expected true` 失败未改变；部署 agent 0.41.145 后确认安装资产 `payload/web/agent.js` 含 `child.status === 'running'` 分支（3 处），version 0.41.145 运行中。
- 限制：done 无额外文案（已在 §118 改为“已完成”）；旧孤儿子会话仍按日志末尾；生产 live 集合覆盖 core registry 中子代理。

## 48. 复杂项目发布固定标准 spk + fat（ADR-0047，票 #145）

- 问题：复杂项目 todo 无 plugin/flow 依赖，检测 packaging=standard；发布弹框 mode 可为 fat，publish_app 对标准包也向 template.build 传 fat:true，触发 “fat bundle applies only to a composite app project”。
- 修复（WebXUI 0.3.181）：publish_app 用 bundle_fat(packaging, mode) 仅对非 standard 且 fat 的复合工程传 fat；标准 spk 忽略 fat（标准包本身完整）。工作台发布弹框 mode 固定 fat 且禁用、packaging 固定为检测结果（当前 standard）且禁用，并显示固定说明。
- 测试：bundle_fat helper 单测通过；workbench-ui-test 23 passed；webxui 全量 `cargo test` 239 passed；部署 0.3.181 后静态检查发布弹框固定选项；真实 `publish_workspace(mode=fat, packaging=standard)` 已越过 fat 校验，但随后暴露 temp 标准工程缺少 `../../sdk/rust`（cargo 找不到 svcd-plugin），另行 ADR-0048 修复。

## 49. 模板构建仓库外 Rust 工程 SDK 移植（ADR-0048，票 #146）

- 问题：复杂项目标准 spk 发布临时导出到 `.../publish-ws-.../<app>` 后，Cargo.toml 仍写 `../../sdk/rust`，临时目录无 sdk → `cargo exited 101: no matching package named svcd-plugin`；vendor 后又暴露导出示例 `ping` capability 缺 `effect`，`plugin bundle` 报 effect 必填。
- 修复（template 0.1.7 + webxui 0.3.182）：template.build 前检测 `../../sdk/rust` 解析缺失，调用模板仓 `plugin_tools::vendor_sdk` 复制 `sdk/rust` 到工程并改写 Cargo.toml 为 `sdk/rust`（仓库内项目跳过）；WebXUI `export_project_source` 的 `ping` capability 补 `"effect": "read"`。
- 验证：template 11 单测 + 4 集成通过；webxui 导出测试通过、全量 `cargo test` 239 passed；真实 `publish_workspace(mode=fat, packaging=standard, target=local)` 成功，写入 `D:\test\releases\0.1.0.json`，spk `todo-0.1.0-x86_64-pc-windows-msvc.spk`，`wb_releases_list` total=1。
- 限制：导出源码 zip 不预含 sdk/rust；仓库外直接 cargo build 需 `./build.sh`/template。

## 50. batch 超限输出 spill 与恢复标记（ADR-0049，票 #147）

- 问题：batch 原先用 clip_batch_text 对单项 16KiB/总 64KiB 硬截断，只追加 `…`，完整内容丢失，模型容易基于截断预览猜结论。
- 修复（agent 0.41.146 + webxui 0.3.183）：单项预览 8KiB、总预览 32KiB；超限项完整原文写入会话 spill 文件，子项返回 `truncated/original_chars/preview_chars/spill_path`（spill 文件自截断加 `spill_truncated`，无存储/失败加 `spill_error`）及明确恢复标记（路径、原文长度、read_file offset/limit/byte_offset/byte_limit 或 grep 回读提示、不可猜测）；顶层 `truncated`；content/error 同样处理。batch 工具描述、agent 系统提示、webxui dev-ticket.md 追加“遇到 truncated/spill_path 按标记回读 spill，不猜测省略内容”规则；agent README 同步。
- 测试：core batch_tools 6 passed（含 5×20,000 字符 spill 全量校验、无 spill 显式标记测试）；agent 插件全量 186 passed；core 全量通过（顺带补齐 builtin_registry_exposes_expected_tools 漏列 batch 的陈旧断言）；部署 agent 0.41.146 + webxui 0.3.183 后确认 agent.exe 与 dev-ticket.md 均含 truncated/spill_path 回读规则（grep 各命中 1）。
- 限制：32KiB 只计预览内容，标记额外占少量字符；spill 不可用时不能恢复全文，只明确告知。

## 51. 手动发布按钮文案改为“发布”（ADR-0050，票 #148）

- 问题：手动发布弹框右下角“确认发布”按钮在状态文字旁被挤成两行，用户要求改成“发布”。
- 修复（WebXUI 0.3.184）：`workbench.html` 的 `#wb-release-run` 文案改为“发布”；`workbench.css` 的 `.wb-btn` 增加 `white-space: nowrap`；`workbench-ui-test.mjs` 新增按钮文案断言。
- 验证：workbench-ui 24 passed；部署 webxui 0.3.184 后确认安装资产 `workbench.html` 的 `#wb-release-run` 文案为“发布”、`workbench.css` 含 `white-space: nowrap`。用户旧页面仍显示 0.3.183 之前的弹框时需刷新页面重开弹框。

## 52. 待发布记录、完成核对 flow 与 skip_review（ADR-0051，票 #149）

- 待发布记录（WebXUI 0.3.185）：`wb_releases_list`/`wb_release_prepare` 自动维护 `releases/pending.json`（最新已发布 gitHead..HEAD 的提交、已完成/未完成票、platform/mode=fat/packaging/target）；发布 tab 待发布行有“发布/重试发布”按钮，调用 `publish_workspace(pending_id, project_id)`，任务前校验 HEAD 与 tracked 工作区干净并标 publishing，失败标 failed+error，成功合并 `<version>.json` 元数据、写 attachments（result.packages/components）、删 pending、status=published；旧发布记录无 attachments 时从 result.packages/components 推导。
- 附件：发布详情列出 spk 附件，支持“下载”（`wb_release_attachment_get` 返回 blob）和“打开资源管理器”（`wb_release_attachment_reveal`，Windows explorer /select、macOS open -R、Linux xdg-open）；两者只允许该发布记录 attachments 里的路径。已发布记录、待发布详情（提交/状态/错误）均可打开详情页。
- 完成核对：主 pipeline 在 `dev_check` 后接入 complete_open/prompt/chat/watch/wait/check（无回边）；complete_check continue_dev 时通过 `wb_requirement_reopen_dev` 另起 development pipeline；主 flow 各 start_run 输入带 `skip_review`；独立 `webxui.workbench.complete` flow 与需求“完成核对”按钮保留（手动入口）。
- 项目勾选项：创建/重命名复杂项目可勾选“跳过完成核对与 code review（快速交付）”（`skip_review`，存项目登记与 `.workbench/project.json`）；为 true 时 flow 走 `complete_skip` 自动关 spec（仅票全完成）再 gate3/gate4，dev 提示不加载 code-review（`code_review_instruction` 替换第 4 步）。
- 测试：webxui 全量 243 passed（含 completion_start、completion flow fixture、pending 提交/状态/附件、skip_review dev prompt、pipeline flow 节点/边断言）；workbench-ui 24 passed。部署 webxui 0.3.185 后真实检查：0.1.0 附件返回 `todo-0.1.0-x86_64-pc-windows-msvc.spk`（存在）；req-0003 启动完成核对 flow 后由 agent 关闭 spec（审批批准），需求变 completed；随后自动出现待发布 `pending-1798379798461`（2 个提交、5 张完成票）。发布实际按钮/下载/资源管理器由单测覆盖，未再真实发布 0.1.1。

## 53. 修复需求详情页 selectedQuestionOptions 未定义（ADR-0052，票 #150）

- 问题：需求详情页渲染历史待办时 `referenceError: selectedQuestionOptions is not defined`；`workbench-view.mjs` 调用了该函数但未从 `workbench-model.mjs` 导入。
- 修复（WebXUI 0.3.186）：补 import；`workbench-ui-test.mjs` 增加 view 模块导入完整性静态断言。
- 验证：workbench-ui 25 passed；部署 webxui 0.3.186 后安装资产 workbench-view.mjs grep selectedQuestionOptions 命中 2 处（import + 调用）。

## 54. 发布详情附件操作改图标按钮（ADR-0053，票 #151）

- 问题：发布详情附件行“下载”“打开资源管理器”为文字按钮，占空间且与其他操作图标不统一。
- 修复（WebXUI 0.3.187）：`workbench-icons.mjs` 新增 `download`/`folder` 图标；`workbench-details.mjs` 附件操作改 `iconButton`（title/aria-label 保持“下载”“打开资源管理器”，功能不变）；`workbench-ui-test.mjs` 增加静态断言。
- 验证：workbench-ui 26 passed；部署 webxui 0.3.187 后安装资产确认 details 含 download 图标、icons 含 folder 图标。

## 55. 新建项目勾选项短标签与 tooltip（ADR-0054，票 #152）

- 问题：新建项目弹窗“无页面应用（跳过原型/G2）”“跳过完成核对与 code review（快速交付）”标签过长拥挤。
- 修复（WebXUI 0.3.188）：projects 新建/重命名弹窗 checkbox 支持 hint，标签改“无页面应用”“快速交付”，完整说明放 `?` tooltip（title/aria-label）；工作台创建表单同步；app.css/workbench.css 增加 `.field-hint`/`.wb-hint-tip` 样式；行为字段不变。
- 验证：workbench-ui 27 passed；部署 webxui 0.3.188 后安装资产确认 app.js 短标签“快速交付”、workbench.html 勾选项短标签+? tooltip。

## 56. 项目弹窗 placeholder 与按钮居中（ADR-0055，票 #153）

- 问题：项目名称 placeholder 写死“例如 官网首页”；底部取消/创建 `.btn` 为 inline-flex 但缺 justify-content:center，`min-width:72px` 时文字偏左。
- 修复（WebXUI 0.3.189）：projects/app.js 新建/复制项目 placeholder 改“例如 待办清单”；projects/app.css `.btn` 增加 `justify-content: center`。
- 验证：workbench-ui 28 passed；部署 webxui 0.3.189 后安装资产确认 placeholder 新示例与 `.btn` 居中。

## 57. 勾选项 tooltip 去重与分组间距（ADR-0056/0057，票 #154）

- 问题：新建项目勾选项 ? tip 里括号重复显示选项名（无页面应用/快速交付）。
- 修复（WebXUI 0.3.190）：hint/title/aria-label 改为只保留说明“跳过原型/G2”“跳过完成核对与 code review”；新建/重命名/工作台创建表单同步。
- 验证：workbench-ui 29 passed；部署 webxui 0.3.190 后静态检查安装资产确认短 hint 与分组间距样式。

## 58. 发布附件图标按钮去边框（ADR-0058，票 #155）

- 问题：发布详情附件行下载/打开资源管理器图标带边框，视觉过重像 demo。
- 修复（WebXUI 0.3.191）：附件按钮使用 `ghost` 样式（28px、透明边框与背景、muted 图标；hover 才出现浅底和正文色），附件操作组 gap 2px。
- 验证：workbench-ui 29 passed；部署 webxui 0.3.191 后安装资产确认 ghost class 2 处与透明边框/背景样式。

## 59. 发布详情提交标题与附件行布局（ADR-0059，票 #156）

- 问题：已发布详情错误显示“待发布提交”；附件行图标紧贴名称、未右对齐。
- 修复（WebXUI 0.3.192）：已发布记录 commits 标题改“发布提交”，未发布仍“待发布提交”；附件行 flex：名称占满左对齐、操作组 margin-left:auto 右对齐，行 gap 12px、图标 gap 4px。
- 验证：workbench-ui 29 passed；部署 webxui 0.3.192 后安装资产确认标题分支与附件右对齐样式。

## 60. 8facfd9 之后代码审查修复（ADR-0060，票 #157）

- 问题：flow 停止未取消失败票据的 pending Decision；无 session 的失败 Decision 对需求视图不可见；取消普通审批/提问 Decision 会清理运行中的 worktree；发布前 tracked 元数据脏改动被忽略；agent 文件规模新增超预算；ADR-0039–0059 状态未回写；`config-check-test.sh` 缺 webxui 用例。
- 修复：`stop.rs` 收集终态 execution 的 session 并取消匹配 run/session/requirement 的失败 Decision（worktree 清理仍只针对活跃 session）；`pending_failure_decisions` 无 session 时回退 links requirement/effort；`cancel_decision` 仅 `source=agent.failure` 清理；`git_tracked_dirty` 严格检查全部 tracked 文件；agent batch 实现迁到 `session/batch.rs` 并抽出统一策略结果映射，`session_rename` 迁到 `session_ops.rs`，测试拆到 `src/plugin/tests/` 子模块，`agent.js` 抽到 `agent-session-state.js`；`config-check-test.sh` 增加 webxui 用例；deck 复用 `workspace::unix_ms`；修正 `core.rs` 注释。
- 验证：agent 186 + core 全量、webxui 247、deck 82、workbench-ui 29 passed；size-lint 本轮新增违规清零；webxui `--check-config` 好/坏配置实测通过。
- 未解决次要项：配置解析骨架与勾选项提示标记仍有两处重复；agent UI DOM 全量既有 `md expected true` 失败待单票处理。

## 61. 运行中工具卡片实时回填输出（ADR-0061）

- 问题：思考过程展开工具卡片，运行中只有“输入”，输出要等 `turn_done` 重绘历史才出现。
- 修复：实时卡片按 `tool_call_id` 建映射；`tool_call_completed` 后调用 `session_state` 找到已落盘的 `role=tool` 消息，回填输出（一次短暂重试，失败由回合结束重绘兜底）；输出渲染抽到 `agent-tool-output.js`，不改 core 事件协议。
- 验证：新增 UI DOM 用例通过（运行中工具卡片出现“输出”与结果正文）；相关过程分组/子代理用例通过；agent.js 9883 行无增长。

## 62. 开发 worktree 工具、提问待办与诊断回写（ADR-0062）

- 问题：Bug #6 开发会话在 worktree 里调用 `wb_*` 被拒；诊断只在聊天里，deck 仍 doing；最新 4 选项问题未进待办（待办仍是旧的 3 选项决策）。
- 根因：宿主工具项目匹配只认项目根/直接子目录，不含 `.worktrees/` 后代；`reconcile_approvals` 只看 `status=open`，跳过开发 execution 的 `running`；`interaction_check` 不读提问前诊断正文。
- 修复：项目级宿主工具按已知项目根前缀匹配（取最长根）；对账覆盖 `open` 与 `running`；新建问题 Decision 时通过 `session_view` 读取持久化诊断并写入 question_reason，并在开发票据上追加 `workbench diagnosis:` deck 评论、提交主工作区；dev prompt 要求阻塞时调用 `wb_dev_ticket_fail` 写清 reason。
- 验证：agent-core 37 passed、agent 186 passed、webxui 248 passed（含运行中问题 4 选项 + question_reason + deck 诊断评论回归）；部署后对现存 bug #6 触发补查验证。

## 63. 宿主工具 canonical 名自动解析（ADR-0063）

- 问题：搜索模式下 batch/顶层直接写 `webxui.wb_*` canonical 名返回 unknown；实际应走 `tools_search` → `tools_call`。
- 修复：`resolve_tool_call` 直接查找失败时查询统一工具目录，命中则自动改写为 `tools_call {name, arguments}`，权限/审批/只读/工作区校验沿用 tools_call；batch 使用有效调用执行但结果保留原 `name`。
- 验证：agent-core 全量 cargo test passed；host_tool_loading 7 passed（新增搜索模式顶层/batch canonical 名两类用例）；部署后真实宿主验证。

## 64. 待办边界：收尾后的“下一张票”提问不进入待办（ADR-0062 补充）

- 问题：票据 #2 已关闭后 agent 追问“接着做 #3 还是 #4”，flow 已自动创建/调度 #3、#4；这类非当前工作的 question 不应进入待办或阻塞 dev_run。
- 修复：`interaction_check` 只同步开发票据仍处于 doing 时的提问；execution 终态或票据 done 时跳过并取消该会话遗留 pending agent.question；`sync_execution` 在票据 done 时标记 completed、清 session_pending；dev prompt 要求 finish 后直接结束，不询问下一张票。
- 验证：webxui 全量 cargo test 249 passed（新增关闭票据后提问被取消、不进入待办用例）。

## 65. 待办“跳过”状态（ADR-0064）

- 新增 Decision 状态 `skipped` 与能力 `wb_decisions_skip`；pending 决策可在待办卡片点“跳过”，从当前待办移除并在历史显示“已跳过”。
- 跳过只忽略待办，不回答/取消底层 flow 或 agent 会话，也不清理 worktree；已跳过的 agent.question 不会再被对账重新创建。
- 验证：webxui 全量 cargo test 251 passed（新增 skip 状态与不重建用例）；workbench-ui 30 passed；部署 webxui 0.3.198。

## 66. 工作台详情评论 Markdown 渲染（ADR-0065）

- 问题：bug 详情评论是原始 Markdown。根因 `commentItem` 用 `textContent`，且引用块内的标题/列表未递归解析。
- 修复：评论正文改用 `renderMarkdown` 并加 `wb-markdown` 类；quote 块递归渲染内部 Markdown；评论 body 去掉 `pre-wrap`。
- 验证：webxui 全量 cargo test 251 passed；workbench-ui 31 passed；部署 webxui 0.3.199 后安装资产确认。

## 67. 复杂项目根目录标准 spk 工程与本地发布切换（ADR-0066）

- 问题：复杂项目标准包发布走 WebXUI AOT 临时导出，忽略项目自己的 dist/前端代码，按钮事件不生效。
- 修复：项目根生成 package/、src/main.rs、build.sh/build.json/Cargo.toml/.plugin.json 等标准 spk 脚手架；build.sh 只同步已有 dist 到 package/payload/web + cargo 构建（不调用 Node）；本地标准包发布直接用工作区根 template.build→plugin bundle→store.publish，不再走 AOT 临时导出。
- 验证：webxui 全量 cargo test 253 passed；D:\test 经 template.build 产出 spk 含项目 Vite 前端 assets 与 Rust 后端；已迁移标准结构并提交。

## 68. Agent 后台任务面板标题去重（ADR-0067）

- 问题：popover 头部“后台任务”与 jobs 子列表标题“后台任务”重复。
- 修复：jobs 子列表标题改“执行作业”，保留分组；更新 ui-dom 回归断言。
- 验证：webxui 全量 cargo test 253 passed；D:\test template.build 成功且 spk 不含残留 spk；前端迁移 front/、根 src 仅 main.rs。

## 69. 标准 spk 工程前端源码迁到 front/（ADR-0066 修订，票 #165）

- 根 `src/` 只放 Rust 后端；前端源码、tests、node_modules、dist 迁到 `front/`。
- `build.sh` 优先同步 `front/dist/`；纯静态前端复制 `front/index.html` 等；清理 payload/web 根目录残留 `.spk`。
- 验证：agent 全量 `cargo test` **187 passed**（新增 `option_ids_with_dots_and_plus_are_accepted`，含 `0.2.0` 与 `changelog+comment` 选项 id）；已发布并部署 agent 0.41.152。
## 70. 复杂项目前端回到 webxui/ 根（ADR-0068，票 #167）

- 前端工程根统一为 `<workspace>/webxui/`；标准工程移除 front/ 与 Vite/Node 构建，`build.sh` 只做 Rust 构建与 `out/<name>` 产出。
- 标准本地发布在 `template.build` 前用 WebXUI QuickJS 编译 `webxui/current.json` + `webxui/components/*.svelte` 到 `package/payload/web`；`build.sh` 不再清空 payload/web。
- 生成的 Rust 后端自带 `state` 能力（插件 data 目录 `state/state.json`，load/save/delete/get/set/patch，原子写、缺失/非法回空、写失败 `persisted:false`）；页面通过 `functionCall` → `capability.invoke` 调用。
- 页面工具 `page_context/page_outline/page_apply/draft_*/page_propose` 支持 `workspace` 目标；`wb_bind_workspace/wb_editor_*` 支持可选 `workspace`；项目组件加入项目级 catalog。
- 新增内置 UiStore 组件（sessionStorage，`storageKey` + 双向绑定 `value` 到 dataModel）；不提供全局 JS API，不保存任务等业务数据。
- 验证：webxui 全量 cargo test 253 passed；`export_site workspace=D:\test` 产出 10 files/90791 bytes；临时 workspace `page_apply` CAS 生效；D:\test 已删除 front/ 并提交 2a52c1a；WebXUI 源码仓 UiStore 提交 ec3183c；部署 webxui 0.3.203。

## 71. question 选项 id 含点号/加号导致整题不渲染（ADR-0069）

- 现象：需求拆解 agent 一次输出 13 道 ```question```，工作台只有 11 道；`version`（选项 `0.2.0`/`0.1.4`/`0.1.3`）和 `page-change-record`（`changelog+comment`）被静默丢弃。
- 根因：`agent/src/interactions/question.rs` 用同一个 `valid_slug` 校验问题 id 与选项 id，只允许小写字母/数字/_/-；选项 id 含 `.`/`+` 时 `parse_question` 失败，`parse_questions` 直接忽略该围栏。
- 修复：问题 id 保持严格 slug；选项 id 放宽为 ASCII 字母/数字开头，其余允许 ASCII 字母/数字/`_`/`-`/`.`/`+`；补回归单测覆盖版本号与 `changelog+comment` 选项 id。
- 验证：agent 全量 `cargo test` **187 passed**（新增 `option_ids_with_dots_and_plus_are_accepted`，含 `0.2.0` 与 `changelog+comment` 选项 id）；已发布并部署 agent 0.41.152。

## 72. AI 原型质量、Express refine 报错与开发过度探查（ADR-0070）

- 原型质量：`prototype.md` 要求读取参考图/基线 spec；禁止把实现说明/AC 写进 UI；动态列表带示例数据；浮层默认隐藏。todo 原型需按参考图重新生成。
- refine 报错：Express parser 对象字面量只认 `:`，模型写 `key = value` 导致 3 次重试失败；改为对象字段兼容 `=`。
- 开发过度探查：`dev-ticket.md` 明确禁止逆向已安装插件 payload/二进制/source-kit，要求先用平台工具落最小实现。
- 原型重做：`wb_pipeline_start` 透传 requirement_id/effort，可从 prototype 重跑已有需求。
- 验证：WebXUI 源码 `editor-express` 11 passed；webxui 全量 `cargo test` 253 passed；重建 editor/edit-core 并同步；部署 webxui 0.3.204 后用 `wb_pipeline_start(start_stage=prototype, requirement_id, effort)` 重做 todo 原型。

## 73. UiStore 运行时适配器缺失（ADR-0071）

- 现象：新原型在编辑器预览中报 `RuntimeAdapterError: runtime 缺少 UiStore 的适配组件（implementation.web=UiStore）`。
- 根因：新增了 UiStore catalog 与 Svelte 组件，但 `src/runtime/component-loaders.ts` 没加 `UiStore` loader，也没有 `UiStoreAdapter.svelte`。
- 修复：新增 UiStoreAdapter（value 可写绑定、任意 JSON 默认 null），补 loader 映射；重新生成 editor 与运行时资产并同步插件。
- 验证：`runtime-lazy-adapters` 4 passed；插件 `precompiled_component_clients_cover_the_builtins` 通过；发布 webxui 0.3.205 后原型预览不再缺 UiStore 适配器。

## 74. refine 后续指令丢失参考图（ADR-0072）

- 现象：先传参考图报解析错，再发「如上图优化页面」自动 refine 9 轮只做微调，复刻度很低。
- 根因：refine provider 只发当前消息，不发历史；UI 发送后清空附件，后续消息未沿用上一条图片，run.attachments 为空；另 Express 提示把图片写成“只作参考”。
- 修复：`RefineChat` 记录 `lastUserAttachments()`，无新附件时沿用上一条 user 图片；`startAuto` 同步；Express prompt 强化按参考图完整复刻视觉/布局并保留绑定。
- 验证：`editor-refine-chat`/`editor-refine-auto-ui` 22 passed；重建 edit-core/editor 并同步；发布 webxui 0.3.206；后续指令无新附件时沿用上一条 user 图片，按图复刻提示已加强。

## 75. 槽位接收契约未进入 AI 指南（ADR-0073）

- 现象：refine 频繁生成 `cardCircle 的 child 槽位不接受 Row`。
- 根因：`slotAccepts` 只在命令校验时生效，`componentUsageGuide` 只打印槽名/类型不打印允许清单；`component-notes.ts` 的 Button 说明还错误要求“child 槽放一个 Row/Text/Icon 组合”，与校验直接矛盾。
- 修复：指南输出 `slotAccepts`（如 `child:child（只接受 Text/Icon/Image/Badge/Avatar/Spinner）`）；修正 Button/Approve 说明；补指南测试。
- 验证：`editor-component-guide`/`editor-express`/`editor-refine-chat` 28 passed；重建 edit-core/editor 并同步；发布 webxui 0.3.208。

## 76. 槽位约束硬提示与重试加固（ADR-0074，票 #173）

- 补充：0.3.209 已把 slotAccepts 写进指南并修正 Button/Approve 说明，但长提示仍可能被忽略；express/ops 硬约束与 refineRepair 再直接重申「受限槽位只放清单内组件，Button/Approve child 不能放 Row/Column」。
- 验证：`editor-component-guide`/`editor-express`/`editor-refine-chat` 29 passed；重建 edit-core/editor 并同步；发布 webxui 0.3.210。



## 77. 原型/G2 切换 Svelte 源码基线（ADR-0075，#178）

- 原型阶段不再写 `webxui/current.json` / prototype 工件：`prototype.md` 与 `skills/webxui` 改为用 `svelte_files_list/read/write` 直接写 `webxui/pages/*.svelte`、`svelte_component_manifest_write` 写 `component.json`，并用 `svelte_build` 做真实 Vite 构建校验。
- 流程 `workbench.pipeline.json` 移除 `proto_read`（artifact_get）与 `proto_refine`（旧 refine_check），`proto_edit_wait` 直接到 `gate2`；`wb_prototype_submit` 只检查 `webxui/pages` 并发送 `prototype.submitted`（payload 带 `pageSourceHash`），不再写 current/工件。
- 工作台原型 tab 移除页面新增/编辑/删除与 snapshot JSON 表单：`wb_prototype_pages_list` 读 `webxui/pages/*.svelte` + `wb_prototype_source_status`（draft/confirmed 由依赖闭包 hash 与 `.workbench/prototype-confirmation.json` 决定）；页面操作只保留「在 Svelte 编辑器中打开」；工具栏新增「确认 G2 源基线（构建+截图）」调用 `wb_prototype_source_confirm`；`wb_prototype_page_save/delete/confirm` 能力退役。
- 进度/门：prototype 阶段完成与 G2 以源码基线确认快照为准（headless 跳过）；`wb_stage_check(stage=prototype)` 检查 `webxui/pages/*.svelte` 存在且组件清单有效，返回 `pageSourceHash`。
- G2 决策通过钩子改调 `source_baseline::confirm`（构建→预览截图→git 快照→写确认文件）；`dev-ticket`/`spec-review`/`spec-complete`/`requirement-*` 提示词同步标准 Svelte/Tailwind/宿主 SDK 约束。
- 宿主模块 SDK 随 `svelte-kit/sdk` 复制到项目 `webxui/lib/webxui/`（`host-sdk.ts`、`http.ts`、`json.ts`、`index.ts`），页面用模块 import 调用 capability/flow/plugin action。
- 验证（本轮）：`cargo test` 全量（见提交记录）；真实宿主冒烟见票面 #178。

## 78. 插件仓 A2UI/AOT/QuickJS 清理（#179）

- 删除旧模块：`aot_packs`、`assets`、`edit`、`engine`、`export_zip`、`files`、`pages`、`refine_sessions`、`snippets`、`tables`、`ui_packs`(旧)、`workspace_publish`(旧)、`source_export`；只保留 `components`(Paths)、`preview`(仅 `/svelte/` 与 `/api`/`plugin-ui` 代理)、`publish`(标准工程发布)、`refine_config`、`svelte_*`、`standard_project`、`workbench`、`workbench_config`。
- 主入口能力清单只保留：`preview_url`、`refine`、`publish_workspace`、`svelte_files_*`、`svelte_build`、`svelte_components_list`/`svelte_component_manifest_write`、`ui_packs`/`ui_pack_install`、附件能力及工作台能力；移除 `page_*`/`draft_*`/`project_create`/`table_*`/资产/版本/旧编辑器/旧导出能力。
- 插件 UI 入口改为 `workbench.html`（工作台独立页 + 项目列表 + 新 Svelte 编辑器链接），删除旧 `index.html`/`projects/`/`preview/`/旧编辑器/旧 `components/`/`ui/`/`build/`/`vendor/`/`source-kit.json`；`sync-editor.mjs` 只同步 `svelte.html + assets`。
- 工作台 `wb_project_create` complex 不再写 `webxui/current.json`；`wb_project_resources` 从 `webxui/pages/*.svelte` 列页面；发布使用标准工程元数据。
- 验证：`cargo test` 126 passed；真实宿主冒烟：插件 UI 入口 iframe 加载工作台、simple/complex 列表、新编辑器 simple 构建预览、complex 原型 tab 列出 Svelte 页面、UI Pack 安装与构建、G2 源基线确认/截图/草稿均通过；`D:\test` 旧文件未改动。
- 补充验证：`publish_workspace` 真实 simple 标准工程发布（template.build → store.publish → releases/0.1.0.json）completed；simple 工作台发布 tab/按钮/弹框可用；内置组件旧 A2UI 注释与 `data-a2ui-id` 引用已清理（改用 `data-wx-id`）并重新同步 svelte-kit。

## 79. AI refine 截图输入（#184）

- 编辑器：`SvelteAiPanel` 增加“附带当前页面渲染截图”勾选（默认开启）；`refineWithAi` 在截图模式下先 `saveFile` → `buildPreview`，再调用 `refine({ messages, project_id, page, include_screenshot: true })`。
- 插件：`refine` 捕获 `{preview_base}/svelte/{project_id}/#/{page}`（桌面 WebView2 → Obscura），PNG 写宿主临时目录后以 `{"type":"image_url","image_url":{"path":...,"size":...}}` 注入最后一条 user 消息，由 openai 系统组件按 blob path 内联为 data URI；调用结束清理临时文件。失败返回明确错误（预览服务未启动/截图提供方不可用）。
- `svelte_page_screenshot({project_id,page?,width?,height?})` 返回 PNG dataUrl/previewUrl/bytes，供编辑器/附件/调试复用；manifest effect=read。
- 验证：`cargo test refine_screenshot_is_injected`；真实宿主 `svelte_page_screenshot` 43KB PNG；`restore-smoke.mjs` 7/7；源码 `pnpm typecheck`/`build:editor` 通过。

## 80. 带图需求启动 flow 失败（#198，ADR-0112 追加）

- 现象：在 WebXUI 工作台创建带图片附件的需求并启动流程，第一步需求拆解立即失败，页面显示“图片附件必须通过 attachment_upload 保存到内部附件目录：<hash>.png”。
- 根因：需求附件按 ADR-0028 存在工作区 `.scratch/<slug>/attachments/requirement/`，`workbench.pipeline.json` 的 `req_chat_init` / `req_chat_add` 把工作区相对路径直接传给 `agent.chat`；Agent 图片引用化后 `chat` 只接受插件 data 目录 `attachments/` 下的图片，拒绝了工作区附件路径。
- 修复：`agent.chat` 对当前会话工作区内、未落在内部附件目录的图片，先复制到插件 data 目录 `attachments/<session_id>/`（按图片内容哈希命名复用），把附件路径改为内部相对路径后再构造 `ImageInput`；原工作区附件与 WebXUI flow/附件接口不变，图片 MIME、8MiB 上限与工作区边界校验保留。
- 验证：`plugins/agent` 新增工作区图片 `chat` 回归与边界用例；修复前稳定复现原报错，修复后全量 208 passed（与 #199 合计）；`size-lint` 仍为既有 5 条违规、无新增；`git diff --check` 通过；已构建并替换安装本机 Agent 0.41.153（安装二进制与构建产物 SHA-256 一致）。真实工作台带图需求启动尚未重新点击复测，待重试确认。

## 81. agent.chat 按调用指定权限模式与模型（#199，ADR-0112 追加）

- 需求：flow 节点/后台调用方希望像输入框模式菜单一样，在 `agent.chat` 调用时直接指定 `read_only`（仅可查看）、`workspace_write`（工作区内修改）或 `full_access`（完全权限），并可直接指定 `provider`、`model`、`reasoning_effort`，不必先单独调用 `session_set_options`。
- 决策与事实：`chat` 新增可选 `mode`、`provider`、`model`、`reasoning_effort` 参数，沿用 `session_set_options` 的校验、合并与 `null` 清除语义；在回合启动前写入会话覆盖，同步审批策略并应用模型选择，当前回合立即生效，未传时保持原值，运行中的会话（含插话）拒绝修改。`mode` 是权限模式，不等于 Agent 预设“编程模式”（`coding` 仍用 `preset_activate`）。
- 验证：Agent 插件新增 3 个 `chat_options_tests` 用例，覆盖模式三值/清除/非法值/运行中拒绝/立即影响审批策略，以及模型选择/保持/清除/非法值/运行中拒绝；全量 208 passed；既有 `size-lint` 5 条违规无新增；`git diff --check` 通过；已构建并替换安装本机 Agent 0.41.153（安装二进制与构建产物 SHA-256 一致）。

## 82. Agent 项目名与 WebXUI 新项目目录重名（ADR-0121）

- 现象：Agent 默认工作区是 `D:\learn\harmess_workspace`，WebXUI 新建复杂项目工作区是 `D:\test\todo` 时，`agent.project_open` 因 basename `todo` 与 Agent 已登记项目重名而报“项目名已存在”，首次实施在 `req_open` 失败；用户误以为项目 id 重复。
- 根因：Agent 项目注册表以 basename 为全局唯一名字，默认工作区发现的项目与外部工作区同名即冲突；WebXUI 项目 id 是路径哈希，二者身份不同。
- 修复：`project_open` 对不同路径的同名目录自动登记为 `<basename>-<sha256 前 8 位>`（必要时加数字后缀），响应 `name_conflict:true`，返回 `project.name` 供 WebXUI 会话与清理使用；同路径幂等、`project_create`/`project_rename` 显式重名仍拒绝。
- 验证：Agent 项目测试覆盖同路径幂等、同名不同路径别名、`.scratch` 初始化、别名会话与显式重名拒绝；见票面 #200。
- 验证结果：`project_open_aliases_same_basename_on_different_paths` 通过；Agent 全量 209 passed；`size-lint` 既有 5 条违规无新增。

## 83. 清理流数据后需求仍显示“开发中”（#201，ADR-0122）

- 现象：首次实施失败后删除 Agent 项目并清空 flow runs，WebXUI 需求仍显示“开发中/实施中”，但 `flow_active=false`。
- 根因：无活跃 run 时退回 deck 派生，spec 存在且有未关闭票据就得到 `development`；run 记录整体缺失时没有覆盖为停止状态。
- 修复：宿主 run 列表查询成功、需求有 effort、非完成/阻塞、无活跃 run 且无任何 run 记录时，活动阶段派生状态改为 `stopped_failed`，`flow_error` 写 `status:missing` 与“流程数据不存在（可能已被清理），请重新启动流程”；`completion_check`/`pending`/`blocked`/`completed` 与宿主流表失败时的降级行为不变。
- 验证：WebXUI workbench 回归用例覆盖无 run + spec/未关闭票据 → `stopped_failed`、`flow_active=false`、重新 implement 能起新 run；见票面 #201。
- 验证结果：新增回归通过；WebXUI 串行全量 189 passed（并行全量下两个既有 `dev_run` 时序用例等待窗口超时，单独复跑与串行全量通过）。

## 84. 各阶段 prompt 去掉 Tailwind 强制要求（#202，ADR-0123）

- 现象：实施需求 prompt 仍要求 “Vite + Svelte 5 + Tailwind” 和 “spec/票必须要求标准 Svelte/Tailwind 实现”，但 ADR-0077 后的标准工程模板没有 Tailwind 依赖、Vite 插件和配置。
- 修复：清理 requirement-initial/added、prototype、dev-ticket、spec-review、spec-complete 六个 prompt 及脚手架 README/模块注释中的 Tailwind 要求，统一改为标准 Svelte 5 + 项目现有 CSS/内置组件样式；不向脚手架新增 Tailwind，不放行 A2UI/current.json 等旧架构。
- 验证：prompt/skill Tailwind 断言通过；WebXUI 串行全量 190 passed；宿主共享技能副本已同步且一致；`git diff --check` 通过。

## 85. WebXUI 待办回答后 Agent 页面延迟显示（#203，ADR-0124）

- 现象：在 WebXUI 待办回答 `agent.question` 后，Agent 聊天页看不到用户刚选的答案，直到 AI 输出结束才出现。
- 根因：`apply_decision` 用 `agent.chat(interaction_responses)` 启动回合；Agent 后端只在 `turn_done` 下发 transcript，回合开始只发 running 状态；外部提交没有 Agent 前端的乐观用户气泡。
- 修复：core 在 user 消息持久化后再发 `TurnStarted`；`pump_run` 对带交互回答的回合在 `TurnStarted` 时先推送含 user_prompts/user_attachments/user_message_times/last_user_at 的 state（前端 applySessionState 接收），再推送 running=true 的 transcript（messages），前端立即重绘并显示答案/摘要；模型输出与 `turn_done` 流程不变。
- 验证：Agent core 全量通过、Agent 插件 209 passed；新增 `tests/session-state.test.mjs` 通过；`node --check` 与 `git diff --check` 通过；完整 Edge headless UI DOM 回归本机返回空 DOM，未取得浏览器级结果。

## 86. 原型/开发 prompt 对齐编辑器可编辑子集（#204，ADR-0125）

- 现象：原型 prompt 允许自定义组件和“复杂动态按代码模式”，还说新增节点可省略 `data-wx-id`；但 PageCodec 要求 `root` 根、所有节点唯一 id、内置组件或原生 HTML，项目自定义组件 import 会退到 raw 源码模式，导致模型写的 Svelte 页在编辑器里无法可视化编辑。
- 修复：所有会写页面的 prompt 与 `skills/webxui` 改为明确要求编辑器可往返子集（root/唯一 data-wx-id、只用内置组件或原生 HTML、静态数据 `let data = $state({...})` 与受支持绑定/列表/条件，不 import 自定义组件、不写复杂表达式）；示例数据内联在 Svelte/TS 源码，不要求独立原型 JSON 数据文件，`.workbench/prototype-confirmation.json` 仅是 G2 内部基线。
- 验证：prompt 回归断言通过（root/唯一锚点/内置组件/禁止自定义组件 import/不生成独立 JSON 数据文件）；WebXUI 串行全量 190 passed；`git diff --check` 通过。

## 87. question 每题支持自由填写（ADR-0126）

- 现状：Agent question 卡片与 WebXUI 待办逐题卡片只提供选项；交互协议/Decision 解析都要求至少选择一个选项，用户不能只写自己的想法。
- 修复：交互响应新增可选 `freeText`（最多 4000 字符，可与选项并存）；Agent question 每张卡片增加可选输入框并支持只填写文字提交/草稿持久化/摘要回显；WebXUI 每张题目卡片增加输入框，答案在 `answers[]` 保留 `free_text`，单选约束保留，`wb_agent_apply_decision` 与 transcript 同步都传递 `freeText`，历史记录显示已填文字。旧仅选项数据保持兼容。
- 验证：Agent 全量 212 passed；WebXUI 串行全量 194 passed；`workbench-ui-test.mjs` 33 passed；新增 `interaction-store.test.mjs` 通过；Agent `ui-dom.test.mjs` 仍受本机 Edge `--dump-dom` 空 DOM 限制，但已用安装后的资产做 Edge CDP 真实 DOM 冒烟（Agent 只填文字可发送/回显，WebXUI 两题只填文字进度 2/2 并提交 `freeText`）；`size-lint` 仍只有既有 5 条，`git diff --check` 通过；已部署 Agent 0.41.153、WebXUI 0.3.211，安装二进制 SHA-256 与构建产物一致。详见 ADR-0126 与 #205。

## 88. 原型参考图直达 Agent 与改动文件卡片修正（ADR-0127）

- 现象：原型页 `home.svelte` 已通过 `svelte_file_write` 写入并构建成功，但 Agent“改动文件 12 个”卡片只列已删除的 `imgprobe*.ps1`，用户以为没有 HTML；同时原型会话没有收到需求参考图，模型用 PowerShell/System.Drawing 写 PS1 探针逐像素测量。
- 根因：原型 flow 的 `proto_chat` 没有 attachments（需求 chat 有）；Agent 工具目录没有 `read_image`；produced-files 只扫描顶层 `write_file/edit_file`，不会展开 `tools_call`/`batch` 宿主调用，也不判断文件是否仍存在。
- 修复：流水线增加 `proto_attachments`（`wb_requirement_mode`）并把 attachments 传给 `proto_chat`；原型 prompt 明确不要写 PS1 像素探针，参考图随消息提供直接查看；produced-files 展开宿主调用、识别 WebXUI `svelte_file_write` 映射页面/组件路径；新增只读 `file_exists` 过滤已删除文件。同步更新 `skills/webxui` 源与宿主副本。
- 验证：见 ADR-0127 与票面 #206；真实生成页由 WebXUI 仓 ADR-0017/0018 一并修复编辑器可解析问题。
- 验证结果：Agent **213 passed**；WebXUI 插件 **194 passed**；Agent 新增 `produced-files.test.mjs` 通过；WebXUI 源码 **1418 passed**、typecheck 与 `build:editor` 通过；真实 `home.svelte` 在 PageCodec 中解析 34 个组件、往返一致并可通过 Svelte 编译；`size-lint` 无新增违规；已安装 Agent 0.41.153 / WebXUI 0.3.211 并同步宿主技能。完整 `D:\test\webxui\pages\home.svelte` 原本因 PageCodec 语言子集与生成写法不一致无法打开，现已按编辑器新链路验证可解析。

## 89. 自动待发布记录在开发完成前不出现（ADR-0128）

- 现象：原型阶段发布 tab 显示“0 个版本 · 1 条待发布”，待发布行是 `5935c67 · 14 个提交`，这些提交全是初始化、需求创建和 Decision 等 `chore:` 记录。
- 根因：`ensure_pending_record` 只按最近发布 `gitHead` 与当前 HEAD 的差值生成 pending，没有检查 G3/开发完成；`wb_releases_list` 与 `wb_release_prepare` 都会无条件调用它。
- 修复：自动待发布要求 `wb_progress_get.gates.G3` 成立；开发未完成时返回无 pending，保留 `publishing` 记录；手动发布入口和已发布记录行为不变。
- 验证：见 ADR-0128 与票面 #207。
- 验证结果：新增回归通过（原型提交 + 旧 `pending.json` 被隐藏，补齐 G3 后重新出现；手动 `wb_release_prepare` 仍返回 workspace）；既有待发布与 dirty tracked 校验通过；WebXUI 串行全量 195 passed、`workbench-ui-test.mjs` 33 passed；已替换安装 WebXUI 0.3.211。详见 ADR-0128 与 #207。

## 90. 工作台异步操作统一忙碌态与删除确认（ADR-0129）

- 现象：待办提交/跳过、流程继续/暂停/取消、确认原型页、删除等操作点击后按钮仍可点，快速连点会串行排队并重复调用能力；页面没有请求等待条。删除原型页只在“已确认”时弹确认，未确认页面直接删除；附件“移除”也没有确认。
- 根因：`workbench.js::run()` 只是 `runChain` 串行队列，没有前台互斥与统一忙碌状态；各操作入口只靠零散的局部禁用；删除确认分散在不同函数里。
- 修复：新增 `workbench-operation.mjs::createOperationRunner()`，前台操作互斥、自动刷新后台串行；忙碌时显示页面/弹框不确定进度条、设置 `aria-busy`、`aria-disabled` 并拦截操作按钮点击（确认弹框除外）；删除原型页无论确认状态均先确认，移除已保存/待上传附件先确认，原有删除需求、取消流程、升级确认保留。
- 验证：见 ADR-0129 与票面 #208。
- 验证结果：操作 runner 4 个用例、页面/样式/删除确认静态回归通过，`workbench-ui-test.mjs` 39 passed；WebXUI Rust 全量 195 passed；真实工作台资产 + 内存桩宿主的 Edge/CDP 冒烟通过（待办跳过/确认原型等待条与连续点击不重复请求、未确认页面删除先确认且只删一次、附件移除先确认并在保存时调用删除、弹框内等待条可见）；构建并替换安装 WebXUI 0.3.211，安装资产与源码一致。

## 91. 开发失败待办把失败原因当标题（ADR-0130）

- 现象：开发阶段的失败恢复待办（`dec-d727779304f9`）标题是一整段 Agent 失败回复，用户看到的真实提问标题“主工作区 releases/pending.json 未提交导致 finish 被拦，如何处理？”没有出现在待办标题里。
- 根因：`dev::ticket_fail` 把完整 reason 拼进 `Decision.question`；`wb_dev_ticket_fail` 把 execution 标成 failed 后，`agent::interaction_check` 因 execution 终态跳过 question 围栏，真实提问只剩 Agent session 的 `pending_questions`；待办只剩标题为长文的 `agent.failure` Decision。
- 修复：`ticket_fail` 的 `question` 改为短标题、完整原因留在 `question_reason`；失败/中断 execution 有单条 pending Agent question 且存在 pending `agent.failure` Decision 时，只把失败恢复 Decision 的标题更新为 Agent question title，不新增第二条待办、不改变 retry/ai/back/cancel 恢复选项；前端待处理/历史标题用标题 helper，待处理失败卡片折叠展示失败原因。
- 验证：见 ADR-0130 与票面 #209。
- 验证结果：新增 Rust 用例覆盖失败 Decision 短标题/原因保留、失败 execution 单条 Agent 问题标题回填且不产生重复待办、多条问题保留兜底标题；WebXUI 全量 **197 passed**；前端 `workbench-ui-test.mjs` **41 passed**；Edge/CDP 实页冒烟确认标题、折叠原因与恢复选项；真实项目 `dec-d727779304f9` 的 `question` 已从 2010 字长文更新为 48 字 Agent 提问标题，`question_reason` 保留 1994 字，并生成提交 `4d3b182`。详见 ADR-0130 与 #209。

## 92. 工作台自写主区/失败恢复与 Agent 提问分层（ADR-0131）

- 现象：`releases/pending.json` 被工作台读接口自动写入且受 Git 跟踪，未提交时导致 `wb_dev_ticket_finish` 报主工作区未提交；失败恢复选择后票据 requeue 的 deck issue 改动也未立即提交。用户选待办第三项后 Agent 没有按意图执行，实际 Decision 记录的是 `ai`，失败恢复标题借用了 Agent 提问标题但选项仍是工作台恢复选项；Agent 自己的待回答 question 仍未写回。
- 根因：`wb_releases_list` / `wb_release_prepare` 调用 `ensure_pending_record` 写 tracked 文件；`handle_failure_decision` requeue 后不 commit；ADR-0130 的标题借用把两个决策面混在一张卡片里；dev-ticket prompt 允许同一回合先 `wb_dev_ticket_fail` 再输出 question 围栏。
- 修复：`releases/pending.json` 加入新项目 `.gitignore`，旧项目首次 ensure 时补忽略、`git rm --cached`（保留文件）并提交取消跟踪；失败恢复 requeue 后立即提交票据状态；撤销失败 Decision 标题/选项混合，恢复为短标题和 retry/ai/back/cancel，Agent 提问在 execution 恢复 running 后使用自己的 title/options 独立进入待办；开发提示词要求需要用户选择时先提问，不要先 fail 再提问，fail 后不再输出 question。
- 验证：见 ADR-0131 与票面 #210。
- 验证结果：Rust 全量 **198 passed**（新增旧 pending 迁移、失败标题不借用、requeue 提交、prompt 分流断言）；前端 **41 passed**；Edge/CDP 实页冒烟 0 failures；构建替换安装 WebXUI 0.3.211（PID 30264）。真实项目 `dec-cd325da808b5` 已回答 `discard-main` 后 Agent 继续，票据 1–6 完成、票据 7 启动；旧项目 pending 忽略迁移在下次工作台加载调用 `wb_releases_list` 时执行，已由临时仓库测试覆盖。

## 93. `svelte_build` 构建票据 worktree（ADR-0132）

- 现象：开发 Agent 在 `D:\test\.worktrees\todo-req-0001-7` 改代码，调用 `webxui.svelte_build({project_id})` 返回 `ok`，但该能力实际构建主工作区 `D:\test\webxui`，不含 worktree 改动；Agent 只能额外在 worktree 里跑 vite build，并通过临时 junction 复用主区 `node_modules`。
- 根因：`svelte_build` schema 只有 `project_id`，实现固定用项目主 workspace；而开发提示词要求 worktree 内工作却又用主区 `svelte_build` 验证。
- 修复：`svelte_build` 增加可选 `workspace`（必须是已登记项目根内绝对路径，含 `.worktrees`）；组件校验、builtin 安装、pnpm install/build、dist 校验全部用该 workspace，返回 `workspace/scope`；worktree 构建 `preview_path=null` 并注明预览只服务主区。开发提示词改为传 worktree 的 `workspace` 并核对返回。
- 验证：见 ADR-0132 与票面。
- 验证结果：WebXUI 全量 **200 passed**；前端 **41 passed**；新增 workspace 选择/拒绝、空 worktree 不回退集成测试和 prompt 断言通过；构建替换安装 WebXUI 0.3.211（PID 15936），安装 binary 与构建产物一致。未在已安装宿主上重新调用真实票据 worktree 完整 pnpm/Vite 构建。

## 94. 手动发布触发“没有可导出的页面”（ADR-0133）

- 现象：工作台手动发布后台任务报“工作区发布检查未通过：项目没有可导出的页面：请先新建页面”，但项目有 `webxui/pages/home.svelte`。
- 根因：手动发布 `#wb-release-run` 的 `publish_workspace` 请求没有传 `project_id`；服务端只在有匹配 `project_id` 时走标准 Svelte 发布。没有 id 时落入旧 `workspace_publish` 装配，它从 `webxui/current.json` 的 `pages`（空数组）判断导出页面。
- 修复：前端手动发布补 `project_id: state.releasePrepare.project_id || state.selected`；服务端在未提供 id 时按 workspace 反查已登记 complex 项目并走现有标准发布分支，显式 id 不匹配、未登记工作区和 simple 项目仍保留旧兼容路径。
- 不修边界：不往 `current.json` 补假页面；标准工程的页面源仍是 `webxui/pages/*.svelte`。
- 验证：见 ADR-0133 与票面。
- 验证结果：Rust 全量 **201 passed**；前端 **42 passed**；构建替换安装 WebXUI 0.3.211（PID 33472），安装前端请求已带 `project_id`；真实 `D:\test` 不带 id 调用标准分支路由验证，任务因旧 `composite` 被标准分支拒绝，未再报“没有可导出的页面”。本轮未正式发布。

## 95. 开发阶段原型仍显示“待确认”（ADR-0134）

- 现象：项目已进入开发、G2 已确认，原型 tab 仍显示页面“待确认”。
- 根因：`renderPrototypePages` / 工作台 meta 直接按 `wb_prototype_pages_list` 的 `page.confirmed` 显示；开发改动源码后 hash 与 G2 快照不同，`source_baseline` 返回 `draft/confirmed=false`，但那是源码快照语义，不是流程阶段。
- 修复：新增 `prototypeReviewClosed(requirements, g2Confirmed)`；当 `gates.G2=true` 且没有需求处于 `prototype` 或 `g2` 时，原型页统一显示已确认、隐藏逐页提交/确认动作，meta 显示“G2 已通过”；开发阶段编辑/删除保持可用。后端源码 draft 语义不变。
- 验证：见 ADR-0134 与票面。
- 验证结果：前端 **44 passed**；全量 Rust **201 passed**；构建替换安装 WebXUI 0.3.211（PID 31948）。Edge/CDP 加载真实 `D:\test` 原型页，meta 显示“共 1 页 · 已确认 1 · G2 已通过”，徽标已确认，仅保留打开编辑器/编辑/删除按钮，无提交/确认按钮。

## 96. 开发完成不生成待发布记录与按提交构建（ADR-0135）

- 现象：7 张实施票全部 done，真实项目 `D:\test` 仍没有可用待发布记录；用户要求待发布只记录当前完成的 commit，发布时按它下载原码编译打包。
- 根因一：`wb_progress_get` 只统计 `project.slug` effort 的票，多需求项目实际票在 `todo-req-0001`；因此 `tickets.total=0`、G3=false，`ensure_pending_record` 拒绝生成。`wb_tickets_list` 遍历所有 effort，显示 7 张 done，两处口径不一致。
- 根因二：pending 仅由 `wb_releases_list`/`wb_release_prepare` 懒生成，开发完成没有主动刷新。
- 根因三：待发布发布虽校验 HEAD/tracked 干净，却直接在当前工作区 `publish_app`；没有按 pending `headCommit` 检出源码，untracked/未提交文件可能进入构建。
- 修复：进度统计所有 effort 下票据；最后一张票完成和 dev-run `done=true` 时主动 `ensure_pending_record`；工作台切到发布 tab 后台刷新；待发布发布用临时 `git worktree add --detach` 检出 `headCommit` 作为标准发布 `projectDir`，构建后清理；`gitHead/sourceRevision` 记录该 commit；去掉 pending 发布的 tracked 脏检查（HEAD 仍须匹配），手动发布仍构建当前工作区。
- 验证：见 ADR-0135 与票面。
- 验证结果：全量 Rust **204 passed**；前端 **45 passed**；构建替换安装 WebXUI 0.3.211（PID 29944）。真实 `D:\test` 进度显示 7/7 done、G3=true；点击发布 tab 显示 `95d9d4d · 60 个提交` 的待发布；真实待发布发布完成，生成已签名 `todo-0.1.0-x86_64-pc-windows-msvc.spk`（808448 字节），release `0.1.0` 的 `gitHead/sourceRevision/headCommit` 都是 `95d9d4d…`，构建期间临时 detached worktree 同 commit，完成后 pending 与临时目录清理。生成 pending 时触发的 #210 迁移提交同时带入了原先未提交的 spec 关闭状态。

## 97. Agent 中 Deck Tracker 位置指向票据 worktree（ADR-0136）

- 现象：Agent 的 Deck 设置页 Tracker 位置显示 `\\?\D:\test\.worktrees\todo-req-0001-7`，而不是项目根 `D:\test`。
- 根因：Agent 将开发会话的 worktree 作为扩展上下文和宿主工具 `workspace` 传给 Deck；Deck 面板和后端直接把该路径当作 tracker 工作区，和 ADR-0039“`.scratch` 只在主工作区”冲突。真实以该路径调 `deck.snapshot` 返回 worktree 路径且 efforts=0。
- 修复：Deck 后端 `Workspace::open` 将 `<project>/.worktrees/<key>`（父目录含 `.git`）归并到主项目根，已清理路径也按词法归并；面板新增 `trackerWorkspaceForSession`，去掉 Windows verbatim 前缀并将 worktree 归并到项目根，用于偏好键、当前位置、目录选择和旧偏好迁移；文案改为“当前项目工作区”。Agent/WebXUI 的代码会话仍绑定 worktree。
- 验证：见 ADR-0136 与票面。
- 验证结果：Deck Rust **84 passed** + 集成 **4 passed**；Node model/markdown passed；现有 UI DOM harness 因本机 Edge `--dump-dom` 无 stdout 未能执行（未记为通过）。构建替换安装 Deck 0.2.45（PID 37904）；真实 `deck.snapshot` 以 worktree 路径返回 `D:/test`、`.scratch`、1 个 effort；真实 Deck 面板以 worktree 初始化后加载 9 行（2 容器 + 7 票），设置页显示 `当前位置：D:\test`，无 `.worktrees`。

## 98. 需求级原型页面与最后一面自动 G2（ADR-0137）

- 语义：原型就是一个页面；一个需求可对应多个原型页面。原型确认不是独立功能，需求下最后一个页面确认后自动成为该需求的 G2。
- 现状：页面无需求归属，页面列表只按项目；项目级确认快照覆盖全部页面；逐页确认实际写整项目快照；仍有独立提交原型能力和 `gate2` 人工 Decision。
- 修复方向：新增页面需求归属元数据与按需求保存的确认快照；逐页确认写入页面 hash/截图，最后一面确认自动写需求 G2 并发 `prototype.confirmed`；删除 `wb_prototype_submit`/`wb_prototype_source_confirm`、UI 提交原型按钮和 `gate2` 人工节点；需求状态使用需求级 `prototype_confirmed`；旧单需求项目自动迁移，多需求旧项目不猜测历史归属。
- 验证：实现后回写。
- 验证结果：全量 Rust **208 passed**；前端 **44 passed**；构建替换安装 WebXUI 0.3.211（PID 33800）。安装 manifest 不含独立提交/整项目确认能力，安装 flow 不含 `gate2` 且等待 `prototype.confirmed`，二进制哈希一致。真实 `D:\test` 迁移生成页面归属与 `prototype-confirmations/req-0001.json`，需求 `prototype_confirmed=true`，原页面源 draft 不回退 G2；原型 tab 显示“共 1 个原型 · 已确认 1 · G2 已确认”，有需求选择器、无独立提交按钮；迁移提交同时带入当时未跟踪的 `.webxui/project.json` 与 `releases/0.1.0.json`。真实宿主临时两页项目验证：第一页确认 `g2_confirmed=false`，第二页确认 `g2_confirmed=true`/`g2_created=true` 并生成需求级快照；项目已清理。flow 自动推进由 flow 图/FakeHost 信号测试覆盖，未启动真实完整 flow。

## 99. 百度复刻原型只读警告与源码模式真实预览（ADR-0138、WebXUI ADR-0019）

- 现象：`D:\bd` 的 `home`、`search` 两个原型在编辑器中都只剩只读警告，预览 tab 也显示同一警告，用户认为两个原型无法显示；真实 `/svelte/proj-9aa71b222992/#/home`、`#/search` 实际构建成功且浏览器完整渲染。
- 根因：两页是合法 Svelte，但使用函数事件、模板 `{item}` 与页面级副作用，不在 PageCodec 安全子集；编辑器把解析失败页渲染成警告占位 PageDoc，编辑态和预览态共用同一占位画布。原型 prompt 又明确写着“标准 Svelte 事件（onclick/oninput 等）”，与“保持 PageCodec 可编辑”冲突。
- 修复方向：WebXUI 编辑器把 `rawSource` 页面显示为真实构建预览 iframe（保存/构建/刷新/独立打开），不再用警告占位充当画布；保留源码编辑能力和 PageCodec 边界。原型 prompt、共享技能和前端参考明确 `createPageAction` 事件、文字限制与“源码模式”例外；不新增 PageCodec 硬门禁。
- 修复结果：WebXUI 编辑器新增 `SourcePagePreview.svelte` 与源码模式/预览控制器，真实 iframe 使用 `/svelte/<projectId>/#/<page>`、宿主对齐 `host` 参数；编辑态显示 PageCodec 原因与“不可视化编辑”说明，预览态共用真实页面。`构建并刷新` 先保存再调用 `svelte_build`，成功后重载；`刷新预览` 只重载最近构建；预览服务缺失显示说明。raw 占位提示改为“已进入源码模式”，标题改为 `[源码] <page>`，保留原始源码编辑/写回和拒绝可视化写回。
- 提示词修复：`prototype.md`、`skills/webxui/SKILL.md`、`skills/webxui/reference/frontend.md` 不再鼓励“标准事件 onclick/oninput”，明确可编辑时事件必须 `createPageAction`、模板文字只能静态或单一数据路径且不能裸 `{item}`、高级交互可走源码模式但必须构建成功并说明不可视化编辑；共享技能中过时的原型确认说明与“可省略 data-wx-id”也一并纠正。
- 验证：WebXUI 源码单测 7 项（4 纯函数 + 3 组件）、冒烟通过；全量前端 **190 文件 / 1425 passed**、typecheck、`build:editor` 通过；编辑器同步进插件并构建替换安装 WebXUI 0.3.211（PID 48464），插件全量 Rust **208 passed**，prompt 回归通过；Agent `size-lint` 无新增违规（仍为既有 5 条）。真实 `D:\bd` 两页在编辑态/预览态均显示真实内容；真实点击“构建并刷新”更新了 `D:\bd\webxui\dist\index.html` 并重载，项目源码无改动、两页仍为 draft/未确认。QuickJS 因只是 JS 引擎、不提供 Svelte 编译/DOM/PageDoc 双向映射，未采用。

## 100. AST 可视孤岛与 Shadow DOM 画布（WebXUI ADR-0020、ADR-0139）

- 用户判定 iframe 画布太卡不可行，否决“编译后转 PageDoc”和 SSR 静态快照作为完整方案，选择 AST 可视孤岛 + Shadow DOM 编译态运行时：在现有画布位置挂载真实编译页面，点选 `data-wx-id` 后映射回 Svelte AST，只改静态属性/文本的源码片段。
- 现状：编辑器源码页由 `SourcePagePreview.svelte` 用 iframe 展示；`svelte_build` 只构建主应用，不产出可单独挂载的页面组件 bundle。
- 原型验证：`D:\bd` 在 `dist` 生成临时 Vite library 入口（导入 `lib/pages` 和 `app.css`，导出 `mountPage`）后产出 `island.js` 90,742 字节 / `island.css` 23,255 字节、无外部 import；Shadow DOM 挂载 `home` 有 94 个 `data-wx-id` 节点，按钮样式正确、无 console 错误。已知 `100vh` 仍取编辑器视口（host 600px、root 800px）、全局 CSS 需做 `:root/body` 到 `:host` 的最小适配、`window.location` 等共享编辑器窗口。
- 修复结果：`svelte_build` 增加可选 `island` 参数，在主应用构建后生成并执行临时 Vite library 构建（入口导入 `lib/pages` 与 `app.css`，导出 `mountPage`），返回自包含 `island.js|css` 文本并落盘 `dist/islands/`；默认调用不产生 island 字段。编辑器源码页画布改为 `SourcePagePreview` + `ShadowIslandMount`，经 Blob URL 动态 import 后在 Shadow DOM 挂载页面组件、卸载旧实例，并在注入 CSS 前把 `:root`/顶层 `html,body` 映射为 `:host`；不再使用 iframe。
- AST 与 UI：浏览器端 `svelte/compiler` 解析识别带静态 `data-wx-id` 的原生元素/组件岛屿，画布点选/高亮与右侧 `AstIslandPanel` 互通；只编辑静态引号属性和单个纯静态文本，按目标源码 span 最小替换并重新解析校验，动态表达式、事件、指令、布尔/spread 属性保持只读。结构调整、增删、拖拽与任意表达式编辑不在第一版。
- 验证：WebXUI 源码全量 **192 文件 / 1438 passed**、typecheck、`build:editor` 通过；浏览器冒烟覆盖 Shadow DOM 挂载、点选、class/文本写回、预览态放行、构建重挂载与页面切换；插件全量 Rust **210 passed**、工作台前端 **44 passed**；真实 `svelte_build` 默认/`island:true` 均通过。最终安装 WebXUI 0.3.211（PID 43060），安装 editor bundle `svelte-S_LsBldz.js` 与构建产物哈希一致，宿主共享技能已同步。
- 真实 `D:\bd`：`home` ShadowRoot 有 94 个 `data-wx-id` 节点、`search` 有 121 个，均无 iframe；真实点击 `home-footer-copy` 后修改文本并写回，再改回原始文本，`home.svelte` 恢复原始字节且工作区干净；`search` 的 `s-submit` 可选并显示静态 class。已知限制：`100vh`/`viewport` 单位、`position:fixed`、`window.location`/localStorage 等与编辑器共享，island 入口不包含 app shell/router，第一版不做结构编辑和自定义 Vite 别名/插件。

## 101. PageDoc 常见 Svelte 语法扩展与提示词清理（WebXUI ADR-0021、ADR-0140）

- 需求：只支持 Svelte 5 常见语法，停止把 AST 孤岛作为“任意源码可视化”主路线。WebXUI 在官方 `svelte/compiler.parse` 之上新增 `PageSyntax` 扩展层；经典 PageDoc 页面继续走原 `PageRenderer` 快速路径，不在界面交互时解析或构建 island。
- 实现：`src/page-codec/parse-syntax.ts` 投影元素/组件、静态/动态属性、函数事件、`bind:`/`class:`/`style:`、spread、`{#if}`/`{#each}`（含 index/key/else）、`{#key}`、`{#snippet}`/`{@render}`、`{#await}`、`{@html}`、`{@const}`；脚本、模块脚本、样式和 RawNode 原样保留。`patch-syntax.ts` 只替换目标属性/文本/表达式源码区间，写回前重新投影并调用官方 `compile` 校验。编辑器经典解析失败但语法可投影时以 `rawSource` + `rawSyntax` 载入扩展 PageDoc，使用 Shadow DOM island 画布、右侧 `SyntaxPagePanel`；手动改 rawSource 后旧投影不显示，避免覆盖新源码。旧 `AstIslandPanel`/`ast-islands`/`ast-island-editor`/`ast-island-events` 及专用测试删除。
- 提示词：`prototype.md`、各阶段 prompt、`skills/webxui` 改述 PageDoc 扩展模式的能力与边界（字段/文本/表达式可编辑；脚本正文、RAW 节点与结构增删/拖拽走源码）；删除提示词和技能中的 A2UI/AOT/QuickJS/functionCall/UiStore/current.json/Express 等旧技术栈强调，prompt 回归测试加入对应禁止词断言。
- 验证：WebXUI 全量前端 **192 文件 / 1442 passed**（含 34 项定向测试）、typecheck、`build:editor`、浏览器冒烟通过；最终 editor bundle `svelte-i59kmcSH.js` / `svelte-CI4yXXi4.css` 已同步进插件、打包安装 0.3.211（PID 53252），安装资产与构建产物哈希一致；插件 Rust 全量 **210 passed**、工作台前端 **44 passed**；宿主三份技能文件已同步且哈希一致。真实 `D:\bd`：`home`/`search` 进入扩展模式，Shadow DOM 分别 94/121 个带锚点节点、无 iframe；点击 `home-footer-copy` 修改文本写回并恢复原始字节，`search` 点击 `s-submit` 可选并显示 class；`D:\bd` 工作区保持干净，两页仍 draft/未确认。已知边界：扩展模式只支持字段级编辑与结构查看，不做节点增删/拖拽/移动；island/app shell/viewport 边界沿用 §100。

## 102. 扩展模式节点上移/下移/删除与 pnpm 工具解析（WebXUI ADR-0023、插件 ADR-0142）

- 问题一：编辑器源码/扩展模式首次打开页面时红色提示 `'pnpm' is not recognized...`。真实宿主调用 `webxui.svelte_build({project_id,island:true})` 复现 `ok:false, stage:"build"`；本机 pnpm 在 `D:\soft\npm\pnpm.cmd`、node 在 `D:\soft\nodejs\node.exe`，`NPM_HOME=D:\soft\npm` 存在于用户环境，但插件服务进程 PATH 未包含它。修复：`run_pnpm` 从 PATH、`NPM_HOME`/`PNPM_HOME`/`NPM_CONFIG_PREFIX`/`NODE_HOME`/`NVM_SYMLINK`、标准 npm/pnpm/node 目录以及 node/npm 同级目录收集工具目录，前置到子进程 PATH，并在 PATHEXT 缺少 `.CMD` 时补齐；主应用与 island 构建统一生效，不硬编码具体盘符。
- 问题二：扩展模式只能改字段，不能移动/删除。修复：新增 `syntax-structure.ts`，支持同组兄弟节点上移/下移（跳过纯空白文本和注释，不跨 `if` 分支/`each` body 等作用域）与删除（整行空白时删除整行）；根节点禁止移动/删除；写回重新投影并调用官方 `compile` 校验，失败拒绝。`SyntaxPagePanel` 增加上移/下移/删除按钮，删除后清空选中，锚点节点移动后保持选中。
- 同步：WebXUI ADR-0023/ADR-0021/README；插件原型提示词、`skills/webxui`、README 与 ADR-0140/0142；提示词测试增加「同级上移/下移/删除」断言。
- 验证：WebXUI 全量前端 **193 文件 / 1447 passed**、typecheck、`build:editor`、浏览器冒烟通过；插件 webxui Rust 全量 **210 passed**；真实宿主 `svelte_build({island:true})` 返回 `ok:true`（island JS 86,456 / CSS 23,253 字符）；最终安装 0.3.211（PID 14640，bundle `svelte-EfRjsYmq.js` / CSS `svelte-BI-KSO5t.css`）；真实 `D:\bd` 的 `home`/`search` 能挂载，`home-footer-copy` 上移后下移恢复原始字节，删除按钮可用且 `D:\bd` 工作区干净；宿主共享技能已同步。已知边界：扩展模式只做同级移动/删除，不提供节点插入、复制、拖拽、跨父级/跨分支移动；完整 PageDoc 拖拽/调色板插入需使用经典 PageDoc 子集。

## 103. 扩展模式只读预览与 AI Refine 源码编辑（WebXUI ADR-0024、插件 ADR-0143）

- 问题：ADR-0023 的节点上移/下移/删除与字段面板仍无法达到经典 PageDoc 的可用编辑体验，用户要求“这个编辑没啥用，干脆只能预览算了，ai refine 要能编辑”，并去掉多余说明/不可用按钮；同时 AI Refine 的扩展页链路此前发送的是 `writeSveltePage` 占位组件页，真实 `rawSource` 根本没有进入模型。
- 修改：WebXUI 删除 `SyntaxPagePanel`、字段/选择事件、`syntax-structure.ts` 及对应样式/测试；`ShadowIslandMount` 改为纯挂载不拦截点击；`PropsPanel` 不再挂载语法面板；`PageInspector` 扩展页源码框只读；`SourcePagePreview` 只保留按状态禁用的“构建并刷新 / 刷新画布 / 独立打开”，源码变化防抖保存并重建 island。AI Refine 的扩展页 provider 发送真实 `rawSource`，接受完整源码或 SEARCH/REPLACE，经 `validateSyntaxSource`（重投影 + 官方 `compile`）生成新 `rawSource`/`rawSyntax` 整页替换；`diffSnapshots` 产出 `$source` 差异；扩展页专用 system prompt 保留完整 Svelte 语法、不套经典 PageDoc 子集；写回前对齐原文件换行，行尾差异不算修改。App 对源码页使用整页范围。
- 提示词与文档：插件 `prototype.md`、`skills/webxui/{SKILL,REFERENCE,reference/frontend}.md`、插件 README 改为“只读预览 + AI Refine/源码工具”，删除“页面语法节点”“同级上移/下移/删除”宣传；`prompt_tests.rs` 改断言 `只读预览`/`AI Refine` 存在且旧短语不存在；新增插件 ADR-0143、WebXUI ADR-0024，并给 ADR-0140/0142、ADR-0020/0021/0023 加历史说明。
- 验证：WebXUI 全量前端 **192 个文件 / 1447 passed**、typecheck、`build:editor`（最终 `svelte-Dnm0W_EJ.js` / `svelte-Ce48JfJD.css`）、mock 宿主浏览器冒烟通过（只读预览、页面输入、AI Refine diff/应用/写回、自动重建、构建、切页）；插件 webxui Rust 全量 **210 passed**（含提示词回归）；安装 WebXUI 0.3.211（PID 17128）资产与二进制哈希一致，旧 bundle 已移除；宿主三份技能哈希一致，安装版 prompt 已是新文案。
- 真实环境：`svelte_build({project_id,island:true})` 返回 `ok:true`（island JS 86,456 / CSS 23,253 字符）；`D:\bd` 的 `home`/`search` 无 iframe、无语法面板，Shadow DOM 分别 94/121 个 `data-wx-id` 节点，源码框只读，输入框正常交互，`刷新画布` 不写源码，工作区干净；真实 AI Refine 指令只改页脚版权文案，`$source` diff 显示第 207 行 `©2026 Baidu` → `©2026 Baidu AI验证`，应用后仅该行变化、保持 CRLF，island 自动重建后预览文本更新，验证后恢复原始 `D:\bd\webxui\pages\home.svelte`，工作区干净。
- 已知边界：自动模式运行中不逐个候选构建扩展页 island 预览，停止并保留后构建；raw 回退页仍保留手动源码兜底；扩展模式不再提供手动字段/节点编辑；经典 PageDoc 页面路径不变。

## 104. 浏览器内 Svelte 预览与无 Node AI Refine（WebXUI ADR-0025、插件 ADR-0144）

- 问题：ADR-0024 后编辑器预览仍在打开/刷新时调用 `svelte_build({island:true})`，插件进程执行 `pnpm exec vite build`，需要 Node/pnpm；自动 AI Refine 的 `previewSnapshot` 只用在经典画布，源码/扩展页停留在旧构建，用户投诉“不实时生成、还得先编译”。要求改为不依赖 Node。
- 编辑器：新增 `live-preview-runtime.ts`（浏览器 bundle 的 Svelte 运行时桥）与 `live-preview-compiler.ts`：用 `svelte/compiler` 编译 `.svelte`（`generate:"client"`）和 `.svelte.ts`（Sucrase 去类型后 `compileModule`），用 Sucrase 处理 `.ts`/`.js` 并转 CJS、默认 `disableESTransforms` 保留 class field/runes；递归解析项目内相对 import（含 `./x.svelte` → `x.svelte.ts`），内联 `app.css`/CSS `@import`，生成带模块注册表与 `mountPage` 的 Blob 模块，复用 `ShadowIslandMount`。不支持第三方 npm import、`import.meta`、`?raw`、动态 `import()` 与二进制资源 import，明确报错。
- 预览：`source-preview-runtime` 删除 `svelte_build`/保存调用；按项目缓存分页源码映射；`SourcePagePreview` 的快照取 `refineAuto.state.previewSnapshot ?? state.snapshot`，自动/交互 Refine 源码变化后去抖 120ms 在浏览器内重新编译并替换 island，候选阶段不写盘；保留后由现有 autosave 写盘。工具栏改为“重新编译 / 刷新画布 / 独立打开（仅存在 dist 时启用）”，预览错误显示编译器/模块解析信息。
- 插件：新增 `svelte_preview_sources`（Rust，只读）：按 `project_id` 读取 `webxui/` 文本源码，跳过 `node_modules/dist/.vite/.git/tests/target/out/.workbench/.scratch/versions`，收集 `.svelte/.ts/.mts/.js/.mjs/.css/.json`；返回 `files`、`next` 游标、`built`（`dist/index.html`）。宿主控制通道单帧上限约 1 MiB，`D:\bd` 约 1.08 MB/256 文件一次返回会超时（收集仅约 8ms），改为默认约 250 KB/页并分页自动拉取。manifest 与 `CAPABILITIES` 已加能力，`svelte_build` 保留为可选完整构建/导出。
- 提示词：`prototype.md`、`skills/webxui/{SKILL,REFERENCE,reference/frontend}.md` 与 README 改为“编辑器在浏览器内编译预览，不依赖 Node/pnpm；`svelte_build` 仅可选完整构建/导出”，并警告页面/依赖避免第三方 npm import、`import.meta.glob`、`?raw`、动态 `import()`、二进制资源 import。prompt 测试新增 `浏览器内编译`/`不依赖 Node` 断言与旧 Node 前置/必须构建短语禁用。
- 验证：插件 `svelte_preview` 4 项与 manifest 声明测试通过；webxui 插件 Rust 全量 **214 passed**。WebXUI 全量 **193 文件 / 1451 passed**、typecheck、`build:editor`、mock 宿主浏览器冒烟（不注册 `svelte_build`，覆盖只读预览、本地组件/TS helper/`.svelte.ts`、交互式 Refine、自动 Refine 每轮预览历史 `0→1→2→3`、保留前不写盘、切页）通过；最终编辑器主包 `svelte-Bdeqr2iw.js` 与按需 chunk `compiler-DJyXfc0j.js` / `live-preview-compiler-D83J4IhD.js`、CSS `svelte-Ce48JfJD.css` 已安装（WebXUI 0.3.211，PID 11732）。真实宿主 `home`/`search` 加载与真实模型 AI Refine 期间没有 `svelte_build` RPC；AI 修改 `search.svelte` 页脚后预览立即更新，随后写盘，验证结束恢复；`D:\bd` 保留用户原有 `home.svelte` 改动。
- 真实 `D:\bd`：真实编辑器加载 `home`/`search` 期间 RPC 只有 `svelte_preview_sources`（分页）与正常读写，无 `svelte_build`；两个页面均无 iframe/语法面板，`home` 输入框可交互；真实模型 AI Refine 修改 `search.svelte` 页脚版权后浏览器预览立即显示新文案，随后 `svelte_file_write` 写盘；验证后恢复 `search.svelte`。当前 `home.svelte` 上有用户此前保留的改动，本轮以当前文件为基线只读验证，未回退/覆盖。
- 已知边界：浏览器内编译只覆盖项目内相对 ESM 模块与 Svelte 客户端运行时子路径，不支持第三方包/Vite 专有语法/动态 import/二进制资源；使用编辑器自带 Svelte 5.60.2 编译器/运行时，项目 `node_modules` 版本差异留给可选完整构建校验；完整构建/导出仍需要 Node/pnpm，但不再是编辑器预览或 AI Refine 前置。

## 105. 预览源码 blob、顶栏移除与简单项目无 Vite 编辑（WebXUI ADR-0025、插件 ADR-0144/0145）

- 问题：`D:\bd` 源码快照约 1.16 MB / 256 个文件，宿主控制通道约 1 MiB 单帧限制使 `svelte_preview_sources` 分页要多次往返；用户要求编辑器预览只走宿主 blob。随后用户要求删掉预览顶栏，只保留画布右上角“独立打开”图标；并报告简单项目（`proj-fe8f063a987b`，工作区 `C:\Users\zh\.webxui\projects\test-996e84c1`，无 `webxui/package.json`）新建页面第一次能打开但不能编辑，回主页再打开弹 “Svelte 页面预览失败：…不是标准 Vite 工程：缺少 …package.json”。
- Blob：`svelte_preview_sources` 新增 `blob:true`，完整结果写入宿主 blob，RPC 只返回 `{"$blob":"sha256:...","size":...}`；编辑器 `PluginApi.invokeResult`/`fetchBlob` 读取 `/api/v1/blobs/<id>`，宿主不支持或旧结果时自动回退现有约 250 KB/页的 `after/next` 分页。真实 `D:\bd` 返回 1,162,897 字节、256 文件、`built:true`；真实预览两页合计 2 次 RPC + 2 次 blob GET，无 `svelte_build`、无 Node 构建。
- 顶栏：`SourcePagePreview` 删除 `data-source-page-preview-toolbar` 及“重新编译/刷新画布”按钮、`refreshToken`/`rebuild`/`refresh` 状态；只保留 `.source-preview-stage` 内绝对定位右上角 `data-source-page-preview-open` 图标（`aria-label`/`title` 均为“独立打开”，禁用条件为 `previewUrl === null`）。源码变化仍由 120 ms 防抖触发浏览器内自动编译。mock smoke 与真实 `D:\bd` 均检查无顶栏、无构建刷新按钮；真实 `D:\bd` 已有 `dist` 时图标可用。
- 简单项目工作台：`projects/app.js` 的 `renderPreview` 对 `file.svelte === true` 直接 `openEditor(file.id, page.name)`，不再调用 `svelte_build` / `status`、不再加载 `/svelte/<id>` iframe。简单项目的页面入口、总览打开、切换后再次打开统一进入浏览器编辑器。
- 页面模板与迁移：`src/files.rs` 新页面改用 `svelte_pages::new_page_source`，节点带 `data-wx-id`（标题为 `title`），用内联样式替代不可用的 Tailwind 工具类；`svelte_pages::read` 仅对与旧自动生成模板逐字匹配的页面做一次性原子迁移，用户改过的页面与组件不改写。真实旧页面 `test.svelte` 首次打开自动迁移，经典编辑态可选中 `h1 title` 并在属性面板改标题、自动保存写回。`create_project` 的 Vite scaffold 保留为可选完整构建/导出能力，不是简单项目编辑/预览前置；无 scaffold 的旧简单项目同样可用。
- 验证：WebXUI 全量 **194 文件 / 1453 passed**（147.51 s）、typecheck、`build:editor`（主包 `svelte-BCxoZSUI.js`、`compiler-DJyXfc0j.js`、`live-preview-compiler-D83J4IhD.js`、CSS `svelte-r0MpGk7a.css`）与 mock 浏览器冒烟通过；插件全量 Rust **217 passed**、工作台 UI **45 passed**、`svelte_pages` 8 项、`svelte_preview` 4 项与 manifest 声明一致通过。最终替换安装执行 `plugin stop webxui` → `plugin install ... --strategy replace` → `plugin start webxui`，状态 PID **1588**，安装资产 SHA-256 与构建产物一致；宿主三份技能文件同步且哈希一致。
- 真实 `D:\bd` 最终包：`home`/`search` 加载 1.64 s / 1.63 s，无 iframe/语法面板/顶栏，右上角独立打开图标存在且可用，`home` 输入框正常；真实模型 AI Refine 将 `search.svelte` 页脚改为 `©2026 Baidu Blob 验证`，预览即时更新，期间 1 次 blob 读取 + 1 次 `svelte_file_write`，无 `svelte_build`；验证结束恢复 `search.svelte`，`D:\bd` 保持只有用户的 `home.svelte` 改动。简单项目真实验证计数：`svelte_build` 0、`get_file` 2、`svelte_file_read` 2、`svelte_file_write` 2，页面无 Vite/`package.json` 错误。

## 106. 草稿模式变换原点回归修复（WebXUI ADR-0026）

- 问题：用户反馈“草稿模式乱了”，草稿画板上的蓝色选框与真实组件边界错开。复现发现草稿节点缩放后渲染内容整体向右下偏移；图片只是最明显的载体，同一规则影响所有被草稿缩放的实时节点（文字、按钮、容器、图片、SVG Icon）。
- 回归来源：`176612f` 最初用 CSS `.draft-live-surface [data-a2ui-id] { transform-origin: top left; }` 保证草稿节点按左上角缩放；`76476fb` 将草稿渲染迁到 `PageRenderer` 并把节点属性改为 `data-wx-id`，但没有迁移该选择器；`298391d` 清理旧 A2UI 样式时删除了失效的 `[data-a2ui-id]` 规则，此后节点退回浏览器默认 `50% 50%` 原点，缩放偏离 `DraftNode.box`/选框。
- 修复：`applyDraftTransforms` 对所有非单位 `data-wx-id` 草稿变换写入 `transform-origin: top left`，清空/删除/非节点时同时清除；`hitTestDraft` 对面积相同的嵌套框优先命中后出现的内层节点（点击图片优先 `Image`，不是等大的包裹 `Column`，父容器仍可从结构树选中）。不改变页面源码、普通 Canvas 或预览。
- 验证：WebXUI 草稿定向 30 项（含文字/按钮/图片/容器/SVG 五类节点变换原点设置/清除，以及等大嵌套框命中）通过；WebXUI 全量 **195 文件 / 1456 passed**、typecheck、`build:editor`（主包 `svelte-BnQpo96E.js`、CSS `svelte-r0MpGk7a.css`）与 mock 冒烟通过。
- 真实简单项目 `test` 页面（重装 WebXUI 0.3.211，最终 PID **7636**）：草稿模式点击图片选中 `node:image`；图片 512×489 → 407×404 后选框与 `<img>` 边界均为 (24,24,407,404)（修复前元素 (77,66)）；文字节点 30×23 → 24×24、Row 容器 512×23 → 447×24 的选框与元素边界均一致；SVG Icon 由单元测试覆盖。插件重新打包安装后主包 `svelte-BnQpo96E.js` 与 CSS `svelte-r0MpGk7a.css` 哈希与构建产物一致；`D:\bd` 保持只有用户的 `home.svelte` 改动。

## 107. 草稿 / 普通画布 AI Refine 截图内联项目图片（WebXUI ADR-0027）

- 问题：用户草稿画板里的任务卡片图片正常显示，但发给 AI Refine 的草稿截图是白底、红色删除框、无图片。真实 `draftScreenshotAttachment` 用 `modern-screenshot` 截 `[data-draft-artboard]`；项目图片经资源解析器指向预览服务跨端口 URL（`http://127.0.0.1:7788/svelte/<project>/assets/<stored>`），该响应没有 `Access-Control-Allow-Origin`，截图库的 fetch 失败后使用透明占位图。普通画布的 `canvasScreenshotAttachment` 走同一图片路径，因此一并修复。
- 修复：新增 `screenshot-assets.ts`，在 `connectSvelteProject` 构造标准项目 API 后登记当前项目来源；`screenshotFetchFn()` 识别当前项目 `/svelte/<id>/assets/<stored>` 与 `/f/<id>/assets/<stored>` URL，调用插件 `get_asset` 取 `$blob`，用 `/api/v1/blobs/<id>` 读取字节并按 png/jpeg/webp/svg/woff2 补 MIME 后转为 data URL，交给 `modern-screenshot` 的 `fetchFn`；草稿截图与普通画布截图共用。非项目 URL/读取失败返回 `false`，保留默认 fetch 与线框兜底；删除批注、过滤选中框等逻辑不变；未给预览服务器加全局 CORS，也未修改 App.svelte。
- 验证：`tests/editor-screenshot-assets.test.ts` 5 项通过；WebXUI 全量 **196 文件 / 1461 passed**、typecheck、`build:editor`（主包 `svelte-BIfyYGcU.js`、CSS `svelte-r0MpGk7a.css`）与 mock 冒烟通过。真实简单项目 `test` 页面草稿模式发送 AI Refine 后，用户消息附件 `draft-canvas.png` 为 560×800、34,958 字节，附件 PNG 中任务卡片图片完整显示（修复前透明）；最终重装 WebXUI 0.3.211 PID **2004**，安装主包/CSS 与构建产物 SHA-256 一致；`D:\bd` 保持只有用户的 `home.svelte` 改动。

## 108. 草稿 AI 误删图片与无效删除框（WebXUI ADR-0028）

- 问题：用户草稿里的任务卡片 Image 正常显示，但在图片右上角画了一个红色 X 小删除框后发送“优化”，AI 将整个 Image 删除并重建成组件。`deleteTargetsOf` 的规则是删除框覆盖节点 ≥50% 才命中，这个框只覆盖图片内部一小角，结构化删除目标是空的；但模型从 AI 截图里看到了红框，仍把位图当作可替换截图重建，而 AI 结果应用时只兜底直接拖动节点，未保护未标记删除的 Image。
- 修复：`draftPromptContext` 为节点增加 `preserve`/`deleteTarget`，按删除批注分别计算实际 `covers`，无目标删除框标为 `ignored: true`；提示词明确只有 `covers` 命中的组件才可删除，未标记删除的 Image 必须保留，不能因“优化”或局部删除框而替换/重建位图。`DraftOverlay`/`DraftAnnotationLayer` 给无目标删除框打 `data-draft-delete-inert`，`draft-screenshot.ts` 过滤该标记；真实画布仍显示该框，结构树/检查器显示“删除框（未覆盖组件）”。`src/editor/draft.ts` 选择逻辑抽到 `draft-selection.ts`，主文件 562 行。
- 验证：新增 `tests/editor-draft-image-preservation.test.ts` 5 项通过；定向 34 项；WebXUI 全量 **197 文件 / 1466 passed**、typecheck、`build:editor`（主包 `svelte-pXJJItyx.js`、CSS `svelte-r0MpGk7a.css`）与 mock 冒烟通过。
- 真实简单项目 `test` 页面（安装 PID **1796**）：画小删除框后树显示“删除框（未覆盖组件）”，`inertDeletes=1`，AI 截图附件中不含红框；发送“优化”后 AI 状态 `applied`，画板仍保留任务卡片图片（`[data-draft-artboard] img` 与 `[data-wx-id="image"]` 均为 true）；`D:\bd` 保持只有用户的 `home.svelte` 改动。用户当前草稿应用结果可在草稿时间线撤回，正式页面源码没有丢图。

## 109. 缺少构建脚手架的简单项目导出源码 ZIP（插件 ADR-0146）

- 问题：简单项目 `proj-fe8f063a987b`（工作区 `C:\Users\zh\.webxui\projects\test-996e84c1`）点击“下载源码”时报 `读取 ...\Cargo.toml 失败：系统找不到指定的文件。(os error 2)`。该工作区只有 `.webxui/project.json` 与 `webxui/` 源码，没有 `Cargo.toml`/`src/main.rs` 等；`export_source_zip` 无条件调用 `ensure_source_backend`，后端迁移在找不到 `src/main.rs` 后强制读取 `Cargo.toml`，因此失败。
- 修复：`project_bundle::export_source_zip` 仅在 `Cargo.toml` 存在时执行标准后端准备；缺失时跳过，不补写脚手架，按现有文件收集源码并生成“当前工作区没有标准构建文件、仅导出已有源码”的 `源码使用说明.md`。完整标准工程仍走原有模板迁移与 Cargo 依赖修正，文件名与下载协议不变。
- 验证：`project_bundle` 测试 2 项通过（含无 `Cargo.toml` 简单项目导出、完整工程导出回归）；插件全量 Rust **218 passed**。最终重装 WebXUI 0.3.211 PID **1532**，真实宿主 `export_source_zip({id:"proj-fe8f063a987b"})` 返回 blob 397,115 字节；ZIP 含 `webxui/pages/test.svelte`、`.webxui/project.json`、组件资源与说明文件，不含 `Cargo.toml`，导出后工作区也没有被补写 `Cargo.toml`。`D:\bd` 保持只有用户的 `home.svelte` 改动。

## 110. 简单项目源码 ZIP 补齐标准构建脚手架（插件 ADR-0147，取代 §109 的不可构建方案）

- 问题：§109 只让无 `Cargo.toml` 的简单项目“能下载”，但导出包没有 `build.sh`、`build.json`、`Cargo.toml`、`src/main.rs`、`package/manifest.json`、`webxui/package.json`、`webxui/vite.config.ts` 等构建文件，用户指出“导出zip源码，没有打包脚本”/“没有构建脚本”，该结果不可接受。
- 修复：导出缺少 `Cargo.toml` 的简单项目时，先在宿主临时目录（优先 `SVCD_TEMP_DIR`）创建 staging，复制现有源码后调用 `standard_project::ensure_scaffold` 补齐标准脚手架，并 `ensure_source_backend` 规范后端依赖，再从 staging 收集 ZIP；成功/失败都清理 staging。原工作区不写入脚手架。已有 `Cargo.toml` 的完整工程仍按原流程执行。ZIP 使用标准构建说明并注明补齐来源。
- 验证：新增 `project_bundle` 测试断言 ZIP 含构建脚本与保留原页面；`cargo test --offline project_bundle` 2 项、插件 Rust 全量 **218 passed**。最终重装 WebXUI 0.3.211 PID **11036**；真实宿主导出 `proj-fe8f063a987b` 得到 **404,872 字节 / 270 文件**，含 `build.sh`、`build.json`、`Cargo.toml`、`src/main.rs`、`package/manifest.json`、`webxui/package.json`、`webxui/vite.config.ts`、`webxui/index.html`、`webxui/main.ts`、`.plugin.json`、`README.md` 与原 `webxui/pages/test.svelte`；导出后工作区仍没有 `Cargo.toml`。`D:\bd` 保持只有用户的 `home.svelte` 改动。

## 111. 工作台启动/返回不再自动跳转上次页面编辑器（插件 ADR-0148）

- 问题：用户反馈“现在一启动 webxui 就默认打开了 test 页面”。根因是工作台 `localStorage["webxui.workbench.state"]` 保存了 `{kind:"page",page:"test"}`，而 ADR-0145 后 `renderPreview` 对 Svelte 页面直接 `openEditor`；启动恢复该选中项后，工作台立即跳转到 `editor/svelte.html?...page=test`，从编辑器返回工作台也会再次跳回，形成循环。
- 修复：`boot()` 在恢复并加载文件之后，若选中项仍是 `kind === "page"` 且其文件 `svelte === true`，降级为项目总览 `{kind:"project", fileId}` 再 `renderStage`；显式点击页面/编辑按钮仍走 `openEditor`，编辑器自身 last-page 记忆不变。
- 验证：真实预置 `webxui.workbench.state` 的 page/test 选择后打开新 token 工作台，修复前跳到 `editor/svelte.html?...page=test`；修复后最终 URL 停在 `/plugin-ui/webxui/<token>/`、标题“WebXUI · 项目”，随后点击 test 页面入口仍进入编辑器。`node scripts/workbench-ui-test.mjs` **46 passed**、`node --check app.js` 通过；最终重装 WebXUI 0.3.211 PID **16572**，`D:\bd` 保持用户 `home.svelte` 改动。

## 112. 开发库与发布库隔离，开发库按项目元数据清理旧对象（插件 ADR-0149 / WebXUI ADR-0029）

- 问题：标准 Svelte 发布构建的 `hooks.postInstall` bootstrap 与页面 `database` 引用仍写开发库 `webxui/<项目名>-<projectId>.db`，发布应用与开发共用同一个库；`webxui/apps/<appId>.db` 只存在于旧 AOT 路径。真实开发库 `webxui/test-proj-fe8f063a987b.db` 保留 12 月 28 日的旧 `orders` 表（2 行）和已应用 v1，而项目元数据 `tables`/`migrations` 为空；删除项目只移除登记，不删工作区和开发库，同名项目重建复用同一 project id 和开发库，保存新 `orders` 生成不同 SQL 的 v1，Turso 报 `MIGRATION_CHECKSUM_MISMATCH`。
- 发布隔离：`standard_project::prepare_build` 把 bootstrap/postInstall 的 database 改为 `publish::published_database(app_id)`（`webxui/apps/<appId>.db`）；构建时扫描 `webxui/` 下 `.svelte`/`.ts`/`.js`/`.mjs`/`.json`（跳过 `node_modules`/`dist`/`.vite`/`.git`/`tests`/`public`/`target`/`out`），把开发库字符串替换为发布库字符串；每个文件先加入 `BuildGuard` 备份，构建结束/失败后恢复。template build 在 guard 生效期间运行，开发源码、元数据和开发库不被发布改写。
- 开发库清理：`table-actions.js` 新增 `parseTursoList`/`parseDatabaseObjects`/`developmentCleanupPlan`/`developmentCleanupSql`/`reconcileDevelopmentDatabase`/`applyDevelopmentMigrations`。迁移前查询 `sqlite_master` 的业务表/视图和 `migrate_status` 的 applied app 迁移，按项目元数据（`tables[].key` 忽略大小写、`migrations[].version`）保留已登记项；DROP 未登记表/视图、DELETE 孤儿迁移版本，再调用 `turso.migrate`。`confirmTableSave`/`deleteTable`/`saveTablePlan` 接入并取最新项目元数据校验 `plan.revision`；`deleteTable` 用最新文档确认表仍存在。清理结果写入保存成功 toast。编辑器复制公共表的独立路径在 WebXUI `table-palette.svelte.ts` 中先校验 revision、调用新的 `development-database.ts` 按同一规则清理，再迁移和写元数据。
- 验证：插件 Rust 全量 **218 passed**（`standard_project` 7 项通过，含 bootstrap 发布库、页面改写、BuildGuard 恢复断言）；工作台 UI **52 passed**；`node --check app.js`/`table-actions.js` 通过。WebXUI `pnpm run typecheck`、全量 **198 文件 / 1472 passed**、`pnpm run build:editor`（主包 `svelte-BokwCwp7.js`、CSS `svelte-r0MpGk7a.css`）、`node scripts/smoke-old-editor.mjs` 通过。真实宿主用当前开发库只读备份副本（旧 orders 2 行 + v1）调用**安装版** `applyDevelopmentMigrations`：清理 **orders + 迁移 v1**，随后新 `create_orders` v1 应用成功，checksum 与新 SQL SHA-256 匹配，新表 0 行且 schema 为新设计；真实开发库本身未在本轮改动（仍为旧 orders 2 行、v1、元数据空），用户下次保存新表时自动先删旧再建新。
- 安装：WebXUI 0.3.211 PID **5480**；安装的编辑器主包/CSS、`app.js`、`table-actions.js` 与构建/源产物 SHA-256 一致，安装二进制与 `out/webxui.exe` 哈希一致；`D:\bd` 仍只有用户原有 `home.svelte` 改动。
- 边界：发布库不会被开发端清理；已发布旧版本不会自动迁移到新库，重新发布后使用空的 `webxui/apps/<appId>.db`（同一 app id 后续版本共用）。开发端清理以项目元数据为权威，会删除未登记旧表/迁移里的数据；重要数据先备份。本轮未执行真实店铺发布/安装测试应用，发布隔离由 `prepare_build` 单测覆盖。

## 113. CrudBlock 插入回退旧库名导致预览 TABLE_NOT_FOUND（WebXUI ADR-0030）

- 问题：用户新建 `orders` 表后预览报 `the hook exited exit code: 1: turso.select: TABLE_NOT_FOUND: table orders does not exist`。核对：项目元数据 `tables`/`migrations` 已登记 `orders`；真实开发库 `webxui/test-proj-fe8f063a987b.db` 有 `orders`（0 行、新 schema）与 v1；但页面 `webxui/pages/test.svelte` 的 CrudBlock 写 `database="webxui/proj-fe8f063a987b.db"`（旧命名，缺少项目名），Turso 据此创建了 0 字节旧库文件。
- 根因：编辑器 `files.svelte.ts` 的 `CurrentFile` 只保留 id/name/revision；初始 `current`、`adopt`（保存/重命名等返回的 FileSummary）、`adoptProject` 都丢掉插件返回的 `database`。`App.svelte` 插入数据表时传 `files.current.database` 得到 `undefined`，`crud-actions.ts` 的 `crudSpecFor` 回退 `webxui/${projectId}.db`，因而写入旧库路径。编辑器 spikes 目录不在 `tsconfig.json` include，typecheck 未拦截该字段访问。
- 修复：`CurrentFile` 增加可选 `database`，初始/adopt/adoptProject 均保留服务端值；`crudSpecFor` 必须使用项目传入的 database，缺失或空串时抛“当前项目缺少数据库标识”并拒绝插入，不再回退旧库名。CrudBlock 不增加开发/生产两套字段：源码只保存开发库标识，发布构建仍按插件 ADR-0149/WebXUI ADR-0029 临时改写为 `webxui/apps/<appId>.db`。
- 验证：定向 3 文件 / **20 passed**（文件工作区 12、CrudBlock 2、开发库清理 6）；WebXUI `pnpm run typecheck`、全量 **199 文件 / 1475 passed**、`build:editor`（主包 `svelte-DmeG9gaN.js`、CSS `svelte-r0MpGk7a.css`）、mock smoke 通过。重装 WebXUI 0.3.211 PID **18344**，安装主包/CSS 与构建产物 SHA-256 一致、安装二进制与 `out/webxui.exe` 一致。
- 真实项目：宿主调用 `webxui.get_file` 触发插件既有旧库迁移后，`test.svelte` 的 database 改为 `webxui/test-proj-fe8f063a987b.db`，0 字节旧库清理；`turso.tables` 返回 `orders`，`turso.select` 查询 orders 返回 200、`rows=[]`，不再 `TABLE_NOT_FOUND`；真实 orders 表仍 0 行。`D:\bd` 保持只有用户原有 `home.svelte` 改动。
- 边界：这是编辑器插入链路回退旧库名，不是开发/发布环境缺少区分，也不是开发库表丢失。已打开的编辑器页需要刷新加载新主包与修正后的页面源码；发布侧未真实发布测试应用。

## 114. 发布 hook 找不到用户级 pnpm/cargo（插件 ADR-0150）

- 问题：发布 `test` 时报 `系统组件 template 调用失败：the hook exited exit code: 1: template.build: sh exited 1 (implementation_error, code -32000)`。`D:\svcd\logs\template-hooks.log` 的实际 stderr 为 `WebXUI frontend build requires pnpm (Node.js); install Node/pnpm before building`，不是页面或 Rust 代码错误。
- 根因：`svcd` 当前作为 LocalSystem 的 Windows 服务运行，模板 hook 的环境被清空后只保留系统 PATH，Node 在 `D:\soft\nodejs`，但用户级 `pnpm`（`D:\soft\npm`）、`cargo`/`rustc`（`D:\soft\rust\cargo\bin`）及 `NPM_HOME`/`CARGO_HOME`/`RUSTUP_HOME` 都不可见；`build.sh` 的 `command -v pnpm` 因而不通过。临时 `template.build` 探针确认 hook 环境里 `pnpm=missing`、`cargo=missing`、`node=/d/soft/nodejs/node`，HOME/USERPROFILE 指向 systemprofile。
- 修复：`standard_project::prepare_build` 在 template.build 前调用工具链发现：复用 `svelte_pages::build_tool_dirs()` 找到 node/pnpm（含 Node 安装目录同级 `npm`），再按 PATH、`CARGO_HOME/bin`、HOME/USERPROFILE `.cargo/bin`、Node 同级 `rust/cargo/bin` 与 Windows `Users/*/.cargo/bin` 找 cargo；把目录前置到临时 `build.json` 的 `build.env["*"].PATH`，并按 cargo 路径推断 `CARGO_HOME`/`RUSTUP_HOME`（项目显式配置优先）。`BuildGuard` 增加 build.json 备份，成功/失败都恢复原字节。不改机器/用户 PATH、不改 svcd 服务配置、不改模板 hook 的环境清空策略。
- 验证：插件 Rust 全量 **221 passed**（`standard_project` 10 项，含 env 合并/恢复新测试）；重装 WebXUI 0.3.211 PID **2036**，安装二进制与 `out/webxui.exe` 哈希一致。真实服务发布重试（隔离本地目标 `D:\learn\harmess_workspace\webxui\.scratch\publish-catalog`，验证后清理）：后台任务 `bg-1798645385191-1` 完成（约 73 s），产出 `test-0.1.0-x86_64-pc-windows-msvc.spk` **876,544 字节**、SHA-256 `ead77f7d...59c50e9`，`plugin verify` 为 5 files / 签名 valid；`out/test.exe` 与 `target/.../test.exe` 均 688,128 字节（23:44:35）。构建后的 `package/payload/web/assets/index-zw6M4m7w.js` 只含 `webxui/apps/test.db`，不含开发库或旧库名；SPK 中也含 `webxui/apps/test.db`。发布后 `build.json` 恢复原样、`test.svelte` database 恢复为 `webxui/test-proj-fe8f063a987b.db`，项目 app 仍为 `test 0.1.0`。**用户随后重试真实本地 catalog 也成功**：任务 `bg-1798645473036-2` completed，写入 `d:\svcd\data\catalog\packages\test-0.1.0-x86_64-pc-windows-msvc.spk`（876,544 字节、SHA-256 `dca37d44...ce29ab9`）、`changelog/test.json`、`details/test.md`；`plugin verify` valid（keyId dev，trusted true）。`D:\bd` 仅用户原有 `home.svelte` 改动。
- 边界：发布仍需要 Node/pnpm 与 Rust 工具链；编辑器预览与源码编辑不依赖 Node。完全去掉发布打包的 Node 依赖需要另立 ADR（把 Svelte 生产编译/打包移至浏览器/宿主或发布预构建 dist）。

## 115. 前端发布打包去 Node：QuickJS 整站生产编译（插件 ADR-0151 / WebXUI ADR-0031）

- 目标：标准 Svelte 项目发布时前端生产构建不再依赖用户安装的 Node/pnpm/Vite；编辑器预览早已无 Node，但发布仍由 `build.sh` 执行 pnpm+Vite。历史 QuickJS 实证（WebXUI ADR-0001、旧 `ui-pack-compiler.js`）与当前浏览器编译器（`live-preview-compiler.ts`）使插件内嵌 rquickjs 成为可行路线；headless 浏览器列作备选（平台依赖），未采用为主路径。
- 实现（WebXUI）：新增整站生产编译器 `production-compiler.ts` + `production-app.ts`：从 `main.ts` 编译到 `lib/App.svelte`/`lib/pages.ts`/router/页面，支持生成器的静态 eager `import.meta.glob`，产出 `index.html`、`assets/app.js`、`assets/app.css`；Svelte runtime 单独由 `production-runtime-entry.ts` 预构建并挂到 `globalThis.__WEBXUI_PRODUCTION_RUNTIME__`。`scripts/build-production-frontend.mjs` 用 Vite 在开发/发布 WebXUI 时生成两个 IIFE 资产：`production-compiler.js`（1,044,924 B，sha256 `a06c7599...b0175100`）与 `production-runtime.js`（139,714 B，sha256 `1a4e971e...a56e905a531d146`），提交到 `plugins/webxui/assets/`（来源见 `FRONTEND_PROVENANCE.md`）；运行时不依赖 Node/pnpm。第三方 npm import、动态 import、非 eager glob、二进制 import 等报 `UNSUPPORTED`。
- 实现（插件）：`frontend_build.rs` 用 rquickjs 0.15 在独立线程（32 MiB 原生栈、8 MiB QuickJS 栈、512 MiB 内存、120 s 中断超时）执行整站编译器，读取 `webxui/` 文本源码（含 `index.html`），复制 `public` 资源并写入临时预构建目录（`index.html`、`assets/app.js`、`assets/app.css`、`assets/svelte-runtime.js`）。`publish_app` 新增可选 `frontend: auto|quickjs|vite`：默认对标准 `build.sh` 先走 QuickJS；失败且发现 pnpm 时回退 Vite，否则明确报错；`quickjs` 禁止回退、`vite` 强制旧路径。标准 `build.sh` 之外的脚本不走预构建。`prepare_build` 先完成开发库→发布库源码改写，再由 `apply_prebuilt_frontend_recipe` 把临时 `build.json` 命令改为“复制预构建 web + cargo 构建”；`BuildGuard` 恢复所有文件并删除临时 `.webxui-prebuilt-build-*.sh`，不永久改 `build.sh`。
- 验证：WebXUI `pnpm run typecheck`、定向 **9 passed**（生产 5 + 预览 4）、全量 **200 文件 / 1480 passed**、`build:editor`（主包 `svelte-HNYupvOb.js`）与 mock smoke 通过。插件 Rust 全量 **225 passed**（`frontend_build` 2、`standard_project` 12）。最终安装 WebXUI 0.3.211 PID **19228**，安装二进制与 `out/webxui.exe` 哈希一致。
- QuickJS 发布（最终 PID 19228，`frontend:"quickjs"`，临时本地目标）：任务 `bg-1798646990201-1` completed，**3.6 s**，结果 `frontend:"quickjs"`；包 `test-0.1.0-x86_64-pc-windows-msvc.spk` **1,116,672 B**、sha256 `ed26b17c...e92da7aae6`，`plugin verify` 6 files / 签名 valid。`template-hooks.log` 只有 `sh .webxui-prebuilt-build-19228-*.sh` → `cargo build`（0.71 s）→ `plugin bundle`，无 pnpm/Vite/Node 调用。
- 复杂项目发布适配（补测）：工作台 `publish_workspace` 的标准分支最终调用 `publish_app`，未传 `frontend` 时默认 `auto`，标准 `build.sh` 走 QuickJS。用临时复杂项目 `proj-cqprobe`（`headless:true`、0 页面、无默认首页）从工作台发布：任务 `bg-1798648558295-1` completed，结果 `frontend:"quickjs"`，SPK **859,136 B**、sha256 `b7c71d07...e100a7`，`plugin verify` 5 files / 签名 valid；模板日志只执行 `sh .webxui-prebuilt-build-11320-*.sh` → cargo（6.74 s）→ `plugin bundle`，无 pnpm/Vite/Node 调用。临时项目登记与工作区已清理；说明标准复杂项目（含无页面应用）发布前端已去掉 Node 依赖，仍保留 cargo/Rust 工具链，第三方 npm import 等仍走 Vite 回退。
- 隔离与恢复：QuickJS 发布的 `package/payload/web/assets/app.js` 只含 `webxui/apps/test.db`，不含开发库或旧库名；发布结束 `build.json` 恢复原始 command、`test.svelte` database 恢复为 `webxui/test-proj-fe8f063a987b.db`，无临时 prebuilt 脚本残留。真实 catalog 未写入；用户真实 `test` 0.1.0 仍为上一轮 Vite 产物。`D:\bd` 仅用户原有 `home.svelte` 改动。
- 回退验证：`frontend:"vite"` 强制旧路径发布成功，结果 `frontend:"vite"`，876,544 B、sha256 `6189cfe6...e4cf035c`，模板日志走 pnpm/Vite + cargo。
- 安装运行：安装 QuickJS 临时 SPK 后测试应用运行（PID 3352），`test.ping` 返回 `{ok:true,message:"quickjs"}`，`turso.tables` 对 `webxui/apps/test.db` 返回 `orders`，headless Edge 打开已安装应用 UI 渲染出 CrudBlock；验证后卸载 `test` 插件，发布库保留。插件 SPK 体积 11.78 MB → **14.19 MB**（约 +2.4 MB，含 rquickjs 与编译器/runtime 资产）。
- 边界：首版不支持第三方 npm import / 任意 Vite 特性 / CSS 预处理器 / source map 或 Vite 级压缩；这些走 Vite/Node 回退。no-Node 路径使用 WebXUI 内置 `svelte@5.60.2` runtime/compiler，不读取项目 `node_modules` 的 Svelte 版本；cargo 仍必须存在。编辑器预览、开发库/发布库隔离、CrudBlock 数据库路径与 ADR-0150 的 cargo/pnpm 工具链发现保持不变。

## 116. 复杂项目不生成默认页面（插件 ADR-0152）

- 问题：用户新建复杂项目 `zword`（同时勾选“无页面应用”），项目里仍有 `webxui/pages/home.svelte`，项目树出现 `home` 但无页面应用没有可用打开入口。用户进一步明确：**所有复杂项目都不应生成默认页面**，不限于无页面应用。
- 根因：`workbench::store::create_project` 的复杂分支调用 `standard_project::ensure_scaffold`，后者无条件 `write_if_missing("webxui/pages/home.svelte", HOME_SVELTE)`；`prepare_build` 与标准工作区发布路径也调用同一补脚手架函数，只在创建时删除会被后续发布补回。无页面应用的 `workbench.js` 已禁用原型页面新增，但 `projects/app.js::renderTree` 仍为复杂项目固定渲染“页面”分组和叶子。
- 修复：新增 `standard_project::ensure_scaffold_for_kind(root, app, kind)`，仅 `kind != "complex"` 时生成默认首页；创建复杂项目传 `complex`，简单项目仍传 `simple`。保留的 `ensure_scaffold` 读取 `.workbench/project.json` 的 `kind`，复杂项目在 `prepare_build`/标准工作区发布补脚手架时继续跳过默认页。`renderTree` 仅在 `project.headless !== true` 时渲染复杂项目的“页面”分组和叶子，普通复杂项目保留原型页面入口。
- 启动迁移：`workbench::store::migrate_complex_default_pages` 在插件启动时扫描已登记的复杂项目；对缺少 `default_page_migrated` 标记的项目，仅当 `webxui/pages/home.svelte` 统一 CRLF/LF 后与 `HOME_SVELTE` 模板完全一致时删除；用户改写页、非 home 页和由简单项目升级而来的页面保留；迁移后写入 `default_page_migrated: true`。新复杂项目创建/升级元数据直接带该标记；迁移不代为提交项目 Git。
- 验证：Rust 全量 **232 passed**（`standard_project` 16、启动迁移 3）；`node --check projects/app.js` 通过；`workbench-ui-test` **53 tests passed**。重装 WebXUI 0.3.211（PID **11320**）后，真实 `zword` 的 `home.svelte` 已清理、元数据标记为真、`wb_project_resources` 返回 `pages: []`；`D:\test` 的改写首页、`D:\bd` 的用户首页和简单项目 `test` 的默认首页哈希均保持原值。临时 `headless:true`、0 页面复杂项目从工作台发布成功，结果 `frontend:"quickjs"`，模板日志无 pnpm/Vite 调用（详见 §115）。
- 边界：复杂项目仍可通过原型流程或源码有意创建页面；无页面应用的项目树不展示页面入口。启动迁移只处理已登记项目，且无法识别“用户刻意恢复成与模板逐字相同”的页面，因此用一次性标记避免后续误删。

## 117. 无页面应用使用专用提示词并禁止页面写入（插件 ADR-0153）

- 问题：用户发现勾选“无页面应用”（`headless:true`）的复杂项目仍收到 requirement/spec/dev 共用的前端架构与页面交付提示词，询问是否影响。核对后确认：requirement-initial/added 无条件附加页面交付约束；spec-review 假设 G2 已完成并要求读取原型页面；spec-complete 检查页面与 PageCodec；dev-ticket 要求页面源码实现和 `data-wx-id`。但 headless 路由只跳过原型/G2，仍复用这些 prompt，存在让 agent 写页面或把页面写成验收项的冲突。
- 根因：`package/prompts/*.md` 只有 6 个基础模板；`wb_prompt_render` 与 `dev_prompt` 都不按项目类型选择模板；后端只拦了原型确认，`wb_prototype_page_save` 未检查 headless，`svelte_file_write` 也未检查项目元数据。
- 修复：新增 `requirement-initial-headless.md`、`requirement-added-headless.md`、`spec-review-headless.md`、`spec-complete-headless.md`、`dev-ticket-headless.md`。headless 模板保留标准 spk、`webxui/` 前端壳、Rust 后端、后端 state、deck 工作流与 worktree 约束，删除页面交付/PageCodec/原型确认/G2/页面 hash 要求，并明确禁止创建或修改 `webxui/pages/*.svelte` 以及把页面、原型、G2 写成验收项。
- 模板选择：`wb_prompt_render` 根据变量中的 `project_id` 查找项目并在 headless 时选择 `-headless` 变体；`dev_prompt` 直接把 `project.headless` 传给同一渲染器。headless 请求 `prototype` 直接拒绝；需要专用模板却缺失时直接报错，不回退到有页面模板。找不到项目时沿用基础模板以兼容历史调用。
- 服务端保护：`svelte_pages::write` 读取 `<workspace>/.workbench/project.json`，复杂且 headless 的 workspace 拒绝 `kind=page` 写入/修改（组件写入保留，页面删除保留用于清理）；`wb_prototype_page_save` 对 headless 直接拒绝。简单项目、有页面复杂项目不受影响；之后把项目改回有页面应用，新提示词和新写入会使用最新元数据。
- 验证：Rust 全量 **234 passed**（prompt 相关 4、headless 相关 3，含新增 2 项测试）；安装 WebXUI 0.3.211 PID **19428**，安装二进制与 `out/webxui.exe` 哈希一致。真实 `zword`（`proj-755a00e15aed`）的 5 个阶段提示词均返回 headless 专用内容且无 `data-wx-id`/`PageCodec`/页面交付约束；有页面项目 `proj-36c45b3695d9` 仍返回基础提示词。对 `zword` 调用 `svelte_file_write(kind=page)` 和 `wb_prototype_page_save` 均返回无页面错误且不产生文件；安装目录 prompt 与源码哈希一致。`D:\test`、`D:\bd` 用户首页哈希保持不变，临时探针已清理。
- 边界：headless 仍保留标准前端壳与构建/发布约束，并没有删除前端工程；直接通过 shell/任意文件工具写磁盘仍可能绕过 `svelte_file_write`，需靠提示词与流程约束，受控页面写入已由服务端拦截。基础（有页面）提示词本轮未改。

## 118. 子代理首轮历史与已完成状态修复（插件 ADR-0154）

- 问题：用户打开无页面项目的子代理会话时看不到第一轮用户任务；已结束的子会话在列表里显示“已中断”。
- 根因一：真实子会话 `session-1798649393757146703`（total 117、messages_offset 84）与 `session-1798648803268614802`（total 80、offset 49）的日志首条都是用户任务，但 `session_view` 默认只返回尾部帧；`agent.js::loadChildSession` 只调用一次并直接使用 `data.messages`，子会话标签页没有主会话的按 offset 补载历史逻辑。
- 根因二：两条子会话日志尾部是 `message_blob`（role=assistant）加 `usage`，`read_recent_records` 未展开 blob，`child_session_status` 遇到 `MessageBlob` 直接判 `interrupted`；实际是正常收尾。
- 修复：新增 `agent-child-session.js`（120 行）承接 `loadChildSession`，首次加载按 80 条/页、最多 200 页向前补齐全历史；已加载完整的会话刷新只取尾帧，按 `messages_offset` 合并，出现缺口、历史回退或无法合并时全量重载。`read_recent_records` 统一调用 `hydrate_record` 展开 `MessageBlob`，blob 缺失时保留原始记录并保守判 interrupted；`subagentStatusLabel('done')` 改为“已完成”。`agent.js` 的 size-lint 生产/总行数由 9901 降到 9874。
- 验证：agent core 全量 **416 passed**（新增 blob 展开及缺失兜底测试）、agent 插件全量 **213 passed**；新增 JS `agent-child-session.test.mjs` 与 `session-state.test.mjs` 通过，`node --check` 通过。重装 agent 0.41.153 PID **18656**，安装 UI 文件与源码哈希一致。真实 `agent.subagent_children` 两条子会话均为 `status:"done"`；headless Edge 打开真实活动根会话后，子会话列表显示“已完成 · read”，点击子代理标签页并在消息区滚动到顶部可见首条用户任务“只读调研，不要修改任何文件…”，页面无 JS 错误。
- 已知既有问题：`agent/tests/ui-dom.test.mjs` 在无关的 `running state sync` 用例失败；在未含本次改动的 `main`（`6d38d37`）临时 worktree 复跑同样失败，确认非本次引入。
- 边界：首次打开极端长子会话超过 200 页上限时不会加载到最早历史；`session_view` 单条消息仍受帧预算裁剪；旧标签页需刷新或重新打开。

## 119. 无页面应用 G1 选项文案与实际路由对齐（插件 ADR-0155）

- 问题：截图显示 `zword`（`headless:true`）的“确认需求与规格（G1）”待办仍提供“确认，进入原型”。用户质疑无页面应用为什么还有这个待办。
- 设计核对：G1 是需求/规格确认门，headless 仍需要用户确认；`requirement_route` 在 G1 后把 headless 直接送到 `spec`，跳过原型/G2。G1 不能删，问题只是 flow 的 `on_pause` 选项静态写成“确认，进入原型”。
- 修复：`workbench/decisions.rs` 新增按项目类型规范化 G1 标签：headless 的 `approve` 显示“确认，进入规格复核”，有页面项目显示“确认，进入原型”；同时规范化 resolved/skipped 历史记录的 `options` 和 `answer.label`，只替换两个已知标签，不改选项 id、`answer.value`、状态、时间或审计历史。`open` 保存前调用，`all_decisions`/`load_decision` 读取时调用；因此新待办、已有 pending、列表/详情/history、resolve/skip 路径均一致。
- 验证：Rust 全量 **235 passed**（新增 `headless_g1_decision_label_matches_spec_route`，含 legacy pending、resolved history、headless 切回有页面）；重装 WebXUI 0.3.211 PID **6668**。真实 `zword` 的 `dec-89196d4074d5` 在验证期间已由用户提交为 resolved（pending=0），安装新版后其选项与 `answer.label` 都显示“确认，进入规格复核”，`answer.value=approve`；`D:\test` 两条 G1 历史仍显示“确认，进入原型”。未代为重提或修改用户决策。
- 边界：G1 仍会保留，只是文案按项目类型对齐；读取时规范化不写盘，用户提交时才会保存归一文案；历史 G1 标签跟随当前项目类型，审计状态/value 不变。

## 120. 无页面应用不配置默认入口 home（插件 ADR-0156）

- 问题：用户反馈 `zword` 的 spk 是无页面应用，却还配置了一个空的 `home`。核对：`zword` 为 `headless:true`、复杂项目，`webxui/pages/` 为空、`.webxui/project.json` 的 `app.entryPage` 为 `""`；但 `webxui/lib/entry-page.ts` 仍是 `ENTRY_PAGE = "home"`，`router.svelte.ts` 有 `raw || ENTRY_PAGE || "home"`，`App.svelte` 有 `pages[router.page] ?? pages.home`。已发布 0.1.0 spk 的 `payload/web/assets/index-DWT9Fqfi.js` 中可读到 ``||`home` `` 与 `cm.home`，无页面时显示“未找到页面：home”。
- 根因：`standard_project.rs` 的 `write_entry_page` 把空 `entryPage` 回退成 `"home"`；`ROUTER_SVELTE_TS`/`APP_SVELTE` 各自保留 home 兜底；复杂项目脚手架也写入 home 入口；`ensure_entry_page_support` 只升级不含 `ENTRY_PAGE` 的最旧 router，不处理当前带 home 兜底的模板。发布路径先由 `publish::normalize_meta` 把无页面项目的 `entryPage` 归一为空，随后 `prepare_build` 却回退写 home，导致无页面仍配置不存在的 home。
- 修复：`write_entry_page` 对空/缺失 `entryPage` 写 `ENTRY_PAGE = ""`；复杂项目脚手架写空入口，简单项目仍写 `"home"`。`ROUTER_SVELTE_TS` 改为 `raw || ENTRY_PAGE`；`APP_SVELTE` 改为 `pages[router.page]`，仅当路由非空且找不到页面时显示“未找到页面：<路由>”。`ensure_entry_page_support` 按逐字模板把旧 router（含最旧版与带 home 兜底版）和旧 App.svelte 升级为新模板，用户改写的文件不动；`zword` 源文件同步更新并提交 `e2a5aa4`。
- 验证：WebXUI Rust 定向 **17 passed**、全量 **236 passed**；分支构建 WebXUI 0.3.211 spk（14,270,464 B、sha256 `7cb4ea08...3390aa64`）并替换安装启动，PID **19440**，安装二进制与分支 `out/webxui.exe` 哈希一致。zword 重新发布任务 `bg-1798655734209-1` 完成，版本 **0.1.1**，新 spk sha256 `5f006272...8d5695f48`、`plugin verify` valid（15 files）；解包后前端 JS 中 `home` 出现 **0** 次，`ENTRY_PAGE`/`pages.home` 兜底消失；catalog 为 zword 0.1.1、`pending=null`，旧 0.1.0 保留历史。合并后 main 重建同源码 WebXUI spk（14,251,520 B、sha256 `981e8fda...6371ba3f`）并替换安装，PID **17856**，安装二进制与 main `out/webxui.exe` 哈希一致（`ccaf22e7...664aa42f`），zword 列表仍 `latest=0.1.1, pending=null`。
- 边界：无页面应用仍保留标准前端壳与 `ui.entry: index.html`，壳在没有页面时渲染为空；只有显式输入不存在的非空 hash 路由才提示“未找到页面”。自定义 router/App 模板不会被覆盖；启动时不批量改写历史项目源文件，发布构建会在提交快照中应用升级。

## 121. Windows 下 worktree 清理失败残留与开发完成补扫（插件 ADR-0157）

- 问题：用户截图 `zword\.worktrees\` 下仍有 `zword-req-0001-5`、`zword-req-0001-8` 两个 ticket 目录，需求已结束。核对：`git worktree list` 只有主工作区、`.git/worktrees` 为空、目录内无 `.git`；每个残留 31 个文件与对应 `ticket/zword-req-0001-5/-8` 分支 blob 哈希完全一致，分支均已是 `master` 祖先；当前无独占锁。`webxui.log` 在 17:18:48Z/18:00:52Z 记录 `git worktree remove ... Directory not empty`，执行记录 `exec-1ae47852f524`/`exec-1ae47b52f524` 的 `worktree_cleanup.reason=cleanup_error`、`worktree_removed=false`。同一数据里 `D:\test\.worktrees` 也有 5 个相同 `cleanup_error` 残留。
- 根因：`worktree.rs::cleanup_if_safe` 仅在 clean 且已合入后调用一次 `git worktree remove`；Windows 删除遇到短暂占用时 Git 可能已注销 worktree 却留下部分文件，函数直接返回错误并跳过 `git branch -d`。`finish_ticket` 只记 warning；`wb_dev_run` 全部完成时只写待发布记录，没有补扫。残留路径在 `.worktrees/` 内且无 `.git` 时，`git -C path status` 会解析到主仓库，旧清理逻辑无法识别 orphan，也无法自愈。
- 修复：`cleanup_if_safe` 区分注册 worktree 与已注销 orphan：注册路径仍要求 clean + 已合入；无 `.git` 的 orphan 只在 `<workspace>/.worktrees/` 下且分支已合入/不存在时清理。删除阶段 `git worktree remove` + 直接目录删除带 5 次退避重试（约 1.5s），成功后 `worktree prune`，路径消失才删本地 ticket 分支。`cleanup_worktree_for_session` 成功写 `worktree_removed=true` 并清 `cleanup_error`；`wb_dev_run` 在 `done:true` 时补扫本项目/effort（及可选 requirement）未清理项，结果写入任务结果 `worktree_cleanup`。
- 验证：WebXUI Rust 定向 `worktree::tests` **7 passed**、新增 `dev_run_completion_retries_leftover_worktree_cleanup` 通过、全量 **240 passed**（126.11 s）；分支构建 WebXUI 0.3.211 spk（14,251,520 B、sha256 `5841b245...802cf3dd`）并替换安装启动，PID **9416**，安装二进制与分支 `out/webxui.exe` 哈希一致（`94d44243...a3cab645`）。对真实 zword 触发 `wb_dev_run`（不传 requirement_id）任务 `bg-1798656368508-1` completed：ticket 5/8 两条 `cleanup.removed=true, branch_removed=true`，两个 `.worktrees` 目录与 `ticket/zword-req-0001-5/-8` 分支消失，执行记录 `worktree_removed=true`、`cleanup_error` 清空；zword `master` 仍 `e2a5aa4`、发布列表 `pending=null latest=0.1.1`。合并后 main 重建 WebXUI spk（14,233,088 B、sha256 `4e7267bf...3be087a6`）并替换安装，PID **6556**，安装二进制与 main `out/webxui.exe` 哈希一致（`be458e3d...c9cf2e3e`），zword 残留仍为空。
- 边界：长期占用仍可能使本次清理失败并记录 `cleanup_error`，等待下次补扫；orphan 已失去 `.git`、无法验证未提交改动，因此只允许清理受管 `.worktrees/` 且分支已合入/已不存在的目录；`D:\test` 的历史残留未自动处理，也未在本轮清理。

## 122. 无页面应用 manifest 不声明 ui，发布包移除 payload/web（插件 ADR-0158）

- 问题：用户指出 `zword 0.1.1` 仍不对——它是无页面应用，manifest 不应配置 `ui`。核对：`zword 0.1.1` spk manifest 为 `ui:{"entry":"index.html","type":"web"}`，工作区 `package/manifest.json` 同样有 `ui`；`webxui/pages/` 为空、`headless:true`。
- 根因：`standard_project.rs` 创建/准备 manifest 时只看 `index.html` 是否存在就写 `ui`，不区分无页面/headless；且宿主 `plugin-manager` 的 `manage/ops/bundle/manifest.rs` 在 manifest 无 `ui` 但包内有 `payload/web/` 时会自动补 `ui:{"type":"web"}`。只删源 manifest 的 `ui` 得到的 0.1.2 仍被宿主补回 `ui:{"type":"web"}`。
- 修复：`project_exposes_web_ui(root)` = 存在 `webxui/pages/*.svelte` 且 `.workbench/project.json` 的 `headless` 不为 true。脚手架/`prepare_build` 只有该判定为真且有 index.html 时才写 `ui`，否则移除。无页面项目的临时 `build.command` 被包进 wrapper：执行原构建命令后 `rm -rf package/payload/web`；`PREBUILT_BUILD_SH` 增加 `WEBXUI_NO_WEB_UI=1` 分支，QuickJS 预构建不再复制 web。`BuildGuard` 恢复 build.json 并删除临时脚本。zword 的 `package/manifest.json` 去掉 `ui`（`2f6444b`），README 同步说明（`87cb110`）。
- 验证：WebXUI Rust 定向 `standard_project` **20 passed**、全量 **243 passed**（134.33 s）；分支构建 WebXUI 0.3.211 spk（14,293,504 B、sha256 `aba7c9f1...935d62c4`）安装 PID **1348**，安装二进制与分支 `out` 一致（`047166cf...22f3a0fc`）。真实 zword 发布任务 `bg-1798657121999-1` completed，版本 **0.1.3**：spk **69,312,512 B**、sha256 `09cac570...163e240a`、`plugin verify` ok/files 12/signature valid；spk manifest 无 `ui` 键，tar 中 `payload/web/` 条目数 **0**；catalog index zword 0.1.3、发布列表 `total=4, pending=null, latest=0.1.3`。0.1.2 为中间失败版本（仅删源 ui，宿主自动补回）。合并后 main 重建 WebXUI spk（14,274,560 B、sha256 `dada9a77...8377c37f`）并替换安装，PID **9416**，安装二进制与 main `out/webxui.exe` 哈希一致（`b879c463...b9b65021`），zword 列表仍 `latest=0.1.3, pending=null`。
- 边界：本轮保留 `webxui/` 前端工程与本地构建链；自定义 `build.sh` 的本地直接构建仍可能产出 `package/payload/web`，发布路径由 wrapper 在 bundle 前移除；QuickJS 标准预构建路径跳过复制 web。有页面/简单项目继续保留 `ui` 与 Web 壳；未修改宿主 plugin-manager。

## 123. 发布详情页提交记录默认折叠（插件 ADR-0159）

- 问题：用户截图 `zword` 发布详情页把“发布提交（51）”全部平铺，页面很长；要求提交记录默认折叠、可点击展开。
- 修复：`workbench-details.mjs` 的 `renderReleaseDetail` 将提交区由 `section()` 改为原生 `<details class="wb-detail-section wb-release-commits">`，标题放进 `<summary class="wb-section-head wb-release-commits-toggle"><h3>…</h3></summary>`，提交 `ul` 放在 details 内且不设置 `open`；`workbench.css` 增加可点击指针、隐藏原生 marker、CSS 右箭头与 `[open]` 旋转/间距。已发布和待发布提交区都默认折叠。
- 验证：`node --check workbench-details.mjs` 通过；`workbench-ui-test.mjs` **54 tests passed**（新增折叠断言）；最小 DOM 桩执行 `renderReleaseDetail` 得到无 `open` 的 details、summary 标题与提交 ul。分支 WebXUI 0.3.211 spk（14,294,528 B、sha256 `d7ad67d0...d28a33c6`）安装 PID **2260**，安装 UI 文件与源 `workbench-details.mjs`/`workbench.css` 哈希一致。合并后 main 重建 WebXUI spk（14,275,584 B、sha256 `cb2efff6...bfb3472c`）并替换安装，PID **5980**，安装二进制与 main `out/webxui.exe` 哈希一致（`dfa1f7f9...aff4dff5`），安装 UI 文件仍与源一致。
- 边界：纯展示改动，不改发布数据/接口；折叠状态不持久化，切换详情后重新默认收起；附件、已完成票、未完成票等区块不折叠。

## 124. 工作台串行开发：同需求共享 worktree 和 Agent 会话（插件 ADR-0160）

- 需求：`webxui` 增加配置，支持串行开发，在同一个会话中处理同一需求的全部 ticket。
- 实现：新增布尔配置 `workbench.serial_development`（默认 `false`）；`Workbench::serial_development()` 每次读取活动配置，缺失/非法值回退 false 并记 warning。模板、`config.schema.json`（`type: bool`）与 README 同步。
- 调度：串行模式下 `dev_tick_for` 只处理票据顺序中的第一张未完成票，前一张有活动 execution、Agent 回合仍在运行/收尾、未 ready、blocked 或 failed/completed 时停止，不跳过后面的票；同一时刻只派一张。`ticket_start`/手动实施同样受第一张未完成票和共享会话占用门禁约束。
- 会话/worktree：`serial_session: true` 的 execution 共享同一 `session_id` 与 worktree；首张创建固定键 `serial-session`（项目级）或 `<effort>-serial-session` 的共享 worktree 与 session，后续每票仍各自保留 execution 记录和幂等键，首次派发用 `chat`，重试仍用 `retry_turn`。`execution_open` 持久化 `serial_session`。
- 收尾：有后续未完成票时 `finish_ticket` 保留共享 worktree/分支并返回 `worktree_cleanup.reason=serial_session_waiting`，不记清理 warning；全部票据完成后才 `cleanup_if_safe`，并把清理结果同步给同 session/同 worktree 的所有 execution。`cleanup_worktree_for_session` 按 session 找全部记录、一次清理、批量写回；`find_by_session` 稳定返回最新记录；串行同步只同步同 session 最新 execution；完成补扫按 session/worktree 去重。
- 验证：WebXUI Rust 全量 **245 passed / 0 failed**（跳过两个主分支基线同样失败的后台时序用例）；两个被跳过的用例单独运行各 **1 passed**。`workbench_config` 6 passed、串行相关 3 passed；`workbench-ui-test.mjs` **54 passed**；`node --check workbench-details.mjs` 通过；`--check-config` 好配置输出 `workbench.serial_development=true` 并退出 0，非布尔值退出 1。分支构建安装 WebXUI 0.3.211 spk 14,329,856 B、sha256 `8670932b...0a16745f`，PID **948**，安装二进制与分支 `out/webxui.exe` 一致（`1fe0bdad...83a974e6`）；安装模板/schema/提示词与源哈希一致。合并后 main 重建 spk **14,311,424 B**、sha256 `7cafc372...a0b6c28d`，PID **10168**，安装二进制与 main `out/webxui.exe` 一致（`0ab318fc...622f4fb4`），安装 config/schema、提示词和 UI 均与 main 源文件哈希一致。
- 边界：配置在实施前设置最清晰；中途切换只影响之后的新派发，已有 execution 重试沿用原会话/模式。串行记录中途关闭配置后仍保护其共享 worktree 到该 effort 全部完成。票据顺序按 deck 映射后的编号顺序严格推进，不绕过未 ready/失败票。本轮未修改宿主 agent、未做真实模型端到端票据运行。

## 125. headless/无页面项目本地构建跳过 pnpm（插件 ADR-0161）

- 问题：zword CI 执行 `sh build.sh zword 0.1.1 aarch64-unknown-linux-gnu` 在入口报 `WebXUI frontend build requires pnpm (Node.js)`；zword 是 `headless:true`、无 `webxui/pages/*.svelte` 的无页面项目，manifest 无 `ui`，但项目 `build.sh` 和 WebXUI 脚手架生成的默认 `build.sh` 仍无条件要求 pnpm/Vite。
- 修复：zword 与 WebXUI 标准工程 `build.sh` 先判定 Web UI：`WEBXUI_NO_WEB_UI=1`、项目 headless、或无页面时跳过前端 pnpm/Vite，移除 `package/payload/web`，继续 cargo（zword 还继续 `prepare_payload.py`）；有页面且非 headless 的项目保持原 pnpm/Vite 流程。标准生成脚本增加新版并保留旧版常量：`has_standard_build_script` 同时识别新旧，`ensure_scaffold` 自动升级旧标准脚本，自定义脚本不覆盖。同步 zword README、生成项目 README 和 WebXUI README。
- 验证：`standard_project` 20 passed；zword `sh -n` 通过；去 pnpm 的 PATH harness 验证无页面/headless/有页面 headless 均跳过并继续后续阶段，有页面非 headless 仍要求 pnpm（`WEBXUI_NO_WEB_UI=1` 可强制跳过）；真实 Windows 构建 `sh build.sh zword 0.1.1 x86_64-pc-windows-msvc`（`PYTHON=python` 指定真实 Python）退出 0，产出 `out/zword.exe`、引擎 payload 与 `prebuild.json`，无 `package/payload/web`。WebXUI 全量 245 passed/0 failed（跳过的两个后台时序用例为主分支基线既有问题，本轮未改）；分支 WebXUI 0.3.211 spk 14,333,440 B、sha256 `b1054ede...0319936a`，PID 16840。合并后 main 重建 spk **14,313,984 B**、sha256 `afb13196...6ea0b95a`，PID **9700**，安装二进制与 main `out/webxui.exe` 一致（`7e576041...2e7f6746`）。
- 边界：本改动不替代 cargo/交叉编译工具链，也不改上层 CI workflow；有页面的本地直接构建仍需 Node/pnpm。zword CI 的 aarch64 目标需由 CI 提供对应 cargo 工具链。

## 126. QuickJS 前端构建下沉 plugin-tools，template/WebXUI 共用（插件 ADR-0162）

- 需求：用户要求把 WebXUI 的 QuickJS 前端生产构建原样移到 `plugin-tools` crate，让 WebXUI、`template` core 与 CLI 共用同一实现；`plugin-tools`/`template` 覆盖七大平台（含 `armv7-unknown-linux-musleabihf`），WebXUI 自身平台清单另票。
- 实现：`plugins/webxui/src/frontend_build.rs` 与 `assets/{production-compiler.js,production-runtime.js,FRONTEND_PROVENANCE.md}` 移到 `tools/cli`；新增 `webxui_build`（标准/legacy `build.sh`、`PREBUILT_BUILD_SH`、无页面判定）和 `frontend_pack`（`FrontendMode::{Auto,QuickJs,Vite}`、`prepare_frontend`）。`build_project` 与 CLI `pack_plugin` 在构建循环前调用同一准备步骤，守卫恢复 `build.json`/临时脚本/临时前端目录；`BuiltPackage.frontend` 写入实际模式。`template.build` 增加 `frontend` 参数（默认 `auto`）并在顶层与各 package 返回实际模式；WebXUI `publish_app` 删除本地 QuickJS 与预构建注入，改为传 `frontend` 给 template 并读取响应（缺字段报升级 template core）；WebXUI `standard_project.rs` 复用 plugin-tools 的脚本契约，保留数据库/工具链/无页面 wrapper 等自身语义。
- 行为：`auto` 对标准脚本页面工程先 QuickJS，失败且进程 PATH 或 `build.json` env PATH 有 pnpm 才回退 Vite；无页面/headless 标准工程写 `WEBXUI_NO_WEB_UI=1` wrapper、不跑 QuickJS 只跑 cargo；`quickjs` 禁止回退，`vite` 保持原流程，非标准脚本在 `auto` 保持原 `build`。边界：QuickJS 编译器支持范围不变，第三方 npm import/Vite 特性仍需回退或报错，cargo 工具链仍必须存在。
- 七平台：发现 `rquickjs-sys 0.15.0` 缺少 armv7 musl 预生成绑定（只有 gnueabihf/gnueabi），因此在 `tools/cli/Cargo.toml` 仅对 `all(target_os=linux, target_arch=arm, target_env=musl)` 启用 `rquickjs` 的 `bindgen` 特性，其余六平台沿用上游绑定无需 libclang；`release.yml` Linux 构建依赖补 `libclang-dev`，三个 Cargo.lock 同步记录 bindgen/clang-sys。WSL Debian（rustc 1.98.1，仓库交叉工具链）对 plugin-tools 与 template 的 4 个 Linux 目标共 8 项 `cargo check --locked` 全通过；template 的 4 个 Linux 目标 `cargo build --release --locked` 全部链接成功（armv7 为 32 位 ARM EABI5 静态 ELF 2,501,524 B）。Windows 目标本机全量测试/构建通过；macOS 两目标因 Windows 无 Xcode SDK 未本机实编，待发布 CI 的 macOS runner 首次验证。
- 验证：plugin-tools 全量 **83 passed / 0 failed**（lib 34、build 36、template 13、bin/doc 0，含真实 cargo+假宿主的 QuickJS 页面/headless CLI 集成测试，构建 PATH 只给 cargo 与必需 shell 工具、无 pnpm/Node）；template 全量 **17 passed / 0 failed**（单元 11、core 6，含真实 template core 子进程 QuickJS 页面/headless 集成测试）；WebXUI **242 passed / 0 failed / 2 filtered**（两个基线时序用例单独运行各 1 passed；另一次全量偶发 `refine_sessions` 跨毫秒断言失败，单跑与重跑全量通过，该文件本轮未改；`standard_project` **18 passed**）。新增回退单测覆盖 QuickJS 失败时 pnpm 回退/禁止回退、无 pnpm 报错与 recipe env PATH 探测；新增 WebXUI template `frontend` 响应缺失测试与旧标准脚本升级/自定义脚本保留回归测试；CLI/template QuickJS 集成测试在 WSL Linux 主机也通过。真实 host `template.build`（更新的 template core 0.1.8，`auto`）：页面工程 `quickjs-host-project` 返回 `frontend:"quickjs"`，SPK 378,368 B、sha256 `e9d53c00300cd894af844a9057744e3faf2378bc2f27721bb24c0d3a118568ea`；headless/无页面工程 `quickjs-headless-project` 返回 `frontend:"quickjs"`，SPK 230,400 B、sha256 `6e1b0ef19932007fae1f93401d799f4e52025fcc1a80ae2f460853e783730e6e`，无 `payload/web`；两者 hook 日志都只走 `.webxui-prebuilt-build-*.sh` → cargo → `plugin bundle`，无 pnpm/Vite，`build.json` 恢复且无 `.webxui-*` 残留。新 plugin-tools release 二进制（hash `0ee36278...2ed929652`）`--help` 含 `--frontend`，对页面工程真实 CLI `--frontend quickjs` 构建退出 0、SPK 同上述 378,368 B 产物。
- 安装：工作树构建 template core 0.1.8 SPK **3,115,008 B**、sha256 `d34811cf...250bbec2`，安装二进制 hash `b775ebc4...d23e5cfc4` 与 `out/template.exe` 一致；WebXUI 0.3.211 SPK **12,842,496 B**、sha256 `5d03c6b2...d85bf5`，安装二进制 hash `38a8565c...84292d4e` 与 `out/webxui.exe` 一致，PID **11348**。合并后 main（`015be2a`）重建 template core SPK **3,116,032 B**、sha256 `460d344c...ae1f2f5`，安装二进制 hash 与 main `out/template.exe` 一致；WebXUI SPK **12,823,552 B**、sha256 `08c1b35f...1b26e5bb`，安装二进制 hash 与 main `out/webxui.exe` 一致，PID **17932**；main 构建的 template core 再次通过两个临时工程 `template.build`。WebXUI 的 `publish_app`/`publish_workspace` 经宿主 store 端到端发布未在本机执行（会写本地发布目录/catalog），其 template 契约由真实 `template.build` 与测试覆盖。

## 127. WebXUI 发布平台补齐 armv7（插件 ADR-0163）

- 需求：在 #246 完成 QuickJS 下沉 plugin-tools 后，给 WebXUI 自身平台清单新增 `armv7-unknown-linux-musleabihf`，支持七大平台并验证。核对发现 `plugins/webxui/.plugin.json` 只有六个平台，而 `standard_project.rs`/`publish.rs`/`workbench/release.rs`/`projects/app.js` 与 README 已是七平台；发布矩阵只读 `.plugin.json`，所以 WebXUI 一直没有 armv7 构建单元。
- 实现：`.plugin.json` 按 template 的顺序补上 armv7；`tools/cli/src/lib.rs` 把 `host_triple` 抽成纯函数 `host_triple_for(os, arch)` 并新增 `linux/arm → armv7-unknown-linux-musleabihf`；WebXUI 把 `publish_platform_host` 与 `workbench/release.rs::host_platform` 的重复映射合并为 `host_platform_for(os, arch)` 并补同一分支。新增 `host_triple_for_maps_known_hosts_to_release_triples`（tools/cli）、`plugin_platforms_match_the_publish_platform_table` 与 `host_platform_for_covers_seven_platforms_and_rejects_unknown`（WebXUI，平台集合与 `publish.rs::PLATFORMS` 对比并含 armv7、未知 OS/架构返回 None），更新 WebXUI README 的本地验证说明。未修改生成目录文件、未升级版本号、未改宿主/发布流程。
- 验证：Windows 本机工具链测试带 `--locked`：tools/cli 全量 **84 passed**（lib 35、build 36、template 13）、template **17 passed**（11+6）、WebXUI **244 passed / 0 failed / 2 filtered**（两个已知基线时序用例单跑各 1 passed）。`plugin-tools units --dir plugins/webxui` 输出七行含 armv7 单元。WSL Debian（rustc 1.98.1，仓库交叉工具链）对 WebXUI 的 armv7、x86_64-gnu、x86_64-musl、aarch64-musl 四个目标 `cargo check --locked` 全通过（首次 armv7/x86_64-gnu 因 rsproxy 504 下载超时失败，重跑通过）；WebXUI armv7 `cargo build --release --locked` 成功，产物 4,340,668 B、ELF 32-bit ARM EABI5 静态可执行；在 WSL 用从本分支构建的 Linux `plugin-tools` 实际打包出 `plugins/webxui/dist/webxui-0.3.211-armv7-unknown-linux-musleabihf.spk`，**9,967,616 B**、sha256 `c17570fd...24f1a8e3`，ARM 可执行 `out/webxui` sha256 `d6aa9c0d...e4fe7c68e17`，Windows `plugin verify` 返回 ok、platform armv7、files 294、unsigned（WSL 自带 `/usr/soft/svcd/plugin` 0.2.6 低于包要求 0.2.18，改用 Windows 宿主 `plugin.exe` 经 WSL interop 打包成功）。Windows 构建安装 WebXUI 0.3.211 SPK **12,855,808 B**、sha256 `e7525de7...19233adb9`，安装二进制 hash `339dacb5...531d775d` 与 `out/webxui.exe` 一致，PID **16136**。macOS 两目标本机无法实编（无 Xcode SDK），待发布 CI `macos-15` runner 验证；`refine_sessions` 跨毫秒偶发失败与 #246 记录一致、与本票无关。
- 合并后 main（`96cab6f`）重建：plugin-tools release 二进制 hash `4bdf95c7...afd9f37b`；template core 0.1.8 SPK **3,116,032 B**、sha256 `5ffbfe89...030a6df5`，安装二进制 hash `d1f9b6fd...43ea69e7` 与 main `out/template.exe` 一致；WebXUI 0.3.211 SPK **12,836,864 B**、sha256 `ef11268e...456f1783`，安装二进制 hash `216142f7...2953ded1` 与 main `out/webxui.exe` 一致，PID **2716**。
- 边界：本票只声明平台并补本机推导/验证，不发布新版本、不手改 `docs/plugins.md`/`docs/index.json`；WebXUI 仍依赖宿主 `plugin bundle`/模板 core，macOS 本机验证缺口留给发布 CI。

## 128. 七牛预构建包镜像通用 Skill 与工具（插件 ADR-0164）

- 需求：用户指出把预构建包上传七牛是通用逻辑，未来会有很多 SPK 使用该模式，要求提供一个上传 Skill 和相关工具，方便其它项目复用。现状是 zword/photocraft 各有一套 `upload_prebuild.py`（manifest/行为不同、逻辑重复），而 `.github/scripts/sync_qiniu.py` 只处理本仓库发布根目录的 `.spk` 镜像。
- 实现：新增 `skills/qiniu-prebuild/`：`SKILL.md`（使用手册/约束/CI 片段/回读/排障）、`scripts/qiniu_prebuild.py`（自包含 Python 3.8+ 工具，只依赖标准库，上传时才 import `qiniu`）、`scripts/test_qiniu_prebuild.py`（8 个测试，假 SDK）、`reference/prebuild.example.json`。工具支持通用 manifest（`prefix`/`version`/`files`，文件项可带 `sha256`/`size`/额外元数据并保留顶层元数据）与手工 `--prefix --version --files/--all`；输出 `<prefix>/<version>/` 资产、`SHA256SUMS`、`manifest.json`，上传前校验存在/大小/摘要，上传顺序资产→`SHA256SUMS`→`manifest.json`，传明确 MIME 并校验 HTTP 200/key；`--dry-run`/`--out-dir` 不要求凭据/SDK、不访问网络；凭据走 `QINIU_ACCESS_KEY`/`QINIU_SECRET_KEY`/`QINIU_BUCKET`，域名只经 `--domain`/`QINIU_DOMAIN` 用于打印回读地址。CI guardrail 加入该测试，README/docs/release/ADR-0164 同步；未迁移 zword/photocraft 既有脚本，未改发布根目录镜像。
- 验证：Windows Python 3.10.2 与 WSL Debian Python 3.11.2 运行 `python -m unittest -q test_qiniu_prebuild` 均 **8 tests OK**（约 0.6 s，不访问网络）；`python -m py_compile`、示例 JSON 解析、`git diff --check` 通过。按示例结构实际跑 `--dry-run`（计划 4 个对象、未上传）与 `--out-dir`（写出 4 个对象、manifest 的 `schema:1`/`prefix:prebuild/example/1.2.3/`/`version:1.2.3`/`tag:v1.2.3` 与计算摘要），退出码 0。`tools/check-vendor.py`、`tools/sdk-stdio-test.py`、`tools/ci` 的 `test_matrix` 通过；真实七牛上传未执行（无凭据/避免污染真实桶）。
- 边界：现有 zword/photocraft 专用上传脚本暂时保留（其后如需可另票迁移）；本工具不替代 `sync_qiniu.py` 的发布根目录/目录索引语义，不删除旧版本、不刷新 CDN，签名/凭据/存储桶策略由项目自行管理；仓库外共享技能目录 `D:\svcd\data\skills` 未在本票自动修改。

## 129. WebXUI 前后端模板独立选择与多后端（插件 ADR-0165）

- 需求：WebXUI 创建项目时前端与后端独立选择，默认 **Svelte + Rust**；本票同时接入 C 与 PowerShell 后端。`webxui-app-runtime` 归各语言 SDK（Rust 保留子 crate、C 新增 `webxui_app_runtime.h`、PowerShell 新增 `WebXuiAppRuntime.ps1`），不在模板侧重复实现；headless 过滤前端文件与前端提示词；Shell 暂不作为标准 WebXUI 后端。
- 实现：`templates/webxui/` 拆为 `common/prompts`、`frontends/svelte`、`backends/{rust,c,powershell}`；各前端/后端目录自带元数据、工程文件、提示词，C/PowerShell 的 `backend.json` 通过 `vendor` 引入 SDK 文件。`tools/cli/build.rs` 编译期嵌入这些目录及 vendor 内容，`plugin-tools::webxui_template` 提供两轴目录、公共/片段提示词、组合渲染与 `apply_webxui_project`；Rust 标准 `build.sh` 改为调用前端模板的 `webxui/build-frontend.sh`，旧脚本继续识别升级。WebXUI 的 `Project`/项目 meta/注册表/`wb_project_get` 改用 `frontend`/`backend`，`wb_project_templates` 返回两轴列表与默认项，`wb_project_create` 接受并校验两轴；headless 不写 `webxui/`、默认页、组件与 manifest `ui`；提示词按项目的 frontend/backend/headless 组合；项目页与工作台创建入口拆成两个下拉；`.wxui` 导出/导入保留 marker 两轴。C/PowerShell SDK 协议壳补内存 token、排队 `svcd.call`、忽略 response frame，并新增 ping/state/bootstrap runtime。
- 验证：Windows 本机 `cargo test --locked`：plugin-tools **90 passed**（41+36+13）、template **17 passed**（11+6）、WebXUI **252 passed / 0 failed / 2 filtered**（两个时序用例单跑各 **1 passed**）；`node scripts/workbench-ui-test.mjs` **55 tests passed**；`node --check` 通过；`python tools/sdk-stdio-test.py` 的 shell、pwsh、powershell、C 与两种 WebXUI runtime 测试全部通过（7 项输出）。
- 真实宿主（分支 `feat/webxui-template-select`）：重建并替换安装 template core 0.1.8（SPK **3,229,696 B**、sha256 `22fffce9…20ad6135`，安装二进制 `91b00373…0399b289` 与 `out/template.exe` 一致）与 WebXUI 0.3.211（SPK **13,035,008 B**、sha256 `240999a0…5df3653f`，安装二进制 `2d4d3f60…67c8e218` 与 `out/webxui.exe` 一致，PID **11220**）。`wb_project_templates` 返回 `frontends=[svelte]`、`backends=[c,powershell,rust]`、`defaults={frontend:svelte,backend:rust}`。实际创建 Svelte+Rust、Svelte+C、Svelte+PowerShell 及三后端 headless 共 6 个临时 complex 项目，并各调用一次 `publish_workspace` 到隔离的临时 local catalog：6 个任务全部 `completed`、`ok=true`；Rust 前端模式 `quickjs`，C/PowerShell `vite`；有页面产出 `payload/web/index.html`，headless 无 web payload；build.json 发布后恢复（C 保留项目显式 env）。6 个签名 SPK 均 `plugin verify` ok、signature valid、trusted、warnings 0（文件数：Rust page 5、C page 4、PowerShell page 6、Rust headless 1、C headless 1、PowerShell headless 3）；解包确认 Rust protocol 3、C/PowerShell protocol 1，有页面带 `ui`、headless 无 `ui`，PowerShell exec 为 `payload/bin/<id>.ps1` 且带 `payload/lib` 两个 SDK 脚本。解包后的 C/PowerShell 4 个真实产物另做 stdio 冒烟：ping、state save/load/get、bootstrap 均通过（5 个响应 + 1 个带 `turso.migrate` 的 `svcd.call`）。`wb_prompt_render` 实际渲染 `spec-complete` 时各后端注入自己的后端指南，正常项目带前端指南，headless 不带前端指南且拒绝 `prototype`。
- 合并后 main（`776728c`）：重建 plugin-tools release（sha256 `7efdbc81…3d7379d4`）、template core 0.1.8 SPK **3,232,256 B**（sha256 `33b10c78…c1337098`）与 WebXUI 0.3.211 SPK **13,019,648 B**（sha256 `4018c94f…3b7c4b17`）并替换安装；安装二进制 sha256 `cd6144da…2dd496f0`、`949e4203…b277f1dc` 分别与 main `out/template.exe`、`out/webxui.exe` 一致，WebXUI PID **6692**，宿主 `wb_project_templates` 仍返回 `frontends=[svelte]`、`backends=[c,powershell,rust]` 与默认 `svelte`/`rust`。
- 环境前提与边界：宿主服务进程 PATH 未包含 gcc 时 C 项目发布报 `template.build: sh exited 127`；在测试项目 `build.json` 的 `build.env["*"]` 配置 `PATH=D:\soft\mingw64\bin`、`CC=D:\soft\mingw64\bin\gcc.exe` 后发布成功，`prepare_build` 会保留该显式 env。有页面 C/PowerShell 构建需 Node/pnpm（`prepare_build` 自动合并发现的 node/pnpm 与 cargo 目录）；Rust 继续走 QuickJS 无 Node；headless 跳过前端且不要求 Node/pnpm。Shell 未接入，非 Svelte 前端不在本票范围。
- 清理：6 个临时项目登记通过 `wb_project_delete` 删除，临时 workspaces/catalog/解包目录/验证脚本已清理；未修改仓库外宿主的既有项目。

## 130. WebXUI 多后端模板审查修复（#250，ADR-0165）

- 背景：对 #249 做两轴 code review 后发现：`.wxui` 导入固定创建 simple、源码 ZIP 的 staging 丢失 headless，headless 导出会重新生成前端；C/PowerShell merge-patch 在缺失/非对象状态和嵌套对象下与 Rust 不一致；前端模板未校验 `frontend_root`；GLOSSARY/WebXUI README 仍写单 Rust/Svelte/Tailwind。
- 修复：`.wxui` 导出带 `headless`，headless 归档导入为 complex headless 项目并让导入 UI 进入 complex 视图，旧归档仍按 simple；源码 ZIP staging 显式传入项目 kind/frontend/backend/headless，且生成的源码说明按所选模板/headless 输出；C/PowerShell merge-patch 按 RFC 7396 归一 base 并递归处理对象、null 删除键，PowerShell 放开非对象 patch；`frontend_root` 必须存在于嵌入工程；`STANDARD_BUILD_SH` 改为从 Rust 后端模板编译期嵌入；build.rs 统一 LF 并给 `templates/webxui/**` 固化为 LF；GLOSSARY/WebXUI README/AGENTS 同步，明确 cross-env 只约束仓库插件构建脚本。
- 验证（修复分支）：plugin-tools **91 passed**（42+36+13）、template **17 passed**（11+6）、WebXUI **255 passed / 0 failed / 2 filtered**（两个时序用例单跑各 **1 passed**）、`workbench-ui-test.mjs` **56 passed**、`sdk-stdio-test.py` **7 项**通过；`node --check` 通过。分支重建安装 plugin-tools release `3d803479…f1965ee0`、template core 0.1.8 SPK **3,229,696 B**（sha256 `6b7776be…daae5368`，安装二进制 `1750b8f9…edd5bb01` 与 `out/template.exe` 一致）、WebXUI 0.3.211 SPK **13,074,432 B**（sha256 `7b3fd281…45bba757`，安装二进制 `b805b970…cfd8e961` 与 `out/webxui.exe` 一致），WebXUI PID **3408**。真实宿主创建 headless C complex 项目：`wb_project_export` 的 `content.headless=true`、无 `webxui/*` 文件；`export_source_zip` 的 blob 12 个文件，无 `webxui/`/`.workbench/`，说明文档无 Node/pnpm、包含 C 编译器与 `src/main.c`；临时项目登记与 `.scratch/review-fix` 已清理。
- 合并后 main（`4d9ace0`）：重建并安装 plugin-tools release `44c6479e…c35418a5`、template core 0.1.8 SPK **3,232,256 B**（sha256 `3f55a01e…d8171c0b`）、WebXUI 0.3.211 SPK **13,056,000 B**（sha256 `0df43f3c…93d69845`）；安装二进制 `a2806484…5b23285a`、`c5471c58…30386d1f` 分别与 main `out/template.exe`、`out/webxui.exe` 一致，WebXUI PID **12420**，宿主 `wb_project_templates` 仍返回两轴与默认 `svelte`/`rust`。
- 未改动：审查报告中属于基线判断建议的 build.rs/运行时校验重复、Svelte 脚手架常量与模板重复、裸字符串/转发包装未做结构性重构，保留为后续可选项；本次只修复文档标准硬违规、明确的规格缺陷与 Rust build.sh 漂移风险。

## 131. WebXUI 标准后端接入 plugin-tools QuickJS 前端预构建（#251，ADR-0166）

- 需求：用户要求 C/PowerShell 页面项目也支持用 plugin-tools 构建前端，同时继续支持有 Node 依赖的页面。
- 实现：`tools/cli/build.rs` 从模板收集标准后端 `build.sh` 生成白名单；`webxui_build` 用 `BuildScriptKind::{Current,Legacy,Custom}` 识别当前标准脚本、旧 Rust legacy 与自定义脚本。当前标准脚本走通用 `PREBUILT_BUILD_SH`：以 `WEBXUI_NO_WEB_UI=1` 调用原 `build.sh` 跳过前端步骤，再拷入 QuickJS 预构建前端或删除无页面 web payload；legacy Rust 保留 cargo 专用 wrapper。`frontend:auto` 对 Rust/C/PowerShell 都先 QuickJS，失败且 pnpm 可用时回退 Vite（支持 Node 依赖）；`quickjs` 禁止回退，`vite` 强制原路径，headless 不跑前端 helper。模板 `build.sh`/前端 helper 未改，已有 #249 项目继续可识别。
- 验证（Windows 分支）：plugin-tools **95 passed**（lib 45 + integration 37 + template 13；C 集成测试 Unix-only，Windows 下用真实宿主 C 发布验证）、template core **17 passed**（11+6）、WebXUI **255 passed / 0 failed / 2 filtered**（两个时序用例单跑各 **1 passed**）、UI **56 passed**、`sdk-stdio-test.py` **7 项**通过。新增单测覆盖三后端识别、C/PowerShell headless、QuickJS 失败回退/无 pnpm 报错/`quickjs` 禁止回退、显式 `vite` 保留 `build.json`、legacy wrapper；PowerShell CLI 集成测试在无 pnpm 构建 PATH 下通过。分支构建安装 plugin-tools release `cc3ea0cd…79c2d71c`、template core 0.1.8 SPK **3,236,864 B**（sha256 `9497e152…0542b701`，安装二进制 `8ab4d45d…860ad8f8` 与 `out/template.exe` 一致）、WebXUI 0.3.211 SPK **13,074,944 B**（sha256 `6e4fc35c…77a92214`，安装二进制 `ab2047c6…1c91382c` 与 `out/webxui.exe` 一致），WebXUI PID **2260**。真实宿主创建 Svelte+C 与 Svelte+PowerShell complex 页面项目并各 `publish_workspace` 到隔离临时 catalog：均 `ok=true`、`frontend:"quickjs"`、version `0.1.0`、约 2 s；web assets 为 `app.css/app.js/svelte-runtime.js`，`app.js` 含 `__WEBXUI_PRODUCTION_RUNTIME__`；SPK 分别 **318,976 B / 264,192 B**，`plugin verify` ok、files 5/7、signature valid、trusted、warnings 0；临时项目登记、catalog 与 `.scratch/quickjs-backends` 已清理。
- 边界：第三方 npm 依赖仍需 Vite/pnpm 回退（自动失败回退或显式 `frontend:vite`），QuickJS 不执行 npm 包；未做真实第三方 npm 依赖发布验证，回退决策由单测覆盖且 Vite 路径未改。直接执行 `sh build.sh` 仍需要 pnpm；各后端编译工具链要求不变；不接入 Shell，不改 WebXUI/template core 接口。
- 合并后 main（`0e25790`）：重建并安装 plugin-tools release `fab2b790…f1c65dea`、template core 0.1.8 SPK **3,239,424 B**（sha256 `9fa7efbe…dcd7b6a3`）、WebXUI 0.3.211 SPK **13,056,512 B**（sha256 `2d1f3b83…af2a0222`）；安装二进制 `b34a25a2…8d959fce`、`c7dfea66…023d21c4` 分别与 main `out/template.exe`、`out/webxui.exe` 一致，WebXUI PID **4728**，宿主模板目录仍返回 Svelte 前端与 Rust/C/PowerShell 后端。

## 132. WebXUI 手机主从布局与 Agent 移动端顶栏侧栏入口（#252，ADR-0167）

- 需求：WebXUI 移动端不能项目列表和主窗口上下同时显示，应打开先看列表、点击后看主窗口；Agent 移动端侧栏折叠图标要融入顶栏，不能悬浮，展开后的 `×` 不合适应换成面板图标。用户补充：Agent 展开图标应与当前 DSH 侧栏展开图标一致。
- 实现：WebXUI 手机默认只显示侧栏；`selectProject`/`selectSimpleGroup`/`selectComplex`/`selectPage`/`selectTable`/`newTable` 后进入主窗口；主窗口顶栏用“返回项目列表”按钮加面板左箭头返回，桌面保持 320px + 弹性主窗口左右布局；启动普通路径先列表，显式 `?file=` 深链直接进主窗口；移除冗余 `#tree-collapse`。Agent 用单一按钮在 `[data-agent-id="header"]` 与 `[data-agent-id="brand_row"]` 间移动，按钮使用 DSH `panel-left-outline` 同款几何（圆角面板 + 竖分隔线），不再 fixed，去掉 50px 顶栏左避让和 46px 侧栏顶部避让；给移动顶栏补 `flex:0 0 auto` 防止长消息压缩顶栏；图标表与 `iconSvg` 抽到 `agent-icons.js`（agent.js 9874→9811）。
- 自动化（分支）：WebXUI `workbench-ui-test.mjs` **57 passed**；Agent UI DOM 本轮新增的手机/桌面断言通过；Agent 全量 UI DOM 仍受 main 既有 `running state sync`、`md expected true` 基线失败影响（ADR-0034）；相关 JS `node --check` 通过；`size-lint --report` agent.js **9811**、agent-icons.js **74**，无新增违规文件。
- 真实宿主（分支）：WebXUI 0.3.211 PID **17808**、Agent 0.41.153 PID **6560**；390×844 与 1280×900 的 Edge CDP 10 项断言全部通过、无运行时错误：WebXUI 初始只显示 390px 项目列表，点击项目后只显示 390px 主窗口且返回按钮变为“返回项目列表”，返回列表并聚焦行；桌面 sidebar 320 + stage 960 并排；Agent 手机主视图按钮在 49px header 内、位置 static、使用 DSH panel-left 图标，展开后按钮移入品牌行且图标一致，暗色无边框透明底，桌面隐藏移动按钮。分支包：WebXUI SPK **13,074,432 B**（sha256 `480f9136…ad08e794`），Agent SPK **12,327,424 B**（sha256 `73603c14…ef7471a5`）。
- 边界：移动端一次只显示一栏是主从布局的代价；Agent 的 `subagent` 自动转后台仍是既有设计，不在本票处理；Android/iOS 真机未测，使用 Edge 移动视口模拟。
- 合并后 main（`27ddf46`）：重建并安装 WebXUI 0.3.211 SPK **13,056,000 B**（sha256 `a7f0486c…59934368`）、Agent 0.41.153 SPK **12,317,696 B**（sha256 `b0a6d998…8ed692ff`）；安装二进制 `c7dfea66…023d21c4`、`a9477abf…77976555` 分别与 main `out/webxui.exe`、`target/x86_64-pc-windows-msvc/release/agent.exe` 一致，WebXUI PID **18992**、Agent PID **3352**；安装后的 `agent-icons.js` 含 DSH panel-left 路径，WebXUI 安装资源含“返回项目列表”与 `.app.is-tree-collapsed .stage`。

## 133. Agent 后台任务数量按后台作业总数统一计算（#253，ADR-0168）

- 需求：用户反馈 Agent 顶栏“后台任务”数字与面板条目不一致；讨论确认口径为只统计后台 jobs（含已结束直到清空），主会话当前回合状态行单列不计数，数字始终为总数，运行中状态用圆点表示。
- 实现：新增 `plugins/agent/package/payload/web/agent-task-summary.js::summarizeBackgroundTasks(tasks, jobs)`；`updateHeaderControls()` 固定显示 `total`（jobs 长度），仅有运行中/停止中 jobs 时点亮运行中圆点；`renderMobileMoreMenu()` 复用同一汇总。弹窗继续显示主会话状态行和全部 jobs；未改变 subagent 作业的展示或后端接口。`agent.js` 9811→9809 行。
- 自动化（分支）：纯函数 `task-summary.test.mjs` 通过；目标 UI DOM 用例通过（主会话+2 jobs 角标 2 且有点、清空后变 1、已结束 job 角标 1 且无点、仅主会话角标 0 且无点但状态行仍在、移动端菜单“后台任务（2）”；既有 job popover/call jobs/job settled 通过）；相关 JS `node --check`、`git diff --check` 通过；`size-lint --report` agent.js 9809、agent-task-summary.js 20。完整套件仍有 main 既有基线失败（ADR-0034）。
- 真实宿主（分支）：Agent 0.41.153 PID **2212**；活动会话 `background_tasks` 为 `tasks=[]/jobs=[]/running_count=0`，页面角标 `0`、无圆点、弹窗 jobRows/statusRows 均 0 且显示“暂无后台任务”，新模块可加载，无运行时错误。分支 SPK **12,322,304 B**（sha256 `428eb54d…7b50407a`），安装二进制 `938be48d…09f32847`。
- 边界：已结束 jobs 在清空前继续计入；不隐藏 subagent 调用作业，也不改“子会话”计数；不改后端 `running_count` 字段。
- 合并后 main（`0195482`）：重建并安装 Agent 0.41.153 SPK **12,319,744 B**（sha256 `6e1b71bf…1d0ca872`）；安装二进制 `a9477abf…77976555` 与 main `target/x86_64-pc-windows-msvc/release/agent.exe` 一致（前端改动不改变二进制哈希），Agent PID **1920**；安装 `agent-task-summary.js` 含 `summarizeBackgroundTasks` 与 `total: jobList.length`。

## 134. WebXUI 移动端复杂项目列表、评论与四阶段页签（#254，ADR-0169）

- 需求：移动端复杂项目工作台的需求/原型/开发/发布几个列表出现横向滚动条；ticket 详情评论不要内部滚动、完整显示；编辑器调色板 SPK 组件页签保留并放到最后（用户先问是否删除，随后明确不删）；复杂项目四个阶段页签平分空间。
- 实现：≤720px 下四个工作台列表隐藏 thead/colgroup，`tbody` 改卡片网格，行/单元格块化并按 `data-label` 展示说明/状态/编号/类型/页面名/发布时间，`wb-table-wrap` 改 `overflow:visible`、表格 `min-width:0`，消除四个横向滚动条；`.wb-comments` 移除 `max-height`/`overflow` 让评论随详情页完整展开；工作台四阶段页签改 `repeat(4,minmax(0,1fr)) auto` 网格并隐藏 `.wb-tab-spacer`，四个页签等宽居中，待办按钮保留在右侧；桌面表格和 flex 页签不变。`workbench.html` 的 CSS 版本查询更新为 `0.3.211.4`。
- 编辑器源码：WebXUI 仓 `Palette.svelte` 的 `TABS` 只把 SPK 组件从第二项移到第五项，客户端/控制器/`ui-packs.ts`/宿主 API/后端 `ui_packs`、`ui_pack_install` 全部保留；源仓提交 `efbc918`，ADR-0032 与测试同步。插件侧用 `sync-editor.mjs` 同步构建，旧 `svelte-HNYupvOb.js` 换为 `svelte-v2Z6nXnW.js`，页签顺序为组件列表、插件、工作流、数据表、SPK 组件。WebXUI 插件 README 已同步说明。
- 自动验证：WebXUI 源码相关 Vitest **6 passed**、全量 **200 files / 1480 passed**、typecheck、`build:editor` 通过；插件 `workbench-ui-test.mjs` **58 passed**、相关 JS `node --check`、`git diff --check` 通过；WebXUI Rust 全量 **255 passed**，两个时序用例并行全量下超时、单独重跑各 **1 passed**（既有基线）。
- 真实宿主（分支）：WebXUI 0.3.211 PID **4624**；Edge CDP 9 项全部通过、无运行时错误：390×844 下四阶段页签均宽 **76.3px**（maxDelta 0）、无横向溢出；四个列表 wrapOverflow=visible、table min-width=0、wrapScrollWidth=wrapWidth=366、卡片行与标签可见；ticket 详情 4 条评论 maxHeight=none、overflow=visible、clientHeight=scrollHeight=4290，无内部滚动；1280 桌面表格 display=table/min-width=620px、thead 可见、wb-tabs 仍为 flex；编辑器调色板 5 页签且 SPK 最后，SPK 页签存在。分支包 WebXUI SPK **13,078,528 B**（sha256 `9dd1e6a8…b593c17f`），安装二进制 `3aecbcf3…4cd9d854` 与 out 一致。
- 边界：评论完整展开导致详情页更长，按用户要求保留；仅复杂项目工作台 ≤720px 列表改卡片/页签等宽，桌面布局不变；编辑器 SPK UI Pack 功能与后端能力不删除，仅调整调色板顺序；未对 Android/iOS 真机测试，使用 Edge 移动视口模拟。
- 合并后 main（`3bd86aa`）：重建并安装 WebXUI 0.3.211 SPK **13,060,096 B**（sha256 `83c3ddc9…a07ac6b6`）；安装二进制 `c7dfea66…023d21c4` 与 main `out/webxui.exe` 一致（仅前端 payload 改动），WebXUI PID **18856**；安装资源含无高度限制的 `.wb-comments`、四等分页签 CSS 与 `component,plugin,flow,table,spk` 编辑器页签顺序。WebXUI 源仓 `efbc918` 已推送。

## 135. Deck 地图完成态派生与已清理工作树中的文件打开（#255，ADR-0170）

- 需求：Agent 中 `test` 项目 deck 面板的需求列表里，同一需求的 spec 已完成但地图仍显示 `active`；ticket/地图/规格详情打开文件全部报错。
- 根因：活动会话 `session-1798586296811766405` 的会话工作区 `\\?\D:\test\.worktrees\todo-req-0001-5` 已被清理，而 Agent `resolve_file_path` 先 canonicalize 会话工作区、再处理显式 `workspace`，导致 deck 传来的已登记根 `D:/test` 也被拒绝；三个打开入口共用 `openFile` → `file_blob`。`map.md` 自身为 `active`、`spec.md` 为 `closed`、7 张实施票全 closed；DSH deck 关闭 spec 不写回 map，deck 面板此前只读取 map 自身状态。
- 实现：Agent `resolve_file_path` 在提供显式 `workspace` 时按原权限规则校验该根，不再要求旧会话工作树存在；无覆盖时仍报原有错误，越界/未登记根仍拒绝。Deck 模型新增 `mapStatusWithSpec` / `normalizeMapView`，同 effort 的 spec 为关闭状态时地图有效状态取 spec 状态，并用在统一列表、`mapViewFromSnapshot` 与本地 `map_tickets` 视图；不改写 `map.md` 或后端快照。
- 自动验证（分支）：Agent Rust **214 passed**；Deck Rust **84 + 4 passed**，`markdown.test.mjs`、`model.test.mjs` 通过，相关 JS `node --check`、`git diff --check` 通过。既有 deck UI DOM harness 前四场景通过后仍在既有「tracker worktree root」场景失败，基线文件重跑同样失败，非本次引入。
- 真实宿主（分支）：Agent 0.41.153 PID **2912**、deck 0.2.45 PID **14516**。已删除工作树的真实会话 + `workspace=D:/test` 调 `agent.file_blob` 成功打开 map.md/spec.md/01-state.md，`file_preview` 成功；未登记目录仍被拒绝。已安装 deck 面板 Edge CDP **9 项全部通过**、无运行时错误：需求列表地图/规格均为「已完成」，地图详情显示 `closed` 且无完成主操作；「查看地图详情」「查看规格正文」「打开原票」均发出正确 `D:/test/.scratch/todo-req-0001/...` 与 `workspace=D:/test` 的 `openFile`。`map.md` 未被改写（仍 active，mtime 04:45:49），`deck.snapshot` 仍返回 map=active/spec=closed。分支包：Agent SPK **12,320,256 B**（sha256 `1e08f3fd…cb5d1001`）、Deck SPK **4,506,624 B**（sha256 `120a62e7…7adc88ae`），安装二进制分别 `9d206a98…fd4fcbdf`、`d3676fc0…599938e9`。
- 边界：展示层派生而非写回，DSH deck 自己的面板与 `map.md` 原文仍可能显示地图自身状态；不恢复已删除 worktree，不放宽未登记目录访问；UI DOM harness 既有工作树场景失败另属基线，不影响本次真实面板验证。
- 合并后 main（`a192d96`）：重建并安装 Agent 0.41.153 SPK **12,319,744 B**（sha256 `851fb28b…75f6b10f`）、Deck 0.2.45 SPK **4,506,624 B**（sha256 `6149c2cd…48eba0c6`）；安装二进制 `326a40e7…5af5f64d`、`1f8d7eb5…af6155b9` 分别与 main target release 一致，Agent PID **11812**、Deck PID **4148**。main 安装后用同一已删除工作树会话调用 `agent.file_blob` 打开 map/spec/ticket 均 200，安装面板资源与分支验证文件哈希一致，`map.md` 未改写。

## 136. WebXUI 工作台待办抽屉全屏展开（#256，ADR-0171）

- 需求：用户要求“webxui待办要全屏展开”，确认目标是复杂项目工作台右上角“待办”打开的决策待办抽屉。
- 当前事实：真实 1280×900 下抽屉为右侧 440×900（`x=825`，带左边框和阴影），390×844 下已是 390×844 全视口；抽屉结构与 JS 开关/筛选/Escape/历史滚动分页均不依赖宽度。
- 实现：`workbench.css` 把 `.wb-todo-drawer` 改为全视口覆盖（`position: fixed; inset: 0; width: auto; max-width: none`），去掉 440px 宽度上限、左边框和阴影；保留 sticky 头部、待处理/历史筛选、空态、待办卡片、pending 角标、关闭按钮、Escape 与历史滚动分页。`workbench.html` 只更新 CSS 查询版本到 `0.3.211.5`，未改 DOM/JS；`workbench-ui-test.mjs` 补全屏 CSS 与保留控件断言并更新版本断言。
- 自动验证：`workbench-ui-test.mjs` **59 passed**，相关 JS `node --check`、`git diff --check` 通过；WebXUI Rust 全量 **255 passed**，两个并行时序用例全量下失败、单独重跑各 **1 passed**（既有基线）。
- 真实宿主（分支）：WebXUI 0.3.211 PID **14832**；Edge CDP 1280×900 与 390×844 共 **11 项全部通过**、无运行时错误。1280 内容视口 1265×900（15px 滚动条），抽屉矩形 `0,0,1265,900`，`width=1265px`、`maxWidth=none`、`borderLeftWidth=0px`、`boxShadow=none`；390 下 `0,0,390,844`。两尺寸均无横向溢出、头部 sticky、数量 `待处理 0 · 历史 8`；历史 tab 加载 8 条顶层历史决策可见；关闭按钮与 Escape 均可关闭并恢复 `aria-expanded=false`。分支 SPK **13,078,528 B**（sha256 `2c20e48f…da334d18`），安装二进制 `28eecd6f…55d1b09c` 与分支 target release 一致。
- 边界：全屏覆盖工作台内容视口，不含浏览器滚动条占位；桌面内容不设最大宽度，卡片铺满全宽（按用户要求）；移动端维持全视口并统一去掉侧边边框/阴影；未改 `test` 待办应用和后端接口。
- 合并后 main（`4d64e9d`）：重建并安装 WebXUI 0.3.211 SPK **13,060,096 B**（sha256 `a4ca657c…7039e0a3`），安装二进制 `c7dfea66…023d21c4` 与 main target release 一致，WebXUI PID **19028**；安装后的 `workbench.css`/`workbench.html` 与分支真实 Edge 验证版本哈希一致，含全屏规则与 `workbench.css?v=0.3.211.5`。

## 137. Deck 已完成 ticket 正文任务清单按已勾选显示（#257，ADR-0172）

- 需求：用户问已完成 ticket 的票内容 checkbox 为什么没有勾选；并追问开发中途更新进度是否也应更新。确认关闭票只改 `status`/`isOpen`，不改写 Markdown 正文，`test` 项目 7 张 closed ticket 正文各有 7–9 个 `- [ ]`、0 个 `- [x]`。
- 实现：`deck-markdown.js` 的 `parseList` / `renderBlocks` 增加并透传 `forceTaskChecked`，`renderMarkdown(source, options)` 在 true 时把任务项（含嵌套列表、引用块内列表）全部渲染为 `checked` 的禁用 checkbox；`deck-panel.js` 的 `markdownNode` 接受选项，ticket 详情正文仅在 `detail.isOpen === false` 时启用，评论/未完成票保持原文。不写回 Markdown，不改后端与其他入口。
- 自动验证：`markdown.test.mjs`、`model.test.mjs` 通过；Deck Rust **84 + 4 passed**；相关 JS `node --check`、`git diff --check` 通过；既有 deck UI DOM harness 的「tracker worktree root」失败仍是基线。
- 真实宿主（分支）：Deck 0.2.45 PID **18500**；Edge CDP **4 项全部通过**、无运行时错误：真实已完成 ticket `01-state.md` 正文 9 个 checkbox 全部 `checked` 且 `disabled`；临时 open fixture 正文 2 个 checkbox 保持原文 1 勾 1 不勾；临时 closed fixture 正文 3 个 checkbox 全勾、同票评论中的任务项仍不勾。临时 fixture 已删除。分支 SPK **4,506,624 B**（sha256 `00d9fd57…ea0f803a`），安装二进制 `a461c299…ecc2afa7` 与分支 target release 一致。
- 边界：只做展示层；票面 Markdown 仍为 `- [ ]`，其他直接读取 Markdown 的工具/DSH deck 面板仍看到原文；票重开后恢复原文显示；开发中途（票仍 open）不因进度字段、评论或状态变化自动改勾选，逐项进度需 Agent/开发者写 `- [x]`；评论清单不受影响。
- 合并后 main（`8bbeaba`）：重建并安装 Deck 0.2.45 SPK **4,506,624 B**（sha256 `0bc7d73b…f315f060`），安装二进制 `7ca9ff4e…d76c024e` 与 main target release 一致，Deck PID **19448**；安装后的 `deck-markdown.js`/`deck-panel.js` 与分支真实 Edge 验证版本哈希一致。

## 138. Deck 撤回已完成 ticket 正文强制全勾（#258，ADR-0173）

- 用户决定：撤掉 ADR-0172（#257）的“关闭即全部勾选”展示逻辑。原因是 ticket 状态不能证明正文每一条清单项都完成：关闭但只开发了部分、或 cancelled/wontfix 的票会被错误显示为全部完成；DSH 的 `## 进度` 区（percent+note）与 checkbox 无逐项映射。
- 实现：删除 `deck-markdown.js` 的 `forceTaskChecked` 选项及 `parseList` / `renderBlocks` 透传；`deck-panel.js` 的 `markdownNode` 去掉选项，ticket 详情正文恢复 `markdownNode(detail.body)`，不再按 `detail.isOpen` 强制 checkbox。保留禁用 tag、进度区 Markdown 显示和票级“已完成”对勾；不改票面、后端、进度能力或开发流程提示词。README 同步恢复，ADR-0172 标记 Superseded。
- 自动验证：`markdown.test.mjs`、`model.test.mjs` 通过；相关 JS `node --check`、`git diff --check` 通过；Deck Rust **84 + 4 passed**；代码与测试无 `forceTaskChecked` 残留。
- 真实宿主（分支）：Deck 0.2.45 PID **10700**；Edge CDP **3 项全部通过**、无运行时错误。`D:\test` 已完成 ticket `01-state.md` 正文 9 个 checkbox 全部未勾选；临时 closed fixture 正文保持 1 勾选 / 1 未勾选，且 `## 进度` 区 50% 记录可见。临时 fixture 已删除。分支 SPK **4,506,624 B**（sha256 `2dfa326f…ddca43e9`），安装二进制 `347be62e…81473622` 与分支 target release 一致。
- 边界：关闭票若正文未写 `- [x]` 会如实显示未勾选；逐项完成由 Agent/开发者写入 `- [x]`，本次不新增写入逻辑或改提示词；票级完成仍由绿色对勾/“已完成”状态体现。
- 合并后 main（`81c74de`）：重建并安装 Deck 0.2.45 SPK **4,506,624 B**（sha256 `968aa119…3decbfc7`），安装二进制 `7ca9ff4e…d76c024e` 与 main target release 一致，Deck PID **12012**；安装后的 `deck-markdown.js`/`deck-panel.js` 与分支真实 Edge 验证版本哈希完全一致。

## 139. Agent 会话切换保留主聊天历史位置（#259，ADR-0174）

- 需求：在 Agent 会话里向上查看历史消息，切换到另一个会话后再切回，应继续停在之前的查看位置，并且切换过程不能先显示底部/尾部再跳到目标位置。
- 当前事实：主聊天使用虚拟列表；同一会话的 main/子会话/文件 tab 由 `tabScroll`/`fileScroll` 保存位置，但会话切换时 `applyState` 会强制 `followBottom=true` 并清空这些映射。`session_state` 只返回尾部消息窗口，更早历史需 `session_view` 分页；长回合会被拆成 continuation block（`userTurn: null`），原锚点的对象引用在重新加载后失效。
- 实现：`agent.js` 新增内存 `sessionScroll`，离开会话时保存主聊天 `{top, followBottom, anchor, layout, messagesOffset}`；切回时在首次绘制前按保存偏移预取更早历史（每页最多 80 条），再按锚点/布局同步恢复；`followBottom=true` 的会话仍回到底部。虚拟列表 key/锚点加入 `turnBlockIndex`，布局支持前缀复用；滚动/锚点/预取辅助提取到 `agent-scroll-state.js`。只影响主聊天，子会话/文件 tab 仍随会话切换关闭；不跨刷新持久化，不改后端接口、发送/流式输出、turn rail 或“回到底部”逻辑。
- 自动验证（分支）：`agent-scroll-state.test.mjs` 通过（continuation 锚点、布局前缀、捕获/恢复、历史分页与无操作边界）；相关 Node 测试、`node --check`、`git diff --check` 通过；`agent.js` 生产行数 **9809 → 9807**。headless Edge 新增「session mid-history round trip」「session paged history restore」与既有自动加载更早历史、滚动到底部、deep file tab scroll、轻量切换及 5 个 turn rail/older-history 场景通过。完整 `ui-dom.test.mjs` 在当前 main 基线同样先于 `runstate` 失败；`markdown preview`、`file tab scroll memory` 在 main 也单独失败（文件预览打开基线），与本次无关。
- 真实宿主（分支）：Agent 0.41.153 PID **12940**；Edge CDP **8 项全部通过**。A「5 保存失败路径…」底部 `698/698`，滚动到顶加载更早历史后 `scrollHeight=3118`（原尾部 1264），定位 `scrollTop=60`；切到 B「查询有哪些逆向工具」（`maxScroll=1481`、底部）再回 A，在人为延迟 600ms 的 `session_view(offset=0, limit=14)` 期间界面仍停留 B，随后恢复 `scrollTop=60`、`scrollHeight=3118`、更早内容可见、回到底部按钮可见且不在底部。A 回到底部后再切走/切回仍为 `698/698` 且按钮隐藏。页面无脚本异常；唯一 404 为宿主既有 `favicon.ico`。分支 SPK **12,336,128 B**（sha256 `e48d28f2…b4772b99`），安装二进制 `019bf48f…83ac02d3` 与分支 target release 一致，安装后的 `agent.js`/`agent-scroll-state.js` 与分支源文件哈希一致。
- 边界：只保留页面内存中的主聊天位置，不跨刷新/重启；底部会话恢复后继续跟随最新底部（不再保留之前加载的更早窗口）；离开期间历史被回退/改写导致锚点/布局不匹配时按 top 回退，不修改历史内容。
- 合并后 main（`f53edfa`）：重建并安装 Agent 0.41.153 SPK **12,326,400 B**（sha256 `63c01940…3debc933`），安装二进制 `326a40e7…5af5f64d` 与 main target release 一致，Agent PID **10152**；安装后的 `agent.js`/`agent-scroll-state.js`/`index.html` 与 main 源文件哈希一致。main 安装后再次运行同一真实宿主 Edge 8 项检查全部通过，唯一 404 仍为 `favicon.ico`，活动会话仍为原来的 `session-1798586296811766405`。
- 已撤回：用户反馈滚动卡顿并要求还原上次更改，见 §140 / ADR-0175；恢复会话切换后回到消息底部的原行为。

## 140. Agent 撤回会话切换保留历史位置（#260，ADR-0175）

- 用户决定：上次改动安装后反馈“现在滚动感觉卡卡的”，随后明确要求“agent还原上次更改”。撤回 #259 / ADR-0174 的会话历史位置保持，不加保留新功能的折中补丁。
- 实现：将 `agent.js`、`ui-dom.test.mjs`、Agent README 恢复到 ADR-0174 之前的基线；删除 `agent-scroll-state.js` 与 `agent-scroll-state.test.mjs`。保留 ADR-0174 / §139 作为历史并标记 Superseded，新增 ADR-0175 记录撤回；不改后端、消息发送/流式输出、turn rail、同会话内文件/子会话 tab，不触碰 main 上用户的 zword / WebXUI 未提交文件或其他 worktree。
- 自动验证（分支）：`agent.js`、`ui-dom.test.mjs`、Agent README 与基线 `971f4a0` 对应文件 SHA-256 一致；相关 Agent Node 测试、`node --check`、`git diff --check` 通过；`plugins/agent` 无 `agent-scroll-state`、`sessionScroll`、`pendingSessionScroll` 引用。
- 真实宿主（分支）：Agent 0.41.153 PID **11816**；Edge 检查 5 项全部通过。长会话 A 定位 `scrollTop=60`、`scrollHeight=2434`，切到 B 再回 A 后回到 `scrollTop=1603` / `maxScroll=1603`、`scrollHeight=2169`、位于底部且按钮隐藏；资源中没有 `agent-scroll-state.js`，无页面脚本异常，活动会话恢复为 `session-1798562620331270203`。分支 SPK **12,328,960 B**（sha256 `05b4c17e…6cc5646a3`），安装二进制 `95572d9f…800a5da2` 与分支 target release 一致；安装后的 `agent.js` 与基线哈希一致，`agent-scroll-state.js` 不存在。
- 边界：恢复切换会话后回到消息底部的旧行为，不再保留之前的查看位置；历史 ADR/runbook 记录和原活动会话保留。
- 合并后 main（`23015d1`）：重建并安装 Agent 0.41.153 SPK **12,319,744 B**（sha256 `851fb28b…75f6b10f`，与改动前基线包一致），安装二进制 `326a40e7…5af5f64d` 与 main target release 一致，Agent PID **15660**；安装后的 `agent.js` 与 main 源文件哈希一致，`agent-scroll-state.js` 不存在。main 安装后再次运行同一 Edge 5 项检查全部通过，活动会话恢复为原值。

## 141. WebXUI 项目级自动审批（#261，ADR-0176）

- 需求：复杂项目可按项目开启 G1/G2/G4 流程门自动确认与 question 按 Agent 推荐答案自动回答；推荐缺失、非法或不完整转人工；工具审批沿用 Agent 现有开关和规则，不调用决策模型。设置存宿主侧项目注册记录，默认全关；简单项目不显示入口。
- 实现：`wb_project_auto_approval_get/set` 读写宿主 `workbench/projects.json` 中的项目设置；G1/G4 在 `wb_decisions_open` 包装层改 `rule/auto` 定案；G2 在 `wb_stage_check` 中经 Agent 空闲且无待办守卫后走现有构建、截图、PNG/hash、逐页确认与需求级快照；Agent question 新增可选 `recommendation: {selected:[...]}` 并透传会话索引与 pending；WebXUI 仅在当前阶段开启且全部题目推荐合法时自动定案，由 watcher 回写 Agent；工作台项目头部新增自动审批弹框。
- 生产发现并修复：一是 `main.rs` 漏把两个新能力加入 `workbench::CAPABILITIES` 路由表，导致宿主 manifest 有声明但插件拒绝调用；已补路由并加回归断言。二是 flow.on_pause 回调内同步调用 `flow_run_submit` 会与 flow 引擎互等，出现 Decision 已 resolved 但 run 仍暂停；自动门改为先落盘 resolved、再由后台任务短间隔重试提交，增加流提交重试单测，并在真实 WebXUI-owned flow 上验证 G1/G4 连续推进到 succeeded。
- 自动验证（分支）：WebXUI **268 passed**；Agent **221 passed**；`workbench-ui-test.mjs` **60 passed**；Agent question recommendation Node 测试通过；`size-lint` 无新增违例（`plugins/agent/src/plugin/tests.rs` 3934 行，仍低于 3936 基线；既有 5 条与 stale whitelist 不计入本次）；`git diff --check` 通过。
- 真实宿主（分支）：Agent 0.41.153 PID **12720**、WebXUI 0.3.211 PID **6744**；SPK：Agent **12,327,424 B**（sha256 `97d0eb23…a561a3f2`），WebXUI **13,228,032 B**（sha256 `db2e924e…880d9736`）；安装二进制与分支 target release 一致（Agent `55112e60…3a210c68`、WebXUI `7b869f82…0ba194f4`）。API 生产验证 **24/24**：设置默认全关与宿主持久化、工作区元数据不含设置、WebXUI-owned 合成 flow 的 G1/G4 自动定案并连续推进到 succeeded、真实 prototype execution 的 G2 自动构建/截图/快照、真实 Agent 推荐问题自动定案并由 watcher 回写、无推荐问题保持 pending 人工。浏览器生产验证 **9/9**：工作台弹框默认值、保存/重开、普通项目 G2 启用、headless 项目 G2 禁用并强制保存 false、无控制台异常。Agent UI **7/7**：真实待答问题只在推荐选项显示“推荐”徽标且不自动选中、无控制台异常。临时项目、Agent session、工作区与 flow 均清理；Agent 活动会话恢复为 `session-1798562620331270203`，`auto_approve` 保持 false。
- 合并后 main（`2db1eb2`）：重建并安装主分支 SPK：Agent **12,326,912 B**（sha256 `cade284c…d6fc08cb`）、WebXUI **13,209,600 B**（sha256 `106662a5…8f6715ab`），安装二进制与 main target release 一致（Agent `c8e897a8…5c1160a0`、WebXUI `3de2b118…a92b7fcc`），最终 PID Agent **12188**、WebXUI **16616**。main 安装后再次运行同一生产脚本：API **24/24**、工作台浏览器 **9/9**、Agent UI **7/7** 全部通过；G1/G4 真实 WebXUI-owned flow 到 succeeded、G2 真实构建/截图/快照、推荐问题自动回写与无推荐人工回退均再次通过。临时项目、Agent session、工作区、flow 与测试创建的 7 条后台任务记录已清理，无运行中任务；活动会话恢复为 `session-1798562620331270203`，`auto_approve` 仍为 false。

## 142. WebXUI 复杂项目 Agent 工具调用自动审批（#262，ADR-0177）

- 需求：在项目级自动审批设置中增加独立 `tools.auto_approve` 开关，默认关闭；开启后 WebXUI 在创建/复用自己发起的 Agent 会话时调用 Agent 已有 `session_set_options` 传 `auto_approve: true`。不改 Agent 全局 `auto_approve`、用户手工会话、工具安全规则、`read_only` 等权限模式，也不改 Agent `chat` 协议与 G1/G2/G4、question 自动审批。关闭时不下发 false，沿用 Agent 自身策略；因此已开启的会话不会因项目开关关闭而自动恢复人工审批，需在 Agent 侧修改。设置仍只存宿主 `workbench/projects.json`，不写工作区 `.workbench/project.json`。
- 实现：`store.rs` 的 version 1 设置新增 `tools.auto_approve`（缺省按 false），校验 tools 只允许该布尔字段；`wb_project_auto_approval_get/set`、`wb_project_get` 返回；manifest schema 更新。`agent.rs` 在 `wb_agent_execution_open` 复用已有执行记录或创建新会话后，如项目策略开启则调用 `session_set_options({session_id, auto_approve:true})`，失败返回错误；关闭时不调用。显式传入 `session_id` 时只接受同项目已有 WebXUI 执行记录引用的会话，外部 Agent 手工会话会被拒绝，避免项目策略写入用户手工会话。工作台自动审批弹框增加 `wb-auto-tools` checkbox，保存/重开读写该字段，并说明只影响 WebXUI 创建/复用的会话、不改 Agent 全局设置。
- 自动验证（分支）：定向 Rust 测试通过（设置默认/校验/持久化、execution_open 开关行为、会话设置接口失败回传、外部手工会话拒绝）；JS `node --check` 通过、`workbench-ui-test.mjs` **60 passed**；可执行的全量 WebXUI 单测 **268 passed**（`work_items_create_aggregate_and_manual_implement` 因本任务工作树路径较长导致其内部 `git worktree add` 检出长文件名触发 Windows 文件名过长，已显式 `--skip`）；`git diff --check` 通过；`size-lint` 无新增违例（仍为既有 5 条，含 stale whitelist 提示）。合并后在 main 上运行完整单测 **269 passed**，路径长度导致的失败已消除。
- 真实宿主（分支）：复核后重建的 WebXUI SPK **13,236,736 B**（sha256 `261a6cfd…06a019cf`），安装二进制与分支 release `347586ac…32932bad` 一致；Agent 无代码改动，保持 0.41.153 PID **12188**，WebXUI 0.3.211 PID **10952**。控制 API 生产验证 **26/26**：新复杂项目默认 `tools.auto_approve=false`、`wb_project_get` 返回、宿主注册表持久化、工作区元数据不含设置、非法类型被拒绝、开启后已有 execution 重新打开与新 execution 均使对应 Agent 会话 `session_auto_approve=true`、关闭后新会话不强制 true 且已有会话不被写回 false、显式复用同项目 WebXUI 会话成功、外部手工会话被拒绝且 `session_auto_approve` 保持 null、Agent 全局 `auto_approve=false` 与活动会话保持不变。浏览器生产验证 **9/9**：项目头部自动审批入口、弹框默认未勾选、说明文案、保存开启后宿主值为 true、重开回读、取消勾选保存为 false、再次重开为 false、无控制台/页面异常。临时项目、Agent 会话、工作区已清理；本任务验收开始时活动会话为 `session-1798724363358342104`，结束后保持不变，`auto_approve=false`。
- 合并后 main（`303f0b6`）：在 main 上重建并安装 WebXUI SPK **13,216,256 B**（sha256 `c5cd8476…97ae5eec`），安装二进制与 main release `0f70d5d9…7c584b28` 一致；Agent 无代码改动，保持 0.41.153 PID **12188**，WebXUI 0.3.211 PID **11800**。main 上完整 WebXUI 单测 **269 passed**、JS 工作台 UI **60 passed**，`git diff --check` 通过。安装 main 后再次运行同一生产脚本：控制 API **26/26**、浏览器 **9/9** 全部通过，覆盖默认关闭与持久化、非法类型拒绝、开启后新旧会话 `session_auto_approve=true`、关闭后新会话不强制 true 且已有会话不写回 false、显式复用同项目 WebXUI 会话成功、外部手工会话被拒绝且不改为自动审批、Agent 全局 `auto_approve=false` 与活动会话不变，以及弹框默认/保存/重开/取消和无控制台异常。临时项目、Agent 会话与工作区已清理；验收开始时活动会话为 `session-1798724363358342104`，结束后保持不变，`auto_approve=false`。

## 143. Agent question 长标签渲染与回合结束事件（#263，ADR-0178）

- 现场：`session-1798723715138704602` 的 `effect-declaration` 题目首个选项标签长 317–321 字符，超过 Agent 核心与前端 question 扩展的 300 字符上限；核心静默丢弃题目，前端回退原始 JSON 代码块，同一条消息的后续合法问题仍渲染为 Q1。题目因此从未进入 `pending_interactions`，模型连续多轮收不到回答。
- 解析器一致性：Agent 核心的选项 id 允许大写、`.`、`+`（已有 `version`/`0.2.0`、`changelog+comment` 用例），前端却复用题目 id 的紧缩 `SLUG`（仅小写/数字/`_`/`-`）；前端文本长度用 JS UTF-16 单元，核心用 Unicode 字符数。这会造成核心已接收、前端仍回退原始 JSON 的另一类不渲染。
- 事件事实：Agent 的 `publish_question_transition` 只在 `emit_transcript` 路径调用，普通回合结束的 `pump_run` 只发 `turn_done`/状态通知，不发 `agent.question.requested/resolved`；WebXUI 按 ADR-0029/0030 依赖 question 事件并只在打开/刷新待办页面时经 `wb_decisions_list` 对账，故用户不在待办页面时不会及时自动回答。真实宿主复验还发现：`interaction_check` 自动定案时先 `notify_wake`，watcher 抢先写入的 interaction_audit 会被随后保存的旧 execution 快照覆盖，自动回答成功但审计偶发丢失。
- 实现：Agent 核心 `interactions/question.rs` 与前端 `extensions/question/index.js` 的选项标签上限统一提到 **2000 字符**；前端拆分题目 id 与选项 id 校验，选项 id 允许首字符字母/数字、后续字母数字及 `_.+-`，文本长度按 Unicode 码点计数，和核心对齐；保留 16 KiB 单题 JSON 总量和其他校验。`question_events.rs` 抽出基于共享追踪器的事件计算函数，`pump_run` 在 transcript/index 刷新、Agent 置空闲后按 pending question 变化发布 requested/resolved，和 `emit_transcript` 共用去重追踪器，发布失败仅告警。WebXUI 不恢复 `interaction_check` 定时轮询；`interaction_check` 将 `notify_wake` 移到记录保存/广播之后，并在保存前重读最新 execution record、只更新 `updated_at_ms`，避免覆盖 watcher 审计。
- 自动验证（分支）：Agent 全量 Rust 单测 **225 passed**；question 扩展 Node 测试通过（321 字符标签解析、`0.2.0`/`changelog+comment`/`SpecOnly` 选项 id、emoji 码点长度、渲染为 `.agent-question` 且保留推荐徽标）；interaction-store Node 测试通过；WebXUI 可执行全量单测 **268 passed、1 failed**，失败项仍是工作树长路径导致 `work_items_create_aggregate_and_manual_implement` 内部 `git worktree add` 检出长文件名，合并到 main 后复验；`workbench-ui-test.mjs` **60 passed**；`git diff --check` 通过；`size-lint` 无新增违例（仍为既有 5 条）。`ui-dom.test.mjs` 在主线与分支均因既有的 `runstate`/`md` 断言失败，和 question 无关。
- 真实宿主（分支）：Agent 0.41.153 最终 SPK **12,329,472 B**（sha256 `6bdbcb98…dd675b3a`），安装二进制与分支 release `bc9f6ca7…ecbfd66c` 一致，Agent PID **18104**；Agent `question/index.js` 安装哈希与源码 `fe91b540…0a45f9bb` 一致。WebXUI 0.3.211 重建并安装后 SPK **13,235,200 B**（sha256 `aefa3a44…642b749f`），安装二进制与 release `ed57065c…22ed4159` 一致，WebXUI PID **7236**。真实模型输出 321 字符选项标签、带点号 `0.2.0` 选项 id 且带 recommendation 的 question：Agent 解析为 pending，WebXUI 日志收到 `agent.question.requested`，在未打开工作台页面的情况下自动回答 `per-tool`、execution `interaction_audit` 的 `applied=true`、Agent 回合收到 interaction response 并进入空闲，随后日志收到 `agent.question.resolved`；最终构建后 **19/19** 通过，此前修正唤醒/审计顺序后同一核心链路连续两次 **18/18** 也通过。浏览器验证该题渲染为 1 张 `.agent-question` 卡片、4 个选项（标签长度 321/11/10/15，含 `0.2.0` 选项 id）、321 字符标签完整显示、推荐徽标存在、无原始 JSON 代码块；过滤宿主 `/favicon.ico` 的固定 404 后无 console/page error。临时项目、Agent 会话与工作区已清理；活动会话保持 `session-1798724363358342104`，Agent 全局 `auto_approve=false`。
- 合并后 main（`ba70dda`）：main 上 Agent 全量 **225 passed**、WebXUI 全量 **269 passed**（工作树长路径失败消除）、question 扩展与 interaction-store Node 测试通过、工作台 UI **60 passed**、`git diff --check` 通过、`size-lint` 仍仅既有 5 条。重建安装 Agent 0.41.153 SPK **12,328,448 B**（sha256 `36caff46…a0cbbad7`），安装二进制与 main release `cd661904…d49196eb` 一致，Agent PID **5552**；WebXUI 0.3.211 SPK **13,216,256 B**（sha256 `23e4c919…e1674038`），安装二进制与 main release `7d5f4bf3…a665172f` 一致，WebXUI PID **15944**；Agent `question/index.js` 安装哈希与源码 `fe91b540…0a45f9bb` 一致。main 安装后再次运行同一真实宿主脚本 **19/19**：WebXUI 日志收到 `agent.question.requested`，未打开工作台页面时自动回答 321 字符选项标签且含 `0.2.0` 选项 id 的 4 选项 question，execution `interaction_audit.applied=true`，Agent 回合收到 interaction response 并空闲，随后日志收到 `agent.question.resolved`；浏览器渲染为 `.agent-question` 卡片、4 个选项标签长度 321/11/10/15、推荐徽标存在、无原始 JSON 代码块，过滤宿主 `/favicon.ico` 固定 404 后无 console/page error。临时项目、Agent 会话、工作区已清理；活动会话保持 `session-1798724363358342104`，Agent 全局 `auto_approve=false`。

## 144. WebXUI 项目设置收口与无页面原型入口（#264，ADR-0179）

- 背景：工作台头部“自动审批”只编辑 G1/G2/G4、question 阶段与工具调用自动审批，而“快速交付”（`skip_review`）在工作台创建表单、主应用复杂项目创建表单和主应用重命名弹框各有一份，创建后编辑入口分散；原型需求下拉框在无需求时把“请先创建需求”当作 `<option>`，headless 项目也仍渲染原型页签与选择器。现场 GridCraft 登记为 `complex`、`headless=false`、`skip_review=true`，因自带 payload/WebASM UI、没有 `webxui/pages/*.svelte` 而在原型阶段失败。
- 实现：工作台头部入口改为“项目设置”，弹框统一管理自动审批、快速交付与无页面应用；保存时先按值变化调 `wb_project_rename` 写 `headless/skip_review`（历史空标题回退为项目 id），再调 `wb_project_auto_approval_set`；headless 勾选时禁用并清空 G2，模型与保存载荷都强制 G2=false；保存后刷新项目。两个创建表单移除“快速交付”，`projectCreateArgs` 不再发送 `skip_review`，新复杂项目默认 `skip_review=false`；主应用复杂项目重命名弹框只保留标题，项目设置统一到工作台。工作台与主应用都保留创建时的“无页面应用”。G2 规则只在 `autoApprovalSettings` 实现一次，原型入口策略集中在 `workbench-model.mjs` 的 `prototypeProjectMode`/`prototypeEntryPolicy`。
- 原型入口：复杂项目 headless 时隐藏“原型设计”页签、需求选择器和新增按钮，激活中的原型页签切回需求页；切回非 headless 恢复显示。非 headless 且无需求、无未归属原型时，需求选择器不再含占位 option，选择器与新增按钮隐藏，显示“去创建需求”和空态说明；点击切到需求页并打开新增需求编辑器，创建需求后恢复选择器。简单项目的原型面板保留“简单项目不进入原型阶段”说明与空态，隐藏选择器与新增按钮。切换到 headless 不删除已有 `webxui/pages` 文件。
- 配套修复：真实宿主会在插件 UI HTML 前注入 `<base href="/plugin-ui/webxui/<token>/">`；原 `writeHashProject` 用相对 `#project=…` 会把地址从 `workbench.html` 改到 token 根目录，刷新后进入项目页。现用 `new URL(next, location.href).href` 解析 hash 目标，独立工作台刷新可保持在当前项目；嵌入模式仍不写 hash。
- 边界：`headless`/`skip_review` 修改对之后启动或重启的 flow 生效，进行中的 flow 保留启动时输入快照；自动审批按当前项目策略在下一次检查生效。本节记录时未接入 Agent coding preset：当时 `session_new`、`chat`、`session_set_options` 不接受 preset 参数；该边界已由 §149 的 WebXUI 会话 `webxui` profile 取代，WebXUI 新会话不再要求用户手动切换全局预设。旧 §52/§545 与 §141/§142 中关于创建/重命名勾选项、自动审批入口的描述属于当时行为，当前以本节及 §149 为准。
- 自动验证（分支）：`workbench-ui-test.mjs` **64 passed**（新增项目设置、创建/重命名、原型入口策略与 hash-base 断言）；`node --check` 通过 `workbench.js`、`workbench-model.mjs`、`projects/app.js`；完整 WebXUI Rust 单测并行首跑 **267 passed、2 failed**（`dev_run_wakes_on_ticket_completion_before_fallback_interval`、`dev_ticket_retry_uses_retry_turn_instead_of_duplicate_chat` 两个后台时序用例），两项单独重跑均通过，`--test-threads=1` 全量 **269 passed**；`git diff --check` 通过；`size-lint` 无新增违例（仍为既有 5 条，含 stale whitelist 提示）。
- 真实宿主（分支）：最终重建安装 WebXUI 0.3.211 SPK **13,240,320 B**（sha256 `a46b4d1a…ff056eec`），安装二进制与分支 release `ff63618f…b31d5de2` 一致，WebXUI PID **15948**；Agent 无代码改动，保持 0.41.153 PID **5552**。Edge + Playwright 真实宿主验证 **24/24**：工作台创建表单无快速交付且新复杂项目 `skip_review=false`；项目设置初始默认值、回显、保存 headless+skip_review+G1/G4/question 阶段/工具自动审批，G2 勾选后被 headless 禁用清空，宿主 `wb_project_get`、工作区 `.workbench/project.json` 与刷新后页面均读回一致；激活中的原型页签保存后切回需求且页签隐藏，取消 headless 后恢复 G2 可编辑和原型页签；无需求时选择器/新增按钮隐藏且没有占位 option，“去创建需求”打开需求编辑器，创建需求后选择器恢复；主应用复杂项目创建弹框无快速交付、保留无页面应用，重命名弹框只有标题；无 console/page error 或非 favicon 请求失败。临时项目、Agent 会话与工作区已清理；活动会话保持 `session-1798724363358342104`，Agent 全局 `auto_approve=false`。
- 合并后 main（`bc8c232`）：main 上 WebXUI 可执行全量单测并行首跑 **268 passed、1 failed**（`dev_ticket_retry_uses_retry_turn_instead_of_duplicate_chat` 后台时序用例，单独重跑通过），`--test-threads=1` 全量 **269 passed**；工作台 UI **64 passed**、三个 JS 文件 `node --check` 通过、`git diff --check` 通过、`size-lint` 仍仅既有 5 条。重建安装 WebXUI 0.3.211 SPK **13,219,840 B**（sha256 `76429426…f8369880`），安装二进制与 main release `7d5f4bf3…a665172f` 一致，WebXUI PID **15424**；Agent 无代码改动，保持 0.41.153 PID **5552**。main 安装后运行同一 Edge + Playwright 脚本 **24/24**：项目设置默认值与保存/刷新读回、headless 隐藏与恢复原型入口、空需求“去创建需求”与需求创建后恢复、主应用创建/重命名弹框、G2 联动及无 console/page error 全部通过。临时项目、Agent 会话与工作区已清理；活动会话保持 `session-1798724363358342104`，Agent 全局 `auto_approve=false`。

## 145. WebXUI 自带 UI 模式保留 payload/WebASM 入口（#265，ADR-0180）

- 背景：§144 将 headless 当作“自带 payload/WebASM UI、无需 Svelte 原型”的方案，并写“自带 payload 不受影响”。核对发布代码发现该结论错误：`standard_project::prepare_build` 在 headless 时删除 manifest `ui` 并注入 no-UI wrapper，构建后执行 `rm -rf package/payload/web`；只要项目没有 `webxui/pages/*.svelte`，即使 headless=false，也会走该 wrapper。`frontend_pack` 对无页面工程同样走 no-web 预构建。GridCraft 的 WebASM 站按需求放在 `package/payload/web` 根并声明 `ui.entry=index.html`，因此不能用 headless 处理。
- 实现：新增复杂项目字段 `self_hosted_ui`（与 `headless` 互斥；同时为 true 由 API 拒绝；simple 项目 rename 也拒绝），保存到宿主项目注册记录与 `.workbench/project.json`，`.wxui` 保留字段。工作台“项目设置”增加“自带 UI”，勾选一个自动取消另一个；两者都禁用并强制 G2=false。`project.skips_prototype()`（headless 或 self_hosted_ui）统一用于 G1 后路由、进度、需求确认、G2 自动确认、失败恢复与 G1 文案；工作台隐藏原型页签，项目树隐藏 Svelte 页面分组，Svelte 原型页面保存/确认与 prototype 提示词对自带 UI 拒绝。
- 提示词：新增 5 个 `*-self-ui.md` 公共变体（需求、spec、完成核对、dev）与 3 个 backend `guidelines-self-ui.md`（Rust/C/PowerShell），组合时前端片段为空，并覆盖原后端指南“不要改成自定义构建脚本”的冲突；自带 UI 项目保留 `package/payload/web`、manifest `ui` 与构建/打包验收，不要求 Svelte 页面或 PageCodec。
- 打包：`frontend_pack` 对 `self_hosted_ui` 绕过 Svelte QuickJS/Vite，返回 `self-ui`；标准脚本项目将现有 `package/payload/web` 暂存后用 `PREBUILT_BUILD_SH`（`WEBXUI_NO_WEB_UI=1`）构建后端再恢复，缺少 `package/payload/web/index.html` 明确报错；自定义 `build.sh` 原样执行。`standard_project::prepare_build` 对自带 UI 保留 manifest `ui`、跳过 Svelte entry-page 与 no-UI wrapper，`sync_manifest_ui` 不再清掉其 UI，自带 UI 不安装内置 Svelte 组件库。`headless` 的无 UI 打包语义保持不变。
- 边界：直接执行标准 `sh build.sh` 仍按“无页面即无 UI”清理 web payload；需要直接构建保留或构建期生成 UI（如 GridCraft `prepare_payload.py`）时使用自定义 `build.sh`，WebXUI/plugin-tools 打包时会暂存并恢复构建前已有的 UI。G2 确认按用户选择跳过，不实现 WebASM 截图确认；进行中的 flow 需重启/续跑才使用新路由。旧 §144 的“自带 payload 不受影响”结论以本节为准，ADR-0179 已追加修订说明。
- 自动验证（分支）：WebXUI 完整 Rust 单测 `--test-threads=1` **274 passed**、工作台 UI **64 passed**、`node --check` 三个 JS 文件通过、`git diff --check` 通过、`size-lint` 仍仅既有 5 条；`tools/cli` 全量 **98 passed**（48 lib + 37 integration + 13 template）；template core **17 passed**（11 单测 + 6 集成）；新增自带 UI 注册/元数据、互斥、simple 拒绝、路由/进度、G2 自动确认跳过、提示词、`.wxui` 往返与打包 manifest/wrapper 单测。
- 构建产物（分支）：plugin-tools release **3,536,896 B**（sha256 `61a5d47c…34f84ab1`）；template core 0.1.8 SPK **3,262,464 B**（sha256 `55b5b2f8…31462239`），安装二进制 `c465716f…08fb6939` 与构建产物一致；WebXUI 0.3.211 SPK **13,244,928 B**（sha256 `daa3877d…a56030ba`），安装二进制 `919b1ff1…1f50a290` 与分支 release 一致，WebXUI PID **13916**；Agent 保持 0.41.153 PID **5552**。
- 真实宿主（分支）：Edge + Playwright **24/24**：创建表单不暴露自带 UI；项目设置默认、与无页面应用双向互斥、G2 禁用与清空、保存/宿主读回/工作区元数据/刷新读回一致；保存后原型页签隐藏并切回需求；`wb_requirement_route` 返回 `next:spec`、`self_hosted_ui:true`；`wb_progress_get` 的 `artifacts.prototype=true`；拒绝原型页面保存和 prototype 提示词；`spec-review` 使用自带 UI 提示词并保留 UI 路径；无 console/page error。`template.build(frontend=auto)` 对临时自带 UI 项目返回 `frontend:self-ui`，临时 SPK **694,272 B** 含 `payload/web/index.html`、`payload/web/assets/self-ui.js`，包内 manifest `ui.entry=index.html` 保留；源码 `build.json` 恢复、源码 payload 与 manifest `ui` 保留。测试临时项目位于仓库 `.scratch` 下，为隔离 Cargo workspace 在测试项目 `Cargo.toml` 追加空 `[workspace]`；临时项目、工作区、浏览器 profile 已清理；活动会话保持 `session-1798724363358342104`，Agent 全局 `auto_approve=false`。
- 合并后 main（`f9e81a4`）：main 上 WebXUI 完整单测 `--test-threads=1` **274 passed**、工作台 UI **64 passed**、`node --check` 通过；`tools/cli` 全量 **98 passed**、template core **17 passed**、`git diff --check` 通过、`size-lint` 仍仅既有 5 条。重建 plugin-tools release **3,536,896 B**（sha256 `e30e8ba8…373d86d6`）；template core 0.1.8 SPK **3,264,512 B**（sha256 `88a184d9…dae7defd`），安装二进制 `98ba8129…003967e4` 与 main 构建一致；WebXUI 0.3.211 SPK **13,225,984 B**（sha256 `b8f012a2…d2d55e54`），安装二进制 `bd899060…49f22140` 与 main release 一致，WebXUI PID **3324**；Agent 保持 0.41.153 PID **5552**。main 安装后重跑同一真实宿主脚本 **24/24**：设置互斥/保存/刷新读回、路由与 G2 跳过、提示词、原型入口拒绝、`template.build` 返回 `frontend:self-ui`、临时 SPK **694,272 B** 保留 `payload/web/index.html`/资源与 `ui.entry=index.html` 全部通过，无 console/page error。临时项目、工作区与浏览器 profile 已清理；活动会话保持 `session-1798724363358342104`，Agent 全局 `auto_approve=false`。

## 146. 工作台票据数值排序、串行消息回显、自带 UI 发布与 AI 恢复（#266，ADR-0181）

- 背景：用户报告四个问题：开发票列表出现 `#1,#10,#2`；串行开发后续票在 Agent 实时界面看不到 user 消息、刷新后才显示；GridCraft（`self_hosted_ui`）的 `publish_workspace`/`publish` 五次任务均报“项目没有可导出的页面”；失败待办选择“交给 AI 分析/修复后重试”后 Agent 无动作。
- 排序：`tickets_list` 原来按 `effort:id` 字符串排序；现保留 effort 分组，组内按 id 数值升序，非数字 id 稳定字典序回退。工作台直接使用返回顺序。
- 消息回显：Agent `pump_run` 原来只在 `interaction_responses` 非空时于 TurnStarted 推送 transcript；普通 `chat` 追加的 user 消息（包括 WebXUI 串行后续票）要等 `turn_done`/刷新。现所有 `retry=false` 的 chat 都在 TurnStarted 推送带 `running:true` 的权威 transcript；`retry_turn` 不刷新、不新增 user 消息。
- 发布：现场失败任务 `bg-1798733551988-3` 至 `bg-1798733687337-7` 的错误来自旧 `workspace_publish::assemble`→`publish::plan` 页面检查。`project_for_publish_workspace` 原来只匹配项目主工作区；串行 worktree（`.worktrees/gridcraft-req-0001-serial-session`）不是主工作区，必然落入旧装配。现解析支持 linked worktree（同 git common-dir / `.workbench/project.json` 项目 id）与显式 project_id；`publish_plan` workspace 分支命中已登记 complex 项目后走标准元数据计划；发布源码取传入 worktree，release/pending/上一版本/完成票据写回项目主工作区。manifest schema 补声明 `project_id`/`pending_id`/`packaging`/`frontend`/`platform`，标准分支透传 `frontend`。旧未登记工作区继续旧装配与 0 页检查。
- AI 恢复：`ai` 与 `retry` 原来都只重排队；普通重试因 execution `started_at_ms` 走 `retry_turn`，而交互回答回合把空串写入 `user_prompts` 最后一项，导致 Agent 报“没有可重试的用户输入”。现 `ai` 在对应 execution 写 `recovery_prompt`（含票据与失败原因），下一次派发强制新 `chat` 并在成功后清除；`retry` 保留 `retry_turn`，遇到无可重试输入时回退带当前票据 prompt 的 `chat`；Agent 改以持久化 user 消息数量判定是否可重试。
- 自动验证（分支）：WebXUI 完整 Rust 单测 `--test-threads=1` **282 passed**；Agent 完整单测 **227 passed**（含新增协议级 `ordinary_chat_pushes_turn_started_transcript_before_turn_done`，通过真实 `serve_on` 通知流断言普通 chat 在 `turn_done` 前推送含新 user 消息的 running transcript；新增空显示 prompt 的 `retry_turn` 回归）；工作台 UI **64 passed**；`node --check` 通过；`git diff --check` 通过；`size-lint` 无新增（仍为既有 5 条）。
- 双轴审查首轮问题的修复：混合数字/文本 id 按原串字典序回退并测试；recovery 字段清理与 Agent user 消息查询去重；recovery prompt 增加需求 id；AI 恢复找不到可写 execution 时明确报错；发布结果保留 `workspace` 为传入源码路径并新增 `releaseWorkspace`；新增注册 `self_hosted_ui` 项目 0 页发布计划路由测试。复核无剩余硬性/规格问题；dispatch 的 `(bool, String, &str)` 作为非阻塞判断性代码味道记录。
- 最终产物（分支）：Agent 0.41.153 SPK **12,331,008 B** sha256 `e1e97636…738a5db0`，安装二进制 `7e1d13bd…8f3e4520` 与分支构建一致，PID **15568**；WebXUI 0.3.211 SPK **13,301,760 B** sha256 `2a088cbc…8c809a44`，安装二进制 `12cb4b41…55a3f4ef` 与分支构建一致，PID **1468**。
- 真实宿主（分支）：GridCraft 只读 `wb_tickets_list` 返回 `1,2,3,4,5,6,7,8,9,10`；`publish_plan` 在主工作区（带/不带 id）和串行 worktree（带/不带 id）均 `ok=true, errors=[]`；worktree 的 `publish_workspace`/`publish` 均进入标准分支（composite 探测返回标准分支拒绝文案）。临时 0 页 `self_hosted_ui` 项目主工作区发布（`frontend:self-ui`，0.1.0）与 linked worktree 无 id 发布（0.1.1）均成功，release 写回主工作区，worktree 结果的 `workspace`=worktree、`releaseWorkspace`=主工作区，`gitHead` 与 worktree HEAD 一致；最终 SPK **696,320 B** `plugin verify` signature valid/trusted、files 4、warnings 0，含 `payload/web/index.html` 与 worktree marker，`wb_releases_list` total 2；临时项目/工作区/catalog/抽取目录/Agent 会话已清理。Agent UI（Edge/Playwright）第二次外部 `chat` 后 **23ms** 显示用户消息且 `session_running=true`（messages_total=3），取消后 idle，无 page/console error 或非 favicon 失败；测试会话删除并恢复活动会话 `session-1798731318571463203`。AI 恢复使用临时 headless complex 项目：失败待办创建前 Agent 会话 0 条 user 消息；选择 AI 后 `recovery_set=true`，真实 Agent 收到包含项目、需求 `req-0001`、票据与失败原因的 recovery 用户提示且 `running=true`；取消回合/flow run 并删除临时会话、项目、工作区后，活动会话与全局 `auto_approve=false` 保持不变。
- 合并后 main（`32f242f`）：WebXUI 完整单测 **282 passed**、Agent 完整单测 **227 passed**、UI **64 passed**、`git diff --check` 通过、`size-lint` 仍仅既有 5 条。main 重建 Agent SPK **12,330,496 B** sha256 `abee88a3…036d48a4`、安装二进制 `a23df62d…f38e34b4` 与 main 构建一致，PID **19472**；WebXUI SPK **13,283,328 B** sha256 `7ea1caf4…5ad94768`、安装二进制 `a148c0f2…7f93e4bb` 与 main 构建一致，PID **10344**。main 安装后重跑：GridCraft 票据顺序 `1..10` 与四种 `publish_plan` 均通过、worktree 发布路由进入标准分支；自带 UI 发布 **12/12**、Agent 实时消息 **10/10**（23ms，running=true）、AI 恢复 **8/8**（含真实 recovery 用户提示与运行回合）。临时项目/会话/worktree/catalog/运行任务为 0；活动会话保持 `session-1798731318571463203`，全局 `auto_approve=false`。

## 147. 项目质量检查设置、极速模式与重新启动流程自愈（#267，ADR-0182）

- 背景：项目设置中的“快速交付”实际绑定 `skip_review`（勾选=跳过完成核对与 code review），用户要求改名为“质量检查”、勾选=走 code review 与确认，不勾选=跳过；同时新增“极速模式”：按串行执行、直接使用 `/implement`、需求实施后直接建一张开发票进入开发，后续流程不变。
- 质量检查：仅改工作台项目设置界面与保存方向（`#wb-settings-quality-check` 勾选 = `!skip_review`），后端字段 `skip_review`、完成核对 flow、dev prompt code-review 指令不变；已有项目数据无需迁移。
- 极速模式：新增复杂项目字段 `fast_mode`（创建/重命名 API、项目注册表、`.workbench/project.json`）。`Project::skips_prototype()` 纳入 fast_mode，新增 `has_managed_frontend()` 供导出说明区分仍需 Node/pnpm 的标准 Svelte 前端。`wb_requirements_implement` 在 fast_mode 下确保 effort/map/spec/一张开发票存在（票标题/正文取需求，已有票不重复），直接以 `start_stage=development` 启动；`ticket_start`/`dev_tick_for` 用 `serial_development || fast_mode` 强制现有串行共享会话车道。工作台隐藏原型页签、禁用并清空 G2，项目头 meta 显示质量检查/极速模式；进度将极速模式的 requirement/spec 视为完成、prototype 视为跳过。
- 重新启动流程自愈（用户现场截图）：GridCraft `req-0001` 的票据 10 在 `doing`，execution `exec-8914d5f240ec` 为 failed、`dispatch_attempts=20`、`last_dispatch_error` 为 retry_turn 无输入，且无 pending Decision；`run-1798736601696-9` 从 development 重启后，`dev_run` 因该票据不可派发而立即停在 `开发阶段仍有未完成票据：10`。修复为：仅当用户显式实施/重新启动且 `start_stage=development` 时，对 `doing + failed/interrupted/cancelled` 且 Agent 能读取实时会话并确认空闲、无待审批/待交互的票据写入恢复提示、重排队为 todo 并提交，再启动 development；不信任 execution 文件里可能陈旧的 `session_running`/`session_pending`。清理空需求会话时保留已写入 recovery prompt 的恢复目标，其它空会话照常清理；不在每轮 dev_tick 自动重排，pending failure Decision 仍先由待办处理。该修复不自动修改用户现有 GridCraft 数据，部署后再次点击“重新启动流程”即可触发。会话记录已被外部删除时不自动重建。
- 验证结果（分支）：WebXUI Rust 全量 `--test-threads=1` **288 passed**（新增 6 项：fast_mode 项目往返/simple 拒绝、极速实施自动建票与 spec 正文、强制串行共享会话、已有独立 execution 重试不被改成串行、真实 effort 进度投影、孤儿票据恢复与空会话保留）；`workbench-ui-test.mjs` **64 passed**、`node --check`、manifest JSON、`git diff --check` 通过，`size-lint` 仍仅既有 5 条。分支构建 WebXUI 0.3.211 SPK **13,308,928 B**（sha256 `be5674bd…1c6dd472`），安装二进制 `467adb43…7df7b196` 与分支 `out/webxui.exe` 一致，WebXUI PID **20044**；Agent 无代码改动，保持 0.41.153 PID **19472**。Edge/Playwright 真实宿主 **28/28**：质量检查默认勾选/关闭保存/宿主与 `.workbench/project.json` 读回/刷新回显、项目头“跳过质量检查”与恢复“质量检查”、极速模式保存回显、勾选极速模式时禁用清空 G2、原型页签隐藏、需求行实施入口与无 console/page error。真实宿主极速实施 **15/15**：响应 `fast_mode=true`、`start_stage=development`、`ticket_created=true`，仅一张开发票且标题/正文取需求；`serial_session=true`、共享 `serial-session` worktree、全局 `serial_development=false`；进度 `current_stage=development` 且 `artifacts.spec=true`；真实 Agent transcript 含 `/implement` 与当前票据。真实宿主重启自愈 **12/12**：临时 execution 设为 failed 并保留用户截图同款 `last_dispatch_error`，同时故意保留陈旧 `session_running=true`/`session_pending=true`，Agent 实时空闲；重启响应 `requeued_stalled_tickets=["1"]`、不重复建票，流程 re-enter development，execution 以 `chat_recovery` 运行并清除待派发 recovery prompt，真实 Agent transcript 含“失败恢复”、票据 1 与原失败原因。验证后临时项目、流程、Agent 会话、workspace 与浏览器 profile 已清理；GridCraft 仅只读检查，未被本轮自动修改。
- 验证结果（合并后 main，`9b190da`）：main 上 WebXUI Rust 全量 `--test-threads=1` **288 passed / 0 failed**、`workbench-ui-test.mjs` **64 passed**、`node --check`、manifest JSON、`git diff --check` 通过，`size-lint` 仍仅既有 5 条。main 重建安装 WebXUI 0.3.211 SPK **13,284,864 B**（sha256 `e8357da8…d7ae382b`），安装二进制 `f8630f21…7e354f6f` 与 main `out/webxui.exe` 一致，WebXUI PID **16240**；Agent 无改动，保持 0.41.153 PID **19472**。main 安装后重跑真实宿主：UI **28/28**、极速实施 **15/15**（含 `serial_session=true`、共享串行 worktree、全局 serial=false、进度进入 development、真实 `/implement` 提示）、重启自愈 **12/12**（孤儿票据重排、真实 recovery chat 与原失败原因）。临时项目/流程/Agent 会话/workspace/浏览器 profile 已清理；活动运行 0、运行任务 0；临时验证结束时项目登记仅余用户原有 GridCraft/todo/zword/test；GridCraft 仍为 req-0001 `stopped_failed`、票据 10 `doing`、exec `exec-8914d5f240ec` failed 且无 pending Decision，本轮未自动修改；Agent 活动会话保持 `session-1798731318571463203`、`auto_approve=false`。

## 148. 串行开发门禁读取 Agent 实时会话状态（#268，ADR-0183）

- 背景：GridCraft 启用全局 `workbench.serial_development=true`。用户创建缺陷票 #11（`todo`、`ready=true`、无自己 execution）后点击“实施”，后端返回“串行开发会话仍被票据 10 占用或收尾，完成后再开始 11”。现场票据 10 的 execution 已是 `completed`、`worktree_removed=true`，但 JSON 仍残留 `session_running=true`；Agent 实时会话 `session-1798731318571463203` 为 `running=false`、无待审批/交互。
- 原因：`ensure_serial_start_allowed` 读取旧 execution 字段 `session_running`/`session_pending`，未调用已有的 Agent 实时状态检查，导致完成票据的陈旧字段阻塞下一票。
- 修复：新增 `ExecutionSessionState`（Idle/Busy/Missing/Unknown），串行门禁对其它记录按 `execution_active` 加实时 Agent 状态判断；Busy/Unknown 阻塞，Idle/Missing 放行；仍保持新票选择串行车道、旧 execution 保留记录模式，不修改用户现有 execution/配置。
- 验证结果（分支）：WebXUI Rust 全量 `--test-threads=1` **298 passed / 0 failed**（新增 10 项串行门禁实时状态回归，覆盖陈旧字段、缺 session_id/会话不存在（含 AgentHost 包装错误）、实时运行/待审批/待交互、通用 not found/字段异常与运行中 execution）；工作台 UI **64 passed**；`node --check`、`git diff --check`、manifest JSON 通过，`size-lint` 仍仅既有 5 条。分支构建 WebXUI 0.3.211 SPK **13,304,320 B**（sha256 `078438fb…59e3cf8f`），安装二进制 `995322b1…628a15a3` 与分支 `out/webxui.exe` 一致，WebXUI PID **19684**；Agent 保持 0.41.153 PID **19472**。真实宿主验证 **11/11**：活动配置 `serial_development=true`、`max_model_steps=0`；临时项目两张缺陷票，前一张 completed 且 JSON 残留 `session_running=true`、实时 Agent 会话空闲；后一张实施成功进入串行共享车道（`serial_session=true`、新会话），用户活动会话未切换。临时项目/execution/会话/workspace 已清理；GridCraft 仅只读检查、未自动修改。
- 验证结果（合并后 main，`9f90c51`）：main 上 WebXUI Rust 全量 `--test-threads=1` **298 passed / 0 failed**、工作台 UI **64 passed**、`node --check`、manifest JSON、`git diff --check` 通过，`size-lint` 仍仅既有 5 条。main 重建安装 WebXUI 0.3.211 SPK **13,283,840 B**（sha256 `7972ab6e…098e9d55`），安装二进制 `f3ef2746…f38e2cf2` 与 main `out/webxui.exe` 一致，WebXUI PID **15248**；Agent 保持 0.41.153 PID **19472**。main 安装后真实宿主串行门禁 **11/11**：全局串行开启，临时项目前一张缺陷票 completed 且 JSON 残留 `session_running=true`、实时会话空闲，后一张实施成功进入串行共享车道（`serial_session=true`、新会话），用户活动会话未切换。临时项目/execution/会话/workspace 已清理；活动运行/任务 0；GridCraft 票据 11 仍 `todo`、票据 10 execution 仍 completed+陈旧 `session_running=true`，未自动修改；用户刷新工作台再次点击“实施”即可。

## 149. WebXUI 专属 Agent 预设、缺陷分诊与问题事件闭环（#269，ADR-0184）

- 背景：手动点击缺陷 #11 的“实施”后，Agent 在面板提问；项目开启了 development 阶段 question 自动审批，Decision 同秒由 ai 按推荐解决，但手动实施路径没有为该 execution 启动 approval-watch，自动答案没有回写 Agent；用户在 Agent 面板手工回答后，Decision 仍保留自动推荐答案。缺陷票带 `needs-triage` 也能直接实施；WebXUI 会话没有专属顶层工具预设。
- 修复一（问题闭环）：host 事件收到审批/问题 requested 时，为对应 execution 幂等确保 `workbench.approval-watch`；自动答案经已有 watcher 回写。扩展 `agent.question.resolved` 对账：已 resolved 的 ai 自动 Decision 若与 transcript 手工 `interaction_responses` 不同，重开并以 human source 回填真实答案与 history。
- 修复二（缺陷分诊）：`wb_work_item_implement` 拒绝带 `needs-triage` 的 bug；新增 `wb_work_item_triage` 创建 `stage=triage` 主工作区会话（不建 worktree、不占开发车道、不把票据置 doing）。分诊提示只读分析，信息不足输出 `question`（该 stage 不参与自动审批）；确认可实施时通过 Deck 标签移除 `needs-triage`、加 `ready-for-agent` 并写 comment。`workbench.triage-followup` 幂等任务等待会话空闲且无未回答交互后，标签 ready 则自动调用内部实施入口，否则结束并保留标签等待人工重分诊。续跑期间重复点击实施被拒绝。
- 修复三（专属预设）：Agent 新增内置 `webxui`（「WebXUI 开发」）预设，复用 coding 内置工具，顶层恰好 16 个宿主工具（Deck 4：`deck_context`/`deck_issue_list`/`deck_issue_create`/`deck_issue_patch`；WebXUI 12：`publish_workspace`、`svelte_build`、`svelte_file_read`/`svelte_file_write`/`svelte_files_list`、`wb_dev_ticket_fail`/`wb_dev_ticket_finish`、`wb_project_get`、`wb_prototype_pages_list`/`wb_prototype_source_status`、`wb_requirements_get`、`wb_tickets_list`）。`session_new` 仅后台会话接受 `preset`，用预设构建独立 Core 并把 `tool_profile` 写入会话覆盖，不切全局 active preset；恢复/聊天续接按 profile 构建 Core。WebXUI `execution_open` 固定传 `preset:"webxui"`。长尾工具继续 `tools_search`，不改 `HOST_RESIDENT_TOOL_LIMIT=16`。
- 边界：旧手工 Agent 会话不自动换 profile；不改用户现有 GridCraft 数据、配置或会话；真实宿主验证用临时项目，验证后清理。
- 验证结果（分支）：Agent Rust 全量 **229 passed / 0 failed**；WebXUI Rust 全量 `--test-threads=1` **303 passed / 0 failed**；plugin-tools **98 passed**（48 lib + 37 integration + 13 template）；工作台 UI **65 passed**、`node --check`、manifest JSON、`git diff --check` 通过；`size-lint` 仍仅既有 5 条。新增回归覆盖：问题 requested 事件确保 `watch:{execution_id}` 并自动回写；AI 自动答案与 Agent transcript 手工回答不同时重开并以 human source 回填且重复对账幂等；needs-triage bug 实施拒绝；triage 主工作区/无 worktree/不占开发车道；pending 问题阻塞自动续跑；Agent 标记 ready 后自动实施；三处 manifest/能力 allowlist 一致；session preset 不切 active、profile 持久化与恢复；内置 webxui 16 项顶层工具与自定义覆盖。真实宿主首次调用发现新能力未进入 `workbench::CAPABILITIES` 路由 allowlist，已补齐并加入回归后重建复验。
- 分支产物：Agent 0.41.153 SPK **12,355,584 B**（sha256 `04fc7dcd…380908ba`），安装二进制 `160161f4…31e01e12` 与分支 release 一致，Agent PID **3624**；WebXUI 0.3.211 SPK **13,394,944 B**（sha256 `628de8a5…317d1653`），安装二进制 `bf92cb38…749579b4` 与分支 `out/webxui.exe` 一致，WebXUI PID **11064**。
- 真实宿主（分支，临时项目 `verify269proj`）：WebXUI 创建的问题执行会话 `session-1798744685102274200` 在 `session-meta.json` 持久化 `tool_profile=webxui`；该会话在提示明确禁用 `tools_search`/`tools_call` 时直接调用顶层 `webxui_wb_project_get` 并读回 `Verify269 / complex`，证明 WebXUI 预设热路径工具确实位于顶层。受控输出带推荐选项的 question 围栏后，执行 `exec-c23ee07a94f0` 的 `interaction_audit` 出现 `applied=true, selected=["local"]`，Decision `dec-e4f9072412c0` 为 `resolved / resolution.source=ai`，`watch:exec-c23ee07a94f0` 任务完成后 transcript 含 `interaction_responses` 自动回答；证明事件 watcher 回写闭环。真实缺陷分诊：临时项目 bug #1（`needs-triage,bug`）直接实施返回“需要先分诊”；`wb_work_item_triage` 创建 `stage=triage`、主工作区、`worktree_path=null` 的执行 `exec-150ad3a27b3a`，真实 Agent 使用 `webxui` profile 并直接调用顶层 `deck_issue_patch`；标签变为 `ready-for-agent,bug` 后，`triage-followup` 任务结果 `outcome=implemented`，triage execution `completed/implemented`，自动创建开发执行 `exec-dc1cb41d5c5c` 并派发到串行 worktree `.worktrees/verify269-unassigned-serial-session`（新会话 `session-1798745240573089902`），票据进入 doing。分诊期间“缺信息未 ready 则保留 needs-triage/不自动实施”和“pending 问题阻塞续跑”由 Rust 集成测试覆盖；AI 自动答案被 Agent 面板手工回答覆盖的对账由 Rust 回归覆盖。验证后已通过 `wb_project_delete` 清理临时项目、3 条 execution 与 3 个 Agent 会话，临时工作区删除；未修改用户 GridCraft/WordCraft 数据、配置或会话。真实宿主中 bug 分诊会话的 Deck 写工具仍需按项目工具自动审批策略批准；本次临时项目初始关闭 tools.auto_approve，批准后通过，正式项目按既有设置执行。
- 合并后 main（`5760af5`）：已快进合入并推送 `origin/main`。main 重建安装 Agent 0.41.153 SPK **12,346,368 B**（sha256 `3de199d8…f864759a`），安装二进制 `37d41bc5…6a24f999` 与 main release 一致，Agent PID **15532**；WebXUI 0.3.211 SPK **13,377,024 B**（sha256 `17dd04ef…d476fa9b`），安装二进制 `ec98d081…ad426155` 与 main `out/webxui.exe` 一致，WebXUI PID **14972**。
- 验证结果（合并后 main，`5760af5`）：main 上 WebXUI Rust 全量 `--test-threads=1` **303 passed / 0 failed**、工作台 UI **65 passed**、`node --check`、manifest JSON、`git diff --check` 通过，`size-lint` 仍仅既有 5 条。Agent Rust 全量首跑 **228 passed / 1 failed**：`interaction_questions_are_pending_by_session_and_answer_via_chat` 在 mock SSE/后台回合时序下 `pending_interactions` 偶尔未及时出现；单独重跑通过，且同一最终 Agent 代码（Agent 自 `22baa52` 起未再变）在分支全量 **229 passed**。最终 main 真实宿主 smoke（临时项目 `verify269main`）：受控 question 执行 `exec-c3308dacc6a2`（会话 `session-1798746758561003700`，`tool_profile=webxui`）直接调用顶层 `webxui_wb_project_get` 读回 `Verify269Main / complex`；自动推荐问题产生 `interaction_audit.applied=true, selected=["local"]`，Decision `dec-b7e4b62765fb` 为 `resolved/ai`，`watch:exec-c3308dacc6a2` 任务完成后 Agent transcript 收到自动回答。临时缺陷 #1（`needs-triage,bug`）直接实施被拒绝；`wb_work_item_triage` 创建 `exec-607d2738607e`（`stage=triage`、项目主工作区、`worktree_path=null`、无 `serial_session`、`tool_profile=webxui`），在项目 `tools.auto_approve=true` 下真实 Agent 完成分诊，标签变为 `ready-for-agent,bug`，`triage-followup` 任务 `outcome=implemented`，triage execution 为 `completed/implemented`，自动创建开发执行 `exec-c3bf0f167852`（`serial_session=true`、共享串行 worktree `.worktrees/verify269main-unassigned-serial-session`、新会话 `session-1798746777808623502`），票据进入 doing。验证后删除临时项目、3 条 execution 与 3 个 Agent 会话、临时工作区；用户 GridCraft/WordCraft 等 5 个原有项目、配置与会话未修改。用户当前已打开的旧工作台页面仍需刷新一次才能加载新的“分诊”按钮；已安装资源确认是新版（旧页面提交实施时后端返回需先分诊的明确错误）。
- 关闭 issue #269 并完成分支/worktree/临时产物清理。

- 双轴 code-review（固定点 docs `9b59217`，实现 `4f453bd`，修复 `40bd941`/`22baa52`）：Standards 首轮硬项已修复（`session_profile.rs` 补入 Agent README 模块地图与 ADR 关联代码；GLOSSARY 缺陷票可直接实施的说法改为分诊门禁并新增“缺陷分诊”词条）；Spec 首轮问题已修复（移除 triage 提示中 ADR 外的第三种标签分支；follow-up 在 Idle/会话缺失/超时/取消等所有未 ready 结束路径恢复 `needs-triage`；`session_fork` 使用源会话 profile Core；清理旧 §144 的 preset 矛盾；补 fast_mode 串行车道断言）。复核确认无剩余硬性/规格问题；保留非阻塞判断项：多处 resume Core 选择与门禁校验重复、任务字段以四元组传递、前端 triage 处理重复、内置预设知识仍分散在 presets/state 两处。最终分支全量：Agent **229 passed**、WebXUI **303 passed**；tools/cli **98 passed**、工作台 UI **65 passed**、`node --check`、manifest JSON、`git diff --check` 通过，`size-lint` 仍仅既有 5 条。

## 150. 分诊中状态与按钮反馈（#271，ADR-0184 修订）

- 背景：点击“分诊”后票据仍为 `todo`，`wb_tickets_list` 未返回后台 `triage-followup` 运行态，列表继续显示“分诊”按钮，看起来点击无效；后端重复请求实际已被拒绝。
- 实现：票据行新增 `triage_running`（按运行中的 `workbench.triage-followup` 任务判断）；列表在分诊中显示“分诊中”并隐藏分诊/实施按钮，详情页显示禁用的“分诊中…”及说明；任务结束且仍需分诊时恢复按钮。票据状态不提前改为 doing。
- 验证：分支 WebXUI Rust 全量 `--test-threads=1` **303 passed / 0 failed**、工作台 UI **65 passed**；main 重建并安装 WebXUI 0.3.211 后，宿主 `wb_tickets_list` / `wb_work_item_get` 返回 `triage_running`，分诊结束后为 `false`；运行中 `true` 与列表隐藏按钮、详情禁用由 Rust/UI 回归覆盖。

## 151. watcher 完成后新事件重启与运行中 execution 恢复（#272，ADR-0184 修订）

- 背景：WordCraft 缺陷 #2 的分诊会话先由用户 Agent 面板回答第一问，随后在 WebXUI 待办提交第二问。第二条 Decision `dec-5566744bf106` 已 `resolved/human`，但 Agent 仍 `pending_interactions=1`；`exec-e2138c959ad9` 的 `watch:exec-e2138c959ad9` 已在第一问后 `completed`，第二个提问事件复用了 Completed 幂等键，没有新 watcher。
- 修复：watcher 只复用运行中的任务；基础键被 Completed 占用时后续 watcher 使用 `watch:{execution_id}:{now_ms}`。回写 `agent.question` Decision 前先检查 Agent 是否仍有对应待回答交互，已无交互则本轮跳过；`recover_watches` 同时恢复 `open` 与 `running` execution。
- 验证：分支 WebXUI Rust 全量 **308 passed / 0 failed**、工作台 UI **65 passed**；main 安装 0.3.211 后真实宿主启动日志 `workbench watch recovery` 为 `exec-e2138c959ad9` 创建新一代 watcher `watch:exec-e2138c959ad9:1798748220677`，watcher 完成（rounds=11），Agent `pending_interactions` 从 1 降到 0、会话最终空闲；原 watcher 已完成的任务仍保留。该次 WebXUI 重启同时把旧 `triage-followup` 标为 `interrupted`，暴露出 #273。

## 152. 分诊续跑恢复与结束后会话收口（#273，ADR-0184 修订）

- 背景：真实宿主恢复后，旧 `workbench.triage-followup` 被 WebXUI 重启标记为 `interrupted`，自动续跑丢失；分诊会话仍是 Agent active 会话，且分诊按设计在主工作区运行、不建 worktree。用户继续在分诊会话实施，改动落在 WordCraft 主工作区；随后用户手动点实施，开发 execution 已完成、票据 `done`，分诊 execution 仍 `running`。
- 修复：`recover_watches` 为运行中的 triage execution 重新确保 followup 任务（Completed 用新一代键）；分诊收口时归档分诊会话，自动续跑成功且分诊会话为 active 时先切换到新开发会话再归档；失败只记 warning，不改分诊结果。续跑恢复遇到票据已非 `todo` 时复用已有开发 execution 并收口为 `completed/implemented`，无开发 execution 时收口为 `completed/already_handled`，不重复实施、不误报 `implement_failed`。
- 验证：分支 WebXUI Rust 全量 `--test-threads=1` **311 passed / 0 failed**、工作台 UI **65 passed**；main 安装 0.3.211（PID **15140**）后真实宿主恢复日志为 `exec-e2138c959ad9` 启动 `followup_task_id=bg-1798749275943-1`；followup 完成 `outcome=implemented`、`implementation.reused=true`，分诊 execution 为 `completed/implemented`，开发 execution 仍为已有 `exec-7eaceb4d31ef`（未重复创建），票据 2 保持 `done`；Agent 当前会话从分诊 `session-1798746864489590203` 切到开发 `session-1798748623344676304`，分诊会话已归档（`archived=true`、`active=false`）。用户主工作区既有提交 `4be3a06` 与未跟踪产物保留。
- 附带修复 WordCraft 发布构建：首次发布失败于 `template.build`——`prepare_payload.py` 未拿到 `WORDCRAFT_PREBUILD_BASE`，回退 GitHub release 被本机拒绝。WordCraft 仓提交 `4be3a06` 在未设置该环境变量时经宿主回环 API 从 `secret` 核心组 `qiniu` 只读取 `domain`（ak/sk 不落盘、不打印、不写日志），68 项 Python 脚本测试通过；真实构建日志显示从七牛镜像取回并校验 `wordcraft-web-0.22.0.zip` 与 Windows CLI，回退未再发生。重试发布任务 `bg-1798749303388-2` 完成，发布 `0.1.0`：catalog 包 `wordcraft-0.1.0-x86_64-pc-windows-msvc.spk` **258,460,160 B**（sha256 `569d5026d487e4b35e935b742be1d09e60590b341b02d8e325db17fda7c1ac07`），`releases/0.1.0.json` 已写入。

## 153. Agent flow 托管回合 worker（#276，ADR-0187）

- 范围：Agent 侧经 `svcd.call` 保留服务 `flow` 实现 `worker.register/claim/heartbeat/finish`；一个 WorkUnit 独占后台托管会话（复用同一 session、不切换 active、终态保留 transcript）；每个 Attempt 一个 turn，question/approval 以结构化 `needs_input` RequestGroup 上抛，回答后同 session 下一 turn；自动审批/推荐答案策略在 Agent worker（项目 `auto_approval` 数据 + `stage`），工作区安全写/项目 `tools.auto_approve`/操作员 grant/remember 自动批准，question 仅 recommended 阶段且全部有合法推荐时自动回答；SPK prompt 资源 `payload/prompts/<name>.md` 经 `prompt_resolve` 固定 `{plugin,name,version,sha256}` 并写 `data/prompts/...` pin 快照，缺失/版本/哈希/变量不符明确 `finish(failed)`，升级插件不影响旧 WorkUnit。公开能力新增 `managed_turn`（write，flow activity 绑定契约）、`prompt_resolve`、`managed_status`；受管会话在 `sessions_list` 标记 `managed=true`，直接 `chat`/`retry_turn`/`approve`/`cancel` 被拒绝。
- 恢复：本地 `data/managed-worker.json` 记 attempts；启动/会话失效把 running 动机记 interrupted，不自动重跑；flow 后续 Attempt 若 transcript 已有完整 final assistant，则直接恢复完成（不调用模型），否则原 session 起“恢复续跑”turn（不重发原始 prompt）；lease/取消用 `heartbeat` 的 `cancel_requested` 与 `finish(cancelled)` 收口。
- 验证（分支 `feat/276`，2027-01-02）：Agent 插件 `cargo test --offline --bin agent -- --test-threads=1` **240 passed / 0 failed**（新增 `managed::tests` 11 项，覆盖 prompt 固定/升级/失败、question/approval RequestGroup、回答幂等与同 session 下一 turn、自动审批/推荐策略、重启/租约过期/transcript 恢复、finish 重试/cancel、≥4 并发槽位/租约/心跳、active 会话回归与直接 chat 拒绝）；`cargo check --offline` 通过；`node tools/size-lint.mjs` 仅剩 main 既有 5 条超限（本票新增/修改文件均在预算内）。未做真实宿主端到端与 WebXUI 接入/UI（#277–#279）。
- 本机 worktree 运行 cargo 需临时在 `plugins/agent/Cargo.toml` 加空 `[workspace]`（嵌套 git worktree 的 workspace 识别问题，验证后已还原，不进提交）；core 未改动，全量 core 测试中 2 项本机环境失败（exec `cmd /C ping` 退出 1、context notes 路径断言）不计入本票通过项。
- 产物/提交：见票 #276 与分支 `feat/276`；不合并、不推送。

## 154. WebXUI Flow Request 待办与 Agent 受管会话只读（#278，ADR-0189）

- 背景：plugin-manager operator Request HTTP 面已在 `333e18f0` 落地；WebXUI 工作台仍只从 `wb_decisions_list` 展示旧 Decision，flow 托管的待办没有 UI；Agent 受管会话虽然 API 拒绝直接 `chat`/`cancel`，前端仍渲染可点击的 question 卡片和输入区。
- 实现：工作台待办抽屉上方新增「Flow 请求」，以 operator HTTP 面全局查询/回答 `flow.requests.list/get/answer`，按 `run + group` 合并，打开组时拉全成员并逐个 GET，组状态 `open` 且所有成员 `pending` 才允许整组提交；`submission_id` 在同表单重试时复用；迟到/关闭/冲突刷新后提示。支持 question（含 Agent selected/freeText 与根 string schema）、approval、gate/通用 schema、recovery 四种命令与 `mark_success` 显式 `output`（`null` 合法）。旧 Decision 保留为「旧流程决策」区，供未迁移阶段使用。
- 同步：工作台顶栏新增全局「待办」入口与 `?todo=1` 自动打开；Agent 页面识别 `managed` 会话后只读输入/question 卡片，并提供「打开 Flow 待办」按钮（`POST /api/v1/plugins/webxui/ui-token` 后拼 `workbench.html?todo=1`）。直接 Agent 聊天与编辑器 refine 不变。（Agent 只读限制已由 #313/ADR-0217 放开：现在允许直接对话，question/approval 待办可在 Agent 会话内写回同一 flow RequestGroup，gate/recovery 仍走 WebXUI。）
- 验证（分支 `feat/278`）：WebXUI Rust 全量 **337 passed**、Agent Rust 全量 **243 passed**、请求逻辑/控制器 **20 passed**、工作台 UI **65 passed**、假宿主真实浏览器冒烟 **20/20**、release svcd 0.2.20 临时项目和 fixture journal 的真实浏览器 operator 查询/回答 **10/10**；WebXUI/Agent SPK 构建与 `plugin-tools check` 通过。`node tools/size-lint.mjs` 仍只剩 6 条既有超限，其中 `agent.js` 文件行数从 9809 净减到 9806；Agent UI 的全量 `ui-dom` 仍会在既有 `running state sync` 基线失败（新增 managed-session 只读/跳转用例在失败前通过）。完整真实宿主端到端与带认证登录态由 #279 验收；详见 ADR-0189 文末。

## 155. 缺陷列表直接实施（#301，ADR-0206）

- 背景：DeckCraft 的 `req-0001` 已完成，之后创建缺陷 #9 `deckcraft安装后启动失败`（`kind=bug`、`status=todo`、`effort=deckcraft-req-0001`、`blocked_by=[]`）。当前全链路 flow 只从需求启动，`wb_delivery_start` 按 `ensure_startable` 拒绝已完成需求；开发页只有票据列表，没有逐票实施入口。
- 实现：新增随包 flow `webxui.workbench.bugfix`（`package/workbench-flows/workbench.bugfix.json`），节点为 start → agent_prompt → policy → worktree → segments → dev → dev_commit → integrate → check → done；只做单缺陷开发与集成，不做 requirement/G1/G2/G4/build/publish。
- 入口：新增 `wb_bugfix_start {project_id, effort, ticket_id}`；只接受未完成 bug；不调用 `requirements::ensure_startable`，因此不检查关联需求是否完成；保留票据自身 `blocked_by`、活跃 delivery run、其他/同票活跃 bugfix run 的检查与幂等返回。启动前同步 flow 目录并登记 Agent 项目。
- 能力扩展：`wb_flow_dev_segments` 增加可选 `ticket_id` 只生成指定票；`wb_flow_delivery_check` 增加 `stage=ticket` 只校验指定票 `done`；`wb_tickets_list` 附加 `bugfix_active` / `bugfix_run_id`。`wb_bugfix_start` 不进入 Agent 预设的 16 个热路径工具。
- UI：开发页缺陷行新增“实施”按钮（仅未完成 bug）；活跃 run 期间按钮禁用并显示“实施中”，状态徽标临时显示实施中；点击调用 `wb_bugfix_start`、刷新并 toast。按钮不读取关联需求状态；普通实施票仍走需求级全链路 flow。
- 验证（分支 `feat/301`，2027-01-02）：WebXUI Rust 全量 `cargo test --offline -- --test-threads=1` **213 passed / 0 failed**（新增 10 项：已完成需求可实施、非 bug/已完成拒绝、blocked_by、活跃同票幂等、其他 bugfix busy、活跃 delivery busy、列表活跃投影、单票 segments、ticket 阶段校验、flow 结构）；`node scripts/workbench-ui-test.mjs` **52 passed**；`node --check`、manifest JSON、`flow.exe validate workbench.bugfix.json`、`git diff --check` 通过。
- 部署（2027-01-02）：WebXUI 0.3.212 SPK 构建、安装并启动成功（`plugin list` running）。安装后的二进制、`workbench.js`、`workbench-workitems.mjs`、`workbench-flows/workbench.bugfix.json` 与分支源码 SHA-256 一致；安装 manifest 版本 0.3.212 且含 `wb_bugfix_start`；`flow.exe show webxui.workbench.bugfix` 已注册。
- 真实宿主页面：用真实 ui-token 打开 DeckCraft 开发页，缺陷 #9 行显示“实施中”，操作列是禁用的“实施中”按钮，无控制台异常（截图 `target/verify-301/deckcraft-bug-row.png`）。宿主存在真实活跃 run `run-1798891945713-4`（flow `webxui.workbench.bugfix`，12:12:25Z 创建，parked at `dev`，`dev` state=started，无 pending flow request）。该 run 在本次只读页面验证加载前已存在；脚本没有点击或取消它。入口启动与活跃态投影已在真实宿主验证；该 run 的完整修复/集成结果由用户继续观察，不作为本功能票的完成条件。
- `agent.managed_status` 进一步显示 `wu-run-1798891945713-4:dev:1` 的受管会话 `session-1798891947967130001` status=active，Agent 正在实际执行；本功能票不取消该 run。

## 156. 缺陷实施前轻型 triage（#303，ADR-0207）

- 背景：用户要求 bugfix 先 triage，且要轻型；#301 的直接 bugfix flow 从 worktree 直接进 dev。#9 在加入 triage 前已由 `run-1798891945713-4` 成功修复并关闭，本票不回溯。
- 实现：`webxui.workbench.bugfix` 增加 `triage_prompt`（新公共提示词 `delivery-triage`）、`triage`（主工作区、stage=triage、max_model_steps=32、无 gate 的 managed_turn）、`triage_commit`（wb_flow_main_commit）、`triage_check`（wb_flow_delivery_check stage=triage）；通过后才创建 worktree/进入 dev。`triage_check` 要求票未 done、已移除 `needs-triage`、已添加 `ready-for-agent`。
- 提示词：信息足够时用 `deck_issue_patch` 更新本票标签并写分诊结论，不改代码/不关票；信息不足时保留 `needs-triage` 并用 question 提问；不启动/取消 flow。`stage=triage` 不在 question 自动回答阶段，缺口必须人工回答。
- 入口/UI：`wb_bugfix_start` 不检查关联需求完成；仍保留 blocked_by、活跃 delivery/bugfix run 保护。`wb_tickets_list` 增加 `bugfix_stage`（来自 run 的 `parked_node`）；缺陷行活跃 triage 显示“分诊中”、活跃 dev 显示“实施中”，按钮在活跃态禁用；成功 toast 为“已启动缺陷分诊，通过后自动实施”。
- 模板/版本：`delivery-triage` 加入 common prompt 必需列表（6 个），`tools/cli` 模板必须列表/校验/测试同步；WebXUI 版本 0.3.213，README、REFERENCE、ADR-0206 后续修订同步。
- 验证（分支 `feat/303`，2027-01-02）：WebXUI Rust 全量 **216 passed / 0 failed**；plugin-tools lib **48 passed**；工作台 UI **52 passed**；`node --check`、manifest/changelog/flow JSON、`flow.exe validate`、`git diff --check` 通过。plugin-tools 两个 nested worktree Cargo 集成用例仍为 ADR-0190/#283 记录的既有环境限制失败。
- 部署：WebXUI 0.3.213 构建、安装并启动（running）；安装后的二进制、`workbench.js`、`workbench-workitems.mjs`、`workbench.bugfix.json` 与构建/源码 SHA-256 一致；安装 manifest 版本 0.3.213；flow 含 triage 节点；真实宿主 `wb_prompt_render delivery-triage` 渲染成功、无未替换变量。
- 真实宿主（临时项目 `verify303proj`）：创建信息明显不足的 bug #1 “verify303 软件打开后不能用”，页面点击“实施”后 before/after 截图显示“实施”→“分诊中”（按钮禁用、toast 出现，无 console error）。flow run `run-1798892992183-5` 停在 `parked_node=triage`：`triage_prompt` succeeded、`triage` state=started，`worktree`/`dev` 未创建；pending 是 triage 的工具审批而不是问题，因此本 run 尚未走到问题/ready 标签结论。标签门与自动继续 dev 由 Rust 测试覆盖。
- 清理：临时 run 已 cancel（cancelled）；临时项目从 WebXUI/Agent 注册表删除、workspace 移走、无 pending flow request。截图保留 `target/verify-303/before.png`、`after.png` 作为证据。真实 #9 已完成，不受影响。

## 157. WebXUI 默认工作区配置（#304，ADR-0208）

- 背景：用户要求 WebXUI 配置增加默认工作区地址；配置后新建项目未填写 workspace 时自动落在默认目录下。
- 配置：`workbench.default_workspace` 字符串，默认 `""`（未配置）；模板与 `package/config.schema.json` 增加字段，`WorkbenchConfig` 校验类型并 trim，空白等价未配置；`--check-config` summary 同时输出 `workbench.default_workspace`。
- 创建：`wb_project_create` 只在 `workspace` 缺省/null/空白时读取默认工作区；项目目录为 `<default_workspace>/<slug>-<8位hash>`，simple 与 complex 都适用；显式 workspace 优先且不读取默认配置；默认值非绝对路径或配置损坏时仅影响省略工作区的创建；未配置时保持原行为。
- 前端：创建表单 `#wb-workspace` 去掉 `required`，placeholder/提示说明留空使用默认工作区；`projectCreateArgs` 空白时省略 `workspace` 字段，非空仍校验绝对路径。其他 `store::create_project` 调用方（归档导入、selftest）行为不变。
- 版本与文档：WebXUI 0.3.214；README 配置表、ADR-0208、changelog 同步。
- 验证（分支 `feat/304`，2027-01-02）：WebXUI Rust 全量 **221 passed / 0 failed**；工作台 UI **52 passed**；`node --check`、JSON、flow validate、`git diff --check` 通过。
- 部署与真实宿主：构建安装 WebXUI 0.3.214（PID 2388，running）；安装的二进制、`workbench.html`、`workbench-model.mjs`、`config.schema.json` 与分支源码哈希一致；临时将活动配置的 `workbench.default_workspace` 指向 `target\verify-304\workspace-root` 后，真实 `wb_project_create` 不写 workspace 的 complex/simple 项目分别落到 `verify-304-default-e1e0d32b` / `verify-304-simple-47970289`，显式 workspace 仍落到指定目录；验证后临时项目删除、目录清理、活动配置按备份原字节恢复（哈希一致）。

## 158. 删除 WebXUI 项目时移除 Agent 项目登记（#305，ADR-0209）

- 背景：activity 化后 `wb_project_delete` 只删除工作台登记，Agent 面板仍残留 WebXUI 启动 flow 前 `project_open` 登记的项目；#283 前的旧实现曾级联删除会话与项目登记。
- 实现：新增 `workbench/agent_cleanup.rs`；删除 complex 项目登记后调用 `agent.projects_list`，按规范化工作区路径精确匹配 Agent 项目并调用 `agent.project_delete {name, delete_scratch:false}`；响应新增 `agent_cleanup {matched, removed, errors, sessions_kept:true}`，失败不阻塞删除，`note` 标明清理未完全成功。简单项目不触发 Agent 清理。
- 保留：Agent 会话、`.scratch`、工作区文件、deck 历史与 flow run 均不删除；需要停止的 flow 仍由操作员先取消。Agent 项目重新启动 flow 时会由 `agent.project_open` 幂等重建登记。
- UI：复杂项目删除确认与成功提示说明会移除 Agent 对应项目登记、保留会话与 `.scratch`；`agent_cleanup.errors` 非空时错误 toast。README、REFERENCE、ADR-0190 后续修订、ADR-0209、changelog 同步。
- 版本：WebXUI 0.3.215。
- 验证（分支 `feat/305`，2027-01-02）：WebXUI Rust 全量 **225 passed / 0 failed**；工作台 UI **52 passed**；`node --check`、JSON、flow validate、`git diff --check` 通过。
- 部署与真实宿主：构建安装 WebXUI 0.3.215（PID 20076，running）；安装的 `webxui.exe`、`projects/app.js` 与分支源码哈希一致；临时 complex 项目 `verify305proj` 经 `agent.project_open` 登记为 Agent 项目 `workspace` 后调用 `wb_project_delete`，响应 `agent_cleanup={matched:1, removed:["workspace"], errors:[], sessions_kept:true}`；WebXUI/Agent 列表均不再含该项目登记，工作区、`.scratch`、`.workbench/project.json` 保留；临时目录已清理。未在该临时项目创建 Agent 会话。

## 159. 主应用新建项目弹窗使用默认工作区（#306，ADR-0210）

- 背景：主应用「新建项目」弹窗对复杂项目留空工作区仍在前端报“复杂项目需要工作区绝对路径”，且 placeholder 固定为 `D:\work\my-app`；之前 #304 只改了工作台表单。
- 实现：`wb_project_templates` 响应增加 `default_workspace`（配置的绝对路径，未配置/读取失败/非绝对路径为空串）；主应用 `newProject` 弹窗用其设置工作区 placeholder，复杂项目留空不再前端拦截而是省略 `workspace` 提交给 `wb_project_create`；工作台 `loadProjectTemplates` 同步更新 `#wb-workspace` placeholder。
- 文档/版本：WebXUI 0.3.216；ADR-0210、README、manifest 描述、changelog 同步。
- 验证（分支 `feat/306`，2027-01-02）：WebXUI Rust 全量 **226 passed / 0 failed**；工作台 UI **52 passed**；`node --check`、JSON、flow validate、`git diff --check` 通过。
- 部署与真实宿主：构建安装 WebXUI 0.3.216（PID 11372，running）；安装的 `webxui.exe`、`projects/app.js`、`workbench.js` 与分支源码哈希一致；临时配置默认工作区为 `target\verify-306\workspace-root` 后，真实主应用弹窗 placeholder 显示该路径，复杂项目留空工作区提交后创建于 `verify-306-dialog-0f685796`（`.workbench/project.json` 存在），无 console error；临时项目已删除、目录清理、活动配置按备份原字节恢复（保留用户已设置的 `default_workspace=D:\learn\harmess_workspace\plugins\plugins`）。截图 `target/verify-306/dialog.png`。

## 160. 默认工作区目录直接使用项目名（#307，ADR-0211）

- 背景：用户创建 `PdfCraft` 后发现目录变成 `pdfcraft-6fe534ae`；#304 沿用了 simple 默认的 `<slug>-<8位hash>`，Agent 项目名又继承目录名。用户要求去掉防重后缀，重复创建直接报错。
- 实现：`workbench/store.rs` 的 `default_workspace_under` 改用 `workspace_dir_name(title)`：ASCII 字母数字小写、空格/符号折 `-`、中文等非 ASCII 保留、最长 60 字符、空回退 `project`、Windows 保留名追加 `-project`，不带 hash。目标目录已存在（已登记或未登记）时在创建/登记前报错 `默认工作区目录已存在：...`；重复创建同名项目也报错，不再返回已有项目。
- 保留：未配置默认工作区的 simple 用户目录仍为 `.webxui/projects/<slug>-<hash>`；显式 workspace 逻辑不变；现有项目（含运行中 delivery 的 `pdfcraft-6fe534ae`）不改名、不迁移。
- 版本/文档：WebXUI 0.3.217；ADR-0211、ADR-0208 后续修订、README、schema、changelog 同步。
- 验证（分支 `feat/307`，2027-01-02）：WebXUI Rust 全量 **229 passed / 0 failed**；工作台 UI **52 passed**；`node --check`、JSON、`git diff --check` 通过。
- 部署与真实宿主：构建安装 WebXUI 0.3.217（PID 19504，running）；安装的 `webxui.exe`、`config.schema.json` 与分支源码哈希一致；临时默认工作区下创建 `Verify 307` 得到 `workspace-root\verify-307`（无哈希），再次同名创建报 `默认工作区目录已存在`，未新增重复项目；现有 `PdfCraft` 工作区 `plugins\pdfcraft-6fe534ae` 保持不变，delivery run `run-1798898971209-6` 仍 parked/require；临时项目/目录已清理，活动配置恢复原字节。

## 161. 删除 WebXUI 项目时同步删除 Agent 会话（#308，ADR-0212）

- 背景：用户删除 WebXUI 项目后发现 Agent 仍保留大量会话并归入「未分组」；#305 只移除了 Agent 项目登记、保留了会话。本机现有 43 个未分组顶层会话来自已删除的 DeckCraft/GridCraft/WordCraft/zword/D:\test 等项目，其中含用户可能仍需的 PPT 会话，不自动批量清理。
- 预检：删除复杂项目前调用 `flows::active_runs_for_project` 检查 delivery/bugfix 的 queued/running/paused/parked run；再用 `agent.sessions_list` 检查匹配会话 `running` 或 `running_subagents>0`。任一命中则拒绝删除并保留 WebXUI 项目；Agent 不可用时放行预检（清理阶段报告错误）。
- 清理：删除 WebXUI 登记后，按规范化工作区匹配会话（项目根本身或 `.worktrees`/`.webxui/worktrees` 子树，Windows 大小写不敏感）；先 `session_delete` 非活动会话，再 `project_delete(delete_scratch:false)`，最后 `session_delete` 活动会话（Agent 在其它项目切换/新建活动会话）。不删除 `.scratch`、工作区文件、deck 历史与 flow run；无关/嵌套项目会话不删。
- 响应/UI：`agent_cleanup` 字段为 `matched/removed/errors/sessions_matched/sessions_deleted/sessions_failed/sessions_skipped_running`；复杂项目删除确认/成功提示说明会删除 Agent 项目登记与该工作区会话（`.scratch` 与工作区文件保留）；清理失败错误 toast。
- 版本/文档：WebXUI 0.3.218；ADR-0212、ADR-0209/0190 后续修订、README、REFERENCE、changelog 同步。
- 验证（分支 `feat/308`，2027-01-02）：WebXUI Rust 全量 **233 passed / 0 failed**；工作台 UI **52 passed**；`node --check`、JSON、`git diff --check` 通过。
- 部署与真实宿主：构建安装 WebXUI 0.3.218（PID 7460，running）；安装的 `webxui.exe`、`projects/app.js` 与分支源码哈希一致；临时 complex 项目 `Verify 308` 登记 Agent 项目 `verify-308` 后，用 `session_new {active:false}` 在项目根/`.worktrees\v1` 各建 1 个会话；`wb_project_delete` 返回 `sessions_matched=2`、两个会话 id 均在 `sessions_deleted`、`errors=[]`、`removed=["verify-308"]`；随后两会话与 Agent 项目登记均消失，Agent 会话总数回到验证前、活动会话不变，`pdfcraft-6fe534ae` 的 run 仍 parked/require；工作区与 `.scratch` 保留；临时目录清理、配置恢复原字节。运行中会话/活跃 flow 阻塞仅由单测覆盖。

## 162. Flow 请求历史按项目过滤与具体状态（#309，ADR-0213）

- 背景：PdfCraft 只审批了 3 个问题，但历史显示宿主全部 10 组请求（含旧项目/旧 run 的 gate/recovery/approval）；关闭的工具审批因为 `answer=null` 显示“（无答案）”；历史状态只有“已处理/已关闭”。
- 项目范围：新增 `wb_flow_request_scope {project_id}` 返回项目 delivery/bugfix 全部 run_id（按 `input.project_id` 过滤）；controller 新增 `resolveRunScope`，pending/history 每次刷新都按 run_id 过滤；独立 `todo=1` 无选中项目时不过滤（保持全局）；切项目/新 run 后自动更新。
- 无答案与状态：无 answer 的只读请求显示 `（未提交答案 · 已取消/已关闭/已处理）`，整组无答案提示“已结束且未提交答案”；历史徽标按 kind+answer/status 输出已批准/已拒绝/已跳过/已回答/已返工/已重试/已标记成功/已取消/已关闭/部分批准/部分已处理。
- 数据事实：被取消的 triage 工具审批请求实际是 `status=cancelled, group_state=closed, answer=null`，不是投影丢失；本次只改展示，不改宿主历史。
- 版本/文档：WebXUI 0.3.219；ADR-0213、README、runbook、changelog 同步。
- 验证（分支 `feat/309`，2027-01-02）：WebXUI Rust 全量 **234 passed / 0 failed**；`workbench-requests-ui-test.mjs` **29 passed**；`flow-requests-smoke.mjs` **46/46 passed**；`workbench-ui-test.mjs` **52 passed**；`node --check`、JSON、`git diff --check` 通过。
- 部署与真实宿主：构建安装 WebXUI 0.3.219（PID 20524，running）；安装二进制与请求 UI 三个模块、`workbench.js` 哈希与分支源码一致；manifest 0.3.219 含 `wb_flow_request_scope`；真实 PdfCraft 项目历史只剩当前 run `run-1798898971209-6` 的 2 组（已重试、3 个问题已回答），不再出现旧项目/旧 run 请求；独立 `todo=1` 历史仍全局显示 10 组，取消的 exec 工具审批徽标“已取消”，详情“（未提交答案 · 已取消）”，提示“该请求组已结束且未提交答案（已取消）”；无 console error。截图 `target/verify-309/history-pdfcraft.png`、`cancelled-approval.png`。

## 163. 删除复杂项目时取消并删除 flow run（#310，ADR-0214）

- 背景：用户要求删除复杂项目时 flow run 也删除。宿主 `DELETE /api/v1/runs/{id}` 只删终态 run，活跃 run 返回 409；`svcd.flow_run_delete` 未对 WebXUI 插件开放，插件后端不能直接调用；`flow_runs_clear` 是整条 flow 清空，不能用。
- 实现：新增 `workbench-run-cleanup.mjs`；主应用 `deleteComplexProject` 先 `wb_flow_request_scope` 取项目 run_ids，逐个 GET 状态：活跃 run 先 `POST /api/v1/runs/{id}/cancel?reason=...` 并轮询至终态（默认 30 秒），再 `DELETE /api/v1/runs/{id}`；404 视为已删除；任何 run 失败/超时则中止并报错，不调用 `wb_project_delete`。成功后经 `deleteProjectWithAgentRetry` 调用 `wb_project_delete` 清理 Agent 项目登记与会话（#308）；若托管会话仍在停止导致返回“Agent 会话仍在运行”，最多重试 20 次×500ms（约 10 秒）。保留工作区与 `.scratch`。
- 后端：`wb_project_delete` 的预检改为项目存在任一 flow run（含已结束）即拒绝，UI 删除前已清空 run；直接 API 调用需先用宿主 API 删除 run。错误信息给出 run 数量与示例 run_id。
- UI：删除确认/成功提示说明会取消并删除关联 flow run、Agent 登记与会话，工作区与 `.scratch` 保留。
- 版本/文档：WebXUI 0.3.221；ADR-0214、ADR-0212 后续修订、README、REFERENCE、changelog 同步。
- 验证（分支 `feat/310`，2027-01-02）：WebXUI Rust 全量 **234 passed / 0 failed**；`workbench-run-cleanup-test.mjs` **6 passed**；请求单测 **29 passed**；工作台 UI **52 passed**；Flow 冒烟 **46/46 passed**；`node --check`、JSON、`git diff --check` 通过。
- 部署与真实宿主：最终安装 WebXUI **0.3.221**（PID 20208，running；0.3.220 首次验证发现 run 删除后 Agent 会话仍在停止，加入 20×500ms 重试后升版）；安装的 `webxui.exe`、`projects/app.js`、`workbench-run-cleanup.mjs` 与分支源码哈希一致。临时项目 `verify310proj` 启动 delivery run `run-1798901797144-3`（parked）后，用安装版 helper 取消并删除 run（`deleted/cancelled=[run-1798901797144-3]`，`failed=[]`）；按前端重试策略调用 `wb_project_delete`：前 5 次因“Agent 会话仍在运行”被拒，第 6 次成功并删除会话 `session-1798901797719599405`；最终 run 404、run 的 flow requests 为 0、WebXUI 与 Agent 项目登记均消失、该 workspace 会话 0、工作区与 `.scratch` 保留、Agent 会话总数回到 6；临时项目/目录清理。用户 PdfCraft 与 run `run-1798898971209-6` 未受影响。验证以 helper/API 执行，app.js 调用顺序与重试由单测覆盖。

## 164. Agent 托管会话直接交互（#313，ADR-0217）

- 背景：用户要求去掉 Agent 托管会话的“只读”，允许在会话里直接对话；若直接在对话中处理了待办，不再跳转 WebXUI。收敛为 Phase 1：直接对话/运行中插话 + question 卡片写回 flow RequestGroup + 含 approval 的会话内轻量 Flow 待办面板；G1–G4 gate 与 recovery 仍走 WebXUI。
- 后端：`chat` 不再拒绝 managed 会话；managed 且带 `interaction_responses` 时先匹配 `ManagedWorkUnit.pending`，仅纯 question 组按 `request_id -> {selected, freeText}` 调用 `flow.requests.answer`，成功返回 `{answered:true, flow_request:true}` 且不启动普通回合；混合/含 approval 组、附带输入框文字/附件或混入非当前待办问题响应时明确报错。`approve` 去掉 managed 拒绝，普通用户回合审批照旧；`cancel` 仍拒 managed（且在查询内存之前判断）。新增 `start_wait.rs`：托管 Worker 启动 turn 前等待会话空闲，`session_busy` 重试，lease lost/心跳过期/cancel 有确定收尾。
- 前端：`agent.js` 移除 `blockManagedSend` 与 managed 只读禁用，问题卡片恢复交互，managed 隐藏停止按钮；`chat`/`steer` 显式带 `session_id`；`data.flow_request` 清除乐观 running 并刷新。新增 `agent-flow-requests.js/css` 与 `flow_requests` 容器：展示当前 work_unit 的含 approval 待办组，整组排除含 gate/recovery/未知 kind 的组，按 schema 渲染 question/approval 字段并 `POST /api/v1/flow/requests/answer` 整组提交，递归 `setTimeout` 每 2 秒刷新。版本 Agent **0.41.155**。
- 验证（分支 `feat/managed-direct-interaction`，2027-01-03）：Agent Rust 全量 **264 passed / 0 failed**（新增直接 chat、运行中 steer、question 写回同一 RequestGroup、混合组拒绝只答一半、普通用户回合审批、Worker 等待用户回合后启动）；`flow-requests.test.mjs`、`managed-session.test.mjs`、`question-recommendation.test.mjs` 通过；`ui-dom.test.mjs` 新用例 `ui-dom managed session direct interaction test passed` 与 `ui-dom managed flow approval panel test passed` 通过，全量仍在既有 `running state sync` 基线失败（HEAD 基线同样失败）；`git diff --check`、JSON、JS 语法通过；`size-lint` 6 条既有超限（无新增）。
- 部署：构建 SPK `agent-0.41.155-x86_64-pc-windows-msvc.spk` **12,663,808 B**（sha256 `3d72ffde…1806c7e14`），安装为 PID **20848** running；安装的 `agent.exe` 与 `agent.js`/`agent-flow-requests.js/css`/`index.html` 等资产与分支源码哈希一致；WebXUI 保持 0.3.223。
- 现场影响与后续：安装重启打断了 PdfCraft `run-1798903374007-0` 的 dev Attempt `:3`；flow 打开 recovery，用户确认后以 operator API 提交 `retry`（submission_id `dsh-operator-recovery-wu-run-1798903374007-0-dev-1-3-retry-1798909076718`）创建 Attempt `:4`。Agent 既有 `recovered_from_transcript` 恢复只用 `record_turn_started` 记录的首个 turn（turn-5，票 4 已完成），而实际最后 turn 是 7，导致 dev 节点提前完成、`dev_check` 因 #06/#07 仍 open 失败（run status=failed）。该恢复缺陷与 ADR-0217 改动无关，留待单独修复（`record_turn_started` 仅 `turn_id.is_none()` 时写入）；本轮没有在真实 PdfCraft 会话上再做直接对话/面板操作，以免二次扰动。

## 165. 托管恢复记录最新 turn 与移除托管状态横幅（#314/#315，ADR-0218）

- 背景：#313 安装重启暴露既有恢复缺陷——PdfCraft dev Attempt `:3` 记录的是首个 turn `turn-5`（票 4 已完成），实际最新 `turn-7` 在票 6 中途；recovery retry 误用旧 final 使 dev 提前 succeeded、`dev_check` 失败（#06/#07 open）。用户要求修 #314；随后截图反馈去掉常驻「Flow 托管 · 可直接交互」状态横幅。
- #314 实现：`record_turn_started` 每次以当前 turn 覆盖 `AttemptRecord.turn_id`；`mark_attempt_interrupted` / `run_attempt` 优先写调用方给出的最新 turn。`inspect_interrupted_turn` 取最近 1000 条 `SessionRecord`（覆盖所有变体的 turn_id）的最大 turn；传入 turn 不是最新一律返回 `Partial`，走 `RECOVERY_CONTINUATION_PROMPT` 续跑，只有记录指向最新 turn 且该 turn 以无 tool_calls 的 assistant final 结束时才允许 `recovered_from_transcript` 免模型恢复。
- #315 实现：移除 `managed_banner` 的 DOM/CSS/显隐逻辑；`managed_open_todo` 移入 `header_actions`，仅托管主会话显示，按钮文案为「Flow 待办」，点击仍走 WebXUI `workbench.html?todo=1&workspace=...`。顶栏 `status_text` 的“Flow 托管/运行中”状态保留。
- 版本/文档：Agent **0.41.156**；新增 ADR-0218，修订 ADR-0217，README、runbook、changelog 同步；与 #315 同版本发布，避免二次重启。
- 验证（分支 `fix/managed-recovery-latest-turn`，2027-01-03）：Agent Rust 全量 **266 passed / 0 failed**（新增 `interrupted_multiturn_attempt_records_latest_turn_and_continues_recovery`、`recovery_rejects_stale_recorded_turn_when_newer_transcript_turn_exists`；既有单 turn 零模型恢复与 lease/restart 恢复保持通过；一次并行运行中既有 `notify_reports_failed_and_cancelled_turns` 调度超时，单测与随后全量通过）；Node 三项测试通过；`ui-dom.test.mjs` 新增/更新用例（横幅不存在、按钮在 header_actions、直接会话隐藏、托管会话跳转）通过，全量仍停在既有 `running state sync` 基线失败；`git diff --check`、JS 语法、JSON 通过；`size-lint` 6 条既有超限（无新增）。
- 部署：SPK `agent-0.41.156-x86_64-pc-windows-msvc.spk` **12,655,104 B**（sha256 `fec0e6ad68997b682a3b47446238615ef787cb3c7ba74e5190590e655ae035ea`），安装为 Agent **0.41.156**，PID **12388** running；安装的 `agent.exe`、`agent.js`、`agent-flow-requests.js/css`、`agent-managed-session.js`、`index.html`、`agent.css` 与分支源码哈希一致；安装后的 `index.html` 已无 `managed_banner`、保留 `managed_open_todo`。安装前检查 Agent 托管运行中 Attempt 为 0，未再中断其他流程。
- 现场后续：PdfCraft `run-1798903374007-0` 仍保持 `dev_check failed`（#06/#07 open）；本修复防止后续恢复误完成，但不会自动复活已失败的 run，需另选恢复方式（在托管会话直接继续 #06/#07 后 retry `dev_check`，或在 WebXUI 新建 delivery run）。

## 166. 需求「重新启动全链路流程」点击无反应与 Flow 待办图标（#316/#317，ADR-0219）

- #316 根因：`workbench-requirements.mjs` 的需求列表启动按钮和详情重试按钮调用 `handlers.onImplement` / `handlers.onImplement?.`，但 `workbench.js` 的 `renderRequirementUi` 列表处理器与 `requirementDetailHandlers` 详情处理器提供的字段是 `onStart`。详情页可选链静默 no-op（列表页非可选会抛错），所以失败需求上「重新启动全链路流程」点击无反应、`wb_delivery_start` 从未调用。修复：两处改为 `handlers.onStart` / `handlers.onStart?.(requirement)`，保持按钮可见/禁用模型与后端启动逻辑不变。
- #317 根因：#315 移入顶栏后，`header_actions` 按钮固定 30x30，文字「Flow 待办」被挤成两行竖排。修复：`managed_open_todo` 改为空内容按钮，`setupToolbarIcons()` 用现有 `configure` 配置 `taskList` 图标与 title/aria-label「打开 Flow 待办（G1–G4 门禁与 recovery）」，保持仅托管主会话显示与 WebXUI 待办跳转。
- 版本/文档：WebXUI **0.3.224**（changelog 0.3.224）；Agent **0.41.157**（changelog 0.41.157）；新增 ADR-0219，修订 ADR-0217、Agent README、runbook；changelog 同步。
- 验证：WebXUI `workbench-ui-test.mjs` **53 passed**（新增「需求列表/详情按钮必须调用 onStart」断言，并断言不存在 `handlers.onImplement`）、`workbench-requests-ui-test.mjs` **29 passed**、`workbench-editor-test.mjs` **4 passed**；Agent `ui-dom` 托管相关用例通过（托管直接交互、顶栏按钮 icon-only 无文本且在 header_actions、直接会话隐藏、Flow 审批面板）；Agent UI 全量仍停在既有 `running state sync` 基线；Agent Rust 266 passed 来自上一发布，本次未改 Rust 逻辑；`node --check` 通过。
- 部署：WebXUI 0.3.224 SPK 12,008,448 B（sha256 `cbe04edab53adea9eb5553ca6eaf29c7db9034690cc58a5193add2b8536329b6`），安装为 PID **12284** running，安装的 `webxui.exe`/`workbench-requirements.mjs`/`workbench.js` 与源码哈希一致，安装文件 `handlers.onImplement` 消失、`handlers.onStart` 存在；Agent 0.41.157 SPK 12,654,592 B（sha256 `41a83e3c45304c322a6bfc375a5c7e5ebc8a33abfa186639174b403c44e3deb0`），安装为 PID **14324** running，`agent.exe`/`agent.js`/`index.html` 与源码哈希一致，`agent.js` 已配置 `taskList` 图标、`index.html` 按钮无文本。安装前 host 全部 run 为终态、托管运行中 Attempt 为 0。
- 现场：本轮没有替用户点击真实 PdfCraft 的「重新启动全链路流程」，因为该点击会启动新一轮全链路 run；用户刷新页面后按钮应可直接启动。PdfCraft `run-1798903374007-0` 仍保持 `dev_check failed`、#06/#07 open。

## 167. Flow 待办顶栏图标去重（#318）

- 背景：#317 使用 `taskList` 图标后，用户截图发现顶栏出现两个相同清单图标；`ICON_PATHS.taskList` 与 Deck 面板入口使用的 `ICON_PATHS['icons/deck.svg']` path 完全相同。
- 修复：`agent-icons.js` 新增独立 `inbox` 图标 path（Lucide inbox 风格）；`setupToolbarIcons()` 把 `managed_open_todo` 从 `taskList` 改为 `inbox`，title/aria-label 仍为「打开 Flow 待办（G1–G4 门禁与 recovery）」。
- 测试：`ui-dom.test.mjs` 增加静态断言（`agent.js` 使用 `inbox`、不使用 `taskList`；`ICON_PATHS.inbox !== ICON_PATHS.taskList` 且不等于 `icons/deck.svg`），并在浏览器托管用例中检查 header_actions 内 Flow 待办图标 path 不与同栏按钮重复。托管直接交互、直接会话隐藏、Flow 审批面板用例通过；全量仍停在既有 `running state sync` 基线。
- 版本/部署：Agent **0.41.158**；SPK 12,654,080 B（sha256 `1a44b24394f48f52067da8410b9eec87ba3952a9c39a5dadd54377c2ad1b65ee`），安装为 PID **5600** running；安装的 `agent.exe`/`agent.js`/`agent-icons.js`/`index.html` 与源码哈希一致。安装时新 PdfCraft run `run-1798910549146-0` 已停在 `require` G1（等待人工确认）、托管运行中 Attempt 为 0，重启未打断 agent 回合。
- 会话事实（#318 同期确认）：当前活动配置 `workbench.serial_development=true`，但 WebXUI README 明确该开关只影响 `wb_flow_worktree_prepare/integrate` 的 `scope=tickets` 按票调用；全链路 delivery flow 固定 `scope=effort` 且不读取此开关。Agent 每个 managed WorkUnit（require/proto/tickets/dev/quality 等）仍由 `ensure_managed_session` 创建新的后台 session；新 run 的 require session 为 `session-1798910550252611800`，旧失败 run 的 require session 为 `session-1798903375128363800`。串行开发只在同一 dev Attempt 的多个 segments 内复用同一 worktree/session，不跨 WorkUnit 或跨 run 复用。

## 168. 失败需求的继续改为同一条 run 重试失败节点（#319，ADR-0220）

- 背景：用户从失败需求点「重新启动全链路流程」后，WebXUI 调 `wb_delivery_start` 新建 run `run-1798910549146-0`，从 require/G1 重新开始并新建 require 会话 `session-1798910550252611800`，而用户期望继续旧 run 的 dev/#06；实际需求状态是 `stopped_failed`，failed 节点是 `dev_check`（旧 run 的 dev 因 #314 恢复缺陷提前 completed）。
- 根因：`startRequirementFlow` 不区分 failed/cancelled，一律 `wb_delivery_start`；WebXUI `FlowHost` 未暴露宿主的 `flow.runs.retry`；`flow_run_view` 缺 failed_node；`wb_requirement_run_action` 只有 pause/continue/cancel 且要求 active run。
- 修复：`FlowHost::retry_run` 调 `svcd.flow_run_retry`；`flow_run_view` 增加 `failed_node`；`wb_requirement_run_action {action:"retry"}` 取最新 failed run 并调用同 run 失败节点重试，cancelled/无失败节点明确拒绝；前端 failed 且可重试时 label「继续全链路流程」，不新建 run，RunView 增加「重试失败节点」。`wb_delivery_start` 只保留给 pending/cancelled 或无法定位失败节点的情况。
- 版本：WebXUI **0.3.225**；ADR-0220、WebXUI README、runbook、changelog 同步。
- 验证：WebXUI Rust `cargo test --offline requirement_run_action` 2 passed；全量 `--test-threads=1` 在 git `core.longpaths=true` 下 **235 passed / 0 failed**（未设置时 Windows 测试临时路径过长会让 worktree 用例 Filename too long）；`workbench-ui-test.mjs` 54 passed；`node --check` 通过。
- 边界：本条只修通用恢复逻辑，不改变旧 run 的 corrupted dev 数据；PdfCraft 旧 run `run-1798903374007-0` 的 dev 已提前 completed，需后续数据修复从 #06 继续；新 run `run-1798910549146-0` 仍停在 require G1。

## 169. 恢复态按真实会话投影与未完成恢复重试语义（#320/#321，ADR-0221/ADR-0222，宿主 #1197）

- 现场（2027-01-03）：PdfCraft 旧 run `run-1798903374007-0` 仍 failed（dev_check：“development 阶段仍有 2 张实施票未完成”），但旧 dev 会话 `session-1798904479258637800` 已 `running=true`，Agent 正在继续 #06/#07；WebXUI 仍显示需求“已停止/失败”、#06“待实施”。根因是需求/票状态只从 flow run 与 Deck 投影：恢复走直接对话不经过 flow WorkUnit，既不改 run 状态，也不触发 dev segment 的 `on_start` 写票；#319 只重试 failed 节点 dev_check，无法让 upstream dev 阶段重新处理未完成票。
- Agent #320（0.41.159）：`attempt.rs` 的 `RecoveredTurn::Partial` 分支改为 `TurnStart::RetryLastStep`，按 `/retry` 语义原地重试上一回合，不再把 `RECOVERY_CONTINUATION_PROMPT` 追加成新的用户消息；`RecoveredTurn::Final` 的免模型收口、问题/审批回答分支、已有 failed Attempt 的 `RetryLastStep` 分支保持不变。托管测试 30 passed。
- 宿主 #1197（0.2.23）：`flow.runs.retry` 目标除 failed 顶层节点外，也允许 succeeded 且下游仍含 failed 节点的上游阶段；`RunRetried` 仍重置目标及全部下游，目标之前的稳定输出不重跑。新增 `retry_reset_nodes` 校验单测 5 项与引擎用例 `retrying_a_succeeded_upstream_stage_replays_it_and_its_downstream_only`。
- WebXUI #321（0.3.226）：`active_recoveries` 从 Agent `sessions_list` 取 running 托管会话（`managed_work_unit_id` 以 `wu-<最新 failed/cancelled run_id>:` 开头），需求投影为 running/flow_active、flow_error=null、flow_run.recovering=true/recovery_stage/recovery_session_id，当前恢复步骤标 active；恢复 stage=dev 时，当前未完成实施票在 related_tickets 与 `wb_tickets_list` 投影为 doing（不写 Deck）。`dev_check` 失败且 dev succeeded、仍有未完成票时 `retry_node=dev`，`action=retry` 传 `node:"dev"`；否则仍用 failed_node。订阅 `agent.session.state_changed` 发 `workbench/event` 失效提示，前端防抖刷新。
- 验证（分支）：WebXUI 新增 Rust 用例 `running_managed_session_projects_recovery_status_and_current_dev_ticket` 通过（恢复态、related_tickets/wb_tickets_list 投影、不写回 Deck、会话停止后回 stopped_failed、retry_node=dev、host retry 调用）；`requirement_run_action` 2 项通过；`workbench-ui-test.mjs` 54 passed（恢复态标签/空动作/提示、retry_node 文案、启动函数断言）；`node --check` 通过。
- 部署（2027-01-03）：宿主 **0.2.23** 已安装（release 二进制 sha256 `DF6CDA2A…`，5 个入口一致；`svcd version 0.2.23`，PID 2060）；Agent **0.41.159** 已安装（SPK sha256 `b5b47b89…`，安装 `agent.exe` 与源码构建产物 hash 一致，PID 4992）；WebXUI **0.3.226** 已安装（SPK sha256 `03012b61…`，安装 `webxui.exe` 与源码构建产物 hash 一致，PID 5716）。宿主全量测试 2281 passed，Agent 全量 266 passed，WebXUI 全量 238 passed。
- 数据修复（逻辑部署之后）：旧 dev 会话已由 Agent 自行完成 #06/#07、关闭两票并提交 `16ea1fa`、`58397de`，工作区干净；先在 PdfCraft master 提交两票关闭元数据 `10475b0`，再合并 dev 分支（merge `5b9d933`）。随后 WebXUI 对旧 run 计算 `retry_node=dev_check`（已无未完成票），`wb_requirement_run_action action=retry` 返回 `{accepted:true,node:"dev_check",run_id:"run-1798903374007-0"}`；同一条 run 的 `dev_check` 成功，`quality` 已启动并 parked 等待 Agent，需求状态 `waiting`、`flow_active=true`，未新建 run。旧 dev 会话的临时 `auto_approve=true` 已恢复为 `null`；本次创建的 5 个 worktree/分支均已清理。
- 残留说明：旧 dev 会话的历史 transcript 仍保留修复前手工直聊追加的“继续完成实施票 #06/#07”用户消息（当时为了续跑手工加入；任务已完成，未改写历史记录）；本次修复后的托管 Partial 恢复改为 `RetryLastStep`，不会再追加此类用户消息。

## 170. G4 后构建失败：PdfCraft Flow 构建缺少镜像基址（项目修复 674053d，2027-01-03）

- 现场：用户在 PdfCraft 需求 `req-0001` 的待办确认 G4 发布后，质量会话 `session-1798913468868172700` 先提交了 `9fc372f`（质量阶段独立复核修掉 bridge 多字节 panic、镜像不可变探测 fail-open、third-party 清理和文档口径四项问题），随后给出“收尾完成，无待办改动”。质量会话的“无待办改动”指 Deck 没有待改票，不是流程结束；flow 继续进入 `build`。
- 失败：`build` 调 `template.build` 执行 `sh build.sh pdfcraft 0.1.0 x86_64-pc-windows-msvc`，`prepare_payload.py` 日志显示 `PDFCRAFT_PREBUILD_BASE is not set: no qiniu mirror to try`，显式回退 GitHub release 又被本机网络拒绝（`WinError 10061`），`template.build: sh exited 1`，flow 因此在 build 阶段打开 recovery RequestGroup（“构建阶段恢复裁决”）。
- 根因：DeckCraft 的 `prepare_payload.py` 在未设置镜像基址时会从宿主 `secret.get {id:"qiniu"}` 读取公开 `domain`；PdfCraft 版本缺少这段回退，只有显式传 `PDFCRAFT_PREBUILD_BASE` 才能构建。Flow 的 `template.build` 不设置该变量，所以正常发布必然失败。
- 修复（PdfCraft 仓库 `674053d`）：`scripts/prepare_payload.py` 增加 loopback-only 的 `secret_mirror_base`：未设置 `PDFCRAFT_PREBUILD_BASE` 时读取宿主 `qiniu` 组的 `domain`，只拼公开基址，不读取/输出 `ak`/`sk`，不向构建子进程注入凭据；查询失败时保留原有“回退 GitHub release”路径。`tests/prebuild` 增加 1 项 secret 查询单测，fixture 默认把 `PDFCRAFT_SECRET_API` 指向非 loopback 以隔离真实宿主；README 同步说明。
- 验证：PdfCraft `python -B -m unittest discover tests/prebuild` **88 passed / 2 skipped**；不设 `PDFCRAFT_PREBUILD_BASE` 实跑 `prepare_payload.py`，日志显示 `using the qiniu domain from the host secret group`，并从 `prebuild/pdfcraft/v0.23.2/` 匿名取到 web 与 Windows CLI、逐项校验 size/sha256、摊平 40 个 web 成员与落位 CLI，退出 0。随后在 Flow 待办对 build recovery 选择重试（submission `dsh-operator-build-retry-mirror-1798914067275`）：`build`、`publish`、`released` 全部 succeeded，run `run-1798903374007-0` succeeded；需求 `req-0001` 状态 completed、`flow_active=false`、无 pending Flow 请求。
- 发布结果：`pdfcraft-0.1.0-x86_64-pc-windows-msvc.spk` 250,438,144 B 已进入 catalog（sha256 `c07db018…`）；发布元数据 `releases/0.1.0.json` 与 `.webxui/project.json` 已提交为 PdfCraft `51c678e`，completedTicketCount=7、openTicketCount=0。PdfCraft 工作区干净。
- 结论：这不是 Flow 恢复了错误的阶段，也不是 G4 重复弹出；质量阶段正常结束，build 失败源于 PdfCraft 自身的镜像基址配置缺口。修复项目脚本后重试 build 成功，发布完成。

## 171. 任务失败 retry 携带日志与会话中断 retry 的区分（#322 / 宿主 #1198，2027-01-03）

- 讨论结论：`interrupted`（lease lost / 插件重启，回合未跑完）走会话级 `RetryLastStep`，不新增 user 消息；`finished` + `outcome=failed` 是任务失败，重试必须让模型知道上次错误；Flow 的节点/阶段 retry 是另一层，不能与 Agent `/retry` 混用。日志完整落盘但给模型的上下文必须有界。
- Agent #322（0.41.160）：`attempt.rs` 新增 `failed_attempt_context()`，把上一 Attempt 的 `error` 截断到 **2,500 字符**放进隐藏 system 上下文；`finished_failed` 与回答分支的 `previous_failed` 改走该失败重试，不再走 `RetryLastStep`；`interrupted` + `RecoveredTurn::Partial`（含回答回合）走 `RetryLastStep`；`Final` 免模型收口、`NotStarted` 的 continuation prompt 保持不变。失败重试不新增 user 消息，日志只作为 system 隐藏上下文。
- 宿主 #1198（0.2.24）：hook 层按调用已有的 `dir` 参数 + 插件 id + 能力名生成日志域（不识别 build/项目/流程，不要求 WebXUI/template 新增接口）；失败时把完整 stderr 保存到 `<logs_dir>/hook-failures/<hash>/<id>-<capability>/`，每域最多 20 个 `.stderr.log`，同域下一次成功调用自动删除该域全部旧失败日志。`Failure.detail` 只带最后 2,000 字节 stderr 尾部、`[full stderr: 路径]` 与 `<plugin>-hooks.log` 路径；`<plugin>-hooks.log` 自身只写 16 KiB stderr 尾部并继续按既有 `log_max_bytes`/`log_rotations` 轮转。Flow/Agent 不解析、不删除日志文件。
- 清理语义：当前阶段成功（同一目录/插件/能力的 hook 调用成功）即清理此前失败日志；正常全链路完成必然经过成功的构建/发布调用，因此需求完成时旧失败日志已清理。未被后续成功覆盖的失败至多保留 20 个/调用域，`<plugin>-hooks.log` 仍由既有轮转清理。成功调用的 stdout 结果和返回结构不变。
- 验证：宿主全量 **2283 passed / 0 failed**；hook 专项 **15 passed**，含 `a_failing_hook_keeps_full_stderr_in_log_but_detail_is_bounded`（完整 stderr 落盘、detail 不含前部大日志、同域成功清理）与 `a_capture_can_read_only_the_tail`。Agent 全量 **269 passed / 0 failed**；新增 `failed_attempt_retry_uses_hidden_failure_context_not_retry_last_step`、`failure_context_tests` 两项，更新 `interrupted_answer_attempt_retries_last_step_without_new_user_message`。既有 session_addressing 两例在并行负载下偶发超时/竞态，单独复跑与随后全量通过，与本票无交集。
- 部署：宿主 **0.2.24**（release 二进制 sha256 `0D9955BA…`，5 个入口一致，PID 22256）；Agent **0.41.160**（SPK sha256 `7c40f638…`，安装 `agent.exe` 与构建产物 hash 一致，PID 8364）。WebXUI 保持 **0.3.226**（无需改动，恢复描述直接显示宿主带回的 stderr 尾部）。部署前已确认无活跃 flow run、无运行中 Agent 会话。
- 边界：旧版本产生的 `template-hooks.log` 历史内容只能按既有轮转清理，不能追溯删除；新版本起完整失败日志按上述调用域保存并清理。Flow 的 journal/Attempt 仍只保存有界 detail（没有新增结构化 log_ref），本次不改变 `RunError` JSON 结构。

## 172. 移除 Agent 顶栏的 WebXUI 专属 Flow 待办图标（#323，ADR-0224，2027-01-03）

- 背景：`managed_open_todo` 在 `view.managed && activeTab === main` 时对所有 flow 托管会话显示，点击会请求 WebXUI UI token 并打开 WebXUI `workbench.html?todo=1`。该入口是 WebXUI 专属功能，却挂在通用 Agent 顶栏，导致 Agent 与 WebXUI 的 preset/URL 隐式耦合；用户明确要求直接去掉，而不是按 preset 过滤。
- 移除：删除 `index.html` 的 `managed_open_todo` 按钮；`agent.js` 删除 inbox 配置、可见性控制、点击处理和 `openFlowRequestsTodo` 导入；`agent-managed-session.js` 删除 `flowRequestsTodoUrl` / `openFlowRequestsTodo`，只保留通用 `managedSessionInfo`；`agent-icons.js` 删除 `inbox` 图标；会话内 Flow 审批/问题面板提示改为到 WebXUI 工作台处理 G1–G4/恢复。
- 保留：`managedSessionInfo`、`managedWorkUnitId`、会话内审批/问题 `flowRequestsPanel`、托管会话直接对话/steer 不变；Agent 不再请求 WebXUI token、不读取 WebXUI preset、不依赖项目文件。
- 验证：Agent Rust 全量 **269 passed / 0 failed**；`managed-session.test.mjs` 通过（只验证托管判定）；`flow-requests.test.mjs` 通过；`ui-dom.test.mjs` 的托管直接交互/审批面板用例通过（后续既有 `runstate` 用例仍为基线失败）；`node --check` 通过。静态断言确认 `index.html`/Agent 源码无 `managed_open_todo`、`openFlowRequestsTodo`、`flowRequestsTodoUrl`、`plugin-ui/webxui`。
- 部署：Agent **0.41.161** SPK 12,660,736 B，sha256 `ab19da2f…`；安装 `agent.exe` 与构建产物 hash 一致，PID 19736 running；安装目录 `index.html` 无 `managed_open_todo`、`agent.js` 无 `openFlowRequestsTodo` 且与源码 hash 一致。worktree 与分支已清理。
