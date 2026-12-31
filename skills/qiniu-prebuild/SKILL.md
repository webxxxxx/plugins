---
name: qiniu-prebuild
description: 把预构建包（上游预编译归档、原生引擎载荷、SPK 预构建载荷等）镜像到七牛 prebuild/<project>/<version>/ 的通用执行手册：包含自包含上传工具、prebuild.json 示例、dry-run/本地布局、凭据（宿主 secret 核心组件/环境变量/CI secrets）与 CI 集成、版本目录不可变规则与上传后回读验证。
---

# 七牛预构建包镜像：AI 上传手册

这份 Skill 把“把预构建包上传到七牛”做成可复用流程。工具在 `scripts/qiniu_prebuild.py`，**只依赖 Python 3.8+ 标准库**；真正上传时才 import `qiniu`。它不 import 本仓库任何模块，可以把 `scripts/qiniu_prebuild.py` 复制到其它项目使用。

**不要把它和本仓库发布用的 `.github/scripts/sync_qiniu.py` 混用**：后者负责本仓库发布根目录的 `.spk`、`plugin-tools`、`svcd` 与 `index.json`/`core.json`/`history/`；本工具只负责某个项目的预构建版本前缀 `prebuild/<project>/<version>/`，不改发布根目录、不删除任何旧版本。

## 0. 硬约束

1. **凭据只进环境变量/CI secrets**：`QINIU_ACCESS_KEY`、`QINIU_SECRET_KEY`、`QINIU_BUCKET`。仓库、Skill、manifest 和日志里都不写死密钥或七牛域名；域名只通过 `QINIU_DOMAIN` 或 `--domain` 提供，用于打印回读地址与回读校验。凭据的来路见 §0.1（宿主 `secret` 核心组件是最常见的一种）。
2. **先 dry-run，再真上传**：`--dry-run` 和 `--out-dir` 不需要凭据、不需要七牛 SDK、不访问网络；先看计划/校验本地文件，再在有凭据的环境上传。
3. **版本目录不可变**：布局是 `<prefix>/<version>/<资产文件>` + `SHA256SUMS` + `manifest.json`。不要用同一个版本目录覆盖不同字节；要变更就发新版本。工具不删除 `prebuild/` 下的任何历史对象。
4. **上传前校验，元数据最后写**：工具先核对本地文件的存在、大小与 SHA-256，再按“资产（按文件名排序）→ `SHA256SUMS` → `manifest.json`”上传；中途失败重跑即可补齐，读者不会先看到半套 manifest。
5. **别把 `--all` 当 manifest 用**：`--all` 仅用于临时目录自检；正式项目应在 `prebuild.json` 中列出文件并固定 `sha256`/`size`，否则摘要漂移不会被发现。

## 0.1 凭据与基址从哪来：宿主 `secret` 核心组件

宿主装了 `secret` 核心组件（`core` 包 `secret`）时，七牛那组凭据通常已经存在里面，**不要去问用户要明文，也不要手抄到文件里**：

```
secret.list                    # 只看组 id、描述和项名，不返回值
secret.get {"id":"qiniu"}      # 解密整组 → {id, description, items:{ak,sk,bucket,domain}}，同时平铺在顶层
```

- 组 id 与项名**先 `secret.list` 看，不要猜**；本文用组 `qiniu`（项 `ak` / `sk` / `bucket` / `domain`）举例，其它项目可能是别的组名或项名。
- 取到的值**只注入子进程环境**（`QINIU_ACCESS_KEY` / `QINIU_SECRET_KEY` / `QINIU_BUCKET` / `QINIU_DOMAIN`），临时 runner 脚本放在 `.gitignore` 掉的工作目录（如 `.cache/`）里、用完就删；**不要写进仓库、workflow、日志、issue 评论或文档**。
- `domain` 按凭据对待：它只是运行期输入，**不要写进仓库**（`QINIU_DOMAIN` / `--domain`）；票面/验收记录里写 `<基址>` 占位即可。
- 该域名在本机 **HTTPS 证书链校验不过**（`curl`：`SEC_E_UNTRUSTED_ROOT`；Python：`self signed certificate` / `EE certificate key too weak`）时，上传与回读都改用 `--domain http://<域名>`：工具跟协议无关，回读只是 GET 公网地址。
- 宿主没装 `secret` 组件、或那组里没有七牛：退回环境变量 / CI secrets；都没有时只跑 `--dry-run` / `--out-dir`，别拿空值硬跑上传。

