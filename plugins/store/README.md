# store — 插件商店后端

宿主托管的 **core 包**（`kind: "core"`）：商店页与控制台共用的检索、详情、更新日志与下载后端。它没有界面；界面在 [`store-ui`](../store-ui)（kind=plugin），两者通过宿主的 `svcd.call` 桥连接。

## 能力

| 能力 | 作用 |
|---|---|
| `search` | `kind=plugin` 分页/搜索插件目录（可按 category 筛选）；`kind=release` + `name=svcd` 取发布清单（仅联网模式）；`kind=core` 取宿主托管的 core 包目录；`remote=true` 显式读远程目录（同步页多选用） |
| `detail` | 抓取插件 `detailUrl` 的 Markdown 并缓存；本地模式读本地详情文件 |
| `changelog` | 按插件 id / `kind=core` 读更新日志；联网模式在 GitHub/Gitee/Qiniu 间回落，本地模式读本地文件 |
| `refresh` | 立即刷新目录：联网模式拉远程并写缓存，本地模式重新读取本地 catalog |
| `download` | 把包或发布资产下载到 host temp；插件包返回下载 job。本地模式只复制本地 catalog 根下的文件 |
| `download_status` / `download_cancel` | 查询/取消插件包下载 job |
| `publish_plan` | 解析发布目标（本地 / GitHub / Gitee、官方/非官方、仓库/分支）与已有/下一版本；默认 patch+1，支持手动更高版本，拒绝显式降级 |
| `publish` | 本地私有发布：调用宿主 `plugin bundle --key` 签名 stage、写本地包与 catalog、详情、changelog；远程发布：官方直接提交工程源码，非官方 fork + PR；不覆盖同版本 |
| `sync` | 把远程目录选中的插件包（按包身份）同步到本地 catalog 目录：下载 `packages/<id>-<version>-<platform>.spk`、更新 `index.json`，并尽力补齐 `details/` 与 `changelog/`；只接受包身份，不接受远程 URL |

## 目录模式（online / local）

配置文件 `config/config.json`（也可在控制台配置页修改）：

```json
{
  "mode": "local",
  "catalog_path": "D:/catalogs/local"
}
```

- `mode`: `online`（默认）沿用原有的 `Qiniu → Gitee → GitHub` 目录链和本地缓存；`local` 只读
  `catalog_path`，不会访问七牛/Gitee/GitHub，也不会回落远程源。
- `catalog_path`: 可指向目录（其中包含 `index.json`）或直接指向 `index.json`；
  留空默认到 `<svcd data>/catalog`（首次本地发布会创建），相对路径从 svcd data 目录解析。
  `index.json` 必须能被解析，其中的包地址必须是 catalog 根下的相对 `.spk` 路径
  （不接受 `http(s)://`、绝对路径、`..` 或反斜杠）。
- 本地模式的 `search` / `detail` / `changelog` / `refresh` / `download` /
  `download_status` / `download_cancel` 全程不发出远程请求；`release` 查询/下载会返回
  明确错误。
- 本地 catalog 布局（也是本地发布写出的布局）：

```text
<root>/
  index.json                  catalog（schema:1，packages[]）
  packages/<id>-<version>-<platform>[-<device>].spk
  details/<id>.md             详情（也兼容 plugins/<id>/README.md）
  changelog/<id>.json         更新日志（也兼容 plugins/<id>/changelog.json）
  changelog/svcd.json         kind=core 的更新日志
```

图标/包地址等相对路径按 catalog 根目录解析；越界、缺文件或坏 JSON 返回明确错误，不留下
临时下载文件。`detail` 在本地模式优先读 `details/<id>.md`，其次 `plugins/<id>/README.md`；
`changelog` 优先读 `changelog/<id>.json`，其次 `plugins/<id>/changelog.json`。

## 发布（私有签名仅用于本地/私有发布）

发布目标由配置或 `publish_plan` / `publish` 的 `target` 提供：

