---
id: 02-qiniu-prebuild-qiniu-prebuild-skills-github-ci
title: 上传qiniu prebuild,完善qiniu_prebuild skills,若本地无法上传可使用github ci上传
status: open
type: bug
labels: [needs-triage, bug]
blocked_by: []
---

# 上传qiniu prebuild,完善qiniu_prebuild skills,若本地无法上传可使用github ci上传

## Comments

### comment 1
<!-- deck:at_ms=1798746908949 -->

workbench diagnosis:

> 已完成只读预检。下面是我查到的事实，它们直接决定这张票能否独立实施：
> 
> **票 1 已经完成的部分（这些都在仓库里）**
> - `prebuild.json` 已经固定了上游 v0.22.0 的 4 个资产名和 sha256（`sums_sha256` 也已固定，`size` 未固定）。
> - `scripts/prepare_payload.py` 负责取回、校验和落位，`scripts/prebuild_mirror.py` 负责从 `prebuild.json` 推导上传清单，并完成 `manifest`、`plan`、`local`、`upload`、`verify`、版本目录不可变检查及上传后的逐对象回读校验；`scripts/qiniu_prebuild.py` 与宿主技能里的通用工具**逐字节相同**（这两份文件只有 CRLF/LF 换行差异，逻辑没有差别）。
> - `.github/workflows/wordcraft-prebuild.yml` 已就绪：`dry-run` 任务无需凭据，`mirror` 任务从 `secrets.QINIU_*` 读取配置，并且只有在 `workflow_dispatch` 触发或 `main`、`master` 分支才会执行上传。
> - `docs/acceptance-0.1.0.md` 第 4 节自己写明：“七牛镜像**没有上传**，因为本机没有凭据，而且上游 release 不可达。”
> 
> **本环境实测的三个硬阻塞（都不在 agent 可自行解决的范围内）**
> 1. 凭据和域名：`QINIU_ACCESS_KEY`、`QINIU_SECRET_KEY`、`QINIU_BUCKET`、`QINIU_DOMAIN`、`WORDCRAFT_PREBUILD_BASE` 全部为 unset，仓库里也没有 `.cache/prebuild/v0.22.0/`，因此 `upload` 和 `verify` 没有可行输入。
> 2. 上游资产取不回来：`release-assets.githubusercontent.com` 的 DNS 解析结果是 `::1` 和 `127.0.0.1`（被 hosts 拦截或本地 DNS 拦截），`github.com` 的 release 链接 302 指向它就是失败；所以本机既跑不出 `prebuild_mirror.py plan`，也凑不出上传所需的字节。
> 3. GitHub CI 备用路径同样不通：`git remote -v` 输出为空（这个仓库没有配置远端），既不能 push，也不能触发 workflow，更读取不到 `secrets.QINIU_*`。
> 
> **第三件事超出本工作区**
> `skills/qiniu-prebuild` 的实体在 `D:\learn\harmess_workspace\plugins\skills\qiniu-prebuild`，属于宿主插件仓（它自成一个 git 仓库），不在 WordCraft 项目工作区内；而当前是 read_write 模式，写入被限制在工作区内。而且“完善 skills”具体要补什么没有写明：候选是把它吸收进 WordCraft 已经实现的“版本目录不可变检查”和“上传后逐对象回读校验”，以及补上“无凭据时 CI 上传”的实际可执行步骤。这属于业务和范围决策。
> 
> 因此我没有改动任何标签，`needs-triage` 保持不变。需要你定一下推进方式：

### comment 2
<!-- deck:at_ms=1798747171912 -->

workbench diagnosis:

> 本轮我又复核了两点事实，它们决定实施时能否顺利执行：
> 
> - 脚本层测试（`python -B -m unittest discover -s scripts/tests`）**63 项全过**，仓库内与镜像、上传、回读相关的逻辑、workflow、README、验收记录都已就位，因此 `repo-side` 的可改动范围其实很窄，只剩两项：给 workflow 上传任务加“无 secrets 就跳过”的守卫，并让验收文档等真实上传后再更新。
> - 关键阻塞仍未解除：① `QINIU_ACCESS_KEY/SECRET_KEY/BUCKET/DOMAIN` 在运行环境里仍全为 `<unset>`；② 仓库里没有 `.cache/prebuild/v0.22.0/`，而且 `release-assets.githubusercontent.com` 在本机 DNS 被解析成 `127.0.0.1`，导致资产下载不下来；③ 当前会话仍是 `read_write`，而 `skills/qiniu-prebuild` 位于 `D:\learn\harmess_workspace\plugins\skills\`（工作区外），所以我无法写入该目录；另外，仓库中 `scripts/qiniu_prebuild.py` 与技能版只是同源副本，测试只检查本仓副本存在，**没有**跨仓库逐字节断言，跨仓库改动能通过测试。
> - 顺带发现一个待确认点：workflow 的 `mirror` 任务直接引用 `secrets.QINIU_*`；这些 secrets 未配置时，环境变量为空，该任务会失败退出，而不是“跳过”。这正落在“完善 skills 和工作流”的范围内。
> 
> 请确认就绪条件，确认后我再完成分诊并把标签切到 `ready-for-agent`：

