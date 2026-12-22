use super::*;

/// 工作空间项目判定：目录本身存在且内部有 `.scratch` 目录。
pub(super) fn is_project_dir(path: &Path) -> bool {
    path.is_dir() && path.join(".scratch").is_dir()
}


/// 工作空间根下的指定名称项目判定（校验名称合法性并检查 `.scratch`）。
pub(super) fn is_workspace_project(root: &Path, name: &str) -> bool {
    validate_project_name(name).is_ok() && is_project_dir(&root.join(name))
}


impl AgentPlugin {
    pub(super) async fn projects_json(&self) -> Result<Value, String> {
        let names = project_names(&self.workspace)?;
        let metas = self
            .store
            .list_sessions()
            .map_err(|error| format!("读取会话列表失败：{error}"))?;
        let active_project = {
            let state = self.state.lock().await;
            self.active_project_from_state(&state)
        };
        let selected_project = self
            .read_active_project()
            .or_else(|| active_project.clone());
        let mut projects = Vec::with_capacity(names.len());
        for name in &names {
            let count = metas
                .iter()
                .filter(|meta| {
                    project_for_workspace(&self.workspace, &meta.workspace).as_deref()
                        == Some(name.as_str())
                })
                .count();
            projects.push(json!({
                "name": name,
                "path": self.workspace.join(name).display().to_string(),
                "session_count": count,
            }));
        }
        Ok(json!({
            "root": self.workspace.display().to_string(),
            "active_project": active_project,
            "selected_project": selected_project,
            "projects": projects,
        }))
    }


    pub(super) fn projects_list_json(&self) -> Result<String, String> {
        self.runtime.block_on(async {
            let mut value = self.projects_json().await?;
            if let Some(object) = value.as_object_mut() {
                object.insert("ok".to_string(), json!(true));
            }
            Ok(value.to_string())
        })
    }


