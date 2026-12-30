# ADR-0164：七牛预构建包镜像的通用 Skill 与上传工具

- 状态：Accepted（2026-12-31）
- 相关：ADR-0005（七牛镜像根目录）、ADR-0163（WebXUI armv7 等平台发布）、`docs/release.md`、`skills/`

## 背景与当前事实

- 用户要求：把“预构建包上传七牛”做成通用逻辑，未来会有很多 SPK 走这个模式，希望提供一个上传用的 Skill 和相关工具，方便其它项目使用。
- 仓库现状（2026-12-31，main `0f510b8`）：
  - 发布根目录镜像由 `.github/scripts/sync_qiniu.py` 负责：按本仓库的 `.spk` / `plugin-tools` / `svcd` 命名规则上传根目录、维护 `history/<tag>/`、重写 `index.json`/`core.json`、刷新 CDN；它依赖本仓库的 `update_plugin_list.parse_asset` 和发布器语义，不是通用的预构建包上传器。
  - 已有两套插件内预构建镜像实现：
    - `plugins/zword/scripts/upload_prebuild.py`：读取仓库根 `prebuild.json`（`schema/engine/version/tag/source/releaseUrl/mirror/docs/platforms`），支持 `--fetch`、`--dry-run`、`--out-dir` 与七牛上传，生成镜像 `manifest.json` 与 `SHA256SUMS`；测试在 `plugins/zword/scripts/test_upload_prebuild.py`，工作流在 `plugins/zword/.github/workflows/mirror-prebuild.yml`。
    - `plugins/photocraft/scripts/upload_prebuild.py`：读取 `plugins/photocraft/prebuild.json` 的 `assets/web`，把文件、`SHA256SUMS`、`manifest.json` 上传到 `prebuild/photocraft/<version>/`，支持 `--dry-run`/`--all`；工作流在 `.github/workflows/photocraft-prebuild.yml`。
  - 两者都把七牛凭据、懒加载 SDK、文件校验、清单/SHA 生成、上传顺序等通用逻辑复制在插件目录内，manifest 结构与前缀各自硬编码；新项目要再用一次只能复制或重写，现有实现不能直接作为跨项目工具。
  - 共同约定已经稳定：凭据只从环境变量/screts 读取（`QINIU_ACCESS_KEY`、`QINIU_SECRET_KEY`、`QINIU_BUCKET`），仓库不写死七牛域名；上传使用 `qiniu` Python SDK（CI 用 `qiniu==7.18.0`）；`--dry-run` 不装 SDK、不需要凭据、不碰网络；镜像布局是 `<prefix>/<version>/<资产文件>` 加 `SHA256SUMS` 与 `manifest.json`；`manifest.json` 最后上传，避免读者看到半套镜像。
  - 仓库已有 `skills/svcd-plugin/` 与 `skills/webxui/`，根 README 的“仓库里有什么”和辅助文档列表列出技能；技能根目录的说明曾在宿主共享技能目录 `D:\svcd\data\skills` 物化使用（本票不自动修改仓库外目录）。
  - 当前 CI 的 `Repo guardrails` 步骤已经跑 `tools/check-shell.py`、`tools/check-vendor.py`、`tools/sdk-stdio-test.py` 和 `tools/ci` 下的部分单测；没有跨项目的预构建上传测试。
- 约束：
  - 不把七牛访问密钥、空间名或域名写进仓库；不把上传做成隐式网络操作，先支持无凭据的 dry-run/本地布局。
  - 不改变本仓库发布根目录镜像 `sync_qiniu.py` 的历史/目录语义。
  - 工具必须可被其它项目直接使用/复制：只依赖 Python 3.8+ 标准库，真正上传时才 import `qiniu`。
  - 预构建版本目录视为不可变；上传不能删除/覆盖别的版本前缀，不能误把旧文件当成当前版本。

## 决策

1. **新增独立 Skill：`skills/qiniu-prebuild/`**
   - `SKILL.md`：给 AI/维护者的执行手册，覆盖何时用（预构建上游归档、原生引擎载荷、SPK 预构建包；不用于本仓库发布根目录的 `.spk` 发布镜像）、布局、manifest 示例、dry-run、凭据、GitHub Actions 集成、回读验证、安全边界、故障排查。
   - `scripts/qiniu_prebuild.py`：自包含 CLI；不 import 仓库内模块，可复制到其它项目或直接从技能目录运行。
   - `scripts/test_qiniu_prebuild.py`：同目录 CLI 测试（标准库 + 假 `qiniu` 模块，不访问网络）。
   - `reference/prebuild.example.json`：通用 manifest 完整示例，供新项目复制。
