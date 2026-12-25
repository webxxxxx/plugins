use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agent_core::{
    AgentEvent, ApprovalDecision, ApprovalHandler, ApprovalRequest, CommandOutcome, ContextPolicy,
    Core, CoreConfig, CoreError, DirectorySkillSource, ExplicitInvocation, FinishReason,
    JsonlSessionStore, Message, ModelError, ModelEvent, ModelProvider, ModelRequest, ModelStream,
    Role, SessionAccess, SessionCommand, SessionOptions, SessionStore, SkillCatalog, SkillError,
    SkillSource, ToolCall, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use sha2::{Digest, Sha256};

const SUMMARY_REQUEST_PREFIX: &str = "[[agent-core:summarize]]";

fn skill_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("skills/matt-pocock-skills")
}

fn create_dir(path: &Path) {
    std::fs::create_dir_all(path).expect("create dir");
}

struct TextProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    reply_text: String,
    summary_text: String,
    normal_usage: Usage,
    summary_usage: Usage,
}

#[async_trait]
impl ModelProvider for TextProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let is_summary = request.messages.iter().any(|message| {
            message.role == Role::User && message.content.starts_with(SUMMARY_REQUEST_PREFIX)
        });
        let (message, usage) = if is_summary {
            (
                Message::assistant(self.summary_text.clone()),
                self.summary_usage,
            )
        } else {
            (
                Message::assistant(self.reply_text.clone()),
                self.normal_usage,
            )
        };
        let text = message.content.clone();
        self.requests.lock().expect("requests lock").push(request);
        let events = vec![
            ModelEvent::Started,
            ModelEvent::TextDelta(text),
            ModelEvent::Usage(usage),
            ModelEvent::Done {
                finish_reason: FinishReason::Stop,
                message,
                usage: Some(usage),
            },
        ];
        Ok(Box::pin(stream::iter(events)))
    }
}

enum Step {
    Tool(Vec<ToolCall>),
    Text(String),
}

struct SkillToolProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    steps: Mutex<VecDeque<Step>>,
}

#[async_trait]
impl ModelProvider for SkillToolProvider {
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
        self.requests
            .lock()
            .expect("approval requests lock")
            .push(request);
        ApprovalDecision::Approve
    }
}

fn tool_result<'a>(request: &'a ModelRequest, tool_call_id: &str) -> &'a Message {
    request
        .messages
        .iter()
        .find(|message| {
            message.role == Role::Tool && message.tool_call_id.as_deref() == Some(tool_call_id)
        })
        .expect("tool result message")
}

