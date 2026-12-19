# 08: 图片 — 替换 / 新增 XObject

**What to build:** `edit` 支持替换已有图片、在指定位置/尺寸新增图片（独立 XObject）；`inspect` 补上图片清单（id/bbox/尺寸）。

**Blocked by:** 02（写回边界与参数校验）— 可与 03–06 并行

**Status:** ready-for-agent

- [ ] `inspect` 返回图片清单（id、bbox、尺寸）
- [ ] `edit` 替换已有图片（新图作为独立 XObject）
- [ ] `edit` 在指定位置/尺寸新增图片
- [ ] 不做原位资源槽复用