2. **通用工具契约**
   - 布局固定为 `<prefix>/<version>/<file>`、`<prefix>/<version>/SHA256SUMS`、`<prefix>/<version>/manifest.json`；`prefix` 例如 `prebuild/my-plugin`，版本目录不可变。
   - 两种输入模式：
     - `--manifest prebuild.json --dir <资产目录>`：读取通用 manifest 的 `prefix`、`version`、`files`；`files` 每项可以是文件名字符串，或带 `name` 的对象；对象可带 `sha256`/`size` 及其它元数据（如 `platform`、`members`）。工具校验本地文件大小/摘要；对象缺少摘要/大小时计算并补全。输出 `manifest.json` 保留输入中除 `schema/prefix/version/files` 外的顶层元数据，将 `prefix` 写成完整路径 `<prefix>/<version>/`，`files` 按名称排序并补齐摘要/大小。
     - 无 manifest 的手工模式：`--prefix` + `--version` + `--files a b` 或 `--all`（`--all` 只取目录下直接普通文件，跳过隐藏文件、`SHA256SUMS`、`manifest.json` 和子目录）。
   - 输出/操作模式：
     - 默认：校验后通过七牛 SDK 上传；凭据取 `QINIU_ACCESS_KEY`/`QINIU_SECRET_KEY`/`QINIU_BUCKET`，SDK 缺失给出安装命令；上传完逐个校验 HTTP 200 与返回 key。
     - `--dry-run`：打印计划（包含将生成的 `SHA256SUMS` 和 `manifest.json`），校验本地文件；不需要凭据与 SDK、不访问网络。
     - `--out-dir DIR`：把同一套镜像布局（资产文件 + `SHA256SUMS` + `manifest.json`）写到本地目录；不需要凭据与 SDK，便于离线自检/测试。
     - `--domain URL` 或 `QINIU_DOMAIN`：上传成功时打印 `manifest.json` 的公网回读地址；不改变上传行为，仓库不写死域名。
   - 校验与安全：拒绝空/绝对/含 `..` 的 prefix、含路径分隔符的文件名、保留名 `SHA256SUMS`/`manifest.json`（资产列表中禁止），重复文件名、缺失文件和摘要/大小不符都会在任何上传之前一次性报告；生成元数据的 MIME 明确给出（JSON/文本/归档/octet-stream），上传顺序是资产（按文件名排序）→ `SHA256SUMS` → `manifest.json`。
3. **CI 与文档接线**
   - 在 `.github/workflows/test.yml` 的 `Repo guardrails` 步骤中加入 `skills/qiniu-prebuild/scripts` 下的单测；测试在 Ubuntu 与 Windows runner 都可跑，不依赖真实七牛。
   - 根 README 的文件/技能表和“辅助文档”列表加入 `skills/qiniu-prebuild/SKILL.md`；`docs/release.md` 增加“预构建包镜像（通用 Skill/工具）”小节，明确它与发布根目录 `sync_qiniu.py` 的分工，并给出 quick start。
   - ADR-0164、runbook §128 记录验证结果和边界。
4. **范围边界**
   - 本票不迁移/重写 `plugins/zword/scripts/upload_prebuild.py`、`plugins/photocraft/scripts/upload_prebuild.py`：它们的 manifest 结构、`--fetch`、文档/成员布局与既有工作流行为不同，保持现状并在 Skill 中作为参考案例；未来新项目直接用通用工具，旧插件按需另开票迁移。
   - 本票不修改 `.github/scripts/sync_qiniu.py`（它是发布根目录/目录索引专用），不创建真实七牛凭据，不实际向任何真实桶上传，不修改仓库外的共享技能目录（`D:\svcd\data\skills` 等），也不修改插件版本号。

## 验证方式

- 在 Windows 本机与 WSL Linux 运行 `skills/qiniu-prebuild/scripts/test_qiniu_prebuild.py`（Python 3.8+，纯标准库；假 `qiniu` 模块记录 bucket/key/MIME/顺序），覆盖：
  - manifest 模式 dry-run 不需要 SDK/凭据，打印完整计划并校验本地文件；
  - 缺文件、摘要/大小不符、重复/保留/路径穿越文件名在上传前失败；
  - `--out-dir` 的完整布局、`SHA256SUMS` 排序格式、`manifest.json` 字段与元数据保留；
  - 上传顺序（资产 → `SHA256SUMS` → `manifest.json`）、MIME、桶/键、成功返回与失败中断；
  - `--files` 与 `--all` 手工模式、prefix/version 校验、缺凭据/缺 SDK 的可操作错误。
