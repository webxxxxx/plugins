---
id: 05-05-inspect-choice-options-value-label
title: "05: inspect 的 choice 字段加 options: [{value, label}]"
status: closed
labels: [ready-for-agent]
blocked_by: []
part_of: pdf-edit-web-ui/spec
---

# 05: inspect 的 choice 字段加 options: [{value, label}]

**What to build:** `inspect` 的 `fields[]` 对 `choice` 字段加 `options: [{value, label}]`（`/Opt` 的导出值与显示值；`forms.rs` 已经解析成 `(导出值, 显示值)`，只是没进 JSON）。页面靠它出下拉，避免值不在 `/Opt` 里被整批打回。

**Blocked by:** 无（可立即开工）

**Status:** done —— `acc5013`（实现）+ `6d12dbb`（两轴评审收口）；`cargo test --offline` **119 passed**（114 → 119，新增 `tests::forms` 4 条 + `tests::manifest` 1 条）

**验收**
- [x] `choice` 字段返回 `options` 数组，字符串元素时 `value == label`，`[导出值, 显示值]` 时两者分别对应 —— `FieldSlot::to_json` 输出 `options: [{value, label}]`；字符串元素 `value == label`（语料 `/Opt = ["Free","Pro"]`），两元素数组按 `[导出值, 显示值]` 读（`/Opt = [["F","Free Label"],["P","Pro Label"]]` → `[{value:"F",label:"Free Label"},{value:"P",label:"Pro Label"}]`）
- [x] 非 `choice` 字段的 `options` 行为写明（空数组或缺省）并测到 —— 选**空数组**（不是缺省）：`text` / `checkbox` 字段恒为 `options: []`，`tests::forms::inspect_non_choice_fields_carry_an_empty_options_array` 测到；manifest 的 `options.description` 与 `inspect.desc` 都写明
- [x] `/Opt` 缺失或非法时 `options` 有确定行为 —— 缺失 → `[]`（`value` 仍按原样给 `null`）；`/Opt` 不是数组（写成字符串）→ `[]`，不报错不崩；`/Opt` 数组里解不出文本的那一项跳过、其余照出。三条写在 `tests::forms::inspect_choice_with_missing_or_unusable_opt_gets_empty_options`
- [x] manifest 的 `outputSchema` 与 `CAPABILITIES` 同步，drift 测试通过 —— `outputSchema` 的 `fields.items.properties` 加 `options`（`array` → `object{value,label}`，两项 `required`），能力级 `inspect.desc` 的字段枚举同步；`CAPABILITIES` 只有能力名（没变），`tests::mod` 的 drift 测试照旧过；新增 `tests::manifest::manifest_inspect_field_options_are_declared_for_choice_fields` 钉 manifest 那句

**落地**

- `src/forms.rs`：`FieldSlot::to_json` 加 `options`（只有 `choice` 字段填内容，其余空数组）；新增具名类型 `ChoiceOption { export, display }` 替换裸的 `Vec<(String, String)>`；`options_of` 的两元素数组改成**标准顺序** `[导出值, 显示值]`（见评审处置第一条），`edit` 的 `/V` 与可选列表跟着走具名字段。
- `package/manifest.json`：`inspect.outputSchema…fields.items.properties.options` 新增；`inspect.desc` 与 `options.description` 写明四种情形（成对 / 字符串 / 非 choice / `/Opt` 缺失或非法、解不出文本的项跳过）。
- `docs/specs/pdf-edit.md`：已落地的对外接口节加票 05 的条目（含 `/Opt` 两元素顺序的更正记录）。
- `src/tests/forms.rs`：新增 4 条 `inspect` 侧验收测试 + 语料 helper `write_single_annot_pdf`（一页单注释表单 PDF，勾选框 / 下拉三处语料共用）。
- `src/tests/manifest.rs`：新增第 8 节 `manifest_inspect_field_options_are_declared_for_choice_fields`。
- 验证：`cargo test --offline` **119 passed / 0 failed**；`cargo fmt` 干净；本票没动页面（`pdf-edit.mjs` 只显示字段个数，不消费 `options`）。

**评审带出的处置**

