# ADR-0203：待办历史按阶段时间线倒序与恢复标题中文化

- 状态：Accepted（2027-01-02）。票 #298。相关 ADR：0198、0199、0200。
- 关联事实：`plugins/webxui/package/payload/web/workbench-requests-{model,controller,view}.mjs`、宿主 `flow.requests.list`（无请求创建/处理时间字段）。

## 背景与事实

- 真实历史页（截图与宿主数据）当前顺序为：integrate recovery、dev recovery 2、dev recovery 1、build recovery、G1、G4；G4 是较新的确认却在最后。原因不是“倒序没做”，而是 `groupRequests(..., {order:"desc"})` 只是把宿主 `(deadline, run_id, request_id)` 升序整体反向，`request_id/group_id` 的字典序不等于发生时间（`recovery-...` 永远排在 `group-...` 前，`dev` 永远排在 `quality/build` 前）。
- 宿主 `flow.requests.list` 只返回 deadline/run_id/request/attempt 等字段，没有请求创建/处理时间；WebXUI 当前无法从列表取得真实时间戳。run id 内含创建 epoch 时间，delivery flow 的阶段顺序和 attempt 序号可从 flow 定义/请求 id 推导。
- 恢复请求标题来自宿主/Agent 的英文固定文案 `Recovery decision for activity <node>`（如 build/dev/integrate）。用户要求历史标题使用中文，不显示英文固定标题。

## 决策

1. **历史按可推导时间线排序**：保留 pending 的 deadline 升序；历史按 run 创建时间（解析 `run-<epoch>-<n>`）降序，同一 run 内按 delivery 阶段顺序（require → proto → tickets → dev → integrate → quality → build → publish）降序，再按 attempt 序号降序，最后用原 group/request id 倒序稳定兜底。非 delivery flow 只做 run 时间 + 原顺序兜底。
2. **优先真实时间字段**：若未来宿主在请求行提供 `resolved_at_ms`/`created_at_ms` 等时间字段，比较器优先使用真实时间；当前缺失时不伪造时间戳，明确使用阶段/attempt 推导。
3. **恢复标题中文化**：展示层把 `Recovery decision for activity <node>` 映射为“<阶段中文>阶段恢复裁决”（require 需求与规格、dev 开发、integrate 集成、quality 质量检查、build 构建、publish 发布）；未知阶段保留 `恢复裁决：<node>`。不修改宿主数据/API/Agent 记录的标题原文，历史、待办和技术信息之外的展示统一使用本地化标题；用户/Agent 自定义标题不翻译。
4. 排序与标题是纯展示层逻辑，不改变 Request schema、回答提交、host cursor 或已处理记录。

## 取舍

- 阶段/attempt 推导不是精确到毫秒的真实时间：同一节点同一 attempt 内多个组的先后仍用旧顺序兜底。它解决 delivery 线性阶段中“G4 应在新版本构建恢复之前”等明显错误，但不承诺跨 flow 的绝对时间顺序；真正时间排序需要宿主补充时间字段（后续可无破坏接入）。
- run 时间来自 run id 前缀，缺少该格式时回退到旧顺序，不猜测。
- 标题仅本地化固定英文模板；question 用户标题和自定义 gate 标题保持原文。

## 验证方式

- 纯逻辑测试：当前真实结构（integrate、dev2、dev1、build、require/G1、quality/G4）排序为 build → quality/G4 → integrate → dev2 → dev1 → require/G1；未知 run/flow 回退；真实时间字段优先；恢复标题中文映射。
- `workbench-requests-ui-test.mjs` 全量通过；`flow-requests-smoke.mjs` 历史顺序与中文恢复标题回归通过；`workbench-ui-test.mjs` 通过。
- 部署后在真实宿主历史页确认 G4 在旧 build 之后、build 在 integrate 之前，且恢复标题为中文。

## 实现事实（#298）

- `workbench-requests-model.mjs`：新增 `requestTitleLabel` (delivery 节点中文映射，固定 recovery 英文标题仅展示层中文化)、`sortHistoryGroups`（真实时间字段优先；同 delivery run 按阶段/attempt 降序；无 run 时间/未知结构返回 0 保留旧顺序）。`groupRequests` 的恢复组标题改用中文化结果；原英文标题仍保留在 request/宿主数据中。
- `workbench-requests-controller.mjs`：历史去重后先按原 desc 分组，再用 `sortHistoryGroups` 按可推导时间线重排；pending 按 deadline 升序不变。
- `workbench-requests-view.mjs`：多请求项标题使用本地化标题；单请求组仍不在详情内重复标题。
- 测试：`workbench-requests-ui-test.mjs` **27 passed**（新增恢复标题中文映射、当前真实六组 build/quality/integrate/dev2/dev1/require 顺序、跨 run 时间顺序）；`workbench-ui-test.mjs` **52 passed**；`flow-requests-smoke.mjs` 真实浏览器+假宿主 **45/45 passed**（新增历史恢复标题中文化）；`node --check` 通过。
- 真实宿主页面验证（2027-01-02，部署 WebXUI 0.3.211，安装后的 model/controller/view/html 哈希与 main 源一致）：headless Edge 打开真实 `workbench.html?todo=1` 历史页 **5/5 passed**。实际 6 条依次为：构建阶段恢复裁决、G4 发布确认、集成阶段恢复裁决、开发阶段恢复裁决、开发阶段恢复裁决、G1 需求与规格确认（对应 build recovery1 → quality/G4 → integrate recovery → dev recovery2 → dev1 → G1）；所有 recovery 标题为中文，无 `Recovery decision for activity ` 英文前缀；无控制台异常。当前 pending 的 build recovery2 不在历史中。
