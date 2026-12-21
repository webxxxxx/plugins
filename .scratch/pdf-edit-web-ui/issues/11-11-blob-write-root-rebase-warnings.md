---
id: 11-11-blob-write-root-rebase-warnings
title: "11: 保存与另存（blob 下载 / write_root 落盘 / rebase / 计数与 warnings）"
status: closed
labels: [ready-for-agent]
blocked_by: [3, 9]
part_of: pdf-edit-web-ui/spec
---

# 11: 保存与另存（blob 下载 / write_root 落盘 / rebase / 计数与 warnings）

**What to build:** 提交与保存。「保存」= 一次 `edit`（`output: "blob"`）把全部草稿提交并把改好的 PDF 用 `downloadBlob` 下载回本机；「另存」= 一次 `edit`（`output: "file"` + `out` 填 `write_root` 相对路径）并把落盘路径回显在页面上。`write_root` 未配置时照写但页面顶部显式提示「另存可写到任意路径」。提交成功后：**源切到刚产出的文件**（下载场景换成返回的 `$blob`；另存场景换成 `write_root` 路径）、草稿清空、自动重新 `inspect` + 重新渲染；显示本次 `edits` / `fields` / `images` 计数与 `warnings`。源 blob 过期（2h TTL）时提示重新上传。

**Blocked by:** 03（`output: "blob"`）、09（草稿）—— 都已 closed

**Status:** done —— `4f6c53d`（实现）+ `ec2e8fb`（两轴评审收口）；`cargo test --offline` **127 passed**（124 → 127：`tests::output` 1 条 + `tests::manifest` 1 条 + `tests::ui` 1 条）

**验收**
- [x] 保存：一次 `edit` 调用（`output: "blob"`、草稿拼成 `edits`），随后 `downloadBlob` 拿到改好的 PDF —— `commit('save')`：`output = mode === 'save' ? 'blob' : 'file'`；烟测量到入参 `{path:{$blob:sha256:aaa…}, edits:[{id:'p0-t0',text:'Hallo'}], output:'blob'}`，随后 `downloadBlob('sha256:bbb…', 'demo.pdf')`。**`fields` / `images` 的草稿还没有创建入口**（票 10），`draftArgs()` 的映射已按票 10 的入参契约写好（`OBJECT_KINDS` 上每种对象自带 `editArray` / `editItem`）
- [x] 另存：`output: "file"` + `out` 相对路径，页面回显落盘路径；`write_root` 为空时顶部有提示 —— 烟测量到入参 `{…, output:'file', out:'sub/out.pdf'}`，结果区「已另存到 C:/w/root/sub/out.pdf，源已换成这个文件。」；`inspect` 回显 `write_root`（票 11 补的第八条契约），为 `null` 时顶部 `#write-root-warn` 显「插件的 write_root 未配置：另存可写到任意路径（没有边界保护）。」，配了就不显
- [x] 成功后源换成刚产出的文件（下一次保存不再重放旧草稿），草稿清空，视图按新快照刷新（新 `inspect` + 新渲染）—— 保存后 `inspect` / `render` 都换用新 `$blob`；另存后两者都换用磁盘路径（烟测 `saveas-inspect-after` / `saveas-render-after`）；草稿清空后下一次保存的 `edits` 只有新草稿（`save2-edit-args`）
- [x] 显示 `edits`/`fields`/`images` 计数与 `warnings` —— 另存路径：「本次提交：文字改写 1 处 · 字段 0 个 · 图片 0 张」+ `warnings` 逐条列表；**保存（blob）拿不到那六个字段**（票 03 的实测约束），页面在保存的结果里直说这件事并指路「另存」
- [x] 源 blob 失效时页面提示重新上传，不发出必然失败的调用 —— `isExpiredError` 认出后 `markSourceExpired()`：顶部 `#notice` 写「源文件已过期（blob 只有 2 小时有效）：请重新上传这份 PDF。」，两个提交按钮禁用，`sourceUsable()` 在 `commit` / `loadSnapshot` / `renderIntoCache` 三处挡住后续调用（烟测 `expired-no-more-edits="0"`）
- [x] 失败（`isError`）时不改源、不丢草稿 —— `failCommit()`：结果区「提交失败：没有写入任何文件，源与草稿都没动。」+ 原因；烟测 `fail-drafts-kept="1"`、`fail-inspect-unchanged="0"`

