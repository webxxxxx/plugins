# ADR-0152：复杂项目不生成默认页面

- 状态：Accepted（2026-12-31）
- 相关：ADR-0075（标准 Svelte 工程脚手架）、ADR-0078（工作台复杂项目）、ADR-0109（原型空源码默认页）

## 背景与当前事实

- 2026-12-31 用户反馈：新建复杂项目 `zword` 后自带 `home.svelte`，但项目勾选了“无页面应用”，项目树中的 `home` 没有可用的打开入口。用户进一步明确：**所有复杂项目都不应生成默认页面**，不限于无页面应用。
- 项目登记：`D:\svcd\data\plugins\webxui\data\workbench\projects.json` 中 `proj-755a00e15aed`（`zword`）为 `kind: "complex"`、`headless: true`；工作区 `D:\learn\harmess_workspace\plugins\plugins\zword` 的 `.workbench/project.json` 同为复杂项目。其 `webxui/pages/home.svelte` 为 428 个字符（换行符为 CRLF），与脚手架常量逐字一致；`webxui/current.json` 的 `pages` 为 `[]`。
- 根因：`plugins/webxui/src/workbench/store.rs::create_project` 的 `kind == "complex"` 分支（约 800–824 行）调用 `standard_project::ensure_scaffold(&workspace, &app)`；`standard_project.rs::ensure_scaffold`（约 353 行）无论项目类型，都会在约 429 行用 `write_if_missing("webxui/pages/home.svelte", HOME_SVELTE)` 生成默认首页。简单项目同样依赖该默认首页。
- 不仅仅创建路径：`standard_project::prepare_build`（约 1253 行）和 `main.rs` 的标准工作区发布路径（约 2104 行）也会调用 `ensure_scaffold`，所以只在创建时删除文件，后续发布/补脚手架会再次补回。
- 简单项目升级为复杂项目时（`store.rs::upgrade_project`，约 855–900 行），原有简单项目的页面（包括未改动的默认首页）是用户工程已有内容；升级动作本身没有生成新页面。
- 当前项目树：`plugins/webxui/package/payload/web/projects/app.js::renderTree`（约 504–531 行）对复杂项目固定显示“需求”和“页面”两个分组，并按 `resource.pages` 渲染页面叶子。无页面应用的 `workbench.js` 已禁用原型页面新增并显示“无页面应用，无需页面”，因此默认 `home` 成为没有入口的空页面。
- 现有复杂项目 `D:\test`（`proj-36c45b3695d9`）的 `webxui/pages/home.svelte` 为 33,685 个字符，已被用户改写；不能用“复杂项目里存在 home 文件”作为删除条件。用户工作区 `D:\bd\webxui\pages\home.svelte` 也有用户修改，必须保持原样。

## 决策

1. **默认首页只属于简单项目脚手架**
   - `standard_project::ensure_scaffold_for_kind(root, app, kind)` 显式接收项目类型；`kind == "complex"` 时不创建 `webxui/pages/home.svelte`，其余标准工程文件仍按缺省补齐。简单项目首次创建仍生成默认首页。
   - `store::create_project` 的复杂项目和简单项目分别按各自 `kind` 调用；
   - `ensure_scaffold` 保留给已有调用点，读取 `<root>/.workbench/project.json` 的 `kind`：复杂项目跳过默认首页，无 `.workbench` 元数据或简单项目维持原行为。这样 `prepare_build` 与标准工作区发布路径的补脚手架也不会给复杂项目重新生成默认页。
2. **旧复杂项目的一次性清理**
   - 插件启动时扫描已登记且 `kind == "complex"` 的项目；对 `.workbench/project.json` 尚无 `default_page_migrated: true` 标记的项目执行一次迁移。
   - 只删除内容在统一 CRLF/LF 换行后与 `HOME_SVELTE` 完全一致的 `webxui/pages/home.svelte`。用户改写过的任何页面、非 `home` 页面都不删除。
   - 从简单项目升级来的复杂项目（元数据有 `upgraded_at_ms`）保留其原有页面，不参与删除；只补迁移标记。
   - 迁移无论是否实际删除文件都会写入 `default_page_migrated: true`，避免之后用户手工创建/恢复同名同内容页面时被再次当作旧脚手架清理。新创建的复杂项目在创建时直接写入该标记。
   - 清理不提交项目 Git，不覆盖用户其他改动。
3. **无页面应用的项目树不展示无效页面入口**
   - `renderTree` 仅在 `project.headless !== true` 时渲染复杂项目的“页面”分组和页面叶子；非无页面复杂项目保留该入口，用于进入原型流程。
   - 复杂项目仍可通过原型流程或源码新增页面；本决策只禁止自动生成默认页，不禁止用户有意创建的页面。
