# ADR-0183：串行开发门禁使用 Agent 实时会话状态

- 状态：Accepted（2027-01-01）
- 关联 issue：#268
- 关联 ADR：ADR-0160（串行开发共享会话）、ADR-0182（质量检查、极速模式与重启自愈）
- 关联代码：`plugins/webxui/src/workbench/{agent.rs,dev.rs,tests/serial_gate_tests.rs}`；文档 `plugins/webxui/README.md`、`docs/workbench-runbook.md` §148。

## 背景与现场事实

1. GridCraft（`proj-07f1dfd86473`，complex，`fast_mode=false`）当前启用全局串行配置，活动配置文件是宿主 `D:\svcd\data\plugins\webxui\config`，值为 `workbench.serial_development=true`、`max_model_steps=0`。
2. 用户创建缺陷票 #11：`qiniu上未上传prebuild,而且安装后没有ui入口`，effort 为 `gridcraft-req-0001`，`kind=bug`、`status=todo`、`ready=true`，无阻塞项、无自己的 execution。
3. 点击票据行“实施”按钮时前端按钮可用，确实发出 `wb_work_item_implement`；UI 顶部 `#wb-error` 显示后端返回：
   `串行开发会话仍被票据 10 占用或收尾，完成后再开始 11`。
4. 同项目票据 10 的 execution `exec-8914d5f240ec` 此时已经是 `status=completed`、`worktree_removed=true`，但 execution 文件仍残留 `session_running=true`、`session_pending=false`；票据 1–9 的完成记录均为 false。Agent 实时 `session_status` 对共享会话 `session-1798731318571463203` 返回 `running=false`，待审批/交互为空。
5. `dev.rs::ensure_serial_start_allowed` 在新票进入串行车道前扫描其它 execution 记录，当前使用 execution JSON 中的 `session_running`/`session_pending` 布尔值；完成票据 10 的陈旧 `true` 因此错误阻塞了票据 11。`agent::execution_session_idle` 已按 Agent 实时状态判定空闲，并在 ADR-0182 的恢复路径与 G2 自动确认中使用，但串行门禁没有使用它。

## 决策

1. **实时会话状态成为唯一判据**
   - `agent.rs` 新增 `ExecutionSessionState`（`Idle`/`Busy`/`Missing`/`Unknown`）与 `execution_session_state(workbench, record)`：读取 `agent.session_status(running)`、`pending_approvals`、`pending_interactions`；会话不存在或没有 `session_id` 归类 `Missing`，Agent 调用失败/字段异常归类 `Unknown`。分类前剥离 `PeerAgentHost` 的 `agent.session_status 失败：` 包装，只接受以“会话不存在”/“no session”开头且包含当前 `session_id` 的错误；通用 `not found`、能力/传输失败仍为 `Unknown`。
   - `execution_session_idle` 改为仅 `Idle` 返回 true，保持恢复助手与 G2 自动确认现有保守行为。
2. **串行门禁不再信任 execution 文件中的会话忙碌字段**
   - `ensure_serial_start_allowed` 对其它票据记录：`execution_active(record)` 仍直接阻塞；否则读取实时状态，`Busy`/`Unknown` 阻塞，`Idle`/`Missing` 不阻塞。`Missing` 允许继续是因为完成票据的旧会话已被清理/删除时不应永久阻塞下一张票；真正仍在执行的记录由 `execution_active` 拦截。若 Agent 暂时不可用则 `Unknown` 保守阻塞。
   - 新票首次派发的串行判定仍为 `workbench.serial_development() || project.fast_mode`；已有 execution 重试仍保留记录模式（ADR-0160/0182）。
3. **不改变 UI 交互与票据模型**
   - 点击“实施”仍调用现有 `wb_work_item_implement`，不在前端补做门禁判断；用户可见的错误来自后端，后端修复后同一按钮直接进入开发。
   - 不自动清理或改写用户现有 execution 文件；修复部署后下一次点击/新派发按实时状态判断，陈旧字段不再阻塞。