**落地**

- `package/payload/web/index.html`：顶部 `#write-root-warn`（`.notice.warn`）；右栏新增「保存与另存」卡（`#save-path` 相对路径 + `#save-overwrite` 覆盖勾选 + `#btn-save` / `#btn-save-as` + `#save-result` + `#save-warnings`）。
- `package/payload/web/pdf-edit.mjs`：
  - 源模型：`setSource({blob | path})` + `sourceArg()`（blob 走 `ui.blobArg`，另存产物走磁盘路径），`inspect` / `render` / `edit` 三处都从这里取；`loadSnapshot()` 读快照并作废渲染缓存、更新文件大小；`forgetDoc()` 清空视图。
  - 提交：`commit('save' | 'save-as')` → `finishSave`（`downloadBlob` + 切源） / `finishSaveAs`（`JSON.parse` 落盘结果 + 切源）→ `afterCommit()`（清草稿、收选中与编辑器、`reloadDoc()` 重新 inspect + 渲染）。
  - 失败分两路：`failCommit()`（`isError`：插件整批不写盘）与 `commitUnfinished()`（`edit` 已返回成功但页面接不上：不说「没有写入任何文件」）。
  - 页面闸门 `commitBlocker()`：有草稿过不了预检 → 拦下；没有草稿 → 拦下；源已是 `write_root` 下那份文件且另存路径留空 → 拦下（否则会指回它自己）。
  - 过期：`isExpiredError` / `EXPIRED_NOTE` / `markSourceExpired` / `sourceUsable`。
  - `write_root` 提示：`writeRootOf()`（只从快照读）+ `paintWriteRootWarn()`。
- `package/payload/web/pdf-edit.css`：`.notice.warn`、`.check-row`、`.save-result`（`.ok` / `.bad` / `.save-note`）、`.save-warnings`。
- `src/main.rs`：`inspect` 顶层回显 `write_root`（未配置 `null`）。
- `package/manifest.json`：`inspect.outputSchema` 加 `write_root`（`["string","null"]`，且进 `required`）+ 能力级 `desc` 提一句。
- `docs/specs/pdf-edit.md`：已落地接口节加 `write_root` 回显；已知缺口节补「保存（blob）拿不到计数与 warnings」与「另存后源的读回依赖 `read_root` 覆盖 `write_root`」。
- `docs/adr/0002-web-ui.md`：状态行同步到票 09 / 11；决策 4 补 `write_root` 回显与计数只显示在另存；契约清单补第八条。
- 测试：`tests::output::inspect_echoes_write_root_so_the_page_knows_whether_save_as_is_bounded`、`tests::manifest::manifest_inspect_declares_the_write_root_echo`、`tests::ui::page_save_and_save_as_match_the_edit_contract`。
- 验证：`cargo test --offline` **127 passed / 0 failed**；`cargo fmt` 干净；`node --check` 过；不入库的 headless Edge 烟测（`%TEMP%\pdf-ui-smoke\smoke11.mjs`，桩 `plugin-ui.mjs`）逐条量过上面 6 条验收 + 两条闸门（0 草稿 / 另存路径留空都不发调用）。票 08、09 的烟测复跑无回归。

**评审带出的处置**