#[test]
fn l1_all_39_pinned_skills_are_discoverable() {
    let root = skill_root();
    let upstream: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("UPSTREAM.json")).expect("UPSTREAM.json"),
    )
    .expect("upstream json");
    assert_eq!(
        upstream["commit"].as_str(),
        Some("349eb107553f051004ac8fb48323ba4e0e804193")
    );

    let catalog = SkillCatalog::load_from_dir(&root).expect("load 39 skills");
    assert_eq!(catalog.len(), 39);
    assert_eq!(catalog.list().len(), 39);

    let mut names: Vec<String> = catalog.list().into_iter().map(|skill| skill.name).collect();
    names.sort();
    assert_eq!(
        names,
        vec![
            "ask-matt",
            "claude-handoff",
            "code-review",
            "codebase-design",
            "diagnosing-bugs",
            "domain-modeling",
            "ea",
            "git-guardrails-claude-code",
            "grill-me",
            "grill-with-docs",
            "grilling",
            "handoff",
            "implement",
            "implement-spec",
            "improve-codebase-architecture",
            "loop-me",
            "migrate-to-shoehorn",
            "perfect-docs",
            "pr",
            "prototype",
            "research",
            "retro",
            "scaffold-exercises",
            "setup-matt-pocock-skills",
            "setup-ts-deep-modules",
            "software-factory",
            "tdd",
            "teach",
            "to-questionnaire",
            "to-spec",
            "to-tickets",
            "triage",
            "wait-what",
            "wayfinder",
            "wizard",
            "writing-beats",
            "writing-for-agents",
            "writing-fragments",
            "writing-shape",
        ]
    );

    let mut visible: Vec<String> = catalog
        .model_visible()
        .into_iter()
        .map(|skill| skill.name)
        .collect();
    visible.sort();
    assert_eq!(
        visible,
        vec![
            "code-review",
            "codebase-design",
            "diagnosing-bugs",
            "domain-modeling",
            "git-guardrails-claude-code",
            "grilling",
            "migrate-to-shoehorn",
            "perfect-docs",
            "pr",
            "prototype",
            "research",
            "scaffold-exercises",
            "tdd",
            "wizard",
            "writing-for-agents",
        ]
    );

    let hints: BTreeMap<String, String> = catalog
        .list()
        .into_iter()
        .filter_map(|skill| skill.argument_hint.map(|hint| (skill.name, hint)))
        .collect();
    assert_eq!(hints.len(), 4);
    assert_eq!(
        hints.get("claude-handoff").map(String::as_str),
        Some("What will the next session be used for?")
    );
    assert_eq!(
        hints.get("loop-me").map(String::as_str),
        Some("A workflow to design, or nothing to go find one")
    );
    assert_eq!(
        hints.get("handoff").map(String::as_str),
        Some("What will the next session be used for?")
    );
    assert_eq!(
        hints.get("teach").map(String::as_str),
        Some("What would you like to learn about?")
    );

    for summary in catalog.list() {
        let skill = catalog.skill(&summary.name).expect("skill by name");
        assert!(
            !skill.description.trim().is_empty(),
            "{} 描述为空",
            skill.name
        );
        assert!(!skill.body.trim().is_empty(), "{} 正文为空", skill.name);
        assert!(
            skill.content.starts_with("---"),
            "{} 缺少 frontmatter",
            skill.name
        );
        assert_eq!(
            summary.disable_model_invocation,
            skill.disable_model_invocation
        );
    }

    let manifest = std::fs::read_to_string(root.join("MANIFEST.sha256")).expect("manifest");
    let mut checked = 0;
    for line in manifest.lines().filter(|line| !line.trim().is_empty()) {
        let (expected, relative) = line.split_once("  ").expect("manifest entry");
        let bytes = std::fs::read(root.join(relative)).expect("manifest file");
        let actual = format!("{:x}", Sha256::digest(&bytes));
        assert_eq!(actual, expected, "{} 与固定上游内容不一致", relative);
        checked += 1;
    }
    assert_eq!(checked, 39);

    let source = DirectorySkillSource::new(&root);
    assert_eq!(source.load().expect("directory source").len(), 39);
    assert_eq!(
        SkillSource::load(&catalog).expect("catalog source").len(),
        39
    );
}

