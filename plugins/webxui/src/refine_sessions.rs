//! AI refine 会话历史（无自有 server）。
//!
//! 会话落在插件数据目录：`refine-sessions/<id>.json`。这里只负责
//! 校验、原子写、列表/读取/删除和保留期清理；调用方通过 plugin capability
//! 把聊天消息与自动运行记录交进来，不新增 HTTP 服务。

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use crate::components::Paths;

pub const FORMAT: &str = "webxui-refine-session/1";
pub const RETENTION_DAYS: u64 = 30;
const MAX_SESSION_BYTES: usize = 2 * 1024 * 1024;
const MAX_ID_CHARS: usize = 96;
const MAX_MESSAGES: usize = 500;
const MAX_RUNS: usize = 100;
const MAX_ASSET_BYTES: usize = 5 * 1024 * 1024;
const MAX_TOTAL_ASSET_BYTES: usize = 32 * 1024 * 1024;

pub fn sessions_dir(paths: &Paths) -> PathBuf {
    paths.data.join("refine-sessions")
}

fn assets_root(paths: &Paths) -> PathBuf {
    sessions_dir(paths).join("assets")
}

fn assets_dir(paths: &Paths, id: &str) -> Result<PathBuf, String> {
    validate_id(id)?;
    Ok(assets_root(paths).join(id))
}

fn session_path(paths: &Paths, id: &str) -> Result<PathBuf, String> {
    validate_id(id)?;
    Ok(sessions_dir(paths).join(format!("{id}.json")))
}

fn validate_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.chars().count() > MAX_ID_CHARS {
        return Err(format!("会话 id 长度必须是 1..={MAX_ID_CHARS}"));
    }
    if !id
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.')
    {
        return Err("会话 id 只能包含 ASCII 字母、数字、-、_、.".to_string());
    }
    Ok(())
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn number(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

fn format_of(value: &Value) -> Option<&str> {
    value.get("format").and_then(Value::as_str)
}

/// 客户端提交整份会话；服务端补 format/createdAt/updatedAt，并做大小与上限校验。
pub fn save(paths: &Paths, session: &Value) -> Result<Value, String> {
    let object = session
        .as_object()
        .ok_or_else(|| "session 必须是对象".to_string())?;
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "session.id 必须是字符串".to_string())?;
    let path = session_path(paths, id)?;

    let mut next = object.clone();
    next.insert("format".into(), json!(FORMAT));
    let created = number(session, "createdAt").unwrap_or_else(now_millis);
    next.insert("createdAt".into(), json!(created));
    next.insert("updatedAt".into(), json!(now_millis()));
    if next.get("messages").is_none() {
        next.insert("messages".into(), json!([]));
    }
    if next.get("runs").is_none() {
        next.insert("runs".into(), json!([]));
    }
    let messages = next
        .get("messages")
        .and_then(Value::as_array)
        .ok_or_else(|| "session.messages 必须是数组".to_string())?;
    if messages.len() > MAX_MESSAGES {
        return Err(format!("单个会话最多 {MAX_MESSAGES} 条消息"));
    }
    let runs = next
        .get("runs")
        .and_then(Value::as_array)
        .ok_or_else(|| "session.runs 必须是数组".to_string())?;
    if runs.len() > MAX_RUNS {
        return Err(format!("单个会话最多 {MAX_RUNS} 次自动运行"));
    }
    if next.get("status").and_then(Value::as_str) == Some("closed")
        && next.get("closedAt").is_none()
    {
        next.insert("closedAt".into(), json!(now_millis()));
    }
    extract_images(paths, id, &mut next)?;

    let stored = Value::Object(next);
    let text = serde_json::to_string_pretty(&stored)
        .map_err(|error| format!("序列化会话失败：{error}"))?;
    if text.len() > MAX_SESSION_BYTES {
        return Err(format!(
            "单个会话不能超过 {} KiB（含附件）",
            MAX_SESSION_BYTES / 1024
        ));
    }
    fs::create_dir_all(sessions_dir(paths))
        .map_err(|error| format!("创建会话目录失败：{error}"))?;
    let temp = path.with_extension("json.tmp");
    fs::write(&temp, text.as_bytes()).map_err(|error| format!("写入会话临时文件失败：{error}"))?;
    fs::rename(&temp, &path).map_err(|error| format!("提交会话文件失败：{error}"))?;
    let _ = cleanup(paths, RETENTION_DAYS);
    Ok(stored)
}

