use super::*;

/// 项目判定：目录本身存在且内部有 `.scratch` 目录。
pub(super) fn is_project_dir(path: &Path) -> bool {
    path.is_dir() && path.join(".scratch").is_dir()
}

/// Deck 把远端 Issues 的页与详情缓存写到工作区 `.deck-cache/`；删除项目时一并清理。
const DECK_CACHE_DIR: &str = ".deck-cache";

/// 项目目录除 `.scratch` 与 `.deck-cache` 外是否还有其它文件或目录。
fn project_has_other_entries(path: &Path) -> Result<bool, String> {
    let entries = std::fs::read_dir(path)
        .map_err(|error| format!("读取项目目录失败 {}：{error}", path.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("读取项目目录失败 {}：{error}", path.display()))?;
        let name = entry.file_name();
        if name != ".scratch" && name != DECK_CACHE_DIR {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 删除 `.deck-cache` 目录或同名文件；不存在时视为成功。
fn remove_deck_cache(path: &Path) -> Result<(), String> {
    let cache = path.join(DECK_CACHE_DIR);
    let metadata = match std::fs::symlink_metadata(&cache) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "读取项目 .deck-cache 目录失败 {}：{error}",
                cache.display()
            ))
        }
    };
    let result = if metadata.is_dir() {
        std::fs::remove_dir_all(&cache)
    } else {
        std::fs::remove_file(&cache)
    };
    result.map_err(|error| format!("删除项目 .deck-cache 目录失败 {}：{error}", cache.display()))
}

/// 确保目录包含 `.scratch` 项目标记；返回本次是否新建。
pub(super) fn ensure_scratch_marker(path: &Path) -> Result<bool, String> {
    let marker = path.join(".scratch");
    if marker.is_dir() {
        return Ok(false);
    }
    std::fs::create_dir(&marker)
        .map_err(|error| format!("初始化项目标记失败 {}：{error}", marker.display()))?;
    Ok(true)
}

/// 回滚本次新建的 `.scratch` 标记；只删除空目录。
pub(super) fn remove_empty_scratch_marker(path: &Path) {
    let _ = std::fs::remove_dir(path.join(".scratch"));
}

pub(super) fn arguments_object<'a>(
    arguments: &'a Value,
    allowed: &[&str],
) -> Result<&'a serde_json::Map<String, Value>, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "arguments must be a JSON object".to_string())?;
    for key in object.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("unknown argument: {key}"));
        }
    }
    Ok(object)
}

pub(super) fn required_str<'a>(
    object: &'a serde_json::Map<String, Value>,
    key: &str,
) -> Result<&'a str, String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{key} must be a string"))
}

fn optional_str<'a>(
    object: &'a serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<&'a str>, String> {
    match object.get(key) {
        None => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.as_str())),
        Some(_) => Err(format!("{key} must be a string")),
    }
}

pub(super) fn normalize_custom_location(raw: &str, field: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("{field}不能为空"));
    }
    let path = Path::new(trimmed);
    if !path.is_absolute() {
        return Err(format!("{field}必须是绝对路径：{trimmed}"));
    }
    Ok(path.to_path_buf())
}