#[test]
fn l1_resource_reading_and_frontmatter_tolerance() {
    let root = skill_root();
    let catalog = SkillCatalog::load_from_dir(&root).expect("load skills");
    assert!(catalog
        .read_resource_text("code-review", "agents/openai.yaml")
        .expect("openai yaml")
        .contains("display_name"));
    assert!(catalog
        .read_resource_text("software-factory", "EXAMPLE-TASKS.md")
        .expect("resource in skill without openai.yaml")
        .contains("# Example tasks"));
    assert!(!catalog
        .read_resource_text("tdd", "mocking.md")
        .expect("tdd resource")
        .is_empty());
    assert!(catalog
        .read_resource_text(
            "git-guardrails-claude-code",
            "scripts/block-dangerous-git.sh"
        )
        .expect("hook script resource")
        .contains("git"));

    assert!(matches!(
        catalog.read_resource("tdd", "../SKILL.md"),
        Err(SkillError::InvalidResource(_))
    ));
    assert!(matches!(
        catalog.read_resource("tdd", "/Windows/win.ini"),
        Err(SkillError::InvalidResource(_))
    ));
    assert!(matches!(
        catalog.read_resource("tdd", "notes.txt"),
        Err(SkillError::Io(_))
    ));

    let temp = tempfile::tempdir().expect("tempdir");
    let custom = temp.path().join("custom-skill");
    create_dir(&custom);
    std::fs::write(
        custom.join("SKILL.md"),
        "---\nname: custom-skill\ndescription: \"custom description\"\ndisable-model-invocation: true\nargument-hint: \"What now?\"\nlicense: MIT\nmetadata:\n  credits: someone\nallowed-tools:\n  - Read\n---\n# Custom\n\nbody\n",
    )
    .expect("write custom skill");
    std::fs::write(custom.join("notes.txt"), "custom resource\n").expect("write resource");
    let custom_catalog = SkillCatalog::load_from_dir(temp.path()).expect("load custom skill");
    assert_eq!(custom_catalog.len(), 1);
    let skill = custom_catalog.skill("custom-skill").expect("custom skill");
    assert_eq!(skill.name, "custom-skill");
    assert_eq!(skill.description, "custom description");
    assert!(skill.disable_model_invocation);
    assert_eq!(skill.argument_hint.as_deref(), Some("What now?"));
    assert!(skill.body.contains("# Custom"));
    assert!(custom_catalog.model_visible().is_empty());
    assert_eq!(
        custom_catalog
            .read_resource_text("custom-skill", "notes.txt")
            .expect("custom resource"),
        "custom resource\n"
    );
}

#[tokio::test]
async fn l1_skill_tool_loads_body_on_demand_and_supports_nested_calls() {
    let root = skill_root();
    let catalog = SkillCatalog::load_from_dir(&root).expect("load skills");
    let code_review_body = catalog
        .skill("code-review")
        .expect("code-review")
        .body
        .clone();
    let tdd_body = catalog.skill("tdd").expect("tdd").body.clone();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let provider = Arc::new(SkillToolProvider {
        requests: Arc::clone(&requests),
        steps: Mutex::new(VecDeque::from([
            Step::Tool(vec![ToolCall::new(
                "skill_1",
                "Skill",
                r#"{"name":"code-review"}"#,
            )]),
            Step::Tool(vec![ToolCall::new("skill_2", "Skill", r#"{"name":"tdd"}"#)]),
            Step::Text("done".to_string()),
        ])),
    });
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_skill_root(&root)
            .with_approval_handler(Arc::new(AutoApprove {
                requests: Arc::clone(&approvals),
            })),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("请按需加载技能")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));

    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 3);
    assert!(requests[0].tools.iter().any(|spec| spec.name == "Skill"));
    let skill_spec = requests[0]
        .tools
        .iter()
        .find(|spec| spec.name == "Skill")
        .expect("Skill tool spec");
    assert!(skill_spec.description.contains("code-review"));
    assert!(skill_spec.description.contains("tdd"));
    assert!(!skill_spec.description.contains("- ask-matt:"));
    assert!(
        skill_spec.description.contains("review since X"),
        "模型技能目录应保留完整触发描述"
    );
    assert!(requests[0]
        .messages
        .iter()
        .all(|message| !message.content.contains(&code_review_body)));
    assert_eq!(
        tool_result(&requests[1], "skill_1").content,
        code_review_body
    );
    assert_eq!(tool_result(&requests[2], "skill_2").content, tdd_body);
    let approvals = approvals.lock().expect("approvals lock");
    assert!(
        approvals.is_empty(),
        "Skill 为只读工具，应自动放行而不是进入审批"
    );
    session.close();
}

