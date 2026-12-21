---
id: 12-12-errors
title: "12: 提交失败按项标红（结构化 errors → 草稿项）"
status: closed
labels: [ready-for-agent]
blocked_by: [6, 11]
part_of: pdf-edit-web-ui/spec
---

# 12: 提交失败按项标红（结构化 errors → 草稿项）

**What to build:** 把结构化的 `errors[]` 按 `kind` + 项下标（+ 目标 id）映射回对应草稿项，在页面上**标红到那一条**并显示 `message`；无法映射的错误列在顶部。逐条显示缺字、越界、互斥等具体原因。

**Blocked by:** 06（结构化 errors）、11（保存流程）—— 都已 closed

**Status:** done —— `e63ba0f`（实现）+ `7f2d8eb`（两轴评审收口）；`cargo test --offline` **128 passed**（127 → 128：`tests::ui` 1 条）

**验收**
- [x] 每条失败都能落在对应的草稿项上（文字 / 表单 / 图片三类各测一条）—— 文字实测见下；**表单 / 图片两类目前没有草稿创建入口（票 10 仍 open）**，映射是同一张表（`OBJECT_KINDS[kind].editArray`）走一条通用路径，入库钉住的是「组名 == 插件 `ErrorKind::label()`」这条跨边界契约；这两类的端到端落地归票 10 + 票 13
- [x] 未匹配到草稿项的错误有兜底展示，不静默丢弃 —— 结构化但对不上草稿（下标越界且 id 也对不上 / 提交后那条草稿被移除）→ 顶部 `#commit-errors` 逐条列出；**整批级**失败（参数校验、目标已存在、源过期…，插件给的是没有 `errors` 信封的纯文本）→ 由结论那行小字说原因（过 `explain`），不再在顶部重复一遍原文；烟测 `mixed-top` / `ghost-top` / `plain-top`
- [x] 标红后草稿内容保留、可原地改再提交 —— 失败时草稿 2 条原样在、`inspect` 0 次、`download` 0 次；点草稿行回填编辑栏，改完那条标红清掉、结论小字跟着重算，再提交成功才清草稿（烟测 `mixed-drafts-kept` / `mixed-no-inspect` / `editbar-prefill` / `after-edit-row1-bad` / `after-edit-note` / `ok-drafts`）
- [x] 「整批不写盘」时页面明确告知没有写入任何文件 —— 结论行固定「提交失败：没有写入任何文件，源与草稿都没动。」（`failCommit`），`isError` 时才走；「已返回成功但页面接不上」仍是另一条路径（`commitUnfinished`），不说这句

**落地**

- `package/payload/web/pdf-edit.mjs`：
  - `parseCommitErrors()` → `{structured, errors}`：有 `{"errors":[…]}` 信封就是逐项错误（`kind` / `index` / `id?` / `message`），否则整批级一条；每条 `message` 都在这里过一次 `explain`，免得顶部是原文、结论是译文。
  - `draftForError(error, submitted)`：按 `kind` 取**提交时**的草稿快照 `submitted[kind]`、用 `index` 定位，`id` 交叉核对（下标那条 id 不符或越界 → 退一步按 id 在这一组里找）。
  - `draftArgs(drafts)` → `{args, submitted}`：拼入参与记快照都在这一处，入参数组顺序与快照顺序不可能漂。
  - `placeCommitErrors()` 三条落点：挂在 `draft.errors`（草稿行 + 叠框 + 对象清单标红） / 进 `state.unmappedErrors`（顶部兜底） / 进 `state.fatalError`（整批级，只进结论小字）；回填前用 `state.drafts.includes(draft)` 复核，飞行中被移除的草稿退回兜底。
  - `failureNoteOf()` 现算小字（还挂着几条标红就报几条），`refreshFailureNote()` 在改 / 移除草稿后重算；`state.noteIsFailure` 记住这行小字是不是按失败落点算的。
  - `markSuffix(kind, id)`：叠框与对象清单共用的 class 后缀（`on` / `bad`）。
  - `failCommit(message, submitted)` 改收提交快照；`commit()` 把快照传下去（原来那一个 `submitted`（条数）改名 `draftCount`）。
