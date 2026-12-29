use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agent_core::{
    AgentEvent, ApprovalDecision, ApprovalHandler, ApprovalRequest, Core, CoreConfig, FinishReason,
    JsonlSessionStore, Message, ModelError, ModelEvent, ModelProvider, ModelRequest, ModelStream,
    Role, SessionAccess, SessionOptions, ToolCall, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::{json, Value};

enum Step {
    Tool(Vec<ToolCall>),
    Text(String),
    Error(ModelError),
}

struct ScriptedProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    steps: Mutex<VecDeque<Step>>,
}

impl ScriptedProvider {
    fn new(steps: Vec<Step>) -> Self {
        Self {
            requests: Arc::new(Mutex::new(Vec::new())),
            steps: Mutex::new(steps.into()),
        }
    }
}

#[async_trait]
impl ModelProvider for ScriptedProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        self.requests.lock().expect("requests lock").push(request);
        let step = self
            .steps
            .lock()
            .expect("steps lock")
            .pop_front()
            .expect("fake provider step");
        let events = match step {
            Step::Tool(calls) => vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(calls),
                    usage: Some(Usage::new(1, 1)),
                },
            ],
            Step::Text(text) => vec![
                ModelEvent::Started,
                ModelEvent::TextDelta(text.clone()),
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant(text),
                    usage: Some(Usage::new(1, 1)),
                },
            ],
            Step::Error(error) => return Err(error),
        };
        Ok(Box::pin(stream::iter(events)))
    }
}

struct AutoApprove {
    requests: Arc<Mutex<Vec<ApprovalRequest>>>,
}

#[async_trait]
impl ApprovalHandler for AutoApprove {
    async fn decide(&self, request: ApprovalRequest) -> ApprovalDecision {
        self.requests.lock().expect("approvals").push(request);
        ApprovalDecision::Approve
    }
}

fn tool_message<'a>(request: &'a ModelRequest, id: &str) -> &'a Message {
    request
        .messages
        .iter()
        .find(|message| message.role == Role::Tool && message.tool_call_id.as_deref() == Some(id))
        .expect("tool result message")
}

#[tokio::test]
async fn model_calls_subagent_tool_for_read_subagent_and_gets_output_and_events() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "sub_call",
            "subagent",
            r#"{"prompt":"inspect the workspace","access":"read","name":"Inspect workspace"}"#,
        )]),
        Step::Text("child result".to_string()),
        Step::Text("parent done".to_string()),
    ]));
    let requests = Arc::clone(&provider.requests);
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(Arc::new(AutoApprove {
                requests: Arc::clone(&approvals),
            })),
    );
    let parent = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open parent");
    let events: Vec<AgentEvent> = parent
        .run("delegate a read-only review")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));

    let requests = requests.lock().expect("requests");
    assert_eq!(requests.len(), 3);
    assert!(requests[0].tools.iter().any(|tool| tool.name == "subagent"));
    let result = tool_message(&requests[2], "sub_call");
    let payload: Value = serde_json::from_str(&result.content).expect("subagent JSON result");
    assert_eq!(payload["output"], "child result");
    assert_eq!(payload["access"], "read");
    assert_eq!(
        payload["workspace"],
        parent.workspace().to_string_lossy().as_ref()
    );
    assert_ne!(payload["session_id"], parent.id().to_string());
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::SubagentStarted {
            session_id,
            prompt,
            name,
        } if session_id.to_string() == payload["session_id"]
            && prompt == "inspect the workspace"
            && name.as_deref() == Some("Inspect workspace")
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::SubagentProgress { session_id }
            if session_id.to_string() == payload["session_id"]
    )));
    assert!(payload["usage"]["total_tokens"].as_u64().unwrap_or(0) >= 2);
    let mut keys: Vec<&str> = payload
        .as_object()
        .expect("payload object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "access",
            "output",
            "session_id",
            "stats",
            "status",
            "usage",
            "workspace"
        ]
    );
    assert!(payload.get("events").is_none(), "父会话不应再收到 Debug 事件列表");
    assert_eq!(payload["status"], "completed");
    assert!(payload["stats"]["events"].as_u64().unwrap_or(0) > 0);
    assert_eq!(payload["stats"]["cancelled"], false);
    assert!(payload["stats"]["tool_calls"].is_u64());
    assert!(payload["stats"]["compactions"].is_u64());

    let approvals = approvals.lock().expect("approvals");
    assert!(
        approvals.is_empty(),
        "read 子代理调用应为只读动作，不进入审批"
    );
    parent.close();
}

