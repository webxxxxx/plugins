use super::*;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::ExtendedColorType;
use std::io::Cursor;

/// 大图预览：按 1MB 单帧上限生成 JPEG 缩略图，避免把原图 base64 直接塞进响应。
fn image_preview(bytes: &[u8]) -> Result<(String, Vec<u8>), String> {
    let source =
        image::load_from_memory(bytes).map_err(|error| format!("图片解码失败：{error}"))?;
    let mut side = 1600_u32;
    loop {
        let resized = if source.width() > side || source.height() > side {
            source.resize(side, side, FilterType::Triangle)
        } else {
            source.clone()
        };
        let rgb = resized.to_rgb8();
        let mut out = Vec::new();
        let mut cursor = Cursor::new(&mut out);
        JpegEncoder::new_with_quality(&mut cursor, 80)
            .encode(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                ExtendedColorType::Rgb8,
            )
            .map_err(|error| format!("图片编码失败：{error}"))?;
        if out.len() <= PREVIEW_MAX_BYTES as usize || side <= 320 {
            return Ok(("image/jpeg".to_string(), out));
        }
        side = (side * 3 / 4).max(320);
    }
}

impl AgentPlugin {
    pub(super) async fn resolve_file_path(
        &self,
        session_id: Option<SessionId>,
        raw_path: &str,
        workspace_override: Option<&str>,
    ) -> Result<(PathBuf, String), String> {
        let (session_workspace, policy_session_id, root_session_id) = match session_id {
            Some(id) => {
                let meta = self
                    .catalog
                    .meta(id)
                    .ok_or_else(|| format!("会话不存在：{id}"))?;
                (meta.workspace, id, meta.root_session_id)
            }
            None => {
                let session = self.ensure_session().await?;
                (
                    session.workspace().to_path_buf(),
                    session.id(),
                    None,
                )
            }
        };
        let allow_outside =
            self.session_allows_outside_workspace(policy_session_id, root_session_id);
        let session_workspace_canon = std::fs::canonicalize(&session_workspace);
        let workspace_canon = match workspace_override.map(str::trim).filter(|value| !value.is_empty()) {
            Some(raw) => {
                let path = PathBuf::from(raw);
                if !path.is_absolute() {
                    return Err(format!("面板工作区必须是绝对路径：{raw}"));
                }
                let canonical = std::fs::canonicalize(&path)
                    .map_err(|error| format!("面板工作区不存在 {}：{error}", path.display()))?;
                let registered = self.registered_project_roots();
                let same_session_workspace = session_workspace_canon
                    .as_ref()
                    .is_ok_and(|root| root == &canonical);
                if !allow_outside
                    && !same_session_workspace
                    && !registered.contains(&canonical)
                {
                    return Err(format!(
                        "面板工作区不是当前会话或已登记项目根：{}",
                        canonical.display()
                    ));
                }
                canonical
            }
            None => session_workspace_canon.map_err(|error| {
                format!(
                    "当前项目工作区不存在 {}：{error}",
                    session_workspace.display()
                )
            })?,
        };
        let requested = Path::new(raw_path);
        if let Some(found) = resolve_internal_attachment(&self.data_dir, &workspace_canon, requested) {
            return Ok(found);
        }
        let candidate = if requested.is_absolute() {
            requested.to_path_buf()
        } else {
            workspace_canon.join(requested)
        };
        let canonical =
            std::fs::canonicalize(&candidate).map_err(|_| format!("文件不存在：{raw_path}"))?;
        if !canonical.starts_with(&workspace_canon) && !allow_outside {
            return Err(
                "文件路径超出当前项目工作区（仅完全权限会话可访问工作区外文件）".to_string(),
            );
        }
        let metadata = std::fs::metadata(&canonical)
            .map_err(|error| format!("读取文件元数据失败：{error}"))?;
        if !metadata.is_file() {
            return Err("目标不是文件".to_string());
        }
        let relative = canonical
            .strip_prefix(&workspace_canon)
            .unwrap_or(&canonical)
            .to_string_lossy()
            .replace('\\', "/");
        Ok((canonical, relative))
    }


