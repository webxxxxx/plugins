# 发布、镜像与分发

本文件保存插件的发布、签名、镜像与分发流程。插件开发和本地测试从 [README](../README.md) 开始。

## 下载全部发布包

`store` 系统组件自带一个批量下载子命令，复用安装时那条下载路径（代理、GitHub 资产 DNS 被污染时的 DoH 回退、`PLUGIN_STORE_MIRROR` 镜像都生效）：

```bash
cargo run --release --manifest-path plugins/store/Cargo.toml -- download
```

默认读取 `docs/plugins.md`，把其中每个 `.spk` 下载到 `dist/`。已存在的文件默认跳过；`--force` 重新下载，`--dry-run` 只打印清单，`--manifest` / `--output` 换输入和目录。下载先写临时文件再改名，中断不会留下半个包；`dist/` 已在 `.gitignore` 里。

只下某个插件或单个包：

```powershell
# 这个插件的所有平台
.\store.exe download --only meow

# 精确到一个包
.\store.exe download --only store-ui-0.1.0-x86_64-pc-windows-msvc
```

`--only` 不区分大小写，可重复；匹配插件名、版本、平台、设备或文件名。


## 发布流程

`.github/workflows/release.yml` 处理发布。两种 tag：

- **全量发布**：`v*`（如 `v1.0.0`）构建 `plugin-tools` + `plugins/` 下全部插件；
- **单插件发布**：`<plugin>-v*`（如 `hysteria-v1.0.1`）只构建该插件，tag 版本必须等于该插件 `package/manifest.json` 的 `version`。

改版本、提交、打 tag、推送交给 [tools/tag.py](../tools/tag.py)：

```bash
python tools/tag.py all patch             # 全量发布：plugin-tools 0.2.10 -> 0.2.11，仅有代码变化的插件升版，tag v0.2.11
python tools/tag.py store-ui patch        # 单插件发布：0.1.0 -> 0.1.1，tag store-ui-v0.1.1
python tools/tag.py sshd 1.0.1 --dry-run  # 指定版本，只打印会改哪些文件
```

- `all` 改 `tools/cli/Cargo.toml` 和它的 `Cargo.lock`，并按各插件上次发布后是否有代码变化决定是否升版：有变化的插件按自己的版本线升一版（`meow 1.3.24 -> 1.3.25`、`ddns 0.1.12 -> 0.1.13`），没变化的保持原版本号；所有引用 `plugin-tools` 路径依赖的 `Cargo.lock` 仍会同步新的 `plugin-tools` 版本。单个插件只改它自己：`plugins/<name>/package/manifest.json`，Rust 插件连 `Cargo.toml`、`Cargo.lock` 一起改。两处必须同步，否则 CI 的 `cargo --locked` 会在第一步就拒绝构建。
- 变化判定以该插件或 `plugin-tools` 最后一次发布 tag（`v*` 或 `<plugin>-v*`）到工作区为准；插件目录只改 `changelog.json` 不算代码变化，依赖的 `sdk/`、`templates/` 有改动也算。全仓库都没有代码变化时脚本会报错退出，不产生空发布。也正因为每个插件版本线不同，`all` 只收 `major|minor|patch`，不收具体版本号；要给某个插件钉版本就单独发它。
- 版本号带 `-rc1` 时只有 tag 带后缀，manifest 里写 `1.0.1`（workflow 拿 `-` 之前的部分去比 manifest）。
- 动手之前会检查：在 `main` 上、没有未提交改动、tag 没被用过；改完先跑一遍 `cargo metadata --locked`，和 CI 的同一步对齐。
- `--no-push` 只在本地产提交和 tag，`--no-verify` 跳过 cargo 校验。

手动发布也行，注意 tag 里的版本必须和插件 manifest 的 `version` 一致：

```bash
# 先把 plugins/hysteria/package/manifest.json 的 version 改成 1.0.1
git tag hysteria-v1.0.1
git push origin hysteria-v1.0.1
```

只改插件代码、不 bump 版本时 workflow 会直接报错。

手动 `workflow_dispatch` 也可以选 `plugin=all` 或单个插件名（配合 `tag` 和 `release`）。

### 关掉 macOS 构建

`macos-15` 那两台 runner 经常排长队（`The job was not acquired by Runner of type hosted`），等 15 分钟就失败。可以关掉它：

