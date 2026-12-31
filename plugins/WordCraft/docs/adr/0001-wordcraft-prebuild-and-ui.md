# ADR 0001：WordCraft 的自带 UI 入口与 prebuild 取回

状态：已采纳（0.1.0）

## 背景

WordCraft 插件要做两件事：把上游 WebASM 站当 UI 入口，把上游 `wordcraft-cli mcp` 的工具面
交给 agent 调。这与同系列的 GridCraft 插件同一个形状，所以两个决定也直接沿用：

## 决定 1：WebASM 站摊平到 `package/payload/web/`，`ui.entry = index.html`

- manifest 写 `ui.type = web`、`ui.entry = index.html`。`ui.entry` 是**相对 `payload/web/` 的入口
  文件名**；写成 `payload/web/index.html` 会被宿主拼成 `payload/web/payload/web/index.html`。
- 上游 web zip 通常带一个顶层目录：摊平它，不把顶层目录带进 payload。
- `index.html` 里的根绝对资源引用（`src="/..."`、`href="/..."`）改写成相对引用，
  否则宿主注入的 `<base href>` 下所有静态资源 404。协议相对（`//...`）不动。
- **不跑 Svelte/Vite**：本项目是自带 UI（self-hosted UI），没有 `webxui/pages/*.svelte`，
  `build.sh` 在无页分支跳过前端构建，但**不删 `package/payload/web`**——那是取回步骤的产物。

## 决定 2：prebuild 资产从七牛镜像取回，摘要先钉 sha256

- `prebuild.json` 钉 name / sha256（可选 size）。**sha256 必需**，因为它就是上游`SHA256SUMS.txt`
  发布的摘要（该文件自身的摘要在 `sums_sha256`），所以没有下载也能先把摘要钉对；`size`
  不钉就只校 sha256，能联网的机器上跑一次 `--pin` 再把它补全。
- 取回顺序：缓存 → 七牛镜像（`WORDCRAFT_PREBUILD_BASE`）→ 显式打印回退到上游 GitHub release。
  回退必须写日志，不能静默拿到错误版本。
- 镜像上传用 `skills/qiniu-prebuild` 的通用工具（本仓 `scripts/qiniu_prebuild.py` 是副本），
  `scripts/prebuild_mirror.py` 从 `prebuild.json` 反推上传清单；版本目录不可变，已存在就拒绝覆盖。
- `WORDCRAFT_SKIP_PREBUILD=1` 时只写一份提示页到 `package/payload/web/index.html`，不下载任何东西，
  保 `ui.entry` 在开发构建里也能解析。

## 后果

- `.spk` 体积主要是上游产物，两者都不入版本库（`package/payload/web/` 与
  `package/payload/bin/` 都在 `.gitignore` 里）。
- 上游升级 = 改 `prebuild.json`（version + 各资产 sha256）→ 重跑 `--pin` 补 size → 镜像上传到新版本目录。
- 上游 MCP 工具面是动态的（`tools` 能力），所以薄封装只是便利；未知/新增工具都能用 `call` 调。
