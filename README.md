# GridCraft

标准 spk 工程（ADR-0075）。

- `package/manifest.json`：插件声明（能力/入口）
- `webxui/`：Vite + Svelte 5 前端工程根（`pages/*.svelte` 页面源、`components/*.svelte` 项目组件、`lib/`、`tests/`）；样式使用项目现有 CSS、`styles/` 令牌与内置组件样式
- `src/main.rs`：Rust 后端；标准工程 `src/` 只放后端
- `build.json` / `build.sh`：先执行 Vite 构建到 `package/payload/web`，再构建 Rust 后端；Node/pnpm 只用于构建/预览，运行时不依赖 Node

页面交互使用标准 Svelte 事件与宿主模块 SDK；业务持久化走项目后端 `state` 能力，临时 UI 状态用 Svelte runes + sessionStorage；不使用旧声明式动作协议、旧 UI 状态桥或 window 全局状态桥。

## prebuild 产物与七牛镜像

上游 GridCraft 的发布产物（四平台 CLI 与 WebASM 站）不进仓库：`prebuild.json` 把它们
的 name / sha256 / size 钉死，`scripts/prepare_payload.py` 在构建时取回、校验并落位
（缓存 `.cache/prebuild/v0.20.0/`），`build.sh` 在 cargo 之前调用它。

同一套文件由 `scripts/prebuild_mirror.py` 镜像到七牛桶的
`prebuild/gridcraft/v0.20.0/`：

```
prebuild/gridcraft/v0.20.0/<资产文件>
prebuild/gridcraft/v0.20.0/SHA256SUMS
prebuild/gridcraft/v0.20.0/manifest.json
```

### 本地自检（不需要凭据、不需要 qiniu SDK）

```sh
# 取回并校验 prebuild.json 钉住的文件，打印上传计划（dry-run）
python3 scripts/prebuild_mirror.py plan

# 把同一套镜像布局写到本地目录，再回读校验一遍
python3 scripts/prebuild_mirror.py local --out-dir .cache/mirror-local
python3 scripts/prebuild_mirror.py verify --domain file:///.../.cache/mirror-local
```

底层的通用上传工具是 `scripts/qiniu_prebuild.py`（照 `skills/qiniu-prebuild` 复制，
只用 Python 标准库）：`--manifest <derived> --dir <assets> --dry-run` 只打印计划，
`--out-dir DIR` 只落盘，真正上传才需要 `qiniu` SDK。

### 真正上传（凭据只从环境变量 / CI secrets 来）

| 环境变量 | 用途 |
|---|---|
| `QINIU_ACCESS_KEY` | 七牛 AccessKey |
| `QINIU_SECRET_KEY` | 七牛 SecretKey |
| `QINIU_BUCKET` | 存储桶名 |
| `QINIU_DOMAIN`（或 `--domain`） | 公网 CDN 基址，用于「版本目录是否已存在」的判断与上传后回读 |

```sh
export QINIU_ACCESS_KEY=... QINIU_SECRET_KEY=... QINIU_BUCKET=...
export QINIU_DOMAIN=https://<你的 CDN 域名>
python3 -m pip install 'qiniu==7.18.0'
python3 scripts/prebuild_mirror.py upload
```

规则：

- **版本目录不可变**：目标 `prebuild/gridcraft/<version>/manifest.json` 已存在就拒绝
  覆盖，非零退出、一个对象都不写；要换内容就发新版本。
- **上传后回读校验**：逐个下载回去，比对 size / sha256 与 `manifest.json`、
  `SHA256SUMS`、`prebuild.json` 是否一致。
- **域名与凭据不进仓库**：只能在环境变量或 GitHub secrets 里；仓库里不写任何七牛域名。

### CI

`.github/workflows/gridcraft-prebuild.yml`：

- `dry-run`：取回资产、校验摘要、打印计划、写一份本地镜像并检查（不需要凭据）
- `mirror`：从 secrets 取 `QINIU_*`，装 `qiniu==7.18.0`，`upload`（版本已存在会拒绝）

仓库 secrets 里配 `QINIU_ACCESS_KEY`、`QINIU_SECRET_KEY`、`QINIU_BUCKET`（可选
`QINIU_DOMAIN`），可手动触发 `workflow_dispatch` 或由 `prebuild.json` / 脚本变动触发。

构建期默认从七牛镜像下载（`GRIDCRAFT_PREBUILD_BASE` 指向镜像基址）；镜像缺失时显式
回退上游 GitHub release 并把回退打进日志。
