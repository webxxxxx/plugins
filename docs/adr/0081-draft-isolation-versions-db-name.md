# 0081 草稿隔离、标准项目版本恢复与数据库命名

## 背景与事实

- 草稿模式期间暂停自动保存，但退出草稿模式（或切换模式/切页）时 store 仍保留草稿快照；`draftMode=false` 后自动保存恢复，把未点“保存为正式页面”的草稿写进正式 `.svelte` 文件。`files.svelte.ts` 的 `pagehide` 也忽略暂停标记。
- 标准编辑器适配器 `svelte-project-api.ts` 的 `restoreVersion` 抛“标准 Svelte 项目暂不支持恢复旧版本快照”，save/list/delete version 还是内存假实现；插件 `files.rs` 实际已支持标准项目版本（整项目源码快照 + page 过滤 + before-restore 检查点）。
- 标准项目数据库一直是 `webxui/<projectId>.db`，Turso 下拉中看不到项目名；Turso data 目录下的 `.db` 文件即数据库显示名。
- 标准项目页面/组件里 CrudBlock 与 turso 动作的 `database` 字符串按旧命名写入；改命名必须同时迁移数据库文件和页面源码，不能丢数据。

## 决策

1. 草稿退出：`App.svelte` 进入草稿时记录正式基线（snapshot + dirty）；主动退出/切模式/切页时用 `store.restoreDraftSnapshot(baseline)` 回退，基线原本干净则 `markSaved()`；基线原本脏则保持脏。页面/文件切换路径不再把旧基线写进新页；`files.svelte.ts` `pagehide` 在草稿暂停期间不 flush。
2. 版本历史：适配器 save/list/restore/delete version 转发插件真实能力；恢复后 continue 现有 `reloadRestoredPage` 流程。
3. 数据库命名：`tables::database_for(projectId, projectName)` 产出 `webxui/<slug>-<projectId>.db`，`slug` 由项目名 ASCII 化（空则退回旧 id）。项目文档/摘要/`wb_bind_workspace` 暴露 `database`；前端 CrudBlock/表面板/工作台设计器统一用该字段。
4. 迁移：`main.rs` 在 `get_file/list_files/wb_bind_workspace/svelte_build/publish_app` 触发幂等迁移：只在标准 simple 项目且存在表时执行；直接重命名 `<host data>/plugins/turso/data/webxui/<old>.db` 到新名（含 -wal/-shm；目标存在则拒绝覆盖，旧不存在而目标存在则幂等），随后替换 `webxui/pages`、`webxui/components` 中旧 database 字符串。

## 取舍

- 数据库文件与页面字符串一次性重命名，而不是仅 UI 显示别名：Turso 插件是通用文件枚举，不跨插件查项目名；重命名才能真正在 Turso 下拉看到项目名。
- 直接访问同级 Turso 数据目录以绕过 Turso 插件无 rename 能力的限制（不新增宿主/插件能力）；目录不可用或重命名失败时迁移报错，不静默丢数据。
- 中文项目名 ASCII 化后为空时退回 `webxui/<projectId>.db`，保证文件名安全；这类项目仍可通过项目 id 区分。

## 验证

- 单测：`database_for`/`legacy_database_for`/页面改写；适配器版本真实调用；草稿基线恢复判定。
- 真实项目：迁移后 `webxui/test-proj-fe8f063a987b.db` 存在、旧文件消失、home/baidu 源码替换、`orders` 数据保留。
- 真实编辑器：历史恢复成功（“已恢复 home”），草稿注入标记后进入/退出草稿正式 `.svelte` 文件不变。
