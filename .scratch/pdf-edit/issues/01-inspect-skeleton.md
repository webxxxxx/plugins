# 01: inspect 骨架与快照 id

**What to build:**（已实现，待收编）一个 `pdf-edit` 插件骨架 + `inspect` 能力：打开一个 PDF，逐页返回可编辑性与文字行清单（每行 id/text/font/font_size/bbox），逐页给出 editable 与 reason；插件以 `modes: ["tool"]`、protocol 1、headerless、Rust 形态可被 svcd 加载。

**Blocked by:** None (can start immediately) — 已实现。

**Status:** done（已完成：build / test / 协议调用 / 错误路径 全过）

- [x] 插件骨架可 `cargo build`；manifest/config 齐（`package/`、config、`.plugin.json`、`build.json`）
- [x] `CAPABILITIES` 与 `package/manifest.json` 的 drift 测试通过
- [x] 协议 `tools/call inspect` 返回 page_count / pages[{editable, reason, lines}]（含 id/text/font/font_size/bbox）
- [x] 错误路径（文件不存在）返回 `isError` 且不崩溃
