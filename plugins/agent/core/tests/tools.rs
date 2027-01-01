use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_core::{
    AgentEvent, ApprovalDecision, ApprovalHandler, ApprovalRequest, CancelToken, Core, CoreConfig,
    CoreError, EditFileTool, ExecTool, FinishReason, GlobTool, GrepTool, JsonlSessionStore, Message,
    ModelError, ModelEvent, ModelProvider, ModelRequest, ModelStream, ReadFileTool, Role,
    SessionAccess, SessionNoteTool, SessionOptions, SessionStore, SpillStore, SubagentTool, Tool,
    ToolCall, ToolContext, ToolError, ToolPermission, ToolRegistry, ToolSpec, Usage, WriteFileTool,
};
use async_trait::async_trait;
use futures::{stream, StreamExt};
use serde_json::{json, Value};

fn test_context(workspace: &Path) -> ToolContext {
    ToolContext {
        workspace: workspace.to_path_buf(),
        cancel: CancelToken::new(),
        subagent_spawner: None,
        event_tx: None,
        read_roots: Vec::new(),
        session_id: None,
        full_access: false,
        read_only: false,
        spill: None,
        spill_preview_head_chars: 4_096,
        spill_preview_tail_chars: 1_024,
        notes_path: None,
        notes_max_chars: 32_768,
    }
}

#[tokio::test]
async fn builtin_file_tools_operate_inside_workspace() {
    let temp = tempfile::tempdir().expect("tempdir");
    let context = test_context(temp.path());

    let written = WriteFileTool
        .execute(
            &context,
            json!({"path": "nested/a.txt", "content": "hello\nworld\nhello"}),
        )
        .await
        .expect("write");
    assert!(written.content.contains("已写入"));
    assert_eq!(
        std::fs::read_to_string(temp.path().join("nested/a.txt")).expect("read file"),
        "hello\nworld\nhello"
    );

    let read = ReadFileTool
        .execute(&context, json!({"path": "nested/a.txt"}))
        .await
        .expect("read");
    let read_body = read.content.split("\n\n[read_file]").next().expect("body");
    assert_eq!(read_body, "hello\nworld\nhello");
    assert!(read.content.contains("total_lines=3"));
    assert!(read.content.contains("has_more=false"));

    let edited = EditFileTool
        .execute(
            &context,
            json!({"path": "nested/a.txt", "old": "hello", "new": "hi", "replace_all": true}),
        )
        .await
        .expect("edit");
    assert!(edited.content.contains("已替换 2 处"));
    assert_eq!(
        std::fs::read_to_string(temp.path().join("nested/a.txt")).expect("read file"),
        "hi\nworld\nhi"
    );

    let grepped = GrepTool
        .execute(&context, json!({"pattern": "wor.d"}))
        .await
        .expect("grep");
    assert!(grepped.content.contains("nested/a.txt:2:world"));

    let globbed = GlobTool
        .execute(&context, json!({"pattern": "**/*.txt"}))
        .await
        .expect("glob");
    assert!(globbed.content.contains("nested/a.txt"));

    for directory in [".git", "target", "node_modules", ".worktrees", "__pycache__"] {
        let hidden = temp.path().join(directory);
        std::fs::create_dir_all(&hidden).expect("hidden dir");
        std::fs::write(hidden.join("found.txt"), "needle\n").expect("hidden file");
    }
    let grepped_hidden = GrepTool
        .execute(&context, json!({"pattern": "needle"}))
        .await
        .expect("grep hidden");
    assert!(
        !grepped_hidden.content.contains("found.txt"),
        "grep 应跳过构建/依赖/版本控制/工作树目录：{}",
        grepped_hidden.content
    );
    let globbed_hidden = GlobTool
        .execute(&context, json!({"pattern": "**/found.txt"}))
        .await
        .expect("glob hidden");
    assert!(
        !globbed_hidden.content.contains("found.txt"),
        "glob 应跳过构建/依赖/版本控制/工作树目录：{}",
        globbed_hidden.content
    );

    let escaped = ReadFileTool
        .execute(&context, json!({"path": "../outside.txt"}))
        .await
        .expect_err("path escape must fail");
    assert!(matches!(escaped, ToolError::OutsideWorkspace(_)));

    let absolute = ReadFileTool
        .execute(
            &context,
            json!({"path": temp.path().join("nested/a.txt").to_string_lossy()}),
        )
        .await
        .expect_err("absolute path must fail");
    assert!(matches!(absolute, ToolError::OutsideWorkspace(_)));
}

#[tokio::test]
async fn edit_file_treats_crlf_and_lf_as_equivalent_and_preserves_file_eol() {
    let temp = tempfile::tempdir().expect("tempdir");
    let context = test_context(temp.path());

    std::fs::write(temp.path().join("crlf.txt"), "a\r\nb\r\nc\r\n").expect("write crlf");
    let edited = EditFileTool
        .execute(
            &context,
            json!({"path": "crlf.txt", "old": "b\nc", "new": "B\nC"}),
        )
        .await
        .expect("CRLF 文件应能匹配 LF 锚点");
    assert!(edited.content.contains("已替换 1 处"));
    assert_eq!(
        std::fs::read_to_string(temp.path().join("crlf.txt")).expect("read crlf"),
        "a\r\nB\r\nC\r\n"
    );

    std::fs::write(temp.path().join("lf.txt"), "x\ny\n").expect("write lf");
    let edited = EditFileTool
        .execute(
            &context,
            json!({"path": "lf.txt", "old": "x\r\ny", "new": "X\r\nY"}),
        )
        .await
        .expect("LF 文件应能匹配 CRLF 锚点");
    assert!(edited.content.contains("已替换 1 处"));
    assert_eq!(
        std::fs::read_to_string(temp.path().join("lf.txt")).expect("read lf"),
        "X\nY\n"
    );
}

