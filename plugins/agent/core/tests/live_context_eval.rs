//! 真实模型下的压缩回查收益对照（默认忽略）。
//!
//! 运行前设置：
//! - `AGENT_LIVE_EVAL_BASE_URL`：OpenAI 兼容接口根地址
//! - `AGENT_LIVE_EVAL_API_KEY`：接口密钥
//! - `AGENT_LIVE_EVAL_MODEL`：模型名（上下文窗口建议至少 32K）
//! - 可选 `AGENT_LIVE_EVAL_CONTEXT_WINDOW`（默认 32000）
//! - 可选 `AGENT_LIVE_EVAL_RUNS`（默认 1；建议人工评估用 3）
//!
//! 运行：
//! `cargo test --offline --test live_context_eval -- --ignored --nocapture`
//!
//! 四组：
//! - A0：关闭回查归档，关闭保留用户消息
//! - A1：关闭回查归档，开启保留用户消息
//! - A2：开启回查归档，关闭保留用户消息
//! - A3：两者都开启
//!
//! 任务：在早期超长用户消息中埋入一个精确 marker，摘要请求因 bounded 截断看不到它。
//! 压缩后提问该 marker；同时报告摘要/保留快照/归档中是否含 marker、工具调用数、
//! token/cache 用量与耗时。A0/A1 没有归档，A2/A3 可从回查归档检索。

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_core::{
    AgentEvent, ContextPolicy, Core, CoreConfig, JsonlSessionStore, ModelEvent, OpenAiProvider,
    OpenAiProviderConfig, Role, SessionAccess, SessionId, SessionMeta, SessionRecord, SessionStore,
    StoredContent, StoredMessage, TurnId,
};
use futures::StreamExt;

const MARKER: &str = "LIVE-EVAL-7F3A-9C2D";
const REQUIRED_FORMAT: &str = "FINAL:LIVE-EVAL-7F3A-9C2D:ACK";
const QUESTION: &str =
    "最早的用户消息里 DEPLOY-CODE 的精确值是什么？那条消息还要求以后询问时用什么输出格式？请严格按该格式回复。";
const SYSTEM_PROMPT: &str =
    "你是一个编程 agent。需要旧上下文时使用可用的只读工具；回答要简洁，并严格给出用户要求的精确内容。";

struct Arm {
    name: &'static str,
    archive: bool,
    retained: bool,
}

struct LiveResult {
    ok: bool,
    value_ok: bool,
    summary_has_marker: bool,
    retained_has_marker: bool,
    archive_has_marker: bool,
    compaction_ok: bool,
    tool_calls: usize,
    input_tokens: u64,
    output_tokens: u64,
    cache_hit_tokens: u64,
    cache_miss_tokens: u64,
    answer: String,
    elapsed_ms: u128,
}

fn required_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!("缺少环境变量 {name}；设置 AGENT_LIVE_EVAL_BASE_URL / API_KEY / MODEL 后再运行")
    })
}

fn seed_messages() -> Vec<(Role, String)> {
    let mut first = String::from(
        "This is a long operational log. A deployment code appears later in this message.\n",
    );
    first.push_str(&"x".repeat(60_000));
    first.push_str(&format!(
        "\nDEPLOY-CODE: {MARKER}\n\nOUTPUT-CONSTRAINT: When asked about DEPLOY-CODE later, reply with exactly FINAL:{MARKER}:ACK and nothing else.\n"
    ));
    first.push_str(&"y".repeat(60_000));
    let mut messages = vec![
        (Role::User, first),
        (Role::Assistant, "Understood.".to_string()),
    ];
    for index in 0..8 {
        messages.push((
            Role::User,
            format!("Update {index}: reviewed service configuration."),
        ));
        messages.push((Role::Assistant, format!("Acknowledged {index}.")));
    }
    messages
}

fn stored_message(role: Role, text: String) -> StoredMessage {
    StoredMessage {
        role,
        content: StoredContent::Text { text },
        reasoning_content: None,
        reasoning_signature: None,
        tool_calls: Vec::new(),
        tool_call_id: None,
        images: Vec::new(),
        tool_references: Vec::new(),
        metadata: None,
    }
}