#[tokio::test]
async fn large_subagent_output_is_spilled_and_parent_receives_bounded_payload() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let huge_output = format!("{}END_OF_REPORT", "Z".repeat(20_000));
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "sub_call",
            "subagent",
            r#"{"prompt":"inspect large output","access":"read"}"#,
        )]),
        Step::Text(huge_output.clone()),
        Step::Text("parent done".to_string()),
    ]));
    let requests = Arc::clone(&provider.requests);
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(Arc::new(AutoApprove {
                requests: Arc::clone(&approvals),
            })),
    );
    let parent = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open parent");
    let _: Vec<AgentEvent> = parent
        .run("delegate large output")
        .await
        .expect("run")
        .collect()
        .await;
    let requests = requests.lock().expect("requests");
    let result = tool_message(&requests[2], "sub_call");
    let payload: Value = serde_json::from_str(&result.content).expect("subagent JSON result");
    assert_eq!(payload["status"], "completed");
    assert!(payload.get("events").is_none());
    let output = payload["output"].as_str().expect("output");
    assert!(output.contains("full content saved to:"));
    assert!(output.chars().count() < 12_000);
    assert!(output.contains("END_OF_REPORT"));
    let spill_path = output
        .split("full content saved to: ")
        .nth(1)
        .expect("spill locator")
        .split(" ...]")
        .next()
        .expect("spill path");
    let saved = std::fs::read_to_string(spill_path).expect("spill file");
    assert_eq!(saved, huge_output);
    assert!(payload["stats"]["events"].as_u64().unwrap_or(0) > 0);
    parent.close();
}

#[tokio::test]
async fn large_subagent_output_truncates_when_parent_spill_is_unavailable() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let huge_output = "Q".repeat(20_000);
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "sub_call",
            "subagent",
            r#"{"prompt":"inspect large output","access":"read"}"#,
        )]),
        Step::Text(huge_output),
        Step::Text("parent done".to_string()),
    ]));
    let requests = Arc::clone(&provider.requests);
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider)
            .with_session_store(Arc::new(JsonlSessionStore::new(
                temp.path().join("data"),
            )))
            .with_approval_handler(Arc::new(AutoApprove {
                requests: Arc::clone(&approvals),
            })),
    );
    let parent = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open parent");
    let _: Vec<AgentEvent> = parent
        .run("delegate large output")
        .await
        .expect("run")
        .collect()
        .await;
    let requests = requests.lock().expect("requests");
    let result = tool_message(&requests[2], "sub_call");
    let payload: Value = serde_json::from_str(&result.content).expect("subagent JSON result");
    let output = payload["output"].as_str().expect("output");
    assert!(output.contains("未配置 spill 存储"));
    assert!(output.chars().count() < 12_000);
    assert_eq!(payload["stats"]["cancelled"], false);
    parent.close();
}

#[tokio::test]
async fn read_subagent_stays_read_only_even_with_parent_auto_approve() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "sub_call",
            "subagent",
            r#"{"prompt":"write from child","access":"read"}"#,
        )]),
        Step::Tool(vec![ToolCall::new(
            "write_call",
            "write_file",
            r#"{"path":"child.txt","content":"child wrote\n"}"#,
        )]),
        Step::Text("child wrote".to_string()),
        Step::Text("parent done".to_string()),
    ]));
    let requests = Arc::clone(&provider.requests);
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(Arc::new(AutoApprove {
                requests: Arc::clone(&approvals),
            })),
    );
    let parent = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open parent");
    let events: Vec<AgentEvent> = parent
        .run("delegate read child write")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    assert!(
        !workspace.join("child.txt").exists(),
        "read 子代理不应绕过只读限制写文件"
    );
    let approvals = approvals.lock().expect("approvals");
    assert!(
        approvals.is_empty(),
        "只读硬拒绝不应进入审批：{}",
        approvals
            .iter()
            .map(|request| request.tool_name.as_str())
            .collect::<Vec<_>>()
            .join(",")
    );
    let requests = requests.lock().expect("requests");
    let result = tool_message(requests.last().expect("last request"), "sub_call");
    let payload: Value = serde_json::from_str(&result.content).expect("subagent JSON result");
    assert_eq!(payload["access"], "read");
    parent.close();
}