- `package/payload/web/index.html`：顶部新增 `<div class="notice commit-errors" id="commit-errors" hidden>`（兜底列表区，在 `#write-root-warn` 下面）。
- `package/payload/web/pdf-edit.css`：`.commit-errors`（`strong` / `ul` / `li`）、`.draft-row.bad`、`.draft-error`（与 `.draft-why` 合写）、`.box:not(.on).bad`、`.row:not(.on).bad` —— 选中态的配色不被标红压掉。
- `src/tests/ui.rs`：`page_maps_structured_edit_errors_back_to_drafts` —— 页面的 `editArray` 三名 == 插件 `ErrorKind::label()` 三名；`submitted[error.kind]` + `error.index`（按提交时快照定位）；`draft.errors` / `unmappedErrors` 两条落点；`#commit-errors` 在 html 里。
- `docs/adr/0002-web-ui.md`：状态行同步到票 12；契约清单 ⑥ 补落地口径（按提交时快照映射、兜底在顶部、整批级只进结论，表单/图片草稿归票 10、DOM 回归归票 13）。
- 验证：`cargo test --offline` **128 passed / 0 failed**；`cargo fmt --check` 干净；`node --check` 过；不入库的 headless Edge 烟测 `%TEMP%\pdf-ui-smoke\smoke12.mjs` 逐条量过上面四条验收 + 三条边界（id 交叉核对、下标越界、参数校验纯文本）；票 09 / 11 的烟测复跑无回归。

**这一票主动扩的面（票面只要求标红到草稿项 + 顶部兜底）**：叠框与对象清单上同一对象也标红（定位用），以及结论小字按还挂着的落点现算（改完草稿不留一句过时的话）。

**评审带出的处置**

- Standards（0 硬违规 / 7 判断，处置 7）：
- 叠框与对象清单各拼一遍 class 后缀 → 抽 `markSuffix(kind, id)`。
- `paintDrafts(); paintErrorMarks();` 在四个调用点各写一遍，而 `clearDraftErrors()` 又既改状态又画 → `clearDraftErrors()` 只改状态，`paintErrorMarks()` 一次画全（含草稿清单）。
- 草稿行与顶部列表不过 `explain()`，同屏两种口径（顶部露机器短语） → 归一化时统一过 `explain`。
- `commit()` 里 `submitted`（条数）与「提交快照」重名 → 条数改名 `draftCount`。
- 提交快照存的是草稿活引用：飞行中点「移除」会把红字挂到已经不在清单里的草稿上，计数却还说「都标红在草稿清单里了」 → 回填前 `state.drafts.includes(draft)` 复核，不在就退回兜底。
- `.draft-error` 逐字复制 `.draft-why` 的四条声明 → 合写选择器。
- `commitNoteOf(counts, errors)` 里 `total` 与 `errors.length` 一份事实两处存 → 删掉计数返回，小字改由 `failureNoteOf()` 从当前落点现算。

- Spec（(a) 1 / (b) 1 / (c) 4，处置 6）：
- **最重（c1）**：整批级失败（目标已存在 / `[too_large]` / 源过期…）被塞进顶部那句「对不上任何草稿项（改完可再提交）」，顶部还露原文、和结论里的译文两口径，源过期时更与「请重新上传」正面冲突 → 拆成「结构化逐项」与「整批级」两路：整批级只进结论小字（过 `explain`），顶部只放结构化但对不上草稿的那些。
- **c2**：入库测试注释说钉了三件事、实际只有两个子串（删掉快照映射也全绿）→ 改成钉组名契约 + `submitted[error.kind]` + `draft.errors` / `unmappedErrors` 两条落点，注释如实写明「行为回归归票 13」。
- **c3**：改 / 移除带红的草稿后结论小字还停在一句过时的话上 → `failureNoteOf()` 现算 + `noteIsFailure` 标记 + `refreshFailureNote()`。
- **a1**：ADR ⑥ 写得像三类都验过 → 补归属（表单/图片草稿入口归票 10，三类端到端 DOM 回归归票 13）。
- **b1**：叠框 / 对象清单标红是票面之外主动加的定位辅助，且 `.box.bad` / `.row.bad` 与 `.box.on` / `.row.on` 同特异性、写在后面会压掉选中态配色 → 改 `:not(.on)`，并把「主动扩的面」记在上述小节。
- **c4**：`submitted` 重名 → 同 Standards。

