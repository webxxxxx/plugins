# WordCraft 0.1.0 验收记录

本文件记录 0.1.0 这一版实际跑过的验证、测到的数字，以及**在本环境里没能验证的部分**。

## 结论

- 插件后端（Rust 桥 + 24 个能力）可编译、可测：`cargo test` 全绿。
- 构建与镜像脚本（取回/校验/上传/回读）可测：`python3 -m unittest discover -s scripts/tests` 全绿。
- 上游 prebuild 资产的**真实下载与七牛上传本环境没能跑**：`release-assets.githubusercontent.com` 不可达
  （`curl: (7) Failed to connect`），也没有 `QINIU_*` 凭据。所以本文不声称「镜像已上传」。

## 1. 能力面（24 项）

- 3 个模板能力（`ping` / `state` / `bootstrap`）+ `tools` / `call` / `batch` + 18 个上游同名薄封装。
- `package/manifest.json` 的 capabilities 与 `Plugin::CAPABILITIES` 由 drift 测试钉住（`tests/manifest_contract.rs`）。
- 上游 v0.22.0 的 MCP 工具面是 19 个；`batch` 与插件自己的 `batch` 同名，所以不做薄封装，
  仍可用 `call {"tool":"batch"}` 调（`tests/wrappers_contract.rs`）。

## 2. 上游钉住版本

- `prebuild.json`：`version = v0.22.0`，`sums_sha256` 与 4 个资产的 sha256 来自上游发布页/
  `SHA256SUMS.txt`（未下载字节）。`size` 未钉，所以只校 sha256。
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
3. **真实 WebASM 页面**：本环境拿不到 `wordcraft-web-0.22.0.zip`，`package/payload/web/index.html`
   目前是 `WORDCRAFT_SKIP_PREBUILD=1` 的提示页。
4. **七牛镜像是否已上传**：没有凭据，没有传；`.github/workflows/wordcraft-prebuild.yml`
   会在有 secrets 的仓库里跑 dry-run + 上传。
