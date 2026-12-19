# Web Search

工具型 `.spk` 插件（`modes: ["tool"]`，协议 1）：通过 DeepSeek Search API 搜索 Web，返回面向模型的来源列表与引用指引。

## 能力

| 能力 | 输入 | 输出 |
|---|---|---|
| `search` | `{"queries": ["..."]}`，最多 10 条；完全相同的查询会合并 | 文本：外部不可信内容提示、可选答案、`Sources:` 列表、截断提示和引用要求 |

每条来源包含标题/URL/摘要/日期；来源按 URL 去重并按查询轮转合并，受 `max_results` 上限约束。

## 配置

`package/config/config.json` 可由宿主配置页编辑（`config.schema.json`）：

| 字段 | 默认 | 说明 |
|---|---|---|
| `api_key` | 空 | DeepSeek API Key；留空时回退到环境变量 `DEEPSEEK_API_KEY`。支持 `${secret:组.项}` 从 `secret` 组件取值 |
| `base_url` | `https://api.deepseek.com/v1/tools` | Search API 基础地址；调用时追加 `/search` |
| `timeout_ms` | `30000` | 每个搜索请求的超时 |
| `max_results` | `10` | 单次搜索与一次合并的来源上限（1–50） |
| `max_queries` | `10` | 单次 `search` 调用的查询上限（1–10） |
| `summary_max_chars` | `800` | 每条摘要的字符上限 |

## 调用

工具型插件每次调用启动一个短命进程：

```text
web-search search < arguments.json > result.txt
web-search --check-config
```

宿主侧调用名是 `web-search.search`。JSON 参数写 stdin，stdout 是结果文本；错误文本写到 stderr/stdout 并返回非零退出码。`hooks` 的 `stdout` 就是 `/api/v1/call` 投影后的能力值。

## 开发

```sh
cargo test
plugin-tools build --dir plugins/web-search --platform x86_64-pc-windows-msvc
```

DeepSeek Search API 请求格式为：

```json
{"query":"...","count":10,"need_content":false}
```

响应读取 `results[]` 中的 `url` / `title` / `snippet` / `summary` / `date`。
