---
id: 08-zword-mcp-8-build-check-install-start-stop
title: 真机端到端验收补验：真 zword-mcp 二进制 8 能力调用 + 宿主 build/check/install/start/stop 与上游对齐项核对
status: closed
labels: [ready-for-agent]
blocked_by: []
part_of: zword-req-0001/spec
---

# 真机端到端验收补验：真 zword-mcp 二进制 8 能力调用 + 宿主 build/check/install/start/stop 与上游对齐项核对

**Why（完成核对发现的验收缺口）**

规格 `zword-req-0001/spec` 的「验收标准」有一条硬判据至今**没有任何执行证据**：

> 本机 `install`/`start`/`status` 正常；8 个能力各至少用真实引擎成功调用一次，返回体是引擎原始 JSON（`status`/`binary_id`/`next_offset`/`next_call` 等字段未被改写）。

以及同节的：

> `plugin-tools build`（等价 `build.sh`）成功、`plugin-tools check` 退出码 0；`webxui/` 前端壳仍构建成功并产出 `package/payload/web`。

现状证据（都已读回，不是推测）：

- 票 7 评语「受限项」：「本环境无 pnpm、上游引擎归档不可达，build.sh 的 Vite 前端壳构建到 `package/payload/web` + prepare_payload 拉预编译引擎、宿主 plugin-tools build/check、真机 install 与真实 zword-mcp 二进制的端到端验收未执行，端到端证据来自 stub 引擎替身。」
- README 有专门一节「尚未验证（等真实引擎到位）」，列了 7 条取自上游源码/文档、**必须真机采样才能证真**的假设（其中几条一旦不成立就会直接打到验收判据）。
- 票 5 评语却写「本机实测 `sh build.sh zword 0.1.0 x86_64-pc-windows-msvc` 退出码 0（Vite + cargo + payload 三步），`package/payload/bin/zword-mcp.exe --version` 报 `zword-mcp 0.2.6`」——与票 7「无 pnpm、归档不可达」的陈述互相矛盾。两条评语来自不同会话，但都已被记为「verified」，验收记录对环境可行性的说法不一致，必须用一次真实执行消除歧义。

除这一条外，其余验收判据（manifest 11 个能力与 `ParallelPlugin::CAPABILITIES` 一一对应、4 个精选能力 `effect=write`/`zword_tools`+`list_store` `effect=read`/`store_clear` `effect=write`、`.plugin.json platforms` 恰为 4 个、`webxui/pages/` 无新增文件、未新增前端依赖或 CSS 框架、`tables: []`/`flows: []`、README 覆盖全部文档条目、stub 引擎下的错参/黑名单/blob/超时/自愈/无残留进程/stdout 仅协议帧）在本次核对中都已按实现证据确认。

**What to build（补验，不需要新功能；发现真缺陷就回原实施票修）**

1. 完整打包：`sh build.sh zword 0.1.0 <平台>`（含 Vite 前端壳构建产出 `package/payload/web` + `cargo build --release` + `scripts/prepare_payload.py` 拉预编译引擎）成功；宿主 `plugin-tools build` 成功、`plugin-tools check` 退出码 0。把命令与输出摘要写进评语。
2. 真机生命周期：本机宿主 `plugin install` → `start` → `status` → `stop` 全通；`stop` 后系统里无残留 `zword-mcp` 子进程；手工杀掉子进程后下一次能力调用自愈成功。
3. 真机能力面：用**包内真实 `zword-mcp`** 二进制把 8 个能力各成功调用至少一次（含 `find_function` → `decompile` → `callers` 主链路），断言返回体是引擎原始 JSON（`status`/`binary_id`/`next_offset`/`next_call` 逐字未被改写）、`status:"preparing"` 原样透传不当错误、错参（未知工具、非法 `arguments`、`zword_tools` 未命中）返回 `isError` 且进程不崩溃、黑名单命中返回说明且未发起上游调用。
4. 真机对齐核对（逐条与真机输出比对，并把结论回填 `.scratch/zword-req-0001/spec.md` 的「待确认 → 对齐结论」）：
   - 4 个精选能力的 manifest `inputSchema` 与真机 `tools/list` 逐字比对（不一致就按上游改 manifest）。
   - `initialize` 结果的 `serverInfo` / `instructions` / `_meta`（键 `zword/launch`）与真机逐字比对。
   - `zword_tools` 与真机 `discover_tools`（`--tools compact` 会话）输出并排比对（`status`/`next`/`next_call` 是插件按上游规则算的）。
   - 引擎 `--version` 是否可用且输出第一个 `X.Y.Z` 就是版本；不支持就把 `configCheck` 的版本核对换成「随包 `prebuild.json` 的 `bin.sha256` 与引擎文件实际摘要比对」（规格已写明这条替代方案，不改规格语义）。
   - sweep 产物是否确实在 store 根一层、名字以 `sweep` 起头（否则 `store_clear` 默认清理删不到，要按上游真实布局改）。
   - `list_store` 的参数名（`offset`/`limit`）与 `readOnlyHint` 取值（manifest `effect: read`）。
   - 上游 ACL 拒绝文案采样，对齐 `with_store_hint` 的关键词表。
   - 真机 `tools/list` 是否分页（v0.2.6 不分页；若分页要给 `zword_tools` 补 `nextCursor` 循环）。