/// 把 messages/attachments 里的 image data URL 抽成文件，JSON 只留 asset 引用。
/// 同名图片覆盖；保存后删掉本会话不再引用的旧图。
fn extract_images(paths: &Paths, id: &str, session: &mut Map<String, Value>) -> Result<(), String> {
    let dir = assets_dir(paths, id)?;
    let mut referenced = HashSet::new();
    let mut total = 0usize;
    if let Some(messages) = session.get_mut("messages").and_then(Value::as_array_mut) {
        for (message_index, message) in messages.iter_mut().enumerate() {
            let Some(attachments) = message
                .as_object_mut()
                .and_then(|object| object.get_mut("attachments"))
                .and_then(Value::as_array_mut)
            else {
                continue;
            };
            extract_attachments(
                attachments,
                &dir,
                &format!("m{message_index}"),
                &mut referenced,
                &mut total,
            )?;
        }
    }
    if let Some(attachments) = session.get_mut("attachments").and_then(Value::as_array_mut) {
        extract_attachments(attachments, &dir, "a", &mut referenced, &mut total)?;
    }
    if total > MAX_TOTAL_ASSET_BYTES {
        return Err(format!(
            "会话图片总量不能超过 {} MiB",
            MAX_TOTAL_ASSET_BYTES / 1024 / 1024
        ));
    }
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().to_string();
            if !referenced.contains(&name) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    Ok(())
}

fn extract_attachments(
    attachments: &mut [Value],
    dir: &Path,
    prefix: &str,
    referenced: &mut HashSet<String>,
    total: &mut usize,
) -> Result<(), String> {
    for (index, attachment) in attachments.iter_mut().enumerate() {
        let Some(object) = attachment.as_object_mut() else {
            continue;
        };
        if object.get("kind").and_then(Value::as_str) != Some("image") {
            continue;
        }
        if let Some(data_url) = object.get("dataUrl").and_then(Value::as_str) {
            let (ext, bytes) = decode_image_data_url(data_url)?;
            *total = total.saturating_add(bytes.len());
            if *total > MAX_TOTAL_ASSET_BYTES {
                return Err(format!(
                    "会话图片总量不能超过 {} MiB",
                    MAX_TOTAL_ASSET_BYTES / 1024 / 1024
                ));
            }
            let asset = format!("{prefix}-{index}.{ext}");
            validate_asset_name(&asset)?;
            fs::create_dir_all(dir).map_err(|error| format!("创建图片目录失败：{error}"))?;
            fs::write(dir.join(&asset), &bytes)
                .map_err(|error| format!("写入图片失败：{error}"))?;
            object.remove("dataUrl");
            object.insert("asset".into(), json!(asset));
        }
        if let Some(asset) = object.get("asset").and_then(Value::as_str) {
            validate_asset_name(asset)?;
            referenced.insert(asset.to_string());
        }
    }
    Ok(())
}

/// 读取一张会话图片并还原成 data URL；asset 名只能是本会话目录内的文件名。
pub fn get_asset(paths: &Paths, id: &str, asset: &str) -> Result<Value, String> {
    validate_asset_name(asset)?;
    let path = assets_dir(paths, id)?.join(asset);
    let bytes = fs::read(&path).map_err(|error| format!("读取图片失败：{error}"))?;
    if bytes.len() > MAX_ASSET_BYTES {
        return Err("图片超过大小上限".to_string());
    }
    let mime = mime_of_asset(asset).ok_or_else(|| "不支持的图片扩展名".to_string())?;
    Ok(json!({
        "id": id,
        "asset": asset,
        "mime": mime,
        "dataUrl": format!("data:{mime};base64,{}", encode_base64(&bytes)),
    }))
}

