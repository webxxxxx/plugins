# 0078 标准 spk 发布产物携带表迁移安装钩子

## 背景与事实

- WebXUI 标准项目（ADR-0077）的表定义和迁移历史存放在项目 `<workspace>/.webxui/project.json` 的 `tables` / `migrations`。
- 开发态数据库是 Turso 插件数据目录下 `webxui/<projectId>.db`（`tables::database_for` / `tables.ts::databaseFor`），建表由前端在保存表设计时调用 `turso.migrate` 完成。
- 发布走 `publish_app` → `standard_project::prepare_build` → 模板 Vite + Rust 构建 → `plugin bundle`。此前 `prepare_build` 只写应用 id/name/version/desc/ui，**没有把迁移写进 `package/manifest.json` 的 `hooks.postInstall`**；`publish::post_install_hook` 虽存在，但只被已删除的旧 AOT 导出路径使用且直接声明 `call: "turso.migrate"`。宿主 `plugin-manager` 要求声明式 postInstall `call` 必须是**本包 manifest 已声明能力**，并在安装临时启动的服务上执行；因此标准应用没有表迁移钩子，删库/卸载重装后不会重建数据库和表。
- 标准项目后端模板 `BACKEND_MAIN` 只实现 `ping` / `state`，没有能把安装动作转给 Turso 的能力；SDK `Context::peer()` / `Peer::call(service, capability, arguments)` 提供插件向宿主服务调用的通道。

## 决策

1. 标准项目脚手架和 `prepare_build` 兼容升级的标准后端新增 `bootstrap` 能力：接收 `{ database, migrations }`；由于宿主当前在同步执行 postInstall call 期间不泵入站 `svcd.call`（嵌套 call 会 30 秒超时），`bootstrap` 在后台线程排队 `peer.call("turso", "migrate", ...)`、短暂等待线程发出请求后立即返回 `{"queued":true}`；宿主安装循环恢复后执行幂等迁移，失败写插件日志（当前宿主限制下的取舍）。
2. `prepare_build` 读取项目 `.webxui/project.json`（缺失则无迁移）：
   - 有迁移时，在临时 manifest 中写入 `hooks.postInstall = [{ call: "bootstrap", arguments: { database, migrations: [{version,name,sql}] } }]`，其中 `database = webxui/<projectId>.db`；合并已有 postInstall 动作，保留其它 hooks；`dependencies` 保证包含 `turso`。
   - 为旧脚手架生成的标准项目临时补齐后端 `bootstrap` 能力（识别旧模板并幂等升级；未知自定义后端在有迁移时明确报错，不静默丢失迁移）；`BuildGuard` 同时备份并恢复 `src/main.rs`，发布完成后项目源码不被临时改动污染。
   - 新脚手架 manifest 直接声明 `bootstrap` 能力（默认存在），`dependencies` 默认空数组。
3. 安装时宿主启动应用临时服务并调用 `bootstrap`；删除数据库后卸载重装即重新执行迁移建库建表。已有开发态数据库不受影响，`turso.migrate` 幂等/校验 checksum 仍由 Turso 负责。安装成功不等待迁移结果，迁移失败只记日志、不回滚安装。

## 取舍

- 不把 `turso.migrate` 直接写进 manifest postInstall：宿主会按本包能力校验并拒绝，且不会调用 Turso 服务。
- 不改写用户业务后端逻辑：只升级匹配标准模板的文件；自定义后端需自行实现 `bootstrap` 能力，否则发布报错提示。
- 迁移只在安装钩子执行；已安装应用运行中直接删除数据库文件不会被自动重建（重装或手动迁移），避免运行期隐式 DDL。

## 验证

- `standard_project` 单测：新脚手架含 `bootstrap` 能力与模板分支；`prepare_build` 对旧模板 + 项目迁移生成 hook/dependency/capability，`BuildGuard` 恢复 `src/main.rs`/manifest。
- `publish` 现有 postInstall 测试保持；Rust 定向测试通过。
- 真实发布/卸载重装冒烟（2026-12-28 深夜）：复制项目为临时 `proj-migtest`/`migtest` 0.1.1，经真实插件发布得到 spk；删除 `webxui/proj-migtest.db`、卸载再安装，安装返回成功，约 1 秒内自动重建数据库，`__wx_migrations` 与 `orders` 表存在；临时应用、项目登记和数据库已清理。
