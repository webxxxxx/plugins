---
id: 08-prebuild
title: 七牛 prebuild 上传与镜像发布流程
status: claimed
labels: [ready-for-agent]
blocked_by: [1]
part_of: gridcraft-req-0001/spec
---

# 七牛 prebuild 上传与镜像发布流程

## Parent

GridCraft（`gridcraft-req-0001/spec`）。

## What to build

prebuild 包能上传到七牛并被构建下载：`scripts/qiniu_prebuild.py`（照 `skills/qiniu-prebuild` 规范）支持 `--dry-run` 只打印计划与 `--out-dir` 本地落盘自检；上传目标版本目录 `prebuild/gridcraft/v0.20.0/` **不可变**（已存在则拒绝覆盖并报错退出），上传后回读校验 size/sha256 与 `SHA256SUMS`/`manifest.json` 一致；仓库带 GitHub workflow（一个 dry-run 任务 + 一个上传任务）；域名与凭据不进仓库（只进 CI secrets/环境变量），README 说明怎么配。

## Acceptance criteria

- [ ] `qiniu_prebuild.py --dry-run` 与 `--out-dir` 可在本地跑通并落盘校验
- [ ] 版本目录已存在时拒绝覆盖并是以非零退出码报错
- [ ] 上传后回读校验 size/sha256 与 `SHA256SUMS`/`manifest.json` 一致
- [ ] workflow 含 dry-run 与上传两个任务，凭据仅从 secrets/环境变量读
- [ ] 仓库内无任何域名/密钥硬编码

## Blocked by

- #1 prebuild 资产管线与自带 UI 构建脚本（上传清单与 `prebuild.json` 同源）
