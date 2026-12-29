use super::*;

pub(super) const MAX_CHAT_IMAGE_BYTES: u64 = 8 * 1024 * 1024;

/// 把 `chat` 收到的当前工作区图片复制到插件内部附件目录。
/// 返回 (规范化后的内部文件路径, 供 transcript 保存的内部相对路径)。
pub(super) fn import_workspace_image(
    data_dir: &Path,
    session_id: SessionId,
    name: &str,
    source: &Path,
) -> Result<(PathBuf, String), String> {
    let bytes = std::fs::read(source).map_err(|error| format!("读取图片附件失败：{error}"))?;
    if bytes.len() as u64 > MAX_CHAT_IMAGE_BYTES {
        return Err(format!("图片附件过大：{name}（最大 8MB）"));
    }
    let hash = agent_core::sha256_hex(&bytes);
    let filename = format!("{}-{}", &hash[..16], safe_attachment_name(name));
    let directory = data_dir.join("attachments").join(session_id.to_string());
    std::fs::create_dir_all(&directory).map_err(|error| format!("创建附件目录失败：{error}"))?;
    let target = directory.join(&filename);
    if !target.is_file() {
        let temp = directory.join(format!(
            ".{filename}.{}.{}.tmp",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::write(&temp, &bytes).map_err(|error| format!("保存图片附件失败：{error}"))?;
        if target.exists() {
            let _ = std::fs::remove_file(&temp);
        } else if let Err(error) = std::fs::rename(&temp, &target) {
            let _ = std::fs::remove_file(&temp);
            if !target.is_file() {
                return Err(format!("保存图片附件失败：{error}"));
            }
        }
    }
    let canonical =
        std::fs::canonicalize(&target).map_err(|error| format!("读取图片附件失败：{error}"))?;
    Ok((canonical, format!("attachments/{session_id}/{filename}")))
}
