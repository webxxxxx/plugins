## Agent skills

### Issue tracker

Issues and specs live in this repo's GitHub Issues, driven by the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

Default five triage roles: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one root `GLOSSARY.md` plus ADRs in `docs/adr/`. See `docs/agents/domain.md`.

## 工作副本

`research` 子代理在这个工作副本里干活，会切到自己的 `research/<name>` 分支并留在那儿。父会话每次 `git add` / `git commit` 之前先跑一次 `git branch --show-current`，确认自己在 `main` 上；子代理结束后也要检查 HEAD 是否回到了 `main`。

## 开发流程（强制）

任何开发任务（新功能、修复、重构）都必须按以下顺序，缺一不可：

1. **先落 ADR 与事实文档**：在 `docs/adr/` 写或更新 ADR，记录背景、当前代码/运行事实（文件、路径、行为与约束）、决策、取舍和验证方式；同步相关文档（runbook、能力/接口说明、README、GLOSSARY 等）。ADR 和相关文档必须留事实依据，不能只写方案或愿望；不得先写代码再补文档。
2. **再开票**：在 issue tracker 建票，写明范围、验收、依赖和 ADR/文档链接；没有票不开工。
3. **最后实现**：在票的 worktree/分支里按 ADR 契约实现并补测试；合并前回写验证结果、未解决次要项和事实变化。
4. **代码审查按需**：只有用户明确要求时才执行 code review/两轴 review；未要求时不自动派子代理做审查，也不把审查作为合并前必经步骤。测试、构建和仓库规定的自检照常完成。

## 仓库结构

- `sdk/rust`：协议壳 crate `svcd-plugin`；`sdk/llm`：共享模型 provider 协议层 crate `svcd-llm`；`sdk/c`：单头文件壳；`sdk/shell`：POSIX sh 壳；`sdk/powershell`：PS 壳；`sdk/web`：浏览器 toolkit（无构建步骤）
- `samples/{hello,hello-c,hello-shell,hello-powershell}` 是四份等价的手写参考实现（同一组五能力），不要手改模板来迁就它们
- `tools/cli` 是 Rust 工具链 `plugin-tools`（单二进制）：`template` 建项目、`build` 构建打包、`dev` 装并启动、`devkey`、`sync`、`check`
- `tools/cross-env.sh` 是三元组到交叉工具链的唯一表；`tools/pack.sh` 在 docker 里打包（给 `build.sh` 的信号是 `SVCD_DOCKER=1`）。改构建脚本前先看这两个，别自己拼 `CC`/`AR`。这张表只约束本仓库插件的构建脚本；模板生成给用户项目的脚本必须自包含，不依赖本仓库工具表，交叉编译器由项目 `build.json`/环境变量（如 `CC`）提供
- `tools/tag.py` 是发布用的打 tag 脚本：`python tools/tag.py all patch` 发 `v*`（plugin-tools 升一版，只有代码变化的插件才升版），`python tools/tag.py <plugin> patch` 发 `<plugin>-v*`，顺带改版本文件和 `Cargo.lock`
- 每个插件的 `package/` 是唯一打包根：打包器不过滤任何文件，源码必须留在它外面

## 写插件

新增插件、改插件代码、改 `sdk/` 之前先读 `skills/svcd-plugin/SKILL.md` 的决策表和验收命令；完整细节、SDK 与边界在 `README.md`。

## 文件大小与模块拆分

- 运行 `node tools/size-lint.mjs` 检查 `plugins/agent` 的源码预算：生产行 ≤ 700、总行数 ≤ 1,200；`plugins/agent` 下的 Rust `src/**` 与前端 `package/payload/web/**/*.js` 都计入。
- 存量超预算文件登记在 `tools/size-budget.json`，**只许降不许升**；新增文件超过预算直接失败。改到白名单文件时，除非票面明确批准调整基线，否则必须先拆出模块或净减少。
- 拆分以变化域/模块为单位，不以行数为单位；纯拆分提交只移动代码、改模块路径与可见性，不同时改行为，并在每步后跑对应测试。
- 新行为必须落在其所属能力模块；`plugin/mod.rs` 只保留状态、构造和分发，`session/mod.rs` 只保留会话状态、生命周期与 `run_turn` 编排。模块归属见 `plugins/agent/README.md`。
- 改动 size-lint 这类 guardrail 时必须跑 `node tools/size-lint.mjs --selftest`，先证明坏输入能红、恢复后能绿。
