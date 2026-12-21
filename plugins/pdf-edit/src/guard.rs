//! 票 09：加密 / 权限受限的 PDF → 拒绝，并区分原因。
//!
//! 规格 User Story 14：被拒绝 + 明确原因，不去绕安全；「不做解密后写回」是 Out of Scope。
//! `inspect` / `edit` / `render` 都先过 [`rejection`]（经 `PdfEdit::checked_target`），
//! 返回 `Some(消息)` 就原样报错、一个字节都不写盘。
//!
//! ## 判定顺序与实测依据
//!
//! 1. 带 `/Encrypt` → 已加密（下面两种「打不开」与「能打开」都在这一支里）。
//! 2. 打不开（没有可用的空用户密码）→ `[need_password]`。
//! 3. 能打开但 `/P` 的「modify contents」位（值 8，即 `P & 8`）为 0 → `[permissions_deny_modify]`。
//! 4. 能打开、权限位也允许修改，但文件仍是加密的 → `[encrypted_no_writeback]`。
//!
//! 实测（`lopdf` 0.48）：
//! - 空用户密码的加密文件：`Document::load` 会自动用空密码解开，把 `/Encrypt` 从 trailer 摘掉、
//!   把安全处理器留在 `document.encryption_state`（`was_encrypted() == true`、`is_encrypted() == false`）。
//!   所以「是不是加密文件」看 `was_encrypted()`，权限位看 `encryption_state.permissions()`。
//! - 非空用户密码的加密文件：`Document::load` **不报错**，而是提前返回一个只读了加密字典的
//!   document（trailer 仍带 `/Encrypt`、`encryption_state == None`、对象表为空）。
//!   所以「需要密码」看 `is_encrypted() && !was_encrypted()`（`Document::load` 先拿空密码做
//!   `PasswordRole::Either` 认证，既不中就没有可用密码，落在这里）。
//! - 连 `Document::load` 都 Err 时，只在原始字节里确实有 `/Encrypt` 才归到 `need_password`；
//!   没有 `/Encrypt` 的普通坏文件不归这里，交回调用方按「打开 PDF 失败」报（bug 归 bug）。
//!
//! 反例（为什么判据不能放在 `pdf_oxide` 上）：实测 `pdf_oxide::editor::DocumentEditor::open`
//! 对**用户密码非空**的加密文件也返回 `Ok`（`current_page_count() == 1`），不报密码类错误。
//! 所以「打不开」只能由 `lopdf` 那侧判，不能靠 `pdf_oxide` 的打开失败。

use std::path::Path;

/// 必须拒绝时返回以 `[code]` 开头的错误消息；普通明文 PDF 返回 `None`。
pub(crate) fn rejection(path: &Path) -> Option<String> {
    use lopdf::encryption::Permissions;

    let doc = match lopdf::Document::load(path) {
        Ok(d) => d,
        Err(e) => {
            return file_mentions_encrypt(path)
                .then(|| format!("[need_password] PDF 是加密的，需要密码才能打开：{e}"));
        }
    };

    if doc.was_encrypted() {
        let allows_modify = doc
            .encryption_state
            .as_ref()
            .map(|s| s.permissions().contains(Permissions::MODIFIABLE))
            .unwrap_or(false);
        return Some(if allows_modify {
            "[encrypted_no_writeback] PDF 已加密（空用户密码可打开、权限也允许修改），\
             但本插件不做解密后写回，拒绝处理"
                .to_string()
        } else {
            "[permissions_deny_modify] PDF 已加密且权限禁止修改（/P 的 modify contents 位为 0），\
             拒绝处理"
                .to_string()
        });
    }

    if doc.is_encrypted() {
        return Some(
            "[need_password] PDF 是加密的，需要密码才能打开（没有可用的空用户密码），拒绝处理"
                .to_string(),
        );
    }

    None
}

/// 原始字节里有没有 `/Encrypt`（只给 `lopdf` 连加密字典都读不出来的兜底分支用）。
fn file_mentions_encrypt(path: &Path) -> bool {
    const NEEDLE: &[u8] = b"/Encrypt";
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    bytes.windows(NEEDLE.len()).any(|w| w == NEEDLE)
}