5. 产物干净度复核：`package/` 无 `src/`、`target/`、`node_modules/`；引擎二进制落在 `package/payload/bin/` 且未进版本库（`git status` 干净）。

**顺手可修（不单独建票）**：`src/app.rs` 的 `deny_reason("show_in_gui")` 文案仍写「（headerless，无 GUI）」，而规格复核修订第 2、4 条已弃用 headerless 措辞（改为「不新增页面/前端改动」）。属文案层面的表述漂移，不影响验收判据，在本票里一并改掉即可。

**Done 判据**：上面 1–5 的执行证据（命令、输出摘要、比对结论）写进本票评语，并回填规格「待确认」；届时规格才具备关闭条件。本票不新增功能，不新建页面，不改 `webxui/pages/*.svelte`，不动 `webxui/` 既有文件，不新增前端依赖或 CSS 框架。

## Comments

### comment 1
<!-- deck:at_ms=1798653651708 -->

verified

### comment 2
<!-- deck:at_ms=1798653651708 -->

workbench verification: build_ok=true, tests_ok=true; 真机端到端验收补验（上游 zword-mcp 0.2.6 真机二进制）。环境真相：GitHub release 资产 release-assets.githubusercontent.com 不可达，但用 prepare_payload.py 的 --base-url 走可达镜像把归档按 prebuild.json 的 SHA-256/大小校验后拉了下来（sha256 11d00162… 校验通过），引擎落 package/payload/bin/zword-mcp.exe（66043904 字节，sha256 166d3916…，--version 报 zword-mcp 0.2.6 (commit 9c99967111a8, x86_64-pc-windows-msvc)）；票 5 与票 7 的矛盾因此解开——工具链在机器上但在 PATH 外（cargo 在 D:\soft\rust\cargo\bin，pnpm 在 D:\soft\npm，rustup 需 RUSTUP_HOME/CARGO_HOME），补上 PATH 后 build.sh 与真机验收都能跑。

1) 完整打包：sh build.sh zword 0.1.0 x86_64-pc-windows-msvc 退出 0（pnpm install + vite build 出 dist/index.html+assets → package/payload/web；cargo build --release --target 出 out/zword.exe 1138176 字节；prepare_payload 命中缓存 .cache/prebuild/ 不重下，落 7 个随包合规文件 + payload/prebuild.json）。宿主侧等价两步：plugin bundle --unsigned --platform x86_64-pc-windows-msvc --exec out/zword.exe（在干净暂存目录里打，工程目录含 target/ 或 node_modules/ 会因硬链接被拒）退出 0，产出 71.3 MB .spk；plugin verify --json 退出 0 且 ok:true、files 312、platform x86_64-pc-windows-msvc、version 0.1.0。宿主工具 template.build 在本机跑不起来（它的 PATH 无 pnpm/cargo，build.sh 第一步即退出 1），已记为环境事实，未改 build.sh。

2) 宿主生命周期：plugin install <spk> 退出 0 → where zword installed:true 0.1.0 → status=stopped → plugin start zword 退出 0（pid 5188，ready_since 落上）→ status=state running → plugin stop zword 退出 0、last_exit 0；随后 Get-Process zword-mcp,zword 无输出（无残留子进程）；安装目录 payload 里 bin/{zword,zword-mcp.exe}、third-party、web、prebuild.json 齐全；最后 uninstall --purge 收尾，机器状态复原。

