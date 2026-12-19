# 07: 表单 — 改已有 AcroForm 字段值

**What to build:** `edit` 支持改已有 AcroForm 字段的值（文本 / 勾选 / 下拉），**保留可交互性、不拍平**；`inspect` 补上表单字段清单（id/name/type/bbox）。不新增字段。

**Blocked by:** 02（写回边界与参数校验）— 可与 03–06 并行

**Status:** ready-for-agent

- [ ] `inspect` 返回表单字段清单（id、name、type、bbox）
- [ ] `edit` 改已有文本字段值、勾选框、下拉选择
- [ ] 改后字段仍可交互（不拍平）
- [ ] 不新增字段（第一版不做）
