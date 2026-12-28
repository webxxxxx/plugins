# 0102 工作台 flow 提示词与宿主 webxui Skill 一致性

## 背景与事实

- flow 通过 `webxui.wb_prompt_render` 读取插件安装包 `package/prompts/*.md`：
  - pipeline/complete 使用 `requirement-initial`、`requirement-added`、`prototype`、`spec-review`、`spec-complete`；
  - 开发阶段由 Rust `wb_dev_run` 读取 `dev-ticket`。
- 这些 prompt 文件在插件源码与已安装插件 `D:/svcd/data/plugins/webxui/0.3.210/prompts/` 中 diff 一致，内容已是标准 Svelte 5 + Vite + Tailwind 架构，无旧 A2UI 流程指引。
- 但 prompt 要求 agent 调用 Skill 工具加载 `webxui`，宿主的共享技能目录 `D:/svcd/data/skills/webxui` 仍是旧 A2UI 版本（`page_apply`/`functionCall`/`UiStore`/旧 ops 指令），和 prompt 的标准 Svelte 约束冲突。
- 最新技能源在 `plugins` 仓库 `skills/webxui/`（标准 Svelte 架构、`svelte_files_*`、`svelte_build`、UI Pack、组件清单元数据）。

## 决策

- 将 `plugins-native/skills/webxui/` 完整同步到宿主 `D:/svcd/data/skills/webxui/`，覆盖旧 A2UI 版 skill/REFERENCE/frontend。
- flow prompt 文件本身不重写；继续使用插件包内最新版本，由 `wb_prompt_render` 读取。
- 后续插件发布/宿主技能目录变更时需同步该目录；本机已核对 diff 为空。

## 验证

- `diff -rq plugins-native/skills/webxui D:/svcd/data/skills/webxui` 无差异；
- prompt 文件源码/安装目录 diff 无差异；
- 宿主 skill 只保留标准 Svelte 说明，旧 A2UI 仅作为“不要使用”的禁止项。
