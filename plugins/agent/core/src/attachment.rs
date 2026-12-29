//! 图片附件引用：transcript/内存只保存引用，模型请求组装时按需读取并校验。

use std::path::Path;

use base64::Engine as _;
use sha2::{Digest, Sha256};

use crate::message::{ImageAttachment, ImageInput, Message};

/// 单张图片附件允许读入模型请求的上限，与插件上传/聊天校验保持一致。
pub const MAX_IMAGE_ATTACHMENT_BYTES: u64 = 8 * 1024 * 1024;

pub(crate) const LEGACY_IMAGE_PLACEHOLDER: &str =
    "[历史图片不可用：旧版本仅保存了内嵌图片数据，无法作为附件读取。请用户重新附加该图片。]";
pub(crate) const MISSING_IMAGE_PLACEHOLDER: &str =
    "[图片附件不可用：附件文件缺失、已清理或校验失败。请用户重新附加该图片。]";

/// 计算字节内容的小写十六进制 SHA-256。
pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn append_placeholder(content: &mut String, placeholder: &str) {
    if !content.trim().is_empty() {
        content.push_str("\n\n");
    }
    content.push_str(placeholder);
}

/// 恢复旧会话时，把没有附件引用的内嵌图片降级为占位，避免继续发送 base64。
pub(crate) fn downgrade_legacy_inline_images(messages: &mut [Message]) {
    for message in messages {
        if message.images.is_empty() {
            continue;
        }
        let mut had_legacy = false;
        message.images.retain(|image| {
            if image.attachment.is_none() {
                had_legacy = true;
                false
            } else {
                true
            }
        });
        if had_legacy {
            append_placeholder(&mut message.content, LEGACY_IMAGE_PLACEHOLDER);
        }
    }
}

/// 组装模型请求前，把附件引用临时展开为 data URL；失败项按占位提示处理。
pub(crate) async fn materialize_images(messages: &mut [Message], root: Option<&Path>) {
    for message in messages {
        if message.images.is_empty() {
            continue;
        }
        let images = std::mem::take(&mut message.images);
        let mut resolved = Vec::with_capacity(images.len());
        let mut missing = false;
        for image in images {
            match image.attachment.as_ref() {
                Some(attachment) => {
                    match materialize_attachment(root, &image.mime, attachment).await {
                        Some(data_url) => resolved.push(ImageInput::new(image.mime, data_url)),
                        None => missing = true,
                    }
                }
                None if !image.data_url.is_empty() => resolved.push(image),
                None => missing = true,
            }
        }
        message.images = resolved;
        if missing {
            append_placeholder(&mut message.content, MISSING_IMAGE_PLACEHOLDER);
        }
    }
}

async fn materialize_attachment(
    root: Option<&Path>,
    mime: &str,
    attachment: &ImageAttachment,
) -> Option<String> {
    if !mime.starts_with("image/") || attachment.size > MAX_IMAGE_ATTACHMENT_BYTES {
        return None;
    }
    let root = root?;
    let relative = Path::new(&attachment.path);
    if relative.is_absolute() {
        return None;
    }
    let attachments_root = tokio::fs::canonicalize(root.join("attachments"))
        .await
        .ok()?;
    let resolved = tokio::fs::canonicalize(root.join(relative)).await.ok()?;
    if !resolved.starts_with(&attachments_root) {
        return None;
    }
    let metadata = tokio::fs::metadata(&resolved).await.ok()?;
    if !metadata.is_file()
        || metadata.len() != attachment.size
        || metadata.len() > MAX_IMAGE_ATTACHMENT_BYTES
    {
        return None;
    }
    let bytes = tokio::fs::read(&resolved).await.ok()?;
    if bytes.len() as u64 != attachment.size
        || !sha256_hex(&bytes).eq_ignore_ascii_case(&attachment.sha256)
    {
        return None;
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Some(format!("data:{mime};base64,{encoded}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image_ref(path: &str) -> ImageInput {
        let bytes = [1_u8, 2, 3, 4];
        ImageInput::from_attachment("image/png", path, bytes.len() as u64, sha256_hex(&bytes))
    }

    #[tokio::test]
    async fn materializes_reference_into_request_only() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("attachments/session/pic.png");
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(&path, [1_u8, 2, 3, 4]).expect("image");
        let mut messages = vec![Message::user_with_images(
            "look",
            vec![image_ref("attachments/session/pic.png")],
        )];
        materialize_images(&mut messages, Some(temp.path())).await;
        assert_eq!(messages[0].images.len(), 1);
        assert_eq!(
            messages[0].images[0].data_url,
            "data:image/png;base64,AQIDBA=="
        );
        assert!(messages[0].images[0].attachment.is_none());
    }

    #[tokio::test]
    async fn missing_or_tampered_reference_becomes_placeholder() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("attachments/session/pic.png");
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(&path, [9_u8, 2, 3, 4]).expect("image");
        let mut messages = vec![Message::user_with_images(
            "look",
            vec![image_ref("attachments/session/pic.png")],
        )];
        materialize_images(&mut messages, Some(temp.path())).await;
        assert!(messages[0].images.is_empty());
        assert!(messages[0].content.contains("重新附加"));
        assert!(!messages[0].content.contains("attachments/"));
    }

    #[test]
    fn downgrades_legacy_inline_images_and_keeps_references() {
        let mut messages = vec![Message::user_with_images(
            "old",
            vec![ImageInput::new(
                "image/png",
                "data:image/png;base64,AQIDBA==",
            )],
        )];
        downgrade_legacy_inline_images(&mut messages);
        assert!(messages[0].images.is_empty());
        assert!(messages[0].content.contains("历史图片不可用"));
        assert!(messages[0].content.contains("重新附加"));
    }
}