- **长期**：Settings → Secrets and variables → Actions → **Variables** 新建 `BUILD_MACOS`，值 `false`（也认 `0`/`no`/`off`）。不设或设 `true` 就是原来的行为。
- **单次**：`gh workflow run release.yml -f tag=<tag> -f plugin=<名字|all> -f release=true -f build_macos=false`。

关掉之后这次发布不跑 `host tools / macos-15`、不产出 `plugin-tools` 的 universal2 归档，也不产出各插件的 `*-apple-darwin` 包。这同时也是最主要的提速点：`plugins` 矩阵 `needs: [preflight, host]`，只要 `host tools / macos-15` 还在排队，连 Linux/Windows 的插件构建都起不来；关掉 mac 之后整轮只剩 6 分钟左右。旧包不会被删：`docs/plugins.md` 和七牛 `index.json` 会保留上一版的 mac 条目，只是版本停在上一版；七牛根目录上的旧 mac 文件也不会被挪进 `history/`，因为新版本没顶掉它们。

每次发布：

- **项目本身**：构建 `plugin-tools`，产出 Linux x86_64 gnu、Windows x86_64 msvc、macOS universal2 三份归档（仅全量发布）；
- **`plugins/` 下的插件**：自动发现 `plugins/*/.plugin.json`，按 `ci.platforms`（没有就 `platforms`）生成矩阵，逐个平台构建未签名 package；
- **签名**：`sign` job 只下载上一步的 package，在 `release` environment 里用 `secrets.PLUGIN_SIGNING_KEY` 重新 `plugin bundle --key` 并 `plugin verify`；构建脚本接触不到私钥；复合包没有外层 `exec`，签名时不传 `--exec`，并读取 stage 里的 `bundle` 标记保留构建时的完整（`--fat`）/精简包形态；
- **发布**：汇总已签名的 `.spk`、`plugin-tools` 归档和 `SHA256SUMS`，`gh release create/upload` 到同一个 Release；tag 的**版本部分**带 `-`（如 `v1.0.0-rc1`、`hysteria-v1.0.1-rc1`）自动标 prerelease，`hysteria-v1.0.1` 这类单插件稳定版不标；
- **插件列表**：发布成功后 `update-plugin-list` job 重新生成 [docs/plugins.md](plugins.md)、`docs/index.json` 和只含 core 包的 `docs/core.json` 并提交到 `main`，每份只保留每个包/平台/设备的最新稳定版。
- **七牛镜像**：GitHub Release 建好后再跑一个 job，把本版包推到七牛空间根目录，被本版替换掉的旧文件移到 `history/<版本>/`，然后按空间实际内容重写根目录的 `index.json`。没配 `QINIU_*` secret 时整步跳过，不影响发布。

私钥只存在于 GitHub Actions Secret（建议放 `release` environment secret）和发布机，仓库里只有公钥。建议给 `release` environment 配 required reviewers；构建 job 不注入 secret，没有它时 PR 只做未签名构建，tag / 手动发布会在 `sign` job 直接失败，避免发出未签名包。

发布公钥在 [docs/signing.pub](signing.pub)（SHA-256 指纹
`af7c736c946e2340e48cac641177514792daec9539cdbc6a8998b2a8a8e91cf6`）。
安装发布包前先信任它：

```bash
svc trust add docs/signing.pub
```

`svc trust add` 会把公钥按文件名放进 trust.d；发布包的签名 keyId 是 `signing`，所以公钥文件必须命名为 `signing.pub`。`docs/release-key.pub` 只是旧链接的兼容别名。

`svcd --install` 会把发布公钥写到 `<config>/trust.d/signing.pub`；只有已经装好、但还没跑过安装步骤的机器才需要手动 `svc trust add` 一次。

私钥只保存在发布机上（`~/.svcd-release/release.pem`）和 GitHub Actions Secret，不要提交；轮换时同时更新
GitHub secret 和这个公钥文件。

### 七牛云镜像（可选）

发布成功后 `.github/scripts/sync_qiniu.py` 把产物同步到一个七牛 Kodo 空间。空间根目录就是"新装用户该看到的东西"：

```
<插件>-<版本>-<平台>[-<设备>].spk   当前版本的包
plugin-tools-<版本>-<目标>.tar.gz   当前版本的工具链（仅全量发布）
svcd-<版本>-<目标>.zip|tar.gz       守护进程本体（从 plugin-manager 的最新稳定版镜像）
signing.pub, release-key.pub        发布公钥
SHA256SUMS                          本次发布这些文件的校验和
index.json                          导航文件：根目录每个包的版本、大小、sha256、下载地址
core.json                           同一份导航的 core 包子集（index.json 仍然全量）
history/<发布 tag>/<文件名>         被本版替换掉的旧文件
```

