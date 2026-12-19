use std::sync::Arc;

use agent_core::{
    ToolPermission,
    CancelToken, HostMcpTool, SvcdPluginClient, Tool, ToolContext, ToolError, ToolRegistry,
};
use serde_json::json;

#[tokio::test]
async fn host_mcp_tool_is_only_visible_and_callable_in_allowed_workspaces() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace_a = temp.path().join("project-a");
    let workspace_b = temp.path().join("project-b");
    std::fs::create_dir_all(&workspace_a).expect("workspace a");
    std::fs::create_dir_all(&workspace_b).expect("workspace b");
    let allowed = vec![std::fs::canonicalize(&workspace_a).expect("canonical a")];
    let tool = HostMcpTool::new(
        Arc::new(SvcdPluginClient::new()),
        "local",
        "echo",
        "mcp__local__echo",
        "MCP [local] echo",
        json!({"type": "object", "properties": {"text": {"type": "string"}}}),
        allowed,
        ToolPermission::ReadOnly,
    );
    assert!(tool.applies_to(&workspace_a));
    assert!(!tool.applies_to(&workspace_b));
    let mut registry = ToolRegistry::new();
    registry.register(Arc::new(tool));
    let names_a: Vec<String> = registry
        .specs_for(&workspace_a)
        .into_iter()
        .map(|spec| spec.name)
        .collect();
    assert_eq!(names_a, vec!["mcp__local__echo".to_string()]);
    assert!(registry.specs_for(&workspace_b).is_empty());
    let context = ToolContext {
        workspace: workspace_b.clone(),
        cancel: CancelToken::new(),
        subagent_spawner: None,
        event_tx: None,
        read_roots: Vec::new(),
        session_id: None,
    };
    let error = registry
        .get("mcp__local__echo")
        .expect("tool exists")
        .execute(&context, json!({}))
        .await
        .expect_err("tool must not run outside allowed workspace");
    assert!(matches!(error, ToolError::Failed(message) if message.contains("未在当前项目启用")));
}
