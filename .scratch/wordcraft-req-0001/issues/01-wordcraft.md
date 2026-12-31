---
id: 01-wordcraft
title: WordCraft
status: closed
labels: [ready-for-agent]
blocked_by: []
part_of: wordcraft-req-0001/spec
---

# WordCraft

把WordCraft打包成标准的spk插件，提供全部的能力，方便agent调用，可以把prebuild包上传qiniu参考\skills\qiniu-prebuild，打包时从qiniu下载；把webasm做为ui入口,与GridCraft类似

## Comments

### comment 1
<!-- deck:at_ms=1798744472111 -->

verified

### comment 2
<!-- deck:at_ms=1798744472111 -->

workbench verification: build_ok=true, tests_ok=true; WordCraft 打包成标准 spk 插件（built: out/wordcraft.exe 1.1MB，无编译告警）。

交付：
- 能力面 24 项：ping/state/bootstrap（SDK）+ tools/call/batch + 18 个上游同名薄封装（list_commands, execute, insert_table, new_document, open_document, save_document, type_text, select_text, get_text, inspect_document, render_page, list_documents, parity, agent_folders, screenshot, click, key, ui_inspect）。上游 v0.22.0 的 MCP 工具面是 19 个，其 batch 与插件 batch 同名故不做薄封装（仍可用 call {tool:"batch"} 调）。
- src/：Rust 桥（bridge/session/cli/config/roots/state/blob/plugin），MCP stdio 会话常驻、只读重试/写不重试/超时不重试、读写根边界、超 900KiB 结果与 PNG 走 $blobPath、state /recent 记最近文档。会话固定带 mcp --headless --automation-read-root <读根> --automation-write-root <写根>（上游 v0.22.0 缺根 exits 2）。
- 自带 UI：manifest ui.type=web、ui.entry=index.html → package/payload/web/index.html；build.sh 先跑 scripts/prepare_payload.py 取回并摊平上游 wordcraft-web-0.22.0.zip，无 pages/*.svelte 时跳过 Vite 但不删 payload/web。
- prebuild/七牛：prebuild.json 钉 v0.22.0 的 sha256（取自上游 SHA256SUMS.txt，size 可选，--pin 可补）；scripts/qiniu_prebuild.py（qiniu-prebuild 技能副本）+ scripts/prebuild_mirror.py（从 prebuild.json 反推上传清单，prebuild/wordcraft/<version>/，版本目录不可变，上传后回读校验）；.github/workflows/wordcraft-prebuild.yml；WORDCRAFT_PREBUILD_BASE 镜像基址，缺失时显式打印回退到上游 release。
- 文档：README（能力表/配置/边界/构建/镜像）、GLOSSARY.md、docs/adr/0001、docs/acceptance-0.1.0.md、package/NOTICE-wordcraft.md。

验证：cargo test 66 passed / 0 failed（src 单测 12 + cli_lookup 8 + manifest_contract 7 + mcp_bridge 13 + state_contract 15 + wrappers_contract 11）；python -m unittest discover -s scripts/tests 63 passed；WORDCRAFT_SKIP_PREBUILD=1 sh build.sh wordcraft 0.1.0 x86_64-pc-windows-msvc 成功产出 out/wordcraft.exe 与 package/payload/web/index.html 提示页。

未能在本环境验证（已写进 docs/acceptance-0.1.0.md）：上游 release 资产下载被阻断（release-assets.githubusercontent.com 连接被拒，curl exit 7），且无 QINIU_* 凭据 —— 所以未真实下载 web zip/wordcraft-cli、未上传七牛镜像；package/payload/web/index.html 目前是 WORDCRAFT_SKIP_PREBUILD=1 的提示页，需在有网络与凭据的环境跑 sh build.sh 与 python scripts/prebuild_mirror.py upload 补齐。

