---
id: 01-01-blob-id-path-images-path
title: "01: 路径参数接受 {\"$blob\": id}（path 与 images[].path）"
status: closed
labels: [ready-for-agent]
blocked_by: []
part_of: pdf-edit-web-ui/spec
---

# 01: 路径参数接受 {"$blob": id}（path 与 images[].path）

**What to build:** 让 `inspect` / `edit` 的路径参数能接上传来的对象：`path` 与 `edit.images[].path` 除磁盘路径外，还接受 `{"$blob": id}`（宿主已把 `$blob` 解析成带 `path` 的临时只读副本，直接用那个副本，**绕过 `read_root`** 越界检查，照 `ocr` 的先例）。大小仍受 `max_bytes` 限制。

**Blocked by:** 无（可立即开工）

**Status:** done —— `d45edc4` + 评审收口 `dbc0630`（`cargo test --offline` 86 passed）

**验收**
- [x] `path` 传 `{"$blob": id}`（带宿主解析出的 `path`）时直接用该副本，不再按 `read_root` 解析/拒绝 —— `resolve_path` → `resolve_read_arg`（`inspect` / `edit` 共用）；用例 `blob_path_bypasses_read_root`、`edit_accepts_blob_path`
- [x] `edit.images[].path` 同样接受 `{"$blob": id}` —— `ImageEdit.path` 改存原始 `Value`，解析期收字符串或对象；用例 `edit_accepts_image_blob_path_and_bypasses_read_root`
- [x] 只有 `{"$blob": id}` 没有 `path` 时给出明确错误（不是静默失败）—— `blob 对象缺少 path（网页端应传 {"$blob": "sha256:…"}，由宿主解析）`；用例 `blob_object_without_path_is_error`、`edit_reports_image_blob_object_without_path`
- [x] 磁盘路径的老行为不变（`read_root` 越界照旧拒绝）；`max_bytes` 仍生效 —— 字符串分支仍走 `resolve_read_file`；大小闸门对 blob 副本同样生效；用例 `read_root_escape_is_rejected`、`blob_path_still_obeys_max_bytes`
- [x] `cargo test` 补上上述四条的用例 —— `tests/boundary.rs` 4 条 + `tests/images.rs` 2 条 + `tests/manifest.rs` 1 条（新增 `manifest_path_params_accept_blob_objects`）

**落地**

- `resolve_read_arg(&Value)` 现在是唯一入口：字符串 → `resolve_read_file`（read_root 规则不变）；对象 → **必须带 `$blob`**，再取非空 `path` 直接用那份临时副本，不套 `read_root`（只带 `path` 不带 `$blob` 的对象被拒，堵住"自己包个对象就绕过 read_root"的口子）。不用 `svcd_plugin::blob::blob_argument`：它按顶层 `arguments` 字段取值，而 `edit.images[].path` 在数组元素里，两处要同一套规则与报错。
- 报错不再重复前缀：`images[i]：` 只由外层加一次。
- manifest：`inspect.path` / `edit.path` / `edit.images[].path` 的 `type` 改 `["string","object"]`（与 `ocr` 先例一致），description 写明 `{"$blob": "sha256:…"}` 与"临时副本不受 read_root 约束"；`images[]` 数组描述与 `edit.desc` 里"源图片越出 read_root"统一补「（`{$blob: …}` 的临时副本除外）」。
- `plugins/pdf-edit/docs/specs/pdf-edit.md` 的「已落地的对外接口」补上这条契约。
- 未做（留给票 02/07）：`render` 能力的路径参数——`render` 是本票之后才新增的能力，落地时直接复用 `resolve_read_arg` 即可。

见 `.scratch/pdf-edit-web-ui/spec.md`（Implementation Decisions §能力契约变更 第 5 条）。

## Comments

### comment 1

票 01 完成：path 与 images[].path 接受 {"$blob": id}（commit d45edc4 + dbc0630，cargo test 86 passed）

### comment 2

done —— commit `d45edc4`（实现）+ `dbc0630`（两轴评审收口），分支 `feat/pdf-edit-spec-v1`；`cargo test --offline` **86 passed / 0 failed**（原 78 + 新增 8），`cargo fmt` 干净。

**两轴评审（子代理）发现与处置**
- Spec 轴：验收五条全达成；`cargo test` 用例补齐；无 scope creep。**修掉一条真问题**：绕过 `read_root` 的条件原本是"传了对象"，现在收窄成"对象必须带 `$blob`"（否则 `{"path": "任意路径"}` 能绕过边界）——加了用例 `blob_object_without_blob_key_is_rejected`。另补 `edit.path` 走 blob 的用例与 `images[].path` 缺 `path` 的用例，旧 spec 的「已落地的对外接口」也补了这条契约。
- Standards 轴：0 条硬违规。修掉 3 条 judgement call：报错重复前缀（`images[0]：images[0].path 的对象缺少 path…`）、manifest 内部自相矛盾（`images[]` 数组描述与 `edit.desc` 仍说"越界被拒"）、`Option<&Value>` 形参带来的不可达分支（改成 `&Value`，缺参措辞留在 `resolve_path`）。
- 保留未改（记录在后）：`ImageEdit.path: Value` 这一层没引入小类型，形状校验仍分在 `images.rs`（粗筛）与 `main.rs`（细筛）两处；manifest 三处 description 是同一句的三份复制；`blob_argument` 未复用（原因写进注释）。

**下一步**：票 02（`render` 能力）已解除阻塞，直接复用 `resolve_read_arg`。

