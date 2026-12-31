# ADR-0185：qiniu-prebuild 通过 secret 工具获取凭据

- 状态：Accepted（2027-01-01）
- 关联 issue：#270
- 关联 ADR：ADR-0164（七牛预构建包镜像通用 Skill 与工具）、ADR-0005（七牛镜像根目录）
- 关联文档/代码：`skills/qiniu-prebuild/SKILL.md`、`skills/qiniu-prebuild/scripts/qiniu_prebuild.py`、`skills/qiniu-prebuild/scripts/test_qiniu_prebuild.py`、`docs/release.md`。

## 背景与当前事实

- `skills/qiniu-prebuild/SKILL.md` 当前把凭据来源限定为环境变量/CI secrets：`QINIU_ACCESS_KEY`、`QINIU_SECRET_KEY`、`QINIU_BUCKET`，域名来自 `QINIU_DOMAIN` 或 `--domain`；上传脚本只实现 `credentials_from_env()`。
- 本机宿主已安装 `secret` 系统组件（core，0.2.4），其只读能力为 `secret.list` 与 `secret.get`。当前 `secret.list` 显示存在组 `qiniu`，项名为 `ak`、`sk`、`bucket`、`domain`；`secret.get {id:"qiniu"}` 返回该组 JSON（`items` 与平铺字段），明文只出现在能力返回中。
- 宿主本机管理面 `POST http://127.0.0.1:8787/api/v1/call` 可直接调用已安装能力（本机回环默认免密，带 `X-Svcd-Csrf` 头）；已在当前宿主以只读方式验证 `secret.get` 返回结构与项名，未输出任何值。
- 现场问题：Agent 使用旧 Skill 时只能向用户索要七牛凭据，或要求用户把凭据放到环境变量；用户要求改为直接从 Secret 组件取，不能用明文传递或落盘。若让模型调用 `secret.get` 再把结果交给上传脚本，明文会进入模型上下文、工具卡片和会话日志；若通过 `export QINIU_*`/命令行参数传入，明文又会进入命令历史或进程参数。两种都不满足要求。
- 约束：工具仍需可独立复制到其它项目、只依赖 Python 3.8+ 标准库、上传时才 import `qiniu`；`--dry-run`/`--out-dir` 继续不需要凭据、不访问网络；CI 环境没有本机 secret 组件时仍需支持 GitHub Actions secrets 注入的环境变量路径，但该路径不得写入仓库文件或日志。

## 决策

1. **上传脚本新增 secret 解析路径**
   - `qiniu_prebuild.py` 新增 `--secret-group GROUP`（可选；由 Agent/本机 Skill 调用时固定传 `qiniu`）与 `--secret-api URL`（默认取 `SVCD_API_URL`，否则 `http://127.0.0.1:8787/api/v1/call`）。
   - 传 `--secret-group` 时，脚本在自己的进程内用标准库 HTTP 客户端调用宿主 `secret.get {id: GROUP}`，从返回的 `items`（或平铺字段）读取凭据并只在内存中交给七牛 SDK。不得回退到 `QINIU_*` 环境变量；缺组、缺项、非 200、超时或响应异常都直接失败并给出可操作错误。
   - 组内项名兼容本机现有的 `ak` / `sk` / `bucket` / `domain`，同时接受 `access_key` / `secret_key` / `QINIU_ACCESS_KEY` 等常见别名；`bucket` 必填，`domain` 可选，`--domain` 优先于组内域名，仅用于打印公开回读地址。
   - secret 调用限制为回环地址（`127.0.0.1` / `localhost` / `::1`），禁用代理和重定向，设置超时与响应大小上限；响应正文、凭据值、Token 一律不打印、不写临时文件、不出现在命令行参数中。
   - 上传失败信息统一对 AK/SK 做脱敏替换；错误只包含桶名、对象 key、HTTP 状态、SDK 错误等非秘密上下文，不包含 secret 工具 stdout 或带值的命令。
2. **Skill 明确唯一正常入口**
   - Agent 在本机/宿主内上传预构建包时固定使用 `python3 skills/qiniu-prebuild/scripts/qiniu_prebuild.py ... --secret-group qiniu`（或项目内已复制的同版本脚本）。
   - Skill 明确禁止：向用户索要/让用户粘贴密钥；在模型上下文中调用 `secret.get`/`secret.list` 读取整组值；在 Agent shell `export QINIU_*`；把凭据写进 manifest、命令行、临时文件、日志或工单；把七牛域名/密钥写进仓库。
   - GitHub Actions/CI 没有宿主 secret 组件时，才允许由 workflow 将仓库 secrets 注入进程环境变量 `QINIU_*`；没有凭据时跳过真实上传，只跑 dry-run/out-dir。CI 凭据不得回显、不得写入仓库。
3. **保持工具可移植与现有语义**
   - 不传 `--secret-group` 时保留原有 `QINIU_*` 环境变量路径（CI/独立使用）；`--secret-group` 是显式选择，不做隐式猜测。
   - 不改变 manifest/版本不可变/上传顺序/SHA256/MIME/`--dry-run`/`--out-dir` 行为；不修改 `sync_qiniu.py` 和 zword/photocraft 的既有脚本（它们另行迁移）。
   - 同步更新 Skill 硬约束、工具用法、CI 示例、回读/排障表和 `docs/release.md`；增加测试覆盖 secret API 成功、缺凭据/缺项、错误信息不含假密钥、通过 secret 取到的值真正传给假 SDK。

## 取舍与边界

- secret 模式依赖本机 svcd 管理面与 secret 组件；默认 8787 可在其它机器通过 `SVCD_API_URL`/`--secret-api` 配置。该能力本身没有鉴权层（Secret README 已记录），脚本只限制回环访问，不能替代宿主进程级权限隔离。
- 环境变量路径继续保留用于 CI，这是“不落盘明文/不进模型上下文”与“独立工具可移植”之间的折中；正常 Agent 使用必须以 `--secret-group` 为准。
- 不把 `domain` 当作密钥；但也不从仓库或 Agent 猜测，优先从 secret 组读取。

## 验证方式

- Python 标准库单测：用本地假 HTTP secret 端点返回假组（假 AK/SK/bucket/domain）跑真实 CLI，验证 `--secret-group` 上传成功且假 SDK 收到来自 secret 的值；验证 stdout/stderr 不含 AK/SK；验证缺少组/缺少项/返回非 JSON/非 200 的失败路径；验证非回环 URL 被拒绝；验证 `--secret-group` 时不回退环境变量。
- 在不打印值的前提下，用真实宿主 `secret.list` 确认组 `qiniu` 的项名；用 `secret.get` 的受控脱敏检查确认字段形状（只输出键名/长度），不向真实桶上传、不在测试中打印凭据。
- `python -m unittest`、`py_compile`、`git diff --check`；Skill/ADR/release 文档链接与措辞检查。