最小 runner 形状（凭据只在这个进程里，别 `print` 出来）：

```python
import json, os, subprocess, sys
fetched = subprocess.run([SECRET_EXE, "get"], input=b'{"id":"qiniu"}', capture_output=True, env=SECRET_ENV)
items = json.loads(fetched.stdout.decode("utf-8"))["items"]
os.environ["QINIU_ACCESS_KEY"] = items["ak"]
os.environ["QINIU_SECRET_KEY"] = items["sk"]
os.environ["QINIU_BUCKET"] = items["bucket"]
domain = items["domain"] if items["domain"].startswith("http") else "http://" + items["domain"]
sys.path.insert(0, "scripts")
import qiniu_prebuild                      # 或项目自带的镜像脚本
sys.exit(qiniu_prebuild.main(["--manifest", "prebuild.json", "--dir", ".cache/prebuild", "--domain", domain]))
```

（`SECRET_EXE` / `SECRET_ENV` 怎么定：组件装在 `<data>/cores/secret/<version>/payload/bin/secret`，调用时给 `SVCD_PLUGIN_DIR=<version 目录>` 与 `SVCD_CONFIG=<组件目录>/config`，能力名当第一个参数，JSON 参数走 stdin。）

## 1. 什么时候用

适用：

- 插件/SPK 构建时需要从上游下载预编译二进制（如 zword、photocraft 模式），想在构建期改从七牛镜像下载；
- 项目有一组预构建归档（`.tar.gz`/`.zip`/原生引擎/预构建 SPK 载荷）需要按版本托管，并给构建脚本提供可校验的 manifest；
- 需要把同一套文件同时落到本地镜像目录（离线自检）或七牛桶，且要可预测的上传顺序。

不适用：

- 本仓库的正式发布根目录镜像（发布 `.spk` 到桶根、维护 `index.json`/`history/`）——使用 `.github/scripts/sync_qiniu.py` 与发布 workflow；
- 需要服务端签名上传/临时凭证、CDN 刷新 API、自动清理旧版本：本工具不提供这些；域名和存储桶策略由项目自行管理。
- 需要从上游 release 自动下载缺失归档：参考 `plugins/zword/scripts/upload_prebuild.py` 的 `--fetch`；本工具只负责本地文件校验与镜像上传。

## 2. 布局与 manifest

```
$QINIU_BUCKET/
  prebuild/<project>/<version>/<asset files>
  prebuild/<project>/<version>/SHA256SUMS
  prebuild/<project>/<version>/manifest.json
```

`prebuild.json` 最小例子（完整示例见 [reference/prebuild.example.json](reference/prebuild.example.json)）：

```json
{
  "schema": 1,
  "prefix": "prebuild/my-plugin",
  "version": "1.2.3",
  "files": [
    {
      "name": "my-plugin-v1.2.3-x86_64-unknown-linux-gnu.tar.gz",
      "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
      "size": 12345678,
      "platform": "x86_64-unknown-linux-gnu",
      "members": [{"member": "my-plugin", "dest": "payload/bin/my-plugin"}]
    },
    "my-plugin-v1.2.3-x86_64-pc-windows-msvc.zip"
  ],
  "source": "https://github.com/example/my-plugin",
  "releaseUrl": "https://github.com/example/my-plugin/releases/download/v1.2.3/",
  "docs": [{"name": "LICENSE", "dest": "payload/third-party/my-plugin/LICENSE"}]
}
```

