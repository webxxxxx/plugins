# 09: 加密 / 权限 与 不可编辑页

Status: closed

**What to build:** 加密或权限受限的 PDF 拒绝编辑并给出明确原因（区分「需要密码」与「权限禁止修改」）；扫描件/无文字层等不可编辑页逐页给出 `reason`；不做解密后写回。

**Blocked by:** 02（写回边界与参数校验）

**Status:** done（commit 89386aa）

- [x] 加密 PDF → 拒绝编辑，报「需要密码」或「权限禁止修改」（区分两种情况）
- [x] 不做解密后写回
- [x] 不可编辑页 → 逐页 `editable:false` + `reason`
- [x] 预留接 ocr 插件的口子（不内嵌 OCR）

**落地**
- 新增 `src/guard.rs`：`inspect` 与 `edit` 在打开 / 写盘前调 `guard::rejection`，三种可区分的稳定前缀：
  `[need_password]`（打不开，需要密码）、`[permissions_deny_modify]`（能开但 `/P` 第 4 位 modify contents 为 0）、`[encrypted_no_writeback]`（能开、权限允许修改，但仍加密 → 不做解密后写回）。
- 判定基于 `lopdf`：`was_encrypted()` / `is_encrypted()` + `encryption_state.permissions()`；`load` 直接失败时只有原始字节含 `/Encrypt` 才归 `[need_password]`。（实测 pdf_oxide 对非空用户密码的加密文件也返回 `Ok`，所以不能用它判。）
- `edit` 的拒绝发生在 `resolve_out` / 拿锁 / overwrite 检查**之前**，一个字节都不落盘。
- `inspect` 页级解析失败不再让整个调用失败：该页 `editable:false` + `reason`（写清失败原因），其余页照常返回。
- `inspect` page 新增 `ocr_suggested`：无文字层 **且** 该页有图片 → `true`；扫描页的 `reason` 写明「需要 OCR，请先用 ocr 插件把本页图片转成文字行」。**不内嵌 OCR、不跨插件调用**，只是口子（依据 `docs/research/svcd-cross-plugin-call.md` 的两步编排结论）。
- 语料：`corpus.rs` 抽出 `write_encrypted_pdf_with`，新增 `write_encrypted_modifiable_pdf`（`/P` 全开）与 `write_encrypted_password_pdf`（用户密码 `secret`）—— 三条原因都用真 fixture 覆盖，没有退化成单元级断言。
- 新增 `src/tests/guard.rs`（5 条）；`corpus_encrypted_pdf_is_a_real_encrypted_file` 改写为断言新的拒绝行为（保留 `/Encrypt` / `/Standard` / `was_encrypted()` 断言）。
- `manifest.json`：`inspect` page 补 `ocr_suggested`（并列入 required），两个能力的 `desc` 补拒绝原因与 OCR 指引。
- `cargo test --offline` → 70 passed（65 + 新增 5）。
