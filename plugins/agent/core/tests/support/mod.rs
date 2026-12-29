// 共享测试支撑模块被多个集成测试二进制分别编译，单个二进制不会用到全部 helper。#974/#975
#![allow(dead_code)]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agent_core::{
    AgentEvent, ApprovalDecision, ApprovalHandler, ApprovalRequest, Core, CoreConfig, FinishReason,
    HookSpec, Message, ModelError, ModelEvent, ModelProvider, ModelRequest, ModelStream, Role,
    SessionAccess, SessionOptions, ToolCall, Usage,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::{json, Value};

pub enum Step {
    Tool(Vec<ToolCall>),
    Text(String),
}

pub struct FakeProvider {
    pub requests: Arc<Mutex<Vec<ModelRequest>>>,
    steps: Mutex<VecDeque<Step>>,
}

impl FakeProvider {
    pub fn new(steps: Vec<Step>) -> Self {
        Self {
            requests: Arc::new(Mutex::new(Vec::new())),
            steps: Mutex::new(steps.into()),
        }
    }

    pub fn push_step(&self, step: Step) {
        self.steps.lock().expect("steps lock").push_back(step);
    }
}

#[async_trait]
impl ModelProvider for FakeProvider {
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

pub struct AutoApprove {
    pub requests: Arc<Mutex<Vec<ApprovalRequest>>>,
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

pub enum Action {
    Tool(&'static str, Value),
}

impl Action {
    pub fn write(path: &str, content: &str) -> Self {
        Self::Tool("write_file", json!({"path": path, "content": content}))
    }

    pub fn edit(path: &str, old: &str, new: &str) -> Self {
        Self::Tool("edit_file", json!({"path": path, "old": old, "new": new}))
    }

    pub fn read(path: &str) -> Self {
        Self::Tool("read_file", json!({"path": path}))
    }

    pub fn exec(argv: Vec<String>) -> Self {
        Self::Tool("exec", json!({"argv": argv, "description": "测试命令"}))
    }

    pub fn skill(name: &str) -> Self {
        Self::Tool("Skill", json!({"name": name}))
    }
}

pub struct ScriptRun {
    pub name: &'static str,
    pub argv: Vec<String>,
    pub input: String,
    pub expect_output: &'static str,
}

impl ScriptRun {
    pub fn new(
        name: &'static str,
        argv: Vec<String>,
        input: &str,
        expect_output: &'static str,
    ) -> Self {
        Self {
            name,
            argv,
            input: input.to_string(),
            expect_output,
        }
    }
}

pub struct Scene {
    pub evidence_id: &'static str,
    pub skill: &'static str,
    pub model_visible: bool,
    pub prompt: String,
    pub follow_up: Option<String>,
    pub fixture: Vec<(&'static str, &'static str)>,
    pub actions: Vec<Action>,
    pub follow_up_actions: Vec<Action>,
    pub final_text: String,
    pub follow_up_final_text: String,
    pub expect_files: Vec<(&'static str, &'static str)>,
    pub expect_approvals: Vec<&'static str>,
    pub git_init: bool,
    pub expect_git_commit: bool,
    pub explicit_prefix: &'static str,
    pub scripts: Vec<ScriptRun>,
    pub equivalence: Option<&'static str>,
}

impl Scene {
    pub fn visible(
        evidence_id: &'static str,
        skill: &'static str,
        prompt: &str,
        final_text: &str,
    ) -> Self {
        Self {
            evidence_id,
            skill,
            model_visible: true,
            prompt: prompt.to_string(),
            follow_up: None,
            fixture: Vec::new(),
            actions: Vec::new(),
            follow_up_actions: Vec::new(),
            final_text: final_text.to_string(),
            follow_up_final_text: String::new(),
            expect_files: Vec::new(),
            expect_approvals: Vec::new(),
            git_init: false,
            expect_git_commit: false,
            explicit_prefix: "/skill:",
            scripts: Vec::new(),
            equivalence: None,
        }
    }

    pub fn hidden(
        evidence_id: &'static str,
        skill: &'static str,
        prompt: &str,
        final_text: &str,
    ) -> Self {
        let mut scene = Self::visible(evidence_id, skill, prompt, final_text);
        scene.model_visible = false;
        scene
    }

    pub fn fixture(mut self, path: &'static str, content: &'static str) -> Self {
        self.fixture.push((path, content));
        self
    }

    pub fn action(mut self, action: Action) -> Self {
        self.actions.push(action);
        self
    }

