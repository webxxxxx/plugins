# openai · OpenAI 客户端

宿主托管的 **core 包**：既作为统一的 provider 配置中心，也把 OpenAI API 暴露成宿主能力
`openai.chat` / `openai.embed` / `openai.models` / `openai.providers` / `openai.responses` / `openai.image`。
配置以 **provider** 为中心：顶层 `providers` 每项一套地址、协议、凭据和模型数组，调用时用 `api` 参数选；
模型数组可添加多个模型，每个 provider 恰好一个模型标记 `default: true` 作为默认模型；每个模型可配置上下文窗口、最大输出、输入类型，以及可增删改的「档位 → API 参数值」推理等级数组。
与普通插件同一种 `.spk`，但装进 `data/cores/openai`，只在「设置 → 系统组件」里看到与升级，
不进插件列表。

这个包是 **工具型**（`modes: ["tool"]`）：宿主不启动、也不监督常驻进程。每次能力调用
起一个短命进程，参数从 stdin 进、结果 JSON 从 stdout 出，进程随即退出。

设计依据：[plugin-manager ADR-0050](https://github.com/webxxxxx/plugin-manager/blob/main/docs/adr/0050-core-capabilities-are-host-managed-packages.md)
（core 包由宿主托管）、[ADR-0053](https://github.com/webxxxxx/plugin-manager/blob/main/docs/adr/0053-packages-run-as-services-or-tools.md)
（工具型包：装了就能调，不是服务）。

## 安装与升级

- 发布产物：`openai-<version>-<target>.spk`，`build.json` 的 `kind: "core"` 让 catalog 行渲染成
  「系统组件」。宿主按安装域判定信任，清单里不写 `kind`。
- 手动安装：`plugin install openai-<version>-<target>.spk --core`。
- 需要 **svcd 0.1.94 或更新**：更早的宿主会把 core 工具型包判成不可调用（`unknown tool`）。
- 只支持升级，没有启停与卸载；配置保存在 `<data>/cores/openai/config`，升级保留。
- 改配置后宿主重启组件使其生效；`configCheck` 失败时保留 last-good。
- 因为没有服务槽，`svc list` 不列它，`svc start openai` 会返回 `not_a_service`；直接调能力即可。

## 配置

活动配置是一个 JSON 文件（模板 `package/config/config.json` 安装时复制到
`<data>/cores/openai/config`）：

```json
{
  "providers": [
    {
      "id": "openai",
      "name": "OpenAI",
      "api_format": "chat_completions",
      "base_url": "https://api.openai.com/v1",
      "api_key": "",
      "organization": "",
      "project": "",
      "headers": "{}",
      "timeout_ms": 120000,
      "embedding_model": "text-embedding-3-small",
      "image_model": "gpt-image-1",
      "models": [
        {
          "id": "gpt-4o-mini",
          "default": true,
          "name": "GPT-4o mini",
          "context_window": 128000,
          "max_output_tokens": 16384,
          "input_modalities": ["text", "image"]
        }
      ]
    }
  ],
  "default_provider": "openai"
}
```

每个 provider 的模型数组独立配置，恰好一个模型标记 `default: true` 作为默认模型；Agent 聊天框按这个数组的顺序列出可选模型：

```json
{
  "providers": [
    {
      "id": "ds",
      "name": "DeepSeek",
      "api_format": "anthropic_messages",
      "base_url": "https://api.deepseek.com/anthropic",
      "api_key": "sk-…",
      "models": [
        {
          "id": "deepseek-flash",
          "default": true,
          "name": "DeepSeek Flash",
          "context_window": 1048576,
          "max_output_tokens": 131072,
          "input_modalities": ["text", "image"],
          "reasoning_efforts": [
            { "level": "off", "value": "" },
            { "level": "low", "value": "low" },
            { "level": "high", "value": "high" },
            { "level": "max", "value": "xhigh" }
          ]
        }
      ]
    },
    { "id": "oai", "api_format": "responses", "base_url": "https://api.openai.com/v1", "api_key": "sk-…",
      "models": [{ "id": "gpt-4o-mini", "default": true, "context_window": 128000 }] }
  ],
  "default_provider": "ds"
}
```

第三方 OpenAI 兼容服务（千问 DashScope compatible-mode、智谱 BigModel 等）用同一套字段，不需要新增配置键；服务特有的请求参数放在模型的 `params` 中，推理档位对应的参数名和值放在 `reasoning_efforts[].params`：

```json
{
  "providers": [
    {
      "id": "qwen",
      "name": "千问",
      "api_format": "chat_completions",
      "base_url": "https://dashscope.aliyuncs.com/compatible-mode/v1",
      "api_key": "sk-…",
      "models": [{
        "id": "qwen-plus",
        "default": true,
        "params": { "enable_thinking": true, "thinking_budget": 4096 },
        "reasoning_efforts": [
          { "level": "off", "value": "", "params": { "enable_thinking": false } },
          { "level": "high", "value": "", "params": { "enable_thinking": true, "thinking_budget": 8192 } }
        ]
      }]
    },
    {
      "id": "zhipu",
      "name": "智谱",
      "api_format": "chat_completions",
      "base_url": "https://open.bigmodel.cn/api/paas/v4",
      "api_key": "sk-…",
      "models": [{
        "id": "glm-4.5",
        "default": true,
        "params": { "thinking": { "type": "enabled" } }
      }]
    }
  ]
}
```

顶层只有 `providers` 和 `default_provider`；旧形状的顶层默认值、`apis`、`default_api` 已删除，不做兼容。

| 键 | 规则 |
| --- | --- |
| `providers` | provider 数组。每项 `id` 必填且不重复（`[a-z0-9][a-z0-9_-]{0,63}`）、`base_url` 必填（只接受 `http://` / `https://`，末尾 `/` 去掉）。 |
| `default_provider` | 可选；没传 `api` 时用哪个 provider。不设时只有一个 provider 就用它，多个 provider 则调用必须带 `api`，否则报错并列出可选 id。 |
| provider.`name` | 可选显示名；Agent 模型选择器优先显示它。 |
| provider.`api_key` | 可留空；空时回退到环境变量 `OPENAI_API_KEY`。两处都没有时调用报错并点名这两个位置。 |
| provider.`organization` / `project` | 可选；非空时作为 `OpenAI-Organization` / `OpenAI-Project` 请求头发送。 |
| provider.`api_format` | `chat_completions`（默认）/ `anthropic_messages` / `responses`；描述该 provider 的协议格式，供 Agent 等流式调用方选择。 |
| provider.`models` | 模型数组，必填且至少一项；每个 provider 必须恰好有一个模型标记 `default: true` 作为默认模型（`chat` / `responses` 未传 `model` 时和 Agent 新会话使用）。Agent 聊天框只列出这里配置的模型，`/models` 只用于按 `id` 补齐未填写的参数。字段：`id`（必填）、`default`（布尔，默认 false，恰好一个为 true）、`name`、`context_window`、`max_output_tokens`、`input_modalities`（`text` / `image`）、`reasoning_efforts`、`params`（可选 JSON 对象，键名任意、值保持 JSON 类型，作为 Chat/Responses 请求默认参数合并；Agent 流式与 `openai.chat`/`openai.responses` 都生效，调用方显式参数优先，不能覆盖协议关键字段）、可选 `api_capabilities` 对象（或 JSON 对象字符串）。 |
| model.`reasoning_efforts` | 推理等级数组，可添加、删除并修改档位名与 API 参数值，例如 `[{"level":"high","value":"xhigh"}]`。档位名不能为空且不能重复，常用 `off` / `minimal` / `low` / `medium` / `high` / `xhigh` / `max`，也可以填写自定义名称；`value` 是协议默认推理字段（如 Chat Completions 的 `reasoning_effort`）的参数值，只有 `off` 可以留空；非 off 档位需填写 `value` 或 `params`。可选 `params` 是该档位选中时合并进请求体的额外 JSON 对象，键名任意、值保持 JSON 类型（如千问 `enable_thinking` / `thinking_budget`、智谱 `thinking`），会覆盖模型的同名 `params`，但不能覆盖协议关键字段。声明时至少要有一个 `off` 以外的档位。不声明沿用 `/models` 的 `effort.supported_levels`（按档位名发送）；空数组表示该模型不提供推理等级。语义对齐 DSH 的 `reasoningEfforts` map；宿主 config schema v2 不支持动态键 map，因此这里用对象数组表达。 |
| provider.`embedding_model` | `embed` 没有传 `model` 时使用；缺省 `text-embedding-3-small`。 |
| provider.`image_model` | `image` 没有传 `model` 时使用；缺省 `gpt-image-1`。兼容服务填它自己的模型名。 |
| provider.`timeout_ms` | 单次调用上限，1..=300000，缺省 120000。能力参数里的 `timeout_ms` 可逐次覆盖。 |
| provider.`headers` | 可选，JSON 对象字符串（表单 text，如 `"{}"`）；手写配置也接受对象，但表单读取只认字符串。键值不能含换行。 |

未知键会被 `configCheck` 点名为拼写错误，而不是静默忽略。`--check-config` 只做形状校验，
不联网、不写文件。配置表单的 `api_key` / `headers` 只是界面遮挡，不是保密边界；
`GET /config`、导出备份、`editconfig --print` 都是明文。

### 用 secret 取值

配置里的任何字符串都可以写 `${secret:组.项}`，加载时由 `svcd-secret` 库换成明文
（`secret` 系统组件里的值，见 `plugins/secret/README.md`）：

```json
{
  "providers": [
    {
      "id": "intern",
      "base_url": "https://discovery-api.intern-ai.org.cn/v1",
      "api_key": "${secret:intern.key}",
      "headers": { "X-Trace": "static", "X-Key": "${secret:ds.key}" }
    },
    { "id": "ds", "base_url": "https://api.deepseek.com/v1", "api_key": "${secret:ds.key}" }
  ],
  "default_provider": "intern"
}
```

- 组/项不存在时整次调用失败并点名（`没有 intern.key；该组的项：url, key`），不会发空 key；
- `--check-config` 拿不到组件目录，不展开表达式，只校验形状；
- 只有字符串会被展开，数字/布尔原样。

## 能力

`providers` 不接受参数；其余能力都接受两个本地参数——`api`（用哪个入口）和 `timeout_ms`
（覆盖本次超时），两个都不会发给模型服务。`chat` / `responses` / `models` 经共享
`svcd-llm` crate 发非流式请求；`models` / `providers` 返回归一化对象，其余返回 **OpenAI 的原始
JSON 对象**，不做字段裁剪；Flow 的 step 会按文本 JSON 解析成对象，MCP 面则是 text 内容。

### 用 `api` 选一套 API

```json
{ "api": "oai", "messages": [{ "role": "user", "content": "hi" }] }
```

`api` 是 provider id；省掉时按 `default_provider` → 唯一 provider → 报错的顺序回落。
key 在**选中的 provider** 上解析，所以不同 provider 可以用不同 key；未知 id 会在发请求前失败并列出可选项：

```
unknown api "nope"; configured providers: ds, oai
```

### `openai.chat`

Chat Completions（非流式）。必填 `messages`；`model` 缺省用标记 `default: true` 的默认模型。
其余字段（`temperature`、`tools`、`tool_choice`、`response_format` 等）原样透传，
`stream` 会被强制改成 `false`。

```json
{
  "messages": [
    { "role": "system", "content": "You are terse." },
    { "role": "user", "content": "用一句话解释 DNS" }
  ],
  "temperature": 0.2
}
```

**图片走 blob**：`content` 数组里可以放图片块，blob 由宿主物化（`$blob` → `{path,size}`），
插件读文件、按文件头判断类型，转成 `data:<mime>;base64,…` 再发出去，视觉模型就能看。
`type` 写 `image_url`（Chat Completions）或 `input_image`（Responses），也可以把 blob 直接放在
`image_url` 上：

```json
{
  "messages": [{
    "role": "user",
    "content": [
      { "type": "text", "text": "这张海报的问题在哪？" },
      { "type": "image_url", "blob": { "$blob": "<blob-id>" } }
    ]
  }]
}
```

单张上限 20 MiB；文本块、`https://` 的 `image_url` 原样透传。

### `openai.image`

生成图片（`POST /v1/images/generations`）。必填 `prompt`；`model` 缺省用 `image_model`；
`n`、`size`、`quality`、`background`、`output_format`、`response_format` 原样透传。

结果怎么回取决于拿没拿到字节（`b64_json`）：

| 情况 | 返回 |
| --- | --- |
| 一张图、没给 `output` | `$blobPath`：宿主存成 blob，MCP/UI 能直接下载（`mimeType` 按文件头判断） |
| 一张图、给了 `output` | 写进插件数据目录，回 `{"path","bytes","mime"}` |
| `n` > 1 | `{"images":[{"path","bytes","mime"}, …]}`（每张都是 blob） |
| 提供方只回 `url`（DALL·E 3 的默认） | 原始 JSON 原样返回，不下载 |

`output` 是 `d:\svcd\data\cores\openai\data` 下的**相对路径**（拒绝绝对路径与 `..`），
父目录自动创建。要交给别的插件（比如 photocraft 的 `doc_place`）就用它，并把该目录加进对方的
读根；想直接在界面下载就不传 `output`。

```json
{ "prompt": "雨夜的电车轨道，动漫背景，霓虹倒影", "size": "1536x1024", "n": 1 }
```

`n` > 1 时不能给 `output`（一次只能写一个文件）；想要多张又都要文件，就分几次调用。

### `openai.embed`

Embeddings。必填 `input`（字符串或数组）；`model` 缺省用 `embedding_model`。
`encoding_format` 支持 `float`（缺省）与 `base64`，后者走单独的解码路径。

```json
{ "input": ["第一段", "第二段"], "dimensions": 512 }
```

单次结果受宿主 1 MiB 内联上限约束：`float` 向量批量很大时要分批调用；超限会失败，
不会静默截断。需要紧凑传输时用 `encoding_format: "base64"`。

### `openai.models`

列出当前 key 可用的模型，无必填参数。先请求 `/models`（DeepSeek 根域名为
`https://api.deepseek.com/models`，其他提供方为 `<base_url>/models`），再把 `data` 归一化为
`id`、`name`、`context_window`、`max_output_tokens`、`input_modalities`、`output_modalities`、
`effort.supported_levels` / `effort.default_level`、`api_capabilities`，并与配置里的模型按
`id` 合并/覆盖。配置模型的 `reasoning_efforts` 决定归一化后的 `effort.supported_levels`，
默认等级沿用 `/models` 返回的 `default_level`（若仍在配置档位中）。条目带 `source`：
`api` / `manual` / `merged`；返回对象还带 `provider` 和 `api_format`。

### `openai.providers`

无必填参数，不联网、不返回 API Key。返回 `default_provider`、`default_model`（默认 provider 标记 `default: true` 的模型 id）与 `providers`
数组：每项包含 `id`、`name`、`api_format`、`base_url`、`default_model`、
`has_api_key`、`timeout_ms` 和 `models` 配置（含 `default`、`params` 与 `reasoning_efforts`）。

### `openai.responses`

Responses API（非流式）。必填 `input`（字符串或数组）；`model` 缺省用标记 `default: true` 的默认模型；
`instructions`、`tools`、`text`、`reasoning`、`previous_response_id` 等字段原样透传，
`stream` 同样强制为 `false`。

## 一次性调用的边界

- **没有常驻进程**：宿主不会为它建监督槽；每次调用一个进程，调用结束进程退出。并发由宿主的
  有界 hook 池控制（每个能力最多 4 个在飞）。
- **不流式**：hook 只有一份最终 stdout，`stream: true` 会被改成 `false`。
- **超时**：manifest 为每个能力显式声明 `timeout: 300`（宿主默认的 10 秒对模型调用不够）。
  实际等待取“能力 hook 的 300 秒、配置/参数的 `timeout_ms`、调用方自己的超时”三者最小。
- **结果大小**：超过宿主契约内联上限（约 1 MiB）这次调用失败，不截断。大对象应分批。
- **错误**：任何失败都以非零退出，stdout 打一行可操作文本（进调用方的失败详情），stderr 打完整
  原因（进 `<id>-hooks.log`）。错误文本不回显 API key 或 header 值。

## 失败类别

| 情况 | 文本里有什么 |
| --- | --- |
| 没有 key | 点名 `providers[].api_key` 与 `OPENAI_API_KEY` |
| 配置错误 | JSON 键名 + 允许键/取值 + 改 `config` 后重启 |
| 401 / 403 | provider 的 message、type/code/param |
| 网络 / DNS | 底层 reqwest 错误 + 检查 `base_url` 与网络 |
| 超时 | 毫秒数 + 调大 `timeout_ms` 或检查网络 |
| 参数错 | 能力名 + 缺哪个键（如 `chat: messages must be a non-empty array`） |
| 结果过大 | 宿主报告的 inline 上限；分批 |

不使用空成功：任何一类都让这次调用失败。

## 平台

`.plugin.json` 与其它 Rust 插件一致，出七份包：

`x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`、
`armv7-unknown-linux-musleabihf`、`x86_64-unknown-linux-gnu`、
`x86_64-pc-windows-msvc`、`aarch64-apple-darwin`、`x86_64-apple-darwin`。

macOS 是两份按架构分的包，**不是 universal2**。Linux 侧没有
`aarch64-unknown-linux-gnu` 的交叉工具链，所以 gnu 只出 x86_64。

## 实现记录与取舍

- **固定 async-openai 0.32**：0.43 的 rustls 走 reqwest 0.13 + aws-lc-rs，交叉编到
  armv7/aarch64 musl 需要额外 C 工具链；0.32 仍是 reqwest 0.12 + ring，仓库的
  `tools/cross-env.sh` 已覆盖。`embed` / `image` 继续走 async-openai；
  `chat` / `responses` / `models` 已切到共享 `svcd-llm` crate 的非流式 HTTP 客户端，
  鉴权、超时、错误解析与 Agent 流式调用保持一致。
- **请求/响应都走 `byot`**：参数和结果保持 JSON，不因官方类型新增字段而拒绝兼容服务；
  代价是 schema 只声明常用字段，其余靠 `additionalProperties: true` 透传。
- **显式 hook 而不是默认 hook**：工具型包可以省略 `hook` 让宿主生成 `exec <能力名>`，但那样
  超时是默认的 10 秒。这里给每个能力写 `hook`，只为了 `timeout: 300`。
- **配置在调用时重新读取**：宿主保存配置后会重启组件，但手改文件也能立刻生效；每次调用
  重建 client，不做跨调用缓存（本来也没有常驻进程）。
- **不内置代理**：需要代理时用宿主的进程环境或 `headers`；包不额外维护代理配置。