#[tokio::test]
async fn read_file_supports_offset_limit_and_truncates_large_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    let context = test_context(temp.path());
    let mut large = String::new();
    for index in 0..4000 {
        large.push_str(&format!("line-{index:04}-{}\n", "x".repeat(80)));
    }
    std::fs::write(temp.path().join("large.txt"), &large).expect("write large");
    let sliced = ReadFileTool
        .execute(
            &context,
            json!({"path": "large.txt", "offset": 2, "limit": 2}),
        )
        .await
        .expect("read slice");
    let sliced_body = sliced.content.split("\n\n[read_file]").next().expect("body");
    let lines: Vec<&str> = sliced_body.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].starts_with("line-0001-"));
    assert!(lines[1].starts_with("line-0002-"));
    assert!(sliced.content.contains("total_lines=4000"));
    assert!(sliced.content.contains("has_more=true"));
    assert!(sliced.content.contains("next_offset=4"));
    let full = ReadFileTool
        .execute(&context, json!({"path": "large.txt"}))
        .await
        .expect("read large");
    let full_body = full.content.split("\n\n[read_file]").next().expect("body");
    assert!(
        full_body.len() <= 32 * 1024,
        "read_file 正文超过上限：{} 字节",
        full_body.len()
    );
    assert!(full.content.contains("total_lines=4000"));
    assert!(full.content.contains("has_more=true"));
    assert!(full.content.contains("truncated_by_bytes=true"));
    assert!(full.content.contains("next_offset="));
    let invalid = ReadFileTool
        .execute(&context, json!({"path": "large.txt", "offset": 0}))
        .await
        .expect_err("offset 0 must fail");
    assert!(matches!(invalid, ToolError::InvalidArguments(_)));
}

#[tokio::test]
async fn grep_truncates_long_lines_and_total_output() {
    let temp = tempfile::tempdir().expect("tempdir");
    let context = test_context(temp.path());
    std::fs::write(
        temp.path().join("long.txt"),
        format!("needle {}\n", "x".repeat(1000)),
    )
    .expect("write long line");
    let output = GrepTool
        .execute(&context, json!({"pattern": "needle"}))
        .await
        .expect("grep long line");
    assert!(output.content.contains('…'), "超长匹配行应截断：{}", output.content);
    let first_line = output.content.lines().next().expect("first line");
    assert!(
        first_line.chars().count() <= 320,
        "匹配行预览过长：{} 字符",
        first_line.chars().count()
    );
    assert!(output.content.contains("输出已截断"));

    let mut many = String::new();
    for index in 0..1000 {
        many.push_str(&format!("match {index} {}\n", "y".repeat(200)));
    }
    std::fs::write(temp.path().join("many.txt"), many).expect("write many");
    let output = GrepTool
        .execute(&context, json!({"pattern": "match"}))
        .await
        .expect("grep many");
    assert!(
        output.content.len() <= 64 * 1024 + 256,
        "grep 总输出超过上限：{} 字节",
        output.content.len()
    );
    assert!(output.content.contains("输出已截断"));
}

#[tokio::test]
async fn read_file_can_prefix_line_numbers_in_line_mode() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join("numbers.txt"), "alpha\nbeta\n").expect("write");
    let context = test_context(temp.path());
    let output = ReadFileTool
        .execute(
            &context,
            json!({"path": "numbers.txt", "line_numbers": true}),
        )
        .await
        .expect("read with line numbers");
    let body = output
        .content
        .split("\n\n[read_file]")
        .next()
        .expect("body");
    assert_eq!(body, "1: alpha\n2: beta");
    let invalid = ReadFileTool
        .execute(
            &context,
            json!({"path": "numbers.txt", "byte_offset": 0, "byte_limit": 2, "line_numbers": true}),
        )
        .await
        .expect_err("byte mode must reject line_numbers");
    assert!(matches!(invalid, ToolError::InvalidArguments(_)));
}

#[tokio::test]
async fn grep_supports_literal_case_glob_and_context() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        temp.path().join("code.rs"),
        "Alpha\nbeta\nmatch\nOmega\n",
    )
    .expect("write code");
    std::fs::write(temp.path().join("notes.txt"), "Alpha\nmatch\n").expect("write notes");
    std::fs::write(temp.path().join("literal.txt"), "a.b\naXb\n").expect("write literal");
    let context = test_context(temp.path());

    let filtered = GrepTool
        .execute(
            &context,
            json!({
                "pattern": "alpha",
                "case_insensitive": true,
                "fixed_strings": true,
                "glob": "**/*.rs"
            }),
        )
        .await
        .expect("grep case-insensitive glob");
    assert!(filtered.content.contains("code.rs:1:Alpha"), "{}", filtered.content);
    assert!(!filtered.content.contains("notes.txt"), "{}", filtered.content);

    let literal = GrepTool
        .execute(
            &context,
            json!({"pattern": "a.b", "path": "literal.txt", "fixed_strings": true}),
        )
        .await
        .expect("grep fixed string");
    assert!(literal.content.contains("literal.txt:1:a.b"), "{}", literal.content);
    assert!(!literal.content.contains("literal.txt:2"), "{}", literal.content);

    let context_output = GrepTool
        .execute(
            &context,
            json!({
                "pattern": "match",
                "path": "code.rs",
                "context_before": 1,
                "context_after": 1
            }),
        )
        .await
        .expect("grep context");
    assert!(context_output.content.contains("code.rs-2-beta"), "{}", context_output.content);
    assert!(context_output.content.contains("code.rs:3:match"), "{}", context_output.content);
    assert!(context_output.content.contains("code.rs-4-Omega"), "{}", context_output.content);

    let invalid = GrepTool
        .execute(
            &context,
            json!({"pattern": "match", "mode": "files_with_matches", "context_before": 1}),
        )
        .await
        .expect_err("context only in content mode");
    assert!(matches!(invalid, ToolError::InvalidArguments(_)));
}

#[test]
fn builtin_registry_exposes_expected_tools() {
    let names: Vec<String> = ToolRegistry::builtin()
        .specs()
        .into_iter()
        .map(|spec| spec.name)
        .collect();
    assert_eq!(
        names,
        vec![
            "batch".to_string(),
            "edit_file".to_string(),
            "exec".to_string(),
            "glob".to_string(),
            "grep".to_string(),
            "read_file".to_string(),
            "session_note".to_string(),
            "suggest_next_steps".to_string(),
            "write_file".to_string(),
        ]
    );
}