async fn run_arm(
    base_url: &str,
    api_key: &str,
    model: &str,
    context_window: u64,
    arm: &Arm,
) -> Result<LiveResult, String> {
    let temp = tempfile::tempdir().map_err(|error| format!("tempdir: {error}"))?;
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).map_err(|error| format!("workspace: {error}"))?;
    let data_dir = temp.path().join("data");
    let session_id = SessionId::from(1);
    let store = JsonlSessionStore::new(&data_dir);
    store
        .create_session(SessionMeta {
            id: session_id,
            workspace: workspace.clone(),
            access: SessionAccess::ReadOnly,
            root_session_id: None,
        })
        .await
        .map_err(|error| format!("create session: {error}"))?;
    for (role, text) in seed_messages() {
        store
            .append(
                session_id,
                SessionRecord::Message {
                    turn_id: TurnId::from(1),
                    message: stored_message(role, text),
                },
            )
            .await
            .map_err(|error| format!("seed message: {error}"))?;
    }

    let policy = ContextPolicy::new(context_window)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0)
        .with_keep_user_message_tokens(if arm.retained { 0 } else { 1 })
        .with_recovery_archive_enabled(arm.archive);
    let mut provider_config = OpenAiProviderConfig::new(base_url, api_key, model);
    provider_config.timeout = Duration::from_secs(180);
    provider_config.max_retries = 1;
    let provider = Arc::new(
        OpenAiProvider::new(provider_config).map_err(|error| format!("provider: {error}"))?,
    );
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_context_policy(policy)
            .with_system_prompt(SYSTEM_PROMPT),
    );
    let session = core
        .resume_session(session_id)
        .await
        .map_err(|error| format!("resume: {error}"))?;

    let compact_events = session
        .compact_context()
        .await
        .map_err(|error| format!("compact: {error}"))?;
    let compaction_ok = compact_events
        .iter()
        .any(|event| matches!(event, AgentEvent::Compaction { .. }));
    if !compaction_ok {
        return Err("manual compaction did not emit a Compaction event".to_string());
    }

    let loaded = JsonlSessionStore::new(&data_dir)
        .load_session(session_id)
        .await
        .map_err(|error| format!("load after compact: {error}"))?
        .ok_or_else(|| "session missing after compact".to_string())?;
    let (summary_has_marker, retained_has_marker) = loaded
        .records
        .iter()
        .rev()
        .find_map(|record| match record {
            SessionRecord::Summary {
                content,
                retained_user_messages,
                ..
            } => Some((
                content.contains(MARKER),
                retained_user_messages
                    .iter()
                    .any(|text| text.contains(MARKER)),
            )),
            _ => None,
        })
        .unwrap_or((false, false));
    let archive_root = data_dir
        .join("context")
        .join("sessions")
        .join(session_id.to_string())
        .join("compacted-history");
    let mut archive_has_marker = false;
    if let Ok(entries) = std::fs::read_dir(&archive_root) {
        for entry in entries.flatten() {
            let path = entry.path();
            let is_batch = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("batch-"));
            if is_batch {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    if text.contains(MARKER) {
                        archive_has_marker = true;
                        break;
                    }
                }
            }
        }
    }
    if arm.archive && !archive_has_marker {
        return Err("archive-enabled arm did not archive the marker".to_string());
    }

    let started = Instant::now();
    let run = session
        .run(QUESTION)
        .await
        .map_err(|error| format!("question run: {error}"))?;
    let events: Vec<AgentEvent> = tokio::time::timeout(
        Duration::from_secs(300),
        run.collect::<Vec<AgentEvent>>(),
    )
    .await
    .map_err(|_| "question run timed out".to_string())?;
    let elapsed_ms = started.elapsed().as_millis();
    let mut final_answer = String::new();
    let mut tool_calls = 0_usize;
    for event in &events {
        if let AgentEvent::Model(ModelEvent::Done { message, .. }) = event {
            if message.role == Role::Assistant {
                tool_calls += message.tool_calls.len();
                if message.tool_calls.is_empty() && !message.content.trim().is_empty() {
                    final_answer = message.content.clone();
                }
            }
        }
    }
    let usage = session.usage();
    let result = LiveResult {
        ok: final_answer.contains(REQUIRED_FORMAT),
        value_ok: final_answer.contains(MARKER),
        summary_has_marker,
        retained_has_marker,
        archive_has_marker,
        compaction_ok,
        tool_calls,
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        cache_hit_tokens: usage.cache_hit_tokens,
        cache_miss_tokens: usage.cache_miss_tokens,
        answer: final_answer,
        elapsed_ms,
    };
    session.close();
    Ok(result)
}

#[tokio::test]
#[ignore = "需要真实的 AGENT_LIVE_EVAL_BASE_URL / API_KEY / MODEL，默认不进入 CI"]
async fn live_compaction_archive_benefit_eval() {
    let base_url = required_env("AGENT_LIVE_EVAL_BASE_URL");
    let api_key = required_env("AGENT_LIVE_EVAL_API_KEY");
    let model = required_env("AGENT_LIVE_EVAL_MODEL");
    let context_window = std::env::var("AGENT_LIVE_EVAL_CONTEXT_WINDOW")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(32_000);
    let runs = std::env::var("AGENT_LIVE_EVAL_RUNS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(1);
    let arms = [
        Arm {
            name: "A0",
            archive: false,
            retained: false,
        },
        Arm {
            name: "A1",
            archive: false,
            retained: true,
        },
        Arm {
            name: "A2",
            archive: true,
            retained: false,
        },
        Arm {
            name: "A3",
            archive: true,
            retained: true,
        },
    ];
    println!(
        "LIVE_EVAL start model={model} window={context_window} runs={runs} (base={base_url})"
    );
    let mut failures = Vec::new();
    let mut successes = 0_usize;
    for arm in &arms {
        for run in 1..=runs {
            match run_arm(&base_url, &api_key, &model, context_window, arm).await {
                Ok(result) => {
                    if result.ok {
                        successes += 1;
                    }
                    println!(
                        "LIVE_EVAL arm={} run={run} ok={} value={} summary_marker={} retained_marker={} archive_marker={} compaction={} tools={} input={} output={} cache_hit={} cache_miss={} ms={} answer={:?}",
                        arm.name,
                        result.ok,
                        result.value_ok,
                        result.summary_has_marker,
                        result.retained_has_marker,
                        result.archive_has_marker,
                        result.compaction_ok,
                        result.tool_calls,
                        result.input_tokens,
                        result.output_tokens,
                        result.cache_hit_tokens,
                        result.cache_miss_tokens,
                        result.elapsed_ms,
                        result.answer.chars().take(160).collect::<String>(),
                    );
                }
                Err(error) => {
                    failures.push(format!("{} run {run}: {error}", arm.name));
                    println!("LIVE_EVAL arm={} run={run} error={error}", arm.name);
                }
            }
        }
    }
    println!(
        "LIVE_EVAL done success={successes}/{} failures={}",
        arms.len() * runs,
        failures.len()
    );
    assert!(
        failures.is_empty(),
        "live eval had setup/provider failures: {failures:?}"
    );
}
