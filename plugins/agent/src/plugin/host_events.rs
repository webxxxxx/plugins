//! 宿主事件订阅：收到 `service.config_changed(mcp)` 后刷新 `mcp.servers`，就地
//! 更新 McpProvider 的元数据与超时，不重建 core、不打断当前会话。

use std::sync::mpsc;
use std::time::{Duration, Instant};

use agent_core::McpServerInfo;
use svcd_plugin::{HostEventReceiver, HostNotice};

use super::*;

const SERVICE_CONFIG_CHANGED: &str = "service.config_changed";
const SUBSCRIBE_RETRY_MIN: Duration = Duration::from_millis(200);
const SUBSCRIBE_RETRY_MAX: Duration = Duration::from_secs(5);
const EVENT_DEBOUNCE: Duration = Duration::from_millis(200);
const META_CALL_BUDGET_MS: u64 = 5_000;

pub(super) fn spawn(
    client: Arc<SvcdPluginClient>,
    mcp_provider: Arc<StdMutex<Option<Arc<McpProvider>>>>,
    runtime: tokio::runtime::Handle,
    receiver: HostEventReceiver,
) {
    if let Err(error) = std::thread::Builder::new()
        .name("agent-host-events".to_string())
        .spawn(move || run(&client, &mcp_provider, &runtime, receiver))
    {
        log_warn!("启动宿主事件监听线程失败：{error}");
    }
}

fn call_host(
    runtime: &tokio::runtime::Handle,
    client: &SvcdPluginClient,
    name: &str,
    arguments: Value,
) -> Result<Value, String> {
    runtime
        .block_on(async {
            client
                .call_with_budget(name, arguments, Some(META_CALL_BUDGET_MS))
                .await
        })
        .map_err(|error| error.to_string())
}

fn run(
    client: &Arc<SvcdPluginClient>,
    mcp_provider: &Arc<StdMutex<Option<Arc<McpProvider>>>>,
    runtime: &tokio::runtime::Handle,
    receiver: HostEventReceiver,
) {
    let mut retry = SUBSCRIBE_RETRY_MIN;
    loop {
        match call_host(
            runtime,
            client,
            "svcd.events_subscribe",
            json!({ "topics": [SERVICE_CONFIG_CHANGED] }),
        ) {
            Ok(_) => break,
            Err(error) => {
                log_warn!("订阅宿主事件失败，稍后重试：{error}");
                std::thread::sleep(retry);
                retry = (retry * 2).min(SUBSCRIBE_RETRY_MAX);
            }
        }
    }
    refresh(runtime, client, mcp_provider);
    loop {
        let Ok(first) = receiver.recv() else {
            return;
        };
        let mut dirty = notice_is_mcp_config(&first);
        let deadline = Instant::now() + EVENT_DEBOUNCE;
        while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
            match receiver.recv_timeout(remaining) {
                Ok(notice) => dirty |= notice_is_mcp_config(&notice),
                Err(mpsc::RecvTimeoutError::Timeout) => break,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
        if dirty {
            refresh(runtime, client, mcp_provider);
        }
    }
}

fn notice_is_mcp_config(notice: &HostNotice) -> bool {
    match notice {
        HostNotice::Reset { .. } => true,
        HostNotice::Event { topic, payload, .. } => {
            topic == SERVICE_CONFIG_CHANGED
                && payload.get("service").and_then(Value::as_str) == Some("mcp")
        }
    }
}

fn refresh(
    runtime: &tokio::runtime::Handle,
    client: &SvcdPluginClient,
    mcp_provider: &Arc<StdMutex<Option<Arc<McpProvider>>>>,
) {
    let value = match call_host(runtime, client, "mcp.servers", json!({})) {
        Ok(value) => value,
        Err(error) => {
            log_warn!("刷新 MCP server 元数据失败：{error}");
            return;
        }
    };
    let value = match value {
        Value::String(text) => serde_json::from_str::<Value>(&text).unwrap_or(Value::Null),
        value => value,
    };
    let Some(items) = value.get("servers").and_then(Value::as_array) else {
        log_warn!("刷新 MCP server 元数据失败：mcp.servers 响应缺少 servers");
        return;
    };
    let servers = items
        .iter()
        .filter_map(|item| {
            let name = item.get("name").and_then(Value::as_str)?;
            Some(McpServerInfo {
                name: name.to_string(),
                transport: item.get("transport").cloned(),
                timeout_ms: item
                    .get("timeout_ms")
                    .and_then(Value::as_u64)
                    .filter(|timeout_ms| *timeout_ms > 0),
            })
        })
        .collect();
    if let Some(provider) = mcp_provider
        .lock()
        .expect("mcp provider lock poisoned")
        .as_ref()
    {
        provider.refresh_servers(servers, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_mcp_config_changes_and_resets_mark_provider_dirty() {
        assert!(notice_is_mcp_config(&HostNotice::Reset { seq: 1 }));
        assert!(notice_is_mcp_config(&HostNotice::Event {
            seq: 2,
            topic: SERVICE_CONFIG_CHANGED.to_string(),
            payload: json!({"service": "mcp"}),
        }));
        assert!(!notice_is_mcp_config(&HostNotice::Event {
            seq: 3,
            topic: SERVICE_CONFIG_CHANGED.to_string(),
            payload: json!({"service": "openai"}),
        }));
    }
}
