# 多需求工作台：需求 effort、完成核对与缺陷处理

## Status

Accepted（2026-12-27；设计经 grill-with-docs 确认，已按票 01–11 实现，webxui 0.3.118；部分取代 [ADR-0027](0027-workbench-deck-tracker-single-source.md) 中“effort 固定为项目 slug”的部分）。

> 2026-12-27 更新：宿主 flow 校验禁止图内回边，原“完成核对 → dev_run”回边与 complete_* 节点已从随包 flow 移除，`dev_check` 后直接进入 `gate3_rule`；完成核对能力与 API 仍在，但流程编排不再使用。相关事件化与 flow 轮询收敛见 #127。

## Context

当前工作台把 requirement 当成项目唯一的 artifact，保存需求即自动启动一条项目级 flow；G2 之后 spec-review 拆实施票；原型页没有逐页确认状态；开发 tab 没有手动新增票；发布只有记录没有手动入口。

新的需求要求：

- 一个项目可有多条需求，原始输入可增删改；新增需求不自动实施；每条需求有独立状态与阻塞关系；
- 每条需求对应自己的 deck map/spec，可打开 deck 地图详情；需求详情显示相关 ticket；
- 需求与开发支持并行；被其他需求阻塞的需求不能实施；
- G2 确认后复核 spec 再 to-tickets；原型页面可 CRUD 并显示确认状态；
- 开发 tab 显示实施票，也可新增实施票/缺陷，可手动实施；
- 发布 tab 显示发布记录，提供发布弹框，可手动发布；
- bug 是 deck 中的普通缺陷票，需要明确落点。

已核对事实：deck 的“需求”列表是各 effort 的 map/spec 容器视图；容器在子票全部关闭后出现“完成”按钮，该按钮注入完成核对提示词而不是直接改状态；`blockedBy` 只作用于 task ticket；关闭 spec 时 deck 检查该 effort 下所有 issue 是否关闭；matt 的规则是 ticket 的所有 blocker closed 才 unblocked。deck/matt 都没有 requirement 级 blocked_by。

## Decision

### 1. 需求记录与 deck effort

- workbench 维护项目级需求记录：原始用户输入、状态、`blocked_by`、关联 deck effort、创建/更新时间等。deck 继续作为 map/spec/ticket 的事实源。
- 需求与 deck effort 1:1 关联；effort id 为 `<project-slug>-<req-id>`。新增/编辑/保存需求不自动实施。
- 未实施（待实施）的需求不创建占位 effort/map/spec；需求详情的 deck 地图入口禁用并提示“尚未实施，暂无 deck 地图”。
- 点击“实施”时创建需求 effort 和空 map.md/spec.md，然后启动该需求的 flow。未实施、被阻塞或已有活跃 flow 的需求禁用实施按钮。
- 需求 `blocked_by` 引用同项目需求；全部 blocker 的 spec 容器关闭（blocker 需求已完成）才解除；保存时拒绝循环依赖；删除受阻需求或清除依赖前不允许删除 blocker。

### 2. 需求状态与完成核对

- 需求状态由 flow、deck 状态和 `blocked_by` 派生：待实施 / 已阻塞 / 需求拆解中 / 待确认需求(G1) / 原型设计中 / 待确认原型(G2) / 规格复核拆票中 / 开发中 / 完成核对中 / 已完成 / 已停止或失败。
- flow run 数据整体缺失（例如被清理）且宿主查询成功时，活动阶段派生状态显示为 `stopped_failed` 并带“重新启动流程”提示，不再仅凭 deck 未关闭票据显示“开发中”（ADR-0122）。
- 需求 `已完成` 以该需求的 deck spec 容器关闭为准；map 关闭不改变需求完成状态；G3/G4 不自动设置需求完成。
- `dev_check` 后新增完成核对节点：`complete_open → complete_prompt → complete_chat → complete_watch → complete_check`。
  - 新 `spec-complete` prompt 对齐 deck spec 完成语义：读 spec、ticket、实现证据；通过才关闭 spec；有实现缺陷建 bug，有 spec 验收范围缺口建 spec-ticket，不关闭 spec。
  - `complete_check`：spec 已关闭 → `gate3_rule → gate4`；生成了新的未完成票 → 回 `dev_run`；spec 未关闭且没有新票 → 节点失败/需人工，不自动循环。
- 完成核对生成的修复票自动进入开发调度；人工新增票保留手动“实施”按钮。
- workbench 不提供单独的“完成需求”按钮；deck 面板的“完成”按钮仍是 deck 原生触发入口，以 spec 关闭为唯一完成状态。

### 3. 并行与原型

- 同一项目允许多条需求并行开发（各自 flow/effort/ticket）。
- 原型页面是项目级共享资源，在原型 tab CRUD；页面状态从最近一次 G2 通过的快照派生：快照中且未变的页面为已确认，新增或修改过的页面为待确认；G2 整批确认快照。
- 同一项目同一时间只允许一条需求处于原型设计或待确认原型 G2 阶段，避免并行原型互相覆盖；其他需求可在待实施/需求拆解/开发。
- 删除已确认且有关联实施票/开发的页面需确认。
- 页面内容编辑沿用现有原型内容编辑入口；WebXUI 可视化编辑器绑定工作区草稿仍为后续项。

### 4. 开发 tab 与缺陷

