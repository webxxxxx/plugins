---
id: 08-readme-changelog-0-1-0-glossary-adr
title: 文档与发布前一致性收尾（README / changelog 0.1.0 / GLOSSARY / ADR / 产物核对）
status: open
labels: [ready-for-agent]
blocked_by: [3, 5, 7]
part_of: deckcraft-req-0001/spec
---

# 文档与发布前一致性收尾（README / changelog 0.1.0 / GLOSSARY / ADR / 产物核对）

## 范围

收尾文档与全链路一致性核对，让前面的实现可被维护者复现。**只写文档与发布前核对，不做发布动作。**

1. **重写 `README.md`**（逐项覆盖 spec §6）：能力表（含「哪些工具无头不可用」的标注与替代路径）、配置键（`cli_path` / `read_roots` / `write_root` / `timeout_ms` / `extra_args` / `env` 及默认值）、文件边界分工（上游守边界 + 插件只解相对路径）、WebASM 入口与 `payload/web`（`ui.entry = index.html`、`type = web`、摊平原因）、构建与七牛镜像（`prepare_payload.py` / `prebuild_mirror.py` 子命令 / 环境变量 / 凭据边界）、许可与体积说明（NOTICE 与百 MB 级产物为何不 vendor）、测试命令（`cargo test`、`python -m unittest discover -s scripts/tests -p "test_*.py"`）、验收记录文件路径。
2. **`changelog.json`**：加 `0.1.0` 条目（能力面、WebASM ui 入口、prebuild 七牛镜像、4 平台），版本号与 manifest / `Cargo.toml` 的 `0.1.0` 一致（别与上游 `v0.21.0` 混）。
3. **仓库根 `GLOSSARY.md`**：统一术语（薄封装 / 桥能力 / 模板能力 / 读根 / 写根 / automation 根 / prebuild / 镜像版本目录 / blob 交回 / stateWarning 等），与实现用词一致。
4. **一条 ADR**：记录四个决定的来龙去脉 ——
   - 为什么 WebASM 站占 `package/payload/web` 根（宿主注入 `<base href="/plugin-ui/<id>/<token>/">`，放子目录会全部 404；`entry` 不带前缀、`type` 必须是 `web`）；
   - 自带 UI 模式下为什么跳过 Vite 构建但**不删** `payload/web`（模板 `build.sh` 现状会 `rm -rf` 删掉自带 UI）；
   - 为什么只做无头会话且把文件边界交给上游 automation 根（操作员确认 `headless-only` + `upstream-plus-resolve`；不给根 = 上游完全不限，所以必须显式传根）；
   - 为什么薄封装清单由 headless 实测裁定（操作员确认 `impl-volunteers`）。
5. **发布前一致性核对**（不发布）：`manifest` 的 `ui` 与 `capabilities`、`version`、`.plugin.json` 的 4 平台、`.gitignore` 忽略项、NOTICE 是否都在最终产物里；确认**发布产物即 `payload` + `manifest`，且不带任何 Svelte 页面产物**；发布动作走后续 flow 的发布阶段（`webxui.publish_workspace`），**本票不创建发布记录、不自行启动其他 flow、不调用发布工具**。

## 明确不做

- 不做发布、不写 `releases/`、不生成发布记录、不调用 `webxui.publish_workspace`。
- 不改代码与 manifest 语义（若核对发现漂移，回到对应实施票修，不在本票夹带代码改动）。
- 不引入新的文档框架或依赖。

## 验收标准

1. `README.md` 覆盖 spec §6 的每一项，且能力表与最终 manifest 逐项一致（含无头可用性标注）。
2. `changelog.json` 有 `0.1.0` 条目；manifest / `Cargo.toml` / changelog 版本都是 `0.1.0`。
3. `GLOSSARY.md` 与 ADR 存在，ADR 覆盖上述四个决定（含操作员确认的决策名）。
4. 测试命令可复制即跑：`cargo test`、`python -m unittest discover -s scripts/tests -p "test_*.py"` 全绿。
5. 发布前核对清单有证据（`.spk`/payload 内容与 manifest 对照），且确认发布产物不含 Svelte 页面产物。

## 依赖

`3`（构建产物与 `.spk` 内容）、`5`（七牛镜像与 workflow，README 要写准确）、`7`（薄封装实测结论，README 能力表以此为准）。

## 验证方式

文档逐项对照 spec §6 自查 + 跑一遍两个测试命令 + 解包产物核对清单；证据写进验收记录。