- Standards（0 硬违规 / 10 判断，处置 8）：
- `openFile` 与 `reloadDoc` 各写一遍 `inspect` + `JSON.parse` + 写 `writeRoot` → 抽 `loadSnapshot()`；`reloadDoc` catch 里的清空是 `resetDoc` 的真子集 → 抽 `forgetDoc()`。
- `state.blobId` / `state.path` 的「只有一个非空」只写在注释里、四处成对赋值 → `setSource()`。
- `draftArgs()` 又开一次 `kind` 分支，且与 `OBJECT_KINDS` 的 `kind → field` 是同一份知识的两写 → 每种对象在 `OBJECT_KINDS` 上自带 `editArray` / `editItem`，`draftArgs()` 只按表拼。
- `commit(kind)` 的 `'download'` / `'file'` 两个取值异种词表 → 改成 `mode: 'save' | 'save-as'`，`output` 只在同一行映射一次。
- `afterCommit(statusLine)` 只有一个调用点、参数无自由度 → 去掉参数。
- `state.writeRoot` 是 `state.doc.write_root` 的第二份存储 → 删掉，改 `writeRootOf()` 现读。
- `tests::ui` 的 `script.contains("'file'")` 被 `$('file')` 顺便满足（断言空转）→ 改成在 `args.output = …` 那行上断言两种取值都在。
- `tests::ui` 自己再查一遍 manifest 的 `output` enum（重复 `tests::manifest` 已有用例）→ 只留页面这一端的断言。
- `write_root` 没进 `inspect.outputSchema.required` → 补上并在 manifest 用例里钉（判断项，采纳）。

- Spec（(a) 3 / (b) 1 / (c) 6，处置 6）：
- **最重（c1）**：`edit` 已经写盘成功、但页面后续处理抛错时会被 `failCommit` 报成「没有写入任何文件」并留着草稿与旧源（用户会二次写盘）→ 把「`isError` 判失败」与「成功但页面接不上」彻底分成 `failCommit` / `commitUnfinished` 两条路径，后者明说「提交已经返回成功，但页面没能把结果接上」。
- **c3**：预检只标红、提交照发（US23 说「预检拦下」）→ `commitBlocker()`：有草稿过不了预检就不发调用并说明要拆成两次提交。
- **c4**：0 条草稿也能提交；源已是 `write_root` 下那份文件时另存路径留空会指回它自己 → 同样在 `commitBlocker()` 里拦住，各自给明确原因。
- **c2**：另存后把已知的文件大小抹成 `null`（页面显示「大小 –」）→ `loadSnapshot()` 用新快照的 `bytes` 更新 `state.file.size`。
- **a1 / 判断 10**：`write_root` 恒返回却不在 `required` → 补进 `required` + 断言（与页项的 `width` / `height` / `rotate` 同一条纪律）。
- **a2**：ADR 0002 的状态行还写着「草稿 / 保存与另存仍按票往下走」→ 同步到票 09 / 11 已落地。
- **a3**：两条实测约束只进了 ADR，没进插件 specs 的已知缺口 → 补进 `docs/specs/pdf-edit.md` 的缺口列表。
- **c6**：`reloadDoc` 的 `inspect` 缺过期守卫 → 抽 `sourceUsable()`，`commit` / `loadSnapshot` / `renderIntoCache` 三处共用。
- **b1**：`inspect` 回显 `write_root` 是 spec 七条契约清单外的第八条 → 采纳并记进 ADR（页面没有别的办法知道「另存」有没有边界）。

**收口时自查抓到的一处**：抽出 `loadSnapshot()` 时把「清渲染缓存」落在了 `reloadDoc` 里而没跟着进 `loadSnapshot`，导致切源后 `showPage` 命中旧缓存、**不重新渲染**（烟测里 `save-render-after` 还是旧的 `$blob` 看出来的）；已把 `state.renders = new Map()` 挪进 `loadSnapshot()`，烟测复跑 `render-after` 跟着新源。

**没做进本票的**：保存（blob）的计数与 `warnings`（宿主不带出，见上；要两边都有得先扩 SDK）；失败的按项标红（票 12：现在失败只摊出 `errors[]` 的原文）；表单字段与图片的草稿及其入参（票 10）；入库的 headless DOM 回归（票 13 —— 本票的行为只在一次性烟测里验过）；`commitBlocker` 对预检的拦截是「不发调用 + 说原因」，不做自动拆分成两次提交。

