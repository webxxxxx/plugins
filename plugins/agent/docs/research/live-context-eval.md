# 压缩回查的真实模型收益对照

CI 里的 `context_eval` 只验证确定性的 token、前缀、归档完整性和可读性，不能证明真实模型会使用回查归档。这个入口默认不跑，用真实 provider 做 A0–A3 四组对照。

## 四组对照

| 组 | 回查归档 | 保留用户消息 |
| --- | --- | --- |
| A0 | 关 | 关（`keep_user_message_tokens=1`） |
| A1 | 关 | 开（自动预算） |
| A2 | 开 | 关 |
| A3 | 开 | 开 |

任务在早期超长用户消息的中间埋入 `DEPLOY-CODE` 和一个输出格式约束；摘要请求因 bounded 截断看不到它。压缩后询问精确值和要求格式。`FINAL:<marker>:ACK` 同时要求找到旧内容并遵守旧约束。摘要、保留快照、归档是否包含 marker 会一并输出，用来排除“摘要已经带了答案”的伪收益。

## 运行

需要 OpenAI 兼容的 chat completions 接口：

```bash
export AGENT_LIVE_EVAL_BASE_URL=...
export AGENT_LIVE_EVAL_API_KEY=...
export AGENT_LIVE_EVAL_MODEL=...
# 可选，默认 32000；模型窗口应不小于它
export AGENT_LIVE_EVAL_CONTEXT_WINDOW=32000
# 可选，默认 1；关票评估建议 3
export AGENT_LIVE_EVAL_RUNS=3

cargo test --offline --test live_context_eval -- --ignored --nocapture
```

## 看什么

- `ok`：最终回答包含要求的 `FINAL:<marker>:ACK`；`value`：至少包含了 marker。
- `summary_marker` / `retained_marker` / `archive_marker`：定位收益来源。若 `summary_marker=true`，这一组已经被摘要记住，不能归因为回查。
- `tools`、`input`、`output`、`cache_hit`、`cache_miss`、`ms`：检索成本与总成本。
- 结果按每行 `LIVE_EVAL ...` 打印；建议固定模型版本和窗口，比较 A0/A1/A2/A3 的中位数。

## 局限

- 当前入口覆盖精确回查、旧输出约束遵循和检索成本；文件修改型约束遵循仍需按同一套四组方法补任务。
- 真实模型有随机性，单次运行只作冒烟；关票评估建议至少 3 次并记录模型版本。
- 该调用会消耗真实额度，不进入默认测试或 CI。
