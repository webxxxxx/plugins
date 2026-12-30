# ADR-0149：开发库与发布应用数据库隔离，并清理开发库中未登记的旧表

## 背景与事实

- 开发（标准 Svelte 项目）数据库命名由 `tables::database_for(project_id, project_name)` 决定：`webxui/<项目名 slug>-<projectId>.db`。当前项目 `proj-fe8f063a987b` 的开发库是 `webxui/test-proj-fe8f063a987b.db`，里面有 12 月 28 日创建的 `orders` 表（2 行数据）和已应用的迁移 v1 `create_orders`。
- 发布路径上，标准 Svelte 项目的 `publish_app` 调用 `standard_project::prepare_build`。改动前该方法把 `postInstall` 的 `bootstrap` 迁移写入开发库名（`database_for(project_id, project_name)`）；标准项目页面由编辑器写入 `database="webxui/test-proj-fe8f063a987b.db"` 等开发库字符串，发布构建没有改写这些引用。`publish::published_database(app_id)`（`webxui/apps/<appId>.db`）和 `publish::namespace_database` 只用于旧 AOT 路径，标准 Svelte 发布没有用上。结果是发布应用实际仍读写开发库，开发库与发布库没有隔离。
- 开发端表操作在 `projects/app.js`：改动前 `confirmTableSave` 生成迁移后直接调用 `applyMigrations(ui, database, plan.migrations)`，成功后再 `save_tables` 写项目元数据；`deleteTable` 同路径生成 DROP 迁移再写元数据。用户要求：开发环境新增表写入元数据，删除表既从元数据删除也删除开发库；开发时若出现重复，先删除旧的再建新的。
- 现实故障：`proj-fe8f063a987b` 的项目元数据（`.webxui/project.json`）里 `tables`/`migrations` 为空，但开发库保留着 12 月 28 日的旧 `orders` 表和 v1。用户在 12 月 30 日重新创建同名项目/工作区后复用同 project id/数据库，保存新 `orders` 时生成新的 v1 SQL，与旧 v1 checksum 冲突，返回 `MIGRATION_CHECKSUM_MISMATCH`。项目删除只移除登记，工作区和 Turso 开发库保留（`store::delete_project` 的 `workspace_kept: true`）；同名简单项目默认工作区路径和 project id 稳定，因此会继续复用旧库。
- 旧 `orders` 表的建表 SQL 能从数据库 schema 与 `tables::create_table_sql` 格式重放，checksum 与 `__wx_migrations` 中记录一致（`f3b20c...`）。但项目元数据已丢失，无法仅凭元数据恢复历史；用户要求开发环境遇到这类重复旧库状态时先删除旧的开发库表/迁移再新建。

## 决策

1. **开发库与发布库分离**：
   - 开发库继续使用 `tables::database_for(project_id, project_name)`，即工作台/编辑器的 `webxui/<slug>-<projectId>.db`。
   - 发布应用使用 `publish::published_database(app_id)`，即 `webxui/apps/<appId>.db`。`standard_project::prepare_build` 的 `bootstrap`/`postInstall` 迁移目标改为发布库。
   - 发布构建时，通过新的备份改写助手在 `webxui/` 源码中查找当前开发库字符串（跳过 `node_modules`/`dist`/`.vite`/`.git`/`tests`/`public` 和二进制/非文本文件），把页面/组件/运行时代码中的引用替换为发布库路径；每个被修改文件先写入 `BuildGuard` 备份，构建结束后（成功或失败）恢复原字节。开发库本身、项目元数据和开发页面源码不被发布改变。
2. **开发库以项目元数据为权威并清理孤立表/迁移**：在 `table-actions.js` 的新开发迁移助手（工作台专用）调用 `turso.migrate` 前：
   - 从项目元数据取已登记的表 key 和迁移版本；通过宿主 Turso 查询开发库中的业务表/视图与 `migrate_status` 的已应用 `app` 迁移。
   - 开发库中名称未出现在项目元数据中的表/视图按“旧重复”删除（`DROP TABLE/VIEW`）；已应用到 `__wx_migrations` 但不在元数据迁移列表中的版本删除对应记录。
   - 然后应用本次计划迁移；`confirmTableSave` / `deleteTable` / `saveTablePlan` 都走此助手。`confirmTableSave` 在迁移前用 `get_file` 取最新项目元数据并校验 `plan.revision`；`deleteTable` 取最新文档并确认表仍存在；`saveTablePlan` 同样校验 revision，避免用陈旧计划清理/迁移。这样新增表会写入元数据并迁移开发库；删除表生成 DROP 迁移后移除元数据；旧的未登记 `orders` 表和 v1 在下次保存前被清理，新设计可按 v1 正常创建。清理结果由工作台 toast/日志说明。
   - 编辑器复制公共表的独立路径（WebXUI `spikes/editor-prototype/src/table-palette.svelte.ts`）也先校验 revision 并按同一规则清理开发库再迁移，见 WebXUI ADR-0029。
