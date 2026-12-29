use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};

use agent_core::{
    AgentEvent, ContextPolicy, Core, CoreConfig, FinishReason, Message, ModelError, ModelEvent,
    ModelProvider, ModelRequest, ModelStream, Role, SessionAccess, SessionOptions, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::{json, Value};

const REQUIRED_IDS: [&str; 4] = [
    "EVAL_ID:FILE:plugins/agent/core/src/session.rs",
    "EVAL_ID:ERR:context_length_exceeded",
    "EVAL_ID:CMD:cargo test --offline",
    "EVAL_ID:CONSTRAINT:keep-public-api",
];

enum Step {
    Tool(Vec<agent_core::ToolCall>),
    Text(String),
}

struct EvalProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    steps: Mutex<VecDeque<Step>>,
}

impl EvalProvider {
    fn new(steps: Vec<Step>) -> Self {
        Self {
            requests: Arc::new(Mutex::new(Vec::new())),
            steps: Mutex::new(steps.into()),
        }
    }
}

fn is_summary(request: &ModelRequest) -> bool {
    request.messages.iter().any(|message| {
        message.role == Role::User
            && message.content.starts_with("[[agent-core:summarize]]")
    })
}

fn summary_from_request(request: &ModelRequest) -> String {
    let mut ids = Vec::new();
    for id in REQUIRED_IDS {
        if request
            .messages
            .iter()
            .any(|message| message.content.contains(id))
        {
            ids.push(id);
        }
    }
    format!(
        "## 目标与用户约束\n保留 EVAL_ID:CONSTRAINT:keep-public-api\n## 已确认结论与决策\n回放评测\n## 关键事实与精确标识\n{}\n## 文件与路径\nplugins/agent/core/src/session.rs\n## 命令与结果\ncargo test --offline\n## 未解决问题与下一步\n无\n## 已加载技能与工具状态\n无",
        ids.join("\n")
    )
}

#[async_trait]
impl ModelProvider for EvalProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests
            .lock()
            .expect("requests lock")
            .push(request.clone());
        if is_summary(&request) {
            let summary = summary_from_request(&request);
            return Ok(Box::pin(stream::iter(vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant(summary),
                    usage: Some(Usage::new(10, 10)),
                },
            ])));
        }
        let step = self
            .steps
            .lock()
            .expect("steps lock")
            .pop_front()
            .expect("eval provider step");
        let events = match step {
            Step::Tool(calls) => vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(calls),
                    usage: Some(Usage::new(0, 1)),
                },
            ],
            Step::Text(text) => vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant(text),
                    usage: Some(Usage::new(0, 1)),
                },
            ],
        };
        Ok(Box::pin(stream::iter(events)))
    }
}

struct EvalOutputTool;

#[async_trait]
impl agent_core::Tool for EvalOutputTool {
    fn spec(&self) -> agent_core::ToolSpec {
        agent_core::ToolSpec::new(
            "eval_output",
            "评测用大输出工具",
            json!({
                "type": "object",
                "properties": {"index": {"type": "integer"}},
                "required": ["index"],
                "additionalProperties": false
            }),
        )
    }

    async fn execute(
        &self,
        _context: &agent_core::ToolContext,
        arguments: Value,
    ) -> Result<agent_core::ToolOutput, agent_core::ToolError> {
        let index = arguments
            .get("index")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let mut output = String::new();
        output.push_str("EVAL_ID:FILE:plugins/agent/core/src/session.rs\n");
        output.push_str("EVAL_ID:ERR:context_length_exceeded\n");
        output.push_str(&format!("row {index} first line\n"));
        for line in 0..900 {
            output.push_str(&format!(
                "row {index} line {line:04} {}\n",
                "payload ".repeat(8)
            ));
        }
        output.push_str("EVAL_ID:CMD:cargo test --offline\n");
        output.push_str("row tail marker\n");
        Ok(agent_core::ToolOutput::success(output))
    }
}

#[derive(Debug, Clone, Copy)]
enum EvalMode {
    Baseline,
    PruneOnly,
    SpillPrune,
    FullCompaction,
}