对象类型按内容给：`.spk` 存成 `application/octet-stream`、`index.json` 是 `application/json`、`SHA256SUMS` 是 `text/plain`——上传凭证带 `detectMime: -1`，否则七牛会把 `.spk` 按扩展名猜成 `application/x-tar`（`detectMime: 0` 时 `application/octet-stream` 会被刻意忽略，照样去侦测）。

`history/` 只有一种目录命名：**每次发布一个 tag 目录**，里面放这次被替换掉的包，以及这次发布的 `SHA256SUMS`。按版本分目录在这里行不通——一次全量发布里各插件带的版本号互不相同，没有单一的"版本"可以当目录名。

三条规则保证这个形状不会歪：根目录只放"该身份（插件/平台/设备，工具链是目标三元组）的最新版"；旧文件只有在本版带来**同一身份且不低于**的版本时才移进 `history/`，所以单个插件的发布会保留其它插件的当前包；`index.json` 是**按空间实际列表重算**的，不是按本地目录拼的，因此不会出现"索引里有、空间里没有"。

执行顺序是先上传、后搬历史：中途断掉时根目录只是"新旧并存"、`index.json` 还是上一版，读者看到的东西始终自洽，重跑一次就补齐。网络级失败（`HTTP -1`，请求根本没到七牛）会退避重试 4 次（2/4/8/16 秒）；鉴权、空间名这类 4xx 不重试，直接报错。

需要的 secret（加在**仓库级** Actions secrets：Settings → Secrets and variables → Actions；
不是 Variables（明文），也不是 `release` environment——那个只给 `sign` job）：

两个访问密钥缺任一就跳过整步，其余两项缺了会直接报错，免得半套配置静默通过。

| secret | 说明 |
| --- | --- |
| `QINIU_ACCESS_KEY` / `QINIU_SECRET_KEY` | 七牛账号密钥对（控制台「密钥管理」）。社区版是账号级权限，没有「只授权一个空间」的粒度：泄露等于整个账号可写，只放 secret 里，别落进配置或日志 |
| `QINIU_BUCKET` | 空间名 |
| `QINIU_DOMAIN` | 空间的公开访问域名，带 `http://` 或 `https://`，末尾不加斜杠；`http` 会在日志里警告 |

`core.json` 与 `index.json` 同源同规则：同样的根目录列举、同样的展示字段合并、同样的逐行 `file` / `size` / `sha256` / `url`；区别只在 `packages` 只保留目录里 `kind` 为 `core` 的行（没有 core 包时是空数组，文件照样写）。它不替代 `index.json`——全量清单还是后者，安装流程读的也是后者。

`index.json` 的三个数组各管一段，别混：

| 字段 | 内容 | 什么时候有 |
| --- | --- | --- |
| `packages[]` | `.spk`：`plugin` `version` `platform` `device` `file` `size` `sha256` `url` `released` | 每次发布 |
| `tools[]` | `plugin-tools` 工具链归档：`version` `target` `file` `size` `sha256` `url` `released` | 只有全量发布（`v*` tag） |
| `svcd[]` | 守护进程归档：`version` `target` `file` `size` `sha256` `url` | 每次发布都尽力镜像 `plugin-manager` 的最新稳定版 |
| `keys[]` | 根目录的发布公钥（`signing.pub`、兼容别名 `release-key.pub`） | 每次发布 |

`svcd[]` 的字节由 CI 从 `webxxxxx/plugin-manager` 的最新**稳定** release 拉下来，和插件包放在同一个根目录，`svcd_sums_url` 指向根目录的 `SHA256SUMS`（那份清单覆盖根目录所有已知哈希的文件），所以宿主拿到的 `sumsAsset` 和校验方式跟走 GitHub 时一模一样。

这里要认清代价：宿主用**同一份** `SHA256SUMS` 验归档，镜像同时拿到字节和哈希，就等于镜像可以决定守护进程跑哪一版（它不能伪造字节，因为改不了哈希，但可以让升级停在旧版本、或提供一份自洽的旧版）。要彻底解决只能给 svcd 的 release 加签名、由宿主按签名校验；在那之前，把 `catalog_source` 留在 `github` 就是"不信任镜像选版本"的开关。

导航文件可直接取：

