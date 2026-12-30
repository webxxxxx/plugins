# ADR-0153：无页面应用使用专用提示词并禁止页面写入

- 状态：Accepted（2026-12-31）
- 相关：ADR-0075（标准 Svelte 工程脚手架）、ADR-0152（复杂项目不生成默认页面）

## 背景与当前事实

- 用户指出：复杂项目勾选“无页面应用”（`headless: true`）后，阶段提示词仍出现前端架构约束和页面交付约束，询问是否影响。当前事实是影响，而且不是单份文案遗漏。
- `plugins/webxui/package/prompts/requirement-initial.md` 与 `requirement-added.md` 无条件附加“架构约束”和“页面交付约束”；前者包含页面源、编辑器可编辑性和 `data-wx-id` 要求。
- `spec-review.md` 开头直接写“G2 之后的规格复核阶段。原型已经用户确认”，要求调用 `wb_prototype_pages_list`、读取 `webxui/pages/*.svelte` 逐页对照、核对页面 hash 与 G2 快照。`spec-complete.md` 仍检查页面与 PageCodec。
- `dev-ticket.md` 的开发步骤强制加载 `webxui` 页面/组件技能，要求用 Svelte 页面源实现，并附加整段 PageCodec/`data-wx-id` 约束。`plugins/webxui/src/workbench/dev.rs::dev_prompt` 只传 ticket/workspace/effort 等变量，没有按 `project.headless` 区分。
- `plugins/webxui/src/workbench/prompts.rs` 只做 `{{变量}}` 替换；`wb_prompt_render` 不读取项目类型，flow 的 prompt 节点也不传 `headless`。headless 只影响路由：`wb_requirement_route` 把需求从 G1 直接送往 `spec`；随后仍使用同一份 `spec-review` prompt，后续仍使用同一份 `spec-complete` 与 `dev-ticket`。
- 现有 `prompts` 目录只有 6 个基础模板；`workbench/tests/prompt_tests.rs` 当前要求**每个**模板都包含 `data-wx-id`，会把页面约束继续固化到所有项目类型。
- 后端已有 headless 分支：进度/门检查跳过原型，原型确认相关能力拒绝 headless；但 `wb_prototype_page_save` 目前只检查“复杂项目”，没有检查 headless；`svelte_pages::write` 只按 workspace/kind/name 写文件，没有读取项目 headless 元数据，因此 agent 可以通过页面写工具或原型保存接口绕过无页面应用语义。
- headless 仍是标准 spk 工程：保留 `webxui/` 前端壳、构建与发布链路，后端在 `src/`，业务状态走后端 state；因此不能把所有前端/工程提示词统统删掉。

## 决策

1. **增加 5 份 headless 专用模板**
   - 新增 `requirement-initial-headless.md`、`requirement-added-headless.md`、`spec-review-headless.md`、`spec-complete-headless.md`、`dev-ticket-headless.md`。
   - headless 模板保留标准 spk、`webxui/` 前端壳可构建、Rust 后端、后端 state、deck 工作流、worktree 与工具使用约束；删除页面交付、页面编辑锚点、PageCodec、原型确认、G2 快照、页面 hash 等要求，并明确禁止创建/修改 `webxui/pages/*.svelte`、禁止把页面/编辑器/原型/G2 写成验收项。
   - 基础（有页面）模板保持现状；无页面应用仍可通过需求、规格和开发流程完成纯后端/数据/接口能力。
2. **按项目类型选择提示词**
   - prompt 渲染器新增项目感知入口：headless 项目在 5 个阶段名称上映射到 `<name>-headless.md`；headless 项目请求 `prototype` 提示词直接拒绝；headless 专用文件缺失时直接报错，不静默回退到有页面模板。
   - `wb_prompt_render` 从 `variables.project_id` 读取已登记项目（找不到项目时保持原有基础模板行为，兼容历史测试/预览）；`dev_prompt` 直接把 `project.headless` 传入同一项目感知入口。flow 的 prompt 名称与变量保持不变，避免修改 flow 图。
   - 响应仍返回请求的 `name`；选择变体只在渲染器内部发生。
3. **服务端阻止 headless 写页面**
   - `svelte_pages::write` 在写入前读取 `<workspace>/.workbench/project.json`；当 `kind == "complex"` 且 `headless == true` 时，拒绝 `kind == "page"` 的创建/修改并返回含“无页面应用（headless）”的错误。组件写入保留，删除页面保留用于清理遗留页面，简单项目/有页面复杂项目不受影响。
   - `wb_prototype_page_save` 在复杂项目检查后立即拒绝 `project.headless`，防止通过原型保存接口绕过页面写入保护；已有 `wb_prototype_page_confirm` 的 headless 拒绝不变。
