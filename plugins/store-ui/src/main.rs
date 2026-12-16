// store-ui - the store page's host-side capability proxy.
//
// The page is the original store UI and still calls `search`, `detail`,
// `changelog`, `refresh`, `download`, `download_status` and `download_cancel`
// on its own `/rpc`. The network, cache and download work now lives in the
// host-managed `store` core package; this process is deliberately thin: every
// capability is forwarded over `svcd.call` and the core's text result is handed
// back unchanged, so the page needs no rewrite.
//
// The core result is an MCP `tools/call` envelope. The page's `ui.invoke` reads
// the text blocks, so a text block is re-emitted as text (the proxy's own
// envelope is built by the SDK); an error keeps the core's message.

use serde_json::Value;
use svcd_plugin::{CallError, Context, Exit, Peer, Plugin, ToolOutcome};

/// The host-managed core this proxy forwards to. The manifest's `dependencies`
/// must name the same id; the test below fails if the two drift apart.
const STORE: &str = "store";

const CAPABILITIES: &[&str] = &[
    "search",
    "detail",
    "changelog",
    "refresh",
    "download",
    "download_status",
    "download_cancel",
    "publish_plan",
    "publish",
    "sync",
];

struct StoreUi {
    peer: Peer,
}

impl Plugin for StoreUi {
    const CAPABILITIES: &'static [&'static str] = CAPABILITIES;

    fn call(&mut self, name: &str, arguments: &Value) -> ToolOutcome {
        if !CAPABILITIES.contains(&name) {
            return ToolOutcome::error(format!("unknown tool: {name}"));
        }
        match self.peer.call(STORE, name, arguments.clone()) {
            Ok(result) => project(result),
            Err(error) => ToolOutcome::error(store_error(error)),
        }
    }
}

/// Turn the core's `tools/call` envelope into this proxy's own outcome.
///
/// The page wants the text; a single or multi text block becomes the text
/// result, `isError` keeps the core's text as the error, and anything else
/// (a `$blob`/structured result the page does not use) is passed as JSON text
/// rather than silently dropped.
fn project(result: Value) -> ToolOutcome {
    let text = text_of(&result);
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        return ToolOutcome::error(text.unwrap_or_else(|| "系统组件 store 调用失败".to_string()));
    }
    match text {
        Some(text) => ToolOutcome::text(text),
        None => ToolOutcome::text(result.to_string()),
    }
}

