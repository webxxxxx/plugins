//! 标准 spk 工作区发布：读取 package/manifest.json 应用元数据，经宿主
//! template.build 构建项目 Vite/Rust 产物，再交给 store.publish；写入
//! releases/<version>.json 供工作台发布历史与回滚读取。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};
use svcd_plugin::{CallError, Peer};

use crate::workbench::{self, Workbench};

pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (index, word) in chunk.chunks_exact(4).enumerate() {
            w[index] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for index in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let temp1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(w[index]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let temp2 = s0.wrapping_add(maj);
            v[7] = v[6];
            v[6] = v[5];
            v[5] = v[4];
            v[4] = v[3].wrapping_add(temp1);
            v[3] = v[2];
            v[2] = v[1];
            v[1] = v[0];
            v[0] = temp1.wrapping_add(temp2);
        }
        for (index, slot) in h.iter_mut().enumerate() {
            *slot = slot.wrapping_add(v[index]);
        }
    }
    h.iter().map(|word| format!("{word:08x}")).collect()
}


fn peer_json(value: Value) -> Result<Value, String> {
    match value {
        Value::String(text) => {
            Ok(serde_json::from_str::<Value>(&text).unwrap_or_else(|_| Value::String(text)))
        }
        other => Ok(other),
    }
}

fn store_error(error: CallError) -> String {
    match error {
        CallError::Unauthorized => "系统组件 store 未安装或未启用：去 设置 → 系统组件 安装 store".to_string(),
        CallError::Unavailable => "本宿主不支持插件调 core（svcd.call 桥不可用），先升级 svcd".to_string(),
        CallError::NotCapability => "当前 store 系统组件没有发布能力：升级 store 到支持发布的版本".to_string(),
        other => format!("系统组件 store 调用失败：{other}"),
    }
}

fn template_error(error: CallError) -> String {
    match error {
        CallError::Unauthorized => "系统组件 template 未安装或未启用：去 设置 → 系统组件 安装 template".to_string(),
        CallError::Unavailable => "本宿主不支持插件调 core（svcd.call 桥不可用），先升级 svcd".to_string(),
        CallError::NotCapability => "当前 template 系统组件不支持模板构建能力：升级 template".to_string(),
        other => format!("系统组件 template 调用失败：{other}"),
    }
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn publish_platform_host() -> Option<String> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("x86_64-pc-windows-msvc".into()),
        ("linux", "x86_64") => Some("x86_64-unknown-linux-musl".into()),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-musl".into()),
        ("macos", "aarch64") => Some("aarch64-apple-darwin".into()),
        ("macos", "x86_64") => Some("x86_64-apple-darwin".into()),
        _ => None,
    }
}

/// 从标准工程 `package/manifest.json` 读取应用元数据。
pub fn workspace_app(root: &Path) -> Result<Value, String> {
    let manifest_path = root.join("package").join("manifest.json");
    let text = fs::read_to_string(&manifest_path)
        .map_err(|error| format!("读取 {} 失败：{error}", manifest_path.display()))?;
    let manifest: Value = serde_json::from_str(&text)
        .map_err(|error| format!("{} 不是有效 JSON：{error}", manifest_path.display()))?;
    let id = manifest
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| "package/manifest.json 缺少 id".to_string())?;
    let version = manifest
        .get("version")
        .and_then(Value::as_str)
        .filter(|version| !version.trim().is_empty())
        .unwrap_or("0.1.0");
    Ok(json!({
        "id": id,
        "name": manifest.get("name").and_then(Value::as_str).unwrap_or(id),
        "version": version,
        "desc": manifest.get("desc").and_then(Value::as_str).unwrap_or(""),
        "platforms": manifest.get("platforms").cloned().unwrap_or(json!([])),
    }))
}

pub fn previous_release(root: &Path, current_version: &str) -> Result<Option<Value>, String> {
    let dir = root.join("releases");
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(None);
    };
    let mut best: Option<(u64, Value)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        if path.file_name().and_then(|name| name.to_str()) == Some("pending.json") {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else { continue };
        let Ok(value) = serde_json::from_slice::<Value>(&bytes) else { continue };
        if value.get("version").and_then(Value::as_str) == Some(current_version) {
            continue;
        }
        let at = value.get("publishedAtMs").and_then(Value::as_u64).unwrap_or(0);
        if best.as_ref().is_none_or(|(previous, _)| at >= *previous) {
            best = Some((at, value));
        }
    }
    Ok(best.map(|(_, value)| value))
}

pub fn write_release_metadata(root: &Path, metadata: &Value) -> Result<PathBuf, String> {
    let version = metadata
        .get("version")
        .and_then(Value::as_str)
        .filter(|version| {
            !version.is_empty()
                && version
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '+' | '-'))
        })
        .ok_or_else(|| "发布元数据缺少合法 version".to_string())?;
    let dir = root.join("releases");
    fs::create_dir_all(&dir).map_err(|error| format!("创建 {} 失败：{error}", dir.display()))?;
    let path = dir.join(format!("{version}.json"));
    let bytes = serde_json::to_vec_pretty(metadata).map_err(|error| error.to_string())?;
    fs::write(&path, bytes).map_err(|error| format!("写入 {} 失败：{error}", path.display()))?;
    Ok(path)
}

