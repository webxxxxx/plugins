# ADR-0047：复杂项目发布固定标准 spk + fat 模式（标准包不向 template 传 fat）

- 状态：Proposed（2026-12-27；实施票待开）
- 关联：`plugins/webxui/src/main.rs`、`plugins/webxui/package/payload/web/workbench.js`、`plugins/webxui/package/payload/web/workbench.html`、`plugins/webxui/src/workbench/release.rs`

## 背景

用户手动发布复杂项目时报错：`template.build: fat bundle applies only to a composite app project (package/flows or platforms/<triple>/components/*.spk)`。用户要求：复杂项目发布固定标准 spk、模式固定 fat。

## 事实

- 复杂项目 `todo`（无 plugin/flow 依赖）的 `wb_release_prepare`：`packaging="standard"`、`pluginDependencies=[]`、`flowDependencies=[]`、`completed_count=5`、`open_count=0`。
- 工作台发布弹框允许选平台/mode（thin/fat）/packaging（auto/standard/composite）；默认 mode=thin、packaging=auto，但用户可选择或当前流程触发 `mode=fat` + `standard`。
- `publish_workspace` 把 `packaging` 和 `mode` 传给 `publish_app`；`publish_app` 对标准包走 `export_project_source`（生成普通 app 工程），之后无论 packaging 都按 `mode=="fat"` 给 `template.build` 传 `fat:true`。template.build/plugin-tools 明确要求 fat 仅适用于复合应用工程（`package/flows` 或有 `platforms/<triple>/components/*.spk`），因此标准包 + fat 必报错。
- 标准 spk 没有外部组件/flow 载荷，fat 与 thin 对最终标准包内容没有差异；标准包本身是完整的 app 包。复合包才需要 fat 把依赖载荷打进最终 spk。
- 需求状态 `completion_check` 由 requirements 派生：票全 done 但 deck spec 未关闭；G4 确认后 flow 可 succeeded 而需求仍为 completion_check，属于正常阶段态。

## 决策

1. 复杂项目发布固定：
   - 发布弹框里发布模式固定为 `fat`（禁用选择），打包形态固定为检测结果（当前项目 `standard`，即标准 spk；有 plugin/flow 依赖时为 `composite`，禁用选择）；展示固定说明。简单项目/编辑器的发布入口不变。
   - 工作台 `renderReleasePrepare` 将 `#wb-release-mode` 设为 `fat` 并禁用，`#wb-release-packaging` 设为 `prepare.packaging` 并禁用；`publish_workspace` 仍收到明确值。
2. 后端修正标准包构建：
   - `publish_app` 计算传给 template.build 的 fat 时，仅当 `packaging != "standard" && mode == "fat"` 才传 `fat:true`；标准 spk 永远按非 fat 构建（不传 fat），复合 spk 仍按 fat/thin 传。
   - 发布元数据保留用户请求的 mode（fat）/packaging（standard），可在 `workspace_publish` 结果/构建 artifacts 中看到实际 fat=false；不改变标准 spk 的导出/构建内容。
3. 测试：
   - 后端 helper/单测：`bundle_fat(packaging, mode)`：standard+fat=false、standard+thin=false、composite+fat=true、composite+thin=false；使用该 helper 于 publish_app。
   - 前端模型/脚本断言（如有）或静态检查发布弹框固定值；webxui 全量 cargo test。
4. 不改变 template 插件契约（fat 只支持 composite）；不改需求 completion_check 语义；版本只升 WebXUI。

## 取舍

- 对标准 spk 忽略 fat：因为标准包没有依赖载荷可嵌入，fat 无实际意义；保留请求 mode 记录但不传给 template，避免无意义报错。
- 复合项目仍可正常使用 fat/thin 语义；只是复杂项目发布 UI 固定为 fat + 自动检测形态（当前标准 spk），不再提供无效组合。

## Implementation

待实施后回写。

## Verification

待实施后回写。
