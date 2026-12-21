use super::*;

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
                    .store
                    .list_sessions()
                    .map_err(|error| format!("读取会话列表失败：{error}"))?
                    .into_iter()
                    .find(|meta| meta.id == id)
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
        let session_workspace_canon = std::fs::canonicalize(&session_workspace)
            .map_err(|error| format!("当前项目工作区不存在 {}：{error}", session_workspace.display()))?;
        let allow_outside =
            self.session_allows_outside_workspace(policy_session_id, root_session_id);
        let workspace_canon = match workspace_override.map(str::trim).filter(|value| !value.is_empty()) {
            Some(raw) => {
                let path = PathBuf::from(raw);
                if !path.is_absolute() {
                    return Err(format!("面板工作区必须是绝对路径：{raw}"));
                }
                let canonical = std::fs::canonicalize(&path)
                    .map_err(|error| format!("面板工作区不存在 {}：{error}", path.display()))?;
                let registered = project_names(&self.workspace)
                    .map(|names| canonical_workspaces(&self.workspace, names))
                    .unwrap_or_default();
                if !allow_outside
                    && canonical != session_workspace_canon
                    && !registered.contains(&canonical)
                {
                    return Err(format!(
                        "面板工作区不是当前会话或已登记项目根：{}",
                        canonical.display()
                    ));
                }
                canonical
            }
            None => session_workspace_canon,
        };
        let requested = Path::new(raw_path);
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
            let (canonical, relative) = self.resolve_file_path(session_id, &raw_path, workspace.as_deref()).await?;
            let metadata = std::fs::metadata(&canonical)
                .map_err(|error| format!("读取文件元数据失败：{error}"))?;
            let size = metadata.len();
            if size > PREVIEW_MAX_BYTES {
                return Err(format!(
                    "文件过大，无法预览：{size} 字节（上限 {PREVIEW_MAX_BYTES} 字节）"
                ));
            }
            let bytes =
                std::fs::read(&canonical).map_err(|error| format!("读取文件失败：{error}"))?;
            let mime = mime_for_path(&canonical);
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
                let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
                result["data_url"] = json!(format!("data:{mime};base64,{encoded}"));
            }
            Ok(result.to_string())
        })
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
            if !matches!(key.as_str(), "session_id" | "name" | "mime" | "data_base64") {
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
        let encoded = object
            .get("data_base64")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "data_base64 must be a non-empty string".to_string())?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|_| "data_base64 不是有效的 base64".to_string())?;
        if bytes.len() > UPLOAD_MAX_BYTES {
            return Err("附件过大，单帧上传上限约 512KB（base64 后需小于 1MB）".to_string());
        }
        self.runtime.block_on(async {
            let (session_id, workspace) = match requested {
                Some(id) => {
                    let meta = self
                        .store
                        .list_sessions()
                        .map_err(|error| format!("读取会话列表失败：{error}"))?
                        .into_iter()
                        .find(|meta| meta.id == id)
                        .ok_or_else(|| format!("会话不存在：{id}"))?;
                    (id, meta.workspace)
                }
                None => {
                    let session = self.ensure_session().await?;
                    (session.id(), session.workspace().to_path_buf())
                }
            };
            let safe_name = safe_attachment_name(&name);
            let directory = workspace.join("attachments").join(session_id.to_string());
            std::fs::create_dir_all(&directory)
                .map_err(|error| format!("创建附件目录失败：{error}"))?;
            let timestamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            let filename = format!("{timestamp}-{safe_name}");
            let path = directory.join(&filename);
            std::fs::write(&path, &bytes).map_err(|error| format!("保存附件失败：{error}"))?;
            let kind = if mime.starts_with("image/") {
                "image"
            } else if mime.starts_with("text/")
                || matches!(mime.as_str(), "application/json" | "application/pdf")
            {
                "text"
            } else {
                "other"
            };
            let relative = format!("attachments/{session_id}/{filename}");
            Ok(json!({
                "ok": true,
                "attachment": {
                    "name": name,
                    "path": relative,
                    "mime": mime,
                    "kind": kind,
                    "size": bytes.len(),
                },
            })
            .to_string())
        })
    }

}

pub(super) const PREVIEW_MAX_BYTES: u64 = 480 * 1024;


pub(super) const DOWNLOAD_MAX_BYTES: u64 = 640 * 1024;


pub(super) const UPLOAD_MAX_BYTES: usize = 512 * 1024;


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
