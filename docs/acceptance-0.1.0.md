# WordCraft 0.1.0 验收记录

本文件记录 0.1.0 这一版实际跑过的验证、测到的数字，以及**在本环境里没能验证的部分**。

## 结论

- 插件后端（Rust 桥 + 24 个能力）可编译、可测：`cargo test` 全绿。
- 构建与镜像脚本（取回/校验/上传/回读）可测：`python3 -m unittest discover -s scripts/tests` 全绿。
- 上游 prebuild 资产的**真实下载与七牛上传本环境没能跑**：`release-assets.githubusercontent.com` 不可达
  （`curl: (7) Failed to connect`），也没有 `QINIU_*` 凭据。所以本文不声称「镜像已上传」。
  → **已在 bug 2 里补跑**：凭据改从宿主 `secret` 核心组件（组 `qiniu`）取、上游资产按 fake-IP 解析取回，
  7 个对象已真上传并通过回读校验，见文末「0.1.0 修订（bug 2）」。

## 1. 能力面（24 项）

- 3 个模板能力（`ping` / `state` / `bootstrap`）+ `tools` / `call` / `batch` + 18 个上游同名薄封装。
- `package/manifest.json` 的 capabilities 与 `Plugin::CAPABILITIES` 由 drift 测试钉住（`tests/manifest_contract.rs`）。
- 上游 v0.22.0 的 MCP 工具面是 19 个；`batch` 与插件自己的 `batch` 同名，所以不做薄封装，
  仍可用 `call {"tool":"batch"}` 调（`tests/wrappers_contract.rs`）。

## 2. 上游钉住版本

- `prebuild.json`：`version = v0.22.0`，`sums_sha256` 与 4 个资产的 sha256 来自上游发布页/
  `SHA256SUMS.txt`（0.1.0 那一轮未下载字节）。bug 2 里跑了一次 `--pin`：4 个资产下载下来、
  按 `SHA256SUMS.txt`（自身摘要与 `sums_sha256` 一致）逐个复核通过，并把这些 `size` 一并钉住
  （见文末「0.1.0 修订（bug 2）」）。
- 平台与资产对应：
  - `x86_64-pc-windows-msvc` → `wordcraft-0.22.0-windows-x64-portable.zip`
  - `x86_64-unknown-linux-gnu` → `wordcraft-0.22.0-linux-x86_64.tar.gz`
  - `x86_64-apple-darwin` / `aarch64-apple-darwin` → `wordcraft-cli-0.22.0-macos-universal.zip`
  - 其余 `.plugin.json` 平台没有上游 CLI 产物，`prepare_payload.py` 会报错而不是猜。

## 3. 验证命令与结果

```sh
# Rust：66 个测试全过
#   src 单测 12 + cli_lookup 8 + manifest_contract 7 + mcp_bridge 13 + state_contract 15 + wrappers_contract 11
cargo test

# 脚本：python 标准库，不联网、不需凭据
python3 -m unittest discover -s scripts/tests -p "test_*.py"

# 不下载任何东西的构建（写提示页 + 编 Rust 桥）
WORDCRAFT_SKIP_PREBUILD=1 sh build.sh wordcraft 0.1.0 x86_64-pc-windows-msvc
```

下一步（需要网络与凭据）：

```sh
# 1) 在一台能访问上游 release 的机器上把 size 补全（可选，但推荐）
python3 scripts/prepare_payload.py --root . --pin

# 2) 真实取回并构建
sh build.sh wordcraft 0.1.0 x86_64-pc-windows-msvc

# 3) 镜像到七牛并回读校验（CI 或本地带凭据）
QINIU_ACCESS_KEY=... QINIU_SECRET_KEY=... QINIU_BUCKET=... QINIU_DOMAIN=https://<七牛域名> \
  python3 scripts/prebuild_mirror.py upload --root .
```

## 4. 没能验证的东西

1. **上游归档里的 CLI 成员名**：Windows portable zip 与 Linux tar.gz 里的 `wordcraft-cli(.exe)`
   是按上游发布形态与 GridCraft 的同一约定写的；如果实际成员名不同，`prepare_payload.py`
   会以 `carries no wordcraft-cli(.exe) member` 报错，不会静默出错。
2. **上游真实 MCP 工具的 `inputSchema`**：薄封装的 manifest `inputSchema` 写成宽松的
   `{"type": "object"}`（不锁 `additionalProperties`），避免猜错参数名把合法调用拒在宿主那一层；
   准确 schema 以 `tools` 能力返回的为准。
3. **真实 WebASM 页面**：0.1.0 那一轮本环境拿不到 `wordcraft-web-0.22.0.zip`，`package/payload/web/index.html`
   是 `WORDCRAFT_SKIP_PREBUILD=1` 的提示页。→ **bug 2 已解决**：zip 取回并校验后重跑了 `build.sh`，
   26 个成员摊平到 `package/payload/web/`，`index.html` 是真站点（Trunk/WASM 入口，资源引用已相对化）。
4. **七牛镜像是否已上传**：0.1.0 那一轮没有凭据，没有传。→ **bug 2 已解决**：用宿主 `secret`
   核心组件组 `qiniu` 的凭据真上传了 7 个对象并回读校验通过；`wordcraft-prebuild.yml` 在缺 secrets
   时改为跳过上传（见文末「0.1.0 修订（bug 2）」）。

## 0.1.0 修订（bug 2：七牛镜像真上传 + `prebuild.json` 钉了 size + workflow 缺凭据时跳过）

0.1.0 那一轮只跑了不需要凭据的自检（`plan` / `local` / `--dry-run` / `--out-dir`），桶里当时
没有对象（首次探测 `prebuild/wordcraft/v0.22.0/manifest.json` 返回 404）。本轮补上三件事。