规则：

- 顶层必须有 `prefix`（共享前缀，不带版本）、`version`、`files`（非空数组）；`schema` 若写必须为 `1`。
- `prefix` 是桶内键前缀：不能以 `/` 开头，不能带 `://`、反斜杠、冒号，也不能有空段、`.` 或 `..` 段；尾部 `/` 会被规范化。`version` 必须匹配 `[A-Za-z0-9][A-Za-z0-9._+-]*`。`--manifest` 与 `--prefix`/`--version` 同时给时必须一致。
- `files` 的每一项可以是文件名字符串，或以 `name` 开头的对象；对象可带 `sha256`、`size` 及额外元数据（如 `platform`、`members`），工具会把它们保留进镜像 `manifest.json`。对象没写 `sha256`/`size` 时工具会按本地文件计算并补全。
- 文件名只能是**纯文件名**：不能含 `/`、`\`、`:`、`..` 等；`SHA256SUMS`、`manifest.json` 是保留名，不能作为资产名。
- 工具生成的镜像 `manifest.json` 会保留输入中除 `schema`/`prefix`/`version`/`files` 外的顶层字段（如 `tag`、`source`、`releaseUrl`、`docs`），并把 `prefix` 写成完整路径 `<prefix>/<version>/`、`files` 按名字排序并补齐 `size`/`sha256`。
- `SHA256SUMS` 是 `sha256sum -c` 兼容格式（`<sha256>  <文件名>`，按文件名排序）。
- `sha256` 必须是 64 位十六进制；示例文件里的摘要/大小只是占位示例，使用时替换成真实值，或先从 `files` 中去掉由工具计算后再固定。

## 3. 工具

路径：`scripts/qiniu_prebuild.py`（相对于本 Skill 目录；在仓库根运行时是 `skills/qiniu-prebuild/scripts/qiniu_prebuild.py`）。复制到其它项目后，下文命令里的路径换成目标项目里的 `scripts/qiniu_prebuild.py`。

### 3.1 先干跑/本地落盘（不需要凭据和 SDK）

```bash
# 1) 计划 + 校验本地文件/摘要；不 import qiniu、不碰网络
python3 scripts/qiniu_prebuild.py --manifest prebuild.json --dir .cache/prebuild --dry-run

# 2) 把同一套镜像布局写到本地目录，检查 SHA256SUMS/manifest.json（离线，不需要凭据/SDK）
python3 scripts/qiniu_prebuild.py --manifest prebuild.json --dir .cache/prebuild --out-dir /tmp/prebuild-mirror
```

`--dry-run` 会打印每个目标 key（包括将生成的 `SHA256SUMS` 与 `manifest.json`），校验每个本地文件的存在、大小和 SHA-256；缺文件/摘要不符会列完问题后失败退出。**真实 SDK 缺失、凭据缺失都不应阻塞 dry-run/out-dir。**

### 3.2 真正上传

```bash
export QINIU_ACCESS_KEY=...
export QINIU_SECRET_KEY=...
export QINIU_BUCKET=...
# 可选：QINIU_DOMAIN=https://cdn.example.com（只用于打印回读地址）
python3 scripts/qiniu_prebuild.py --manifest prebuild.json --dir .cache/prebuild
```

- 凭据怎么来：优先从宿主 `secret` 核心组件取（§0.1），其次环境变量 / CI secrets；**不要手抄进文件**。
- 真实上传才会检查凭据并 import `qiniu`；SDK 建议 `python3 -m pip install 'qiniu==7.18.0'`（其它 7.x 版本可自测，仓库 CI 用的是 7.18.0）。
- 上传返回会检查 HTTP 状态码 200 且 `ret["key"] == 目标 key`；失败会带上桶名、key、状态码和 SDK 错误信息。
- 工具给对象显式传 MIME：`.json` → `application/json; charset=utf-8`，`SHA256SUMS`/`.txt`/`.sha256`/`.pub` → `text/plain; charset=utf-8`，`.zip` → `application/zip`，`.tar.gz`/`.tgz` → `application/gzip`，`.tar` → `application/x-tar`，其余（含 `.spk`）为 `application/octet-stream`。
- `--domain https://cdn.example.com` 或环境 `QINIU_DOMAIN` 会在成功后打印 `manifest.json` 的回读 URL；它不验证域名可达性，也不改上传行为。
- 不传 `--manifest` 时可用手工模式（适合临时目录）：

