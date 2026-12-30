---
id: 05-payload-prebuild-json-prepare-payload-py-build-sh
title: 预编译 payload 流水线：prebuild.json + prepare_payload.py + build.sh 集成 + 平台收窄与随包合规文件
status: closed
labels: [ready-for-agent]
blocked_by: []
part_of: zword-req-0001/spec
---

# 预编译 payload 流水线：prebuild.json + prepare_payload.py + build.sh 集成 + 平台收窄与随包合规文件

**What to build:** 打包时一条命令就能把上游 v0.2.6 的 `zword-mcp` 按目标平台从七牛 `prebuild/zword/<version>/` 拉下来、校验 SHA-256、放进 payload，并随包带上上游 `LICENSE`、`THIRD-PARTY-NOTICES.txt` 与 `skills/zword` 的 5 份说明 md；平台声明只留上游确有预编译包的那 4 个。缺域名/缺文件时构建失败并提示先镜像，本地首次打包可用基址覆盖参数临时指回上游 GitHub release。

范围要点（细节以 `zword-req-0001/spec` 的「平台与打包」为准）：
- `.plugin.json` 的 `platforms` 收窄为 `x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`、`aarch64-apple-darwin`。
- 根 `prebuild.json` 记录引擎版本/tag/上游 source，以及每个平台三元组的归档文件名、大小、SHA-256、需要取出的成员。
- `scripts/prepare_payload.py`（Python 3.8+，只用标准库）：按平台下载 → 校验 SHA-256 → 按 basename 取成员 → 把 `zword-mcp`（Windows 为 `zword-mcp.exe`）放进 `package/payload/bin/` → 写随包的 prebuild 信息记录（版本/平台/归档/摘要）；下载缓存在 `.cache/prebuild/`，重复构建不重下；基址默认七牛 `prebuild/zword/<version>/`、域名取自环境变量（仓库不写死），可用基址覆盖参数或环境变量临时指向上游 GitHub release。
- `build.sh` 在构建完自身 Rust bin 之后调用 `prepare_payload.py`；既有的 Vite 前端构建与 Rust 构建步骤保持不动。
- 引擎二进制落在 `package/payload/bin/`（`.gitignore` 已忽略），不入版本库；不内置 `zword` CLI、不内置 `zword-gui`。

**Blocked by:** None (can start immediately)

**Status:** ready-for-agent

- [ ] `.plugin.json` 的 `platforms` 恰为 4 个平台
- [ ] `prebuild.json` 覆盖 4 个平台三元组，含文件名/大小/SHA-256/成员
- [ ] `prepare_payload.py` 单测覆盖：清单选择、SHA-256 校验失败即失败退出、按 basename 取成员（大小写与嵌套目录）、缓存命中不重下
- [ ] 基址覆盖参数或环境变量能临时指向另一来源；未给域名时失败信息包含"先镜像"的可操作提示
- [ ] `build.sh` 走完 Vite 构建 + Rust 构建 + payload 准备，`package/payload/bin/` 下有引擎可执行文件，`package/` 里无源码与构建产物
- [ ] 包内带 `LICENSE`、`THIRD-PARTY-NOTICES.txt`、`skills/zword` 的 5 份说明 md 与 prebuild 信息记录
- [ ] 引擎二进制未进版本库（`git status` 干净）
- [ ] 脚手架只用 Python 3.8+ 标准库，无第三方依赖

## Comments

### comment 1
<!-- deck:at_ms=1798651127873 -->

verified

### comment 2
<!-- deck:at_ms=1798651127873 -->

workbench verification: build_ok=true, tests_ok=true; 预编译 payload 流水线完成：.plugin.json platforms 收窄为 4 个上游有预编译包的平台；根 prebuild.json 记录 zword 0.2.6 / v0.2.6 / 上游 source，以及 4 个平台三元组的归档文件名、字节大小、SHA-256（均由 GitHub release 实测核对）与待取成员，另有 7 个随包合规文件映射（LICENSE、THIRD-PARTY-NOTICES.txt、skills/zword 的 5 份 md）。新增 scripts/prepare_payload.py（Python 3.8+ 仅标准库）：按平台下载→校验 SHA-256/大小→按 basename 取成员（忽略大小写与嵌套）→落 package/payload/bin/zword-mcp(.exe) 与 package/payload/third-party/zword/→写 package/payload/prebuild.json（版本/平台/归档/摘要/文件清单）；缓存 .cache/prebuild/ 命中不重下（命中时不需要任何下载源）；基址优先级 --base-url > ZWORD_PREBUILD_BASE > ZWORD_PREBUILD_DOMAIN+prebuild/zword/<version>/，仓库不写死域名，缺域名/缺文件/坏基址都失败并给出「先镜像」可操作提示。build.sh 在 Vite 构建与 Rust 构建之后调用它（前两步零改动）。验证：python scripts/test_prepare_payload.py 15/15 通过（清单选择、SHA-256 失败即退出且不落包、basename 大小写与嵌套、缓存命中不重下、域名/基址优先级、缺域名与缺文件的提示、仓库 prebuild.json 与 .plugin.json 平台一致性、失败后不留旧 payload）；本机实测 sh build.sh zword 0.1.0 x86_64-pc-windows-msvc 退出码 0（Vite + cargo + payload 三步），package/payload/bin/zword-mcp.exe --version 报 zword-mcp 0.2.6，package/ 无源码与构建产物，引擎与随包产物全在 .gitignore 内，git status 干净。已按 code-review 双轴修复（sha256 提示带 tag、坏基址不再抛 traceback、先清旧 payload 再下载、缓存命中不再重复哈希、消息去重、清单字段校验）；唯一保留的取舍是缓存命中时不强制要求配置下载源。

