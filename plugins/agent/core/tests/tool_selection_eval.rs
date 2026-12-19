use std::sync::Arc;

use agent_core::{
    CancelToken, HostToolAlternative, HostToolCatalog, HostToolEntry, SvcdPluginClient, Tool,
    ToolContext, ToolPermission,
};
use serde_json::{json, Value};

fn entry(
    name: &str,
    plugin: &str,
    description: &str,
    permission: ToolPermission,
) -> HostToolEntry {
    HostToolEntry::new(
        name,
        plugin,
        description,
        json!({"type": "object", "properties": {}}),
        permission,
        vec![],
    )
}

fn context(workspace: &std::path::Path) -> ToolContext {
    ToolContext {
        workspace: workspace.to_path_buf(),
        cancel: CancelToken::new(),
        subagent_spawner: None,
        event_tx: None,
        read_roots: Vec::new(),
        session_id: None,
        full_access: false,
        read_only: false,
        tool_activator: None,
    }
}

async fn search(tools: &[Arc<dyn Tool>], context: &ToolContext, query: &str) -> Value {
    let tool = tools
        .iter()
        .find(|tool| tool.spec().name == "host_tools_search")
        .expect("search tool");
    let output = tool
        .execute(context, json!({"query": query}))
        .await
        .expect("search");
    serde_json::from_str(&output.content).expect("search json")
}

#[tokio::test]
async fn tool_selection_scenarios_with_trace() {
    let temp = tempfile::tempdir().expect("tempdir");
    let catalog = HostToolCatalog::new(
        vec![
            entry(
                "webxui.list_pages",
                "webxui",
                "List webxui pages",
                ToolPermission::ReadOnly,
            ),
            entry(
                "svcd.flow_run",
                "svcd",
                "查看 flow run 状态",
                ToolPermission::ReadOnly,
            ),
            entry(
                "svcd.flow_run_submit",
                "svcd",
                "提交运行 flow",
                ToolPermission::Write,
            ),
            entry(
                "svcd.logs",
                "svcd",
                "读取 agent 与插件日志",
                ToolPermission::ReadOnly,
            ),
            entry(
                "svcd.config",
                "svcd",
                "读取插件配置",
                ToolPermission::ReadOnly,
            ),
            entry(
                "svcd.config_write",
                "svcd",
                "写入插件配置",
                ToolPermission::Write,
            ),
            entry(
                "turso.query",
                "turso",
                "查询 turso 数据库",
                ToolPermission::ReadOnly,
            ),
        ],
        temp.path(),
    )
    .with_alternatives(vec![
        HostToolAlternative::new("web-search.search", "web_search"),
        HostToolAlternative::new("web-fetch.fetch", "web_fetch"),
    ]);
    let client = Arc::new(SvcdPluginClient::new());
    let tools = Arc::new(catalog).meta_tools(client);
    let context = context(temp.path());
    let call = tools
        .iter()
        .find(|tool| tool.spec().name == "host_tools_call")
        .expect("call tool");
    let mut trace = Vec::new();

    for (scenario, query, expected) in [
        ("列出 webxui 页面", "webxui pages", "webxui.list_pages"),
        ("查看 flow 运行", "flow run status", "svcd.flow_run"),
        ("读取 agent 日志", "agent logs", "svcd.logs"),
        ("读取插件配置", "读取插件配置", "svcd.config"),
        ("写入插件配置", "写入插件配置", "svcd.config_write"),
        ("查询 turso", "turso query", "turso.query"),
    ] {
        let result = search(&tools, &context, query).await;
        let selected = result["tools"]
            .as_array()
            .and_then(|items| items.first())
            .and_then(|item| item["name"].as_str())
            .unwrap_or("");
        let ok = selected == expected;
        trace.push(json!({"scenario": scenario, "query": query, "selected": selected, "expected": expected, "ok": ok}));
        assert!(ok, "{scenario}: selected {selected}, expected {expected}");
    }

    let web = search(&tools, &context, "web search").await;
    let web_alternative = web["alternatives"]
        .as_array()
        .and_then(|items| items.first())
        .and_then(|item| item["replaced_by"].as_str())
        .unwrap_or("");
    assert_eq!(web_alternative, "web_search");
    trace.push(json!({
        "scenario": "调用 web 工具",
        "query": "web search",
        "selected": web_alternative,
        "expected": "web_search",
        "ok": true
    }));

    let error = call
        .execute(&context, json!({"name": "svcd.stop", "arguments": {}}))
        .await
        .expect_err("lifecycle tool must be rejected");
    let message = error.to_string();
    assert!(message.contains("已禁用"), "{message}");
    assert!(message.contains("生命周期"), "{message}");
    assert!(message.contains("host_tools_search"), "{message}");
    trace.push(json!({
        "scenario": "请求被禁用的生命周期工具",
        "query": "svcd.stop",
        "selected": "disabled:svcd.stop",
        "expected": "disabled",
        "ok": true,
        "message": message
    }));

    let flow_error = call
        .execute(
            &context,
            json!({"name": "svcd.flow_run_submit", "arguments": {}}),
        )
        .await
        .expect_err("flow write/run tool must be rejected");
    let flow_message = flow_error.to_string();
    assert!(flow_message.contains("已禁用"), "{flow_message}");
    assert!(flow_message.contains("flow"), "{flow_message}");
    trace.push(json!({
        "scenario": "禁止通过 flow 间接执行生命周期",
        "query": "svcd.flow_run_submit",
        "selected": "disabled:svcd.flow_run_submit",
        "expected": "disabled",
        "ok": true,
        "message": flow_message
    }));

    assert_eq!(trace.len(), 9);
    assert!(trace.iter().all(|item| item["ok"] == true));
    // 失败时打印 trace 便于定位；成功时保持测试输出安静。
    if trace.iter().any(|item| item["ok"] != true) {
        println!("{}", serde_json::to_string_pretty(&trace).unwrap());
    }
}