#[tokio::test]
async fn l1_skill_tool_rejects_disabled_skills() {
    let root = skill_root();
    let catalog = SkillCatalog::load_from_dir(&root).expect("load skills");
    let hidden_body = catalog.skill("ask-matt").expect("ask-matt").body.clone();
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(SkillToolProvider {
        requests: Arc::clone(&requests),
        steps: Mutex::new(VecDeque::from([
            Step::Tool(vec![ToolCall::new(
                "hidden_1",
                "Skill",
                r#"{"name":"ask-matt"}"#,
            )]),
            Step::Text("done".to_string()),
        ])),
    });
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_skill_root(&root)
            .with_approval_handler(Arc::new(AutoApprove {
                requests: Arc::new(Mutex::new(Vec::new())),
            })),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("加载隐藏技能")
        .await
        .expect("run")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 2);
    let result = tool_result(&requests[1], "hidden_1");
    assert!(result.content.contains("不可由模型调用"));
    assert!(!result.content.contains(&hidden_body));
    session.close();
}

#[tokio::test]
async fn l1_explicit_invocations_parse_skill_commands() {
    let root = skill_root();
    let catalog = SkillCatalog::load_from_dir(&root).expect("load skills");
    let expected = ExplicitInvocation {
        skill_name: "code-review".to_string(),
        arguments: "since HEAD~1".to_string(),
    };
    assert_eq!(
        catalog
            .resolve_explicit("/code-review since HEAD~1")
            .expect("slash command"),
        expected
    );
    assert_eq!(
        catalog
            .resolve_explicit("/skill:code-review since HEAD~1")
            .expect("skill command"),
        expected
    );
    assert_eq!(
        catalog
            .resolve_explicit("/ask-matt")
            .expect("hidden explicit"),
        ExplicitInvocation {
            skill_name: "ask-matt".to_string(),
            arguments: String::new(),
        }
    );
    assert_eq!(
        catalog
            .resolve_explicit("/skill:ask-matt")
            .expect("hidden skill explicit"),
        ExplicitInvocation {
            skill_name: "ask-matt".to_string(),
            arguments: String::new(),
        }
    );
    assert!(matches!(
        catalog.resolve_explicit("/unknown-skill"),
        Err(SkillError::UnknownSkill(name)) if name == "unknown-skill"
    ));
    assert!(matches!(
        catalog.resolve_explicit("code-review"),
        Err(SkillError::InvalidInvocation(_))
    ));
    assert!(matches!(
        catalog.resolve_explicit("/skill:"),
        Err(SkillError::InvalidInvocation(_))
    ));

    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let provider = Arc::new(TextProvider {
        requests: Arc::new(Mutex::new(Vec::new())),
        reply_text: "ok".to_string(),
        summary_text: "summary".to_string(),
        normal_usage: Usage::new(1, 1),
        summary_usage: Usage::new(2, 2),
    });
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_skill_root(&root),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    assert_eq!(
        session
            .resolve_command("/code-review since HEAD~1")
            .expect("resolve"),
        Some(SessionCommand::Skill(expected.clone()))
    );
    assert_eq!(
        session
            .resolve_command("/skill:code-review since HEAD~1")
            .expect("resolve"),
        Some(SessionCommand::Skill(expected.clone()))
    );
    assert_eq!(
        session.resolve_command("/clear").expect("clear"),
        Some(SessionCommand::Clear)
    );
    assert_eq!(
        session.resolve_command("/compact").expect("compact"),
        Some(SessionCommand::Compact)
    );
    assert_eq!(
        session.resolve_command("ordinary prompt").expect("normal"),
        None
    );
    assert!(matches!(
        session.resolve_command("/unknown-skill"),
        Err(CoreError::Skill(SkillError::UnknownSkill(_)))
    ));
    let outcome = session
        .execute_command("/skill:code-review since HEAD~1")
        .await
        .expect("execute skill command")
        .expect("command outcome");
    assert!(matches!(outcome, CommandOutcome::Skill(invocation) if invocation == expected));
    session.close();
}

