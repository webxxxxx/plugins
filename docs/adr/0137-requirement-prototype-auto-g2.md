# ADR-0137：需求级原型页面归属与最后一面自动 G2

## 背景与事实

- 当前产品的“原型”就是一个页面，不是“一套原型包含多个页面”。因此关系应为：一个需求对应多个原型页面（`需求 1:N 原型页面`）。
- 事实源是 `webxui/pages/*.svelte`，页面名为全局唯一的文件名。`wb_prototype_pages_list` 只接受 `project_id`，页面没有 `requirement_id` 归属，所有需求页面混在同一个项目列表里。
- 当前 G2 确认是项目级的：`.workbench/prototype-confirmation.json` 只有一份，`pageSourceHash` 覆盖项目全部页面/组件/配置；`wb_prototype_page_confirm` 接收页面名但不使用，实际对全项目构建、截图全部页面并写整份确认快照。后一个需求确认会覆盖前一个需求的确认记录。
- 当前还有两个独立入口：UI/能力 `wb_prototype_submit` 发 `prototype.submitted` 信号；flow 中 `proto_edit_wait -> gate2`，`gate2` 是人工 Decision“确认原型（G2）”，批准后才进入 `spec_open`。`wb_prototype_source_confirm` 也能对整项目做 G2 确认。
- 用户明确：原型确认不需要单独提供功能；一个需求的最后一个页面确认后，就是该需求的原型确认（G2）。
- 当前流程限制同一项目同时只允许一条需求处于 `prototype`/`g2`。该限制可以先保留，但页面归属和确认快照必须按需求隔离。
- 现有项目 `D:\test`（`proj-36c45b3695d9`）只有一个需求 `req-0001`（effort `todo-req-0001`），已有项目级确认快照；迁移必须保持其 G2 结果。

## 决策

1. **原型页面归属需求**
   - 页面源码仍为 `webxui/pages/<name>.svelte`，页面名全局唯一；归属事实写到 `.workbench/prototype-pages.json`（schema 1）：
     ```json
     {
       "schema": 1,
       "pages": {
         "home": {
           "requirement_id": "req-0001",
           "effort": "todo-req-0001",
           "confirmedHash": "...",
           "confirmedAtMs": 0,
           "screenshot": ".workbench/prototype-screenshots/home-1280x900.png"
         }
       }
     }
     ```
   - `wb_prototype_page_save` 接受 `requirement_id`；新页面必须能确定归属。只有一个需求时可回退到该需求；多需求且未指定时返回可读错误。原型代理经文件工具新写出的无归属页面，在存在唯一活跃原型需求（`prototype`/`g2`）时自动归属该需求；不会自动猜测多需求旧项目里的历史页面。
   - 页面重命名同步迁移归属；删除同步移除元数据；页面列表返回每个页面的 `requirement_id`/`effort`。
   - 需求已通过原型确认后再新增页面会被拒绝，避免绕过 G2；修改已有页面允许，但只影响页面源码 draft/后续开发，不回退已完成的 G2。

2. **逐页确认是唯一人工动作**
   - 每个页面的源码 hash 由“该页面文件 + 所有非页面共享源码（组件、SDK、配置等）”确定性计算；其他需求的页面变化不影响本页面 hash，共享组件/配置变化会影响。
   - `wb_prototype_page_confirm` 只确认指定的页面：校验归属、构建 Svelte 工程、对该页面路由截图、写该页面的 `confirmedHash/screenshot/confirmedAtMs`。页面或共享源码变化后，旧确认 hash 失效，页面回到待确认。
   - 删除 `wb_prototype_submit` 与 `wb_prototype_source_confirm` 能力、对应的 UI“提交原型”按钮和整项目确认入口。保留 `wb_prototype_pages_list` 与只读 `wb_prototype_source_status`。
   - 页面列表/前端不再提供单独的“确认原型（G2）”按钮。

3. **最后一个页面确认自动形成需求 G2**
   - 需求 G2 快照按需求保存到 `.workbench/prototype-confirmations/<requirement_id>.json`，记录 `requirementId`、`effort`、该需求全部页面、全部页面确认 hash、截图、需求页面集合 hash、`confirmedAt` 和 `commit`。
   - 每次页面确认后检查该需求名下所有页面：全部存在且当前页面 hash 等于各自 `confirmedHash` 时，若需求 G2 快照尚不存在，就自动写入快照并发 `prototype.confirmed` 信号给该需求的活跃原型 flow；不需要额外人工确认。
   - 已形成的需求 G2 快照是不可变基线：之后开发阶段对页面源码的修改会让页面列表显示源码 draft，但不会清除/覆盖需求 G2；这与 ADR-0134 的开发阶段显示一致。
   - flow 删除 `gate2` 人工节点和 `g2` 步骤；`proto_edit_wait` 改为等待 `prototype.confirmed`，随后直接进入 `spec_open`。`proto_check` 输出需求级 `confirmed`，若页面在到达等待前已全部确认，可直接进入 `spec_open`。