fn git_head(root: &Path) -> Option<String> {
    let mut command = std::process::Command::new("git");
    command
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "HEAD"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// 标准工作区发布：template.build 构建 → store.publish 发布 → 写 release 元数据。
pub fn publish_workspace(
    peer: &Peer,
    workbench: &Workbench,
    arguments: &Value,
) -> Result<Value, String> {
    let workspace = arguments
        .get("workspace")
        .and_then(Value::as_str)
        .ok_or_else(|| "publish_workspace 需要 workspace（绝对路径）".to_string())?;
    let root = PathBuf::from(workspace);
    if !root.is_absolute() {
        return Err("workspace 必须是绝对路径".to_string());
    }
    let target = arguments
        .get("target")
        .cloned()
        .ok_or_else(|| "publish_workspace 需要 target（本地目录 / GitHub / Gitee）".to_string())?;
    let mode = arguments
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("thin")
        .to_string();
    let app_manifest = workspace_app(&root)?;
    let app_id = app_manifest["id"].as_str().unwrap_or("").to_string();
    let platform = arguments
        .get("platform")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            app_manifest
                .get("platforms")
                .and_then(Value::as_array)
                .and_then(|rows| rows.first())
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .or_else(publish_platform_host)
        .ok_or_else(|| "publish_workspace 需要 platform".to_string())?;
    let planned = peer_json(
        peer.call_with_budget(
            "store",
            "publish_plan",
            json!({ "appId": app_id, "version": app_manifest["version"], "target": target }),
            Duration::from_secs(60),
        )
        .map_err(store_error)?,
    )?;
    let next_version = planned
        .get("nextVersion")
        .and_then(Value::as_str)
        .ok_or_else(|| "store 发布计划没有返回 nextVersion".to_string())?
        .to_string();
    let target_plan = planned.get("target").cloned().unwrap_or(target.clone());
    let target_kind = target_plan
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("local")
        .to_string();
    let mut app = app_manifest.clone();
    app["version"] = json!(next_version);
    let _guard = crate::standard_project::prepare_build(&root, &app)?;
    let temp = std::env::temp_dir().join(format!(
        "webxui-publish-{app_id}-{}-{}",
        std::process::id(),
        now_ms()
    ));
    fs::create_dir_all(&temp).map_err(|error| format!("创建 {} 失败：{error}", temp.display()))?;
    let local = target_kind == "local";
    let mut artifacts = Vec::new();
    if local {
        let stage = temp.join(format!("stage-{platform}"));
        let built = peer_json(
            peer.call_with_budget(
                "template",
                "build",
                json!({
                    "dir": root.to_string_lossy(),
                    "verify": true,
                    "fat": false,
                    "platform": platform,
                    "stage": stage.to_string_lossy(),
                }),
                Duration::from_secs(300),
            )
            .map_err(template_error)?,
        )?;
        let package = built
            .get("packages")
            .and_then(Value::as_array)
            .and_then(|packages| packages.first())
            .ok_or_else(|| format!("template build 没有为 {platform} 产出包"))?;
        let stage_path = package
            .get("stage")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("template build 没有返回 {platform} 的 stage"))?;
        artifacts.push(json!({ "platform": platform, "stage": stage_path, "fat": false }));
    } else {
        let built = peer_json(
            peer.call_with_budget(
                "template",
                "build",
                json!({
                    "dir": root.to_string_lossy(),
                    "verify": true,
                    "fat": false,
                    "platform": platform,
                }),
                Duration::from_secs(300),
            )
            .map_err(template_error)?,
        )?;
        if built
            .get("packages")
            .and_then(Value::as_array)
            .map(|packages| packages.is_empty())
            .unwrap_or(true)
        {
            return Err("template build 没有产出任何包".to_string());
        }
    }
    let mut publish_args = json!({
        "appId": app_id,
        "version": next_version,
        "projectDir": root.to_string_lossy(),
        "target": target,
    });
    if local {
        publish_args["artifacts"] = Value::Array(artifacts);
    }
    if let Some(readme) = arguments.get("readme") {
        publish_args["readme"] = readme.clone();
    }
    if let Some(notes) = arguments.get("notes") {
        publish_args["notes"] = notes.clone();
    }
    let published = peer_json(
        peer.call_with_budget("store", "publish", publish_args, Duration::from_secs(600))
            .map_err(store_error)?,
    )?;
    let _ = fs::remove_dir_all(&temp);
    let previous_release = previous_release(&root, &next_version)?
        .and_then(|release| release.get("version").cloned())
        .unwrap_or(Value::Null);
    let released_at = now_ms();
    let git_head = git_head(&root);
    let value = json!({
        "ok": true,
        "appId": app_id,
        "version": next_version,
        "target": published.get("target").cloned().unwrap_or(target_plan),
        "result": published,
        "plan": planned,
    });
    let metadata = json!({
        "appId": app_id,
        "version": next_version,
        "previous_release": previous_release,
        "releasedAt": released_at,
        "gitHead": git_head,
        "sourceRevision": git_head,
        "publishedAtMs": released_at,
        "mode": mode,
        "platform": platform,
        "packaging": "standard",
        "pluginDependencies": [],
        "flowDependencies": [],
        "target": value.get("target"),
        "components": [],
        "flows": [],
        "attachments": workbench::release_attachments(&value),
        "result": value.get("result"),
    });
    let release_path = write_release_metadata(&root, &metadata)?;
    let completed_tickets =
        workbench::attach_completed_tickets(workbench, &root, &release_path).unwrap_or(Value::Null);
    let mut output = value;
    if let Some(object) = output.as_object_mut() {
        object.insert("workspace".to_string(), json!(root.to_string_lossy()));
        object.insert("releasePath".to_string(), json!(release_path.to_string_lossy()));
        object.insert("completedTickets".to_string(), completed_tickets);
    }
    Ok(output)
}
