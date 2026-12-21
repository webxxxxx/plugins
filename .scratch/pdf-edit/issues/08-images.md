# 08: 图片 — 替换 / 新增 XObject

Status: closed

**What to build:** `edit` 支持替换已有图片、在指定位置/尺寸新增图片（独立 XObject）；`inspect` 补上图片清单（id/bbox/尺寸）。

**Blocked by:** 02（写回边界与参数校验）— 可与 03–06 并行

**Status:** done（commit dba5d4d + 6732537）

- [x] `inspect` 返回图片清单（id、bbox、尺寸）
- [x] `edit` 替换已有图片（新图作为独立 XObject）
- [x] `edit` 在指定位置/尺寸新增图片
- [x] 不做原位资源槽复用

**落地**
- 新增 `src/images.rs`：内容流 CTM 解析（`q`/`Q` 压栈 + `cm` 左乘）算图片显示 bbox；`parse_image_edits` / `decode_raster` / `apply_image_edit`。
- `inspect` 每个 page 新增 `images[]`：`{id: "p<页>-i<序号>", name: 资源名, bbox: [x,y,w,h], size: [像素宽, 像素高]}`，`id` 按 `Do` 的出现顺序。
- `edit` 新增顶层入参 `images[]`：`{path, id?, bbox?, page?}`。给 `id` → 替换（新建独立 Image XObject + 新资源名，旧对象保留，不复用原位资源槽；同时给 `bbox` 则一并改位置尺寸）；只给 `bbox` → 在 `page`（缺省 0）追加 `q / cm / Do / Q` 新增。
- 源图用 `image` crate 解码 PNG/JPEG 成 RGB8，嵌成 `/Filter /FlateDecode` + `/ColorSpace /DeviceRGB`；带 alpha 的 PNG 丢弃 alpha。
- `images` 与 `edits` / `fields` 同一原子批次：任一失败整批不写盘并返回 `errors[]`；源图路径走 `read_root` 越界校验；输出新增 `images` 计数。
- 新增 `src/tests/images.rs`（9 条）；`Cargo.toml` 加 `image`（`default-features = false`，仅 png + jpeg）。

**顺带修的规格偏差（commit 6732537）**
本票实测发现 `inspect` 三个 bbox 用了两套口径：`lines[]`（pdf_oxide 的 `Rect`）与 `fields[]`（`/Rect`）是 PDF 下原点，只有本票新加的 `images[]` 是左上原点。规格要求「对外一律左上原点」，已统一：`lines[]` / `fields[]` 的 y 改成 `页高 − (y + height)`，页 box 复用 `images::page_box`；新增跨口径测试 `corpus_bboxes_share_one_top_left_origin_across_lines_fields_and_images`。

**已知缺口**
`/Rotate` 未归一化（三个字段都没有）；内联图（BI/ID/EI）跳过；内容流解不开的页给空数组而不是报错。

`cargo test --offline` → 65 passed。
