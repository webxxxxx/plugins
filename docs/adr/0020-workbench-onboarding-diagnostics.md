# 工作台宿主引导与诊断（票 14 切片）

## Status

Accepted（2026-12-26，主线票 14；诊断/runbook 已交付；后续真实宿主 dogfood-10 全链路已跑通，见 ADR 0024；其余未完成项见正文与 runbook）。

## Context

票 14 要求宿主前置诊断、技能目录引导、simple tracer bullet 与 complex dogfood 端到端验收。
当前环境没有安装真实 svcd 宿主/模板/store/agent 运行时，无法执行真实发布/安装/浏览器冒烟；
先落地可自动验证的诊断与可执行 runbook，避免误导用户。

## Decision

1. **`wb_diagnostics {project_id?}`**（只读，不改危险配置）：
   - 自动检查：`git --version`、项目存在与工作区目录、complex 的 `.workbench`/`.scratch/<slug>`
     布局、发布记录数量（信息项）、agent 插件 `status` 可达、`workbench.pipeline` 是否已注册
     （经 FlowHost::flow_def）；
   - 返回 `{ok, checks:[{id,ok,required,detail}], missing, manual:[...]}`；`ok` 只由 required
     检查决定；manual 列出 template/store/turso/openai/Rust/allow_insecure_install/flow_max_runs/
     共享技能目录与 skills_root 等无法自动验证的前置；
   - 不自动修改宿主配置、签名密钥或安装权限。
2. **`docs/workbench-runbook.md`**：宿主前置、诊断调用、离线可执行测试、真实宿主浏览器冒烟
   命令（PLUGIN_URL）、simple tracer bullet 步骤、complex dogfood 目标路径与已知未完成项。
3. **技能目录**：文档写明汇总 agent `payload/skills/matt-pocock-skills` 与 `plugins` 仓 `skills/`
   并设置 `skills_root`；本票未自动物化/修改配置（避免在无宿主环境写错配置）。
4. **测试**：`workbench::tests::diagnostics_reports_prerequisites_and_manual_checklist`（假宿主
   注册 pipeline + 假 Agent status）：验证 required 检查全 ok、manual 含 store/skills_root，
   无 project_id 时仍检查 agent 等；workbench 累计 18 项通过。

## 未完成（阻塞票 14 端到端验收）

- simple tracer bullet 与 complex dogfood **未在真实宿主执行**；缺 host+template+store+签名+
  本地安装+agent 的真实安装环境。
- 技能目录自动物化/agent skills_root 配置未实现。
- 宿主引导安装/配置流程（自动或交互）未实现；诊断仅报告。
- 流水线端到端（票 11 缺口）、编辑器换绑（票 10 缺口）、真实发布/安装/回滚（票 13 缺口）
  仍待补齐；在这些补齐并在有宿主的机器上跑通冒烟前，不能宣称端到端验收完成。

## 追加：技能目录物化（本机）

- `D:\svcd\data\skills` 汇总 agent 自带 matt-pocock-skills（39 个 SKILL.md）与 plugins 仓
  `skills/svcd-plugin`、`skills/webxui`，总计 41 个 SKILL.md；
- agent config `skills_root` 设为该目录（备份旧配置），重启 agent 后 `agent.state` 正常；
- `wb_diagnostics` 的手动前置清单仍列出该项（不自动修改配置）。
