# openai · OpenAI 客户端

宿主托管的 **core 包**：既作为统一的 provider 配置中心，也把 OpenAI API 暴露成宿主能力
`openai.chat` / `openai.embed` / `openai.models` / `openai.providers` / `openai.responses` / `openai.image`。
配置里可以加**多套 API**（每套一个 `id`），调用时用 `api` 参数选；每套可以有不同的 `api_format`、模型列表和推理等级。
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
  "api_key": "",
  "base_url": "https://api.openai.com/v1",
  "organization": "",
  "project": "",
  "api_format": "chat_completions",
  "default_model": "gpt-4o-mini",
  "embedding_model": "text-embedding-3-small",
  "image_model": "gpt-image-1",
  "timeout_ms": 120000,
  "headers": "{}",
  "models": [],
  "apis": [],
  "default_api": ""
}
```

`apis` 里每一项是同一组键，只多一个必填的 `id`：

```json
{
  "apis": [
    {
      "id": "ds",
      "api_format": "anthropic_messages",
      "base_url": "https://api.deepseek.com/anthropic",
      "api_key": "sk-…",
      "default_model": "deepseek-flash",
      "models": [
        { "id": "deepseek-flash", "effort_levels": ["low", "high", "max"], "default_effort": "high" }
      ]
    },
    { "id": "oai", "api_format": "responses", "base_url": "https://api.openai.com/v1", "api_key": "sk-…", "image_model": "gpt-image-1" }
  ],
  "default_api": "ds"
}
```

入口没写的键回退到顶层那套，所以一套只写 `id` + `base_url` + `api_key` 就够；
顶层的 `api_key` / `base_url` / 模型名继续作为「没有 `apis` 时」的默认配置（老配置不用改）。

| 键 | 规则 |
| --- | --- |
| `api_key` | 可留空；空时回退到环境变量 `OPENAI_API_KEY`。两处都没有时调用报错并点名这两个位置。 |
| `base_url` | 只接受 `http://` / `https://`；末尾 `/` 会去掉。可指向 OpenAI 兼容服务（DeepSeek、vLLM、Ollama 等）。缺省或空时回退 `OPENAI_BASE_URL`，再缺省用官方地址。 |
| `organization` / `project` | 可选；非空时作为 `OpenAI-Organization` / `OpenAI-Project` 请求头发送。 |
| `api_format` | `chat_completions`（默认）/ `anthropic_messages` / `responses`；描述该 provider 的协议格式，供 Agent 等流式调用方选择。入口可覆盖顶层。 |
| `default_model` | `chat` / `responses` 没有传 `model` 时使用；缺省 `gpt-4o-mini`。 |
| `models` | 手动模型与推理等级数组；可按 `id` 覆盖 `/models` 返回的条目，也可补充 API 不返回的模型。字段：`id`（必填）、`name`、`context_window`、`max_output_tokens`、`input_modalities`、`output_modalities`、`effort_levels`、`default_effort`（必须在 `effort_levels` 中）、可选 `api_capabilities` 对象。入口填 `models` 时覆盖顶层列表，不填继承顶层。 |
| `embedding_model` | `embed` 没有传 `model` 时使用；缺省 `text-embedding-3-small`。 |
| `image_model` | `image` 没有传 `model` 时使用；缺省 `gpt-image-1`。兼容服务填它自己的模型名。 |
| `timeout_ms` | 单次调用上限，1..=300000，缺省 120000。能力参数里的 `timeout_ms` 可逐次覆盖。 |
| `headers` | 可选，JSON 对象字符串（表单 text，如 `"{}"`）；手写配置也接受对象，但表单读取只认字符串。键值不能含换行。 |
| `apis` | 可选，数组；每项 `id` 必填（`[a-z0-9][a-z0-9_-]{0,63}`，不重复），其余键同上。 |
| `default_api` | 可选；没传 `api` 时用哪个入口。不设时：顶层那套配了 `api_key` 就用顶层（加 `apis` 入口不会悄悄换默认）；否则只有一个入口就用它；多个入口又都没默认时，调用必须带 `api`，否则报错并列出可选 id。 |

未知键会被 `configCheck` 点名为拼写错误，而不是静默忽略。`--check-config` 只做形状校验，
不联网、不写文件。配置表单的 `api_key` / `headers` 只是界面遮挡，不是保密边界；
`GET /config`、导出备份、`editconfig --print` 都是明文。

### 用 secret 取值

配置里的任何字符串都可以写 `${secret:组.项}`，加载时由 `svcd-secret` 库换成明文
（`secret` 系统组件里的值，见 `plugins/secret/README.md`）：

```json
{
  "api_key": "${secret:intern.key}",
  "base_url": "https://discovery-api.intern-ai.org.cn/v1",
  "apis": [
    { "id": "ds", "base_url": "https://api.deepseek.com/v1", "api_key": "${secret:ds.key}" }
  ],
  "headers": { "X-Trace": "static", "X-Key": "${secret:ds.key}" }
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

`api` 是入口 id；省掉时按 `default_api` → 顶层那套（配了 key 时）→ 唯一入口 → 报错的顺序回落。
key 在**选中的入口**上解析，所以不同入口可以用不同 key；未知 id 会在发请求前失败并列出可选项：

```
unknown api "nope"; configured apis: ds, oai
```

### `openai.chat`

Chat Completions（非流式）。必填 `messages`；`model` 缺省用 `default_model`。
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
`effort.supported_levels` / `effort.default_level`、`api_capabilities`，并与配置里的手动模型按
`id` 合并/覆盖。条目带 `source`：`api` / `manual` / `merged`；返回对象还带 `provider` 和
`api_format`。

### `openai.providers`

无必填参数，不联网、不返回 API Key。返回 `default_provider`、`default_model` 与 `providers`
数组：每项包含 `id`、`api_format`、`base_url`、`default_model`、`default_effort`、
`has_api_key`、`timeout_ms` 和手动 `models` 配置。顶层那套配置在列表中以 `id: "default"`
出现（若某个 `apis` 入口 id 也叫 `default`，以入口为准），调用时也可以传 `api: "default"`。

### `openai.responses`

Responses API（非流式）。必填 `input`（字符串或数组）；`model` 缺省用 `default_model`；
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
| 没有 key | 点名 `config.api_key` 与 `OPENAI_API_KEY` |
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
