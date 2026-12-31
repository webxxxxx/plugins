---
id: 06-screenshot-blob
title: screenshot 与大结果的 blob 交回
status: claimed
labels: [ready-for-agent]
blocked_by: [3]
part_of: gridcraft-req-0001/spec
---

# screenshot 与大结果的 blob 交回

## Parent

GridCraft（`gridcraft-req-0001/spec`）。

## What to build

大结果不会把控制帧撞爆：`screenshot` 返回的 PNG 内容块解码后写入宿主 temp 的 `incoming/`，按 `$blobPath` 交回并且宿主能展示；超过 1 MiB 的 JSON 结果同样走 blob（照 photocraft 的 render_preview 做法）；解码失败或 temp 不可写时报错含写入目录与原因。

## Acceptance criteria

- [ ] `screenshot` 返回 `$blobPath`，宿主可展示，不撞 1 MiB 控制帧限制
- [ ] >1 MiB 的 JSON 结果走 blob 交回且内容完整可读
- [ ] 写入目录为宿主 temp 的 `incoming/`，多次调用不互相覆盖
- [ ] PNG 解码失败 / 目录不可写时返回可读错误（含目录与原因）

## Blocked by

- #3 MCP 常驻会话桥与最小闭环能力