    async fn transcript_image_attachment(
        &self,
        session_id: SessionId,
        raw_path: &str,
    ) -> Option<(AttachmentInfo, ImageInput)> {
        let wanted = raw_path.replace('\\', "/");
        if !wanted.starts_with("attachments/") {
            return None;
        }
        let attachments = {
            let overrides = self.session_overrides.lock().ok()?;
            overrides
                .sessions
                .get(&session_id.to_string())?
                .user_attachments
                .clone()
        };
        let loaded = self.store.load_session(session_id).await.ok().flatten()?;
        let user_messages = loaded
            .messages
            .iter()
            .filter(|message| message.role == Role::User)
            .collect::<Vec<_>>();
        for (turn_index, list) in attachments.iter().enumerate() {
            let Some(message) = user_messages.get(turn_index) else {
                break;
            };
            let mut image_index = 0usize;
            for attachment in list {
                let is_image =
                    attachment.kind == "image" || attachment.mime.starts_with("image/");
                if attachment.path.replace('\\', "/") == wanted {
                    return if is_image {
                        message
                            .images
                            .get(image_index)
                            .filter(|image| !image.data_url.is_empty())
                            .map(|image| (attachment.clone(), image.clone()))
                    } else {
                        None
                    };
                }
                if is_image {
                    image_index += 1;
                }
            }
        }
        None
    }

