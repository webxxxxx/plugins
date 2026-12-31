---
id: 05-batch
title: batch 语义与异常处理清单收口
status: closed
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

## Comments

### comment 1
<!-- deck:at_ms=1798732597718 -->

verified

### comment 2
<!-- deck:at_ms=1798732597718 -->

workbench verification: build_ok=true, tests_ok=true; 《batch 语义与异常处理清单收口》—— batch：新增插件侧 batch 能力（manifest 第 29 项，effect=write，calls 数组 maxItems 256，continueOnError boolean，calls 必填），在一次 MCP 会话里按顺序串行转发上游 MCP 工具调用并逐项返回；返回体带 atomic:false 与 note（“非原子…已成功的项不回滚——后面失败也不会撤销它们”）；continueOnError 默认 true（单项失败不中断，后续项照跑），false 时首个失败项短路并回填 stoppedAt{index,tool,error}；超过 256 项在执行任何一项与起任何会话之前就报错（含上限与实际项数），不静默截断；缺 calls / calls 为空 / 项形状不对（缺 tool、arguments 非对象）/ 项指向插件侧能力（tools/call/batch/ping/state/bootstrap）都在开跑前报错并点出是第几项；batch 项支持 tool 或 capability 别名。call / 23 个薄封装 / batch 项现在共用同一个 dispatch_tool，文件边界、未知工具名候选与重试语义完全一致。异常清单收口：① 握手失败——initialize 被拒 / 握手期子进程死 / 握手超时 都报 “initialize 握手失败” + 上游原始理由，不再等到超时；协议版本不匹配（不在 2025-06-18 / 2025-03-26 / 2024-11-05 内）报双方版本 + 怎么修（换回钉住的 v0.20.0 或升级插件）；② --version 低于下限——票据 3 实现，本票在能力缝上再钉一条（0.19.9 → 报实际版本与下限、不起会话、指 cli_path）；③ 上游非法 JSON——子进程 stdout 的非 JSON 行不再被默默丢掉，报 “上游输出了非法 JSON（第 N 行，等 tools/call 的回复时读到）：`片段`”，会话丢弃且不自动重试、下次调用重启（实测 spawns 2）；④ 超大结果——超过 900 KiB（给宿主 1 MiB 控制帧留信封余量）的返回体换成人读错误：点出能力名、实际字节数、1 MiB 上限与下一步（缩小 range / 用 search 过滤 / 用 batch 分批），不把大结果原样倒出、也不让宿主收到超限帧；⑤ temp 不可写——新增 src/temp.rs::incoming_dir(temp_dir) 解析并写探针验证 <temp>/incoming，SVCD_TEMP_DIR 缺失或不可写都给出含路径与下一步的可读错误（这是票据 6 blob 落盘要用的缝，本票先钉住报错文本）；⑥ 运行期配置拒绝——新增 GridCraft::with_settings_result 以便在能力缝上喂被拒的配置，6 种非法配置（read_roots 相对路径、write_root 相对路径/不存在绝对路径、timeout_ms 越界、extra_args 非数组、env 非对象）都返回点名配置键的可读错误，插件仍能应答 ping，且不起任何子进程；配置被拒时 batch 同样报该配置错误。测试：cargo test → 79 passed 零 warning（batch_contract 15 新、error_semantics 9 新、wrappers_contract 期望清单更新为 29 项，其余未回退）；测试替身新增 bad-protocol / handshake-fail / exit-on-initialize / invalid-json 四种模式与 FAKE_CLI_PAD_TEXT_BYTES（造 1.5 MB 结果）。真二进制烟测（宿主 stdio 协议 + 真 gridcraft-cli 0.20.0）：7 项 batch（中间夹一个 no_such_tool）executed 7 / succeeded 6 / failed 1 / atomic false、read_range=[[9],[27]]、save_workbook 真落盘；continueOnError=false → executed 2 + stoppedAt 指向 no_such_tool 且后一项未执行（文件未生成）；257 项 → 报错含 256/257；shutdown 后无残留 gridcraft-cli 进程。构建：sh build.sh → out/gridcraft.exe；template.build → .spk 16 文件，template.verify ok:true、capabilities 29 项、warnings:[]。对下一票的交接：src/temp.rs::incoming_dir 已就绪；超大结果目前只报错，票据 6 换成 $blobPath 时只需改 plugin.rs 的 json_outcome 这一处（MAX_RESULT_TEXT_BYTES 与 bridge::oversized_result_message 已就位）。

