use super::*;

impl SessionInner {
    /// 压缩检查点保存的已加载技能/宿主工具引用。
    pub(super) fn checkpoint_runtime_refs(&self) -> (Vec<String>, Vec<String>) {
        (
            self.loaded_skills
                .lock()
                .expect("loaded skills lock poisoned")
                .clone(),
            self.loaded_host_tools
                .lock()
                .expect("loaded host tools lock poisoned")
                .clone(),
        )
    }
}

/// 从活跃窗口提取最近访问的文件/目录路径，供压缩活跃状态使用。
pub(super) fn collect_recent_paths(messages: &[Message], limit: usize) -> Vec<String> {
    let mut paths = Vec::new();
    for message in messages.iter().rev() {
        if message.role != Role::Assistant {
            continue;
        }
        for call in message.tool_calls.iter().rev() {
            let Ok(value) = serde_json::from_str::<Value>(&call.arguments) else {
                continue;
            };
            let candidate = match call.name.as_str() {
                "read_file" | "write_file" | "edit_file" | "grep" | "glob" => value
                    .get("path")
                    .and_then(Value::as_str)
                    .map(|path| path.to_string()),
                "exec" => value
                    .get("cwd")
                    .and_then(Value::as_str)
                    .map(|cwd| format!("cwd: {cwd}")),
                _ => None,
            };
            let Some(candidate) = candidate else {
                continue;
            };
            let candidate = candidate.trim();
            if candidate.is_empty() || candidate == "." || candidate == "cwd: ." {
                continue;
            }
            if !paths.iter().any(|existing| existing == candidate) {
                paths.push(candidate.to_string());
                if paths.len() >= limit {
                    return paths;
                }
            }
        }
    }
    paths
}

/// 提取最近用户消息的短摘要；活跃状态只保留原文前 240 字符。
pub(super) fn collect_recent_user_messages(messages: &[Message], limit: usize) -> Vec<String> {
    let mut snippets = Vec::new();
    for message in messages.iter().rev() {
        if message.role != Role::User {
            continue;
        }
        let text = message.content.trim();
        if text.is_empty() {
            continue;
        }
        let snippet: String = text.chars().take(240).collect();
        if !snippet.is_empty() {
            snippets.push(snippet.replace('\n', " "));
            if snippets.len() >= limit {
                break;
            }
        }
    }
    snippets.reverse();
    snippets
}
