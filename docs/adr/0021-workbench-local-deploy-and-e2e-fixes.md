# workbench 本机覆盖部署与实机 E2E 修复

## Status

Accepted（2026-12-26；本机 svcd 0.2.15 + webxui 0.3.93 + agent 0.41.127 覆盖部署，workbench 领域/UI 实测通过；simple 发布与完整流水线 dogfood 的后续结果见 ADR 0024）。

## Context

用户授权把本次构建直接覆盖部署到本机 `D:\\svcd` 宿主（config/data 在 `d:\\svcd`，原 svcd 0.2.14 带 gui feature）。部署后对工作台能力、UI 与浏览器冒烟做真实宿主验证，暴露并修复了之前离线测试覆盖不到的问题。

## Deployment

- 备份旧宿主二进制到 `D:\\svcd\\backup-workbench-20261226-172853\\`（svcd/svc/plugin/flow/mcp.exe；旧 flow 文件也备份在 `flows-stale/`）。
- plugin-manager main `b40c4032` 用 `cargo build --release --features gui,flow,http` 构建 0.2.15（features flow,gui,http），覆盖 `D:\\svcd\\{svcd,svc,plugin,flow,mcp}.exe`；`svcd stop/start` 后用 `/api/v1/version` 确认 0.2.15。
- plugins main（含票 07–14 切片）用 `plugin-tools build --platform x86_64-pc-windows-msvc` 构建 SPK：
  - agent 0.41.127（65 能力）`plugin install --strategy replace`；
  - webxui 0.3.93（115 能力）`plugin install --strategy replace`，必要时 `plugin enable/start webxui`。
- 旧二进制/旧 flow 文件可从备份目录恢复。

## Fixes found by real-host E2E

1. **webxui 打包路径**：`package/flows/` 会被 plugin-tools 识别为复合应用（manifest 带 flows → `is_composite`），宿主不再启动插件自身 exec（`webxui` 安装后一直 stopped、start 无进展）。改为随包 `package/workbench-flows/`；启动同步目录在安装布局下解析为 `plugin_dir/current/<version>/workbench-flows` 或 `plugin_dir/package/workbench-flows`。因 `SVCD_PLUGIN_DIR` 实际是插件根/版本布局，实测用直接/current 版本/package 三候选。
2. **启动时同步 Peer 未就绪**：插件 main 在 `serve` 前直接调 `svcd.flow_def_put` 会失败且不重试。改为后台线程每 250ms 重试（最多 20 次）；`flow_def` 读遇到宿主返回“不属于插件”（尚未登记）按不存在处理，从而首次能 `put_flow` 创建自有 flow。
3. **flow id**：宿主插件自有 flow 约定为 `<plugin>.<id>`，发布定义为 `webxui.workbench.pipeline`；`wb_flows_cleanup` 清理/`diagnostics` 检查同一 id。曾因早期手动注册留下 owner 记录但 flow 文件缺失，导致 put 被拒；移除陈旧 owner（已备份）后由启动同步重新登记。
4. **插件进程内 git 子进程挂起**：真实宿主里 `wb_project_create` 的 `git config user.name/email` 挂在继承的 JSON-RPC 标准流/console 上（30s 超时，文件半写）。修复：所有 git 子进程 `stdin/stdout/stderr` 断开、`GIT_TERMINAL_PROMPT=0`、Windows `CREATE_NO_WINDOW`；初始化用直接写 `.git/config` 的 user 段替代两次 `git config`。`dev.rs` 的 `git status --porcelain` 同样处理。
5. **agent 能力返回值是 MCP 信封**：`PeerAgentHost` 直接把信封 `{content:[{type:text,text:"{...}"}]}` 当对象，`project_open` 报“没有返回项目名”。当时改为经 `crate::peer_json` 解包/判 `isError` 后再解析；根因是宿主桥漏投影，后续已在 `svcd.call` 同步回复补统一投影（见本节修订）。修复后真实 `wb_dev_ticket_start` 创建 agent 后台会话、`wb_agent_execution_get` 正常。
6. **工作台 UI 初始化竞态**（实机 Edge 冒烟发现）：
   - `run()` 在 `state.busy` 时丢弃动作；创建成功后内部再调 `refresh()` 也被丢弃（点击无反应）。改为 Promise 串行队列，且拆 `refreshNow()` 供已持锁动作直接调用；
   - 页面模块脚本加载前表单已被提交（原生提交清空表单），加 `document.documentElement.dataset.workbenchReady = "1"` 标记，冒烟等该标记；
   - 冒烟脚本把 `background_page` 扩展目标误当页面，改为选 `type==="page"`，并容错清理临时目录。