#[cfg(windows)]
fn echo_argv(text: &str) -> Vec<String> {
    vec![
        "cmd.exe".to_string(),
        "/C".to_string(),
        format!("echo {text}"),
    ]
}

#[cfg(unix)]
fn echo_argv(text: &str) -> Vec<String> {
    vec!["sh".to_string(), "-c".to_string(), format!("echo {text}")]
}

#[cfg(windows)]
fn exit_argv(code: i32) -> Vec<String> {
    vec![
        "cmd.exe".to_string(),
        "/C".to_string(),
        format!("exit {code}"),
    ]
}

#[cfg(unix)]
fn exit_argv(code: i32) -> Vec<String> {
    vec!["sh".to_string(), "-c".to_string(), format!("exit {code}")]
}

#[cfg(windows)]
fn sleep_argv() -> Vec<String> {
    vec![
        "ping".to_string(),
        "-n".to_string(),
        "6".to_string(),
        "127.0.0.1".to_string(),
    ]
}

#[cfg(unix)]
fn sleep_argv() -> Vec<String> {
    vec!["sleep".to_string(), "5".to_string()]
}

#[cfg(windows)]
fn noisy_argv() -> Vec<String> {
    vec![
        "cmd.exe".to_string(),
        "/C".to_string(),
        "for /L %i in (1,1,300) do @echo line%i".to_string(),
    ]
}

#[cfg(windows)]
fn script_argv(path: &Path) -> Vec<String> {
    vec![
        "cmd.exe".to_string(),
        "/C".to_string(),
        path.display().to_string(),
    ]
}

#[cfg(unix)]
fn script_argv(path: &Path) -> Vec<String> {
    vec!["sh".to_string(), path.display().to_string()]
}

#[cfg(windows)]
fn error_log_script() -> &'static str {
    "@echo off\r\nfor /L %%i in (0,1,299) do (\r\n  if %%i==150 (echo ERROR middle failure) else (echo line%%i)\r\n)\r\n"
}

#[cfg(unix)]
fn error_log_script() -> &'static str {
    "#!/bin/sh\ni=0\nwhile [ $i -lt 300 ]; do\n  if [ $i -eq 150 ]; then echo 'ERROR middle failure'; else echo line$i; fi\n  i=$((i+1))\ndone\n"
}

#[cfg(windows)]
fn env_script() -> &'static str {
    "@echo off\r\necho %NO_COLOR% %TERM% %PAGER% %GIT_PAGER% %LC_MESSAGES% script-ok\r\n"
}

#[cfg(unix)]
fn env_script() -> &'static str {
    "#!/bin/sh\nprintf '%s %s %s %s %s script-ok\\n' \"$NO_COLOR\" \"$TERM\" \"$PAGER\" \"$GIT_PAGER\" \"$LC_MESSAGES\"\n"
}

#[cfg(unix)]
fn noisy_argv() -> Vec<String> {
    vec![
        "sh".to_string(),
        "-c".to_string(),
        "i=0; while [ $i -lt 300 ]; do echo line$i; i=$((i+1)); done".to_string(),
    ]
}

#[tokio::test]
async fn execute_layer_guards_reject_writes_in_read_only_context() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut context = test_context(temp.path());
    context.read_only = true;
    let write = WriteFileTool
        .execute(
            &context,
            json!({"path": "a.txt", "content": "x"}),
        )
        .await;
    assert!(matches!(write, Err(ToolError::Failed(_))));
    assert!(!temp.path().join("a.txt").exists());
    let edit = EditFileTool
        .execute(
            &context,
            json!({"path": "a.txt", "old": "a", "new": "b"}),
        )
        .await;
    assert!(matches!(edit, Err(ToolError::Failed(_))));
    let exec = ExecTool::new()
        .execute(
            &context,
            json!({"argv": echo_argv("never"), "description": "只读拒绝"}),
        )
        .await;
    assert!(matches!(exec, Err(ToolError::Failed(_))));
    let mcp = agent_core::HostMcpTool::new(
        Arc::new(agent_core::SvcdPluginClient::new()),
        "demo",
        "read_echo",
        "mcp__demo__read_echo",
        "MCP [demo] read_echo",
        json!({"type": "object", "properties": {}}),
        vec![temp.path().to_path_buf()],
        ToolPermission::Write,
    );
    let result = mcp.execute(&context, json!({})).await;
    assert!(matches!(result, Err(ToolError::Failed(_))));
}

#[tokio::test]
async fn exec_runs_argv_directly_and_reports_output() {
    let temp = tempfile::tempdir().expect("tempdir");
    let context = test_context(temp.path());
    let tool = ExecTool::new();

    let output = tool
        .execute(&context, json!({"argv": echo_argv("hello"), "description": "测试回显"}))
        .await
        .expect("exec");
    assert!(output.content.contains("hello"));
    assert!(output.content.contains("[exit code: 0]"));
    assert!(!output.is_error);

    let output = tool
        .execute(&context, json!({"argv": exit_argv(3), "description": "测试退出码"}))
        .await
        .expect("exec");
    assert!(output.content.contains("[exit code: 3]"));
    assert!(output.is_error);
}

#[tokio::test]
async fn exec_enforces_output_limit() {
    let temp = tempfile::tempdir().expect("tempdir");
    let context = test_context(temp.path());
    let tool = ExecTool::new().with_output_limit(16);
    let output = tool
        .execute(&context, json!({"argv": noisy_argv(), "description": "测试输出上限"}))
        .await
        .expect("exec");
    assert!(output.content.contains("[输出已截断]"));
    assert!(output.content.matches("line").count() < 100);
    assert!(!output.is_error);
}

