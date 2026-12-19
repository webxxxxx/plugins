# Web Fetch

工具型 `.spk` 插件（`modes: ["tool"]`，协议 1）：匿名抓取 HTTP(S) URL，返回状态码、最终 URL 与 Markdown/文本正文。

## 能力

| 能力 | 输入 | 输出 |
|---|---|---|
| `fetch` | `{"url": "https://..."}` | 文本：外部不可信内容提示、最终 URL、HTTP 状态码、Markdown/文本正文、截断提示 |

行为：

- 只接受 `http` / `https`，拒绝内嵌用户名/密码和超过 2048 字符的 URL；
- 匿名抓取，不发送任何凭据；
- 只跟随同源重定向（默认最多 5 跳），跨源或超限失败；
- 只接受 HTML 与文本类内容类型，二进制返回错误；
- 响应体按字节上限读取，HTML 转为 Markdown，正文按输出字符上限截断；
- 非 2xx 是结果的一部分而不是工具错误。

## 配置

`package/config/config.json` 可由宿主配置页编辑（`config.schema.json`）：

| 字段 | 默认 | 说明 |
|---|---|---|
| `timeout_ms` | `30000` | 请求超时 |
| `max_response_bytes` | `5000000` | 响应体读取字节上限 |
| `max_output_chars` | `200000` | 正文输出字符上限 |
| `max_redirects` | `5` | 同源重定向上限（0 表示不跟随） |

## 调用

```text
web-fetch fetch < arguments.json > result.txt
web-fetch --check-config
```

宿主侧调用名是 `web-fetch.fetch`。

## 开发

```sh
cargo test
plugin-tools build --dir plugins/web-fetch --platform x86_64-pc-windows-msvc
```