4. **保持简单项目与既有页面行为**
   - 简单项目默认首页、CrudBlock、数据库路径、发布隔离和已完成页面不被本次改动删除。
   - 复杂项目升级路径不追溯删除简单项目时期已有的页面。

## 取舍与边界

- 迁移只能识别“与模板完全一致”的文件；用户对默认页做过任何修改都会保守保留。因此极旧的复杂项目若已被用户改过默认页，仍会留下该页面，这是有意的数据安全取舍。
- `default_page_migrated` 是工作台项目元数据字段，不改变 `version` 语义；现有代码未消费该字段。
- 启动清理只处理已登记项目；未登记工作区不主动扫描，避免任意触碰用户目录。
- 前端仅隐藏无页面应用的页面入口；普通复杂项目在尚无页面时仍显示“页面”分组，这是进入原型阶段的正常入口。

## 验证方式

- Rust 单测：`standard_project` 中复杂项目脚手架不生成首页、已有页面不覆盖、`prepare_build` 对复杂项目不补首页；默认首页清理只删除模板内容，改写内容保留。
- Workbench 单测：复杂项目（headless 与非 headless）创建后无默认首页；启动迁移删除未改动旧默认页、保留改写页和升级项目页面、标记只生效一次；资源 API 对清理后的项目返回空页面列表。
- UI 单测：`node --check plugins/webxui/package/payload/web/projects/app.js`、`node plugins/webxui/scripts/workbench-ui-test.mjs`，覆盖无页面应用不渲染页面入口、普通复杂项目仍渲染。
- 回归：WebXUI 插件 Rust 全量测试；重装 WebXUI 0.3.211 并重启，确认真实 `zword` 的默认 `home.svelte` 已清理、`.workbench/project.json` 有迁移标记、`wb_project_resources` 返回空页面、`D:\test` 与 `D:\bd` 的用户页面未被修改。

## 验证结果（2026-12-31）

- Rust 定向：`standard_project` **16 passed**（新增复杂脚手架无首页、已有页面保留、`prepare_build` 不补首页、模板清理只删未改动页）；工作台启动迁移 **3 passed**（删除旧模板页、保留改写页并只迁移一次、保留简单项目升级带来的页面）。
- Rust 全量：`cargo test --offline --manifest-path plugins/webxui/Cargo.toml -- --test-threads=1` **232 passed**（119.09 s）。两个旧用例原先依赖复杂项目默认 `home`，已改为显式创建测试页面，测试意图不变。
- UI：`node --check plugins/webxui/package/payload/web/projects/app.js` 通过；`node plugins/webxui/scripts/workbench-ui-test.mjs` **53 tests passed**（新增无页面应用不渲染“页面”分组、普通复杂项目仍保留“页面”入口的断言）。
- 安装与真实项目：重新构建并安装 WebXUI 0.3.211，运行 PID **11320**。启动迁移后 `D:\learn\harmess_workspace\plugins\plugins\zword\webxui\pages\home.svelte` 已不存在；`.workbench/project.json` 写入 `"default_page_migrated": true`；`webxui.wb_project_resources` 返回 `pages: []`，项目仍为 `headless:true`、`kind:"complex"`。`zword` 的项目 Git 因删除页面和迁移元数据产生未提交改动（迁移按 ADR 不代为提交）。
- 未触碰用户页面：`D:\test\webxui\pages\home.svelte`（改写页）SHA-256 保持 `efae50be...d08d948d6`，`D:\bd\webxui\pages\home.svelte` 保持 `d83651a3...82ccfded`，简单项目 `test` 的默认首页保持 `d9af5303...05c5ff05d6`。
- 无页面应用的项目树验证：源码级 UI 测试确认 `project.headless` 为真时不渲染复杂项目的“页面”分组和叶子；非无页面应用保留原型页面入口。
- 复杂项目 QuickJS 发布补测（同时回答“复杂项目发布是否适配 QuickJS”）：从工作台 `publish_workspace` 发布临时 `headless:true`、0 页面复杂项目 `proj-cqprobe`，后台任务 `bg-1798648558295-1` completed，结果 `frontend:"quickjs"`；SPK **859,136 B**、SHA-256 `b7c71d07...e100a7`，`plugin verify` 5 files / 签名 valid；模板日志只执行预构建脚本 → cargo → `plugin bundle`，无 pnpm/Vite/Node 调用。临时项目登记与工作区已清理；详细记录见 ADR-0151。