    pub(super) fn file_preview(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "path" | "workspace") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let session_id = optional_session_id(object)?;
        let workspace = object
            .get("workspace")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let raw_path = object
            .get("path")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "path must be a non-empty string".to_string())?
            .to_string();
        self.runtime.block_on(async {
            let (canonical, relative) = match self
                .resolve_file_path(session_id, &raw_path, workspace.as_deref())
                .await
            {
                Ok(value) => value,
                Err(error) => {
                    if let Some(session_id) = session_id {
                        if let Some((attachment, image)) = self
                            .transcript_image_attachment(session_id, &raw_path)
                            .await
                        {
                            return Ok(json!({
                                "ok": true,
                                "path": attachment.path.replace('\\', "/"),
                                "name": attachment.name,
                                "size": attachment.size,
                                "mime": attachment.mime,
                                "kind": "image",
                                "reveal_supported": false,
                                "data_url": image.data_url,
                            })
                            .to_string());
                        }
                    }
                    return Err(error);
                }
            };
            let metadata = std::fs::metadata(&canonical)
                .map_err(|error| format!("读取文件元数据失败：{error}"))?;
            let size = metadata.len();
            let mime = mime_for_path(&canonical);
            let large_image = mime.starts_with("image/") && size > PREVIEW_MAX_BYTES;
            if size > PREVIEW_MAX_BYTES && !large_image {
                return Err(format!(
                    "文件过大，无法预览：{size} 字节（上限 {PREVIEW_MAX_BYTES} 字节）"
                ));
            }
            if large_image && size > UPLOAD_MAX_BYTES {
                return Err(format!(
                    "图片过大，无法预览：{size} 字节（上限 {UPLOAD_MAX_BYTES} 字节）"
                ));
            }
            let bytes =
                std::fs::read(&canonical).map_err(|error| format!("读取文件失败：{error}"))?;
            let kind = classify_file_kind(&canonical, &bytes);
            let name = canonical
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("file")
                .to_string();
            let mut result = json!({
                "ok": true,
                "path": relative,
                "name": name,
                "size": size,
                "mime": mime,
                "kind": kind,
                "reveal_supported": reveal_supported(),
            });
            if kind == "text" {
                result["text"] = json!(String::from_utf8_lossy(&bytes));
            } else if kind == "image" {
                let (preview_mime, preview_bytes, resized) = if size > PREVIEW_MAX_BYTES {
                    let (preview_mime, preview_bytes) = image_preview(&bytes)?;
                    (preview_mime, preview_bytes, true)
                } else {
                    (mime.to_string(), bytes.clone(), false)
                };
                let encoded =
                    base64::engine::general_purpose::STANDARD.encode(&preview_bytes);
                result["mime"] = json!(preview_mime);
                result["size"] = json!(preview_bytes.len());
                result["data_url"] = json!(format!("data:{preview_mime};base64,{encoded}"));
                if resized {
                    result["preview_resized"] = json!(true);
                }
            }
            Ok(result.to_string())
        })
    }


    /// 把工作区/内部附件作为宿主 blob 返回：浏览器可直接下载原文件，
    /// 不受插件单帧 1MiB 的 base64 限制。
    pub(super) fn file_blob(&self, arguments: &Value) -> Result<ToolOutcome, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "path" | "workspace") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let session_id = optional_session_id(object)?;
        let workspace = object
            .get("workspace")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let raw_path = object
            .get("path")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "path must be a non-empty string".to_string())?
            .to_string();
        let (canonical, _) = self.runtime.block_on(async {
            self.resolve_file_path(session_id, &raw_path, workspace.as_deref())
                .await
        })?;
        let metadata =
            std::fs::metadata(&canonical).map_err(|error| format!("读取文件元数据失败：{error}"))?;
        if !metadata.is_file() {
            return Err("目标不是文件".to_string());
        }
        if metadata.len() > svcd_plugin::blob::MAX_BLOB_BYTES {
            return Err(format!(
                "文件过大，无法预览：{} 字节（上限 {} 字节）",
                metadata.len(),
                svcd_plugin::blob::MAX_BLOB_BYTES
            ));
        }
        let temp = std::env::var_os("SVCD_TEMP_DIR")
            .map(PathBuf::from)
            .ok_or_else(|| "没有 SVCD_TEMP_DIR：文件 blob 只能在宿主里返回".to_string())?;
        let name = canonical
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("file");
        let mime = mime_for_path(&canonical);
        let mut writer = svcd_plugin::blob::BlobWriter::create_in(&temp, name, mime)?;
        let mut file = std::fs::File::open(&canonical)
            .map_err(|error| format!("打开文件失败：{error}"))?;
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let count = std::io::Read::read(&mut file, &mut buffer)
                .map_err(|error| format!("读取文件失败：{error}"))?;
            if count == 0 {
                break;
            }
            writer.write_all(&buffer[..count])?;
        }
        Ok(writer.finish())
    }

    pub(super) fn file_download(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "path" | "workspace") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let session_id = optional_session_id(object)?;
        let workspace = object
            .get("workspace")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let raw_path = object
            .get("path")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "path must be a non-empty string".to_string())?
            .to_string();
        self.runtime.block_on(async {
            let (canonical, relative) = self.resolve_file_path(session_id, &raw_path, workspace.as_deref()).await?;
            let metadata = std::fs::metadata(&canonical)
                .map_err(|error| format!("读取文件元数据失败：{error}"))?;
            let size = metadata.len();
            if size > DOWNLOAD_MAX_BYTES {
                return Err(format!(
                    "文件过大，无法下载：{size} 字节（上限 {DOWNLOAD_MAX_BYTES} 字节）"
                ));
            }
            let bytes =
                std::fs::read(&canonical).map_err(|error| format!("读取文件失败：{error}"))?;
            let mime = mime_for_path(&canonical);
            let name = canonical
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("file")
                .to_string();
            let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
            Ok(json!({
                "ok": true,
                "path": relative,
                "name": name,
                "size": size,
                "mime": mime,
                "base64": encoded,
            })
            .to_string())
        })
    }


    pub(super) fn reveal_path(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "path" | "workspace") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let session_id = optional_session_id(object)?;
        let workspace = object
            .get("workspace")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let raw_path = object
            .get("path")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "path must be a non-empty string".to_string())?
            .to_string();
        self.runtime.block_on(async {
            let (canonical, relative) = self.resolve_file_path(session_id, &raw_path, workspace.as_deref()).await?;
            if !reveal_supported() {
                return Err("当前平台不支持在资源管理器中定位文件".to_string());
            }
            reveal_in_file_manager(&canonical, &self.data_dir.join("tmp"))?;
            Ok(json!({"ok": true, "path": relative}).to_string())
        })
    }


    pub(super) fn file_suggest(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "query" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let query = object
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let root = self.runtime.block_on(async {
            let state = self.state.lock().await;
            if let Some(active) = &state.active {
                active.session.workspace().to_path_buf()
            } else {
                self.workspace.clone()
            }
        });
        let mut files = Vec::new();
        let mut stack = vec![root.clone()];
        let mut scanned = 0_usize;
        while let Some(dir) = stack.pop() {
            if scanned > 4000 || files.len() >= 200 {
                break;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                scanned += 1;
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.')
                    || matches!(name.as_str(), "target" | "node_modules" | "dist")
                {
                    continue;
                }
                let path = entry.path();
                if path.is_dir() {
                    if !is_internal_attachments_dir(path.strip_prefix(&root).unwrap_or(&path)) {
                        stack.push(path);
                    }
                } else if let Ok(relative) = path.strip_prefix(&root) {
                    let relative = relative.to_string_lossy().replace('\\', "/");
                    if query.is_empty() || relative.to_lowercase().contains(&query) {
                        files.push(relative);
                    }
                }
            }
        }
        files.sort();
        files.truncate(60);
        Ok(json!({"ok": true, "files": files}).to_string())
    }


    pub(super) fn attachment_upload(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if !matches!(key.as_str(), "session_id" | "name" | "mime" | "blob") {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "name must be a non-empty string".to_string())?
            .to_string();
        let mime = object
            .get("mime")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("application/octet-stream")
            .to_string();
        let blob = svcd_plugin::blob::blob_argument(arguments, "blob")?
            .filter(|blob| !blob.id.trim().is_empty())
            .ok_or_else(|| {
                "blob 参数缺失：网页端先用 uploadBlob 上传，再传 blobArg(id)".to_string()
            })?;
        let source = std::fs::metadata(&blob.path)
            .map_err(|error| format!("读取上传内容失败：{error}"))?;
        if !source.is_file() {
            return Err("上传内容不是文件".to_string());
        }
        let size = source.len();
        if size > UPLOAD_MAX_BYTES {
            return Err(format!(
                "附件过大（最大 {}MB）",
                UPLOAD_MAX_BYTES / 1024 / 1024
            ));
        }
        self.runtime.block_on(async {
            let session_id = match requested {
                Some(id) => {
                    if !self.catalog.contains(id) {
                        return Err(format!("会话不存在：{id}"));
                    }
                    id
                }
                None => self.ensure_session().await?.id(),
            };
            let safe_name = safe_attachment_name(&name);
            let directory = self.data_dir.join("attachments").join(session_id.to_string());
            std::fs::create_dir_all(&directory)
                .map_err(|error| format!("创建附件目录失败：{error}"))?;
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            let filename = format!("{timestamp}-{safe_name}");
            let path = directory.join(&filename);
            let copied = std::fs::copy(&blob.path, &path)
                .map_err(|error| format!("保存附件失败：{error}"))?;
            if copied != size {
                let _ = std::fs::remove_file(&path);
                return Err("保存附件失败：写入字节数与上传内容不一致".to_string());
            }
            let sha256 = saved_attachment_sha256(&path)?;
            let kind = attachment_kind(&mime);
            let relative = format!("attachments/{session_id}/{filename}");
            Ok(json!({
                "ok": true,
                "attachment": {
                    "name": name,
                    "path": relative,
                    "mime": mime,
                    "kind": kind,
                    "size": size,
                    "sha256": sha256,
                },
            })
            .to_string())
        })
    }

    pub(super) fn cleanup_session_context(&self, session_id: SessionId) {
        let directory = self
            .data_dir
            .join("context")
            .join("sessions")
            .join(session_id.to_string());
        match std::fs::remove_dir_all(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                log_warn!("清理会话上下文目录失败 {}：{error}", directory.display());
            }
        }
    }

    pub(super) fn cleanup_session_attachments(
        &self,
        session_id: SessionId,
        deleted_paths: &[String],
    ) {
        let attachments_root = self.data_dir.join("attachments");
        let remaining: HashSet<String> = {
            let overrides = self
                .session_overrides
                .lock()
                .expect("session override lock poisoned");
            overrides
                .sessions
                .values()
                .flat_map(|entry| entry.user_attachments.iter().flatten())
                .map(|attachment| attachment.path.replace('\\', "/"))
                .collect()
        };
        let session_dir = attachments_root.join(session_id.to_string());
        let mut candidates: HashSet<String> = deleted_paths
            .iter()
            .map(|path| path.replace('\\', "/"))
            .collect();
        if let Ok(entries) = std::fs::read_dir(&session_dir) {
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str() {
                    if entry.path().is_file() {
                        candidates.insert(format!("attachments/{session_id}/{name}"));
                    }
                }
            }
        }
        let mut dirs = HashSet::from([session_dir]);
        for relative in candidates {
            if remaining.contains(&relative) {
                continue;
            }
            let path = Path::new(&relative);
            if path.is_absolute()
                || !path.starts_with("attachments")
                || path.components().any(|component| {
                    matches!(
                        component,
                        std::path::Component::ParentDir
                            | std::path::Component::RootDir
                            | std::path::Component::Prefix(_)
                    )
                })
            {
                continue;
            }
            let file = self.data_dir.join(path);
            if let Some(parent) = file.parent() {
                dirs.insert(parent.to_path_buf());
            }
            if file.is_file() {
                if let Err(error) = std::fs::remove_file(&file) {
                    log_warn!("清理会话附件失败 {}：{error}", file.display());
                }
            }
        }
        for directory in dirs {
            if directory == attachments_root || !directory.starts_with(&attachments_root) {
                continue;
            }
            let empty = std::fs::read_dir(&directory)
                .ok()
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(false);
            if empty {
                if let Err(error) = std::fs::remove_dir(&directory) {
                    log_warn!("清理会话附件目录失败 {}：{error}", directory.display());
                }
            }
        }
    }
}

