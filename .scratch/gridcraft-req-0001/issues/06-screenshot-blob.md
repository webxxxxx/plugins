---
id: 06-screenshot-blob
title: screenshot 与大结果的 blob 交回
status: closed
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

## Comments

### comment 1
<!-- deck:at_ms=1798732876914 -->

verified

### comment 2
<!-- deck:at_ms=1798732876914 -->

workbench verification: build_ok=true, tests_ok=true; 《screenshot 与大结果的 blob 交回》—— 新增 src/blob.rs：① png_from_reply 从上游 screenshot 回复里取 PNG，接住三种形状（图像内容块 {type:image,data:base64}；文本块里的 PNG base64；文本块指针 {"path":…}——桌面版先落盘再回指针，插件读回来）；校验 PNG 魔数，否则报“解出来不是 PNG（前 8 字节：…）”。② write_blob 走 SDK 的 svcd_plugin::blob::BlobWriter::create_in 把字节写到 <temp>/incoming/（文件名 pid+纳秒+进程内计数 → 多次调用不互相覆盖），返回 ToolOutcome::Blob；temp 未设或不可写时给出含目录与原因的可读错误（复用 src/temp.rs::incoming_dir 的写探针）。plugin.rs：GridCraft 从此记住宿主 temp（context.temp_dir()，测试可用 with_temp_dir 覆盖）；screenshot（薄封装与 call 两条路）→ ToolOutcome::Blob（mimeType=image/png）；任何 JSON 返回体超过 900 KiB（MAX_INLINE_RESULT_BYTES，给宿主 1 MiB 控制帧留信封余量）→ 同样走 blob（mimeType=application/json，name=<tool>-result.json），内容完整不截断；上限以下仍然内联；batch 里的 blob 项在结果里带 {"$blobPath",name,mimeType}；call/薄封装/batch 共用 ToolOutput 枚举的交回路径。票据 5 的“超大结果→报错”被本票接管（bridge::oversized_result_message 删掉，error_semantics 对应用例改成“没有宿主 temp 时”的报错）。测试：cargo test → 93 passed 零 warning（新增 tests/blob_contract.rs 13 与 tests/host_wire.rs 1；error_semantics 9 与 wrappers_contract 10 跟着更新）。其中 tests/host_wire.rs 用 svcd_plugin::serve_on 把插件真跑起来、读它写给宿主的 JSON-RPC 回复，逐字钉住 $blobPath / name / mimeType 三个字段（宿主收 blob 换成 resource_link 正是这三个），并断言每个回复帧 < MAX_FRAME_BYTES（1 MiB），PNG 与超大 JSON 的回复都没有内联 content。真二进制烟测（宿主 stdio 协议 + 真 gridcraft-cli 0.20.0）：list_commands（124 KB）仍内联（帧 163 KB，无 $blobPath）；12×list_commands 的 batch（1.67 MB）→ 236 字节帧 + $blobPath 指向 <temp>/incoming/batch-result.json-…，blob 里 JSON 完整（ok=true，executed=12，results 12 项）；第二个大 batch 得到另一个文件名，第一个文件完好（不互相覆盖）；headless 下 screenshot 把上游 “no UI in headless mode” 原样交回（可读错误，不崩不静默）；257 项 batch 仍提前报错；shutdown 后无残留 gridcraft-cli。构建：sh build.sh → out/gridcraft.exe；template.build → .spk 16 文件，template.verify ok:true、capabilities 29 项、warnings:[]；manifest 里 screenshot 的 desc 补了“PNG 走 $blobPath 经 <temp>/incoming/”。两件下一票要知道的事：(1) 真实上游 v0.20.0 的 screenshot 只支持桌面控制通道（headless 直接回 isError “no UI in headless mode”），所以 PNG→blob 的解码路径在单测里用替身 CLI 覆盖（图像块/文本 base64/文件指针三种形状各一条），真 CLI 只验它把上游错误原样交回；(2) 测试进程环境里带着真实 SVCD_TEMP_DIR（d:\svcd\data\temp），Context::from_env() 会拿到它 —— 已让 tests/common 的 Fixture 总是显式 with_temp_dir，避免 blob 写到工作区外面（已清理早期泄漏的两个文件）。