fn copy_project_tree(source: &Path, target: &Path) -> std::io::Result<()> {
    std::fs::create_dir(target)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let destination = target.join(entry.file_name());
        if file_type.is_symlink() {
            copy_project_symlink(&entry.path(), &destination)?;
        } else if file_type.is_dir() {
            copy_project_tree(&entry.path(), &destination)?;
        } else {
            std::fs::copy(entry.path(), destination)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn copy_project_symlink(source: &Path, target: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(std::fs::read_link(source)?, target)
}

#[cfg(windows)]
fn copy_project_symlink(source: &Path, target: &Path) -> std::io::Result<()> {
    let resolved = std::fs::canonicalize(source)?;
    if resolved.is_dir() {
        std::os::windows::fs::symlink_dir(resolved, target)
    } else {
        std::os::windows::fs::symlink_file(resolved, target)
    }
}

pub(super) fn move_project_directory(old_path: &Path, new_path: &Path) -> Result<(), String> {
    match std::fs::rename(old_path, new_path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
            copy_project_tree(old_path, new_path)
                .map_err(|error| format!("迁移项目目录失败：{error}"))?;
            if let Err(error) = std::fs::remove_dir_all(old_path) {
                let _ = std::fs::remove_dir_all(new_path);
                return Err(format!("迁移项目目录后清理原目录失败：{error}"));
            }
            Ok(())
        }
        Err(error) => Err(format!("迁移项目目录失败：{error}")),
    }
}

impl AgentPlugin {
    pub(super) async fn projects_json(&self) -> Result<Value, String> {
        let projects = self.project_snapshot();
        let active_project = {
            let state = self.state.lock().await;
            self.active_project_from_state(&state)
        };
        // 选中项目独立于活动会话持久化，选中空项目时不会沿用活动会话所属项目；
        // 没有显式选中记录时回退到活动会话所属项目。
        let selected_project = self.read_active_project().or_else(|| active_project.clone());
        let counts = self.catalog.project_counts();
        let mut items: Vec<Value> = projects
            .iter()
            .map(|project| {
                json!({
                    "name": project.name,
                    "path": project.path.display().to_string(),
                    "session_count": counts.get(&project.name).copied().unwrap_or(0),
                })
            })
            .collect();
        items.sort_by(|left, right| {
            left["name"]
                .as_str()
                .unwrap_or_default()
                .cmp(right["name"].as_str().unwrap_or_default())
        });
        Ok(json!({
            "root": self.workspace.display().to_string(),
            "active_project": active_project,
            "selected_project": selected_project,
            "projects": items,
        }))
    }

    pub(super) fn projects_list_json(&self) -> Result<String, String> {
        self.runtime.block_on(async {
            let mut value = self.projects_json().await?;
            if let Some(object) = value.as_object_mut() {
                object.insert("ok".to_string(), json!(true));
                object.insert("revision".to_string(), json!(self.catalog.revision()));
            }
            Ok(value.to_string())
        })
    }

    pub(super) fn create_project_internal(
        &self,
        name: &str,
        location: Option<&str>,
    ) -> Result<Project, String> {
        let name = validate_project_name(name)?;
        let projects = self.project_snapshot();
        if let Some(existing) = find_project(&projects, &name) {
            return Err(format!(
                "项目已存在：{name}（{}）",
                existing.path.display()
            ));
        }
        let requested_location = match location.map(str::trim).filter(|value| !value.is_empty()) {
            Some(value) => normalize_custom_location(value, "项目位置")?,
            None => self.workspace.clone(),
        };
        std::fs::create_dir_all(&requested_location).map_err(|error| {
            format!(
                "创建工作空间失败 {}：{error}",
                requested_location.display()
            )
        })?;
        let location = normalize_project_path(&requested_location)?;
        let path = location.join(&name);
        if path.exists() {
            return Err(format!("目标目录已存在：{}", path.display()));
        }
        std::fs::create_dir(&path)
            .map_err(|error| format!("创建项目失败 {}：{error}", path.display()))?;
        if let Err(error) = std::fs::create_dir(path.join(".scratch")) {
            let _ = std::fs::remove_dir(&path);
            return Err(format!("创建项目失败 {}：{error}", path.display()));
        }
        let normalized = match normalize_project_path(&path) {
            Ok(path) => path,
            Err(error) => {
                let _ = std::fs::remove_dir_all(&path);
                return Err(error);
            }
        };
        let project = Project {
            name: name.clone(),
            path: normalized,
        };
        let mut next = projects;
        next.push(project.clone());
        if let Err(error) = self.commit_projects(next) {
            let _ = std::fs::remove_dir_all(&project.path);
            return Err(error);
        }
        Ok(project)
    }

    pub(super) fn project_select(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments_object(arguments, &["name"])?;
        let name = validate_project_name(required_str(object, "name")?)?;
        let project = self
            .project_named(&name)
            .ok_or_else(|| format!("项目不存在或缺少 .scratch 目录：{name}"))?;
        if !is_project_dir(&project.path) {
            return Err(format!("项目不存在或缺少 .scratch 目录：{name}"));
        }
        self.persist_project(&project.name);
        Ok(json!({"ok": true, "project": project.name}).to_string())
    }

    pub(super) fn project_create(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments_object(arguments, &["name", "location"])?;
        let name = required_str(object, "name")?;
        let location = optional_str(object, "location")?;
        let project = self.create_project_internal(name, location)?;
        self.persist_project(&project.name);
        Ok(json!({
            "ok": true,
            "project": {
                "name": project.name,
                "path": project.path.display().to_string(),
            },
        })
        .to_string())
    }

    pub(super) fn project_open(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments_object(arguments, &["path"])?;
        let raw_path = required_str(object, "path")?.trim();
        if raw_path.is_empty() {
            return Err("项目目录不能为空".to_string());
        }
        let requested = Path::new(raw_path);
        if !requested.is_absolute() {
            return Err(format!("项目目录必须是绝对路径：{raw_path}"));
        }
        if !requested.is_dir() {
            return Err(format!("项目目录不存在：{raw_path}"));
        }
        let path = normalize_project_path(requested)?;
        let projects = self.project_snapshot();
        if let Some(existing) = find_project_by_path(&projects, &path) {
            ensure_scratch_marker(&path)?;
            self.persist_project(&existing.name);
            return Ok(json!({
                "ok": true,
                "existing": true,
                "project": {
                    "name": existing.name,
                    "path": existing.path.display().to_string(),
                },
            })
            .to_string());
        }
        let folder_name = path
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or_else(|| format!("无法从目录名读取项目名：{}", path.display()))?;
        let name = validate_project_name(folder_name)?;
        if let Some(existing) = find_project(&projects, &name) {
            return Err(format!(
                "项目名已存在：{name}（{}）；请先重命名已有项目或更改目录名",
                existing.path.display()
            ));
        }
        let created_marker = ensure_scratch_marker(&path)?;
        let project = Project {
            name: name.clone(),
            path: path.clone(),
        };
        let mut next = projects;
        next.push(project.clone());
        if let Err(error) = self.commit_projects(next) {
            if created_marker {
                remove_empty_scratch_marker(&path);
            }
            return Err(error);
        }
        self.persist_project(&project.name);
        Ok(json!({
            "ok": true,
            "existing": false,
            "project": {
                "name": project.name,
                "path": project.path.display().to_string(),
            },
        })
        .to_string())
    }

    pub(super) fn project_reveal(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments_object(arguments, &["name"])?;
        let name = required_str(object, "name")?;
        let name = validate_project_name(name)?;
        let project = self
            .project_named(&name)
            .ok_or_else(|| format!("项目不存在或缺少 .scratch 目录：{name}"))?;
        if !is_project_dir(&project.path) {
            return Err(format!("项目不存在或缺少 .scratch 目录：{name}"));
        }
        if !reveal_supported() {
            return Err("当前平台不支持在资源管理器中打开文件夹".to_string());
        }
        let canonical = std::fs::canonicalize(&project.path)
            .map_err(|error| format!("读取项目目录失败：{error}"))?;
        reveal_in_file_manager(&canonical, &self.data_dir.join("tmp"))?;
        Ok(json!({
            "ok": true,
            "name": name,
            "path": project.path.display().to_string(),
        })
        .to_string())
    }

    async fn close_project_sessions_for_move(
        &self,
        name: &str,
        projects: &[Project],
    ) -> Result<bool, String> {
        let mut active_in_project = false;
        let mut closed_id = None;
        {
            let mut state = self.state.lock().await;
            if let Some(active) = state.active.as_ref() {
                if project_for_workspace(projects, active.session.workspace()).as_deref()
                    == Some(name)
                {
                    if active.running {
                        return Err("项目内会话正在运行，请先停止或等待完成".to_string());
                    }
                    active_in_project = true;
                }
            }
            if state.background.values().any(|active| {
                active.running
                    && project_for_workspace(projects, active.session.workspace()).as_deref()
                        == Some(name)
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
        Ok(active_in_project)
    }

    pub(super) fn update_session_workspace_paths(&self, old_path: &Path, new_path: &Path) -> Result<(), String> {
        let metas = self.catalog.metas();
        self.store.invalidate_session_metas();
        self.catalog.begin_change();
        let old_canonical = std::fs::canonicalize(old_path).ok();
        for meta in metas {
            let relative = meta
                .workspace
                .strip_prefix(old_path)
                .ok()
                .map(Path::to_path_buf)
                .or_else(|| {
                    let workspace = std::fs::canonicalize(&meta.workspace).ok()?;
                    let old = old_canonical.as_ref()?;
                    workspace.strip_prefix(old).ok().map(Path::to_path_buf)
                });
            let Some(relative) = relative else {
                continue;
            };
            // 项目根下的会话直接指向新项目根，避免 join("") 留下尾分隔符。
            let workspace = if relative.as_os_str().is_empty() {
                new_path.to_path_buf()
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
            self.catalog.upsert(&updated);
        }
        self.catalog.persist();
        self.catalog.emit_event("sessions_moved", None);
        Ok(())
    }

    pub(super) fn project_rename(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments_object(arguments, &["name", "new_name"])?;
        let name = validate_project_name(required_str(object, "name")?)?;
        let new_name = validate_project_name(required_str(object, "new_name")?)?;
        let projects = self.project_snapshot();
        let project = find_project(&projects, &name)
            .cloned()
            .ok_or_else(|| format!("项目不存在或缺少 .scratch 目录：{name}"))?;
        if project.name.eq_ignore_ascii_case(&new_name) {
            return Ok(json!({
                "ok": true,
                "project": {
                    "name": project.name,
                    "path": project.path.display().to_string(),
                },
            })
            .to_string());
        }
        if !is_project_dir(&project.path) {
            return Err(format!("项目不存在或缺少 .scratch 目录：{name}"));
        }
        if find_project(&projects, &new_name).is_some() {
            return Err(format!("目标项目已存在：{new_name}"));
        }
        let parent = project
            .path
            .parent()
            .ok_or_else(|| format!("无法读取项目父目录：{}", project.path.display()))?;
        let new_path = parent.join(&new_name);
        if new_path.exists() {
            return Err(format!("目标项目已存在：{new_name}"));
        }
        let selected_old = self
            .read_active_project()
            .is_some_and(|active| active.eq_ignore_ascii_case(&project.name));
        self.runtime.block_on(async {
            let active_in_old = self
                .close_project_sessions_for_move(&project.name, &projects)
                .await?;
            std::fs::rename(&project.path, &new_path)
                .map_err(|error| format!("重命名项目目录失败：{error}"))?;
            let normalized = normalize_project_path(&new_path)?;
            if let Err(error) = self.update_session_workspace_paths(&project.path, &normalized) {
                let _ = self.update_session_workspace_paths(&normalized, &project.path);
                let _ = std::fs::rename(&normalized, &project.path);
                return Err(error);
            }
            let mut next = projects;
            for item in &mut next {
                if item.name.eq_ignore_ascii_case(&project.name) {
                    item.name = new_name.clone();
                    item.path = normalized.clone();
                }
            }
            if let Err(error) = self.commit_projects(next) {
                let _ = self.update_session_workspace_paths(&normalized, &project.path);
                let _ = std::fs::rename(&normalized, &project.path);
                return Err(error);
            }
            if active_in_old || selected_old {
                self.persist_project(&new_name);
            }
            Ok(json!({
                "ok": true,
                "project": {
                    "name": new_name,
                    "path": normalized.display().to_string(),
                },
            })
            .to_string())
        })
    }

    pub(super) fn project_migrate(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments_object(arguments, &["name", "location"])?;
        let name = validate_project_name(required_str(object, "name")?)?;
        let location_raw = required_str(object, "location")?;
        let location = normalize_custom_location(location_raw, "迁移目标位置")?;
        let projects = self.project_snapshot();
        let project = find_project(&projects, &name)
            .cloned()
            .ok_or_else(|| format!("项目不存在或缺少 .scratch 目录：{name}"))?;
        if !is_project_dir(&project.path) {
            return Err(format!("项目不存在或缺少 .scratch 目录：{name}"));
        }
        let old_key = normalize_project_path(&project.path)?;
        let requested_target =
            std::path::absolute(&location).map_err(|error| format!("解析目标位置失败：{error}"))?;
        if requested_target.starts_with(&old_key) || location.starts_with(&old_key) {
            return Err("不能把项目迁移到自身目录内".to_string());
        }
        std::fs::create_dir_all(&location).map_err(|error| {
            format!(
                "创建迁移目标位置失败 {}：{error}",
                location.display()
            )
        })?;
        let location = normalize_project_path(&location)?;
        let target = location.join(&project.name);
        if target == old_key {
            return Ok(json!({
                "ok": true,
                "project": {
                    "name": project.name,
                    "path": project.path.display().to_string(),
                },
            })
            .to_string());
        }
        if target.exists() {
            return Err(format!("目标路径已存在：{}", target.display()));
        }
        self.runtime.block_on(async {
            let active_in_project = self
                .close_project_sessions_for_move(&project.name, &projects)
                .await?;
            move_project_directory(&project.path, &target)?;
            let normalized = normalize_project_path(&target)?;
            if let Err(error) = self.update_session_workspace_paths(&project.path, &normalized) {
                let _ = self.update_session_workspace_paths(&normalized, &project.path);
                let _ = move_project_directory(&normalized, &project.path);
                return Err(error);
            }
            let mut next = projects;
            for item in &mut next {
                if item.name.eq_ignore_ascii_case(&project.name) {
                    item.path = normalized.clone();
                }
            }
            if let Err(error) = self.commit_projects(next) {
                let _ = self.update_session_workspace_paths(&normalized, &project.path);
                let _ = move_project_directory(&normalized, &project.path);
                return Err(error);
            }
            if active_in_project {
                self.persist_project(&project.name);
            }
            Ok(json!({
                "ok": true,
                "project": {
                    "name": project.name,
                    "path": normalized.display().to_string(),
                },
            })
            .to_string())
        })
    }

    pub(super) fn project_delete(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments_object(arguments, &["name", "delete_scratch"])?;
        let name = validate_project_name(required_str(object, "name")?)?;
        let delete_scratch = match object.get("delete_scratch") {
            None => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err("delete_scratch must be a boolean".to_string()),
        };
        let path = {
            let projects = self.project_snapshot();
            let project = find_project(&projects, &name)
                .cloned()
                .ok_or_else(|| format!("项目不存在或缺少 .scratch 目录：{name}"))?;
            if !is_project_dir(&project.path) {
                return Err(format!("项目不存在或缺少 .scratch 目录：{name}"));
            }
            project.path
        };
        let has_other_entries = project_has_other_entries(&path)?;
        let selected_project = self
            .read_active_project()
            .is_some_and(|active| active.eq_ignore_ascii_case(&name));
        if !delete_scratch {
            // 不勾选时只从项目注册表移除，项目目录、.scratch、会话、附件、上下文与
            // .deck-cache 全部保留，下次打开项目时数据仍然完整。
            let next: Vec<Project> = self
                .project_snapshot()
                .into_iter()
                .filter(|project| !project.name.eq_ignore_ascii_case(&name))
                .collect();
            self.commit_projects(next)?;
            if selected_project {
                let _ = std::fs::remove_file(self.project_file());
            }
            return Ok(json!({"ok": true, "deleted": true, "project": name}).to_string());
        }
        self.runtime.block_on(async {
            let active_in_project = self
                .close_project_sessions_for_move(&name, &self.project_snapshot())
                .await?;
            let mut removed_sessions = Vec::new();
            for meta in self.catalog.sessions_in_project(&name) {
                self.store
                    .delete_session(meta.id)
                    .await
                    .map_err(|error| format!("删除项目内会话失败：{error}"))?;
                removed_sessions.push(meta.id);
            }
            let removed_attachments: Vec<(SessionId, Vec<String>)> = {
                let mut overrides = self
                    .session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                removed_sessions
                    .iter()
                    .map(|id| {
                        let paths = overrides
                            .sessions
                            .remove(&id.to_string())
                            .map(|entry| {
                                entry
                                    .user_attachments
                                    .iter()
                                    .flatten()
                                    .map(|attachment| attachment.path.clone())
                                    .collect()
                            })
                            .unwrap_or_default();
                        (*id, paths)
                    })
                    .collect()
            };
            self.save_session_overrides()?;
            for (id, paths) in removed_attachments {
                self.cleanup_session_attachments(id, &paths);
                self.cleanup_session_context(id);
            }
            for id in &removed_sessions {
                self.remove_session_index_entry(*id);
            }
            if has_other_entries {
                let marker = path.join(".scratch");
                std::fs::remove_dir_all(&marker).map_err(|error| {
                    format!("删除项目 .scratch 目录失败 {}：{error}", marker.display())
                })?;
                remove_deck_cache(&path)?;
            } else {
                std::fs::remove_dir_all(&path)
                    .map_err(|error| format!("删除项目目录失败：{error}"))?;
            }
            let next: Vec<Project> = self
                .project_snapshot()
                .into_iter()
                .filter(|project| !project.name.eq_ignore_ascii_case(&name))
                .collect();
            self.commit_projects(next)?;
            if selected_project {
                let _ = std::fs::remove_file(self.project_file());
            }
            // 活动会话随项目删除后，优先切回剩余既有会话，避免状态下一次刷新时
            // 自动在另一个项目里新建空会话，看起来像空会话被转移过去。
            if active_in_project {
                if let Some(existing) = self.next_remaining_session(None, None).await? {
                    self.switch_to_existing_session(existing).await?;
                    self.emit_transcript(existing, Usage::default()).await;
                }
            }
            Ok(json!({"ok": true, "deleted": true, "project": name}).to_string())
        })
    }
}