- Spec（(a) 2 / (b) 0 / (c) 1）+ Standards（0 硬违规 / 4 判断）：
- **最重（c1）**：`/Opt` 两元素数组的 `value` / `label` 读反了 —— ISO 32000-1 12.7.4.4 Table 231 是 `[导出值, 显示值]`（第 1 项导出值），而 `options_of` 把 `first()` 当显示值、`last()` 当导出值。这处解析票 05 之前就在（`edit` 写 `/V` 也受影响），但票 05 把它的结果当成新契约对外发布、写进文档与测试，必须定下来 → 改成标准顺序 `[导出值, 显示值]`，`ChoiceOption { export, display }` 具名字段取代位置约定，语料 `write_choice_with_export_display_opt` 的 `/Opt` 一并改成 `[["F","Free Label"],["P","Pro Label"]]`（`edit` 那两条测试的断言不变、照样过：填导出值 `P` → `/V = P`、`/I = 1`；填显示值 `Pro Label` → `/V` 仍写 `P`）。
- **a1 / 判断 4**：文档与 manifest 都漏了成对情形与「解不出文本的项跳过」这两条（前者是票唯一有歧义的地方，后者是 `filter_map` 真在做的事）→ `docs/specs/pdf-edit.md` 与 `options.description` 补齐，并注明这次修正了顺序。
- **判断 1（Duplicated Code）**：`write_choice_pdf` 与既有 `write_checkbox_with_ap_on_state` / `write_choice_with_display_export_opt` 几乎逐行同形（一页单注释表单 PDF 的脚手架出现 3 份）→ 抽出 `write_single_annot_pdf(path, annot)`，三处都调它（/Parent 分离那一份结构不同，留原样）。
- **判断 2（Primitive Obsession）**：`(String, String)` 的顺序靠注释和位置传达，写反编译器不报错（正是 c1 的错法）→ 换成 `ChoiceOption` 具名字段。
- **判断 3 / a2（`options` 未进 `fields.items.required`）**：与邻居 `name` / `bbox` / `value`（同样恒返回、同样没进 `required`）保持一致，`outputSchema` 不做运行期校验 —— **保留未改**，记录在案。

**没做进本票的**：页面还没有消费 `options`（出下拉是票 10「表单字段与图片替换草稿」的事）；`options` 没进 `fields.items.required`（与邻居一致，见上）；`/Opt` 只解文本字符串，不做 `/Opt` 里的显示值编码（`/Opt` 用 UTF-16BE + BOM 的少见写法走既有 `decode_pdf_string`）；`/TI`（可编辑下拉的预置项）不认。

见 `.scratch/pdf-edit-web-ui/spec.md`（Implementation Decisions §能力契约变更 第 3 条）。

## Comments

### comment 1

票 05 完成：`inspect` 的 `fields[]` 每个字段带 `options` —— `choice` 字段是 `[{value, label}]`（`/Opt` 的导出值 → 显示值），非 choice 恒为 `[]`，`/Opt` 缺失 / 非数组也是 `[]`（解不出文本的项跳过）。manifest 的 `outputSchema` 与 `inspect.desc` 同步、spec 补条目。commit `acc5013` + `6d12dbb`，`cargo test --offline` 119 passed。

### comment 2

done —— commit `acc5013`（实现）+ `6d12dbb`（两轴评审收口）；`cargo test --offline` **119 passed / 0 failed**（114 → 119）；`cargo fmt` 干净。分支 `feat/pdf-edit-spec-v1`。

**这一票的形状**：契约侧的纯新增 —— 字段清单的 JSON 多一个 `options`，`forms.rs` 的 `/Opt` 解析早就在，只是没进 JSON。页面本票不动（`pdf-edit.mjs` 只用 `fields` 的个数），出下拉归票 10。

**两轴评审（并行只读子代理，固定点 `72ec7da`）**

Standards（0 硬违规 / 4 判断，处置 3）：
- 测试脚手架三份同形（一页单注释表单 PDF）→ 抽 `write_single_annot_pdf`，勾选框 / 下拉语料共用。
- `Vec<(String, String)>` 靠位置约定区分导出值 / 显示值 → 换具名 `ChoiceOption { export, display }`（写反了编译器不报错，这是真会静默翻转对外契约的一类）。
- `options.description` 比 spec 少一句（「解不出文本的项跳过」）→ 补齐，与 spec 同口径。
- `options` 没进 `fields.items.required` → **保留**（与 `name` / `bbox` / `value` 邻居一致，`outputSchema` 不做运行期校验）。

Spec（(a) 2 / (b) 0 / (c) 1，处置 3）：
- **最重（c1）**：`/Opt` 两元素数组是按 `[导出值, 显示值]`（ISO 32000-1 12.7.4.4 Table 231）还是 `[显示值, 导出值]` —— 票面写前者，`options_of` 实现是后者。票 05 让这处解析成了对外契约（页面下拉的显示文本与 `edit` 写进 `/V` 的值都挂在上面）→ 改成标准顺序，`ChoiceOption` 具名字段，语料改成 `[["F","Free Label"],["P","Pro Label"]]`；`edit` 的既有测试断言不变、照样过。
- a1：成对情形的 `value` / `label` 映射，文档与 manifest 一个字没写（恰是唯一有歧义处）→ spec 与 manifest desc 都写明 `[导出值, 显示值]` 与第 1/2 项的对应，并记下这次更正（原先读反）。
- b：无 scope creep。

**保留未改（记录在案）**：`options` 不在 `fields.items.required`；`/TI` 不认；`/Opt` 的显示值编码走既有 `decode_pdf_string`。

**注意（跨票）**：收口时同一个工作树里另有在做的活（`src/main.rs` / `src/tests/mod.rs` 改动 + 新增未跟踪 `src/tests/errors.rs`，是票 06 的结构化 `errors[]`，进行中）——本票两次提交都只 `git add` 了自己那 5 个文件，没碰它们；`cargo test --offline` 的全量结果当时被票 06 那条进行中的 `tests::errors` 拖红（`tests::errors::edit_error_for_a_text_edit_carries_kind_edits_and_the_item_index`），本票相关的 `tests::forms::` 13 passed / `tests::manifest::` 8 passed。