#[tokio::test]
async fn exec_reports_timeout() {
    let temp = tempfile::tempdir().expect("tempdir");
    let context = test_context(temp.path());
    let tool = ExecTool::new().with_timeout(Duration::from_millis(150));
    let start = Instant::now();
    let result = tool.execute(&context, json!({"argv": sleep_argv(), "description": "测试超时"})).await;
    assert!(matches!(result, Err(ToolError::TimedOut)));
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn exec_injects_stable_env_and_runs_script_file() {
    let temp = tempfile::tempdir().expect("tempdir");
    let script = temp.path().join(if cfg!(windows) { "env.bat" } else { "env.sh" });
    std::fs::write(&script, env_script()).expect("write script");
    let context = test_context(temp.path());
    let tool = ExecTool::new();
    let output = tool
        .execute(
            &context,
            json!({"argv": script_argv(&script), "description": "测试环境净化与脚本执行"}),
        )
        .await
        .expect("exec script");
    assert!(output.content.contains("1 dumb cat cat C script-ok"));
    assert!(!output.is_error);
}

#[tokio::test]
async fn exec_timeout_ms_overrides_default_and_validates_range() {
    let temp = tempfile::tempdir().expect("tempdir");
    let context = test_context(temp.path());
    let tool = ExecTool::new();
    let start = Instant::now();
    let result = tool
        .execute(
            &context,
            json!({"argv": sleep_argv(), "description": "测试按调用超时", "timeout_ms": 150}),
        )
        .await;
    assert!(matches!(result, Err(ToolError::TimedOut)));
    assert!(start.elapsed() < Duration::from_secs(2));
    for timeout_ms in [0, 600_001] {
        let result = tool
            .execute(
                &context,
                json!({
                    "argv": echo_argv("never"),
                    "description": "测试非法超时",
                    "timeout_ms": timeout_ms
                }),
            )
            .await;
        assert!(
            matches!(result, Err(ToolError::InvalidArguments(message)) if message.contains("timeout_ms")),
            "timeout_ms={timeout_ms} 应被拒绝"
        );
    }
}

#[tokio::test]
async fn exec_cancel_aborts_running_command() {
    let temp = tempfile::tempdir().expect("tempdir");
    let cancel = CancelToken::new();
    let context = ToolContext {
        workspace: temp.path().to_path_buf(),
        cancel: cancel.clone(),
        subagent_spawner: None,
        event_tx: None,
        read_roots: Vec::new(),
        session_id: None,
        full_access: false,
        read_only: false,
        spill: None,
        spill_preview_head_chars: 4_096,
        spill_preview_tail_chars: 1_024,
        notes_path: None,
        notes_max_chars: 32_768,
    };
    let tool = ExecTool::new();
    let argv = sleep_argv();
    let task = tokio::spawn(async move { tool.execute(&context, json!({"argv": argv, "description": "测试取消"})).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    cancel.cancel();
    let result = tokio::time::timeout(Duration::from_secs(3), task)
        .await
        .expect("join")
        .expect("task");
    assert!(matches!(result, Err(ToolError::Cancelled)));
}

#[tokio::test]
async fn full_access_tools_reach_outside_workspace_paths() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let outside = temp.path().join("outside.txt");
    let restricted = test_context(&workspace);
    let absolute = outside.to_string_lossy().to_string();
    let denied = WriteFileTool
        .execute(
            &restricted,
            json!({"path": absolute, "content": "no"}),
        )
        .await;
    assert!(matches!(denied, Err(ToolError::OutsideWorkspace(_))));
    assert!(!outside.exists());

    let context = ToolContext {
        full_access: true,
        ..test_context(&workspace)
    };
    WriteFileTool
        .execute(
            &context,
            json!({"path": absolute, "content": "outside content"}),
        )
        .await
        .expect("full access absolute write");
    assert_eq!(
        std::fs::read_to_string(&outside).expect("outside file"),
        "outside content"
    );
    let read = ReadFileTool
        .execute(&context, json!({"path": absolute}))
        .await
        .expect("full access absolute read");
    assert_eq!(
        read.content.split("\n\n[read_file]").next().expect("body"),
        "outside content"
    );
    EditFileTool
        .execute(
            &context,
            json!({"path": "../outside.txt", "old": "outside", "new": "edited"}),
        )
        .await
        .expect("full access relative escape edit");
    assert_eq!(
        std::fs::read_to_string(&outside).expect("outside file"),
        "edited content"
    );
}

struct AutoApprove {
    requests: Arc<Mutex<Vec<ApprovalRequest>>>,
}

#[async_trait]
impl ApprovalHandler for AutoApprove {
    async fn decide(&self, request: ApprovalRequest) -> ApprovalDecision {
        self.requests.lock().expect("approvals lock").push(request);
        ApprovalDecision::Approve
    }
}

struct DenyAll;

#[async_trait]
impl ApprovalHandler for DenyAll {
    async fn decide(&self, _request: ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::Deny
    }
}

struct DeferAll;

#[async_trait]
impl ApprovalHandler for DeferAll {
    async fn decide(&self, _request: ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::Defer
    }
}

struct HangingApproval {
    entered: Arc<tokio::sync::Notify>,
}

#[async_trait]
impl ApprovalHandler for HangingApproval {
    async fn decide(&self, _request: ApprovalRequest) -> ApprovalDecision {
        self.entered.notify_one();
        std::future::pending::<ApprovalDecision>().await
    }
}

struct ToolCallingProvider {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    tool_calls: Vec<ToolCall>,
    final_text: String,
}

#[async_trait]
impl ModelProvider for ToolCallingProvider {
    async fn stream(&self, request: ModelRequest) -> Result<ModelStream, ModelError> {
        let index = {
            let mut requests = self.requests.lock().expect("requests lock");
            let index = requests.len();
            requests.push(request);
            index
        };
        let events = if index == 0 {
            vec![
                ModelEvent::Started,
                ModelEvent::Done {
                    finish_reason: FinishReason::ToolCalls,
                    message: Message::assistant_tool_calls(self.tool_calls.clone()),
                    usage: Some(Usage::new(1, 1)),
                },
            ]
        } else {
            vec![
                ModelEvent::Started,
                ModelEvent::TextDelta(self.final_text.clone()),
                ModelEvent::Done {
                    finish_reason: FinishReason::Stop,
                    message: Message::assistant(self.final_text.clone()),
                    usage: Some(Usage::new(2, 2)),
                },
            ]
        };
        Ok(Box::pin(stream::iter(events)))
    }
}

fn write_call() -> ToolCall {
    ToolCall::new(
        "call_1",
        "write_file",
        r#"{"path":"hello.txt","content":"hi"}"#,
    )
}

fn exec_call() -> ToolCall {
    ToolCall::new(
        "call_2",
        "exec",
        json!({"argv": echo_argv("ok"), "description": "测试命令"}).to_string(),
    )
}

#[tokio::test]
async fn core_executes_approved_tool_and_feeds_result_back() {
    let temp = tempfile::tempdir().expect("tempdir");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(ToolCallingProvider {
        requests: Arc::clone(&requests),
        tool_calls: vec![write_call(), exec_call()],
        final_text: "完成".to_string(),
    });
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(Arc::new(AutoApprove {
                requests: Arc::clone(&approvals),
            })),
    );
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("写文件")
        .await
        .expect("run turn")
        .collect()
        .await;

    assert_eq!(
        std::fs::read_to_string(temp.path().join("hello.txt")).expect("read file"),
        "hi"
    );
    let approvals = approvals.lock().expect("approvals lock");
    assert_eq!(approvals.len(), 2);
    assert_eq!(approvals[0].tool_name, "write_file");
    assert_eq!(approvals[0].arguments["path"], json!("hello.txt"));
    assert!(approvals[0].requires_write);
    assert_eq!(approvals[1].tool_name, "exec");
    assert!(approvals[1].requires_write);
    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 2);
    let tool_names: Vec<&str> = requests[0]
        .tools
        .iter()
        .map(|tool: &ToolSpec| tool.name.as_str())
        .collect();
    assert!(tool_names.contains(&"write_file"));
    assert!(requests[1].messages.iter().any(|message| {
        message.role == Role::Tool
            && message.tool_call_id.as_deref() == Some("call_1")
            && message.content.contains("已写入")
    }));
    assert!(requests[1].messages.iter().any(|message| {
        message.role == Role::Tool
            && message.tool_call_id.as_deref() == Some("call_2")
            && message.content.contains("ok")
            && message.content.contains("[exit code: 0]")
    }));
    let final_done = events
        .iter()
        .filter_map(|event| match event {
            AgentEvent::Model(ModelEvent::Done { message, .. }) => Some(message),
            _ => None,
        })
        .next_back()
        .expect("final Done");
    assert_eq!(final_done.content, "完成");
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::TurnFinished { usage: Some(usage), .. } if *usage == Usage::new(3, 3)
    )));
    session.close();
}