- 保留未改（记录在案）：`commitBlocker` 拦下时不清上一轮的标红 —— 那些红字仍然准确，只是结论换成了「被闸门挡下」的那句。

**没做进本票的**：表单字段与图片的草稿创建入口（票 10，open）——它们那两类的映射分支至今只被通用路径覆盖，没被真实草稿跑过；入库的 headless 浏览器 DOM 回归（票 13：标红、保留草稿、原地改再提交这些**行为**目前只在一次性烟测里验过）。

见 `.scratch/pdf-edit-web-ui/spec.md`（User Stories 27；Implementation Decisions §草稿模型）。

## Comments

### comment 1

票 12 完成：`edit` 失败的结构化 `errors[]` 按 `kind` + `index`（+ `id` 交叉核对）指回**提交时**那条草稿标红（草稿行 + 叠框 + 对象清单），结构化但对不上草稿的列在页面顶部兜底，整批级纯文本原因只由结论那行小字说（过 `explain`）；草稿保留、可原地改再提交，结论固定写「没有写入任何文件」。commit `e63ba0f` + `7f2d8eb`，`cargo test --offline` 128 passed。

### comment 2

done —— commit `e63ba0f`（实现）+ `7f2d8eb`（两轴评审收口）；`cargo test --offline` **128 passed / 0 failed**（127 → 128）；`cargo fmt --check` 干净；`node --check` 过。分支 `feat/pdf-edit-spec-v1`。

**这一票的形状**：失败落点分三路 —— 挂在 `draft.errors`（标红到那一条）、`state.unmappedErrors`（顶部 `#commit-errors` 兜底）、`state.fatalError`（整批级纯文本，只进结论小字）。指回草稿靠的是**提交那一刻**的快照（`draftArgs()` 一并返回 `submitted[kind] = [草稿…]`，与入参数组同序），不是现在的草稿顺序；`id` 只用来交叉核对，对不上就退回兜底。

**验收①的现状（要说清）**：文字一类端到端实测过（失败回到 `edits[1]` → 只标红第二条）；**表单 / 图片此刻没有草稿创建入口（票 10 还 open）**，所以它们那条映射分支只被同一条通用路径覆盖、没被真实草稿跑过。入库钉住的是跨边界契约：页面的 `editArray` 三名 == 插件 `ErrorKind::label()` 三名（错一个就会把失败标到错误的草稿上）。这两类的端到端落地归票 10 + 票 13。

**两轴评审（并行只读子代理，固定点 `4f7fc52`）**

Standards（0 硬违规 / 7 判断，处置 7）：class 后缀抽 `markSuffix`；`clearDraftErrors` 只改状态、`paintErrorMarks` 一次画全；草稿行与顶部列表统一过 `explain`；`submitted`（条数）改名 `draftCount`；提交快照回填前 `state.drafts.includes()` 复核（飞行中移除的半条边界）；`.draft-error` 与 `.draft-why` 合写；`commitNoteOf` 的 `total` 删掉，小字改由 `failureNoteOf()` 现算。

Spec（(a) 1 / (b) 1 / (c) 4，处置 6）：
- **最重（c1）**：整批级失败（目标已存在 / `[too_large]` / 源过期）被顶着一句「对不上任何草稿项（改完可再提交）」，顶部露原文、结论是译文，源过期时还与「请重新上传」冲突 → 拆两路，整批级只进结论小字。
- **c2**：入库测试的自我声明强过断言（删掉快照映射也全绿）→ 改钉组名契约 + `submitted[error.kind]` + 两条落点，注释如实写明行为回归归票 13。
- **c3**：改 / 移除带红草稿后结论小字过时 → `failureNoteOf()` 现算 + `noteIsFailure` + `refreshFailureNote()`。
- **a1**：ADR ⑥ 写得像三类都验过 → 补归属；**b1**：`.box.bad` / `.row.bad` 压掉 `.on` 配色 → 改 `:not(.on)`，并记明叠框 / 清单标红是本票主动扩的定位辅助；**c4**：`submitted` 重名。

**保留未改（记录在案）**：`commitBlocker` 拦下时不清上一轮的标红（红字仍然准确）；表单 / 图片草稿的创建入口（票 10）；入库的 headless DOM 回归（票 13）。