```bash
python3 scripts/qiniu_prebuild.py --dir .cache/prebuild --prefix prebuild/my-plugin --version 1.2.3 --files a.tar.gz b.zip
python3 scripts/qiniu_prebuild.py --dir .cache/prebuild --prefix prebuild/my-plugin --version 1.2.3 --all --dry-run
```

`--all` 只选目录下直接的普通文件，跳过隐藏文件、`SHA256SUMS`、`manifest.json` 和子目录；优先级低于正式 manifest。`--files` 与 `--all` 二选一，不能与 `--manifest` 同时用。`--manifest` 与 `--prefix`/`--version` 同时给时必须一致。

### 3.3 在其它项目中使用

```bash
# 复制单文件即可；无需本仓库或第三方 Python 包（上传时才需要 qiniu）
mkdir -p scripts
cp <plugins-repo>/skills/qiniu-prebuild/scripts/qiniu_prebuild.py scripts/qiniu_prebuild.py
```

然后把项目的 `prebuild.json` 按上面格式放好，按 §3.1/§3.2 调用。若只想从本仓库直接运行，使用仓库里的路径即可；工具不会读取仓库内其它文件。测试也可以随工具一起复制（`test_qiniu_prebuild.py` 只用标准库和假 `qiniu` 模块）。

## 4. 构建期怎么消费镜像

1. 构建脚本从配置/环境变量拿到基址，例如 `MY_PLUGIN_PREBUILD_BASE=https://<QINIU_DOMAIN>/prebuild/my-plugin/1.2.3`（或项目已有的 `*_PREBUILD_DOMAIN` 约定；**不要把域名写进仓库**）。
2. 读取 `$BASE/manifest.json`，按平台的 `name`/`platform`/`members` 选出资产；下载 `$BASE/<name>`；按 `manifest.json`（或根 `prebuild.json`）中的 `sha256`/`size` 校验后再解包/放入插件 `package/payload/`。
3. 下载缓存放项目 `.cache/prebuild/`；命中缓存时无需网络。镜像缺失时回退上游 release，但回退行为必须显式记录，不要让构建静默拿到错误版本。
4. 镜像里的 `SHA256SUMS` 可用于离线校验：下载到同一目录后运行 `sha256sum -c SHA256SUMS`（Windows 用可用工具等价校验）。

## 5. CI / GitHub Actions 接入

把上传步骤放在 workflow 里（仓库的 `QINIU_*` secrets 与 zword/photocraft 工作流共用即可；没有凭据时上传步骤可跳过，dry-run 仍可跑）：