4. **更新测试与文档**
   - prompt 文件测试列出全部 11 个模板：有页面模板仍需 `data-wx-id`；headless 模板必须含“无页面应用”且不含 `data-wx-id`/`PageCodec`/原型页面读取指令。
   - Rust 测试覆盖项目感知渲染（headless/有页面）、`dev_prompt` 选择、页面写入拒绝、组件写入允许、切回有页面后恢复写入，以及原型保存接口拒绝 headless。
   - runbook 新增本节记录，ADR 回写验证结果。

## 取舍与边界

- 仍然保留 headless 项目的前端壳与构建/发布提示，不会把“无页面应用”错误实现成“没有前端工程”。
- prompt 变体只覆盖当前 5 个阶段；原型模板对 headless 不再可达，直接调用也会拒绝。
- `svelte_file_write` 的服务端保护只覆盖该能力和 `wb_prototype_page_save`；agent 若用任意 shell/文件工具直接写磁盘仍可能绕过，这是当前工具边界。headless 提示词明确禁止页面工作，正常开发流程应通过受控写工具操作源码。
- 项目被重命名为有页面应用后，后续渲染和新写入使用最新元数据；已经开始的旧会话不会重写历史 prompt。
- 不修改历史页面和用户文件；headless 中遗留的页面仍可通过删除接口清理，不会被自动删除。

## 验证方式

- Rust 定向：prompt 文件测试、`wb_prompt_render` 的 headless/有页面变体测试、`dev_prompt` 测试、`svelte_pages` 写入保护测试、headless 工作台原型保存拒绝测试。
- Rust 全量测试；确认现有有页面复杂项目与简单项目提示词仍走基础模板。
- 重新构建/安装 WebXUI 插件并重启，向真实 `zword` 项目渲染 requirement/spec/dev 提示词，确认只返回 headless 约束、无页面编辑器要求；对 `zword` 调用 `svelte_file_write(kind=page)` 应返回无页面错误且不产生文件。
- 复核安装版 prompt 文件与源码一致；`D:\test`、`D:\bd` 与简单项目 `test` 的页面保持不变。

## 验证结果（2026-12-31）

- Rust 定向：prompt 相关 4 项通过（含新增 headless/有页面渲染与 `dev_prompt` 分支测试）；headless 相关 3 项通过（含 `svelte_file_write` 页面拒绝、原型保存拒绝和专用提示词渲染）；原 `prompt_tests` 的 11 个模板清单与 headless 审计断言通过。
- Rust 全量：`cargo test --offline --manifest-path plugins/webxui/Cargo.toml -- --test-threads=1` **234 passed**（130.75 s）。
- 安装：重建并安装 WebXUI 0.3.211，运行 PID **19428**；`out/webxui.exe` 与安装二进制 SHA-256 一致（`fa4052598a469a7f13cfaea4fd33a576c91526b5a833fc251510401a2cc5acb0`）。SPK 14,234,624 B、SHA-256 `5af1e7e4...29e875`。安装目录 `0.3.211/prompts/` 含全部 5 个 `*-headless.md`，与源码 SHA-256 一致。
- 真实 `zword` 提示词（`wb_prompt_render`，project `proj-755a00e15aed`）：requirement-initial、requirement-added、spec-review、spec-complete、dev-ticket 均返回含“无页面应用”的专用内容（长度分别 1043、1151、1343、833、2641 字符），不含 `data-wx-id`、`PageCodec`、`页面交付约束`；`prototype` 提示词被拒绝并返回“无页面应用”。有页面复杂项目 `proj-36c45b3695d9` 的 requirement-initial 仍含“页面交付约束”和 `data-wx-id`。
- 服务端保护：对 `zword` 调用 `svelte_file_write(kind=page)` 与 `wb_prototype_page_save` 均返回“无页面应用”错误，均未产生 `webxui/pages/headless-prompt-probe.svelte`；`zword` 的 `webxui/pages` 仍为空。单元测试另验证了 headless 组件写入允许、切回 `headless:false` 后页面写入恢复。
- 未改动用户页面：`D:\test\webxui/pages/home.svelte` SHA-256 仍为 `efae50be...d08d948d6`，`D:\bd\webxui\pages\home.svelte` 仍为 `d83651a3...82ccfded`。临时提示词探针与日志已清理。
