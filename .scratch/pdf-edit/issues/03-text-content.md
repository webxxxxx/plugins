# 03: 文字内容改写（lopdf 原地改 Tj/TJ）

**What to build:** `edit` 能力支持「改文本内容」：按 `inspect` 的片段 id（或文本查找兜底）定位，用 `lopdf` **原地**改 `Tj`/`TJ` 字符串（不动内容流结构），改前/改后 `extract_text` 比对只差该段。

**Blocked by:** 02（写回边界与参数校验）

**Status:** ready-for-agent

- [ ] `edit` 接受「按 id」「按文本查找」两种定位，能改到指定文字行的内容
- [ ] 用 lopdf 原地改 `Tj`/`TJ` 字符串，不重排内容流结构（视觉与文本结构保持）
- [ ] 改前/改后 `lopdf::extract_text` 比对：差异只出现在被改的那段
- [ ] 找不到目标 → 整批不写盘，返回 `errors[]`
