---
id: 05-prebuild-workflow-qiniu-prebuild-prebuild-mirror-5
title: 七牛 prebuild 镜像脚本与 workflow（qiniu_prebuild 副本 + prebuild_mirror 5 子命令 + 离线单测）
status: open
labels: [ready-for-agent]
blocked_by: [2]
part_of: deckcraft-req-0001/spec
---

# 七牛 prebuild 镜像脚本与 workflow（qiniu_prebuild 副本 + prebuild_mirror 5 子命令 + 离线单测）

## 范围

把上游 prebuild 产物的七牛镜像工具链与 CI 流程做出来（需求原文的「可以把 prebuild 包上传 qiniu 参考 `\skills\qiniu-prebuild`，打包时从 qiniu 下载」里的**上传与镜像侧**；下载侧在 `2`）。

参考 `skills/qiniu-prebuild`（在插件工作区**之外**的父仓库 `skills/qiniu-prebuild`，只读参考，不把内容写到工作区之外，也不复制 skill 的目录结构）：布局 `prebuild/<project>/<version>/<资产> + SHA256SUMS + manifest.json`；凭据只进环境变量 / CI secrets；**版本目录不可变**；工具只依赖 Python 3.8+ 标准库。

1. **`scripts/qiniu_prebuild.py`**：该 skill 通用工具在仓库内的**一个副本**，只依赖 Python 3.8+ 标准库；`--dry-run` 与 `--out-dir` 不需要凭据与 SDK、不联网。
2. **`scripts/prebuild_mirror.py`**（5 个子命令，形状照 WordCraft 先例，先例在工作区外的 `plugins/WordCraft`，只读参考）：
   - `manifest`：从项目根 `prebuild.json` 派生上传清单（skill 形状），打印并支持 `--out` 落盘；
   - `plan`：取回 + 校验 + dry-run，**无凭据、不联网**即可跑；
   - `local`：写出本地镜像布局到 `--out-dir`；
   - `upload`：**版本目录已存在就非零退出、一个对象都不写**（不可变）；上传后**逐对象回读**校 `size` + `sha256`，并核对 `manifest.json` / `SHA256SUMS` 的 `version` / `prefix` / `files` 集合与本地 manifest 完全一致；
   - `verify`：只回读校验。
3. 目标布局：`prebuild/deckcraft/v0.21.0/{<四个资产>, SHA256SUMS, manifest.json}`。
4. 凭据与域名边界：域名只经 `DECKCRAFT_PREBUILD_BASE` / `--domain`；密钥只经宿主 `secret` 组 `qiniu` 注入的环境变量或 CI secrets；**域名与密钥都不进仓库**。
5. **GitHub workflow**（`.github/workflows/`）：一个 dry-run 任务 + 一个上传任务；**没配 `QINIU_*` secrets 时上传任务明确跳过并打印缺哪个，不算失败**（dry-run 照跑）。
6. **单测**：`scripts/tests/test_prebuild_mirror.py`（与 qiniu_prebuild 本地落盘自检用例）——不联网、不需凭据，覆盖版本目录不可变（已存在即非零退出且零写入）、回读逐对象校验、`manifest` / `local` / `plan` 离线路径。

## 明确不做

- 不真上传到七牛（凭据是操作员侧依赖；凭据未就位时只跑离线子命令，不阻塞构建与 .spk 验收）。
- 不改 `prepare_payload.py`（下载与落位是 `2` 的验收对象）；不改 `build.sh`。
- 不把域名/密钥写进仓库或 .env；不引入第三方 SDK 依赖（仅标准库 + 显式凭据环境变量）。

## 验收标准

1. `python -m unittest discover -s scripts/tests -p "test_*.py"` 全绿（离线、不需凭据）。
2. `qiniu_prebuild.py --dry-run` 与 `--out-dir` 本地落盘自检可跑。
3. `prebuild_mirror.py manifest` 输出的清单与 `prebuild.json` 派生结果一致（`version` / `prefix` / `files` 集合、每项 `size` + `sha256`）。
4. `upload` 在版本目录已存在时非零退出且不写任何对象；上传后回读校验逻辑被单测覆盖。
5. workflow YAML 有效，缺 `QINIU_*` secrets 时上传任务跳过并打印缺失项（dry-run 任务仍执行）。

## 依赖

`2`（`prebuild.json` 与资产命名 / 清单位唯一输入；`prepare_payload.py` 的缓存布局与镜像布局要对齐）。

## 验证方式

Python 单测（离线夹具 + 本地目录桩）+ `manifest` / `local` / `plan` / `verify` 的离线实跑；workflow 用 `yamllint`/YAML 解析器核对语法与缺 secrets 分支。