```json
{"kind": "local", "path": "D:/catalogs/local"}
{"kind": "github", "repo": "webxxxxx/plugins", "branch": "main", "official": true}
{"kind": "gitee", "repo": "webxxxxx/plugins", "branch": "main", "official": false}
```

- `publish_target`: 默认目标（`local` / `github` / `gitee`）。
- `publish_local_dir`: 本地发布 catalog 根目录；留空默认到 `<svcd data>/catalog`，相对路径从 svcd data 目录解析。
- `publish_github_repo` / `publish_gitee_repo`: 默认/目标仓库 `owner/repo`；留空分别从
  `github_base` / `gitee_base` 推出官方仓库。`official=true` 直接向目标仓库提交；
  `official=false` 对目标仓库（可以是官方仓）fork 后向它提交 PR。
- `publish_branch`: 官方远程直接提交的分支；非官方发布以它为 PR base，把提交推到 fork 的
  `publish/<app>-v<version>` 分支。
- `signing_key_path`: 私有本地发布用的 Ed25519 私钥文件路径（只保存路径，不保存 PEM 内容）；
  不能位于 stage/包目录或本地 catalog 目录内，不写入日志、catalog 或错误响应。
- `signing_key_id`: 可选，传给宿主 `plugin bundle --key-id`。
- `host_plugin_bin`: 可选覆盖；留空自动从宿主安装目录、`SVCD_PLUGIN_DIR`、宿主配置的 `install_dir` 查找 `plugin` 别名，回退 `SVCD_PLUGIN_BIN` 与 PATH。
- `SVCD_GIT_BIN`: 可选环境变量覆盖发布用的 git 可执行文件；未设置时先查 PATH，再查 Windows 常见 Git 安装目录。
- `gitee_token`: 非官方 Gitee 发布创建 fork/PR 的 API token；也可用 `GITEE_TOKEN` 环境变量。

版本规则：读取目标已有应用版本；默认自动 `patch+1`（如 `0.1.0 → 0.1.1`），显式更高版本
允许；等于或低于已有版本（不能覆盖已完成版本）会被拒绝。本地 catalog 每个应用只展示最新
版本，旧 `.spk` 文件留在 `packages/` 供追溯。远程发布只提交应用工程源码和版本，不手写
CI 生成的 `docs/index.json`、`docs/core.json` 或签名 `.spk`，官方仓/PR 由 CI 签名。

本地私有发布调用宿主 `plugin bundle --key` 重新签名 stage（不复制 tar/签名实现），再调用
`plugin verify --json` 校验产物；签名后更新 `index.json`、`details/<id>.md`、
`changelog/<id>.json`。失败时清理临时文件，不留下半发布 catalog。

官方远程发布：用本机 git 凭据直接提交并推送到目标分支。非官方发布：GitHub 用 `gh` 登录
创建 fork 并 `gh pr create`；Gitee 用 `gitee_token` 调 API 创建 fork/PR，git 推送仍走本机
凭据。工具/凭据缺失或推送失败会返回明确错误与已产生的可继续操作信息，绝不静默改成直接推
官方仓，也不 force push。

配置校验（`--check-config`）会检查未知键、类型、`mode`/`catalog_path` 形态与内容、
本地模板/目录路径、发布仓库/分支、签名密钥路径存在且不在本地发布目录内，
以及 `host_plugin_bin` 显式路径。

## 开发

```sh
cargo test
sh build.sh store "$(python -c 'import json;print(json.load(open("package/manifest.json"))["version"])')" x86_64-pc-windows-msvc
```

## 与旧 `plugin-store` 的关系

`store` 是 `plugin-store` 的后端半边，版本线从 `0.2.0` 重新开始；界面半边是 [`store-ui`](../store-ui)。旧的 `plugin-store` 不再作为单独发布的 UI 包维护，两个仓库同时发版。

## 开发

```sh
cargo test
sh build.sh store "$(python -c 'import json;print(json.load(open("package/manifest.json"))["version"])')" x86_64-pc-windows-msvc
```

打包根是 `package/`；`payload/web` 不属于本包，界面资源在 `store-ui`。