#[tokio::test]
async fn denied_approval_stops_without_executing() {
    let temp = tempfile::tempdir().expect("tempdir");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(ToolCallingProvider {
        requests: Arc::clone(&requests),
        tool_calls: vec![write_call()],
        final_text: "不会到达".to_string(),
    });
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(Arc::new(DenyAll)),
    );
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("写文件")
        .await
        .expect("run turn")
        .collect()
        .await;

    assert!(!temp.path().join("hello.txt").exists());
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Error {
            error: CoreError::ApprovalDenied { tool_name, tool_call_id },
            ..
        } if tool_name == "write_file" && tool_call_id == "call_1"
    )));
    assert_eq!(requests.lock().expect("requests lock").len(), 1);
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Usage {
            usage,
            session_usage,
            ..
        } if *usage == Usage::new(1, 1) && *session_usage == Usage::new(1, 1)
    )));
    assert_eq!(session.usage(), Usage::new(1, 1));
    session.close();
}

#[tokio::test]
async fn deferred_approval_waits_without_error_event() {
    let temp = tempfile::tempdir().expect("tempdir");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(ToolCallingProvider {
        requests: Arc::clone(&requests),
        tool_calls: vec![write_call()],
        final_text: "不会到达".to_string(),
    });
    let data_dir = temp.path().join("data");
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(&data_dir)
            .with_approval_handler(Arc::new(DeferAll)),
    );
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("写文件")
        .await
        .expect("run turn")
        .collect()
        .await;

    assert!(!temp.path().join("hello.txt").exists());
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::ToolCallCompleted {
            tool_call_id,
            tool_name,
            success: false,
            kind,
            ..
        } if tool_call_id == "call_1" && tool_name == "write_file" && kind == "awaiting_approval"
    )));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, AgentEvent::Error { .. })),
        "等待审批不是错误：{events:?}"
    );
    assert_eq!(requests.lock().expect("requests lock").len(), 1);
    let loaded = JsonlSessionStore::new(&data_dir)
        .load_session(session.id())
        .await
        .expect("load session")
        .expect("session");
    let waiting = loaded
        .messages
        .iter()
        .rev()
        .find(|message| message.tool_call_id.as_deref() == Some("call_1"))
        .expect("waiting tool result");
    assert!(waiting.content.contains("等待操作员在待办中审批"));
    assert_ne!(
        waiting
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.get("tool_error"))
            .and_then(Value::as_bool),
        Some(true)
    );
    session.close();
}

#[tokio::test]
async fn cancel_during_tool_approval_records_synthetic_tool_result() {
    let temp = tempfile::tempdir().expect("tempdir");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(ToolCallingProvider {
        requests: Arc::clone(&requests),
        tool_calls: vec![write_call()],
        final_text: "继续完成".to_string(),
    });
    let entered = Arc::new(tokio::sync::Notify::new());
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(Arc::new(HangingApproval {
                entered: Arc::clone(&entered),
            })),
    );
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let run = session.run("写文件").await.expect("run first turn");
    tokio::time::timeout(Duration::from_secs(2), entered.notified())
        .await
        .expect("approval should start");
    run.cancel();
    let events: Vec<AgentEvent> = tokio::time::timeout(Duration::from_secs(2), run.collect::<Vec<_>>())
        .await
        .expect("cancel should finish");
    assert!(events
        .iter()
        .any(|event| matches!(event, AgentEvent::Cancelled { .. })));
    let events: Vec<AgentEvent> = session
        .run("继续")
        .await
        .expect("run continuation")
        .collect()
        .await;
    assert!(events
        .iter()
        .any(|event| matches!(event, AgentEvent::TurnFinished { .. })));
    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 2);
    let messages = &requests[1].messages;
    let assistant_index = messages
        .iter()
        .position(|message| message.role == Role::Assistant && !message.tool_calls.is_empty())
        .expect("assistant tool_calls message");
    assert_eq!(messages[assistant_index].tool_calls[0].id, "call_1");
    let synthetic = &messages[assistant_index + 1];
    assert_eq!(synthetic.role, Role::Tool);
    assert_eq!(synthetic.tool_call_id.as_deref(), Some("call_1"));
    assert!(synthetic.content.contains("中断"));
    let continuation_index = messages
        .iter()
        .rposition(|message| message.role == Role::User && message.content == "继续")
        .expect("continuation user message");
    assert!(assistant_index + 1 < continuation_index);
    assert!(!temp.path().join("hello.txt").exists());
    session.close();
}

