---
id: 02-02-render-png-blob
title: "02: 新能力 render —— 单页渲染成 PNG 的 $blob"
status: closed
labels: [ready-for-agent]
blocked_by: [1]
part_of: pdf-edit-web-ui/spec
---

# 02: 新能力 render —— 单页渲染成 PNG 的 $blob

**What to build:** 新增能力 `render`：入参 `path`（接受 `{"$blob": id}`）+ `page`（0 起）+ `dpi`（默认 144）；返回该页 PNG 的 `$blob`。渲染用 `pdf_oxide` 自带的 `rendering::render_page`（`RenderOptions{dpi, format: Png}`）直出 PNG，**不引 pdfium**。`render` 与 `inspect` / `edit` 过同一道拒绝闸门（`[need_password]` / `[permissions_deny_modify]` / `[encrypted_no_writeback]`）与同一份 `read_root` / `max_bytes` 边界。`CAPABILITIES` 与 `package/manifest.json`（含 `outputSchema`）同步。

**Blocked by:** 01（`$blob` 入参）—— 已关闭

**Status:** done —— `caf9de1` + 评审收口 `c659ecb`（另有 `0c6cfec` 实测更正、`1567c1d` tracker 入库）；`cargo test --offline` **94 passed**

**验收**
- [x] `tools/call render` 返回 `$blob`（PNG，宿主替换成 `resource_link` + `structuredContent.$blob`）—— `ToolOutcome::Blob`，用例 `render_returns_a_png_blob_for_the_page`（PNG 魔数 + 落在 `<temp>/incoming`）
- [x] `dpi` 缺省 144；输出像素尺寸 ≈ 页尺寸(pt) × dpi / 72 —— 612×792 pt → 144dpi 得 1224×1584、72dpi 得 612×792；用例 `render_uses_144_dpi_by_default_and_scales_with_dpi`、`render_refuses_a_page_that_would_exceed_the_pixel_budget`（A0 @72dpi 正好 2384×3371）
- [x] `page` 越界、`dpi` 非法（0 / 过大）返回 `isError` 且消息说明原因 —— `render_reports_page_out_of_range`、`render_rejects_missing_and_bad_page_and_dpi`（缺 page、-1、"0"、0.5、dpi 0 / 1000 / "144"）
- [x] 加密 / 权限受限的 PDF 被拒，消息以稳定短语开头 —— `render_refuses_every_encrypted_kind_with_the_same_gate`（三种语料三种短语）
- [x] `{"$blob": id}` 与磁盘路径两条入口都通；`max_bytes` 超限被拒 —— `render_accepts_blob_path_and_keeps_read_root_and_max_bytes`
- [x] `CAPABILITIES` 与 manifest 的 drift 测试通过 —— 另加 `manifest_render_contract_is_declared`（必填 `path`+`page`、`dpi` 1..=300、`effect: read`、`outputSchema` 只声明 `$blob`）

**落地**

- `render` 走新抽出的 `PdfEdit::checked_target`：`inspect` / `edit` / `render` 现在是同一段「解析路径 → `max_bytes` → 加密/权限拒绝」的代码，manifest 里「过同一道拒绝闸门」不再靠人记三遍。
- **实测更正（重要）**：`pdf_oxide` 的 `rendering` 是**特性开关**（默认关），打开后带进 18 个传递依赖（`tiny-skia` / `fast_image_resize` / `fontdb` / `harfrust` / `hayro-jbig2` / `hayro-jpeg2000` 等）。没有新增**直接**依赖、仍不引 pdfium；`.scratch/pdf-edit-web-ui/spec.md` 与 ADR 0002 的措辞已按实测改。
- **沉默降采样被堵住**：pdf_oxide 在超出 `max_output_pixels`（默认 16 MP）时会把 scale 悄悄压小、只打一条 warn 然后照样返回成功。现在先按它同口径算「该页在 dpi 下要多少像素」（`render_pixels`：CropBox∩MediaBox、`/Rotate` 换轴、`ceil(边 × dpi / 72)`），超 16000000 像素就报错让调用方降 dpi；渲染后再比对实际宽高与预期，不符即报错（换代 pdf_oxide 时口径变了会响，不会静默出错图）。
- 显式写死 `options.format = ImageFormat::Png` 与 `options.max_output_pixels`，不依赖第三方默认值。
- `PdfEdit` 新增 `temp_dir`（`$SVCD_TEMP_DIR`，测试用 `#[cfg(test)] with_temp_dir`）；`parse_render_args` 收两个参数。
- manifest：新增 `render` 能力（`effect: read`、`outputSchema` **只** required `$blob`、`desc` 写明像素公式与「超预算报错、不静默降采样」），插件顶层 `desc` 补一句 `render`。
- **留给票 03 的两处口径**（评审提出，记录在案）：① `render` 按 `CropBox ∩ MediaBox` 裁切、且已归一到 `/Rotate`，而 `inspect` 的页 box 只走 CropBox → MediaBox、不归一化 `/Rotate` —— 票 03 加 `pages[].width/height` 时要与 `render` 用同一个 box（否则 CropBox 超出 MediaBox 的页叠框会整页偏）；② `Cargo.lock` 里 `font-types` / `read-fonts` 各有两个版本（`harfrust` 与 `ttf-parser` 各用一份），spk 体积可能涨，打包时留意。

