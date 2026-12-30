# ADR-0142：构建子进程解析 pnpm/node 工具目录

> 更新（WebXUI ADR-0024）：编辑器扩展模式的手动字段/节点编辑与结构操作 UI 已撤回，改为只读预览 + AI Refine 源码编辑；本文的 pnpm 工具目录修复仍有效并继续保留，验证记录中关于节点上移/下移/删除的描述属于历史记录。

## 背景与事实

- 编辑器源码/扩展模式首次打开页面会调用 `svelte_build({project_id, island:true})`；当前真实宿主的 WebXUI 0.3.211 调用返回 `ok:false, stage:"build"`，stderr 为 `'pnpm' is not recognized as an internal or external command`。页面因此只显示扩展模式说明，没有 island 画布。
- `src/svelte_pages.rs::run_pnpm` 在 Windows 上固定执行 `cmd /C pnpm ...`，只依赖插件进程继承的 `PATH`/`PATHEXT`；`svelte_build` 主应用与 island 构建、`svelte_islands.rs` 都走这个入口。
- 本机实测 pnpm 位于 `D:\soft\npm\pnpm.cmd`，node 位于 `D:\soft\nodejs\node.exe`；用户环境变量 `NPM_HOME=D:\soft\npm` 存在，但插件服务进程的 PATH 不包含 `D:\soft\npm`。因此不是项目依赖问题，而是插件服务启动环境缺失工具目录。
- 不应把 `D:\soft\npm` 这类绝对路径硬编码进插件；应优先使用显式环境约定和通用安装位置，并让构建子进程自行拥有完整 PATH。

## 决策

1. `run_pnpm` 在启动子进程前计算工具目录并注入子进程环境：
   - 参考 `NPM_HOME`、`PNPM_HOME`、`NPM_CONFIG_PREFIX`、`NODE_HOME`、`NVM_SYMLINK`，以及 `%APPDATA%\npm`、`%LOCALAPPDATA%\pnpm`、`%LOCALAPPDATA%\Programs\nodejs`、`%ProgramFiles%\nodejs`、`%ProgramFiles(x86)%\nodejs`。
   - 从 PATH 或上述目录中找到 node/pnpm 所在目录后，同时检查其父目录下的 `npm`、`pnpm`、`nodejs`、`node` 同级目录，覆盖 node 与 npm/pnpm 分目录安装的布局。
   - 不硬编码具体用户目录；`WEBXUI_PNPM`/`WEBXUI_NODE` 环境变量仍可通过常规 PATH/标准目录机制生效。
2. 将发现的目录前置到子进程 `PATH`；若 `PATHEXT` 缺失或不含 `.CMD`，补充 `.CMD`，保证 `cmd /C pnpm` 能解析 `.cmd` shim。
3. 对主应用构建与 island 构建统一生效（均调用 `run_pnpm`）；不改变构建命令、参数和默认构建语义。Linux/macOS 仍使用 `pnpm` 可执行文件，PATH 增强逻辑同样适用。
4. 错误信息保持可诊断：如果仍找不到 pnpm，`svelte_build` 继续返回构建失败与 stdout/stderr，界面展示错误。

## 验证方式

- 重新构建并替换安装 WebXUI 0.3.211；通过真实宿主 `/api/v1/call` 调用 `webxui.svelte_build({project_id,island:true})`，确认 `ok:true` 且返回 island；编辑器打开 `D:\bd` 页面不再出现 pnpm 错误。
- 插件 Rust 定向与全量测试保持通过；默认 `svelte_build` 不带 `island` 的行为不变。
- 真实项目 `D:\bd` 两页仍能在 Shadow DOM 中显示；`D:\bd` 工作区保持干净。
- 验证结果（2026-12-30）：
  - 重新构建并替换安装 WebXUI 0.3.211（PID 14640），安装 editor bundle `svelte-EfRjsYmq.js`。真实宿主调用 `webxui.svelte_build({project_id:"proj-9aa71b222992", island:true})` 返回 `ok:true, stage:"build"`，`island.js` 86,456 字符、`island.css` 23,253 字符；原先的 `'pnpm' is not recognized` 不再出现。
  - 真实 `D:\bd` 编辑器打开 `home`/`search`，Shadow DOM 画布正常挂载（94/121 个 `data-wx-id` 节点，无 iframe），扩展模式节点面板显示；节点上移/下移实测能写回并恢复原始 `home.svelte`，`D:\bd` 工作区保持干净。
  - 插件 `svelte_pages` 定向测试 5 项通过；webxui 插件 Rust 全量 **210 passed**（含提示词回归），安装版 prompt 已包含同级上移/下移/删除的新说明；宿主三份技能文档已同步且哈希一致。
  - 最终 editor bundle `svelte-EfRjsYmq.js` / CSS `svelte-BI-KSO5t.css` 已同步安装；安装资产与构建产物一致。