#[tokio::test]
async fn missing_approval_handler_stops_tool_execution() {
    let temp = tempfile::tempdir().expect("tempdir");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(ToolCallingProvider {
        requests,
        tool_calls: vec![write_call()],
        final_text: "不会到达".to_string(),
    });
    let core = Core::new(CoreConfig::new(provider).with_data_dir(temp.path().join("data")));
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadWrite))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("写文件")
        .await
        .expect("run turn")
        .collect()
        .await;

    assert!(!temp.path().join("hello.txt").exists());
    assert!(events.iter().any(|event| matches!(
        event,
        AgentEvent::Error {
            error: CoreError::ApprovalHandlerMissing,
            ..
        }
    )));
    session.close();
}

#[tokio::test]
async fn read_only_session_rejects_write_tool_without_approval() {
    let temp = tempfile::tempdir().expect("tempdir");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let provider = Arc::new(ToolCallingProvider {
        requests: Arc::clone(&requests),
        tool_calls: vec![write_call()],
        final_text: "完成".to_string(),
    });
    let approvals = Arc::new(Mutex::new(Vec::new()));
    let core = Core::new(
        CoreConfig::new(provider)
            .with_data_dir(temp.path().join("data"))
            .with_approval_handler(Arc::new(AutoApprove {
                requests: Arc::clone(&approvals),
            })),
    );
    let session = core
        .open_session(SessionOptions::new(temp.path(), SessionAccess::ReadOnly))
        .await
        .expect("open session");
    let events: Vec<AgentEvent> = session
        .run("写文件")
        .await
        .expect("run turn")
        .collect()
        .await;

    assert!(!temp.path().join("hello.txt").exists());
    assert!(approvals.lock().expect("approvals lock").is_empty());
    let requests = requests.lock().expect("requests lock");
    assert_eq!(requests.len(), 2);
    assert!(requests[1].messages.iter().any(|message| {
        message.role == Role::Tool && message.content.contains("只读会话不允许执行写工具")
    }));
    assert!(!events.iter().any(|event| matches!(
        event,
        AgentEvent::Error {
            error: CoreError::ApprovalDenied { .. } | CoreError::ApprovalHandlerMissing,
            ..
        }
    )));
    session.close();
}

#[tokio::test]
async fn read_file_allows_absolute_skill_resources_only_under_read_roots() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    let skills = temp.path().join("skills");
    std::fs::create_dir_all(&workspace).expect("workspace");
    std::fs::create_dir_all(&skills).expect("skills");
    let resource = skills.join("GLOSSARY-FORMAT.md");
    std::fs::write(&resource, "skill resource").expect("resource");
    let outside = temp.path().join("outside.txt");
    std::fs::write(&outside, "outside").expect("outside");
    let mut context = test_context(&workspace);
    context.read_roots = vec![skills.clone()];
    let read = ReadFileTool
        .execute(
            &context,
            json!({"path": resource.to_string_lossy().to_string()}),
        )
        .await
        .expect("skill resource readable");
    assert_eq!(
        read.content.split("\n\n[read_file]").next().expect("body"),
        "skill resource"
    );
    let denied = ReadFileTool
        .execute(
            &context,
            json!({"path": outside.to_string_lossy().to_string()}),
        )
        .await
        .expect_err("outside denied");
    assert!(matches!(denied, ToolError::OutsideWorkspace(_)), "{denied:?}");
}

#[tokio::test]
async fn read_file_reports_pagination_and_clips_long_lines() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path();
    std::fs::write(workspace.join("lines.txt"), "a\nb\nc\n").expect("write lines");
    std::fs::write(
        workspace.join("long.txt"),
        format!("{}\nnext\n", "x".repeat(5_000)),
    )
    .expect("write long");
    let context = test_context(workspace);
    let paged = ReadFileTool
        .execute(&context, json!({"path": "lines.txt", "offset": 2, "limit": 1}))
        .await
        .expect("paged read");
    assert_eq!(paged.content.split("\n\n[read_file]").next(), Some("b"));
    assert!(paged.content.contains("total_lines=3"));
    assert!(paged.content.contains("returned_lines=1"));
    assert!(paged.content.contains("range=2-2"));
    assert!(paged.content.contains("has_more=true"));
    assert!(paged.content.contains("next_offset=3"));
    let long = ReadFileTool
        .execute(&context, json!({"path": "long.txt"}))
        .await
        .expect("long read");
    let body = long.content.split("\n\n[read_file]").next().expect("body");
    let first = body.lines().next().expect("first line");
    assert!(first.ends_with('…'));
    assert_eq!(first.chars().count(), 4_001);
    assert!(long.content.contains("clipped_lines=true"));
    assert!(long.content.contains("total_lines=2"));
}