- 在仓库根运行 `Repo guardrails` 中的新测试命令与现有 Python 守卫，确保 CI 接线可用；用 Python `py_compile`/`node tools/check-shell.py`（如适用）做语法/仓库检查。
- 技能文档走查：按 `reference/prebuild.example.json` 的字段结构在临时目录生成真实文件与 manifest，实际跑通 Skill 中的 `--dry-run` 与 `--out-dir` 命令并核对输出；示例 JSON 解析校验通过；真实七牛上传不在本机执行（无凭据，且不应向真实桶写入测试数据），以假 SDK 测试覆盖上传语义。
- 文档链接检查（README/docs/release/SKILL/ADR）与 `git diff --check`；合并 main、推送并关闭 issue；清理临时文件与 worktree。

## 实施与验证结果（2026-12-31）

- 新增 `skills/qiniu-prebuild/`：
  - `SKILL.md`（frontmatter `name: qiniu-prebuild`，描述覆盖七牛预构建镜像、工具、dry-run、凭据/CI 与回读验证）；
  - `scripts/qiniu_prebuild.py`（自包含，仅标准库；上传时才 import `qiniu`）；
  - `scripts/test_qiniu_prebuild.py`（8 个 CLI 测试，假 `qiniu` 模块）；
  - `reference/prebuild.example.json`（通用 manifest 示例）。
- 工具实现并验证的行为：
  - manifest 模式：`--manifest prebuild.json --dir DIR`，校验 `prefix`/`version`/`files`，文件项可为字符串或对象（可带 `sha256`/`size` 与额外元数据）；校验失败一次列全；缺哈希/大小的对象由本地文件补齐。
  - 手工模式：`--prefix --version --files ...` 或 `--all`（跳过隐藏文件、`SHA256SUMS`、`manifest.json` 与子目录）。
  - `--dry-run` 打印包括生成对象在内的计划并校验本地文件，不要求凭据/SDK、不访问网络；`--out-dir` 写出完整 `<prefix>/<version>/` 布局；两者均不 import `qiniu`（测试用毒化 `qiniu` 模块验证）。
  - 默认上传：环境凭据 `QINIU_ACCESS_KEY`/`QINIU_SECRET_KEY`/`QINIU_BUCKET`；SDK 懒加载；对象顺序为资产（按文件名）→ `SHA256SUMS` → `manifest.json`；每个对象传明确 MIME 并校验 HTTP 200 与返回 key；失败包含桶/key/状态/详情；`--domain`/`QINIU_DOMAIN` 只打印回读地址。
  - 校验拒绝绝对/含 `..` 的 prefix、含路径分隔符/冒号/保留名的文件、重复与缺失文件、摘要/大小不符；生成的 `manifest.json` 保留输入顶层元数据（如 `tag`/`source`/`releaseUrl`/`docs`），`prefix` 为完整的 `<prefix>/<version>/`，`files` 排序并补齐 `sha256`/`size`。
- 测试结果：
  - Windows x86_64，Python **3.10.2**：`python -m unittest -q test_qiniu_prebuild` **8 tests OK**（`skills/qiniu-prebuild/scripts` 目录），约 0.6 s。
  - WSL Debian Linux，Python **3.11.2**：同一命令 **8 tests OK**，约 0.6 s；测试只用标准库和假 SDK，不访问网络。
  - `python -m py_compile` 对工具与测试通过；`reference/prebuild.example.json` 解析为合法 JSON；`git diff --check` 通过。
  - 用与 `reference/prebuild.example.json` 相同结构的临时 manifest/文件实际执行 `--dry-run`（4 objects planned、未上传）与 `--out-dir`（写入 4 个对象；`manifest.json` 的 `schema:1`、`prefix:"prebuild/example/1.2.3/"`、`version:"1.2.3"`、`tag:"v1.2.3"`，文件摘要/大小由工具计算），退出码均为 0。
  - 仓库守卫：`tools/check-vendor.py`、`tools/sdk-stdio-test.py`、`tools/ci` 的 `test_matrix` 均通过；`tools/check-shell.py` 在 Windows 主机上对既有 shell 文件报路径转换错误（与本次只新增 Python/文档/一行 CI 命令无关，WSL 下未改动的 shell 文件不在本票范围）。
- CI/文档接线：`.github/workflows/test.yml` 的 `Repo guardrails` 新增 `( cd skills/qiniu-prebuild/scripts && "$py" -m unittest -q test_qiniu_prebuild )`；根 README 的文件表/辅助文档、`docs/release.md` 的通用预构建镜像小节已更新；ADR-0164、runbook §128 记录本结果。
- 边界确认：未迁移 `plugins/zword/scripts/upload_prebuild.py` 与 `plugins/photocraft/scripts/upload_prebuild.py`（保留它们各自的 manifest/`--fetch`/工作流行为），未修改 `.github/scripts/sync_qiniu.py`；未连接真实七牛桶（无凭据，避免污染真实桶），真实上传语义由假 SDK 测试覆盖；未修改仓库外的共享技能目录。