见 `.scratch/pdf-edit-web-ui/spec.md`（User Stories 24–31；Implementation Decisions §页面结构与数据流）。

## Comments

### comment 1

票 11 完成：保存（`edit` blob 模式 + `downloadBlob`）/ 另存（file 模式 + `out` 相对路径 + 回显）、`write_root` 未配置时顶部提示、提交后切源 + 清草稿 + 重新 inspect 与渲染、另存路径显示计数与 warnings、源 blob 过期后不再发调用；`inspect` 顶层回显 `write_root`。commit `4f6c53d` + `ec2e8fb`，`cargo test --offline` 127 passed。

### comment 2

done —— commit `4f6c53d`（实现）+ `ec2e8fb`（两轴评审收口）；`cargo test --offline` **127 passed / 0 failed**（124 → 127）；`cargo fmt` 干净；`node --check` 过。分支 `feat/pdf-edit-spec-v1`。

**这一票的形状**：页面拿 `edit` 的两种 `output` 模式各走一条路 —— 保存 = blob + `downloadBlob`，另存 = file + `out` 相对路径。为了让页面知道「另存」有没有边界，`inspect` 顶层补了 `write_root` 回显（票 11 唯一的契约加项，记成 ADR 的第八条）。计数与 `warnings` 只在另存路径显示（blob 结果被宿主换成 `resource_link`，插件带不出那六个字段），保存的结果里直说这件事 —— spec 给的两条路里选的是「限定在另存路径」，不扩 SDK。

**两轴评审（并行只读子代理，固定点 `dc189c8`）**

Standards（0 硬违规 / 10 判断，处置 8）：
- `openFile` / `reloadDoc` 的 inspect 解析重复 → `loadSnapshot()`；`reloadDoc` catch 的清空是 `resetDoc` 子集 → `forgetDoc()`。
- `state.blobId` / `state.path` 的不变量只在注释里 → `setSource()`。
- `draftArgs()` 的 `kind` 分支与 `OBJECT_KINDS` 同源知识两写 → 每种对象自带 `editArray` / `editItem`。
- `commit(kind)` 的 `'download'` / `'file'` 异种词表 → `mode: 'save' | 'save-as'`；`afterCommit` 的无自由度参数去掉；`state.writeRoot` 这份副本删掉改现读。
- `tests::ui` 的 `'{mode}'` 断言被 `$('file')` 顺带满足（空转）→ 改成在 `args.output = …` 那一行上断言两种取值；顺带把重复的 manifest enum 断言交给 `tests::manifest`。

Spec（(a) 3 / (b) 1 / (c) 6，处置 6）：
- **最重（c1）**：`edit` 已写盘成功、页面接结果抛错时会被说成「没有写入任何文件」并留着草稿与旧源 → 分成 `failCommit` / `commitUnfinished` 两条路径。
- **c3**：预检只标红不拦提交（US23）→ `commitBlocker` 拦下并说明需拆两次提交。
- **c4**：0 草稿可提交、源为 `write_root` 文件时另存留空会指回自己 → 一并拦住。
- **c2**：另存后文件大小被抹成 `null` → 用新快照的 `bytes`。
- **a1 / 判断 10**：`write_root` 进 `inspect.outputSchema.required`；**a2**：ADR 状态行同步；**a3**：两条约束补进 specs 已知缺口；**c6**：`sourceUsable()` 统一过期守卫；**b1**：第八条契约采纳并记进 ADR。

**保留未改（记录在案）**：`draftArgs()` 里 `images[].path` 取草稿的 `blobId` 字段名是占位，等票 10 的草稿模型定下来再对齐（当前页面还没有图片草稿，那两支不可达）；预检拦截只「不发调用 + 说原因」，不自动拆成两次提交。
