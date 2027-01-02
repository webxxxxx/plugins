# ADR-0205：通用 prebuild 上传七牛 CI 容器与可复用 workflow

- 状态：Accepted（2027-01-02）。票 #300。相关：skills/qiniu-prebuild、ADR-0164、DeckCraft/WordCraft prebuild workflows。

## 背景与事实

- 各插件的七牛 prebuild 上传重复实现：各自 workflow 安装 Python/SDK、准备资产、调用本项目的 `prebuild_mirror.py`，凭据从 GitHub secrets 注入。切换项目需要复制 workflow，且本机上传依赖宿主 `secret` 组与特定 shell 环境。
- `skills/qiniu-prebuild/scripts/qiniu_prebuild.py` 是通用工具，但它要求 generic manifest（prefix/version/files）；项目自己的 `prebuild.json` 可能是 pin 文件（DeckCraft 的 web/cli 分组），不能直接当 upload manifest。
- 容器环境已有 Docker；需要在 CI 中统一“下载/准备资产 → 推导 upload manifest → 校验 → 上传 → 回读验证”的入口，凭据绝不进镜像/仓库。

## 决策

1. 新增 `tools/docker/prebuild-upload.Dockerfile`：基于 `python:3.12-slim`，安装 ca-certificates/git/curl 与 `qiniu==7.18.0`，复制 `skills/qiniu-prebuild/scripts/qiniu_prebuild.py` 和 `skills/qiniu-prebuild/scripts/prebuild_upload.py`，入口固定为 `python3 prebuild_upload.py --mode githubci`。
2. 把入口放进 skill：`skills/qiniu-prebuild/scripts/prebuild_upload.py`。
   - 必填 `--mode local|githubci`。`local` 先使用已导出的完整 `QINIU_*`，否则通过 svcd operator HTTP（`/api/v1/call`、`secret.get`、默认组 `qiniu`）取凭据；本机 svcd 0.2.20 的 `secret.get` 直接返回带 `items` 的组对象，脚本同时兼容旧版 `result.content[0].text` 包 JSON 的形状。`githubci` 只读 runner 注入的环境变量，不访问本机 secret。
   - 参数：`--project`、`--cache-dir`、`--manifest`、`--manifest-command`、`--prepare-command`、`--upload-command`、`--qiniu-tool`、`--domain`、`--secret-url`、`--secret-group`、`--dry-run`、`--skip-verify`。
   - 先运行可选 `--prepare-command`（项目下载/生成本地资产）；
   - 清单来源优先级：显式 `--manifest` > `--manifest-command`（通过 `PREBUILD_UPLOAD_MANIFEST` 告知输出路径）> 项目 `scripts/prebuild_mirror.py`（调用项目自身的 `manifest` + `upload`/`plan`，保留其资产下载与回读逻辑）> generic `prebuild.json`（必须含 prefix/version/files）；
   - `--upload-command` 在项目根用 `bash -lc` 直接执行项目上传命令（镜像显式安装 bash，支持 PhotoCraft 的数组和 pipefail 语法），上传/回读由项目脚本负责；`--dry-run` 与该参数不能同用，避免把 dry-run 误变成真实上传。
   - generic 路径的 `qiniu_prebuild.py --dir` 是 `<cache-dir>/<version>/`，不是 cache 根；`--manifest-command` 写出的临时清单放在 cache 目录内并在用后删除。上传成功后从公网基址逐文件回读校验 manifest/SHA256SUMS/size/sha256；缺域名时不允许实际上传。
   - 不打印凭据；不把 secrets 写进镜像或参数。
3. 新增根 workflow `.github/workflows/prebuild-upload-image.yml` 构建并推送 `ghcr.io/<owner>/prebuild-upload:latest` 与 `:sha-<sha>`；新增可复用 `.github/workflows/prebuild-upload.yml`（`workflow_call` + `workflow_dispatch`），checkout 后在 runner 上执行 `prepare_command`，登录 GHCR 后以绑定挂载运行容器，Qiniu secrets 只通过 `-e` 环境传入。workflow 真实上传缺 secrets 时失败，dry-run 不需要 secrets。
4. 更新 `skills/qiniu-prebuild/SKILL.md`：补 §3.4 记录 `--mode local` / `--mode githubci` 的命令与清单优先级，补 §5.1 记录通用容器、可复用 workflow、GHCR 权限和 PhotoCraft 首个 caller。
5. 根仓库 `.github/workflows/photocraft-prebuild.yml` 改为复用通用 workflow：runner 用 `gh release download` 选资产，容器内运行 `plugins/photocraft/scripts/upload_prebuild.py`，显式传四项 Qiniu secrets。

## 取舍