3) 真机能力面（新增 tests/real_engine.rs，随包真机引擎在位才跑、不在则打印 skip）：装机形态 + 宿主协议帧跑完 8 个能力，find_function(FlsAlloc)→decompile(instruction_evidence/pseudocode)→callers(subject 原样)→find_string(next_offset 原样)→zword_tools(total=171、instructions、serverInfo、_meta zword/launch)→zword_call(metadata)→list_store(列到 binary)→store_clear；find_string 另与真机直连会话并排比对顶层键集合（除 prepared 外完全一致，next_offset 逐字相等）；真机 budget_ms:1 对 66MB 引擎文件返回 status:preparing + retry.tool 原样透传（非错误、不重启子进程）；错参（no_such_tool→tool not found、arguments 非对象、zword_tools 未命中、上游 unknown_argument 点名 offset）返回 isError 且 pid 前后不变；黑名单 patch_write 返回说明且引擎仍未启动；store_clear 先停子进程、删掉真机 store 根的 sweeps/、保留 objects，下一次调用换新 pid 重新拉起；taskkill 子进程后下一次能力调用自愈（新 pid）；stop 后跟踪 pid 在系统进程表里都不在了、stdout 全是协议帧。

4) 真机对齐逐条核对（结论已回填 .scratch/zword-req-0001/spec.md 的「待确认」并新增「对齐结论（08 票真机核对）」小节，README 的「尚未验证」整节换成「真机对齐结论（上游 v0.2.6 实测）」）：4 个精选能力 manifest inputSchema 与真机 tools/list 逐字相等、readOnlyHint=false→effect write；initialize 的 serverInfo/instructions(5312 字符)/_meta 唯一键 zword/launch(path_open=any_readable_file, call_budget_ms, max_output_bytes, idle_shutdown_secs) 与 zword_tools 目录带回归一；zword_tools 与真机 discover_tools(--tools compact) 并排：total/offset/next_offset/每页 name+summary+read_only_hint 逐个一致（上游不返回 limit 与 next_call，这两个是插件按上游规则算的）；--version 可用且第一个 X.Y.Z 就是版本→configCheck 保持版本探针（真机 --check-config 退出 0、engine_version=0.2.6）；sweep 产物确认在 store 根一层 sweeps/<binary_id>/<sweep_id>/…→默认清理删得掉；list_store 真机参数为 binary_id/limit/offset/path、readOnlyHint=true→effect read，其中 manifest 只声明了 limit/offset 属声明漂移，已按上游补齐 binary_id/path（不收紧 additionalProperties）；ACL 拒绝文案采样：工具级原文是 …failed the Windows access-control check…（不含 acl/icacls/access control），关键词表因此补 access-control 与 access list，真机复现该拒绝时 store_dir 提示会正确附加；tools/list 不分页（无 nextCursor，一次 171 个）。

5) 产物干净度：package/ 只有 manifest.json/config.schema.json/config/payload，无 src/target/node_modules；引擎与随包产物全在 .gitignore 内，git status 干净。

顺手可修：src/app.rs 的 deny_reason("show_in_gui") 文案已改为「桌面预览（zword-gui）不在本插件范围内：插件只内置 zword-mcp 引擎，不新增页面或前端改动」（弃用 headerless），并用 tests/zword_call.rs 钉住。

真机验收发现并修掉的一个真缺陷（code-review 双轴复核后再修）：with_store_hint 原先对整个错误文本（含 bridge 级失败拼接的引擎 stderr 尾部）匹配 ACL 关键词，引擎「父目录别的账户可改、但仍在继续」只在 stderr 提示的那段字节会让一次崩溃挂上改 store_dir 的误导提示；现在只匹配「插件自己的说明 + 上游工具级文本」（bridge.rs 抽出 ENGINE_STDERR_MARKER 常量），并加 tests/config.rs::bridge_failure_that_only_relays_engine_stderr_does_not_get_the_store_dir_hint 钉住（stub 的 crash 工具新增可选 stderr 文本参数）。评审还促使把 07 票 acceptance.rs 的宿主装配夹具抽到 tests/common/mod.rs（Installed/PluginProcess/reply_text/reply_error/host_env/kill_process + unique_suffix），两个端到端测试共用同一套协议客户端，只在「怎么观察引擎子进程」上不同。

验证：cargo test 全绿（store 单测 3、acceptance 4、capabilities 10、config 23、protocol 6、real_engine 3、store 16、zword_call 11 = 76）；python -m unittest discover -s scripts 35 项 OK；build.sh / bundle / verify 全部退出 0。本票未新增功能、未新建页面、未改 webxui/ 既有文件、未新增前端依赖或 CSS 框架（build 生成的 webxui/pnpm-lock.yaml 已删，不入库）。

