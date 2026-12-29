use super::*;

impl AgentPlugin {
    /// 轻量路径存在性检查：不读取内容，沿用 file_preview 的工作区/附件解析与围栏。
    pub(super) fn file_exists(&self, arguments: &Value) -> Result<String, String> {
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
        let resolved = self.runtime.block_on(async {
            self.resolve_file_path(session_id, &raw_path, workspace.as_deref())
                .await
        });
        match resolved {
            Ok((canonical, _)) => {
                let metadata = std::fs::metadata(&canonical)
                    .map_err(|error| format!("读取文件元数据失败：{error}"))?;
                Ok(json!({
                    "exists": true,
                    "kind": if metadata.is_dir() { "directory" } else { "file" },
                    "size": metadata.len(),
                })
                .to_string())
            }
            Err(error) if error.starts_with("文件不存在：") => {
                Ok(json!({ "exists": false }).to_string())
            }
            Err(error) => Err(error),
        }
    }
}