fn validate_asset_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 128
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.')
    {
        return Err("非法图片引用".to_string());
    }
    if mime_of_asset(name).is_none() {
        return Err("不支持的图片扩展名".to_string());
    }
    Ok(())
}

fn decode_image_data_url(data_url: &str) -> Result<(&'static str, Vec<u8>), String> {
    let rest = data_url
        .strip_prefix("data:image/")
        .ok_or_else(|| "图片附件必须是 data:image/...".to_string())?;
    let (meta, payload) = rest
        .split_once(',')
        .ok_or_else(|| "图片 data URL 缺少逗号".to_string())?;
    let (subtype, encoding) = meta
        .split_once(';')
        .ok_or_else(|| "图片 data URL 缺少 base64 标记".to_string())?;
    if encoding != "base64" {
        return Err("图片 data URL 必须是 base64".to_string());
    }
    let ext = match subtype {
        "png" => "png",
        "jpeg" | "jpg" => "jpg",
        "webp" => "webp",
        "gif" => "gif",
        "svg+xml" => "svg",
        _ => return Err("只支持 png/jpeg/webp/gif/svg 图片".to_string()),
    };
    let bytes = decode_base64(payload.trim())?;
    if bytes.len() > MAX_ASSET_BYTES {
        return Err(format!(
            "单张图片不能超过 {} MiB",
            MAX_ASSET_BYTES / 1024 / 1024
        ));
    }
    Ok((ext, bytes))
}

fn mime_of_asset(name: &str) -> Option<&'static str> {
    match Path::new(name).extension().and_then(|value| value.to_str()) {
        Some("png") => Some("image/png"),
        Some("jpg") | Some("jpeg") => Some("image/jpeg"),
        Some("webp") => Some("image/webp"),
        Some("gif") => Some("image/gif"),
        Some("svg") => Some("image/svg+xml"),
        _ => None,
    }
}

fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0u8;
    for byte in input.bytes() {
        if byte == b'=' || byte.is_ascii_whitespace() {
            continue;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err("图片 base64 非法".to_string()),
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

pub(crate) fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        out.push(TABLE[(first >> 2) as usize] as char);
        out.push(TABLE[(((first & 0b11) << 4) | (second >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((second & 0b1111) << 2) | (third >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(third & 0b111111) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn get(paths: &Paths, id: &str) -> Result<Value, String> {
    let path = session_path(paths, id)?;
    read_session(&path)
}

pub fn list(paths: &Paths, project_id: Option<&str>, page_id: Option<&str>) -> Vec<Value> {
    let _ = cleanup(paths, RETENTION_DAYS);
    let mut sessions = Vec::new();
    let Ok(entries) = fs::read_dir(sessions_dir(paths)) else {
        return sessions;
    };
    for entry in entries.filter_map(Result::ok) {
        if entry.path().extension().and_then(|value| value.to_str()) != Some("json") {
            continue;
        }
        let Ok(session) = read_session(&entry.path()) else {
            continue;
        };
        if let Some(project) = project_id {
            if session.get("projectId").and_then(Value::as_str) != Some(project) {
                continue;
            }
        }
        if let Some(page) = page_id {
            if session.get("pageId").and_then(Value::as_str) != Some(page) {
                continue;
            }
        }
        sessions.push(summary(&session));
    }
    sessions.sort_by(|left, right| {
        number(right, "updatedAt")
            .unwrap_or(0)
            .cmp(&number(left, "updatedAt").unwrap_or(0))
    });
    sessions
}

pub fn delete(paths: &Paths, id: &str) -> Result<(), String> {
    let path = session_path(paths, id)?;
    if !path.is_file() {
        return Err(format!("会话不存在：{id}"));
    }
    fs::remove_file(&path).map_err(|error| format!("删除会话失败：{error}"))?;
    let _ = fs::remove_dir_all(assets_dir(paths, id)?);
    Ok(())
}

/// 删除超过保留期的会话；返回删除数量。打开/保存/列表时顺手执行，不依赖常驻任务。
pub fn cleanup(paths: &Paths, days: u64) -> Result<usize, String> {
    let days = days.max(1);
    let cutoff = now_millis().saturating_sub(days.saturating_mul(24 * 60 * 60 * 1000));
    let dir = sessions_dir(paths);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(0);
    };
    let mut removed = 0;
    for entry in entries.filter_map(Result::ok) {
        if entry.path().extension().and_then(|value| value.to_str()) != Some("json") {
            continue;
        }
        let Ok(session) = read_session(&entry.path()) else {
            continue;
        };
        let updated = number(&session, "updatedAt").unwrap_or(0);
        let closed = number(&session, "closedAt").unwrap_or(0);
        let expired = updated < cutoff || (closed > 0 && closed < cutoff);
        if expired && fs::remove_file(entry.path()).is_ok() {
            if let Some(id) = entry.path().file_stem().and_then(|value| value.to_str()) {
                let _ = fs::remove_dir_all(assets_dir(paths, id).unwrap_or_default());
            }
            removed += 1;
        }
    }
    Ok(removed)
}

fn read_session(path: &Path) -> Result<Value, String> {
    let bytes = fs::read(path).map_err(|error| format!("读取会话失败：{error}"))?;
    if bytes.len() > MAX_SESSION_BYTES {
        return Err("会话文件超过大小上限".to_string());
    }
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|error| format!("解析会话失败：{error}"))?;
    if format_of(&value) != Some(FORMAT) {
        return Err("不是 WebXUI refine 会话".to_string());
    }
    Ok(value)
}

fn image_count(session: &Value) -> usize {
    let mut count = 0;
    if let Some(messages) = session.get("messages").and_then(Value::as_array) {
        for message in messages {
            if let Some(attachments) = message.get("attachments").and_then(Value::as_array) {
                count += attachments
                    .iter()
                    .filter(|attachment| {
                        attachment.get("kind").and_then(Value::as_str) == Some("image")
                    })
                    .count();
            }
        }
    }
    if let Some(attachments) = session.get("attachments").and_then(Value::as_array) {
        count += attachments
            .iter()
            .filter(|attachment| attachment.get("kind").and_then(Value::as_str) == Some("image"))
            .count();
    }
    count
}

fn summary(session: &Value) -> Value {
    json!({
        "id": session.get("id").cloned().unwrap_or(Value::Null),
        "title": session.get("title").cloned().unwrap_or(Value::Null),
        "projectId": session.get("projectId").cloned().unwrap_or(Value::Null),
        "pageId": session.get("pageId").cloned().unwrap_or(Value::Null),
        "mode": session.get("mode").cloned().unwrap_or(Value::Null),
        "status": session.get("status").cloned().unwrap_or(Value::Null),
        "createdAt": session.get("createdAt").cloned().unwrap_or(Value::Null),
        "updatedAt": session.get("updatedAt").cloned().unwrap_or(Value::Null),
        "closedAt": session.get("closedAt").cloned().unwrap_or(Value::Null),
        "messages": session.get("messages").and_then(Value::as_array).map_or(0, Vec::len),
        "runs": session.get("runs").and_then(Value::as_array).map_or(0, Vec::len),
        "images": image_count(session),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths(name: &str) -> Paths {
        let root =
            std::env::temp_dir().join(format!("webxui-refine-sessions-{name}-{}", now_millis()));
        let _ = fs::remove_dir_all(&root);
        Paths {
            web: PathBuf::new(),
            data: root,
        }
    }

    #[test]
    fn saves_lists_filters_and_reads() {
        let paths = temp_paths("list");
        let saved = save(
            &paths,
            &json!({
                "id": "s1",
                "projectId": "p1",
                "pageId": "home",
                "title": "首页",
                "mode": "single",
                "messages": [{ "role": "user", "content": "hi" }],
                "runs": []
            }),
        )
        .expect("save");
        assert_eq!(saved["format"], FORMAT);
        assert_eq!(saved["createdAt"], saved["updatedAt"]);

        let sessions = list(&paths, Some("p1"), Some("home"));
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0]["id"], "s1");
        assert_eq!(sessions[0]["messages"], 1);

        assert!(list(&paths, Some("p2"), None).is_empty());
        assert_eq!(get(&paths, "s1").expect("get")["title"], "首页");
        delete(&paths, "s1").expect("delete");
        assert!(get(&paths, "s1").is_err());
        let _ = fs::remove_dir_all(paths.data);
    }

    #[test]
    fn rejects_unsafe_or_oversized_sessions() {
        let paths = temp_paths("reject");
        assert!(save(
            &paths,
            &json!({ "id": "../escape", "messages": [], "runs": [] })
        )
        .is_err());
        let many = (0..=MAX_MESSAGES)
            .map(|_| json!({ "role": "user" }))
            .collect::<Vec<_>>();
        assert!(save(
            &paths,
            &json!({ "id": "too-many", "messages": many, "runs": [] })
        )
        .is_err());
        let _ = fs::remove_dir_all(paths.data);
    }

    #[test]
    fn extracts_and_reads_images_then_removes_assets() {
        let paths = temp_paths("images");
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/p9sAAAAASUVORK5CYII=";
        let saved = save(
            &paths,
            &json!({
                "id": "with-image",
                "messages": [{
                    "role": "user",
                    "attachments": [{
                        "kind": "image",
                        "name": "shot.png",
                        "mime": "image/png",
                        "dataUrl": format!("data:image/png;base64,{png}")
                    }]
                }],
                "runs": []
            }),
        )
        .expect("save image");
        let attachment = &saved["messages"][0]["attachments"][0];
        assert!(attachment.get("dataUrl").is_none());
        let asset = attachment["asset"].as_str().expect("asset");
        assert!(assets_dir(&paths, "with-image")
            .expect("dir")
            .join(asset)
            .is_file());
        assert!(get_asset(&paths, "with-image", "../shot.png").is_err());
        let restored = get_asset(&paths, "with-image", asset).expect("get asset");
        assert!(restored["dataUrl"]
            .as_str()
            .unwrap_or("")
            .starts_with("data:image/png;base64,"));

        save(
            &paths,
            &json!({ "id": "with-image", "messages": [], "runs": [] }),
        )
        .expect("save without images");
        assert!(!assets_dir(&paths, "with-image")
            .expect("dir")
            .join(asset)
            .exists());

        save(&paths, &saved).expect("save with ref");
        delete(&paths, "with-image").expect("delete");
        assert!(!assets_dir(&paths, "with-image").expect("dir").exists());
        let _ = fs::remove_dir_all(paths.data);
    }

    #[test]
    fn cleanup_removes_expired_sessions() {
        let paths = temp_paths("cleanup");
        let old = save(
            &paths,
            &json!({ "id": "old", "updatedAt": 1, "messages": [], "runs": [] }),
        )
        .expect("save");
        assert!(old["updatedAt"].as_u64().unwrap_or(0) > 1);
        // 直接构造旧文件，绕过 save 覆盖 updatedAt。
        let path = session_path(&paths, "old").expect("path");
        let mut value = get(&paths, "old").expect("read");
        value["updatedAt"] = json!(1);
        fs::write(&path, serde_json::to_vec(&value).expect("json")).expect("write old");
        let removed = cleanup(&paths, 30).expect("cleanup");
        assert_eq!(removed, 1);
        assert!(get(&paths, "old").is_err());
        let _ = fs::remove_dir_all(paths.data);
    }
}
