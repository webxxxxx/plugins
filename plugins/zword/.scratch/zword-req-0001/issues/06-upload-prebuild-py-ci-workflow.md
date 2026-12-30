---
id: 06-upload-prebuild-py-ci-workflow
title: 七牛镜像工具 upload_prebuild.py 与 CI 镜像 workflow
status: closed
labels: [ready-for-agent]
blocked_by: [5]
part_of: zword-req-0001/spec
---

# 七牛镜像工具 upload_prebuild.py 与 CI 镜像 workflow

**What to build:** 维护者能把上游那批归档一次上传到七牛 `prebuild/zword/<version>/` 并生成 `SHA256SUMS` 与 `manifest.json`，让上面的构建流水线在缺文件时就能从镜像拉到；没有 SDK 的环境也能先 `--dry-run` 看清要传什么。仓库 CI 里挂一条用现有 `QINIU_*` secrets 的镜像 workflow。

范围要点（细节以 `zword-req-0001/spec` 的「平台与打包」为准）：
- `scripts/upload_prebuild.py` 按 `prebuild/zword/<version>/` 布局上传归档，并写 `SHA256SUMS` 与 `manifest.json`；`--dry-run` 不需 SDK（不 import SDK），只打印计划。
- 上游文件、`SHA256SUMS` 的校验与 `prebuild.json` 里记录的摘要一致，避免镜像与清单漂移。
- 仓库 CI 增加镜像 workflow，复用现有 `QINIU_*` secrets；七牛域名不写死在仓库里。

**Blocked by:** 05「预编译 payload 流水线」（镜像布局与清单字段要和 `prebuild.json`/`prepare_payload.py` 对齐）

**Status:** ready-for-agent

- [ ] `upload_prebuild.py --dry-run` 在不装 SDK 的环境下成功执行并列出将要上传的对象与目标路径
- [ ] 上传后的布局是 `prebuild/zword/<version>/` 并生成 `SHA256SUMS` 与 `manifest.json`
- [ ] 脚本上传的归档摘要与 `prebuild.json` 记录的 SHA-256 一致（可由测试或干跑断言）
- [ ] CI 里有镜像 workflow，使用现有 `QINIU_*` secrets，仓库内不写死七牛域名
- [ ] 坏输入（缺文件、摘要不符）会失败退出并给出可操作错误信息

## Comments

### comment 1
<!-- deck:at_ms=1798651526776 -->

verified

### comment 2
<!-- deck:at_ms=1798651526776 -->

workbench verification: build_ok=true, tests_ok=true; 票据 6：七牛镜像工具 + CI 镜像 workflow 已完成。

交付：
- scripts/upload_prebuild.py：读根 prebuild.json，先打印上传计划（对象键 + 大小/摘要），再逐平台校验本地归档的大小与 SHA-256 必须与 prebuild.json 一致，然后生成 SHA256SUMS（`<sha256>  <archive>`，按归档名排序）与 manifest.json，按 `prebuild/zword/<version>/` 前缀上传（归档 → SHA256SUMS → manifest.json 最后写）。三种落地：--dry-run（不 import 七牛 SDK、不碰网络，除非另加 --fetch）、--out-dir（离线写同一套布局）、默认上传（QINIU_ACCESS_KEY/QINIU_SECRET_KEY/QINIU_BUCKET，SDK 惰性 import）。--dry-run 与 --out-dir 互斥。
- .github/workflows/mirror-prebuild.yml：workflow_dispatch（带 dry_run 输入）+ master 上改 prebuild.json/脚本时触发；跑脚本自测 → --fetch --dry-run 校验 → pip install 'qiniu<8' 后上传 → 用 prepare_payload.py 从镜像回读四个平台证明能拉到。secrets 走 QINIU_ACCESS_KEY/SECRET_KEY/BUCKET/DOMAIN（域名只经 secrets 传入，仓库内无七牛域名字面量）。
- 同步抽出 prepare_payload.py 的共用 helper（download_to/DownloadError、manifest_header、ensure_safe_stdio），两个脚本共用一份下载与清单对齐定义；测试夹具抽到 scripts/test_support.py，两个测试文件共用。
- README 增加「镜像到七牛」小节，.gitignore 忽略 __pycache__。

验证：
- `python -m unittest discover -s scripts -p 'test_*.py'` → Ran 35 tests OK（prepare_payload 15 + upload_prebuild 20；后者含干跑不 import 毒 qiniu、缺归档/摘要不符/大小不符/互斥参数/凭据缺失/SDK 缺失/SDK 异常/上传失败的文案与退出码、--out-dir 落盘布局、假 qiniu SDK 断言上传键序、--fetch 补下与坏缓存重下、workflow secrets 与全仓无七牛域名扫描）。
- `python -m py_compile` 全部脚本通过；workflow YAML 经 yaml.safe_load 解析正常（7 steps）。
- 手工干跑实证：空 dist 下先打印四个平台的 `prebuild/zword/0.2.6/<archive>`、SHA256SUMS、manifest.json 计划再失败退出；备齐归档时退出码 0。
- 本票只改 Python 脚本/CI/文档，未动 src/、Cargo、webxui/ 与 .scratch 里的 requirement/spec；prepare_payload.py 重构后其 15 个既有测试仍全绿（未跑 cargo/pnpm 全量构建，因本次未触碰 Rust 与前端壳）。

code-review（Standards + Spec 双轴子代理）：无硬性标准违规；已修的计划先打印、镜像清单自足（带 mirror 模板/docs/members）、--dry-run 与 --out-dir 互斥、--fetch 遇坏缓存重下、SDK 异常不冒 traceback、CI push 限 master 并加上传后回读验证、抽出共用 helper 与测试夹具、README/测试的措辞与死代码清理。保留 --fetch 与 --out-dir：前者是 CI 在仓库不含归档时取归档的唯一途径（releaseUrl 来自 prebuild.json，非镜像域名），后者让镜像布局与字段可离线断言。