#[tokio::test]
async fn l1_clear_context_clears_next_request_and_survives_resume() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(TextProvider {
        requests: Arc::clone(&requests),
        reply_text: "assistant-reply".to_string(),
        summary_text: "summary".to_string(),
        normal_usage: Usage::new(2, 3),
        summary_usage: Usage::new(5, 5),
    });
    let core = Core::new(CoreConfig::new(provider).with_data_dir(temp.path().join("data")));
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let session_id = session.id();
    for prompt in ["first-question", "second-question"] {
        let _: Vec<AgentEvent> = session.run(prompt).await.expect("run").collect().await;
    }
    let outcome = session
        .execute_command("/clear")
        .await
        .expect("clear")
        .expect("clear outcome");
    assert!(matches!(outcome, CommandOutcome::ContextCleared));
    session.close();
    let session = core
        .resume_session(session_id)
        .await
        .expect("resume cleared session");
    let _: Vec<AgentEvent> = session
        .run("third-question")
        .await
        .expect("run after clear")
        .collect()
        .await;
    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 3);
    let last = requests.last().expect("last request");
    assert!(last
        .messages
        .iter()
        .any(|message| message.role == Role::User && message.content == "third-question"));
    assert!(last.messages.iter().all(|message| {
        !message.content.contains("first-question")
            && !message.content.contains("second-question")
            && !(message.role == Role::Assistant && message.content == "assistant-reply")
    }));
    session.close();
}

#[tokio::test]
async fn l1_compact_context_compacts_on_demand() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(TextProvider {
        requests: Arc::clone(&requests),
        reply_text: "assistant-reply".to_string(),
        summary_text: "MANUAL_SUMMARY".to_string(),
        normal_usage: Usage::new(2, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(90_000)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    for prompt in [
        format!("turn-1 {}", "A".repeat(1_000)),
        format!("turn-2 {}", "A".repeat(1_000)),
        format!("turn-3 {}", "A".repeat(1_000)),
    ] {
        let _: Vec<AgentEvent> = session.run(prompt).await.expect("run").collect().await;
    }
    assert_eq!(session.usage(), Usage::new(6, 9));
    let outcome = session
        .execute_command("/compact")
        .await
        .expect("compact")
        .expect("compact outcome");
    let events = match outcome {
        CommandOutcome::ContextCompacted(events) => events,
        other => panic!("unexpected outcome: {other:?}"),
    };
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Compaction {
            summarized_messages: 5,
            summary,
            ..
        } if summary == "MANUAL_SUMMARY"
    )));
    assert_eq!(session.usage(), Usage::new(16, 14));
    let _: Vec<AgentEvent> = session
        .run("turn-4")
        .await
        .expect("run after compact")
        .collect()
        .await;
    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 5);
    let last = requests.last().expect("last request");
    assert!(last.messages.iter().any(|message| {
        message.role == Role::System && message.content.contains("MANUAL_SUMMARY")
    }));
    let retained_label = last
        .messages
        .iter()
        .position(|message| {
            message.role == Role::System
                && message.content.starts_with("[压缩前用户消息原文]")
        })
        .expect("retained user label");
    let retained_end = retained_label
        + 1
        + last.messages[retained_label + 1..]
            .iter()
            .take_while(|message| message.role == Role::User)
            .count();
    assert!(last.messages[retained_label + 1..retained_end]
        .iter()
        .any(|message| message.role == Role::User && message.content.contains("turn-1")));
    for (index, message) in last.messages.iter().enumerate() {
        if index == retained_label
            || (index > retained_label && index < retained_end)
            || message.content.starts_with("[压缩后活跃状态]")
        {
            continue;
        }
        assert!(!message.content.contains("turn-1"));
        assert!(!message.content.contains("turn-2"));
        assert!(!message.content.contains("turn-3"));
    }
    session.close();
}

