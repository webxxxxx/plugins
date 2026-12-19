# agent

`agent` 是编程 agent 的 SPK 插件壳：把 `plugins/agent/core` 的 `agent-core` 库接到 svcd 宿主上，并提供参考 DSH 的 WebXUI 工作台。它补齐了“插件壳 + 前端 + 会话闭环”，而不是另起一套运行时。

## 能做什么

![工作台界面示意（mock 数据）](docs/preview.png)

- 打开插件 UI（`/plugin-ui/agent/`）就是 DSH 风格工作台：左侧会话/工作区信息，中间消息流，底部输入框。
- 输入任务后会调用 agent-core 的流式模型 provider；文本增量、工具调用、压缩、usage、错误与完成事件通过插件的 SSE 事件流实时推到页面。
- agent-core 内置工具（`read_file`、`write_file`、`edit_file`、`grep`、`glob`、`exec`、`subagent` 与 Matt skills 的 `Skill` 工具）可用；写文件与命令执行默认进入审批，页面显示批准/拒绝卡片。
- 会话使用 JSONL 日志、blob 与摘要在插件 data 目录持久化；页面刷新/重启后可通过当前会话继续（插件进程内保留活动会话，重启后新建活动会话）。
- UI 页面由 WebXUI SPK 的项目 `agent_console` 页面 `home` 通过语义 ops 绘制，AOT 导出到 `package/payload/web/index.html`；页面源快照保存在 `ui/agent_console.home.json`。`agent.js` / `agent.css` 是插件自己的交互胶水（流式 SSE、审批和消息渲染），不修改 WebXUI 页面布局源。

## 能力

| 能力 | 作用 |
| --- | --- |
| `status` | 工作区、模型、Key 来源、skills 根、活动会话与运行状态 |
| `state` | 读取当前会话完整消息；没有活动会话时新建 |
| `session_new` | 关闭当前会话、清理待审批、在工作区新建会话 |
| `chat` | 启动一个用户回合，立即返回 `accepted`；事件经 `notifications/message` 推送 |
| `cancel` | 取消当前活动会话的运行中回合 |
| `approve` | 批准/拒绝等待中的工具调用（`tool_call_id` + `approve`/`deny`） |

## 配置

配置模板在 `package/config/config.json`，配置页可修改：

| 字段 | 默认 | 说明 |
| --- | --- | --- |
| `base_url` | `https://api.deepseek.com/v1` | OpenAI-compatible Chat Completions 地址 |
| `api_key` | 空 | 模型 API Key；留空回退 `DEEPSEEK_API_KEY`；支持 `${secret:组.项}` |
| `model` | `deepseek-chat` | 默认模型 |
| `workspace` | 空 | 工作区目录；空为插件 `data/workspace`，相对路径相对 data 目录 |
| `skills_root` | 空 | Matt skills 根目录；空为随包 `payload/skills/matt-pocock-skills` |
| `auto_approve` | `false` | 自动批准工具调用；仅用于完全受信任环境 |
| `approval_timeout_secs` | `300` | 等待 UI 审批的超时；超时按拒绝处理 |

## 构建与安装

```bash
cd plugins/agent
plugin-tools build --platform x86_64-pc-windows-msvc
plugin-tools check dist/agent-0.1.0-x86_64-pc-windows-msvc.spk
# 本地未签名安装需要 svcd.conf 的 allow_insecure_install = on
plugin install dist/agent-0.1.0-x86_64-pc-windows-msvc.spk
plugin start agent
```

安装后用 svcd 控制台打开插件 UI；或在本地回环调用：

```bash
curl -s -X POST http://127.0.0.1:8787/api/v1/call \
  -H 'content-type: application/json' \
  -d '{"name":"agent.status","arguments":{}}'
```

## 本地验证

插件单测：`cargo test`（配置解析/路径、事件 JSON 映射，以及用本地 OpenAI SSE mock 跑通 `state` → `chat` → `write_file` 工具 → 完整 transcript 的闭环）。

端到端闭环可在仓库外准备一个本地 OpenAI SSE mock，设置 `base_url`/`model`/`auto_approve` 后调用：`agent.chat` 启动回合 → `agent.state` 读取完整消息 → 检查工作区文件；`auto_approve=false` 时在 SSE `approval_request` 之后调用 `agent.approve`。当前实现用该方式在本机 svcd 上验证过纯文本回合、工具写入回合与人工审批回合。