```yaml
name: prebuild-mirror
on:
  workflow_dispatch:
  push:
    branches: [main]
    paths:
      - prebuild.json
      - scripts/qiniu_prebuild.py

permissions:
  contents: read

jobs:
  mirror:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: actions/setup-python@v5
        with:
          python-version: "3.12"

      - name: Validate prebuild files (no SDK, no credentials)
        run: python3 scripts/qiniu_prebuild.py --manifest prebuild.json --dir .cache/prebuild --dry-run

      - name: Check the Qiniu secrets
        id: creds
        env:
          QINIU_ACCESS_KEY: ${{ secrets.QINIU_ACCESS_KEY }}
          QINIU_SECRET_KEY: ${{ secrets.QINIU_SECRET_KEY }}
          QINIU_BUCKET: ${{ secrets.QINIU_BUCKET }}
          QINIU_DOMAIN: ${{ secrets.QINIU_DOMAIN }}
        run: |
          missing=""
          for name in QINIU_ACCESS_KEY QINIU_SECRET_KEY QINIU_BUCKET QINIU_DOMAIN; do
            if [ -z "${!name}" ]; then missing="$missing $name"; fi
          done
          if [ -n "$missing" ]; then
            echo "ready=false" >> "$GITHUB_OUTPUT"
            echo "::notice::没配 secrets:$missing —— 跳过上传（dry-run 仍然照跑）"
          else
            echo "ready=true" >> "$GITHUB_OUTPUT"
          fi

      - name: Install Qiniu SDK
        if: steps.creds.outputs.ready == 'true'
        run: python3 -m pip install --disable-pip-version-check --quiet 'qiniu==7.18.0'

      - name: Upload prebuild mirror
        if: steps.creds.outputs.ready == 'true'
        env:
          QINIU_ACCESS_KEY: ${{ secrets.QINIU_ACCESS_KEY }}
          QINIU_SECRET_KEY: ${{ secrets.QINIU_SECRET_KEY }}
          QINIU_BUCKET: ${{ secrets.QINIU_BUCKET }}
          QINIU_DOMAIN: ${{ secrets.QINIU_DOMAIN }}
        run: python3 scripts/qiniu_prebuild.py --manifest prebuild.json --dir .cache/prebuild
```

- 上例假设资产已由前一步放到 `.cache/prebuild`（例如从上游 release 下载并校验）。
- **没配 secrets 时要「跳过」而不是「硬跑」**：用 `id: creds` 的检查步骤把 `ready` 写进 `$GITHUB_OUTPUT`，再用 `if: steps.creds.outputs.ready == 'true'` 门住装 SDK 与上传两步。直接跑会以误导性的 `missing Qiniu credentials` 失败，看不出根因是没配 secrets。守住 `QINIU_DOMAIN` 也算必需项（缺它 `version_base` 会直接报错）。不要把 secrets 写进 workflow 文件或日志。
- 若项目把工具放在别处，改 `scripts/qiniu_prebuild.py` 路径即可；不需要复制本仓库的 workflow。
- 只读/PR 场景跑 dry-run 或 `--out-dir`；真实上传用受保护分支、手动触发或 environment。

## 6. 回读验证

上传后至少做一次回读（用真实域名；不要把域名写死）：

```bash
curl -fsS "$QINIU_DOMAIN/prebuild/my-plugin/1.2.3/manifest.json" | head -c 400
curl -fsS "$QINIU_DOMAIN/prebuild/my-plugin/1.2.3/SHA256SUMS"
# 下载全部资产后校验（示例）
curl -fsS "$QINIU_DOMAIN/prebuild/my-plugin/1.2.3/my-plugin-v1.2.3-x86_64-unknown-linux-gnu.tar.gz" -o /tmp/a.tar.gz
printf '%s  %s\n' '<manifest 中的 sha256>' 'my-plugin-v1.2.3-x86_64-unknown-linux-gnu.tar.gz' | sha256sum -c -
```

检查点：`manifest.json` 的 `version`/`prefix` 正确；`files` 数量与本地 manifest 一致；每个下载文件的 SHA-256 与 `manifest.json` 一致；再运行一次项目构建确认能走镜像下载。首次配置建议先拿测试桶/测试前缀验证，不要直接覆盖生产版本目录。

**把回读做成脚本**（照 `plugins/WordCraft/scripts/prebuild_mirror.py verify` 的形状）：逐对象下载比 `size` + `sha256`，同时核对 `manifest.json` 与 `SHA256SUMS` 的 `version`/`prefix`/`files` 集合是不是和本地 manifest 完全一致（多一个少一个都算问题）。只看 `manifest.json` 回读得到不够——缺对象、旧字节、摘要漂移只有在逐对象下载时才会暴露。回读域名同样用 `--domain` 传入（证书链不过就 `http://`，见 §7）。

## 7. 常见问题