#[tokio::test]
async fn l1_run_dispatches_clear_command_without_model_call() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(TextProvider {
        requests: Arc::clone(&requests),
        reply_text: "assistant-reply".to_string(),
        summary_text: "summary".to_string(),
        normal_usage: Usage::new(2, 3),
        summary_usage: Usage::new(5, 5),
    });
    let core = Core::new(CoreConfig::new(provider).with_data_dir(temp.path().join("data")));
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run("first-question")
        .await
        .expect("first run")
        .collect()
        .await;
    let events: Vec<AgentEvent> = session
        .run("/clear")
        .await
        .expect("clear run")
        .collect()
        .await;
    assert!(events.is_empty(), "/clear 不应产生模型回合事件");
    assert_eq!(requests.lock().expect("requests").len(), 1);
    let _: Vec<AgentEvent> = session
        .run("second-question")
        .await
        .expect("second run")
        .collect()
        .await;
    let requests = requests.lock().expect("requests");
    assert_eq!(requests.len(), 2);
    let last = requests.last().expect("last request");
    assert!(last.messages.iter().all(|message| {
        !message.content.contains("first-question") && !message.content.contains("/clear")
    }));
    session.close();
}

#[tokio::test]
async fn l1_run_dispatches_compact_command_and_returns_events() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(TextProvider {
        requests: Arc::clone(&requests),
        reply_text: "assistant-reply".to_string(),
        summary_text: "MANUAL_SUMMARY".to_string(),
        normal_usage: Usage::new(2, 3),
        summary_usage: Usage::new(10, 5),
    });
    let policy = ContextPolicy::new(100_000)
        .with_compaction_threshold(90_000)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0)
        .with_min_reclaim_tokens(0);
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_context_policy(policy),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    for prompt in [
        format!("turn-1 {}", "A".repeat(1_000)),
        format!("turn-2 {}", "A".repeat(1_000)),
        format!("turn-3 {}", "A".repeat(1_000)),
    ] {
        let _: Vec<AgentEvent> = session.run(prompt).await.expect("run").collect().await;
    }
    let events: Vec<AgentEvent> = session
        .run("/compact")
        .await
        .expect("compact run")
        .collect()
        .await;
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Compaction {
            summarized_messages: 5,
            summary,
            ..
        } if summary == "MANUAL_SUMMARY"
    )));
    assert_eq!(requests.lock().expect("requests").len(), 4);
    assert_eq!(session.usage(), Usage::new(16, 14));
    let _: Vec<AgentEvent> = session
        .run("turn-4")
        .await
        .expect("run after compact")
        .collect()
        .await;
    let requests = requests.lock().expect("requests");
    assert_eq!(requests.len(), 5);
    let last = requests.last().expect("last request");
    assert!(last.messages.iter().any(|message| {
        message.role == Role::System && message.content.contains("MANUAL_SUMMARY")
    }));
    assert!(last
        .messages
        .iter()
        .all(|message| !message.content.contains("/compact")));
    session.close();
}

