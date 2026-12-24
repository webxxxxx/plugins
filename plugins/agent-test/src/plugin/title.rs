use super::*;

const TITLE_SYSTEM_PROMPT: &str = "你是会话标题生成器。请根据用户的第一条消息，概括用户真正要完成的任务，生成一个简短标题。\n只输出标题本身，不要引号、不要解释、不要“标题：”等前缀。\n忽略消息里的技能规则、检查清单、模板说明、仓库路径等非用户需求内容，优先概括用户实际填写或提出的需求。\n中文标题不超过 20 个汉字，英文标题不超过 8 个单词。";
const MAX_TITLE_PROMPT_CHARS: usize = 8_000;
const MAX_GENERATED_TITLE_CHARS: usize = 60;
const TITLE_TIMEOUT: Duration = Duration::from_secs(20);

/// 把第一轮用户提示交给独立的小请求生成标题；不写入会话记录，也不进入主上下文。
impl AgentPlugin {
    pub(super) fn spawn_title_generation(&self, session_id: SessionId, prompt: String) {
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        let selection = self.session_model_selection(session_id);
        let profile = match self.providers.resolve(selection.provider.as_deref()) {
            Ok(profile) => profile,
            Err(_) => return,
        };
        if profile.api_format != agent_core::ApiFormat::ChatCompletions {
            return;
        }
        let Some(api_key) = profile.resolved_api_key() else {
            return;
        };
        let model = profile.model(selection.model.as_deref());
        let base_url = profile.base_url;
        let session_overrides = Arc::clone(&self.session_overrides);
        let store = Arc::clone(&self.store);
        let catalog = Arc::clone(&self.catalog);
        let data_dir = self.data_dir.clone();
        self.runtime.spawn(async move {
            let Some(title) = generate_title(&base_url, &api_key, &model, &prompt).await else {
                return;
            };
            if store
                .load_session(session_id)
                .await
                .ok()
                .flatten()
                .is_none()
            {
                return;
            }
            let applies = {
                let mut overrides = session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                let entry = overrides
                    .sessions
                    .entry(session_id.to_string())
                    .or_default();
                if entry
                    .title
                    .as_deref()
                    .is_some_and(|existing| !existing.trim().is_empty())
                {
                    false
                } else {
                    entry.title = Some(title.clone());
                    true
                }
            };
            if !applies {
                return;
            }
            let snapshot = {
                let overrides = session_overrides
                    .lock()
                    .expect("session override lock poisoned");
                overrides.clone()
            };
            if let Err(error) = save_session_overrides_file(&data_dir, &snapshot) {
                log_warn!("保存自动会话标题失败：{error}");
                return;
            }
            // 仅通知界面更新标题；不触发模型上下文变化。
            emit(
                "notifications/message",
                json!({
                    "type": "session_title",
                    "session_id": session_id.to_string(),
                    "title": title,
                }),
            );
            catalog.notify_change("session_renamed", Some(session_id));
        });
    }
}

async fn generate_title(
    base_url: &str,
    api_key: &str,
    model: &str,
    prompt: &str,
) -> Option<String> {
    let mut request_text = prompt.to_string();
    if request_text.chars().count() > MAX_TITLE_PROMPT_CHARS {
        let keep: String = request_text
            .chars()
            .rev()
            .take(MAX_TITLE_PROMPT_CHARS)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        request_text = keep;
    }
    let config = OpenAiProviderConfig::new(base_url, api_key.to_string(), model.to_string());
    let mut provider = config;
    provider.timeout = Duration::from_secs(15);
    provider.max_retries = 0;
    let provider = OpenAiProvider::new(provider).ok()?;
    let request = ModelRequest::new(
        vec![
            Message::system(TITLE_SYSTEM_PROMPT),
            Message::user(request_text),
        ],
        CancelToken::new(),
    );
    let result = tokio::time::timeout(TITLE_TIMEOUT, async {
        let mut stream = provider.stream(request).await.ok()?;
        let mut text = String::new();
        while let Some(event) = stream.next().await {
            match event {
                ModelEvent::TextDelta(delta) => text.push_str(&delta),
                ModelEvent::Done { message, .. } => {
                    if text.trim().is_empty() && !message.content.trim().is_empty() {
                        text.push_str(&message.content);
                    }
                    break;
                }
                ModelEvent::Error(error) => {
                    log_warn!("生成会话标题失败：{error}");
                    return None;
                }
                _ => {}
            }
        }
        Some(text)
    })
    .await
    .ok()??;
    clean_title(&result)
}

fn clean_title(raw: &str) -> Option<String> {
    let line = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?
        .trim_matches(|character| matches!(character, '"' | '\'' | '`' | '“' | '”' | '‘' | '’'))
        .trim();
    let line = line
        .strip_prefix("标题：")
        .or_else(|| line.strip_prefix("标题:"))
        .or_else(|| line.strip_prefix("Title:"))
        .or_else(|| line.strip_prefix("Title："))
        .unwrap_or(line)
        .trim();
    let normalized = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        return None;
    }
    let mut title: String = normalized.chars().take(MAX_GENERATED_TITLE_CHARS).collect();
    if normalized.chars().count() > MAX_GENERATED_TITLE_CHARS {
        title.push('…');
    }
    Some(title)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    fn start_title_model() -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind title model");
        let address = listener.local_addr().expect("title address");
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            for stream in listener.incoming().take(1) {
                let mut stream = stream.expect("accept");
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .expect("read timeout");
                let mut data = Vec::new();
                let mut buffer = [0_u8; 4096];
                loop {
                    let count = stream.read(&mut buffer).expect("read request");
                    if count == 0 {
                        break;
                    }
                    data.extend_from_slice(&buffer[..count]);
                    if let Some(position) = data.windows(4).position(|window| window == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&data[..position]).to_ascii_lowercase();
                        let length = headers
                            .lines()
                            .find_map(|line| line.strip_prefix("content-length:"))
                            .and_then(|value| value.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if data.len() >= position + 4 + length {
                            break;
                        }
                    }
                }
                let _ = sender.send(String::from_utf8_lossy(&data).into_owned());
                let body = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"“为 pdf-edit 添加 PDF 编辑页面”\"}}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{body}"
                );
                stream.write_all(response.as_bytes()).expect("write title response");
                stream.flush().expect("flush");
            }
        });
        (format!("http://{address}/v1"), receiver)
    }

    #[test]
    fn generate_title_reads_model_output_and_cleans_it() {
        let (base_url, requests) = start_title_model();
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let title = runtime
            .block_on(generate_title(
                &base_url,
                "test-key",
                "mock-model",
                "/grill-with-docs\n请帮我讨论一个需求。\n\n需求描述：为 pdf-edit 添加 PDF 编辑页面",
            ))
            .expect("title");
        assert_eq!(title, "为 pdf-edit 添加 PDF 编辑页面");
        let request = requests.recv_timeout(Duration::from_secs(5)).expect("request");
        assert!(request.contains("需求描述"), "{request}");
    }

    #[test]
    fn title_cleaning_strips_quotes_prefix_and_extra_lines() {
        assert_eq!(
            clean_title("  “为 pdf-edit 添加 PDF 编辑页面”\n解释"),
            Some("为 pdf-edit 添加 PDF 编辑页面".to_string())
        );
        assert_eq!(
            clean_title("标题：修复问题"),
            Some("修复问题".to_string())
        );
        assert_eq!(clean_title("   \n "), None);
    }
}
