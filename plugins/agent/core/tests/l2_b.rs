#[path = "support/mod.rs"]
mod support;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_core::{
    AgentEvent, ApprovalHandler, CommandOutcome, ContextPolicy, Core, CoreConfig, SessionAccess,
    SessionCommand, SessionOptions, SubagentSpec, ToolCall,
};
use futures::StreamExt;
use support::{
    platform_script, run_scene, skill_root, Action, AutoApprove, FakeProvider, Scene, Step,
};

#[tokio::test]
async fn l2_b_ask_matt() {
    run_scene(
        Scene::hidden(
            "l2_b_ask_matt",
            "ask-matt",
            "operator asks which skills to use",
            "route selected",
        )
        .fixture(
            "docs/skills.md",
            "code-review and wayfinder are available\n",
        )
        .action(Action::read("docs/skills.md"))
        .action(Action::skill("code-review"))
        .action(Action::skill("wayfinder"))
        .expect_approval("read_file")
        .expect_approval("Skill")
        .plain_explicit(),
    )
    .await;
}

#[tokio::test]
async fn l2_b_code_review() {
    run_scene(
        Scene::visible(
            "l2_b_code_review",
            "code-review",
            "operator asks review since fixed point",
            "review complete",
        )
        .fixture("README.md", "base\n")
        .with_git()
        .action(Action::exec(vec![
            "git".into(),
            "log".into(),
            "--oneline".into(),
            "-1".into(),
        ]))
        .action(Action::write("review.md", "Standards: ok\nSpec: ok\n"))
        .expect_file("review.md", "Spec: ok")
        .expect_approval("Skill")
        .expect_approval("exec"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_grill_with_docs() {
    run_scene(
        Scene::hidden(
            "l2_b_grill_with_docs",
            "grill-with-docs",
            "operator grills plan with glossary",
            "plan sharpened",
        )
        .fixture("GLOSSARY.md", "# Glossary\n")
        .action(Action::skill("grilling"))
        .action(Action::skill("domain-modeling"))
        .action(Action::write(
            "GLOSSARY.md",
            "# Glossary\nPlan: confirmed scope\n",
        ))
        .expect_file("GLOSSARY.md", "confirmed scope")
        .expect_approval("Skill"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_implement_spec() {
    run_scene(
        Scene::hidden(
            "l2_b_implement_spec",
            "implement-spec",
            "operator gives local tracker spec",
            "spec implemented",
        )
        .fixture("README.md", "base\n")
        .fixture(".scratch/tickets/001.md", "# Ticket 1\n")
        .with_git()
        .action(Action::skill("tdd"))
        .action(Action::skill("code-review"))
        .action(Action::write("src.txt", "implemented\n"))
        .action(Action::exec(vec!["git".into(), "add".into(), "-A".into()]))
        .action(Action::exec(vec![
            "git".into(),
            "commit".into(),
            "-q".into(),
            "-m".into(),
            "impl".into(),
        ]))
        .action(Action::write(
            ".scratch/tickets/001.md",
            "# Ticket 1\nstatus: done\n",
        ))
        .expect_file("src.txt", "implemented")
        .expect_file(".scratch/tickets/001.md", "status: done")
        .expect_approval("Skill")
        .expect_approval("exec")
        .expect_git_commit(),
    )
    .await;
}

#[tokio::test]
async fn l2_b_implement() {
    run_scene(
        Scene::hidden(
            "l2_b_implement",
            "implement",
            "operator gives local ticket",
            "ticket implemented",
        )
        .fixture("README.md", "base\n")
        .with_git()
        .action(Action::skill("tdd"))
        .action(Action::skill("code-review"))
        .action(Action::write("code.txt", "fixed\n"))
        .action(Action::exec(vec!["git".into(), "add".into(), "-A".into()]))
        .action(Action::exec(vec![
            "git".into(),
            "commit".into(),
            "-q".into(),
            "-m".into(),
            "implement".into(),
        ]))
        .expect_file("code.txt", "fixed")
        .expect_approval("Skill")
        .expect_approval("exec")
        .expect_git_commit(),
    )
    .await;
}

#[tokio::test]
async fn l2_b_improve_codebase_architecture() {
    let (script_path, script_content, script) = platform_script(
        "browser-stub",
        ("browser.cmd", "@echo off\r\necho opened report\r\n"),
        ("browser.sh", "#!/bin/sh\necho opened report\n"),
        "",
        "opened report",
    );
    run_scene(
        Scene::hidden(
            "l2_b_improve_codebase_architecture",
            "improve-codebase-architecture",
            "operator asks for architecture report in managed temp",
            "report written",
        )
        .fixture("src/main.rs", "fn main() {}\n")
        .fixture(script_path, script_content)
        .action(Action::skill("codebase-design"))
        .action(Action::write(
            ".tmp/report.html",
            "<html><body>seam report</body></html>\n",
        ))
        .action(Action::write(
            "architecture.md",
            "# Architecture\nDeep module seam\n",
        ))
        .with_script(script)
        .with_equivalence("真实浏览器属 L4；使用受管 temp HTML 与本地浏览器替身脚本")
        .expect_file(".tmp/report.html", "seam report")
        .expect_file("architecture.md", "Deep module")
        .expect_approval("Skill")
        .expect_approval("script:browser-stub"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_retro() {
    run_scene(
        Scene::hidden(
            "l2_b_retro",
            "retro",
            "operator asks retro from local session log",
            "retro written",
        )
        .fixture(
            "sessions/session-1.jsonl",
            "{\"version\":1,\"type\":\"message\",\"content\":\"done\"}\n",
        )
        .action(Action::read("sessions/session-1.jsonl"))
        .action(Action::skill("writing-for-agents"))
        .action(Action::write("retro.md", "# Retro\nWhat went well\n"))
        .expect_file("retro.md", "What went well")
        .expect_approval("read_file")
        .expect_approval("Skill"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_triage() {
    run_scene(
        Scene::hidden(
            "l2_b_triage",
            "triage",
            "operator triages local ticket",
            "ticket triaged",
        )
        .fixture(".scratch/tickets/001.md", "# Ticket 1\nstatus: open\n")
        .action(Action::read(".scratch/tickets/001.md"))
        .action(Action::write(
            ".scratch/tickets/001.md",
            "# Ticket 1\nstatus: closed\ncomment: accepted\n",
        ))
        .expect_file(".scratch/tickets/001.md", "status: closed")
        .expect_approval("read_file")
        .expect_approval("write_file"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_wayfinder() {
    run_scene(
        Scene::hidden(
            "l2_b_wayfinder",
            "wayfinder",
            "operator maps local effort",
            "map created",
        )
        .fixture(".scratch/map/README.md", "local map\n")
        .action(Action::skill("research"))
        .action(Action::write(
            ".scratch/map/issue-1.md",
            "# Map\nchild: local research\n",
        ))
        .expect_file(".scratch/map/issue-1.md", "local research")
        .expect_approval("Skill"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_ea() {
    run_scene(
        Scene::hidden(
            "l2_b_ea",
            "ea",
            "operator asks for background research",
            "wiki updated",
        )
        .fixture("wiki/index.md", "# Wiki\n")
        .action(Action::skill("research"))
        .action(Action::write(
            "wiki/topic.md",
            "# Topic\nlocal research result\n",
        ))
        .expect_file("wiki/topic.md", "local research result")
        .expect_approval("Skill"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_loop_me() {
    run_scene(
        Scene::hidden(
            "l2_b_loop_me",
            "loop-me",
            "operator designs workflow",
            "notes written",
        )
        .action(Action::skill("grilling"))
        .action(Action::write("NOTES.md", "# Notes\nworkflow: triage\n"))
        .follow_up(
            "operator confirms workflow loop",
            vec![Action::write(
                "NOTES.md",
                "# Notes\nworkflow: triage and review\n",
            )],
            "loop recorded",
        )
        .expect_file("NOTES.md", "review")
        .expect_approval("Skill"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_grill_me() {
    run_scene(
        Scene::hidden(
            "l2_b_grill_me",
            "grill-me",
            "operator starts grill interview",
            "interview recorded",
        )
        .action(Action::skill("grilling"))
        .action(Action::write(
            "interview.md",
            "Q1: goal?\nA1: local harness\n",
        ))
        .expect_file("interview.md", "local harness")
        .expect_approval("Skill"),
    )
    .await;
}

#[tokio::test]
async fn l2_b_grilling() {
    run_scene(
        Scene::visible(
            "l2_b_grilling",
            "grilling",
            "operator answers grilling questions",
            "grill complete",
        )
        .fixture("plan.md", "# Plan\n")
        .action(Action::read("plan.md"))
        .action(Action::write("grill.md", "Q1: scope?\nA1: local only\n"))
        .follow_up(
            "operator confirms no external service",
            vec![Action::edit(
                "grill.md",
                "A1: local only",
                "A1: local only\nA2: no external",
            )],
            "grill finished",
        )
        .expect_file("grill.md", "no external")
        .expect_approval("Skill")
        .expect_approval("read_file"),
    )
    .await;
}

fn create_dir(path: &Path) {
    std::fs::create_dir_all(path).expect("create dir");
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git should run");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn init_repo_with_worktree(root: &Path) -> (PathBuf, PathBuf) {
    let repo = root.join("repo");
    create_dir(&repo);
    run_git(&repo, &["init", "-q"]);
    run_git(&repo, &["config", "user.name", "Agent Core Test"]);
    run_git(
        &repo,
        &["config", "user.email", "agent-core@example.invalid"],
    );
    run_git(&repo, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.join("README.md"), "fixture\n").expect("write fixture");
    run_git(&repo, &["add", "."]);
    run_git(&repo, &["commit", "-q", "-m", "fixture"]);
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

fn approval_handler(
    requests: &Arc<Mutex<Vec<agent_core::ApprovalRequest>>>,
) -> Arc<dyn ApprovalHandler> {
    Arc::new(AutoApprove {
        requests: Arc::clone(requests),
    })
}

#[tokio::test]
async fn l2_b_code_review_subagents() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (repo, _worktree) = init_repo_with_worktree(temp.path());
    let provider = Arc::new(FakeProvider::new(vec![
        Step::Tool(vec![ToolCall::new(
            "skill_1",
            "Skill",
            r#"{"name":"code-review"}"#,
        )]),
        Step::Text("skill loaded".to_string()),
    ]));
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_skill_root(skill_root())
            .with_approval_handler(approval_handler(&approvals)),
    );
    let parent = core
        .open_session(SessionOptions::new(&repo, SessionAccess::ReadOnly))
        .await
        .expect("parent");
    let events: Vec<AgentEvent> = parent
        .run("load code-review")
        .await
        .expect("parent turn")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    assert!(provider.requests.lock().expect("requests").len() >= 2);
    provider.push_step(Step::Text("standards subagent".to_string()));
    provider.push_step(Step::Text("spec subagent".to_string()));
    let first = parent
        .spawn_subagent(SubagentSpec::read("standards review"))
        .await
        .expect("standards subagent");
    let second = parent
        .spawn_subagent(SubagentSpec::read("spec review"))
        .await
        .expect("spec subagent");
    let (first, second) = tokio::time::timeout(Duration::from_secs(3), async {
        tokio::join!(first.wait(), second.wait())
    })
    .await
    .expect("parallel review timeout");
    let mut outputs = vec![
        first.expect("standards result").output,
        second.expect("spec result").output,
    ];
    outputs.sort();
    assert_eq!(outputs, vec!["spec subagent", "standards subagent"]);
    parent.close();
}

#[tokio::test]
async fn l2_b_implement_spec_worktree() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (repo, worktree) = init_repo_with_worktree(temp.path());
    let provider = Arc::new(FakeProvider::new(Vec::new()));
    provider.push_step(Step::Tool(vec![ToolCall::new(
        "write_1",
        "write_file",
        r#"{"path":"feature.txt","content":"implemented\n"}"#,
    )]));
    provider.push_step(Step::Text("worktree implemented".to_string()));
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(approval_handler(&approvals)),
    );
    let parent = core
        .open_session(SessionOptions::new(&repo, SessionAccess::ReadOnly))
        .await
        .expect("parent");
    let handle = parent
        .spawn_subagent(SubagentSpec::write("implement spec", &worktree))
        .await
        .expect("write subagent");
    let result = tokio::time::timeout(Duration::from_secs(3), handle.wait())
        .await
        .expect("write subagent timeout")
        .expect("write subagent result");
    assert_eq!(result.workspace, worktree);
    assert_eq!(
        std::fs::read_to_string(worktree.join("feature.txt")).expect("feature file"),
        "implemented\n"
    );
    assert!(!repo.join("feature.txt").exists());
    assert!(!result.events.is_empty());
    parent.close();
}

#[tokio::test]
async fn l2_b_retro_reads_current_jsonl_log() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let provider = Arc::new(FakeProvider::new(vec![Step::Text(
        "warmup answer".to_string(),
    )]));
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(workspace.join(".agent-core"))
            .with_skill_root(skill_root())
            .with_approval_handler(approval_handler(&approvals)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadWrite))
        .await
        .expect("session");
    let session_id = session.id();
    let _: Vec<AgentEvent> = session
        .run("operator warmup")
        .await
        .expect("warmup")
        .collect()
        .await;
    let transcript = workspace
        .join(".agent-core")
        .join("sessions")
        .join(session_id.to_string())
        .join("transcript.jsonl");
    assert!(std::fs::read_to_string(&transcript)
        .expect("transcript")
        .contains("operator warmup"));
    provider.push_step(Step::Tool(vec![
        ToolCall::new(
            "read_log",
            "read_file",
            serde_json::json!({
                "path": format!(".agent-core/sessions/{session_id}/transcript.jsonl")
            })
            .to_string(),
        ),
        ToolCall::new(
            "write_retro",
            "write_file",
            r##"{"path":"retro.md","content":"# Retro\nread current session log\n"}"##,
        ),
    ]));
    provider.push_step(Step::Text("retro written".to_string()));
    let events: Vec<AgentEvent> = session
        .run("/retro read current session log")
        .await
        .expect("retro turn")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    assert!(std::fs::read_to_string(workspace.join("retro.md"))
        .expect("retro output")
        .contains("read current session log"));
    let approval_names: Vec<String> = approvals
        .lock()
        .expect("approvals")
        .iter()
        .map(|request| request.tool_name.clone())
        .collect();
    assert!(approval_names.iter().any(|name| name == "read_file"));
    assert!(approval_names.iter().any(|name| name == "write_file"));
    session.close();
}

#[tokio::test]
async fn l2_b_workflow_compaction() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let provider = Arc::new(FakeProvider::new(vec![
        Step::Text("assistant-one".to_string()),
        Step::Text("SUMMARY_OF_WORKFLOW".to_string()),
        Step::Text("assistant-two".to_string()),
    ]));
    let policy = ContextPolicy::new(1_000)
        .with_compaction_threshold(10)
        .with_keep_recent_messages(1)
        .with_keep_recent_tokens(0);
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider.clone())
            .with_data_dir(temp.path().join("data"))
            .with_skill_root(skill_root())
            .with_context_policy(policy)
            .with_approval_handler(approval_handler(&approvals)),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("session");
    let _: Vec<AgentEvent> = session
        .run("/implement add local feature")
        .await
        .expect("first turn")
        .collect()
        .await;
    let events: Vec<AgentEvent> = session
        .run("/loop-me design workflow")
        .await
        .expect("second turn")
        .collect()
        .await;
    assert!(!events
        .iter()
        .any(|event| matches!(event, AgentEvent::Error { .. })));
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Compaction { summary, .. } if summary == "SUMMARY_OF_WORKFLOW"
    )));
    session.close();
}

#[tokio::test]
async fn l2_b_ask_matt_commands() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    create_dir(&workspace);
    let provider = Arc::new(FakeProvider::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_skill_root(skill_root()),
    );
    let session = core
        .open_session(SessionOptions::new(&workspace, SessionAccess::ReadOnly))
        .await
        .expect("session");
    assert_eq!(
        session.resolve_command("/clear").expect("clear"),
        Some(SessionCommand::Clear)
    );
    assert_eq!(
        session.resolve_command("/compact").expect("compact"),
        Some(SessionCommand::Compact)
    );
    assert!(matches!(
        session.resolve_command("/ask-matt").expect("ask-matt"),
        Some(SessionCommand::Skill(_))
    ));
    assert!(matches!(
        session
            .execute_command("/clear")
            .await
            .expect("execute clear"),
        Some(CommandOutcome::ContextCleared)
    ));
    assert!(matches!(
        session
            .execute_command("/compact")
            .await
            .expect("execute compact"),
        Some(CommandOutcome::ContextCompacted(_))
    ));
    session.close();
}