```bash
curl -fsS https://<QINIU_DOMAIN>/index.json | jq -r '.packages[] | "\(.plugin) \(.version) \(.platform) \(.url)"'
curl -fsS https://<QINIU_DOMAIN>/core.json  | jq -r '.packages[] | "\(.plugin) \(.version) \(.platform) \(.url)"'
```

七牛边缘默认把对象缓存一年（响应头 `Cache-Control: public, max-age=31536000`），所以同步脚本写完 `index.json` 会顺带刷新 `index.json`、`core.json` 与 `SHA256SUMS` 三条 CDN 缓存。不刷新的话，商店读到的还是上一次发布的索引——而商店的「不比手里这份旧」规则会让它**静默回落 GitHub**，现象就是"配了 qiniu，列表还是从 GitHub 来的"。刷新失败脚本只打 warning（不影响 release），这时去控制台「CDN → 刷新缓存」手动推一次即可；免费额度按条算，每次发布三条。

注意 `base_url` 的协议要和商店里填的 `qiniu_base` 一致：索引是 `http://` 而配置写 `https://`，商店会按"https 列表不许指向 http 包"整份拒掉。

本地预演不需要密钥，也不碰网络：

```bash
python3 .github/scripts/sync_qiniu.py --dir dist --tag v0.3.0 --dry-run --domain https://dl.example.com
```

它打印这次会上传什么、哪些旧文件会进 `history/`、以及重算出来的 `index.json` 与 `core.json`；加 `--listing <列表 JSON>` 可以拿一份真实的列举结果做输入。真跑（不带 `--dry-run`）需要七牛 SDK：`python3 -m pip install qiniu==7.18.0`，CI 里装在临时 venv 里，不碰系统 Python。

第一次别直接上 CI，先拿一个测试桶把密钥、域名、公开读验一遍：

```bash
export QINIU_ACCESS_KEY=… QINIU_SECRET_KEY=… QINIU_BUCKET=… QINIU_DOMAIN=https://…
python3 -m pip install qiniu==7.18.0
python3 .github/scripts/sync_qiniu.py --dir dist --tag v0.0.0-test
curl -fsS "$QINIU_DOMAIN/index.json" | jq -r '.packages[] | "\(.plugin) \(.version) \(.url)"'
```

期望输出四样：每个包一行 `uploaded …`、`index: N packages`、`core: N packages`、`done: <域名>/index.json, <域名>/core.json`。把 `dist/` 里某个包复制成更高版本的名字再跑一次，就能看到 `history <旧文件> -> history/<版本>/<旧文件>`——这行出现，说明移动和归档都通了。

代价要心里有数：七牛的免费额度是每月 10GB 标准存储，**外网流出流量按量计费**（约 0.26 元/GB），不是免费下载；`index.json` 只记录根目录的当前版本，历史包永远留在 `history/` 里，需要时自己清理。

### 预构建包镜像（通用 Skill / 工具）

`plugins/zword`、`plugins/photocraft` 这类插件会把上游预编译包镜像到七牛 `prebuild/<project>/<version>/`，供构建期下载；这和上面发布根目录的 `.spk` 镜像是两件事。通用流程在 [skills/qiniu-prebuild/SKILL.md](../skills/qiniu-prebuild/SKILL.md)，自包含工具是 `skills/qiniu-prebuild/scripts/qiniu_prebuild.py`（Python 3.8+，上传时才需要 `qiniu`）：

```bash
python3 skills/qiniu-prebuild/scripts/qiniu_prebuild.py --manifest prebuild.json --dir .cache/prebuild --dry-run
python3 skills/qiniu-prebuild/scripts/qiniu_prebuild.py --manifest prebuild.json --dir .cache/prebuild --out-dir /tmp/prebuild-mirror
QINIU_ACCESS_KEY=… QINIU_SECRET_KEY=… QINIU_BUCKET=… \
  python3 skills/qiniu-prebuild/scripts/qiniu_prebuild.py --manifest prebuild.json --dir .cache/prebuild
```

- 布局固定为 `<prefix>/<version>/<资产>`、`SHA256SUMS`、`manifest.json`；上传前校验本地文件的存在、大小与 SHA-256，上传顺序是资产 → `SHA256SUMS` → `manifest.json`，版本目录不可变，工具不删除旧版本。
- `--dry-run`/`--out-dir` 不需要凭据和 SDK、不访问网络；真实上传使用 `QINIU_ACCESS_KEY`/`QINIU_SECRET_KEY`/`QINIU_BUCKET`，`--domain` 或 `QINIU_DOMAIN` 只用于打印回读地址（仓库不写死域名）。
- `prebuild.json` 通用字段（`prefix`/`version`/`files`，文件项可带 `platform`/`members` 等元数据）与完整示例见 [reference/prebuild.example.json](../skills/qiniu-prebuild/reference/prebuild.example.json)；CI 片段、构建期消费与回读验证见 Skill。工具不替代发布根目录的 `.github/scripts/sync_qiniu.py`。