## 验证（真实宿主 2026-12-26）

- `svcd 0.2.15` running；agent 0.41.127、webxui 0.3.93 均 running；`webxui.workbench.pipeline` 随包启动后自动登记，owner=`webxui`。
- 能力链路（真实 /api/v1/call）：complex 项目创建（git 提交修订 r1）→ diagnostics（all required ok，agent 可达）→ artifact_put → decisions open/resolve/reopen → tickets set → dev next_ticket(t1) → dev_ticket_start（真实 agent session_new active=false，幂等键）→ tickets_list(doing) → dev_ticket_complete(verification, 进度 done=1) → bind_workspace → editor draft_save → editor_submit（fix_count=4，提交修订 r9）。
- 浏览器冒烟 `scripts/workbench-smoke.mjs`（真实宿主 + headless Edge）：**11/11 passed**，覆盖项目页入口→工作台加载→创建复杂项目→阶段/门→保存需求→待办出现/回答/重开→simple 创建/升级→无控制台异常。
- 离线：workbench 测试 18 passed；manifest 能力一致（115）。

## 仍待完成

- 本机真实 dogfood 的 simple WebXUI 项目发布、complex 流水线真实起 run（agent.chat 模型调用、on_pause Decision 闭环、G3 构建/测试判定、G4 后真实 publish_workspace/store 发布/安装/回滚）未完整跑通；需要 template 真实组件构建与 store 签名/本地安装配置（本机已有 store/template/openai cores，但签名密钥/流程未验证）。
- 票 09–13 在关闭说明/ADR 记录的接线缺口仍存在（编辑器换绑、flow 失败/退回分支、发布异步/宿主 manifest/受限安装）。票 14 保持 open。

## 补充：为什么 git 会卡住，以及 webxui 的运行模式

- webxui 的 `package/manifest.json` 没写 `modes`，按宿主规则默认就是 `["service"]`：宿主长期持有它的
  stdin/stdout 做 JSON-RPC，`Plugin`（`&mut self`）在 SDK `serve` 里是四个 worker 但一次只跑一个
  call（单 mutex 串行）。所以一个挂住的子进程会阻塞 webxui 的所有后续能力调用——这与实机观察到的
  “wb_project_create 超时后 wb_project_list 也超时”一致。
- 根因：插件进程里直接 `Command::status()` 起的子进程继承了插件的 JSON-RPC 标准流；Windows 下还会
  创建 console，`git config` 这类命令会挂住。修复是让子进程断开 stdio（stdin/stdout/stderr 不与协议
  管道共享）、`GIT_TERMINAL_PROMPT=0`、`CREATE_NO_WINDOW`，初始化直接写 `.git/config`；`git_head`、
  诊断的 `git --version`、`plugin-tools build` 子进程也统一按此处理。
- 把耗时任务放进自己的线程仍然必要，但“线程里同步等待”不会解除 `Plugin` 单调用串行造成的阻塞；
  长任务需要是真正的后台任务/job（accepted + task_id 或 BackgroundRuntime），例如发布/模板构建
  应走 ticket 13 的后台异步化，而不是在能力调用里同步等待。workbench 已有 `wb_tasks_*`/
  BackgroundRuntime 承载 approval-watch/reindex；publish 的异步化仍待接线。

## 修订（2026-12-26）：止血与系统修复的边界

- 第 4 条里“让 git 子进程断开 stdio”是插件侧止血；系统根因是服务型 SDK 把协议通道放在进程公共 stdio 上，子进程默认继承协议句柄。Rust SDK 已在 `serve`/`multiplex::serve` 启动时把协议流复制为私有、不可继承句柄并把公共 stdin/stdout 重定向；C、PowerShell 与 shell 协议壳已跟进（见 ADR-0025）。插件内既有子进程断流保留为纵深防御。
- 第 5 条的 MCP 信封解包是宿主桥漏投影的临时补丁；宿主 `svcd.call` 同步回复已补统一投影（plugin-manager #1178），插件侧 `peer_json` 可在后续清理。
- 第 6 条之后的长任务问题：宿主调用作业只改变调用方等待/交付方式，不解除 webxui `Plugin` 单锁；`publish`/`publish_app`/`publish_workspace` 已改为 BackgroundRuntime accepted+task_id 异步执行（UI 经 `wb_tasks_get` 轮询），其余长能力（如 `export_site`）仍同步。
