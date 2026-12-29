# ADR-0121：Agent `project_open` 的工作区重名消歧（票 #200）

## Context

- Agent 项目注册表（`plugins/agent/src/plugin/project_registry.rs`）以项目名全局唯一（忽略 ASCII 大小写），路径单独保存；默认工作区（本机为 `D:\learn\harmess_workspace`）首次加载时会扫描其直接子目录中带 `.scratch` 的项目并登记为同名项目。
- `agent.project_open`（`plugins/agent/src/plugin/projects.rs`）对未登记路径取目录 basename 作为项目名，然后校验全局唯一。若另一个已登记项目的名字相同（常见于 Agent 默认工作区里已有 `todo`，而 WebXUI 的新复杂项目工作区是 `D:\test\todo`），会返回“项目名已存在：todo（<旧路径>）；请先重命名已有项目或更改目录名”。WebXUI 工作台首轮需求的 `req_open` 通过 `agent.project_open` 登记工作区，因此第一次实施会在第一步失败。
- WebXUI 的 `project.id` 是工作区规范路径哈希，和 Agent 的项目名不是同一身份；Agent 不能再把不同路径的新项目因 basename 相同而拒绝。Agent 前端、会话归属和工具白名单都按项目名寻址，所以仅允许注册表出现重名而不区分会话是不可行的。

## Decision

- `agent.project_open` 保留“同路径幂等返回原项目名”；对尚未登记的新路径，若目录 basename 已被另一个路径占用，则自动生成确定性别名 `<basename>-<规范化路径 sha256 前 8 位>`，必要时追加数字后缀直到唯一。别名截断 basename 以满足 64 字符项目名上限，并继续通过 `validate_project_name` 校验。
- 响应中的 `project.name` 返回实际登记名，并新增布尔字段 `name_conflict` 表示是否因重名消歧。调用方（包括 WebXUI `execution_open`、清理/删除项目）继续使用返回的 `project.name` 创建会话和寻址，不需要自己拼别名。
- `project_create` 与 `project_rename` 仍保持显式重名报错（用户主动指定名字时不允许静默替换）；`project_open` 只对自动推导出的目录名做消歧。
- 取舍：重名项目在 Agent UI 中显示带路径哈希后缀的名字（可用 `project_rename` 手动改成更友好的唯一名）；别名对同一规范路径稳定，重开项目不会产生新别名。旧项目名不被改写，同路径旧项目继续使用原名字。

## Verification

- Agent 项目测试：同路径 `project_open` 幂等；不同路径同名目录分别登记为不同名字，第二个带 `name_conflict:true` 和路径哈希后缀，`.scratch` 自动创建；可使用返回别名创建会话；`project_create`/`project_rename` 的重名拒绝不变。
- 运行 `cd plugins/agent && cargo test --offline`、`node tools/size-lint.mjs`（既有违规不新增）、`git diff --check`。
- 验证结果（2026-12-30）：新增 `project_open_aliases_same_basename_on_different_paths` 通过；`plugins/agent` 全量 209 passed；`size-lint` 仍为既有 5 条超限、无新增；`git diff --check` 通过。