#[tokio::test]
async fn subagent_model_error_is_reported_as_tool_failure_and_persisted() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let data_dir = temp.path().join("data");
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "sub_call",
            "subagent",
            r#"{"prompt":"inspect failing workspace","access":"read","name":"Failing inspect"}"#,
        )]),
        Step::Error(ModelError::Provider("上下文超过模型上限".to_string())),
        Step::Text("parent handled failure".to_string()),
    ]));
    let requests = Arc::clone(&provider.requests);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_approval_handler(Arc::new(AutoApprove {
                requests: Arc::new(Mutex::new(Vec::new())),
            })),
    );
    let parent = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open parent");
    let events: Vec<AgentEvent> = parent
        .run("delegate failing child")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ToolCallCompleted {
            tool_name,
            success: false,
            kind,
            ..
        } if tool_name == "subagent" && kind == "failed"
    )));
    let requests = requests.lock().expect("requests");
    let result = tool_message(requests.last().expect("last request"), "sub_call");
    assert!(
        result.content.contains("子代理执行失败")
            && result.content.contains("上下文超过模型上限"),
        "子代理失败应回传给父代理：{}",
        result.content
    );
    assert!(
        !result.content.contains("TurnStarted"),
        "失败结果不应再携带事件流"
    );
    let session_dir = data_dir.join("sessions");
    let mut found_error_record = false;
    for entry in std::fs::read_dir(&session_dir).expect("sessions dir") {
        let dir = entry.expect("entry").path();
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !name.starts_with("transcript-") || !name.ends_with(".jsonl") || name.contains(".index.")
            {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(file.path()) else {
                continue;
            };
            if text.contains("\"type\":\"error\"") && text.contains("上下文超过模型上限") {
                found_error_record = true;
            }
        }
    }
    assert!(found_error_record, "子会话日志应持久化错误记录");
    parent.close();
}

fn create_dir(path: &Path) {
    std::fs::create_dir_all(path).expect("create dir");
}

fn run_git(cwd: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn init_repo_with_worktree(root: &Path) -> (PathBuf, PathBuf) {
    let repo = root.join("repo");
    create_dir(&repo);
    run_git(&repo, &["init"]);
    run_git(&repo, &["config", "user.name", "Agent Core Test"]);
    run_git(
        &repo,
        &["config", "user.email", "agent-core@example.invalid"],
    );
    run_git(&repo, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.join("README.md"), "fixture\n").expect("write fixture");
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-m", "init"]);
    let worktree = root.join("worktree");
    run_git(
        &repo,
        &[
            "worktree",
            "add",
            "--detach",
            worktree.to_str().expect("worktree utf-8"),
        ],
    );
    (repo, worktree)
}

#[tokio::test]
async fn model_calls_subagent_tool_for_write_subagent_in_worktree() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (repo, worktree) = init_repo_with_worktree(temp.path());
    let arguments = json!({
        "prompt": "write the feature in the worktree",
        "access": "write",
        "workspace": worktree.to_string_lossy(),
    });
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "sub_call",
            "subagent",
            arguments.to_string(),
        )]),
        Step::Tool(vec![ToolCall::new(
            "write_call",
            "write_file",
            r#"{"path":"feature.txt","content":"written by child\n"}"#,
        )]),
        Step::Text("child wrote".to_string()),
        Step::Text("parent done".to_string()),
    ]));
    let requests = Arc::clone(&provider.requests);
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_workspace_root(temp.path())
            .with_approval_handler(Arc::new(AutoApprove {
                requests: Arc::clone(&approvals),
            })),
    );
    let parent = core
        .open_session(SessionOptions::new(&repo, SessionAccess::ReadWrite))
        .await
        .expect("open parent");
    let events: Vec<AgentEvent> = parent
        .run("delegate a write task")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));

    assert_eq!(
        std::fs::read_to_string(worktree.join("feature.txt")).expect("worktree feature"),
        "written by child\n"
    );
    assert!(!repo.join("feature.txt").exists());

    let requests = requests.lock().expect("requests");
    assert_eq!(requests.len(), 4);
    let result = tool_message(&requests[3], "sub_call");
    let payload: Value = serde_json::from_str(&result.content).expect("subagent JSON result");
    assert_eq!(payload["output"], "child wrote");
    assert_eq!(payload["access"], "write");
    assert_eq!(payload["workspace"], worktree.to_string_lossy().as_ref());
    assert!(payload.get("events").is_none());
    assert!(payload["stats"]["tool_calls"].as_u64().unwrap_or(0) >= 1);

    let approvals = approvals.lock().expect("approvals");
    let names: Vec<&str> = approvals
        .iter()
        .map(|request| request.tool_name.as_str())
        .collect();
    assert_eq!(names, vec!["subagent", "write_file"]);
    let spawn_approval = approvals
        .iter()
        .find(|request| request.tool_name == "subagent")
        .expect("subagent approval");
    assert_eq!(spawn_approval.root_session_id, None);
    let write_approval = approvals
        .iter()
        .find(|request| request.tool_name == "write_file")
        .expect("write approval");
    assert_eq!(
        write_approval.session_id.to_string(),
        payload["session_id"].as_str().expect("child session id")
    );
    assert_eq!(write_approval.root_session_id, Some(parent.id()));
    parent.close();
}