| 现象 | 处理 |
| --- | --- |
| `missing Qiniu credentials` | 导出 `QINIU_ACCESS_KEY`/`QINIU_SECRET_KEY`/`QINIU_BUCKET`；只是检查文件就用 `--dry-run`/`--out-dir` |
| `qiniu Python SDK is not installed` | `python3 -m pip install 'qiniu==7.18.0'`；dry-run/out-dir 不应触发此错误 |
| `sha256 mismatch` / `size mismatch` | 本地归档与 manifest 不一致：重新从上游取原始归档，或确认后更新项目 manifest 再镜像；不要绕过校验 |
| `missing file` | 文件未放入 `--dir`；注意 `--all` 会跳过隐藏文件和子目录 |
| `upload ... failed: HTTP 4xx/5xx` | 看 stderr 的桶名/key/状态码；核对凭据、空间名、网络；4xx 不要盲目重试 |
| 回读仍是旧 `manifest.json` | 七牛 CDN 缓存可能未过期；确认使用新的版本目录，或在控制台手动刷新缓存（本工具不调 CDN API） |
| 写入了错误前缀 | 工具拒绝绝对路径/`..`/反斜杠；确认 `prefix`（如 `prebuild/my-plugin`）与项目/版本；版本目录不可变，必要时使用新版本 |
| `SEC_E_UNTRUSTED_ROOT` / `self signed certificate` / `EE certificate key too weak` | 该域名在本机 HTTPS 证书链校验不过：上传与回读都改用 `--domain http://<域名>`（明文 80 端口；回读只是 GET） |
| `release-assets.githubusercontent.com` 连不上（系统 DNS 解析成 `127.0.0.1`/`::1`） | 系统 DNS 被黑（不是 hosts 条目）：用备用 DNS 拿到真实/fake-IP 后覆盖解析取回，或换一台机器取回字节后放进 `.cache/prebuild/<version>/` 再上传；不要因此放弃取回校验 |
| 上传很慢 / 大归档超时 | 大归档（上百 MB 一个）走表单直传，逐个文件串行；放后台跑并先确认桶里对象在逐个出现（`HEAD <基址>/<prefix>/<version>/<name>`），别在半路判失败 |

## 8. 现有案例与边界

- `plugins/zword/scripts/upload_prebuild.py`：预构建镜像的完整案例，支持从上游 release 取缺失归档（`--fetch`）、`docs`/`members` 元数据与独立 manifest 结构；`plugins/zword/.github/workflows/mirror-prebuild.yml` 是 CI 示例，`test_upload_prebuild.py` 是假 SDK 测试。
- `plugins/photocraft/scripts/upload_prebuild.py` + `.github/workflows/photocraft-prebuild.yml`：从 `assets`/`web` 清单上传资产和 `_upload` 元数据的案例。
- 这两个插件的既有上传脚本**没有**在本 Skill 引入时被重写（它们的 manifest/下载/工作流语义不同）；新项目用本 Skill 的通用工具，旧项目需要迁移时另立票并保留既有行为测试。
- `plugins/WordCraft/scripts/prebuild_mirror.py` + `scripts/prepare_payload.py` + `.github/workflows/wordcraft-prebuild.yml`：现行完整案例，覆盖本 Skill 里几条硬要求 —— 从 `prebuild.json` 反推上传清单、`--pin` 回写 `sha256`/`size`、**版本目录不可变**（`manifest.json` 已存在就非零退出、一个对象都不写）、**上传后逐对象回读**（比 `size` + `sha256`，并核对 `manifest.json`/`SHA256SUMS` 的 `version`/`prefix`/`files` 集合）、凭据取自宿主 `secret` 组 `qiniu`、CI 在缺 secrets 时跳过而不是失败。
- 相关：[ADR-0164](../../docs/adr/0164-qiniu-prebuild-skill-and-tool.md)、[docs/release.md](../../docs/release.md)、[reference/prebuild.example.json](reference/prebuild.example.json)。
