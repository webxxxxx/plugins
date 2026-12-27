# ADR-0050：手动发布弹框确认按钮文案改为“发布”

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：`plugins/webxui/package/payload/web/workbench.html`、`plugins/webxui/package/payload/web/workbench.css`、`plugins/webxui/scripts/workbench-ui-test.mjs`

## 背景

用户反馈手动发布弹框右下角“确认发布”按钮在较窄宽度下换行（“确认发 / 布”），要求文案改为“发布”。

## 事实

- `plugins/webxui/package/payload/web/workbench.html` 第 353 行：`<button class="wb-btn primary" id="wb-release-run" type="button">确认发布</button>`；该按钮位于 `#wb-release-modal .dialog-actions`，左侧是可能多行的错误/状态文本。
- 按钮宽度受限时文本 “确认发布” 可换行成两行；截图显示“确认发/布”。
- `workbench.js` 通过 `#wb-release-run` 绑定点击与禁用，不依赖按钮文案；G4 决策里的“确认发布”是另一处流程按钮，不在本次范围。
- 已部署的 webxui 0.3.183 中 `workbench.js` 已含“复杂项目发布固定”新逻辑；用户截图仍显示旧弹框，属于页面脚本未刷新，本次不改后端/发布逻辑。

## 决策

1. 将 `#wb-release-run` 的可见文案从“确认发布”改为“发布”；保留 id、class、事件绑定与行为不变。
2. 为弹框操作按钮补充 `white-space: nowrap` 的防换行约束（若现有 `.wb-btn` 已保证则复用，避免出现其他短文案换行）；不改变按钮布局/尺寸语义。
3. 更新 runbook；测试：workbench-ui 模型测试 + 静态检查构建/安装后的 `workbench.html` 只含“发布”按钮文案；版本只升 webxui（0.3.184）。

## 取舍

- 只改按钮文案，不合并或删除取消按钮；用户已知“发布”就是提交发布任务，语义不丢失。
- G4 待办里的“确认发布”保持原样（流程决策按钮，不在截图和本次要求内）。

## Implementation

- 实施分支 `fix/149`（#148 票）；WebXUI 0.3.184。
- `workbench.html`：`#wb-release-run` 文案改为“发布”。
- `workbench.css`：`.wb-btn` 增加 `white-space: nowrap`，按钮文案不换行。
- `workbench-ui-test.mjs`：新增 release modal 按钮文案断言（读取 `workbench.html`，要求 `id="wb-release-run"` 后紧跟“发布”且不含“确认发布”）。

## Verification

- `workbench-ui-test.mjs`：**24 passed**（含新增按钮文案断言）。
- 真实宿主（2026-12-27，webxui 0.3.184 运行中）：安装资产 `payload/web/workbench.html` 中 `#wb-release-run` 文案为“发布”，`payload/web/workbench.css` 含 `white-space: nowrap`（均 grep 确认）。
- 限制：G4 待办决策“确认发布”未改；本次不改发布逻辑；用户旧页面需刷新以加载新 UI（0.3.183 已部署固定选项与标准+fat 修复）。