- 开发 tab 聚合显示项目下全部实施票与缺陷，带来源需求列；支持类型筛选（全部/实施票/缺陷）和类型徽标；新增票据弹窗支持创建实施票和缺陷。
- bug 的创建不另起一套模型：开发 tab 的新增 bug 直接调用 deck 的 issue_create(kind=bug)，沿用 deck 的字段、标签（bug/needs-triage）与校验；deck 面板与 WebXUI 开发 tab 读取同一份 deck snapshot，是同一张票的两种入口，不做独立 bug 存储，也不做两套数据同步。关联需求时写入该需求 effort；不关联时写入未归属开发 effort。
- 手动新增 ticket 时需求/规格关联可选；都不选时写入项目级“未归属开发”effort。
- 每张 ready 的票都有“实施”按钮，点击只启动该票的单个会话；已 claimed 的票不重复启动。`dev_run` 自动派发 ready 票保留，手动新增/核对生成的票进入正常 ready 队列。
- deck bug 是普通 issue（kind=bug），新增、编辑、认领、关闭都走 deck 的 issue 能力；与实施票同走票据实施路径。bug 放在某需求 effort 时出现在该需求的相关 ticket 中，并且因为 deck 关闭 spec 时检查该 effort 全部 issue，未关闭 bug 会阻塞该需求完成；放在未归属 effort 的 bug 不阻塞任何需求。两边（deck 面板 / 开发 tab）的 bug 状态以同一 deck snapshot 为准。
- 完成核对发现的实现缺陷建 bug，spec 验收范围缺失建 spec-ticket；两者都落在对应需求 effort。

### 4.5 图片与附件

- 需求记录与 bug 都支持上传图片/附件，并在系统内查看（图片预览、文件下载）。实施票复用同一附件能力。
- 需求附件挂在需求记录上，文件保存在项目工作区的附件区；bug 仍是 deck issue，附件随该 deck issue 归属/读取，不另建独立 bug 副本；deck 面板与 WebXUI 开发 tab 共享同一 issue 身份。
- 需求阶段把工作区附件传给 `agent.chat` 时，Agent 会把当前会话工作区内的图片复制到插件 data 目录 `attachments/<session_id>/` 再构造内部引用（见 ADR-0112 的后续追加）；工作区附件仍是工作台的事实源，不改变上传、查看与删除路径。
- 提供附件查看能力（宿主 blob，避免大图走单帧 base64），只允许读取工作区允许的附件目录；不在 workbench 复制独立 bug 附件数据。
- 关联实施票 03（需求侧）、05（bug 侧）、08（统一附件票）。

### 5. 发布

- 发布 tab 显示 releases 记录并提供手动发布弹框。
- 手动发布打包当前工作区快照，不要求所有 ticket 完成；弹窗列出未完成 ticket 并警告；发布记录记录当时已完成的 ticket 列表；不做按 ticket 隔离打包或回滚。
- 手动发布独立于 G4；G4 只用于流程内发布确认；二者共用同一发布实现与 releases 记录。

### 6. UI 入口

- 需求 tab：原始需求列表（增删改）、实施按钮、状态、阻塞标记、相关 ticket、deck 地图入口。
- 原型 tab：页面 CRUD、页面确认状态、G2 状态。
- 开发 tab：实施票/缺陷聚合列表、类型筛选、新增（含 bug）、单票实施。
- 发布 tab：发布记录与手动发布弹框。
- 外层四 tab 与待办角标保持现有融合布局。

## Consequences

- 需要扩展 requirement 存储与 CRUD 能力、需求 effort 创建、flow 按需求运行与完成核对节点、页面状态派生、开发票 CRUD/手动实施、发布弹框。
- ADR-0027 的“effort 固定为项目 slug”被本 ADR 取代；deck 仍是 map/spec/ticket 唯一 tracker。旧项目级 map/spec 不做迁移，按历史数据处理。
- 同一项目多需求并行开发时，需求 effort 互相隔离；原型阶段按项目串行；共享工作区的发布是当前快照语义。
- 完成核对可能产生修复票循环，需以“spec 关闭/需人工”收敛，不能把所有票 done 当成自动完成。

## Verification

- 需求记录/CRUD/blocked_by/状态与每需求 effort：workbench 测试覆盖 CRUD、循环拒绝、阻塞解除、删除守卫、deck spec 关闭完成。
- 完成核对 flow：flow fixture 覆盖 `dev_check → complete_open → complete_check → gate3_rule/dev_run`，测试覆盖实施建 effort/启动 run、阻塞拒绝、complete done/continue_dev。
- UI 冒烟（Edge headless）：需求 CRUD/状态/阻塞/清理、原型页面 CRUD/待确认状态、开发 bug 创建/筛选/实施按钮、发布弹框平台/未完成票提示/打包检测、首页简单/复杂标题四按钮与复杂发布弹框、headless 项目原型禁用，均通过；附件需求/ bug 上传和图片预览通过。
- 票 11 的依赖检测与发布弹框检测通过（无 plugin/flow 依赖显示标准 spk，有 flow 依赖显示复合 spk）；真实 store 全链路标准/复合 spk 构建与安装在票 07 收口时仍未执行（见 Known limits）。
- 最终全量测试与部署：见 workbench-runbook 30/31。

## Known limits

- 标准/复合 spk 的真实 store 构建、安装与运行验证尚未执行；当前验证覆盖依赖判定、分支代码与发布准备。需用真实 store/本地安装环境再验证两条打包路径。
- bug 附件元数据在 workbench 的 `.workbench/issue-attachments.json` 按 deck effort+ticket 记；deck 面板自身尚未显示附件（WebXUI 系统内可查看）。