#[tokio::test]
async fn l1_run_explicit_commands_inject_skill_body() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(TextProvider {
        requests: Arc::clone(&requests),
        reply_text: "ok".to_string(),
        summary_text: "summary".to_string(),
        normal_usage: Usage::new(1, 1),
        summary_usage: Usage::new(2, 2),
    });
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_skill_root(skill_root()),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let _: Vec<AgentEvent> = session
        .run("/code-review since HEAD~1")
        .await
        .expect("plain command")
        .collect()
        .await;
    let _: Vec<AgentEvent> = session
        .run("/skill:tdd")
        .await
        .expect("skill command")
        .collect()
        .await;
    let catalog = SkillCatalog::load_from_dir(skill_root()).expect("load skills");
    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 2);
    let code_review_body = catalog
        .skill("code-review")
        .expect("code-review")
        .body
        .clone();
    assert!(requests[0].messages.iter().any(|message| {
        message.role == Role::System && message.content.contains(&code_review_body)
    }));
    assert!(requests[0].messages.iter().any(
        |message| message.role == Role::User && message.content == "/code-review since HEAD~1"
    ));
    assert!(requests[0].messages.iter().all(|message| {
        !(message.role == Role::User && message.content.contains(&code_review_body))
    }));
    let tdd_body = catalog.skill("tdd").expect("tdd").body.clone();
    assert!(requests[1]
        .messages
        .iter()
        .any(|message| message.role == Role::System && message.content.contains(&tdd_body)));
    assert!(requests[1]
        .messages
        .iter()
        .any(|message| message.role == Role::User && message.content == "/skill:tdd"));
    drop(requests);

    let store = JsonlSessionStore::new(temp.path().join("data"));
    let loaded = store
        .load_session(session.id())
        .await
        .expect("load session")
        .expect("stored session");
    assert_eq!(
        loaded
            .messages
            .iter()
            .filter(|message| message.role == Role::User)
            .map(|message| message.content.as_str())
            .collect::<Vec<_>>(),
        vec!["/code-review since HEAD~1", "/skill:tdd"]
    );
    assert!(loaded.messages.iter().any(|message| {
        message.role == Role::System && message.content.contains("code-review")
    }));
    assert!(loaded.messages.iter().all(|message| {
        !(message.role == Role::User && message.content.contains(&code_review_body))
    }));
    session.close();
}

macro_rules! l1_skill_cases {
    ($($test:ident => $skill:literal),* $(,)?) => {
        $(
            #[test]
            fn $test() {
                let catalog = SkillCatalog::load_from_dir(skill_root()).expect("load skills");
                let skill = catalog.skill($skill).expect("pinned skill");
                assert!(!skill.description.trim().is_empty());
                assert!(!skill.body.trim().is_empty());
                assert!(skill.content.starts_with("---"));
            }
        )*
    };
}

l1_skill_cases! {
    l1_skill_ask_matt => "ask-matt",
    l1_skill_code_review => "code-review",
    l1_skill_codebase_design => "codebase-design",
    l1_skill_diagnosing_bugs => "diagnosing-bugs",
    l1_skill_domain_modeling => "domain-modeling",
    l1_skill_grill_with_docs => "grill-with-docs",
    l1_skill_implement => "implement",
    l1_skill_implement_spec => "implement-spec",
    l1_skill_improve_codebase_architecture => "improve-codebase-architecture",
    l1_skill_pr => "pr",
    l1_skill_prototype => "prototype",
    l1_skill_research => "research",
    l1_skill_retro => "retro",
    l1_skill_setup_matt_pocock_skills => "setup-matt-pocock-skills",
    l1_skill_tdd => "tdd",
    l1_skill_to_spec => "to-spec",
    l1_skill_to_tickets => "to-tickets",
    l1_skill_triage => "triage",
    l1_skill_wayfinder => "wayfinder",
    l1_skill_wizard => "wizard",
    l1_skill_claude_handoff => "claude-handoff",
    l1_skill_ea => "ea",
    l1_skill_loop_me => "loop-me",
    l1_skill_perfect_docs => "perfect-docs",
    l1_skill_setup_ts_deep_modules => "setup-ts-deep-modules",
    l1_skill_software_factory => "software-factory",
    l1_skill_writing_beats => "writing-beats",
    l1_skill_writing_fragments => "writing-fragments",
    l1_skill_writing_shape => "writing-shape",
    l1_skill_git_guardrails_claude_code => "git-guardrails-claude-code",
    l1_skill_migrate_to_shoehorn => "migrate-to-shoehorn",
    l1_skill_scaffold_exercises => "scaffold-exercises",
    l1_skill_grill_me => "grill-me",
    l1_skill_grilling => "grilling",
    l1_skill_handoff => "handoff",
    l1_skill_teach => "teach",
    l1_skill_to_questionnaire => "to-questionnaire",
    l1_skill_wait_what => "wait-what",
    l1_skill_writing_for_agents => "writing-for-agents",
}
