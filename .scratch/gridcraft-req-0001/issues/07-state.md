---
id: 07-state
title: state 最近工作簿与数据表边界
status: closed
labels: [ready-for-agent]
blocked_by: [4]
part_of: gridcraft-req-0001/spec
---

# state 最近工作簿与数据表边界

## Parent

GridCraft（`gridcraft-req-0001/spec`）。

## What to build

业务持久化只走后端 `state`（写插件 data 的 `state/state.json`）：记录最近工作簿 `{recent:[{path,opened_at,root}]}`，最多 20 条、按时间倒序、只存路径与时间，不存单元格数据；`open_workbook`/`save_workbook`/`new_workbook` 成功后 upsert（同 `path`+`root` 去重并置顶）；`state` 写失败只打日志不阻塞主能力并带回 `stateWarning`；`state.json` 不存在或损坏时读作空列表并重建。本项目不使用 Turso 数据表（`wb_project_resources` 的 tables 为空）：`bootstrap` 保持模板默认，不新增迁移、不建表、不改 schema。

## Acceptance criteria

- [ ] `open_workbook`/`save_workbook`/`new_workbook` 成功后 `recent` 更新，同 `path`+`root` 去重、置顶、超 20 条淘汰最旧
- [ ] `recent` 只存路径与时间（不带单元格数据）
- [ ] `state` 写失败不使主能力失败，返回体带 `stateWarning`
- [ ] `state.json` 缺失/损坏时不抛错，读作空列表并重建；条目缺字段时跳过该条
- [ ] `bootstrap` 不新增迁移、不建 Turso 表；manifest capabilities 与实现仍 drift 一致
- [ ] 不使用全局状态桥，临时 UI 状态不落 `state`

## Blocked by

- #4 23 个同名薄封装与 manifest 能力清单同步（`recent` 的写入时机挂在这些能力上）

## Comments

### comment 1
<!-- deck:at_ms=1798733053973 -->

verified

### comment 2
<!-- deck:at_ms=1798733053973 -->

workbench verification: build_ok=true, tests_ok=true; 《state 最近工作簿与数据表边界》—— 新增 src/state.rs：最近工作簿就是后端 state 里的 `{recent:[{path, opened_at, root}]}`（字段就这三个，不带单元格数据）；recent_from_state 容错（缺失/损坏/非对象都当空列表，坏条目跳过）并顺手归整（按 opened_at 倒序、同 path+root 去重、截 20）；upsert_recent 同 path+root 去重置顶、超 20 条淘汰最旧；state_path 指向与 `state` 能力同一个文件（<data>/state/state.json）。写入时机：src/plugin.rs 在 dispatch_tool 里对 open_workbook / save_workbook / new_workbook 成功且非 isError 的调用记一条——薄封装、call、batch 项三条路全覆盖；读写走后端 `state` 能力（op=load 读 state.recent → op=patch {recent:[…]} 写回），只碰 /recent、 anderen 键原样保留，state.json 损坏时 patch 会从 {} 重建。路径：优先 arguments.path，否则用上游结果里的 path（真 CLI 的 save_workbook 会回镖盘绝对路径）；相对路径用 roots::absolutize 按对应根解成绝对路径再记，root 用 roots::root_of 归到包含它的根；new_workbook 没有路径，记一条 path="" + write_root 的未命名条目。写不进 state 时（无 data 目录 / 写失败 / persisted:false）：只 eprintln 日志 + 在返回体里加 stateWarning（含 state 文件路径与原因），主能力照常成功。manifest 只改了 `state` 的 desc（告诉 agent /recent 在哪）；bootstrap 保持模板默认、不新增迁移、不建 Turso 表（manifest 无 tables、条目仍 29 项、无 recent/workbooks 之类新能力）。测试：cargo test → 115 passed 零 warning（新增 tests/state_contract.rs 15 条与 src/state.rs 5 条单测，其余未回退）：open/save/相对 save/new_workbook/call/batch 各记一条；同 path+root 去重置顶、同 path 换根算两条；25 次 save 后只留 20 条且最旧被淘汰；条目只有 path/opened_at/root、state.json 只有 recent 一个键（不含单元格数据、不含临时 UI 状态）；state 目录被堵死时返回 stateWarning 且能力仍 ok:true，修好后不再警告并正常记录；state.json 损坏 / 非对象时读作空列表并重建；缺字段的坏条目被跳过；被拒的调用不写 recent；recent 跨插件重启仍在；bootstrap/manifest 仍是模板默认。真二进制烟测（宿主 stdio + 真 gridcraft-cli 0.20.0）：new_workbook → 未命名条目，save_workbook 落盘 → 绝对路径条目（write_root），再 open_workbook 同一 path 去重置顶，state.json keys=[recent]、条目 keys=[opened_at,path,root]，`state load` 能力看得到 recent[0]，越界 save 被拦且不写 recent，shutdown 后无残留 gridcraft-cli。构建：sh build.sh → out/gridcraft.exe；template.build → .spk 16 文件，template.verify ok:true、capabilities 29 项、warnings:[]。实现说明：recent 的读写特意走 runtime 的 `state` 能力（而不是自己写文件），所以 agent 调 `state load` 看到的就是同一份，不存在第二个真相源；测试里用 SVCD_PLUGIN_DIR 把插件 data 指到临时目录，并在用例间串行+清 state.json。

