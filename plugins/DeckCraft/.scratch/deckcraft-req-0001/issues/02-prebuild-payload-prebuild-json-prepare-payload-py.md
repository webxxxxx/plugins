---
id: 02-prebuild-payload-prebuild-json-prepare-payload-py
title: prebuild 摘要钉死与 payload 准备脚本（prebuild.json + prepare_payload.py + 离线单测）
status: closed
labels: [ready-for-agent]
blocked_by: [1]
part_of: deckcraft-req-0001/spec
---

# prebuild 摘要钉死与 payload 准备脚本（prebuild.json + prepare_payload.py + 离线单测）

## 范围

把上游 v0.21.0 的四份资产「钉摘要 + 可校验下载 + 摊平落位」这条链做出来，这是自带 UI 入口与 CLI 落位的上游依赖，也是后续构建与七牛镜像的唯一输入。

1. **仓库根 `prebuild.json`**（顶层形状照 WordCraft 先例：`version` / `release_base` / `sums_asset` / `sums_sha256` / `cli[]`（每项 `name` / `platforms` / `sha256` / `size`）/ `web{name,sha256,size}`）：
   - `version` = `v0.21.0`；`sums_asset` = `SHA256SUMS.txt`；`sums_sha256` = `6e0088a2005db2dd2f00e949de6aa89651b433e1a4901b32e6e00ac934fe9788`。
   - `cli[]` 三项：`deckcraft-0.21.0-windows-x64-portable.zip`（`sha256 9944088af847e7a94fba365bc5665849037db074f34556d161e3612ceb1a1661`，platforms `["x86_64-pc-windows-msvc"]`）、`deckcraft-0.21.0-linux-x86_64.tar.gz`（`d2a1687892d614aa22e727b9b90d459ce563fc2709c7a3f47462cf70e164a65e`，platforms `["x86_64-unknown-linux-gnu"]`）、`deckcraft-cli-0.21.0-macos-universal.zip`（`a757ee8e2c6abbe29ceff53d4b2945511dd8a2bb27c3772d4602fab63fb082a3`，platforms 同时列 `["x86_64-apple-darwin","aarch64-apple-darwin"]`）。
   - `web` = `deckcraft-web-0.21.0.zip`（`sha256 d23f0dc62b087b09fbed2c8cecd2428117efda5f81abfc7efac32fb8e168ef62`）。
   - 所有 `size` 字段**先缺省**，由 `--pin` 实测回写（release 页只给 MB 四舍五入值，不得拿 MB 当字节数）；`release_base` 取上游 release 资产下载基址，实施期以 release 页实际链接核对（不臆造）。

2. **`scripts/prepare_payload.py`**（Python 3.8+，仅标准库；参数 `--root` / `--platform` / `--prebuild` / `--pin`，环境变量 `DECKCRAFT_PREBUILD_BASE` / `DECKCRAFT_SKIP_PREBUILD`）：
   - 下载源顺序：`.cache/prebuild/v0.21.0/<asset>` 命中即用 → `$DECKCRAFT_PREBUILD_BASE/prebuild/deckcraft/v0.21.0/<asset>` → 缺失时**显式**回退上游 GitHub release 并在日志打印回退（不让构建静默拿到错误版本）。域名只经环境变量 / 参数提供，不进仓库、不需要凭据。
   - 校验：`sha256` 与 `size` 都要校（`size` 缺席时至少校 sha256），任一不符即失败、**不落位、不出包**，并列出不符项。
   - 落位：`package/payload/web/` ← web zip **摊平到根**（剥掉 zip 顶层目录，使 `package/payload/web/index.html` 就在根上）；摊平时核对 `index.html` 的资源引用，遇到根绝对路径（`/x.js` 之类）改写成相对路径并记进构建日志；把实测到的 web zip 顶层目录名与资源引用核对结果写进验收记录。
   - `package/payload/bin/deckcraft-cli(.exe)` ← Windows 取 portable zip、Linux 取 tar.gz、macOS 取 CLI-only zip；**归档内 CLI 的确切成员名按归档枚举确定**（录目录后再取，不靠猜），成员名与平台映射写进验收记录。
   - 清空逻辑只涉上游资产目录，**不得删 `package/payload/bin/deckcraft(.exe)`**（插件自己的 Rust 后端二进制，由 `build.sh` 的 `cargo build` 产出）。
   - `--pin`：逐资产取上游 `SHA256SUMS.txt` 与实测 `size` 核对后回写 `prebuild.json`；核对不过就不写、不构建。
   - `DECKCRAFT_SKIP_PREBUILD=1`：跳过下载与落位上游资产，但仍写出最小静态提示页 `package/payload/web/index.html`（纯手写 HTML，写明「WebASM 站未包含，请构建 prebuild」；不引入 Svelte / CSS 框架 / 新依赖），保证 `ui.entry` 不 404。

