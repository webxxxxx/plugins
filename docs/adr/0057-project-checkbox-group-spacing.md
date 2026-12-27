# ADR-0057：新建项目勾选项分组与间距统一

- 状态：Accepted（2026-12-27；实施票已合并；审查修复见 ADR-0060）
- 关联：`plugins/webxui/package/payload/web/projects/app.js`、`plugins/webxui/package/payload/web/projects/app.css`、`plugins/webxui/package/payload/web/workbench.css`

## 背景

用户指出新建项目两个勾选项的间距不好看。截图显示：`无页面应用 ?` 与 `快速交付 ?` 之间只有普通行内空白，组间距小于/接近组内间距；复选框、文本、`?` 三者尺寸/行高不统一，分组不清晰。

## 事实

- `formDialog` 把每个 checkbox 单独作为 `<label class="check-row field-checkbox">` 直接放进 `.dialog-body`；两个 label 之间是 DOM 换行空白（约一个空格），没有分组容器。
- `.check-row` 只有 `display:inline-flex; align-items:center; gap:7px; margin:5px 0`，没有组间距；`.field-hint` 15px 圆；原生 checkbox 尺寸随浏览器默认，文本行高继承 body。
- 截图里第一项的 `?` 与第二项 checkbox 几乎粘连，视觉分组弱；这是纯 CSS/结构问题，不涉及功能。

## 决策

1. `formDialog` 渲染时把连续的 checkbox 字段包进 `.check-row-group` 容器；每个字段仍是独立 `label.field-checkbox[data-field=...]`，保持 `showIf`/取值逻辑不变。
2. 统一样式：
   - `.check-row-group { display:flex; align-items:center; flex-wrap:wrap; gap:24px; margin:8px 0; }`（组间固定 24px）；
   - `.field-checkbox { display:inline-flex; align-items:center; gap:6px; margin:0; min-height:24px; line-height:24px; font-size:13px; white-space:nowrap; }`（组内固定 6px，垂直居中）；
   - `.field-checkbox input[type="checkbox"] { width:15px; height:15px; margin:0; flex:0 0 auto; accent-color:var(--primary); }`；
   - `.field-hint { width:16px; height:16px; flex:0 0 auto; margin-left:2px; }`（统一提示圆圈尺寸，不再挤下一项）。
3. 工作台创建表单的 `.wb-check` 同步 `line-height`/checkbox 尺寸/`?` 间距，保证同样观感。
4. 测试：workbench-ui 增加静态断言（`.check-row-group` 存在、gap 24px、field-checkbox gap 6px、checkbox 15px）；只升 WebXUI 0.3.190（与 ADR-0056 同版发布）。

## Implementation

- 实施分支 `fix/155`（#154 追加）；与 ADR-0056 同版 WebXUI 0.3.190。
- `formDialog` 连续 checkbox 字段包进 `.check-row-group`（flex + 24px gap）；每个 label 仍独立 `field-checkbox[data-field]`，取值/showIf 不变。
- `projects/app.css`：`.check-row` gap 6px/line-height+min-height 24px；checkbox 15×15 accent-color；`.field-hint` 16×16 + margin-left 2px；`.wb-check` 同步 6px gap、24px 行高、15px checkbox、16px tip。

## Verification

- `workbench-ui-test.mjs`：**29 passed**（含新增组间距断言：组容器、24px/6px gap、15px checkbox、16px tip）。
- 真实宿主（2026-12-27，webxui 0.3.190 运行中）：安装资产 `projects/app.css` 含 `.check-row-group`（gap 24px）、`.field-checkbox input` 15px、`.field-hint` 16px；`projects/app.js` 渲染 `check-row-group`。