/// 内部附件新位置在插件 data 目录；旧工作区 `attachments/...` 仍可作为回退读取。
pub(super) fn resolve_internal_attachment(
    data_dir: &Path,
    workspace: &Path,
    requested: &Path,
) -> Option<(PathBuf, String)> {
    if requested.is_absolute()
        || requested.components().next()?.as_os_str() != "attachments"
    {
        return None;
    }
    let relative = requested.to_string_lossy().replace('\\', "/");
    if let Ok(root) = std::fs::canonicalize(data_dir.join("attachments")) {
        if let Ok(canonical) = std::fs::canonicalize(data_dir.join(requested)) {
            if canonical.starts_with(&root) && canonical.is_file() {
                return Some((canonical, relative));
            }
        }
    }
    if let Ok(canonical) = std::fs::canonicalize(workspace.join(requested)) {
        if canonical.starts_with(workspace) && canonical.is_file() {
            return Some((canonical, relative));
        }
    }
    None
}


pub(super) const PREVIEW_MAX_BYTES: u64 = 480 * 1024;


pub(super) const DOWNLOAD_MAX_BYTES: u64 = 640 * 1024;


pub(super) const UPLOAD_MAX_BYTES: u64 = 20 * 1024 * 1024;


pub(super) const EXPORT_MAX_TEXT_CHARS: usize = 300_000;


