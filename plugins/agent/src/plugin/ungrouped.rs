use super::*;

struct UngroupedMovePlan {
    name: String,
    from: PathBuf,
    normalized_to: PathBuf,
    same: bool,
}

fn collect_ungrouped_roots(
    projects: &[Project],
    metas: &[SessionMeta],
) -> Result<Vec<PathBuf>, String> {
    let mut roots: Vec<PathBuf> = Vec::new();
    for meta in metas {
        if project_for_workspace(projects, &meta.workspace).is_some() {
            continue;
        }
        let normalized = normalize_project_path(&meta.workspace)?;
        if !normalized.is_dir() {
            continue;
        }
        if roots
            .iter()
            .any(|root| normalized.starts_with(root))
        {
            continue;
        }
        roots.retain(|root| !root.starts_with(&normalized));
        roots.push(normalized);
    }
    roots.sort();
    Ok(roots)
}

fn workspace_in_roots(workspace: &Path, roots: &[PathBuf]) -> bool {
    let Ok(normalized) = normalize_project_path(workspace) else {
        return false;
    };
    roots.iter().any(|root| normalized.starts_with(root))
}

fn map_moved_workspace(workspace: &Path, plans: &[UngroupedMovePlan]) -> PathBuf {
    for plan in plans {
        let Ok(relative) = workspace.strip_prefix(&plan.from) else {
            continue;
        };
        if relative.as_os_str().is_empty() || plan.same {
            return plan.normalized_to.clone();
        }
        return plan.normalized_to.join(relative);
    }
    workspace.to_path_buf()
}

fn rollback_moves(plugin: &AgentPlugin, done: &[(PathBuf, PathBuf)]) {
    for (old, new) in done.iter().rev() {
        let _ = plugin.update_session_workspace_paths(new, old);
        let _ = move_project_directory(new, old);
    }
}

fn remove_created_markers(dirs: &[PathBuf]) {
    for dir in dirs.iter().rev() {
        let _ = std::fs::remove_dir(dir.join(".scratch"));
    }
}