#[tokio::test]
async fn model_subagent_tool_rejects_overlapping_write_workspace_without_spawning() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (repo, _worktree) = init_repo_with_worktree(temp.path());
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "sub_call",
            "subagent",
            json!({
                "prompt": "write in the parent repo",
                "access": "write",
                "workspace": repo.to_string_lossy(),
            })
            .to_string(),
        )]),
        Step::Text("parent saw error".to_string()),
    ]));
    let requests = Arc::clone(&provider.requests);
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(Arc::new(AutoApprove {
                requests: Arc::clone(&approvals),
            })),
    );
    let parent = core
        .open_session(SessionOptions::new(&repo, SessionAccess::ReadWrite))
        .await
        .expect("open parent");
    let _: Vec<AgentEvent> = parent
        .run("try an overlapping write subagent")
        .await
        .expect("run")
        .collect()
        .await;
    let requests = requests.lock().expect("requests");
    assert_eq!(requests.len(), 2, "重叠 workspace 不应启动子代理会话");
    let result = tool_message(&requests[1], "sub_call");
    assert!(result.content.contains("workspace 正被写会话占用"));
    assert!(!result.content.contains("TurnFinished"));
    parent.close();
}

#[tokio::test]
async fn model_subagent_tool_rejects_invalid_arguments_without_spawning() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let provider = Arc::new(ScriptedProvider::new(vec![
        Step::Tool(vec![
            ToolCall::new(
                "missing_workspace",
                "subagent",
                r#"{"prompt":"write","access":"write"}"#,
            ),
            ToolCall::new(
                "bad_access",
                "subagent",
                r#"{"prompt":"read","access":"admin"}"#,
            ),
        ]),
        Step::Text("parent done".to_string()),
    ]));
    let requests = Arc::clone(&provider.requests);
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(Arc::new(AutoApprove {
                requests: Arc::clone(&approvals),
            })),
    );
    let parent = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open parent");
    let _: Vec<AgentEvent> = parent
        .run("try invalid subagent arguments")
        .await
        .expect("run")
        .collect()
        .await;
    let requests = requests.lock().expect("requests");
    assert_eq!(requests.len(), 2, "无效参数不应启动子代理会话");
    assert!(tool_message(&requests[1], "missing_workspace")
        .content
        .contains("write 子代理必须提供独立 workspace/worktree"));
    assert!(tool_message(&requests[1], "bad_access")
        .content
        .contains("access 必须是 read 或 write"));
    parent.close();
}
