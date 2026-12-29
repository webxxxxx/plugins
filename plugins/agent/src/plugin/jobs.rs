use super::*;

impl AgentPlugin {
    pub(super) fn jobs_list(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "session_id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        let session_id = requested.or_else(|| self.active_session_id());
        let jobs = match session_id {
            Some(id) => self.jobs.list_for(Some(id)),
            None => Vec::new(),
        };
        let mut value = json!({"ok": true, "jobs": jobs});
        self.redact_plugin_value(&mut value);
        Ok(value.to_string())
    }


    pub(super) fn jobs_output(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let id = object
            .get("id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| "id must be a non-empty string".to_string())?;
        let session_id = self
            .active_session_id()
            .ok_or_else(|| "没有活动会话".to_string())?;
        let Some(mut job) = self.jobs.output_for(Some(session_id), id) else {
            return Err(format!("后台任务不存在：{id}"));
        };
        if let Some(output) = job.output.as_mut() {
            if output.chars().count() > JOB_OUTPUT_MAX_CHARS {
                *output = truncate_text_chars(output, JOB_OUTPUT_MAX_CHARS);
            }
        }
        let mut value = json!({"ok": true, "job": job});
        self.redact_plugin_value(&mut value);
        Ok(value.to_string())
    }


    pub(super) fn jobs_kill(&self, arguments: &Value) -> Result<String, String> {
        let id = job_id_argument(arguments)?;
        let session_id = self
            .active_session_id()
            .ok_or_else(|| "没有活动会话".to_string())?;
        let Some(job) = self.jobs.kill_for(Some(session_id), &id)? else {
            return Err(format!("后台任务不存在：{id}"));
        };
        Ok(json!({"ok": true, "job": job}).to_string())
    }


    pub(super) fn jobs_remove(&self, arguments: &Value) -> Result<String, String> {
        let id = job_id_argument(arguments)?;
        let session_id = self
            .active_session_id()
            .ok_or_else(|| "没有活动会话".to_string())?;
        let removed = self.jobs.remove_for(Some(session_id), &id)?;
        Ok(json!({"ok": true, "removed": removed}).to_string())
    }


    pub(super) fn background_tasks(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "session_id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        self.runtime.block_on(async {
            let session_id = match requested {
                Some(id) => id,
                None => self.ensure_session().await?.id(),
            };
            let exists = self
                .store
                .session_log_stats(session_id)
                .await
                .map_err(|error| format!("读取会话失败：{error}"))?;
            if exists.is_none() {
                return Err(format!("会话不存在：{session_id}"));
            }
            self.refresh_session_index(session_id).await;
            let entry = self.load_session_index_entry_any(session_id).unwrap_or_default();
            let running = {
                let state = self.state.lock().await;
                session_running(&state, session_id)
            };
            let title = if entry.title.trim().is_empty() {
                "新会话".to_string()
            } else {
                entry.title
            };
            Ok(self.background_tasks_value(session_id, running, title).to_string())
        })
    }

    pub(super) fn background_tasks_value(
        &self,
        session_id: SessionId,
        running: bool,
        title: String,
    ) -> Value {
        let mut tasks = Vec::new();
        if running {
            tasks.push(json!({
                "id": "main-turn",
                "kind": "session",
                "label": title,
                "status": "running",
                "detail": "主会话回合运行中",
                "session_id": session_id.to_string(),
            }));
        }
        let jobs = self.jobs.list_for(Some(session_id));
        let running_count = tasks
            .iter()
            .filter(|task| task["status"].as_str() == Some("running"))
            .count()
            + jobs
                .iter()
                .filter(|job| matches!(job.status.as_str(), "running" | "stopping"))
                .count();
        json!({
            "ok": true,
            "session_id": session_id.to_string(),
            "tasks": tasks,
            "jobs": jobs,
            "running_count": running_count,
        })
    }


    pub(super) fn background_tasks_clear(&self, arguments: &Value) -> Result<String, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "arguments must be a JSON object".to_string())?;
        for key in object.keys() {
            if key != "session_id" {
                return Err(format!("unknown argument: {key}"));
            }
        }
        let requested = optional_session_id(object)?;
        self.runtime.block_on(async {
            let session_id = match requested {
                Some(id) => id,
                None => self.ensure_session().await?.id(),
            };
            let mut removed_jobs = 0usize;
            for job in self.jobs.list_for(Some(session_id)) {
                if matches!(job.status.as_str(), "running" | "stopping") {
                    continue;
                }
                if self.jobs.remove_for(Some(session_id), &job.id)? {
                    removed_jobs += 1;
                }
            }
            Ok(json!({
                "ok": true,
                "removed_jobs": removed_jobs,
            })
            .to_string())
        })
    }

}
