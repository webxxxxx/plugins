//! 托管会话创建（后台、不切换 active，ADR-0187 §3）。

use super::state::*;
use crate::plugin::*;

impl AgentPlugin {
    /// 为 WorkUnit 创建后台托管会话（不切换 active）；已有映射由调用方先校验。
    pub(crate) async fn ensure_managed_session(
        &self,
        work_unit_id: &str,
        input: &serde_json::Map<String, Value>,
    ) -> Result<SessionBinding, Failure> {
        let optional_string = |key: &str| -> Result<Option<String>, Failure> {
            match input.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(text)) if !text.trim().is_empty() => {
                    Ok(Some(text.trim().to_string()))
                }
                Some(Value::String(_)) => {
                    Err(Failure::new("invalid_input", format!("{key} 不能为空")))
                }
                Some(_) => Err(Failure::new(
                    "invalid_input",
                    format!("{key} 必须是字符串"),
                )),
            }
        };
        let workspace_raw = optional_string("workspace")?;
        let project_raw = optional_string("project")?;
        let preset = optional_string("preset")?;
        if let Some(preset) = &preset {
            if preset.chars().count() > 80 {
                return Err(Failure::new("invalid_input", "preset 最多 80 字符"));
            }
        }
        let title = match optional_string("title")? {
            Some(title) if title.chars().count() <= 160 && !title.chars().any(char::is_control) => {
                title
            }
            Some(_) => {
                return Err(Failure::new(
                    "invalid_input",
                    "title 必须是不含控制字符的 1..=160 字符字符串",
                ))
            }
            None => {
                let mut text: String = format!("flow {work_unit_id}").chars().take(160).collect();
                if text.trim().is_empty() {
                    text = "flow 托管会话".to_string();
                }
                text
            }
        };
        let mode = match optional_string("mode")? {
            None => None,
            Some(mode) if matches!(mode.as_str(), "read_only" | "workspace_write" | "full_access") => {
                Some(mode)
            }
            Some(_) => {
                return Err(Failure::new(
                    "invalid_input",
                    "mode 必须是 read_only / workspace_write / full_access",
                ))
            }
        };
        let project_name = match project_raw {
            Some(name) => name,
            None => {
                let Some(raw) = workspace_raw.as_deref() else {
                    return Err(Failure::new(
                        "managed_project_required",
                        "托管会话需要 project 或已登记项目内的绝对 workspace",
                    ));
                };
                let path = Path::new(raw);
                if !path.is_absolute() {
                    return Err(Failure::new(
                        "managed_project_required",
                        "相对 workspace 需要同时提供 project",
                    ));
                }
                let canonical = std::fs::canonicalize(path)
                    .map_err(|error| Failure::new("managed_workspace_invalid", format!("workspace 不可用：{error}")))?;
                let mut best: Option<(usize, String)> = None;
                for project in self.project_snapshot() {
                    let Ok(root) = std::fs::canonicalize(&project.path) else {
                        continue;
                    };
                    if canonical.starts_with(&root) {
                        let depth = root.components().count();
                        if best.as_ref().is_none_or(|(current, _)| *current < depth) {
                            best = Some((depth, project.name.clone()));
                        }
                    }
                }
                best.map(|(_, name)| name).ok_or_else(|| {
                    Failure::new(
                        "managed_project_required",
                        format!("workspace 不在任何已登记项目内：{}", canonical.display()),
                    )
                })?
            }
        };
        let (session_id, project, workspace) = self
            .open_background_session(
                Some(&project_name),
                None,
                workspace_raw.as_deref(),
                preset.as_deref(),
            )
            .await
            .map_err(|error| Failure::new("managed_session_create_failed", error))?;
        {
            let mut overrides = self
                .session_overrides
                .lock()
                .expect("session override lock poisoned");
            let entry = overrides
                .sessions
                .entry(session_id.to_string())
                .or_default();
            entry.managed = Some(ManagedSessionMarker {
                work_unit_id: work_unit_id.to_string(),
            });
            entry.title = Some(title);
            if let Some(mode) = mode {
                entry.mode = Some(mode);
            }
        }
        self.save_session_overrides()
            .map_err(|error| Failure::new("managed_session_create_failed", error))?;
        self.sync_session_policy(session_id);
        Ok(SessionBinding {
            session_id,
            project,
            workspace: workspace.display().to_string(),
            preset,
        })
    }
}

pub(crate) struct SessionBinding {
    pub session_id: SessionId,
    pub project: String,
    pub workspace: String,
    pub preset: Option<String>,
}