#[tokio::test]
async fn session_note_reads_appends_replaces_and_enforces_limits() {
    let temp = tempfile::tempdir().expect("tempdir");
    let notes_path = temp.path().join("context").join("notes.md");
    let mut context = test_context(temp.path());
    context.notes_path = Some(notes_path.clone());
    context.notes_max_chars = 20;
    let tool = SessionNoteTool;
    let empty = tool
        .execute(&context, json!({"action": "read"}))
        .await
        .expect("read empty");
    assert_eq!(empty.content, "（会话笔记为空）");
    tool.execute(&context, json!({"action": "append", "content": "hello"}))
        .await
        .expect("append first");
    tool.execute(&context, json!({"action": "append", "content": "world"}))
        .await
        .expect("append second");
    let read = tool
        .execute(&context, json!({"action": "read"}))
        .await
        .expect("read notes");
    assert_eq!(read.content, "hello\nworld");
    let replaced = tool
        .execute(&context, json!({"action": "replace", "content": "short"}))
        .await
        .expect("replace");
    assert!(replaced.content.contains("已替换"));
    let too_long = tool
        .execute(
            &context,
            json!({"action": "replace", "content": "x".repeat(21)}),
        )
        .await
        .expect_err("over limit");
    assert!(matches!(too_long, ToolError::Failed(_)));
    assert_eq!(
        std::fs::read_to_string(&notes_path).expect("notes file"),
        "short"
    );
    let mut read_only = context.clone();
    read_only.read_only = true;
    let denied = tool
        .execute(
            &read_only,
            json!({"action": "append", "content": "no"}),
        )
        .await
        .expect_err("read-only append");
    assert!(matches!(denied, ToolError::Failed(_)));
    let mut missing = test_context(temp.path());
    missing.notes_path = None;
    let unavailable = tool
        .execute(&missing, json!({"action": "read"}))
        .await
        .expect_err("no notes storage");
    assert!(matches!(unavailable, ToolError::Failed(_)));
}

#[tokio::test]
async fn read_file_byte_mode_reads_long_single_line_chunks() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join("one-line.txt"), "x".repeat(10_000)).expect("write");
    let context = test_context(temp.path());
    let chunk = ReadFileTool
        .execute(
            &context,
            json!({"path": "one-line.txt", "byte_offset": 5_000, "byte_limit": 1_000}),
        )
        .await
        .expect("byte read");
    let expected = "x".repeat(1_000);
    assert_eq!(
        chunk.content.split("\n\n[read_file]").next(),
        Some(expected.as_str())
    );
    assert!(chunk.content.contains("mode=bytes"));
    assert!(chunk.content.contains("total_bytes=10000"));
    assert!(chunk.content.contains("byte_offset=5000"));
    assert!(chunk.content.contains("returned_bytes=1000"));
    assert!(chunk.content.contains("has_more=true"));
    assert!(chunk.content.contains("next_byte_offset=6000"));
    let tail = ReadFileTool
        .execute(
            &context,
            json!({"path": "one-line.txt", "byte_offset": 9_000, "byte_limit": 2_000}),
        )
        .await
        .expect("byte tail");
    assert!(tail.content.contains("returned_bytes=1000"));
    assert!(tail.content.contains("has_more=false"));
    let invalid = ReadFileTool
        .execute(
            &context,
            json!({"path": "one-line.txt", "byte_offset": 1, "offset": 1}),
        )
        .await
        .expect_err("mixed modes");
    assert!(matches!(invalid, ToolError::InvalidArguments(_)));
}

#[tokio::test]
async fn grep_supports_modes_and_offset_pagination() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path();
    std::fs::write(
        workspace.join("a.txt"),
        "needle one\nother\nneedle two\n",
    )
    .expect("write a");
    std::fs::write(workspace.join("b.txt"), "needle three\n").expect("write b");
    std::fs::write(workspace.join("c.txt"), "no match\n").expect("write c");
    let context = test_context(workspace);
    let first = GrepTool
        .execute(
            &context,
            json!({"pattern": "needle", "path": "a.txt", "limit": 1}),
        )
        .await
        .expect("grep first page");
    assert!(first.content.contains("a.txt:1:needle one"));
    assert!(!first.content.contains("a.txt:3:needle two"));
    assert!(first.content.contains("has_more=true"));
    assert!(first.content.contains("next_offset=1"));
    let second = GrepTool
        .execute(
            &context,
            json!({"pattern": "needle", "path": "a.txt", "offset": 1, "limit": 1}),
        )
        .await
        .expect("grep second page");
    assert!(second.content.contains("a.txt:3:needle two"));
    assert!(!second.content.contains("a.txt:1:needle one"));
    assert!(second.content.contains("has_more=false"));

    let files = GrepTool
        .execute(
            &context,
            json!({"pattern": "needle", "mode": "files_with_matches"}),
        )
        .await
        .expect("grep files");
    assert!(files.content.contains("a.txt"));
    assert!(files.content.contains("b.txt"));
    assert!(!files.content.contains("c.txt:"));
    let counts = GrepTool
        .execute(
            &context,
            json!({"pattern": "needle", "path": "a.txt", "mode": "count"}),
        )
        .await
        .expect("grep count");
    assert!(counts.content.contains("a.txt:2"));
    let invalid = GrepTool
        .execute(
            &context,
            json!({"pattern": "needle", "mode": "unknown"}),
        )
        .await
        .expect_err("invalid mode");
    assert!(matches!(invalid, ToolError::InvalidArguments(_)));
}

#[tokio::test]
async fn glob_paginates_sorted_results() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path();
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(workspace.join(name), name).expect("write file");
    }
    let context = test_context(workspace);
    let page = GlobTool
        .execute(&context, json!({"pattern": "*.txt", "offset": 1, "limit": 1}))
        .await
        .expect("glob page");
    let body = page.content.split("\n[glob]").next().expect("body");
    assert_eq!(body, "b.txt");
    assert!(page.content.contains("total=3"));
    assert!(page.content.contains("has_more=true"));
    assert!(page.content.contains("next_offset=2"));
    let last = GlobTool
        .execute(&context, json!({"pattern": "*.txt", "offset": 2, "limit": 1}))
        .await
        .expect("glob last");
    assert_eq!(last.content.split("\n[glob]").next(), Some("c.txt"));
    assert!(last.content.contains("has_more=false"));
}

#[tokio::test]
async fn exec_spills_full_output_and_keeps_tail_in_preview() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut context = test_context(temp.path());
    context.spill = Some(Arc::new(SpillStore::new(temp.path().join("spill"))));
    let tool = ExecTool::new().with_output_limit(64);
    let output = tool
        .execute(
            &context,
            json!({"argv": noisy_argv(), "description": "测试 spill 输出"}),
        )
        .await
        .expect("exec");
    assert!(output.content.contains("exec output spilled"));
    let path_text = output
        .content
        .split("full output saved to: ")
        .nth(1)
        .expect("spill locator")
        .split(" ...]")
        .next()
        .expect("spill path");
    let saved = std::fs::read_to_string(path_text).expect("spill file");
    assert!(saved.lines().count() >= 100, "完整输出应写入 spill 文件");
    let last_line = saved.lines().last().expect("last line").trim();
    assert!(!last_line.is_empty());
    assert!(
        output.content.contains(last_line),
        "预览应保留尾部最后一行：{}",
        output.content
    );
    assert!(!output.is_error);
}

