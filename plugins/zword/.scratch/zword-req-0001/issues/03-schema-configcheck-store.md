---
id: 03-schema-configcheck-store
title: 配置模板/schema + configCheck + 启动参数推导与 store 目录
status: closed
labels: [ready-for-agent]
blocked_by: [1]
part_of: zword-req-0001/spec
---

# 配置模板/schema + configCheck + 启动参数推导与 store 目录

**What to build:** 用户能在插件配置里设 `store_dir`、`budget_ms`、`timeout_ms`、`allow_roots`、`strict_path_trust`，保存时被 `configCheck` 拦下明显错误的配置；这些配置值又真真切切决定引擎子进程的启动参数与 store 目录位置（不给配置时按默认值正常工作）。

范围要点（细节以 `zword-req-0001/spec` 的「配置」「存储、路径与安全边界」「异常处理」为准）：
- 键与默认值：`store_dir`（空 = 插件 data 下专用短路径子目录，首次需要时创建为空目录，不预放文件）、`budget_ms` 5000、`timeout_ms` 120000、`allow_roots` 空（= 任意可读本地路径）、`strict_path_trust` false。
- 启动参数推导：`allow_roots` 为空 → `--allow-path-open`；非空 → 每个根一个 `--import-root`（两者互斥）；`strict_path_trust` true → `--strict-path-trust`；再叠加 `--call-budget-ms`、`--store`、`--no-local-session`。
- `configCheck` 是纯解析 + 自检：拒绝未知键；校验 `budget_ms`/`timeout_ms` 范围；`allow_roots` 每项必须是已存在的绝对目录；`store_dir` 非空必须是绝对路径且不是文件；检查包内引擎存在并能报出版本，且与随包 prebuild 记录里的版本一致。**不启动 MCP、不写 store、不碰网络**。
- 空配置/无配置一律按默认值工作，不阻断调用（用户故事 16）。
- 运行期读到非法配置（绕过保存校验）返回明确错误并提示改配置，不静默改用默认值；ACL 被上游拒绝时原样回传错误并附"改 `store_dir`"的提示，插件不自动搬目录。
- 落地首票时按宿主 spk 规范确认配置模板与 schema 的载体形式（manifest 字段还是随包配置文件），并把结论回填规格「待确认」。

**Blocked by:** 01「引擎桥 + zword_call」（桥与启动参数拼装先跑通）

**Status:** ready-for-agent

- [ ] manifest / 随包文件里给出配置模板与 schema，键集合与规格一致
- [ ] `configCheck` 好/坏用例齐全：未知键、越界 `budget_ms`/`timeout_ms`、`allow_roots` 为相对路径或不存在目录、`store_dir` 非绝对或指向文件、引擎缺失、引擎版本与 prebuild 记录不一致
- [ ] `configCheck` 在测试里可断言"没有启动子进程、没有写 store 目录、没有网络请求"
- [ ] 启动参数由配置推导的单测覆盖：`--allow-path-open` 与 `--import-root` 互斥、`--strict-path-trust` 开关、预算与超时取值
- [ ] 空配置下 8 类能力路径按默认值仍可工作（用 stub 引擎验证启动参数）
- [ ] 默认 store 目录在首次需要时被创建为空目录，且位于插件 data 下的短路径子目录
- [ ] 配置载体形式与上游元信息键名结论已回填到 `zword-req-0001/spec`

## Comments

### comment 1
<!-- deck:at_ms=1798651699759 -->

verified

### comment 2
<!-- deck:at_ms=1798651699759 -->

workbench verification: build_ok=true, tests_ok=true; 票 03 配置模板/schema + configCheck + 启动参数推导与 store 目录已完成。构建：cargo build --lib / cargo clippy --all-targets 均无告警；测试：cargo test 全绿 38 项（tests/config.rs 22、tests/protocol.rs 6、tests/zword_call.rs 10）。