impl AgentPlugin {
    pub(super) fn ungrouped_migrate(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments_object(arguments, &["location"])?;
        let location_raw = required_str(object, "location")?;
        let requested_location = normalize_custom_location(location_raw, "迁移目标位置")?;
        let projects = self.project_snapshot();
        let metas = self
            .store
            .list_sessions()
            .map_err(|error| format!("读取会话列表失败：{error}"))?;
        let roots = collect_ungrouped_roots(&projects, &metas)?;
        if roots.is_empty() {
            return Err("没有可迁移的未分组工作空间目录".to_string());
        }
        for root in &roots {
            if projects.iter().any(|project| project.path.starts_with(root)) {
                return Err(format!(
                    "不能迁移包含已登记项目的目录：{}",
                    root.display()
                ));
            }
        }
        std::fs::create_dir_all(&requested_location).map_err(|error| {
            format!(
                "创建迁移目标位置失败 {}：{error}",
                requested_location.display()
            )
        })?;
        let location = normalize_project_path(&requested_location)?;
        let mut plans: Vec<UngroupedMovePlan> = Vec::with_capacity(roots.len());
        for root in roots {
            let name_text = root
                .file_name()
                .and_then(|value| value.to_str())
                .ok_or_else(|| format!("无法从目录名读取工作空间名：{}", root.display()))?;
            let name = validate_project_name(name_text)?;
            if plans
                .iter()
                .any(|plan| plan.name.eq_ignore_ascii_case(&name))
            {
                return Err(format!("多个未分组工作空间同名：{name}"));
            }
            if find_project(&projects, &name).is_some() {
                return Err(format!("项目名已存在：{name}，请先重命名已有项目"));
            }
            let target = location.join(&name);
            let normalized_to = normalize_project_path(&target)?;
            let same = normalized_to == root;
            if !same {
                if normalized_to.starts_with(&root) {
                    return Err(format!(
                        "不能把工作空间迁移到自身目录内：{}",
                        root.display()
                    ));
                }
                if target.exists() {
                    return Err(format!("目标路径已存在：{}", target.display()));
                }
            }
            plans.push(UngroupedMovePlan {
                name,
                from: root,
                normalized_to,
                same,
            });
        }
        let plan_roots: Vec<PathBuf> = plans.iter().map(|plan| plan.from.clone()).collect();
        let active_workspace: Option<PathBuf> = self.runtime.block_on(async {
            let mut state = self.state.lock().await;
            let mut active_workspace = None;
            if let Some(active) = state.active.as_ref() {
                if workspace_in_roots(active.session.workspace(), &plan_roots) {
                    if active.running {
                        return Err("未分组会话正在运行，请先停止或等待完成".to_string());
                    }
                    active_workspace = normalize_project_path(active.session.workspace()).ok();
                }
            }
            if state.background.values().any(|active| {
                active.running && workspace_in_roots(active.session.workspace(), &plan_roots)
            }) {
                return Err("未分组会话正在运行，请先停止或等待完成".to_string());
            }
            let closed = if active_workspace.is_some() {
                state.active.take()
            } else {
                None
            };
            drop(state);
            if let Some(closed) = closed {
                let id = closed.id;
                closed.session.close();
                self.bridge.clear_pending_for_session(id);
            }
            if active_workspace.is_some() {
                self.clear_active_file();
            }
            Ok::<Option<PathBuf>, String>(active_workspace)
        })?;

        let mut next_projects = projects;
        let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut created_markers: Vec<PathBuf> = Vec::new();
        let mut moved_values = Vec::new();
        let mut migration: Result<(), String> = Ok(());
        for plan in &plans {
            if !plan.same {
                if let Err(error) = move_project_directory(&plan.from, &plan.normalized_to) {
                    migration = Err(error);
                    break;
                }
                if let Err(error) = self
                    .update_session_workspace_paths(&plan.from, &plan.normalized_to)
                {
                    let _ = self.update_session_workspace_paths(&plan.normalized_to, &plan.from);
                    let _ = move_project_directory(&plan.normalized_to, &plan.from);
                    migration = Err(error);
                    break;
                }
                done.push((plan.from.clone(), plan.normalized_to.clone()));
            }
            let marker = plan.normalized_to.join(".scratch");
            if !marker.is_dir() {
                if let Err(error) = std::fs::create_dir(&marker) {
                    migration = Err(format!(
                        "初始化项目标记失败 {}：{error}",
                        marker.display()
                    ));
                    break;
                }
                created_markers.push(plan.normalized_to.clone());
            }
            if find_project(&next_projects, &plan.name).is_none() {
                next_projects.push(Project {
                    name: plan.name.clone(),
                    path: plan.normalized_to.clone(),
                });
            }
            moved_values.push(json!({
                "from": plan.from.display().to_string(),
                "to": plan.normalized_to.display().to_string(),
            }));
        }
        if let Err(error) = migration {
            remove_created_markers(&created_markers);
            rollback_moves(self, &done);
            return Err(error);
        }
        if let Err(error) = self.commit_projects(next_projects.clone()) {
            remove_created_markers(&created_markers);
            rollback_moves(self, &done);
            return Err(error);
        }
        if let Some(active_workspace) = active_workspace {
            let mapped = map_moved_workspace(&active_workspace, &plans);
            if let Some(name) = project_for_workspace(&next_projects, &mapped) {
                self.persist_project(&name);
            } else if let Err(error) = std::fs::remove_file(self.project_file()) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    log_warn!("清理活动项目失败：{error}");
                }
            }
        }
        let projects_json: Vec<Value> = next_projects
            .iter()
            .map(|project| {
                json!({
                    "name": project.name,
                    "path": project.path.display().to_string(),
                })
            })
            .collect();
        Ok(json!({
            "ok": true,
            "workspaces": moved_values,
            "projects": projects_json,
        })
        .to_string())
    }
}
