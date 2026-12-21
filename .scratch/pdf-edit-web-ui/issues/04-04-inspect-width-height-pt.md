---
id: 04-04-inspect-width-height-pt
title: "04: inspect 每页加 width / height（pt）"
status: closed
labels: [ready-for-agent]
blocked_by: []
part_of: pdf-edit-web-ui/spec
---

# 04: inspect 每页加 width / height（pt）

**What to build:** `inspect` 的每页加 `width` / `height`（pt，与 `lines[]` / `fields[]` / `images[]` 的 `bbox` 同口径）。复用现有「CropBox → MediaBox → 沿 `/Parent` 继承」的页 box 逻辑，不另造一套。页面靠它把 `bbox`（pt）换算成渲染图上的百分比位置。

**Blocked by:** 无（可立即开工）

**Status:** done —— `9ff47ed`（实现）+ `04d5dec`（两轴评审收口）；`cargo test --offline` **106 passed**

**验收**
- [x] `pages[]` 每项新增 `width` / `height`（数字，pt），缺页 box 的页有确定行为（写明并测到）—— 缺页 box → **`null`**（键必须在、值必须是 null，不拿 0 或猜的尺寸糊弄）；三处写明：`manifest.json` 的 `width`/`height` description、`inspect.desc`、`docs/specs/pdf-edit.md`；用例 `inspect_reports_null_page_size_when_the_page_has_no_box`
- [x] 与 `bbox` 同口径：`bbox[0] + bbox[2] <= width`、`bbox[1] + bbox[3] <= height` 对常见语料成立 —— `page_box_of` → `images::page_box`（CropBox → MediaBox → 沿 `/Parent` 继承），与 `top_left_y` 同一个页 box；用例 `inspect_page_size_bounds_every_bbox`（text / image / form 三份语料 × lines/fields/images 全量落界）、`inspect_takes_page_size_from_the_same_box_as_the_bboxes`（`/CropBox` 盖过 `/MediaBox`；`/MediaBox` 只写在 `/Pages` 上照样继承）
- [x] manifest 的 `outputSchema` 与 `CAPABILITIES` 同步，drift 测试通过 —— `pages.items.properties.width/height` 声明 `["number","null"]` + description（pt、缺页 null、`/Rotate` 未归一化），并进 `pages.items.required`；能力名未变，`declared_capabilities_match_manifest` 照旧通过；新增 `manifest_inspect_output_schema_declares_page_size`
- [x] 原有 `inspect` 测试全绿 —— 101 → 106，全绿

**落地**

- `main.rs`：新增 `struct PageSize { width, height }` + `PageSize::of_box(页 box)`，`inspect` 的 `pages[].width/height` 与重排用的 `page_width()` 都从这一个类型出（评审发现「页宽 = `page[2] − page[0]`」原本有两份）；`page_size` 在 `editor.get_page` **之前**算好，所以页解析失败的页也照样带页尺寸。
- `manifest.json`：`inspect.outputSchema` 的 pages items 加 `width` / `height`（`type: ["number","null"]`，description 写明 pt / 缺页 box 为 null / `/Rotate` 未归一化），两者进 `required`；`inspect.desc` 补一句「页尺寸（每页带 width / height，pt，与 bbox 同一个页 box；页上没有页 box 时为 null）」。
- `docs/specs/pdf-edit.md`：Solution 第 1 条与 Implementation Decisions 的「已落地的对外接口」各补一条。

**评审带出的遗留（已记入 spec 已知缺口，待立票）**：`lines[].bbox` / `fields[].bbox` 的 x 是 PDF **绝对**坐标（没减页 box 左边界 `page[0]`），而 `images[].bbox` 减了。页 box 的 `x0 ≠ 0`（非零原点 `/CropBox`）时，`pages[].width/height` 与 `lines[]` / `fields[]` 的 bbox 不在同一个原点，叠框会整体右移 `x0`。票 04 只出页尺寸、不改既有 bbox 口径（改它会动现有对外输出）；修正连同语料测试单独立票，与 `/Rotate` 归一化同属一类。

见 `.scratch/pdf-edit-web-ui/spec.md`（Implementation Decisions §能力契约变更 第 2 条）。

## Comments

### comment 1

票 04 完成：inspect 每页新增 width/height（pt，与 bbox 同页 box，缺页 box 为 null），commit 9ff47ed + 04d5dec，cargo test 106 passed

### comment 2

done —— commit `9ff47ed`（实现）+ `04d5dec`（评审收口）；`cargo test --offline` **106 passed / 0 failed**（101 → 106）；`cargo fmt` 干净，无编译警告。分支 `feat/pdf-edit-spec-v1`。

**两轴评审（并行只读子代理）**

Standards（0 硬违规 / 判断 10 条，处置 6 条）：
- 最重一条：**页宽口径被判成两份** —— 新写的 `page[2] − page[0]` 与既有 `page_width()`（重排在用）重复，注释还自称「两处都走同一个页 box」。→ 抽出 `struct PageSize { width, height }` + `PageSize::of_box(页 box)`，`page_width()` 与 `inspect` 都调它；顺带解掉「`(f64, f64)` 元组被 `(w, _)` / `(_, h)` 拆两次」的 Data Clumps。
- `inspect.desc` 把继承链又说了一遍（口径散在 6 个家）→ desc 只说「pt，与 bbox 同一个页 box；没有页 box 时为 null」，细则留给 schema description。
- 测试侧：`app()` 与 `guard.rs` 里那份逐字相同 → 上提到 `tests/mod.rs`（`pub(crate) fn app()`），`guard.rs` 删掉本地那份；`page_width_of` / `page_height_of` 两个同构函数 → 合成 `page_size_of(page) -> (f64, f64)`；`["width","height"]` 出现三次 → `const SIZE_FIELDS`；manifest 测试里 5 跳走位写了两遍 → 提 `let items = …["pages"]["items"]`；`as_array().into_iter().flatten()` 隐式跳缺键 → 显式 `unwrap_or_else(panic)`。
- 保留未改（记在案）：`inspect.desc` 一个字符串装三件不相干的事（Divergent Change，存量，本次只加了一句）；测试 fixture `write_box_pdf` 的 `media_on_parent: bool` 旗标（参数有名字，暂不引入枚举）。

Spec（(a) 0 条 / (b) 0 条 / (c) 1 条）：
- 四条验收逐条对上，行为与 `manifest`/spec 措辞无漂；无范围蔓延（`9ff47ed` 只碰 main.rs / tests / manifest / spec）。
- (c) **x 原点不统一**：`lines[]` / `fields[]` 的 bbox x 是 PDF 绝对坐标（未减 `page[0]`），`images[]` 减了（`display_bbox` 有 `xmin − page[0]`）。页 box `x0 ≠ 0` 时验收 2 的不变量会破（`bbox[0]+bbox[2] > width`），我的落界用例只跑 `x0 = 0` 的语料所以抓不到。**判定为票 04 不带修**：这是既有 bbox 口径的洞（早于本票），修它要改对外输出；已写进 `docs/specs/pdf-edit.md` 的已知缺口（与 `/Rotate` 归一化并列），修正连语料测试单独立票。票 04 的新测试因此仍按「对常见语料（`x0 = 0`）成立」断言，措辞未夸大。

**已验证的边界口径**：`/CropBox` 盖过 `/MediaBox`；`/MediaBox` 只写在 `/Pages` 节点上沿 `/Parent` 继承拿到；页上没有（也不在继承链上）页 box → 键在、值为 `null`；页解析失败的页照样带 `width/height`。

