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
