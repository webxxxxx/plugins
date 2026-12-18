use std::io::{self, Write};
use std::sync::Arc;

use agent_core::{
    AgentEvent, Core, CoreConfig, FinishReason, Message, ModelError, ModelEvent, ModelProvider,
    ModelRequest, ModelStream, SessionAccess, SessionOptions, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};

/// 最小无 UI 测试驱动使用的 echo provider，不访问网络。
struct EchoProvider;

#[async_trait]
impl ModelProvider for EchoProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let prompt = request
            .messages
            .last()
            .map(|message| message.content.clone())
            .unwrap_or_default();
        let reply = format!("echo: {prompt}");
        let input_tokens = prompt.chars().count() as u64;
        let output_tokens = reply.chars().count() as u64;
        let usage = Usage::new(input_tokens, output_tokens);
        let events = vec![
            ModelEvent::Started,
            ModelEvent::TextDelta(reply.clone()),
            ModelEvent::Usage(usage),
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message: Message::assistant(reply),
                usage: Some(usage),
            },
        ];
        Ok(Box::pin(stream::iter(events)))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let prompt = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
    let prompt = if prompt.trim().is_empty() {
        "hello from agent-core".to_string()
    } else {
        prompt
    };

    let provider: Arc<dyn ModelProvider> = Arc::new(EchoProvider);
    let core = Core::new(CoreConfig::new(provider));
    let workspace = std::env::current_dir()?;
    let session = core
        .open_session(SessionOptions::new(workspace, SessionAccess::ReadOnly))
        .await?;

    let mut run = session.run(prompt).await?;
    let mut failed = false;
    while let Some(event) = run.next().await {
        match event {
            AgentEvent::Model(ModelEvent::TextDelta(text)) => {
                print!("{text}");
                io::stdout().flush()?;
            }
            AgentEvent::Model(ModelEvent::Error(error)) => {
                eprintln!("模型错误：{error}");
                failed = true;
            }
            AgentEvent::Error { error, .. } => {
                eprintln!("运行错误：{error}");
                failed = true;
            }
            AgentEvent::Cancelled { .. } => {
                eprintln!("回合已取消");
                failed = true;
            }
            _ => {}
        }
    }
    println!();
    session.close();

    if failed {
        return Err(io::Error::other("模型运行失败").into());
    }
    Ok(())
}
