# ADR-0155：无页面应用的 G1 确认文案与路由对齐

- 状态：Accepted（2026-12-31）
- 相关：ADR-0152（复杂项目不生成默认页面）、ADR-0153（无页面应用专用提示词）

## 背景与当前事实

- 用户截图反馈：`zword`（`headless:true`）仍有“决策待办”，内容为“确认需求与规格（G1）”，选项“确认，进入原型 / 退回修改需求”。用户质疑无页面应用为什么还有这个待办。
- G1 是需求/规格确认门，headless 也需要保留：`workbench.pipeline.json` 在 `req_check` 后进入 `gate1`；`gate1` 确认成功后，`requirement_route` 按项目类型路由，headless 的 `next` 为 `"spec"`，直接进入规格复核并跳过原型/G2（已有 ADR-0153/运行手册 §297 记录）。
- 当前错误只在文案：G1 的 `on_pause` 调用 `webxui.wb_decisions_open@0` 时，选项静态写死为“确认，进入原型”。真实 zword pending decision `dec-89196d4074d5`（工作区 `.scratch/zword/decisions/dec-89196d4074d5.json`）也保存了这个标签；用户看到后误以为会进入原型流程。
- Decision 存储：`workbench/decisions.rs` 的 `open` 规范化并保存 options；`all_decisions`/`load_decision` 从工作区读取 JSON。列表和详情直接返回这些标签；resolve/skip 会读取并保存 Decision。项目重命名可切换 `headless`。
- 实现与验证期间，用户已在界面提交该 G1，`dec-89196d4074d5` 变为 `resolved`，但它的 `options[approve].label` 和 `answer.label` 仍是“确认，进入原型”。因此规范化还要覆盖已解决历史记录的选项与答案标签，否则历史仍与 headless 实际路由矛盾。

## 决策

1. **保留 G1，不跳过需求/规格确认**
   - headless 仍需要用户确认需求与规格（G1）；不改变 `gate1` 节点、`requirement_route` 或 flow 边。
   - G1 选项与答案标签按项目类型显示，包含 pending 与已解决/历史记录。
2. **按项目类型规范化 G1 的选项与答案标签**
   - 在 `decisions.rs` 增加规范化函数：处理 `links.gate == "G1"` 的 Decision（不限状态）；找到 `id == "approve"` 的 option。
   - `project.headless == true` 且当前标签为旧页面标签“确认，进入原型”时，改写为“确认，进入规格复核”；`headless == false` 且当前标签为 headless 标签时恢复为“确认，进入原型”。只识别这两个已知标签，不覆盖其他自定义文案；`rework` 选项和选项 id 不变。
   - 已解决/已跳过 Decision 的 `answer.label`（对象或数组中的已知标签）也同步改写；不改 `answer.value`、状态、时间、resolution 或审计历史。
   - `open` 在保存新 Decision 前调用规范化，确保新 G1 持久化正确文案；`all_decisions` 和 `load_decision` 在读取时也调用，因此已有的 G1（包括 zword 的 `dec-89196d4074d5`）在列表、详情、resolve、skip 等所有读取路径都会显示/保存正确文案。
   - 不修改 flow JSON 的通用文案，也不改其他 gate（G2/G4）或 agent question；headless 的非 G1 决策保持原样。
3. **测试与验证**
   - 新增工作台测试：headless 项目通过 `wb_decisions_open` 打开 G1，approve 标签为“确认，进入规格复核”；把待办文件改回旧标签后 `wb_decisions_list` / `wb_decisions_get` 仍返回正确标签（覆盖已有 pending）；模拟 resolved + 旧 `answer.label`，列表仍归一为 headless 文案；切回 `headless:false` 后恢复“确认，进入原型”。
   - 运行 WebXUI Rust 全量测试；重建安装 WebXUI 0.3.211 并重启。
   - 真实 zword 项目调用 `wb_decisions_list`，`dec-89196d4074d5` 仍为 resolved，approve 选项和 answer.label 显示“确认，进入规格复核”；不改动状态或替用户重新提交；`D:\test` 等其他项目保持原样。

## 取舍与边界

- G1 仍会显示为待办，这是有页面与无页面项目共同的需求确认门；本次修复的是选项文案与实际路由不一致，不是移除 G1。
- 读取时规范化不会在磁盘上重写已存在的 Decision（除非后续 resolve/skip 等保存）；UI 和新决策都会使用正确标签，避免为了文案在只读查询中提交工作区。
- 只匹配 G1 的两个已知标签；未来若 flow 修改成第三种文案，需要同步扩展规范化或直接改 flow。
- 历史 G1 的标签显示跟随当前项目类型；`answer.value`、状态、时间、resolution 与审计历史不变，因此只是展示文案归一，不改变已发生的决策事实。

## 验证结果（2026-12-31）

- Rust 定向：`headless_g1_decision_label_matches_spec_route` 通过，覆盖新建 pending G1 文案、读取 legacy pending、把旧文件模拟为 resolved 后 options/answer.label 归一，以及切回 `headless:false` 后恢复页面文案并保持 `answer.value=approve`。
- Rust 全量：`cargo test --offline --manifest-path plugins/webxui/Cargo.toml -- --test-threads=1` **235 passed**（167.33 s）。
- 安装：重建并安装 WebXUI 0.3.211，运行 PID **6668**；`out/webxui.exe` 与安装二进制 SHA-256 一致（`09eaae34...6bade8`）。SPK 14,245,376 B、SHA-256 `cab3cb57...e648fd3`。
- 真实 `zword`：`dec-89196d4074d5`（`确认需求与规格（G1）`）在我完成修复/验证期间已由用户在界面提交，状态为 `resolved`，pending 数为 0。安装新版后调用 `wb_decisions_list`，该 Decision 的 `approve` 选项与 `answer.label` 均显示“确认，进入规格复核”，`rework` 仍为“退回修改需求”，`answer.value` 仍为 `approve`，状态、时间和审计历史未改。本轮没有替用户重新提交或改动待办状态。
- 有页面项目 `D:\test`：两条已解决 G1 的 `approve` 仍是“确认，进入原型”，未受 headless 规范化影响。