fn text_of(result: &Value) -> Option<String> {
    let blocks = result.get("content")?.as_array()?;
    let parts: Vec<&str> = blocks
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// The store core is host-managed, so "missing" and "not running" are the same
/// operator action: install/upgrade it from 设置 → 系统组件.
fn store_error(error: CallError) -> String {
    match error {
        CallError::Unauthorized => {
            "系统组件 store 未安装或未运行：去设置 → 系统组件安装/升级".to_string()
        }
        CallError::Unavailable => {
            "本宿主不支持插件调 core（svcd.call 桥不可用），先升级 svcd".to_string()
        }
        other => format!("系统组件 store 调用失败：{other}"),
    }
}

fn main() -> Exit {
    let context = Context::from_env();
    let peer = context.peer();
    svcd_plugin::serve(context, StoreUi { peer });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn capabilities_match_the_manifest() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/package/manifest.json");
        let declared = svcd_plugin::declared_capabilities(path).expect("manifest");
        let expected: Vec<String> = CAPABILITIES.iter().map(|name| name.to_string()).collect();
        assert_eq!(declared, expected);
    }

    #[test]
    fn the_manifest_requires_the_store_core() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/package/manifest.json");
        let manifest: Value =
            serde_json::from_str(&std::fs::read_to_string(path).expect("manifest")).expect("json");
        assert_eq!(
            manifest["dependencies"],
            json!([STORE]),
            "store-ui must declare the core it forwards to, so the host refuses to start it without that component"
        );
    }

    #[test]
    fn the_proxy_capabilities_match_the_core_schema() {
        let read = |name: &str| -> Value {
            let path = format!(
                "{}/../{}/package/manifest.json",
                env!("CARGO_MANIFEST_DIR"),
                name
            );
            serde_json::from_str(&std::fs::read_to_string(path).expect("manifest")).expect("json")
        };
        let core = read(STORE);
        let ui = read("store-ui");
        assert_eq!(
            core["capabilities"], ui["capabilities"],
            "store and store-ui must declare the same capabilities"
        );
    }

    #[test]
    fn a_text_envelope_becomes_the_page_text() {
        let outcome = project(json!({
            "content": [{ "type": "text", "text": "{\"items\":[]}" }],
            "isError": false
        }));
        match outcome {
            ToolOutcome::Text(text) => assert_eq!(text, "{\"items\":[]}"),
            _ => panic!("expected text"),
        }
    }

    #[test]
    fn an_error_envelope_keeps_the_core_message() {
        let outcome = project(json!({
            "content": [{ "type": "text", "text": "目录不可达" }],
            "isError": true
        }));
        match outcome {
            ToolOutcome::Error(text) => assert_eq!(text, "目录不可达"),
            _ => panic!("expected an error"),
        }
    }

    #[test]
    fn a_non_text_result_is_passed_as_json() {
        let outcome = project(json!({ "version": "0.2.0" }));
        match outcome {
            ToolOutcome::Text(text) => assert_eq!(text, "{\"version\":\"0.2.0\"}"),
            _ => panic!("expected text"),
        }
    }

    #[test]
    fn the_page_installs_through_the_host_job() {
        let page = include_str!("../package/payload/web/index.html");
        for needle in [
            "fetch('/api/v1/installs'",
            "startHostPoll(result.job.job)",
            "await askInstallRoot(entry)",
            "if (root) body.root = root;",
            "hostSpaceRefusal(response, entry, root)",
            "method: 'DELETE'",
        ] {
            assert!(page.contains(needle), "page is missing {needle}");
        }
        assert!(
            page.contains("store: 'store'"),
            "the page must address the host-managed store by its id"
        );
        assert!(
            !page.contains("store: 'plugin-store'"),
            "the retired plugin id must not come back"
        );
        assert!(
            !page.contains("call('install', {"),
            "the page must not start the store's old install"
        );
    }

    #[test]
    fn the_page_has_no_legacy_install_code() {
        let page = include_str!("../package/payload/web/index.html");
        for needle in [
            "call('install_status'",
            "call('install_result'",
            "package_blob",
            "function startPolling(",
            "function maybeHandoff(",
            "function handoff(",
            "function diskPlan(",
            "function spacePlan(",
            "function placePlan(",
            "function releaseBlob(",
            "rootChoice",
        ] {
            assert!(
                !page.contains(needle),
                "legacy install code is still on the page: {needle}"
            );
        }
        let source = include_str!("main.rs");
        for name in [
            "start_install",
            "install_status",
            "cancel_install",
            "package_blob",
            "install_result",
            "hand_off",
        ] {
            let needle = format!("fn {name}(");
            assert!(
                !source.contains(&needle),
                "legacy store method is still present: {needle}"
            );
        }
    }

    #[test]
    fn the_page_refreshes_through_a_synced_search() {
        let page = include_str!("../package/payload/web/index.html");
        for needle in [
            "cache: false",
            "fresh.error",
            "fresh.total",
            "插件列表已更新",
        ] {
            assert!(
                page.contains(needle),
                "the page does not refresh through a synced search: {needle}"
            );
        }
        assert!(
            !page.contains("await call('refresh'"),
            "the page must ask for fresh data through search, not the fire-and-forget refresh"
        );
        assert!(
            !page.contains("正在后台刷新插件列表"),
            "the page must not promise a background refresh it cannot observe"
        );
    }
}
