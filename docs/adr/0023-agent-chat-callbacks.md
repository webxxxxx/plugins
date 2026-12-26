# agent.chat 通用回调参数（callbacks）

## Status

Accepted（2026-12-26；最小改动方案：`chat` 参数里 `callbacks: [{service, capability, arguments}]`，保留 `notify` 兼容；工作台随包 flow 改用 callbacks）。

## Decision

- `agent.chat` 新增可选 `callbacks` 数组（最多 16 项），每项 `{service, capability, arguments}`：
  `service`/`capability` 必填非空字符串，`arguments` 为可选对象（缺省 `{}`）；未知字段拒绝；
  `steer` 与 `callbacks` 同时出现拒绝。
- 回合终态（成功/失败/取消）在 `pump_run` 落定后，逐个调用宿主能力
  `{service}.{capability}`；`arguments` 原样透传，并补充事件元数据：
  顶层 `status`/`session_id`/`turn_id`（已有键不覆盖）、`event` 对象（若缺省）、
  以及 `payload` 为对象时同名键（若缺省）。单个回调失败只记 warn，不影响其他回调与会话终态。
- 普通 UI 会话不传 `callbacks`（也不传 `notify`）不触发任何回调；`notify` 保留为旧的
  flow 回调兼容糖（内部仍走 `svcd.flow_run_signal`）。
- 工作台随包 flow `webxui.workbench.pipeline` 的 `req_chat`/`proto_chat`/`dev_chat` 已改为
  `callbacks: [{service:"svcd", capability:"flow_run_signal", arguments:{id,signal,key,payload:{source:"agent.chat"}}}]`；
  flow 的 wait 仍按 signal 名匹配。
- 验证：agent 全量测试 **166 passed**（新增 `chat_callbacks_are_parameter_driven_and_get_terminal_event`：
  带 callbacks 的后台会话收到 status/session_id/turn_id 与 payload 合并参数；普通无 callbacks 会话
  flow_run_signal 调用数为 0）；manifest chat schema 增加 callbacks 并更新描述。
