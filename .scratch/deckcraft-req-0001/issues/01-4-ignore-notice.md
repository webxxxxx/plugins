---
id: 01-4-ignore-notice
title: 工程元数据与仓库卫生：4 平台收缩、ignore 补项、NOTICE、版本一致性
status: closed
labels: [ready-for-agent]
blocked_by: []
part_of: deckcraft-req-0001/spec
---

# 工程元数据与仓库卫生：4 平台收缩、ignore 补项、NOTICE、版本一致性

## 范围

落地标准 spk 工程元数据，把「4 个平台」与仓库卫生落到文件里，不涉及业务代码。

1. `.plugin.json`：`platforms` 从模板的 7 个收缩为已确认的 4 个三元组 —— `x86_64-pc-windows-msvc`、`x86_64-unknown-linux-gnu`、`x86_64-apple-darwin`、`aarch64-apple-darwin`；删除 `x86_64-unknown-linux-musl`、`aarch64-unknown-linux-musl`、`armv7-unknown-linux-musleabihf`（上游无 musl/arm 产物，留着会让构建器/CI 去试没有产物的平台）；`variants` 保持空数组。
2. `.gitignore`：在既有项（含 `package/payload/bin/`）基础上补 `package/payload/web/`、`.cache/`、`__pycache__/`（上游大产物与下载缓存、脚本单测字节码一律不入库）。
3. `package/NOTICE-deckcraft.md`：上游 `storytold/deckcraft` v0.21.0 的归属与许可说明（MIT OR Apache-2.0 双许可正文逐字取自上游 LICENSE 文件，不编造）、商标说明、来源 URL 与版本号。
4. 版本与元数据保持模板现值：`package/manifest.json` 与 `Cargo.toml` 都是 `0.1.0`；manifest 的 `protocol: 3`、`schema: 1`、`minSvcd: 0.2.13`、`exec = {"path": "payload/bin/deckcraft", "ready": "notify"}` 一律保留（**不照抄 WordCraft 的 `protocol: 1`**，那是倒退）。
5. 操作员确认 `no-schema`：manifest **不声明** `config` / `configSchema` / `configCheck`，也不声明 `modes`。

## 明确不做

- 不改 `src/`（`src/` 只放 Rust 后端，本票不碰代码）；不改 `build.sh` / `build.json`。
- 不建 `webxui/pages/*.svelte`、不做 Svelte 页面。
- 不声明 manifest 配置表单，不改 `.workbench`。

## 验收标准

1. 解析 `.plugin.json`：`platforms` 恰为上述 4 项，无任何 `musl` / `armv7` 条目。
2. `.gitignore` 含 `package/payload/web/`、`.cache/`、`__pycache__/`；`git check-ignore -v package/payload/web/index.html`、`.cache/prebuild/v0.21.0/x`、`scripts/tests/__pycache__/a.pyc` 都命中忽略。
3. `package/NOTICE-deckcraft.md` 存在，含 MIT 与 Apache-2.0 正文、上游项目名与版本、来源 URL、商标说明。
4. `package/manifest.json` 与 `Cargo.toml` 的版本号都是 `0.1.0`；manifest 不含 `config` / `configSchema` / `configCheck` / `modes` 键；`protocol`/`schema`/`minSvcd`/`exec` 与模板现值一致。

## 依赖

无（本票是其余实施票的前置：忽略规则与平台矩阵先落地）。

## 验证方式

文件内容断言（JSON 解析 + 关键字匹配）+ `git check-ignore -v` 三条命中；不需要构建、不需要网络。
证据写进验收记录（`git check-ignore` 输出、`.plugin.json` 的 platforms 列表）。

## Comments

### comment 1
<!-- deck:at_ms=1798861873232 -->

完成并验证（commit 30a092d）。改动：.plugin.json platforms 收缩为 4 项（aarch64-apple-darwin / x86_64-apple-darwin / x86_64-pc-windows-msvc / x86_64-unknown-linux-gnu；无 musl / armv7，variants 仍为空）；.gitignore 补 .cache/、__pycache__/、package/payload/web/；新增 package/NOTICE-deckcraft.md（上游 storytold/deckcraft v0.21.0 的 LICENSE-MIT 与 LICENSE-APACHE 正文逐字嵌入、上游 NOTICE 商标段原文、来源 URL 与版本号）。验证：python 断言脚本核对 platforms 恰为 4 项且无 musl/armv7、ignore 四项存在、NOTICE 含 MIT/Apache-2.0 正文与商标说明（12701 字符）；git check-ignore -v 命中 package/payload/web/index.html → .gitignore:13、.cache/prebuild/v0.21.0/x → .gitignore:10、scripts/tests/__pycache__/a.pyc → .gitignore:11、package/payload/bin/deckcraft.exe → .gitignore:12；manifest.json 与 Cargo.toml 均为 0.1.0，manifest 无 config/configSchema/configCheck/modes 键，protocol=3 / schema=1 / minSvcd=0.2.13 / exec={path:payload/bin/deckcraft,ready:notify} 保持模板现值。