见 `.scratch/pdf-edit-web-ui/spec.md`（Implementation Decisions §能力契约变更 第 1 条）。

## Comments

### comment 1

票 02 完成：render 能力（单页 PNG 的 $blob），commit caf9de1 + c659ecb，cargo test 94 passed

### comment 2

done —— commit `caf9de1`（实现）、`0c6cfec`（依赖事实的文档更正）、`c659ecb`（两轴评审收口）；`cargo test --offline` **94 passed / 0 failed**；`cargo fmt` 干净。分支 `feat/pdf-edit-spec-v1`。

**两轴评审（子代理）发现与处置**
- Spec 轴最实质一条已修：**pdf_oxide 超 `max_output_pixels` 时静默降采样**（只打 warn 照常返回成功），会让「像素尺寸 = 页尺寸 × dpi / 72」在高 dpi / 大页上变成假的。现在先按同口径算出目标像素，超 16 MP 直接报错让调用方降 dpi，渲染后再校验实际宽高与预期一致。加了用例 `render_refuses_a_page_that_would_exceed_the_pixel_budget`（A0 @144dpi 要 4768×6742 → 报错；@72dpi 出 2384×3371）。
- 已修：`outputSchema` 里没人产出的 `size` 字段（Blob 结果只有 `$blob`）、三处加密短语只测了一种（现在三种语料三种短语都测）、`render` 没进 manifest 契约断言（新增 `manifest_render_contract_is_declared`，`path` 收 blob 的断言也加上 `render.path`）、`format` 只靠第三方默认值（现在显式写 `ImageFormat::Png`）、四处注释/文档过期（main.rs 模块头、guard.rs 闸门列表、v1 spec 的「两个能力 / 尚未实现」、ADR 0002 状态行）。
- 已修（Standards 轴）：`inspect`/`edit`/`render` 三份逐字重复的读前闸门 → 抽成 `checked_target`（「同一道闸门」由代码保证）；参数解析收成 `parse_render_args`；`with_temp_dir` 加 `#[cfg(test)]`。
- 保留未改：`PdfEdit` 仍然是「`from_config` + `new` 补 `temp_dir`」两段式构造；`tests/render.rs` 的 `render_app` 返回三元组、三个用例重复配置；`Cargo.lock` 里 `font-types`/`read-fonts` 各两个版本（`harfrust` 与 `ttf-parser` 各一份）。
- 留给票 03：`inspect` 的页 box 与 `render` 的裁剪框口径不一致（`render` 用 `CropBox ∩ MediaBox` 且归一到 `/Rotate`，`inspect` 不归一化 `/Rotate`）—— 加 `pages[].width/height` 时要与 `render` 同口径，否则 CropBox 超出 MediaBox 的页叠框会整页偏。

**依赖账本**：`pdf_oxide` 的 `rendering` 特性是默认关的开关，打开带进 18 个传递依赖（`tiny-skia`、`fast_image_resize`、`fontdb`、`harfrust`、`read-fonts`、`hayro-*` 等）；没有新增直接依赖，也不引 pdfium。spk 体积会在打包时体现。