4. **需求状态按需求检查 G2**
   - `wb_requirements_list` 增加 `prototype_confirmed`；`wb_requirements_implement` 续跑、失败恢复和 run action 都使用该需求的确认，而不是项目级 `has_confirmation`。
   - 项目级 `wb_progress_get.gates.G2` 保留兼容语义（任一需求已确认或 headless）；需求实际 G2 以需求级 `prototype_confirmed` 为准。
   - 手工无归属页面的旧项目只有在存在唯一需求时才可回退 G2；多需求且页面归属不明时不猜测。

5. **旧项目迁移**
   - 旧 `.workbench/prototype-confirmation.json` 保留为只读兼容来源。项目只有一个需求时，工作台首次读取页面列表/状态会：
     - 把无归属的现有页面归属到该需求；
     - 把旧项目级确认复制为需求级确认文件（保留原 hash/截图/commit/时间），不重新构建或要求用户再次确认。
   - 多需求且仍只有旧项目级确认时，不自动分配历史页面；需要用户显式为页面指定需求后再形成各自确认。
   - 当前真实项目管理器后续加载工作台时触发迁移；迁移写入元数据并提交一次迁移提交。

## 取舍与边界

- 页面名仍全局唯一，不允许不同需求拥有同名页面；需要同名页面时由文件名命名空间（如需求前缀）解决，不修改 Svelte 路由/构建结构。
- 逐页确认仍需构建/截图；最后一面确认会再构建一次该页面。共享组件变化使多个页面同时回到待确认是正确成本。
- 保留同一项目同一时间只有一条需求处于原型/G2 的限制；本票不实现多需求并行原型工作区。
- 页面确认快照不可变，后续开发改动不会回退 G2；需要重新评审原型时走重新进入原型阶段的流程。
- 不新增“确认原型”Decision，不保留旧提交/整项目确认入口；历史已存在的人工 G2 Decision 不做数据重写。

## 验证方式

- Rust：页面归属/列表按需求过滤；旧单需求项目迁移（页面归属、需求级确认、hash 保持）；逐页确认只影响当前页面；需求最后一面确认自动写需求 G2 并向活跃 run 发 `prototype.confirmed`；另一需求页面确认不覆盖前一需求快照；页面/共享源码变化使确认失效；无独立提交/整项目确认能力；需求级 `prototype_confirmed` 与续跑判断。
- Flow 结构：无 `gate2` 人工节点/步骤；`proto_check` 条件边、`proto_edit_wait` 等 `prototype.confirmed`，确认后进 `spec_open`；更新并运行 flow 图校验。
- 前端：移除提交原型入口与相关 helper；原型 tab 有需求选择器、按需求过滤页面、只保留页面确认、meta 显示需求级确认数量；最后一面确认自动提示 G2。
- 全量 WebXUI Rust/JS、`git diff --check`、构建安装。
- 真实 `D:\test`：工作台加载后旧项目级确认迁移到 `req-0001`，页面归属 `todo-req-0001`，G2 仍为已确认，原型 tab 不出现待确认或独立确认按钮；页面列表与需求状态正确。

## 验证结果

- WebXUI 全量 Rust **208 passed**；前端 `workbench-ui-test.mjs` **44 passed**；`node --check`、flow/manifest JSON 解析、`git diff --check` 通过。
- 新增回归：多需求页面归属/过滤、逐页确认与需求最后一面自动 G2、跨需求确认快照不覆盖、场景中活动需求的 `prototype.confirmed` 信号、共享源码改变页面 hash、旧单需求项目迁移及开发修改不回退 G2、原型代理新写无归属页面归给当前活跃需求、独立提交/整项目确认能力已从 manifest 移除。
- 构建并替换安装 WebXUI 0.3.211（PID 33800，running）；安装后的前端包含需求选择器、逐页确认逻辑，`wb-prototype-submit` 已移除；安装 manifest 不含 `wb_prototype_submit`/`wb_prototype_source_confirm`，安装 flow 不含 `gate2` 且等待 `prototype.confirmed`；安装二进制 SHA-256 与构建产物一致。
- 真实项目 `D:\test`：加载页面列表触发旧确认迁移，生成 `.workbench/prototype-pages.json` 与 `.workbench/prototype-confirmations/req-0001.json`；`home` 归属 `req-0001`/`todo-req-0001`，`wb_requirements_list` 返回 `prototype_confirmed=true`；迁移提交 `885beab` 同时带入当时未跟踪的 `.webxui/project.json` 与 `releases/0.1.0.json`（工作台提交走 `git add -A`）。Edge/CDP 真实原型 tab 显示“共 1 个原型 · 已确认 1 · G2 已确认”，需求选择器显示“todo · 原型已确认”，独立提交按钮不存在；开发修改导致页面源 `confirmed=false` 时，需求 G2 仍为已确认。
- 真实宿主临时项目生产入口验证：创建两页原型，第一页调用 `wb_prototype_page_confirm` 返回 `g2_confirmed=false`（第一页 `confirmed=true`、第二页仍 draft）；第二页确认返回 `g2_confirmed=true`、`g2_created=true`，两页均 confirmed，生成 `req-0001` 需求级确认文件，`wb_requirements_list.prototype_confirmed=true`。临时项目和目录已删除。
- 验证边界：flow 的 `prototype.confirmed` 自动推进由 flow 图断言与 FakeHost 信号测试覆盖；未在真实宿主启动完整需求 flow 驱动自动推进。真实宿主已验证逐页确认生产入口与自动 G2 快照生成。