    pub fn follow_up(mut self, prompt: &str, actions: Vec<Action>, final_text: &str) -> Self {
        self.follow_up = Some(prompt.to_string());
        self.follow_up_actions = actions;
        self.follow_up_final_text = final_text.to_string();
        self
    }

    pub fn expect_file(mut self, path: &'static str, content: &'static str) -> Self {
        self.expect_files.push((path, content));
        self
    }

    pub fn expect_approval(mut self, tool_name: &'static str) -> Self {
        self.expect_approvals.push(tool_name);
        self
    }

    pub fn with_git(mut self) -> Self {
        self.git_init = true;
        self
    }

    pub fn expect_git_commit(mut self) -> Self {
        self.expect_git_commit = true;
        self
    }

    pub fn plain_explicit(mut self) -> Self {
        self.explicit_prefix = "/";
        self
    }

    pub fn with_script(mut self, script: ScriptRun) -> Self {
        self.scripts.push(script);
        self
    }

    pub fn with_equivalence(mut self, equivalence: &'static str) -> Self {
        self.equivalence = Some(equivalence);
        self
    }
}

pub fn skill_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("skills/matt-pocock-skills")
}

pub fn platform_script(
    name: &'static str,
    windows: (&'static str, &'static str),
    unix: (&'static str, &'static str),
    input: &str,
    expect_output: &'static str,
) -> (&'static str, &'static str, ScriptRun) {
    let _ = &unix;
    #[cfg(windows)]
    {
        let (file, content) = windows;
        let argv = vec!["cmd.exe".to_string(), "/C".to_string(), file.to_string()];
        (
            file,
            content,
            ScriptRun::new(name, argv, input, expect_output),
        )
    }
    #[cfg(not(windows))]
    {
        let (file, content) = unix;
        let argv = vec!["sh".to_string(), file.to_string()];
        (
            file,
            content,
            ScriptRun::new(name, argv, input, expect_output),
        )
    }
}

pub fn check_argv(file: &str, token: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        vec![
            "findstr".to_string(),
            format!("/C:{token}"),
            file.to_string(),
        ]
    }
    #[cfg(not(windows))]
    {
        vec![
            "grep".to_string(),
            "-q".to_string(),
            token.to_string(),
            file.to_string(),
        ]
    }
}

fn tool_calls(actions: &[Action], prefix: &str) -> Vec<ToolCall> {
    actions
        .iter()
        .enumerate()
        .map(|(index, action)| match action {
            Action::Tool(name, arguments) => {
                ToolCall::new(format!("{prefix}_{index}"), *name, arguments.to_string())
            }
        })
        .collect()
}

fn run_git(workspace: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(workspace)
        .output()
        .expect("git should run");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn init_git(workspace: &Path) {
    run_git(workspace, &["init", "-q"]);
    run_git(workspace, &["config", "user.name", "Agent Core Test"]);
    run_git(
        workspace,
        &["config", "user.email", "agent-core@example.invalid"],
    );
    run_git(workspace, &["config", "commit.gpgsign", "false"]);
    if !workspace.join("README.md").exists() {
        std::fs::write(workspace.join("README.md"), "fixture\n").expect("write git fixture");
    }
    run_git(workspace, &["add", "."]);
    run_git(workspace, &["commit", "-q", "-m", "fixture"]);
}

pub fn forbidden_argv(argv: &[String]) {
    const FORBIDDEN: &[&str] = &[
        "gh", "curl", "wget", "npm", "npx", "pnpm", "yarn", "bun", "claude", "open", "xdg-open",
        "ssh", "scp",
    ];
    let program = Path::new(argv.first().map(String::as_str).unwrap_or(""))
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    assert!(
        !FORBIDDEN.contains(&program.as_str()),
        "出现隐式外部命令：{argv:?}"
    );
    let joined = argv.join(" ").to_ascii_lowercase();
    for forbidden in FORBIDDEN {
        assert!(
            !joined.split_whitespace().any(|token| token == *forbidden),
            "出现隐式外部命令：{argv:?}"
        );
    }
    if program == "git" {
        let subcommand = argv.get(1).map(String::as_str).unwrap_or("");
        assert!(
            !matches!(
                subcommand,
                "push" | "remote" | "fetch" | "pull" | "clone" | "ls-remote"
            ),
            "出现隐式远端 git 操作：{argv:?}"
        );
    }
}

fn assert_no_forbidden_calls(approvals: &[ApprovalRequest]) {
    for request in approvals {
        if request.tool_name == "exec"
            || request.tool_name.starts_with("script:")
            || request.tool_name.starts_with("hook:")
        {
            let argv: Vec<String> = request.arguments["argv"]
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|value| value.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            forbidden_argv(&argv);
        }
    }
}

fn write_evidence(scene: &Scene, payload: Value) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("l2-evidence");
    std::fs::create_dir_all(&dir).expect("create evidence dir");
    std::fs::write(
        dir.join(format!("{}.json", scene.evidence_id)),
        serde_json::to_string_pretty(&payload).expect("evidence json"),
    )
    .expect("write evidence file");
}

pub async fn run_scene(scene: Scene) {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    for (path, content) in &scene.fixture {
        let full = workspace.join(path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("fixture dir");
        }
        std::fs::write(full, content).expect("fixture file");
    }
    let initial_head = if scene.git_init {
        init_git(&workspace);
        Some(run_git(&workspace, &["rev-parse", "HEAD"]))
    } else {
        None
    };

    let mut steps = Vec::new();
    if scene.model_visible {
        steps.push(Step::Tool(vec![ToolCall::new(
            "skill_call",
            "Skill",
            json!({"name": scene.skill}).to_string(),
        )]));
    }
    if !scene.actions.is_empty() {
        steps.push(Step::Tool(tool_calls(&scene.actions, "call")));
    }
    steps.push(Step::Text(scene.final_text.clone()));
    if scene.follow_up.is_some() {
        if !scene.follow_up_actions.is_empty() {
            steps.push(Step::Tool(tool_calls(&scene.follow_up_actions, "follow")));
        }
        steps.push(Step::Text(scene.follow_up_final_text.clone()));
    }
    let expected_requests = steps.len();
    let provider = Arc::new(FakeProvider::new(steps));
    let requests_handle = Arc::clone(&provider.requests);
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_skill_root(skill_root())
            .with_approval_handler(Arc::new(AutoApprove {
                requests: Arc::clone(&approvals),
            })),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("open scene session");
    let session_id = session.id();

    let first_prompt = if scene.model_visible {
        scene.prompt.clone()
    } else {
        format!("{}{} {}", scene.explicit_prefix, scene.skill, scene.prompt)
    };
    let first_events: Vec<AgentEvent> = session
        .run(first_prompt.clone())
        .await
        .expect("run scene turn")
        .collect()
        .await;
    let mut all_events = first_events;
    if let Some(follow_up) = &scene.follow_up {
        let events: Vec<AgentEvent> = session
            .run(follow_up.clone())
            .await
            .expect("run follow-up turn")
            .collect()
            .await;
        all_events.extend(events);
    }

    let mut script_results = Vec::new();
    for script in &scene.scripts {
        let spec = HookSpec::new(script.name, script.argv.clone()).with_input(script.input.clone());
        let result = session.run_script(spec).await.expect("run scene script");
        assert!(!result.is_error, "{} 脚本执行失败", scene.evidence_id);
        assert!(
            result.output.contains(script.expect_output),
            "{} 脚本输出缺少 {}",
            scene.evidence_id,
            script.expect_output
        );
        script_results.push(json!({
            "name": script.name,
            "is_error": result.is_error,
            "exit_code": result.exit_code,
            "output": result.output,
            "events": format!("{:?}", result.events),
        }));
    }
    assert!(
        !all_events
            .iter()
            .any(|event| matches!(event, AgentEvent::Error { .. })),
        "{} 场景出现 Error 事件",
        scene.evidence_id
    );
    let approvals_snapshot = approvals.lock().expect("approvals lock").clone();
    assert_no_forbidden_calls(&approvals_snapshot);
    let approval_names: Vec<&str> = approvals_snapshot
        .iter()
        .map(|request| request.tool_name.as_str())
        .collect();
    for expected in &scene.expect_approvals {
        assert!(
            approval_names.contains(expected),
            "{} 缺少审批工具 {}",
            scene.evidence_id,
            expected
        );
    }
    for (path, expected) in &scene.expect_files {
        let full = workspace.join(path);
        let content = std::fs::read_to_string(&full)
            .unwrap_or_else(|_| panic!("{} 缺少文件 {}", scene.evidence_id, path));
        assert!(
            content.contains(expected),
            "{} 文件 {} 未包含预期内容",
            scene.evidence_id,
            path
        );
    }
    let final_head = if scene.git_init {
        Some(run_git(&workspace, &["rev-parse", "HEAD"]))
    } else {
        None
    };
    if scene.expect_git_commit {
        assert_ne!(
            final_head.as_deref(),
            initial_head.as_deref(),
            "{} 没有产生新的本地 git commit",
            scene.evidence_id
        );
    }
    let transcript_path = temp
        .path()
        .join("data")
        .join("sessions")
        .join(session_id.to_string())
        .join("transcript-000001.jsonl");
    let transcript = std::fs::read_to_string(&transcript_path)
        .unwrap_or_else(|_| panic!("{} 缺少会话日志", scene.evidence_id));
    assert!(
        transcript.contains("\"version\""),
        "{} JSONL 记录缺版本",
        scene.evidence_id
    );
    for prompt in std::iter::once(&scene.prompt).chain(scene.follow_up.iter()) {
        assert!(
            transcript.contains(prompt),
            "{} JSONL 未记录模拟操作员输入 {}",
            scene.evidence_id,
            prompt
        );
    }
    assert_eq!(
        requests_handle.lock().expect("requests lock").len(),
        expected_requests,
        "{} 出现额外模型调用",
        scene.evidence_id
    );
    let final_texts = std::iter::once(&scene.final_text).chain(
        scene
            .follow_up
            .as_ref()
            .map(|_| &scene.follow_up_final_text),
    );
    for final_text in final_texts {
        let saw_text = all_events.iter().any(|event| {
            matches!(event, AgentEvent::Model(ModelEvent::TextDelta(text)) if text == final_text)
        });
        assert!(saw_text, "{} 缺少最终文本事件", scene.evidence_id);
    }
    let catalog = session.skills().expect("scene skills");
    let skill_body = catalog
        .skill(scene.skill)
        .expect("scene skill body")
        .body
        .clone();
    if scene.model_visible {
        let requests = requests_handle.lock().expect("requests lock");
        let got_body = requests.iter().any(|request| {
            request.messages.iter().any(|message| {
                message.role == Role::Tool
                    && message.tool_call_id.as_deref() == Some("skill_call")
                    && message.content == skill_body
            })
        });
        assert!(
            got_body,
            "{} 未通过 Skill 工具加载技能正文",
            scene.evidence_id
        );
    } else {
        let requests = requests_handle.lock().expect("requests lock");
        let got_body = requests.first().is_some_and(|request| {
            request.messages.iter().any(|message| {
                message.role == Role::System && message.content.contains(&skill_body)
            })
        });
        assert!(got_body, "{} 显式调用未注入隐藏技能正文", scene.evidence_id);
        let user_records_command = requests.first().is_some_and(|request| {
            request
                .messages
                .iter()
                .any(|message| message.role == Role::User && message.content == first_prompt)
        });
        assert!(
            user_records_command,
            "{} 显式调用没有保留原始用户输入",
            scene.evidence_id
        );
        assert!(requests
            .iter()
            .all(|request| request.messages.iter().all(|message| {
                !(message.role == Role::User && message.content.contains(&skill_body))
            })));
    }
    let payload = json!({
        "test_id": scene.evidence_id,
        "skill": scene.skill,
        "platform": std::env::consts::OS,
        "model_visible": scene.model_visible,
        "equivalence": scene.equivalence,
        "requests": requests_handle.lock().expect("requests lock").len(),
        "events": all_events.iter().map(|event| format!("{event:?}")).collect::<Vec<_>>(),
        "approvals": approvals_snapshot.iter().map(|request| json!({
            "tool_name": request.tool_name.clone(),
            "tool_call_id": request.tool_call_id.clone(),
            "arguments": request.arguments.clone(),
            "requires_write": request.requires_write,
            "permission": request.permission,
        })).collect::<Vec<_>>(),
        "fixtures": scene.fixture.iter().map(|(path, content)| json!({
            "path": path,
            "content": content,
        })).collect::<Vec<_>>(),
        "files": scene.expect_files.iter().map(|(path, expected)| {
            let actual = std::fs::read_to_string(workspace.join(path)).unwrap_or_default();
            json!({
                "path": path,
                "expected_contains": expected,
                "actual": actual,
            })
        }).collect::<Vec<_>>(),
        "operator_inputs": [scene.prompt.clone(), scene.follow_up.clone()],
        "expected_approvals": scene.expect_approvals,
        "scripts": script_results,
        "git": {
            "initial_head": initial_head,
            "final_head": final_head,
            "commit_expected": scene.expect_git_commit,
        },
        "transcript": transcript,
    });
    write_evidence(&scene, payload);
    session.close();
}