3. **`scripts/tests/test_prepare_payload.py`**（`python -m unittest discover -s scripts/tests -p "test_*.py"`，不联网、不需凭据，用本地合成的 zip/tar 夹具）：覆盖成员提取（含深/浅两种成员路径）、摊平到根、根绝对引用改写、`sha256`/`size` 不符失败、缓存命中不联网、清空只限上游资产且保留插件后端二进制、`--pin` 的写/不写两条路径、`DECKCRAFT_SKIP_PREBUILD=1` 提示页。

## 明确不做

- 不 vendor 上游产物（`payload/web`、`payload/bin`、`.cache` 都被 ignore）。
- 不做七牛上传（本票只做「下载 + 落位 + 校验」；上传/镜像脚本是另一张票）。
- 不改 `build.sh`（构建顺序回归是另一张票）。
- 不写 `webxui/pages`，不引入新依赖。

## 验收标准

1. `python -m unittest discover -s scripts/tests -p "test_*.py"` 全绿（离线）。
2. 合成夹具跑完：`package/payload/web/index.html` 位于 `payload/web` 根（不在子目录），根绝对引用被改写成相对并出现在日志里。
3. sha256 或 size 不符时脚本非零退出、目标目录不出现未校验的字节；`--pin` 在摘要核对不过时不写 `prebuild.json`。
4. `DECKCRAFT_SKIP_PREBUILD=1` 下写出最小提示页，`ui.entry` 指向的 `index.html` 可打开。
5. 落位后 `package/payload/bin/deckcraft(.exe)`（若已存在）未被删除；清空动作只发生在 `package/payload/web` 与 `package/payload/bin/deckcraft-cli*` 这类上游资产上。
6. 验收记录含：`prebuild.json` 最终内容（含 `--pin` 回写的 size）、web zip 顶层目录名、CLI 成员路径、资源引用核对结论。

## 依赖

`1`（工程元数据与仓库卫生）：`.gitignore` 必须先忽略 `package/payload/web/` 与 `.cache/`，再落位大产物，避免误提交。

## 验证方式

Python 单测（离线夹具）+ 一次真实 `prepare_payload.py` 运行（需网络，下载四份资产并校摘要）；把日志与结果写进验收记录。
注：真实下载需网络与几百 MB 带宽；无网络环境只跑离线夹具与单测，真实下载留到构建阶段在 CI/本机执行，但 sha256/size 逻辑必须已被离线夹具覆盖。

## Comments

### comment 1
<!-- deck:at_ms=1798864571731 -->

完成并验证（commits 1194572 + 58a9b59）。改动：新增 prebuild.json（version v0.21.0 / release_base / sums_asset+sums_sha256 6e0088a2… / cli[] 三项 / web，四份资产 sha256 与 size 全部钉住）；新增 scripts/prepare_payload.py（--root/--platform/--prebuild/--pin；下载顺序 缓存命中→$DECKCRAFT_PREBUILD_BASE 七牛镜像→显式回退 release 并打日志；sha256+size 双校验，不符即失败不落位；web zip 摊平到 package/payload/web 根；CLI 按归档 basename 落位 payload/bin/deckcraft-cli(.exe)；清空只涉 payload/web 与 payload/bin/deckcraft-cli*，不碰 payload/bin/deckcraft(.exe)；DECKCRAFT_SKIP_PREBUILD=1 写纯手写最小提示页）；新增 scripts/tests/test_prepare_payload.py 21 条离线单测。验证：python -m unittest discover -s scripts/tests -p "test_*.py" → Ran 72 tests OK（其中 test_prepare_payload 21 passed，离线无网络无凭据）；真实运行 python scripts/prepare_payload.py --root . --platform x86_64-pc-windows-msvc：日志 "prebuild verified deckcraft-web-0.21.0.zip (26288979 bytes, sha256 d23f0dc62b08…)"、"prebuild verified deckcraft-0.21.0-windows-x64-portable.zip (137621570 bytes, sha256 9944088af847…)"、"prebuild flattened 12 web member(s) … to package/payload/web"、"prebuild placed package/payload/bin/deckcraft-cli.exe <- deckcraft-0.21.0-windows-x64-portable.zip:deckcraft-0.21.0-windows-x64-portable/deckcraft-cli.exe"；落位后 package/payload/web/index.html 就在根上（12 个成员），web zip 顶层目录名为 deckcraft-web-0.21.0/，index.html 的 4 个引用（./deckcraft-*.ico、./deckcraft-web-*.js、./snippets/eframe-d31a8450ea12dfc1/inline0.js、./deckcraft-web-*_bg.wasm）全为相对路径无需改写；CLI 成员路径按归档枚举确定（Windows：deckcraft-0.21.0-windows-x64-portable/deckcraft-cli.exe）。未验证风险（写进 docs/acceptance-0.1.0.md §6）：Linux tar.gz 与 macOS zip 在本机网络下未下完，其 size 取自 release 资产 Content-Length（精确字节）、sha256 与本地已下载的 SHA256SUMS.txt 逐条吻合，成员路径未真实枚举（脚本按 basename 匹配，有 zip/tar.gz 两种归档的离线夹具单测）；完整 --pin 一次跑完留给有带宽的机器。证据见 docs/acceptance-0.1.0.md §1。
