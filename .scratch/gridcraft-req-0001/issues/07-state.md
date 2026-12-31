---
id: 07-state
title: state 最近工作簿与数据表边界
status: claimed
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
