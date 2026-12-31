# template — 模板工具链（core）

宿主托管的 **core 系统组件**（`kind: core`，`modes: ["tool"]`）：把 `tools/cli` 的
模板创建与构建能力做成非交互、机器可读的 core 能力，给 WebXUI 发布流程和未来的 AI
调用使用。

它不常驻、没有 service：宿主每次调用起一个进程，stdin 传 JSON 参数，stdout 返回
JSON 结果。组件包自带 `templates/` 与 `sdk/`（构建时从仓库根复制进
`package/payload/template-repo/`），因此已安装的机器不需要 plugins 仓库 checkout、
`PLUGIN_TOOLS_REPO` 或本机 `plugin-tools` CLI 就能创建全部模板工程。

## 能力

| 能力 | 作用 |
|---|---|
| `templates` | 列出模板仓库里的模板：语言、支持平台、UI 选项、是否复合应用与参数说明 |
| `create` | 按模板创建工程（`rust` / `c` / `shell` / `powershell` / `script` / `app`），支持名称、输出目录、语言、平台、UI、描述、覆盖、刷新模板缓存 |
| `build` | 运行工程 `build.json` 并调用宿主 `plugin bundle --unsigned`，产出未签名 `.spk` / stage；支持 `platform` / `platforms` / `device` / `fat` / `stage` / `out` / `verify` / `frontend`（`auto` 默认、`quickjs`、`vite`） |
| `units` | 列出工程会产出的平台、设备变体与产物名（与 `build` 同一套解析） |
| `verify` | 调用宿主 `plugin verify --json` 校验一个已构建的 `.spk` |

边界：`build` 不接收签名私钥、不做发布、不访问 Git；QuickJS 前端生产编译器、标准
WebXUI `build.sh` 契约与打包/校验逻辑都在 `plugin-tools` crate（本组件直接依赖它），
最终仍由宿主 `plugin bundle` 打包。所有标准 WebXUI 后端工程（Rust/C/PowerShell 的标准 `build.sh`）
在 `frontend:auto`（默认）下先用 QuickJS 构建前端，再执行项目 `build.sh` 的后端步骤，不需要
Node/pnpm；QuickJS 不支持的页面（例如第三方 npm 依赖）失败且环境有 pnpm 时才回退项目原
`build.json`（Vite），`quickjs` 禁止回退，`vite` 强制原路径，自定义 `build.sh` 保持原流程。
标准 Rust 工程的 `Cargo.toml` 以 git
依赖引用 `svcd-plugin` 与 `webxui-app-runtime`；C/PowerShell 后端模板在创建项目时把 SDK 协议壳与
WebXUI runtime 写入工程（由模板的 `backend.json` 声明）。

`templates/webxui/` 是 WebXUI 项目模板分组（ADR-0165），不是 `template` 的语言模板：`templates` 只列出 `LANGUAGES` 中的六个语言，`create` 也不接受 `webxui`。该目录由 `plugin-tools` 的 `webxui_template` 模块编译期嵌入，供 WebXUI 创建项目时**独立选择前端与后端模板**并读取组合提示词：公共阶段提示词在 `common/prompts/`，前端模板在 `frontends/<id>/`（`frontend.json`、`project/`、`prompts/`），后端模板在 `backends/<id>/`（`backend.json`、`project/`、`prompts/`，可用 `vendor` 声明 SDK 源文件与目标路径）。默认前端 `svelte`、默认后端 `rust`，另有 `c` 与 `powershell` 后端。新增前端/后端模板只需增加对应目录并重建 plugin-tools 及使用它的 template core/WebXUI。

## 配置

`package/config/config.json`（配置页可表单编辑；保存时宿主先运行 `--check-config`）：

| 字段 | 说明 | 默认 |
|---|---|---|
| `template_repo` | 模板仓库：本地路径或 Git URL；留空使用组件包内置模板与 SDK | 空 |
| `template_ref` | Git 分支/标签（仅 Git 仓库）；留空用远端默认分支 | 空 |
| `template_cache_dir` | Git 缓存目录；相对路径从 svcd data 目录解析 | 空（`<svcd data>/template-cache`） |
| `cache_refresh_minutes` | 缓存超过该时间重新 fetch；0 = 每次 fetch；上限 1440 | 60 |
| `projects_root` | 默认项目根目录；`create` 未给 `dir` 时使用 | 空（`<svcd data>/projects`） |
| `default_language` | 默认模板：`rust` / `c` / `shell` / `powershell` / `script` / `app` | `rust` |
| `default_platforms` | 默认平台三元组列表（配置页多选）；留空用本机三元组 | `[]` |
| `default_ui` | 默认 UI：`headerless` / `web` / `gui` | `headerless` |
| `allow_overwrite` | 是否允许覆盖同名工程 | `false` |
| `host_plugin_bin` | 可选覆盖；留空自动从宿主安装目录 / `SVCD_PLUGIN_DIR` / 宿主配置 `install_dir` 查找 `plugin` 别名，回退 `SVCD_PLUGIN_BIN` 与 PATH | 空 |
| `build_timeout_seconds` | 单次构建/打包/校验超时；宿主 hook 上限 300 | 300 |

`--check-config` 校验未知键、类型、枚举与数值范围、本地模板仓库的 `templates/ + sdk/`
布局、缓存/项目目录形态、显式 `host_plugin_bin` 路径；内置模板仓库缺失也会报错。
运行时每次能力调用都重新读配置，保存后下一次调用立即生效。

本地路径解析：`template_repo`、`template_cache_dir`、`projects_root` 和显式
`host_plugin_bin` 的相对路径都从 **svcd data 目录**（如 `D:/svcd/data`）解析；
`template_cache_dir` 留空默认 `<svcd data>/template-cache`，`projects_root` 留空默认
`<svcd data>/projects`；`create` 显式传入的 `dir` 相对路径从进程当前目录解析。

## 调用示例

```json
{}
```

（`templates` 不需要参数；`refresh: true` 强制更新 Git 缓存。）

```json
{
  "name": "my-app",
  "language": "app",
  "platforms": ["x86_64-pc-windows-msvc"],
  "ui": "web"
}
```

```json
{
  "dir": "D:/apps/projects/my-app",
  "platform": "x86_64-pc-windows-msvc",
  "stage": "D:/apps/stage",
  "verify": true
}
```

`build` 的返回里 `stage` 是宿主 `plugin bundle` 消费的 package 目录
（`<stage>/package`），`spk` 是未签名 `.spk`；本地私有发布把 `stage` 交给 store 的
`publish` 重新用私有密钥签名，官方/PR 发布由 CI 签名。

## 开发

```sh
cargo test
cargo build --manifest-path tools/cli/Cargo.toml
SVCD_PLUGIN_BIN=/path/to/plugin plugin-tools build --dir plugins/template --platform x86_64-pc-windows-msvc
```