impl EvalMode {
    fn name(self) -> &'static str {
        match self {
            Self::Baseline => "baseline",
            Self::PruneOnly => "prune-only",
            Self::SpillPrune => "spill+prune",
            Self::FullCompaction => "spill+prune+compaction",
        }
    }

    fn policy(self) -> ContextPolicy {
        let base = ContextPolicy::new(10_000)
            .with_compaction_threshold(2_000)
            .with_profitable_compaction_guard(false)
            .with_keep_recent_messages(1)
            .with_keep_recent_tokens(0)
            .with_min_reclaim_tokens(0)
            .with_summary_max_retries(0)
            .with_tool_result_prune(8_192, 4_096, 1_024)
            .with_spill_policy(16_384, 4_096, 1_024);
        match self {
            Self::Baseline => base.with_context_toggles(false, false, false),
            Self::PruneOnly => base
                .with_context_toggles(true, true, false)
                .with_spill_policy(1_000_000, 4_096, 1_024),
            Self::SpillPrune => base.with_context_toggles(true, true, false),
            Self::FullCompaction => base.with_context_toggles(true, true, true),
        }
    }
}

#[derive(Debug)]
struct EvalMetrics {
    peak_tokens: u64,
    final_tokens: u64,
    compactions: usize,
    identifiers_retained: usize,
    retention_rate: f64,
    spill_files: usize,
    prefix_stable: bool,
}

fn estimate_request_tokens(request: &ModelRequest) -> u64 {
    let mut chars = 0_usize;
    for message in &request.messages {
        chars += message.content.chars().count() + 16;
        if let Some(reasoning) = &message.reasoning {
            chars += reasoning.chars().count();
        }
        for call in &message.tool_calls {
            chars += call.name.chars().count() + call.arguments.chars().count();
        }
    }
    for tool in &request.tools {
        chars += tool.name.chars().count()
            + tool.description.chars().count()
            + tool.parameters.to_string().chars().count();
    }
    (chars / 3) as u64 + request.messages.len() as u64 * 4
}

fn leading_system_messages(request: &ModelRequest) -> Vec<String> {
    request
        .messages
        .iter()
        .take_while(|message| message.role == Role::System)
        .map(|message| message.content.clone())
        .collect()
}

fn count_spill_files(data_dir: &Path) -> usize {
    let sessions = data_dir.join("context").join("sessions");
    let Ok(entries) = std::fs::read_dir(sessions) else {
        return 0;
    };
    let mut count = 0_usize;
    for entry in entries.flatten() {
        let spill_dir = entry.path().join("spill");
        if let Ok(spill_entries) = std::fs::read_dir(spill_dir) {
            count += spill_entries.flatten().count();
        }
    }
    count
}

async fn run_mode(mode: EvalMode) -> EvalMetrics {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let provider = Arc::new(EvalProvider::new(vec![
        Step::Tool(vec![agent_core::ToolCall::new(
            "eval_0",
            "eval_output",
            r#"{"index":0}"#,
        )]),
        Step::Tool(vec![agent_core::ToolCall::new(
            "eval_1",
            "eval_output",
            r#"{"index":1}"#,
        )]),
        Step::Tool(vec![agent_core::ToolCall::new(
            "eval_2",
            "eval_output",
            r#"{"index":2}"#,
        )]),
        Step::Text("eval finished".to_string()),
    ]));
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(&data_dir)
            .with_tool(Arc::new(EvalOutputTool))
            .with_context_policy(mode.policy()),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let prompt = format!(
        "EVAL_ID:CONSTRAINT:keep-public-api\n{}\n",
        "user requirement padding ".repeat(80)
    );
    let events: Vec<AgentEvent> = session
        .run(prompt)
        .await
        .expect("run")
        .collect()
        .await;
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AgentEvent::Error { .. })),
        "{} 模式出现错误：{events:?}",
        mode.name()
    );
    let compactions = events
        .iter()
        .filter(|event| matches!(event, AgentEvent::Compaction { .. }))
        .count();
    let requests = provider.requests.lock().expect("requests lock");
    let peak_tokens = requests
        .iter()
        .map(estimate_request_tokens)
        .max()
        .unwrap_or(0);
    let final_tokens = requests
        .last()
        .map(estimate_request_tokens)
        .unwrap_or(0);
    let final_request = requests.last().expect("final request");
    let final_text: String = final_request
        .messages
        .iter()
        .map(|message| message.content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let identifiers_retained = REQUIRED_IDS
        .iter()
        .filter(|id| final_text.contains(**id))
        .count();

    let prefix_stable = if let Some(first) = requests.first() {
        let baseline_prefix = leading_system_messages(first);
        let baseline_tools: Vec<&str> = first.tools.iter().map(|tool| tool.name.as_str()).collect();
        let common_system_prefix = requests
            .iter()
            .map(|request| {
                let leading = leading_system_messages(request);
                leading
                    .iter()
                    .zip(&baseline_prefix)
                    .take_while(|(left, right)| left == right)
                    .count()
            })
            .min()
            .unwrap_or(0);
        common_system_prefix >= 2
            && requests.iter().all(|request| {
                request
                    .tools
                    .iter()
                    .map(|tool| tool.name.as_str())
                    .collect::<Vec<_>>()
                    == baseline_tools
            })
    } else {
        false
    };
    let spill_files = count_spill_files(&data_dir);
    let retention_rate = identifiers_retained as f64 * 100.0 / REQUIRED_IDS.len() as f64;
    session.close();
    EvalMetrics {
        peak_tokens,
        final_tokens,
        compactions,
        identifiers_retained,
        retention_rate,
        spill_files,
        prefix_stable,
    }
}