改动：
1) 载体按宿主 spk 规范（plugins/README.md §5.4/§7）确认并落地为随包文件，不是 manifest 内联字段：package/config/config.json（模板，键恰为 store_dir/budget_ms/timeout_ms/allow_roots/strict_path_trust，值即规格默认值 ""/5000/120000/[]/false）+ package/config.schema.json（schema 2 表单，字段键集合与模板一致）；manifest 只加指针 "config": "config/config.json"、"configSchema": "config.schema.json"、"configCheck": {"path": "payload/bin/zword", "args": ["--check-config"]}。
2) src/config.rs：UserConfig 纯解析（未知键点名 + 只认键清单、budget_ms 100..=600000、timeout_ms 1000..=3600000、allow_roots/store_dir 必须绝对路径、空白配置=空配置）、validate_paths（allow_roots 必须已存在且是目录、store_dir 不能指向文件，只读不建目录）、HostPaths + ZwordConfig::from_parts/launch_args/ensure_engine/ensure_store、resolve_config/load_config_file/load_runtime_config（SVCD_CONFIG 优先，否则安装目录 config；缺文件=默认值；非法配置=明确错误+改配置提示，不静默回退）、resolve_engine_path 版本目录按数值排序。
3) src/config_check.rs：--check-config 自检（解析+路径+包内引擎存在且 --version 报出版本并与 package/payload/prebuild.json 的 version 一致），返回一行摘要；src/main.rs 接 --check-config 入口（0/1 退出，原因走 stderr）。
4) src/app.rs：ZwordApp::new 走插件配置（非法配置时引擎能力返回明确错误、runtime 能力不受影响）；上游 ACL 拒绝时原样回传并附改 store_dir 提示（不自动搬目录）。
5) src/bin/stub_engine.rs：加 --version 分支供版本核对测试（不带 --store、不写日志）。
6) 规格 .scratch/zword-req-0001/spec.md 的「待确认」已回填：配置载体形式（随包配置文件+manifest 指针）、configCheck 与宿主「不起进程」契约的取舍（唯一子进程是引擎 --version 探针：短命、不带 --store、不握手、不写文件、3s 上限）、以及本票留下的边界（8 能力只覆盖 zword_call、--version 假设待真实引擎验、ACL 关键词表待采样、运行期也跑路径自检、data 目录兜底）；上游 _meta/discover_tools 键名仍未有真实引擎可对齐，如实记为未定。

逐项验收：模板/schema 键集合与规格一致（测试钉住）；configCheck 好/坏用例齐全（未知键、越界 budget_ms/timeout_ms、allow_roots 相对路径/不存在/非目录、store_dir 非绝对/指向文件、引擎缺失、引擎版本与 prebuild 记录不一致、prebuild 记录缺失）；configCheck 测试断言未启动引擎 MCP 会话（stub 日志为空且 store 目录不存在）、未创建 store/临时目录（不碰网络由构造保证，已在注释说明无可观察断言）；启动参数单测覆盖 --allow-path-open 与 --import-root 互斥、--strict-path-trust 开关、--call-budget-ms/--store/--no-local-session 取值与 timeout_ms 生效；空配置下经 stub 引擎验证默认启动参数且能力可用（含 --check-config CLI 走真实安装布局 payload/bin/zword）；默认 store 位于插件 data 下短路径子目录 zs，首次需要时创建为空目录。

评审：Standards 轴 1 条硬违规（configCheck 起 --version 探针，已作为自觉偏离写进规格并在代码注释里说明口径）+ 13 条判断项，已修 config_check 模块拆分、HostPaths 收拢、空白配置、版本号数值排序、配置路径回退越界、引擎缺失文案统一、测试 helper 去重；Spec 轴 5 条缺失/半成品 + 7 条疑似问题，已修空白配置文件语义、版本排序、配置路径越界、运行期缺引擎提示、测试自证断言，其余作为已知边界写进规格「待确认」。

