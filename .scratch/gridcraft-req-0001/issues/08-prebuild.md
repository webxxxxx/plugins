---
id: 08-prebuild
title: 七牛 prebuild 上传与镜像发布流程
status: closed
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

## Comments

### comment 1
<!-- deck:at_ms=1798733241729 -->

verified

### comment 2
<!-- deck:at_ms=1798733241729 -->

workbench verification: build_ok=true, tests_ok=true; 《七牛 prebuild 上传与镜像发布流程》—— scripts/qiniu_prebuild.py 从 <plugins>/skills/qiniu-prebuild/scripts/ 逐字节复制（sha256 比对一致；只改复制过来的测试里 SCRIPT 路径为上一级），--dry-run 只打印计划、--out-dir 只本地落盘，两者都不要凭据/SDK，真上传才 import qiniu。新增 scripts/prebuild_mirror.py：上传清单从 prebuild.json 推出（prefix=prebuild/gridcraft、version=v0.20.0、files=web zip + 3 个 CLI 资产 + SHA256SUMS.txt，逐项带钉死的 sha256/size 与 platforms 元数据，extras 带 tag/source/releaseUrl），所以上传清单与 prebuild.json 同源；资产先用 prepare_payload.obtain_asset 取回（镜像优先→release 回退，实际发布时不要设 GRIDCRAFT_PREBUILD_BASE）并逐个核对 sha256/size；模式 manifest / plan(--dry-run) / local(--out-dir) / upload / verify。不可变版本目录：upload 先 GET <domain>/prebuild/gridcraft/v0.20.0/manifest.json，存在就非零退出并打印“版本目录 prebuild/gridcraft/v0.20.0/ 已存在：镜像版本目录不可变，拒绝覆盖”，一个对象都不写、已有对象不动；域名/凭据只从 --domain / QINIU_DOMAIN / QINIU_ACCESS_KEY / QINIU_SECRET_KEY / QINIU_BUCKET 来，没给域名时报告诉为何要（靠它判断版本是否存在+回读）。上传后回读校验：逐个下载 manifest.json、SHA256SUMS 与每个资产，比 size/sha256 与 manifest.json、SHA256SUMS 及 prebuild.json 三方是否一致（任何漂移/缺对象都非零退出并点名文件）；verify 可单独跑。新增 .github/workflows/gridcraft-prebuild.yml：dry-run 作业（无凭据：plan + 裸工具显式 --dry-run + local 落盘自检）与 mirror 作业（needs: dry-run，QINIU_* 只从 ${{ secrets.* }} 取，装 qiniu==7.18.0，跑 upload 带回读）；YAML 用 PyYAML 解析验证过。README 加「prebuild 产物与七牛镜像」段（镜像布局、本地自检命令、QINIU_* 变量表、不可变规则、CI 触发与 secrets、构建期如何消费镜像）。测试：python -m unittest discover -s scripts/tests → 41 passed（新增 test_prebuild_mirror.py 16 + 复制的 test_qiniu_prebuild.py 8 + 原 prepare_payload 17）；其中 16 条覆盖：manifest 由 prebuild.json 推导（名称/sha256/size/platforms/元数据）、plan 无需凭据并列出全部 key、资产被篡改时 plan 拒绝、local 落盘布局与 SHA256SUMS/manifest.json 一致、版本目录已存在时 upload 拒绝且一个对象都不传（假 SDK 日志为空、已有对象未变）、未设域名时 upload 明确报缺 QINIU_DOMAIN、假 qiniu SDK 把桶镜像到本地目录后的完整上传+回读 6 个对象（顺序=资产按名排序→SHA256SUMS→manifest.json）再传一次被不可变规则拦住、verify 抓篡改资产 / manifest 与 prebuild.json 漂移 / SHA256SUMS 与 manifest 漂移 / 缺对象、verify 对本地镜像布局、以及仓库卫生三条（全仓库（除 .cache/target/dist/out/package/.scratch）无任何七牛域名或密钥字面量；workflow 含 dry-run 与上传两个作业且凭据只来自 ${{ secrets.* }}、含 --dry-run 与 scripts/prebuild_mirror.py；qiniu_prebuild.py 在库里且有 --dry-run/--out-dir）。真资产烟测：plan（5 个资产 cache hit + verified，7 个对象 dry run）；local --out-dir .cache/mirror-local 落盘 7 个对象；verify --domain file:///.../.cache/mirror-local → “回读校验通过：7 个对象”；对已有版本目录跑 upload → 非零退出 + 不可变报错。回归：cargo test 115 passed；sh build.sh ok；template.build → .spk 16 文件，template.verify ok:true warnings:[]。未做的：真实七牛上传（本环境无 QINIU_* 凭据），上传路径改用假 qiniu SDK 把桶写到本地目录再走 file:// 回读跑通闭环。