### Gitee 镜像

Gitee 的 Pull 镜像是官方支持的「GitHub → Gitee」路径（分支、标签、提交），不是 GitHub 反向推送：
在 Gitee 仓库的「管理 → 仓库镜像管理」里添加 Pull 镜像，选 GitHub 仓库和带 `repo` 权限的 GitHub
token，自动或手动都可以。

发布流程在 `publish` job 的目录提交之后调用 Gitee 的
`POST /api/v5/repos/<owner>/<repo>/remote_mirror/pull`，让 Gitee 立刻拉一次：

- 仓库 secret `GITEE_TOKEN`：Gitee 私人令牌，至少带 `projects` 权限；没配时这一步只打 notice 并跳过，
  不影响发布。
- 仓库 variable `GITEE_REPO`：可选，默认 `webxxxxx/plugins`。
- 只对配置了 Pull 镜像的 Gitee 仓库有效；普通导入仓库没有这个 endpoint，返回失败只打 warning，
  不会把发布判失败。那种仓库要先在 Gitee 里补一个 Pull 镜像，或改成 GitHub Actions 直接
  `git push` 到 Gitee（需要额外的写权限与完整历史）。
- 镜像同步是异步的，`index.json` 在请求返回后几秒到几十秒才更新。

也可以不用 workflow，改在 GitHub 仓库 Settings → Webhooks 加一条 push webhook，Payload URL 用
`https://gitee.com/api/v5/repos/webxxxxx/plugins/remote_mirror/pull?access_token=<token>`。两种方式
二选一即可；都配会多拉一次，没有副作用。

注意 Gitee 镜像只同步 Git 数据，**不同步 GitHub Release 附件**；`.spk` 仍然不在 Gitee 上，
包下载继续走目录里的 `url`（GitHub）或七牛镜像。

### svcd 单独发版怎么办

本仓库打 tag 时会顺带把 svcd 的最新稳定版一起镜像。但 `plugin-manager` 自己发版**不会**通知这里，
`index.json` 里的 svcd 会停在上一次本仓库发布时的版本——而商店在 `catalog_source = qiniu` 时优先读镜像，
所以它会一直看到旧版，日志里也没有异常。

`.github/workflows/mirror.yml` 补了这一环，由 `plugin-manager` 的发布流程触发：

- 它的 `release.yml` 在 `publish` 成功、且 tag 不是预发布之后，把自己刚发布的 tag 用
  `repository_dispatch`（`event_type: svcd-released`，payload 带 `tag`）送到本仓库；
- 本仓库收到后只同步 svcd：旧归档进 `history/svcd-<tag>/`，其它包原地不动，`index.json` 按桶的实际内容重写，然后刷 CDN；
- 镜像已经是那版（比如本仓库刚发过一次）就直接退出，不碰桶；
- 手动重跑：Actions 页面 Run workflow，或 `gh workflow run mirror.yml`；没有 payload 时退回「最新稳定版」。

对方仓库需要一个 `PLUGINS_MIRROR_TOKEN`：能在 `webxxxxx/plugins` 上创建 dispatch 的 token（fine-grained 给 Contents: read and write，classic 用 `repo`）。没配时它只打 `::warning::`，镜像会等本仓库下一次发布追上。
它和发布流程里的 `qiniu` job 共用 `concurrency: qiniu-mirror`，因为 `index.json` 是读-改-写，两个写入者不能重叠。

### CI 平台覆盖

每个插件的 `.plugin.json` 可以写 `ci.platforms` 覆盖发布矩阵；不写就按 `platforms` 全量构建。meow 的 Linux musl 目标用 musl cross 工具链编译 BoringSSL。

这个字段只有**一份**实现：`plugin-tools` 读它（`build` 与 `units`），`tools/pack.sh` 与
`tools/ci/matrix.py` 都不再自己解析 `.plugin.json`——`pack.sh` 直接调
`plugin-tools units`（平台、设备、产物名一次给全），CI 矩阵跑在任何构建之前、只能自己算，
所以 `tools/ci/test_units.py` 会把它和 `units` 的输出比一遍，两边漂了就红。