    pub(super) fn project_create(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "name" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "name must be a string".to_string())?;
        let name = validate_project_name(name)?;
        std::fs::create_dir_all(&self.workspace)
            .map_err(|error| format!("创建工作空间失败 {}：{error}", self.workspace.display()))?;
        let path = self.workspace.join(&name);
        if path.exists() {
            return Err(format!("项目已存在：{name}"));
        }
        std::fs::create_dir(&path)
            .map_err(|error| format!("创建项目失败 {}：{error}", path.display()))?;
        if let Err(error) = std::fs::create_dir(path.join(".scratch")) {
            let _ = std::fs::remove_dir(&path);
            return Err(format!("创建项目失败 {}：{error}", path.display()));
        }
        self.persist_project(&name);
        Ok(json!({
            "ok": true,
            "project": {
                "name": name,
                "path": path.display().to_string(),
            },
        })
        .to_string())
    }


    pub(super) fn project_reveal(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "name" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "name must be a string".to_string())?;
        let name = validate_project_name(name)?;
        let path = self.workspace.join(&name);
        if !is_project_dir(&path) {
            return Err(format!("项目不存在或缺少 .scratch 目录：{name}"));
        }
        if !reveal_supported() {
            return Err("当前平台不支持在资源管理器中打开文件夹".to_string());
        }
        let canonical =
            std::fs::canonicalize(&path).map_err(|error| format!("读取项目目录失败：{error}"))?;
        let root = std::fs::canonicalize(&self.workspace)
            .map_err(|error| format!("读取工作区失败：{error}"))?;
        if !canonical.starts_with(&root) {
            return Err("项目目录超出工作区范围".to_string());
        }
        reveal_in_file_manager(&canonical, &self.data_dir.join("tmp"))?;
        Ok(json!({"ok": true, "name": name, "path": canonical.display().to_string()}).to_string())
    }


    pub(super) fn project_rename(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "name" && key != "new_name" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "name must be a string".to_string())?;
        let new_name = object
            .get("new_name")
            .and_then(Value::as_str)
            .ok_or_else(|| "new_name must be a string".to_string())?;
        let name = validate_project_name(name)?;
        let new_name = validate_project_name(new_name)?;
        if name == new_name {
            return Ok(json!({"ok": true, "project": {"name": name}}).to_string());
        }
        let old_path = self.workspace.join(&name);
        let new_path = self.workspace.join(&new_name);
        if !is_project_dir(&old_path) {
            return Err(format!("项目不存在或缺少 .scratch 目录：{name}"));
        }
        if new_path.exists() {
            return Err(format!("目标项目已存在：{new_name}"));
        }
        self.runtime.block_on(async {
            let mut active_in_old = false;
            let mut closed_id = None;
            {
                let mut state = self.state.lock().await;
                if let Some(active) = state.active.as_ref() {
                    if project_for_workspace(&self.workspace, active.session.workspace()).as_deref()
                        == Some(name.as_str())
                    {
                        if active.running {
                            return Err("项目内会话正在运行，请先停止或等待完成".to_string());
                        }
                        active_in_old = true;
                    }
                }
                if state.background.values().any(|active| {
                    active.running
                        && project_for_workspace(&self.workspace, active.session.workspace())
                            .as_deref()
                            == Some(name.as_str())
                }) {
                    return Err("项目内会话正在运行，请先停止或等待完成".to_string());
                }
                if active_in_old {
                    if let Some(old) = state.active.take() {
                        closed_id = Some(old.id);
                        old.session.close();
                    }
                }
            }
            if let Some(id) = closed_id {
                self.bridge.clear_pending_for_session(id);
            }
            if active_in_old {
                self.clear_active_file();
            }
            std::fs::rename(&old_path, &new_path)
                .map_err(|error| format!("重命名项目目录失败：{error}"))?;
            let metas = self
                .store
                .list_sessions()
                .map_err(|error| format!("读取会话列表失败：{error}"))?;
            for meta in metas {
                if let Ok(relative) = meta.workspace.strip_prefix(&old_path) {
                    // 项目根下的会话直接指向新项目根，避免 join("") 留下尾分隔符造成
                    // 面板/偏好键与项目路径不一致。
                    let workspace = if relative.as_os_str().is_empty() {
                        new_path.clone()
                    } else {
                        new_path.join(relative)
                    };
                    let updated = SessionMeta {
                        workspace,
                        ..meta.clone()
                    };
                    let meta_path = self
                        .store
                        .root()
                        .join("sessions")
                        .join(meta.id.to_string())
                        .join("meta.json");
                    let text = serde_json::to_string_pretty(&updated)
                        .map_err(|error| format!("序列化会话元数据失败：{error}"))?;
                    write_text_atomic(&meta_path, &text)
                        .map_err(|error| format!("更新会话工作区失败：{error}"))?;
                }
            }
            if self.read_active_project().as_deref() == Some(name.as_str()) {
                self.persist_project(&new_name);
            }
            Ok(json!({
                "ok": true,
                "project": {
                    "name": new_name,
                    "path": new_path.display().to_string(),
                },
            })
            .to_string())
        })
    }


    pub(super) fn project_delete(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "name" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| "name must be a string".to_string())?;
        let name = validate_project_name(name)?;
        let path = self.workspace.join(&name);
        if !is_project_dir(&path) {
            return Err(format!("项目不存在或缺少 .scratch 目录：{name}"));
        }
        self.runtime.block_on(async {
            let mut active_in_project = false;
            let mut closed_id = None;
            {
                let mut state = self.state.lock().await;
                if let Some(active) = state.active.as_ref() {
                    if project_for_workspace(&self.workspace, active.session.workspace()).as_deref()
                        == Some(name.as_str())
                    {
                        if active.running {
                            return Err("项目内会话正在运行，请先停止或等待完成".to_string());
                        }
                        active_in_project = true;
                    }
                }
                if state.background.values().any(|active| {
                    active.running
                        && project_for_workspace(&self.workspace, active.session.workspace())
                            .as_deref()
                            == Some(name.as_str())
                }) {
                    return Err("项目内会话正在运行，请先停止或等待完成".to_string());
                }
                if active_in_project {
                    if let Some(old) = state.active.take() {
                        closed_id = Some(old.id);
                        old.session.close();
                    }
                }
            }
            if let Some(id) = closed_id {
                self.bridge.clear_pending_for_session(id);
            }
            if active_in_project {
                self.clear_active_file();
            }
            let metas = self
                .store
                .list_sessions()
                .map_err(|error| format!("读取会话列表失败：{error}"))?;
            let mut removed_ids = Vec::new();
            for meta in metas {
                if project_for_workspace(&self.workspace, &meta.workspace).as_deref()
                    == Some(name.as_str())
                {
                    self.store
                        .delete_session(meta.id)
                        .await
                        .map_err(|error| format!("删除项目内会话失败：{error}"))?;
                    removed_ids.push(meta.id.to_string());
                }
            }
            {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                for id in &removed_ids {
                    overrides.sessions.remove(id);
                }
            }
            self.save_session_overrides()?;
            {
                let mut index = self
                    .session_index
                    .lock()
                    .expect("session index lock poisoned");
                for id in &removed_ids {
                    index.remove(id);
                }
            }
            self.save_session_index();
            std::fs::remove_dir_all(&path).map_err(|error| format!("删除项目目录失败：{error}"))?;
            if self.read_active_project().as_deref() == Some(name.as_str()) {
                let _ = std::fs::remove_file(self.project_file());
            }
            Ok(json!({"ok": true, "deleted": true, "project": name}).to_string())
        })
    }

}
