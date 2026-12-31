---
id: 05-batch
title: batch 语义与异常处理清单收口
status: claimed
labels: [ready-for-agent]
blocked_by: [3]
part_of: gridcraft-req-0001/spec
---

# batch 语义与异常处理清单收口

## Parent

GridCraft（`gridcraft-req-0001/spec`）。

## What to build

多步操作能一次交付且失败可读：插件侧 `batch`（一次 MCP 会话里串行转发最多 256 项，逐项返回，`continueOnError` 默认 true，`false` 时首个失败项短路）并明说非原子、已成功项不回滚；同时按 spec 第 6 节异常清单把错误语义收口（握手失败/协议不匹配、`--version` 低于下限、上游非法 JSON、超大结果、temp 不可写、运行期配置拒绝）——每条都给可读错误（哪一层、涉及路径/能力名、下一步怎么配），不静默失败。

## Acceptance criteria

- [ ] `batch` 在一个会话里串行执行多步并逐项返回，单项失败不中断（默认）
- [ ] `continueOnError=false` 时首个失败项短路，返回值带失败序号、能力名与上游错误
- [ ] 返回体标注本次非原子、已成功项不回滚
- [ ] 写入/转发上限 256 项，超限时提前报错而不是静默截断
- [ ] 握手失败、`--version` 过低、未知工具名、非法 JSON、运行期配置非法均返回可读错误并可复现

## Blocked by

- #3 MCP 常驻会话桥与最小闭环能力