#[tokio::test]
async fn exec_spill_preview_preserves_error_context_with_line_numbers() {
    let temp = tempfile::tempdir().expect("tempdir");
    let script = temp.path().join(if cfg!(windows) {
        "error-log.bat"
    } else {
        "error-log.sh"
    });
    std::fs::write(&script, error_log_script()).expect("write error script");
    let mut context = test_context(temp.path());
    context.spill = Some(Arc::new(SpillStore::new(temp.path().join("spill"))));
    let tool = ExecTool::new().with_output_limit(128);
    let output = tool
        .execute(
            &context,
            json!({"argv": script_argv(&script), "description": "测试错误行保留"}),
        )
        .await
        .expect("exec error log");
    assert!(output.content.contains("exec output spilled"));
    assert!(output.content.contains("[... preserved context lines ...]"));
    assert!(output.content.contains("ERROR middle failure"));
    assert!(output.content.contains("L151:"));
    assert!(!output.is_error);
}

#[test]
fn tool_permissions_are_action_level() {
    let registry = ToolRegistry::builtin();
    assert_eq!(
        registry.get("read_file").expect("read_file").permission(),
        ToolPermission::ReadOnly
    );
    assert_eq!(
        registry.get("write_file").expect("write_file").permission(),
        ToolPermission::Write
    );
    assert_eq!(
        registry.get("exec").expect("exec").permission(),
        ToolPermission::Execute
    );
    let subagent = SubagentTool::new();
    assert_eq!(
        subagent.permission_for(&json!({"prompt": "x", "access": "read"})),
        ToolPermission::ReadOnly
    );
    assert_eq!(
        subagent.permission_for(&json!({"prompt": "x", "access": "write"})),
        ToolPermission::Write
    );
}

#[tokio::test]
async fn spill_cache_eviction_falls_back_to_durable_original_and_reports_missing() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let context_dir = temp.path().join("context");
    let spill_root = context_dir.join("spill");
    let store = Arc::new(SpillStore::new(&spill_root).with_limits(1024, 1024 * 1024, 1));
    let mut context = test_context(&workspace);
    context.read_roots = vec![context_dir];
    context.spill = Some(Arc::clone(&store));

    let first = store
        .write_text("first", "hello-from-durable-original")
        .await
        .expect("first spill");
    let _second = store
        .write_text("second", "second-cache-file")
        .await
        .expect("second spill");
    assert!(!first.path.exists(), "缓存满时应清理最旧 spill 缓存");

    let read = ReadFileTool
        .execute(&context, json!({"path": first.path.display().to_string()}))
        .await
        .expect("read fallback to durable original");
    assert!(
        read.content.contains("hello-from-durable-original"),
        "{}",
        read.content
    );
    let grep = GrepTool
        .execute(
            &context,
            json!({
                "pattern": "hello-from-durable-original",
                "path": first.path.display().to_string()
            }),
        )
        .await
        .expect("grep fallback to durable original");
    assert!(
        grep.content.contains("hello-from-durable-original"),
        "{}",
        grep.content
    );
    let glob = GlobTool
        .execute(
            &context,
            json!({"pattern": "*", "path": spill_root.display().to_string()}),
        )
        .await
        .expect("glob spill directory");
    assert!(
        glob.content.contains(
            first
                .path
                .file_name()
                .expect("file name")
                .to_str()
                .expect("utf8")
        ),
        "glob 应发现已被缓存回收但仍有持久原文的 spill：{}",
        glob.content
    );

    let original = store
        .originals_root()
        .join(first.path.file_name().expect("file name"));
    let mut disabled_context = test_context(&workspace);
    disabled_context.read_roots = vec![temp.path().join("context")];
    disabled_context.spill = None;
    let disabled_read = ReadFileTool
        .execute(
            &disabled_context,
            json!({"path": first.path.display().to_string()}),
        )
        .await
        .expect("disabled spill should still read durable original");
    assert!(disabled_read.content.contains("hello-from-durable-original"));
    std::fs::remove_file(original).expect("delete durable original");
    let read_error = ReadFileTool
        .execute(&context, json!({"path": first.path.display().to_string()}))
        .await
        .expect_err("missing cache and original must fail")
        .to_string();
    assert!(read_error.contains("spill 文件缺失或已回收"), "{read_error}");
    assert!(read_error.contains("持久原文不可用"), "{read_error}");
    let disabled_error = ReadFileTool
        .execute(
            &disabled_context,
            json!({"path": first.path.display().to_string()}),
        )
        .await
        .expect_err("disabled spill missing path must fail with dedicated error")
        .to_string();
    assert!(
        disabled_error.contains("spill 文件缺失或已回收"),
        "{disabled_error}"
    );
    let grep_error = GrepTool
        .execute(
            &context,
            json!({"pattern": "hello", "path": first.path.display().to_string()}),
        )
        .await
        .expect_err("missing cache and original grep must fail")
        .to_string();
    assert!(grep_error.contains("spill 文件缺失或已回收"), "{grep_error}");
    let glob_error = GlobTool
        .execute(
            &context,
            json!({"pattern": "*", "path": first.path.display().to_string()}),
        )
        .await
        .expect_err("missing cache and original glob must fail")
        .to_string();
    assert!(glob_error.contains("spill 文件缺失或已回收"), "{glob_error}");

    let regular_missing = workspace.join("does-not-exist.txt");
    let regular = ReadFileTool
        .execute(&context, json!({"path": regular_missing.display().to_string()}))
        .await
        .expect_err("regular missing file must fail")
        .to_string();
    assert!(
        !regular.contains("spill 文件缺失或已回收"),
        "普通路径不存在不应使用 spill 专门错误：{regular}"
    );
}
