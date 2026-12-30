# ADR-0138：原型真实预览与 PageCodec 约束对齐

## 背景与事实

- 复杂项目的原型页面是 `webxui/pages/*.svelte`。编辑器通过 PageCodec 把页面读成 PageDoc 才能可视化编辑；解析失败的页面在 WebXUI 编辑器里以“源码模式”占位，只允许修改原始源码。WebXUI 仓 ADR-0019 决定这类页面仍必须能在编辑器内看到真实构建预览。
- 原型提示词 `plugins/webxui/package/prompts/prototype.md` 当前同时要求“保持页面可被 WebXUI 编辑器可视化编辑”和“标准 Svelte 事件（onclick/oninput 等）”，却没有写明 PageCodec 的事件必须是 `createPageAction(...)`，也没有说明 `{#each}` 中直接写 `{item}` 文本会被拒绝。共享技能 `skills/webxui/SKILL.md` 与 `skills/webxui/reference/frontend.md` 同样只写“标准事件”。
- 真实项目 `proj-9aa71b222992`（标题 `baidu`、工作区 `D:\bd`）的两个页面由原型代理生成：
  - `home.svelte` 含 `onclick={submit}`、`onclick={pickWord}`、`onclick={clearHistory}`，并有 `{#each data.navLinks as item}` 内 `<button>{item}</button>`；
  - `search.svelte` 含 `onclick={goHome}`、`onclick={submit}`，以及 `onMount`、localStorage、`window.location.hash` 等页面级逻辑。
- 两页均能通过 `svelte_build` 的 Vite 构建，真实预览 `#/home` 与 `#/search` 在浏览器中完整显示且无控制台错误；但编辑器分别报“组件 home-topnav-item 的文字只支持静态文本或单一数据路径”和“原生事件 button.click 必须写成 createPageAction([...]) 或 createPageAction([...], data)”。故障不是构建或预览服务，而是提示词让模型写出了与 PageCodec 明确冲突的源码。
- 当前 `wb_stage_check` 的 prototype 分支只检查页面存在、组件清单和源码 hash，没有 PageCodec 校验；WebXUI 插件运行时也不是 JS/Svelte 解析器。要求“所有合法 Svelte 页面都必须可视觉编辑”既不成立，也会阻止高保真交互原型提交确认。
- 工作台 G2 逐页确认原本就调用真实 `svelte_build` 并通过预览服务截图，不依赖 PageCodec；因此源码模式页面不应被 G2 门禁误拒。

## 决策

1. **优先可视化可编辑，允许明确的源码模式例外**
   - 原型代理默认继续交付 PageCodec 可往返页面。
   - 确需任意 Svelte/JS 交互（例如浏览器历史、localStorage、搜索运算或完整路由）时，允许页面以源码模式交付；必须通过 `svelte_build`，并在最终回复中明确说明“可视化编辑受限，请用真实预览评审”。不得把源码保存成功或 Vite 构建成功伪报成可视化可编辑。
2. **原型提示词补全 PageCodec 语法契约**
   - 原生事件与组件事件只写 `createPageAction(steps, data?)` 形式，从项目 `webxui/lib/webxui/page-action` 导入；当步骤引用 `data` 时传 `data`。普通函数事件（`onclick={submit}` 等）会退到源码模式，不能同时承诺可视化编辑。
   - 页面文字只写静态文本或单一数据路径；`{#each}` 内不要直接写 `{item}`，页面项用对象并提供 `{item.field}` 等可遍历路径；多个数据片段拼接、三元表达式、函数调用不在可编辑子集内。
   - 静态页面跳转优先写 `<a href="#/<page>">`；需要任意路由、搜索、历史或存储逻辑时按上面的源码模式例外说明，不用假的 `createPageAction` 包一层任意函数。
   - 保留现有 core 约束：根 `data-wx-id="root"`、每节点唯一 `data-wx-id`、内置组件或原生 HTML/SVG、静态 `$state` 数据、`bind`/单路径/单分支、不 import 项目自定义组件。
3. **同步共享技能与参考**
   - 更新 `skills/webxui/SKILL.md` 与 `skills/webxui/reference/frontend.md`，把“标准 Svelte 事件”改成条件明确的两条路径：保留 PageCodec 可编辑时必须 `createPageAction`；源码模式页面才允许任意事件函数。
