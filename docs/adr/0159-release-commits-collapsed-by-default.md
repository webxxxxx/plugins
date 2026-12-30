# ADR-0159：发布详情页提交记录默认折叠

- 状态：Accepted（2026-12-31）
- 相关：ADR-0156（发布详情入口）、WebXUI 工作台发布记录 UI

## 背景与当前事实

- 用户截图反馈：`zword` 发布详情页的“发布提交（51）”直接把 51 条提交记录全部平铺出来，页面很长；用户要求提交记录默认折叠，可以点击展开。
- 代码事实：
  - `plugins/webxui/package/payload/web/workbench-details.mjs::renderReleaseDetail` 在附件之后渲染提交记录：
    `const commitTitle = row.status === "published" ? "发布提交" : "待发布提交";`
    `const commitSection = section(`${commitTitle}（${commits.length}）`);`
    然后把 `ul.wb-list` 直接 `commitSection.append(list); root.append(commitSection);`。
  - `section(title)` 返回 `<section class="wb-detail-section">`，内部是 `.wb-section-head > h3` 和内容；没有任何折叠控件。
  - 提交条目的内容（sha 前 7 位、subject、author、title 完整 sha）与顺序已经正确，截图里只是全部展开后的显示。
  - `workbench.css` 现有 `.wb-detail-section` 只提供上分隔线/间距；无提交区折叠样式。`workbench.html` 的 plugin-ui 静态资源走 `Cache-Control: no-cache` + ETag，不需要额外指纹。
  - `scripts/workbench-ui-test.mjs` 已有对 `renderReleaseDetail` 文案（`发布提交`/`待发布提交`）和附件操作按钮的静态断言，没有折叠断言。

## 决策

1. **提交记录使用原生 `<details>/<summary>` 默认折叠**
   - `renderReleaseDetail` 把提交区从 `section(...)` 改为 `<details class="wb-detail-section wb-release-commits">`（不设置 `open`，默认关闭）。
   - summary 使用 `class="wb-section-head wb-release-commits-toggle"`，内部 h3 保持标题 `${commitTitle}（${commits.length}）`，既显示已发布/待发布语义与提交数量，也作为点击展开的标题。
   - 提交 `ul.wb-list` 放在 details 内部，条目内容与顺序不变。
   - 已发布与待发布的提交区都采用默认折叠；无提交时不渲染该区（与现行为一致）。
2. **展开/收起样式**
   - summary 设 `cursor: pointer`、`user-select: none`、隐藏浏览器默认 marker，并用 CSS 画一个向右的小箭头；`details[open]` 时箭头旋转为向下。
   - 关闭时 summary 紧贴分隔线，展开时在提交列表前恢复原有间距；复用 `.wb-section-head h3` 与 `.wb-detail-section` 的颜色/字号/边框令牌。
3. **测试与验证**
   - `workbench-ui-test.mjs` 增加静态断言：提交区是 `details`、标题在 `summary` 中、不设置 `open`、提交列表仍在 details 内；CSS 有开关指针/箭头和 `[open]` 箭头旋转规则。
   - `node --check workbench-details.mjs`、`node scripts/workbench-ui-test.mjs` 通过；用最小 DOM 桩执行 `renderReleaseDetail`，确认输出 details 不带 `open`、包含 summary 标题与提交 ul。
   - 重建安装 WebXUI 插件；核对安装后的 `workbench-details.mjs`/`workbench.css` 与源文件哈希一致。

## 取舍与边界

- 折叠是纯展示改动，不改变发布详情数据、提交内容、附件、票据列表或任何后端接口。
- 使用原生 details，键盘（Enter/Space）与屏幕阅读器的展开语义由浏览器提供；不引入 JS 状态或持久化展开状态。
- 每次重新渲染发布详情默认收起；用户打开后在同一 DOM 内可自由展开/收起，切到别的详情再回来会回到默认折叠。这一行为符合“默认折叠”的要求。
- 本轮只处理发布详情页的“发布提交/待发布提交”，不折叠附件、已完成票、未完成票等其他区块。

## 验证结果（2026-12-31）

- 语法与单测：`node --check plugins/webxui/package/payload/web/workbench-details.mjs` 通过；`node plugins/webxui/scripts/workbench-ui-test.mjs` **54 tests passed**（新增 `release detail commit history is collapsed by default`）。
- DOM 结构：临时最小 DOM 桩执行 `renderReleaseDetail`，输出 `DETAILS.wb-detail-section.wb-release-commits` 无 `open` 属性，包含 `SUMMARY`（`发布提交（1）`）与 `UL` 提交列表，运行时校验通过；临时脚本已删除。
- 插件构建（分支验证用）：`webxui-0.3.211-x86_64-pc-windows-msvc.spk` **14,294,528 B**、SHA-256 `d7ad67d0...d28a33c6`；替换安装并启动 WebXUI 0.3.211，PID **2260**；安装二进制与分支 `out/webxui.exe` 哈希一致（`788657f9...cedd1df2`）；安装后的 `workbench-details.mjs`（SHA-256 `3854ecc0...90975128`）与 `workbench.css`（`628179d8...9739df12`）和源文件一致，均包含 `wb-release-commits` 折叠实现。
- 行为：发布详情页默认只显示“发布提交（N）/待发布提交（N）”标题行，提交列表 DOM 存在但由原生 details 隐藏；点击 summary 展开、再次点击收起；提交条目内容/顺序、附件、已完成票、未完成票不变。
- 合并后 main 重建：同一源码在 main 路径重建产出 spk **14,275,584 B**、SHA-256 `cb2efff6...bfb3472c`；替换安装并启动后 PID **5980**，安装二进制与 main `out/webxui.exe` SHA-256 一致（`dfa1f7f9...aff4dff5`）；安装后的 `workbench-details.mjs`/`workbench.css` 仍与源文件哈希一致。
