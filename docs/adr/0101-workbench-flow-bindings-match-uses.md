# 0101 工作台流程固定 bindings 必须匹配 uses

## 背景与事实

- `plugins/webxui/package/workbench-flows/workbench.pipeline.json` 的 `bindings` 声明了两个固定绑定 `webxui.wb_artifact_get@0`、`webxui.wb_editor_refine_check@0`，但 `graph.nodes[].uses` 没有任何节点使用它们。
- 宿主 flow 校验拒绝写入：`flow.bindings` 中的固定 binding 必须在文档 `uses` 里出现（错误码 `-32023`）；启动/重跑工作台流程时 `sync_directory_with_limit` 失败，流程无法注册，界面显示“工作台 flow 同步失败/流程已取消”。
- `workbench.complete.json` 的 bindings 与 uses 一致；workbench 后端仍提供 `wb_artifact_get`/`wb_editor_refine_check` 能力本身，只是不该出现在该 flow 的固定绑定里。

## 决策

- 从 `workbench.pipeline.json` 删除未使用的两个固定绑定。
- 更新 Rust fixture 测试：不再断言这两个未使用绑定存在，保留其余实际使用的绑定断言；继续用 `sync_directory` 测试验证流程可注册。
- 不修改 host 校验规则，不保留未使用固定绑定。

## 验证

- `cargo test packaged_pipeline_flow_fixture_declares_stages_gates_and_registers`
- `cargo test workbench` / 插件相关测试
- 构建安装插件后确认流程同步无 -32023 错误。