4. **不做运行时 PageCodec 门禁**
   - 不把 PageCodec 解析塞进 Rust 阶段检查，也不因无法可视化编辑而拒绝原型确认；构建成功和真实预览可评审是 G2 的前提。编辑器源码模式的真实预览由 WebXUI ADR-0019 实现。
5. **测试回归**
   - 提示词测试断言 prototype、共享技能与前端参考明确出现 `createPageAction`，并移除旧的“标准 Svelte 事件（onclick/oninput 等）”误导措辞；保留现有 root、data-wx-id、内置组件、禁止自定义组件、禁止单独原型 JSON 等断言。

## 取舍与边界

- 这不会自动把 `D:\bd` 已生成的两页改成 PageCodec 可编辑；它们可以通过 WebXUI 的真实预览查看与源码编辑，但若要以可视化方式修改，需要按新约束重新生成/重写页面。该重写是后续单独的用户动作，不在本次自动覆盖用户页面。
- 本决策不放宽 PageCodec，不新增“任意 JS 也往返”的承诺；源码模式仍是明确可见、可构建、可评审的降级路径。
- PageCodec 兼容是原型生成质量要求而非宿主硬门禁；若未来需要自动检查，必须先提供可靠的跨语言解析入口，再另立 ADR，不能用正则或“包含某字符串”冒充解析。
- 本次仅修正原型阶段及共享技能中的误导措辞；开发/规格阶段提示词中“最终应用使用标准 Svelte 事件”的表述不表示所有最终页面必须 PageCodec 可编辑，后续若角色定义需要收紧另行决策。

## 验证方式

- WebXUI 插件 `workbench_stage_prompts_do_not_require_tailwind` 扩展断言并通过；`node tools/size-lint.mjs` 不新增违规；`git diff --check`。
- WebXUI 仓按 ADR-0019 完成编辑器真实预览实现、单测与浏览器冒烟，并同步构建后的编辑器到插件。
- 替换安装后，使用真实宿主 token 打开 `D:\bd` 的 `home`、`search`，确认编辑态与预览态都显示真实页面，截图留存；核验逐页确认仍只要求构建成功，原型页面可继续通过工作台确认（不要求把两页先重写成 PageCodec 子集）。
- 验证结果：
  - `cargo test --offline workbench_stage_prompts_do_not_require_tailwind` 通过；新增断言覆盖 prototype/共享技能/前端参考必须含 `createPageAction`、源码模式与模板文字限制，并验证 prototype 不再含“标准 Svelte 事件（onclick/oninput 等）”误导措辞；原有 root、data-wx-id、内置组件、禁止自定义组件、禁止单独原型 JSON 数据文件断言保留。
  - WebXUI 插件全量串行测试 **208 passed**；Agent `node tools/size-lint.mjs` 仍为既有 5 条违规与 1 条过期白名单，无新增违规；文档 `git diff --check` 通过。
  - WebXUI 仓实现真实预览后，全量前端 **190 文件 / 1425 passed**、`pnpm run typecheck`、`pnpm run build:editor` 与浏览器冒烟通过；编辑器同步进插件并构建替换安装 WebXUI 0.3.211（PID 48464）。`D:\svcd\data\skills\webxui` 的 `SKILL.md` 与 `reference/frontend.md` 已与 `skills/webxui` 源哈希一致。
  - 真实宿主打开 `D:\bd` 的 `home`、`search`：编辑器编辑态/预览态均显示真实百度页面内容，替换安装后不再只剩只读警告；真实点击“构建并刷新”调用 `svelte_build` 并更新 `D:\bd\webxui\dist\index.html`。两页未自动重写，工作区源码无变化，原型状态仍为 draft/未确认。
  - 同步更新 `docs/workbench-runbook.md` §99；WebXUI 编辑器 README 记录源码模式真实预览行为。

## 更新：源模式画布改用 Shadow DOM（ADR-0020 / ADR-0139）

- 用户随后判定 iframe 画布“太卡不可行”，选择 AST 可视孤岛 + Shadow DOM 编译态运行时。编辑器源码页画布不再使用 iframe；`svelte_build` 增加可选 `island` 参数产出可挂载的 island bundle，详见 [ADR-0139](0139-svelte-build-island-bundle.md) 与 WebXUI 仓 ADR-0020。原真实预览路由保留给独立打开/工作台确认，不用于编辑器画布。