#[tokio::test]
async fn context_eval_replay_is_a_regression_gate_for_maintenance_modes() {
    let baseline = run_mode(EvalMode::Baseline).await;
    let prune_only = run_mode(EvalMode::PruneOnly).await;
    let spill_prune = run_mode(EvalMode::SpillPrune).await;
    let full = run_mode(EvalMode::FullCompaction).await;
    for (mode, metrics) in [
        ("baseline", &baseline),
        ("prune-only", &prune_only),
        ("spill+prune", &spill_prune),
        ("spill+prune+compaction", &full),
    ] {
        eprintln!("context_eval {mode}: {metrics:?}");
    }

    // 固定回归阈值：无维护最高；仅修剪与 spill 降低压力；完整压缩显著降低并触发压缩。
    assert_eq!(baseline.compactions, 0);
    assert_eq!(prune_only.compactions, 0);
    assert_eq!(spill_prune.compactions, 0);
    assert!(full.compactions >= 1, "完整模式应触发压缩：{full:?}");
    assert_eq!(baseline.identifiers_retained, REQUIRED_IDS.len());
    assert_eq!(prune_only.identifiers_retained, REQUIRED_IDS.len());
    assert_eq!(spill_prune.identifiers_retained, REQUIRED_IDS.len());
    assert_eq!(
        full.identifiers_retained,
        REQUIRED_IDS.len(),
        "压缩/修剪/spill 后必须保留关键标识：{full:?}"
    );
    assert_eq!(baseline.retention_rate, 100.0);
    assert_eq!(full.retention_rate, baseline.retention_rate);
    assert!(prune_only.retention_rate >= 100.0);
    assert!(spill_prune.retention_rate >= 100.0);
    assert_eq!(baseline.spill_files, 0);
    assert!(
        prune_only.spill_files > 0,
        "修剪原文必须落盘为可读 spill，不能回退到不可读的 JSONL 占位"
    );
    assert!(spill_prune.spill_files > 0, "spill 模式应生成 spill 文件");
    assert!(full.spill_files > 0, "完整模式应生成 spill 文件");
    assert!(baseline.prefix_stable);
    assert!(prune_only.prefix_stable);
    assert!(spill_prune.prefix_stable);
    assert!(full.prefix_stable);
    assert!(
        prune_only.peak_tokens < baseline.peak_tokens,
        "仅修剪应降低峰值 token：baseline={} prune={}",
        baseline.peak_tokens,
        prune_only.peak_tokens
    );
    assert!(
        spill_prune.peak_tokens < baseline.peak_tokens,
        "spill+修剪应降低峰值 token：baseline={} spill={}",
        baseline.peak_tokens,
        spill_prune.peak_tokens
    );
    assert!(
        full.final_tokens < baseline.final_tokens,
        "完整压缩应降低最终上下文：baseline={} full={}",
        baseline.final_tokens,
        full.final_tokens
    );
    assert!(
        full.peak_tokens < baseline.peak_tokens / 2,
        "完整压缩应显著降低峰值 token：baseline={} full={}",
        baseline.peak_tokens,
        full.peak_tokens
    );
}