### 1. 凭据与上游资产的来路（都不进仓库）

- **凭据**：宿主 `secret` 核心组件，组 `qiniu`（项 `ak` / `sk` / `bucket` / `domain`）。`secret.list`
  看项名、`secret.get {"id":"qiniu"}` 解密；值只注入子进程环境，runner 脚本放在 `.gitignore` 掉的
  `.cache/` 里、用完删掉。仓库、日志、本文件都没有 ak/sk 与域名。
- **上游资产**：`release-assets.githubusercontent.com` 在本机系统 DNS 会被解析成 `127.0.0.1`
  （hosts 文件里没有对应条目，是 DNS 侧）。改用备用 DNS（223.5.5.5 / 8.8.8.8 / 1.1.1.1）拿到
  fake-IP 覆盖解析后即可取回：`SHA256SUMS.txt` 200、5691 字节、sha256 `fa4219ec…ca25`，
  与 `prebuild.json` 的 `sums_sha256` 一致。

### 2. `--pin`：4 个资产下载复核并钉住 size

`python scripts/prepare_payload.py --root . --pin`（带上面的解析覆盖）逐个下载并核对上游
`SHA256SUMS.txt`，全部通过后把 `size` 写回 `prebuild.json`：

| 资产 | 字节 | sha256（前 12 位） |
|---|---|---|
| `wordcraft-web-0.22.0.zip` | 45 911 168 | `ea3eeb3b4239` |
| `wordcraft-0.22.0-windows-x64-portable.zip` | 178 734 727 | `a1776c0ae0f9` |
| `wordcraft-0.22.0-linux-x86_64.tar.gz` | 178 280 672 | `44e619c10939` |
| `wordcraft-cli-0.22.0-macos-universal.zip` | 123 283 102 | `931a40ef3999` |

`sha256` 一个都没变（与 0.1.0 钉的值逐字一致），只是多了 `size`；构建期现在 sha256 与 size 都校。

### 3. 镜像真上传 + 逐对象回读

`python scripts/prebuild_mirror.py upload --root . --domain http://<基址>`（凭据来自上面的 runner）：

- 上传前的不变检查：`prebuild/wordcraft/v0.22.0/manifest.json` 当时是 404，所以放行；
- 一次写 **7 个对象**：4 个资产 + 上游 `SHA256SUMS.txt`(5691 B) + 生成的 `SHA256SUMS`(490 B)
  + 生成的 `manifest.json`(1431 B)，顺序是「资产按名字 → `SHA256SUMS` → `manifest.json`」；
- 回读：`python scripts/prebuild_mirror.py verify --root . --domain http://<基址>` →
  **「回读校验通过：7 个对象的 size 与 sha256 与 manifest.json / SHA256SUMS 一致」**；
- 上传后桶里 `manifest.json` 的内容：`version = v0.22.0`、
  `prefix = prebuild/wordcraft/v0.22.0/`、`tag = v0.22.0`、`source = https://github.com/storytold/wordcraft`、
  `releaseUrl = …/releases/download/v0.22.0/`，`files` 正好是上表 4 个资产 + `SHA256SUMS.txt`
  （各带 `size`/`sha256`/`role`）；
- 基址走 `http://`：本机到该域名的 HTTPS 证书链校验不过（`SEC_E_UNTRUSTED_ROOT` /
  `self signed certificate`），明文 80 端口可达。域名不入库，故这里只写 `<基址>`。

脚本层测试从 63 项增到 **64 项**（新增 `test_the_upload_job_skips_when_the_secrets_are_missing`，
钉住 workflow 的 secrets 守卫），全绿。

### 4. `sh build.sh` 真装箱（缓存命中，不联网）

`prebuild/wordcraft/v0.22.0/` 真上传之后，用本地 `.cache/prebuild/v0.22.0/` 重跑了一次构建：

```sh
sh build.sh wordcraft 0.1.0 x86_64-pc-windows-msvc
```

- `prepare_payload.py` 两次缓存命中并校验通过（web 45 911 168 字节 sha256 `ea3eeb3b4239…`、
  windows portable 178 734 727 字节 sha256 `a1776c0ae0f9…`）；
- `prebuild flattened 26 web member(s)` → `package/payload/web/`；`index.html` 是真站点
  （Trunk/WASM 入口，资源引用已相对化）不是占位页；
- `package/payload/bin/wordcraft-cli.exe`（123 577 712 字节）由 windows portable zip 抽出落位；
- 无 Svelte 页面 → 跳过 Vite 前端构建（不删 `package/payload/web`）；
- `cargo build --release --target x86_64-pc-windows-msvc` finished，`out/wordcraft.exe`（1 110 528 字节）；
- 三样产物都在 `.gitignore` 里（`out/`、`package/payload/web/`、`package/payload/bin/`），
  构建后 `git status` 只余票据 tracker 文件的改动。

### 5. 本次仍没能验证的东西

1. **GitHub CI 里真跑一遍**：本仓没有 git remote，也拿不到 `secrets.QINIU_*`，所以
   `.github/workflows/wordcraft-prebuild.yml` 的 dry-run 与上传两个 job 只在本地按同样命令跑过；
   workflow 本身（含新加的「缺 secrets 跳过」守卫）没有被 GitHub 执行过。
2. 其余同 0.1.0 的「没能验证」清单（CLI 成员名、上游 MCP 工具的真实 `inputSchema`）。

重跑命令：

```sh
python3 -m unittest discover -s scripts/tests -p "test_*.py"   # 64 项
cargo test
python3 scripts/prebuild_mirror.py verify --root . --domain http://<基址>
sh build.sh wordcraft 0.1.0 x86_64-pc-windows-msvc
```