- 项目 wrapper 自动路径依赖项目自己的 `prebuild_mirror.py` 接口，但能复用其对特殊资产格式的下载、校验与回读；generic 路径覆盖其它项目，二者不互相替代。
- 容器默认真上传时缺凭据/域名应失败而不是静默跳过；dry-run 不需要凭据。需要静默跳过时由调用方 workflow 自己判断。
- 镜像会包含 qiniu SDK 与 git/curl，体积大于纯脚本；换来的是一次构建、多项目复用。
- 不改其它项目既有 workflow 与 `scripts/qiniu_prebuild.py` 的默认行为；PhotoCraft 是唯一改成通用 caller 的现有 workflow。

## 验证方式

- 用临时 generic 项目跑 `--mode local --dry-run` 与 `--mode githubci --dry-run`（无凭据、无网络、qiniu SDK 不导入）；临时 manifest 清理。
- 用项目 wrapper 路径对 DeckCraft 跑 dry-run/资产检查，并真实上传、回读验证。
- `workflow_call` 输入/凭据传递通过 YAML 静态检查；不把任何 secret 写进日志。
- GitHub Actions 上镜像发布 workflow 与通用上传 workflow 的容器 dry-run 由实际运行验证。

## 实现事实（#300）

- 已实现：`tools/docker/prebuild-upload.Dockerfile`、`skills/qiniu-prebuild/scripts/prebuild_upload.py`、`.github/workflows/prebuild-upload.yml`、`.github/workflows/prebuild-upload-image.yml`；PhotoCraft caller 与 `skills/qiniu-prebuild/SKILL.md` 已同步。
- 已验证：`python -m py_compile skills/qiniu-prebuild/scripts/prebuild_upload.py` 通过；三个 workflow YAML 用 PyYAML `safe_load` 通过；新增 `test_prebuild_upload.py` 8 个离线测试通过；generic fixture 的 `--mode local --dry-run` 与 `--mode githubci --dry-run` 均通过（计划上传 `prebuild/fixture/v1.0.0/data.bin`、`SHA256SUMS`、`manifest.json` 共 3 个对象，未发送网络请求）；`--manifest-command` dry-run 通过且临时清单已清理；`--upload-command` 与 `--dry-run` 同用按设计非零失败。
- 真实宿主验证：通过 `/api/v1/call` 的 `secret.get`（组 `qiniu`）成功取到 `QINIU_ACCESS_KEY`/`QINIU_SECRET_KEY`/`QINIU_BUCKET`/`QINIU_DOMAIN`，只输出了变量名和域名存在性，未输出明文；`test_prebuild_upload.py` 覆盖真实顶层 `items` 形状与旧版 envelope 两种用例。
- 容器验证：本机 Docker CLI 存在，但 Docker Desktop/daemon 未运行（wsl context 的 `tcp://localhost:2375` 与 default npipe 均连不上），因此未在本机执行 `docker build`/`docker run`；改由 GitHub Actions 验证。main 上 `prebuild-upload-image` run 53274813221 成功构建并推送 `linux/amd64,linux/arm64` 镜像（`latest` 与 `sha-b6a1c28...`，约 2m15s）；通用 `prebuild-upload` workflow_dispatch run 53275066054 成功（约 13s），runner 上执行 prepare fixture、GHCR 登录、`docker run`，容器内 `--mode githubci --dry-run` 输出 `prebuild/fixture/v1.0.0` 的 3 个计划对象且 `nothing sent`。
- 真实 GitHub CI 上传尚未执行：本次真实七牛上传由 `--mode local` 完成；CI 侧已验证镜像构建、GHCR 拉取、容器入口、环境变量传递和 generic dry-run，未用 GitHubCI 模式向生产桶写入。PhotoCraft caller 也未在本次触发。
- 真实七牛上传：四平台资产（Linux 137773799、Windows 137621570、macOS 98293888、web 26288979 字节）与 `SHA256SUMS.txt` 先按 `prebuild.json` 校验 size/sha256 全部通过；随后用本 worktree 的新入口执行 `prebuild_upload.py --mode local --project plugins/DeckCraft`，由宿主 `qiniu` secret 组注入凭据，wrapper 上传 **7 个对象**到 `prebuild/deckcraft/v0.21.0/`，并以 `size` + `sha256` 回读校验全部通过。额外独立检查远端 `manifest.json` 的 prefix/version/5 个文件集合与本地派生清单一致，7 个唯一对象均返回 HTTP 200。
- 上传过程中发现并修复：svcd 0.2.20 的 `secret.get` 顶层直接返回组对象，`prebuild_upload.py` 原先只认 `result.content[0].text`；现已兼容两种形状并补测试。首次失败发生在取凭据阶段，未写入任何对象。