pub(super) const JOB_OUTPUT_MAX_CHARS: usize = 300_000;


pub(super) fn lower_extension(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}


pub(super) fn mime_for_path(path: &Path) -> &'static str {
    match lower_extension(path).as_str() {
        "txt" | "log" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "json" => "application/json",
        "jsonc" => "application/json",
        "toml" => "application/toml",
        "yaml" | "yml" => "application/yaml",
        "xml" => "application/xml",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" | "cjs" => "text/javascript",
        "ts" | "tsx" | "jsx" => "text/typescript",
        "rs" => "text/x-rust",
        "py" => "text/x-python",
        "java" | "kt" => "text/x-java",
        "go" => "text/x-go",
        "c" | "h" => "text/x-c",
        "cc" | "cpp" | "cxx" | "hpp" => "text/x-c++",
        "cs" => "text/x-csharp",
        "sh" | "bash" | "zsh" | "ps1" => "text/x-shellscript",
        "sql" => "application/sql",
        "csv" => "text/csv",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "gz" | "tgz" => "application/gzip",
        _ => "application/octet-stream",
    }
}


pub(super) fn classify_file_kind(path: &Path, bytes: &[u8]) -> &'static str {
    let mime = mime_for_path(path);
    if mime.starts_with("image/") {
        return "image";
    }
    if mime.starts_with("text/")
        || matches!(
            mime,
            "application/json"
                | "application/toml"
                | "application/yaml"
                | "application/xml"
                | "application/sql"
        )
    {
        return "text";
    }
    if !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok() {
        return "text";
    }
    "other"
}