## 取舍与边界

- real-time 查询可能多一次 Agent RPC；只在串行门禁检查其它票据记录时按需调用，且异常保守阻塞，避免并发写坏共享 worktree。
- 若 Agent 完全不可用，门禁返回 `Unknown` 阻塞，而不是误放行；此时本来也无法启动新会话。
- `Missing` 不阻塞仅适用于“其它记录”的串行占用检查；恢复助手仍不会在会话缺失时自动重建，与 ADR-0182 的边界一致。
- 不修改用户 GridCraft 的票据 10/11、execution 文件或全局串行配置。

## 验证方式

- Rust 单测：完成记录带陈旧 `session_running=true` 但实时会话空闲时，新票可开始；实时会话仍在运行/待审批/待回答交互时即使记录字段为 false 仍阻塞；完成记录缺 `session_id` 或会话不存在时不阻塞；通用 Agent `not found` 失败与字段异常归类 Unknown 并阻塞；运行中 execution 仍阻塞。
- 全量 WebXUI Rust 测试、工作台 UI 测试、`node --check`、`git diff --check`、`size-lint`。
- 真实宿主：在全局串行模式下使用临时项目/临时会话复现“完成记录陈旧 true 阻塞下一票”，部署后确认同场景新票可启动独立/串行执行；不触碰用户 GridCraft 的票据执行。
- 合并 main、推送、关闭 issue、记录 main 验证结果并清理临时资源。

## 验证结果（分支）

- WebXUI Rust 全量 `--test-threads=1`：**298 passed / 0 failed**（新增 10 项覆盖陈旧 busy 字段+实时空闲放行、缺 `session_id`/会话缺失（含真实 AgentHost 包装错误）放行、实时运行/待审批/待回答交互阻塞、通用 `not found` 与字段异常保守阻塞、运行中 execution 仍阻塞）；工作台 UI **64 passed**；`node --check`、`git diff --check`、manifest JSON 通过，`size-lint` 仍仅既有 5 条。
- 分支构建安装 WebXUI 0.3.211：SPK **13,304,320 B**、sha256 `078438fb…59e3cf8f`；安装二进制 `995322b1…628a15a3` 与分支 `out/webxui.exe` 一致，WebXUI PID **19684**，Agent 保持 0.41.153 PID **19472**。
- 真实宿主验证 **11/11**：读取活动配置 `D:\svcd\data\plugins\webxui\config` 确认 `serial_development=true`；临时项目创建两张缺陷票，前一张关闭且 execution 记录为 completed+`session_running=true`，其 Agent 会话真实空闲；点击实施后一张通过并进入串行共享车道（`serial_session=true`、新 Agent 会话），未切换用户活动会话。验证后临时项目、execution、会话、workspace 清理；用户 GridCraft 数据未自动修改。

### 合并后 main（9f90c51）

- main 上 WebXUI Rust 全量 `--test-threads=1` **298 passed / 0 failed**；工作台 UI **64 passed**；`node --check`、manifest JSON、`git diff --check` 通过，`size-lint` 仍仅既有 5 条，无新增。
- main 重建安装 WebXUI 0.3.211：SPK **13,283,840 B**、sha256 `7972ab6e…098e9d55`；安装二进制 `f3ef2746…f38e2cf2` 与 main `out/webxui.exe` 一致，WebXUI PID **15248**；Agent 保持 0.41.153 PID **19472**。
- main 安装后真实宿主复跑串行门禁 **11/11**：全局 `serial_development=true`、临时项目两张缺陷票、前一张 completed 且 JSON 残留 `session_running=true`、实时 Agent 空闲，后一张实施成功进入串行共享车道并启动新会话；用户活动会话未切换。
- 临时项目、execution、Agent 会话、workspace 已清理；活动运行/任务均为 0；GridCraft 仍为票据 11 `todo`、票据 10 execution `completed`+陈旧 `session_running=true`，未自动修改；配置未改动。部署后用户刷新工作台再次点击“实施”即可触发修复。
