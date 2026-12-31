---
id: 11-qiniu-prebuild-ui
title: qiniu上未上传prebuild,而且安装后没有ui入口
status: closed
type: bug
labels: [needs-triage, bug]
blocked_by: []
---

# qiniu上未上传prebuild,而且安装后没有ui入口

## Comments

### comment 1
<!-- deck:at_ms=1798741943330 -->

verified

### comment 2
<!-- deck:at_ms=1798741943330 -->

workbench verification: build_ok=true, tests_ok=true; 两份根因都收口。（一）安装后没有 UI 入口：0.1.0 的 manifest ui 声明写成 {type:'static', entry:'payload/web/index.html'}；宿主只把 web/gui 当可打开页面类型、且 ui.entry 相对 payload/web/ 解析（会拼成 payload/web/payload/web/index.html）。改成标准模板（plugin-tools template --ui web）的 {type:'web', entry:'index.html'}，payload/web 树/modes/29 capabilities/icons 未动，版本 0.1.1（Cargo.toml/Cargo.lock 同步）；先红后绿：tests/manifest_contract.rs 改/加 4 条钉住宿主约定（ui.type ∈ {web,gui} 且为 web、ui.entry 不带目录前缀、拼接后正好 payload/web/index.html），scripts/tests/test_docs_contract.py 新增 SelfHostedUiDeclarationTest 钉 manifest + README；README/GLOSSARY/ADR/acceptance/changelog 同步。（二）qiniu 未上传 prebuild：按用户给的 Secret core 组 qiniu（ak/sk/bucket=svcd-packages/domain）真传了一次 —— python scripts/prebuild_mirror.py upload --domain http://spk.webx.xin（SDK qiniu 7.18.0，版本目录原先不存在，7 个对象一次写入），随后 verify --domain http://spk.webx.xin 输出“回读校验通过：7 个对象的 size 与 sha256 与 manifest.json / SHA256SUMS 一致”；HEAD 实测 7 个 key 字节数齐全（web zip 14 452 431、windows cli 63 113 797、linux cli 63 805 153、macos cli 21 049 868、SHA256SUMS.txt 5 076、SHA256SUMS 490、manifest.json 1 428）；再清掉 .cache/prebuild 后带 GRIDCRAFT_PREBUILD_BASE=http://spk.webx.xin 跑 prepare_payload.py 验证镜像命中路径（日志逐字 prebuild fetched from qiniu mirror: …/prebuild/gridcraft/v0.20.0/… 两项均 verified，payload 落位成功，不再回退 GitHub release）。附注事实：https://spk.webx.xin 在严格校验下报 CERTIFICATE_VERIFY_FAILED: EE certificate key too weak，故用 http 基址（要 https 需在七牛 CDN 侧绑可信证书），已写进 README 与验收记录；凭据与域名仍未进仓库（含凭据的临时 runner 脚本已删，RepoHygieneTest 通过）。验证：cargo test 115 passed、cargo build 无 warning、python -m unittest discover -s scripts/tests -p 'test_*.py' 64 passed、plugin-tools check dist/gridcraft-0.1.1-x86_64-pc-windows-msvc.spk ok:true（17 files、29 capabilities、warnings []）。发布：webxui.publish_workspace 任务 bg-1798741231244-2 completed，gridcraft-0.1.1-x86_64-pc-windows-msvc.spk 67 352 576 B 已签名进 catalog（sha256 fc1994e994a66ffc531f5ab53df991f5233ab381e5b38e98288b7a8c0648571b），releases/0.1.1.json 与 .webxui/project.json 已入库。提交：35ae88b（修 ui 声明+测试+文档）、e427c86（0.1.1 发布记录）、2d0dd9d（镜像上传与回读证据）。