3. **测试**：
   - Rust 测试覆盖：`prepare_build` 重写页面开发库引用为 `webxui/apps/<appId>.db`、bootstrap hook 指向发布库、`BuildGuard` 释放后页面与 manifest 恢复；发布库路径与开发库不同。
   - 工作台 JS 测试覆盖：开发迁移前的孤立表/迁移计算（元数据为空时全部旧表/迁移为孤立；已登记表保留）；清理只作用于开发环境；现有添加/删除流程回归。
   - 真实宿主验证：当前开发项目下次保存数据表会先清理未登记的旧 `orders` 和 v1，再按新 `orders` 设计创建并写入元数据；开发库之外不影响数据库。发布包可通过测试/构建检查发布库路径与开发库不同。

## 取舍与边界

- 开发库清理以项目元数据为权威，**会删除元数据里没有的旧表和旧迁移记录及其数据**；这是用户要求的“先删除旧的再建新的”策略。发布库与开发库隔离后，清理只作用于开发库。若以后需要保留旧数据，应先在清理前备份。
- 已发布且仍运行旧版本的应用不会自动迁移：它们过去使用的开发库路径/数据不会被重新定向；需要重新发布（新版本从空的 `webxui/apps/<appId>.db` 开始）。同一 app id 的发布版本共用该发布库；不同 app id 相互隔离。
- 开发库中登记的表/迁移不会被删除；只清理未登记项。清理前会先查询并重组 SQL，失败则不继续写元数据。发布构建的临时源码改写由 BuildGuard 恢复，不改变开发工作区。
- 不改变 `turso.migrate` 的校验规则；迁移历史必须与提供的 SQL 一致。发布构建以 app id 作为发布库键；如果用户希望发布库按版本隔离，需要另行设计。

## 验证方式

- `cargo test --offline standard_project publish`：新增/更新的发布构建测试、页面重写与恢复、bootstrap 发布库断言。
- `node plugins/webxui/scripts/workbench-ui-test.mjs`：新增孤立表/迁移清理测试；现有工作台测试通过。
- 真实 WebXUI 0.3.211：安装后重新发布或至少在临时项目上检查构建产物页面的数据库字段、manifest bootstrap 的 database 为 `webxui/apps/<appId>.db`；真实项目中保存新数据表前清理旧 `orders`，保存成功且元数据记录 `orders`/v1。
- `D:\bd` 的用户 `home.svelte` 改动保持不变。

## 验证结果（2026-12-30）

- 插件 Rust 全量：`cargo test --offline --manifest-path plugins/webxui/Cargo.toml -- --test-threads=1` **218 passed**；其中 `standard_project` 7 项通过，`prepare_build_injects_bootstrap_hook_for_project_migrations` 断言 bootstrap/postInstall 的 database 为 `webxui/apps/todo.db`、页面 `webxui/todo-proj-abc.db` 在构建期间被改写为 `webxui/apps/todo.db`、guard 释放后页面与 manifest 恢复原字节。
- 工作台 JS：`node scripts/workbench-ui-test.mjs` **52 passed**（新增清理计划、SQL 引号、孤儿 orders + v1 先清理再迁移、已登记表保留、revision 冲突路径、保存/删除接入），`node --check app.js` / `table-actions.js` 通过。
- WebXUI 编辑器：`pnpm run typecheck`、`pnpm test` **198 文件 / 1472 passed**、`pnpm run build:editor`（主包 `svelte-BokwCwp7.js`、CSS `svelte-r0MpGk7a.css`）、`node scripts/smoke-old-editor.mjs` 通过；编辑器复制路径见 WebXUI ADR-0029。
- 真实宿主开发库验证：用当前开发库（`webxui/test-proj-fe8f063a987b.db`，旧 orders 表 2 行 + 已应用 v1）的只读备份副本，调用**安装版** `payload/web/projects/table-actions.js` 的 `applyDevelopmentMigrations`；结果为 `dropObjects=[orders]`、`dropMigrationVersions=[1]`，随后新 `create_orders` v1 成功应用，checksum 与新 SQL 的 SHA-256 一致，新表行数为 0 且 schema 为本次新设计；真实开发库未在本轮改动，仍是旧 orders 2 行、v1、元数据为空。
- 安装：`plugin-tools build --dir plugins/webxui --platform x86_64-pc-windows-msvc` → `plugin stop webxui` → `plugin install ... --strategy replace` → `plugin start webxui`，WebXUI 0.3.211 PID **5480**；安装的编辑器主包/CSS、`app.js`、`table-actions.js` 与构建/源产物 SHA-256 一致，安装二进制与 `plugins/webxui/out/webxui.exe` SHA-256 一致。`D:\bd` 仍只有用户原有 `home.svelte` 改动，真实项目元数据 revision/空 tables/migrations 未变。
- 未执行真实店铺发布/安装一个测试应用：发布隔离由 `prepare_build` 的单测与构建期源码改写/恢复断言覆盖。发布库不会被开发端清理；已发布旧版本不会自动重新指向新库，重新发布后新发布应用从空的 `webxui/apps/<appId>.db` 开始。
- 后续 CrudBlock 数据库路径回归（编辑器写入旧库名）修复后重装为 PID **18344**、主包 `svelte-DmeG9gaN.js`；详见 WebXUI ADR-0030 与 runbook §113。
