use std::sync::Arc;

use serde_json::{json, Value};

use crate::jobs::{RemoteJobBackend, RemoteJobStatus};
use crate::tools::plugin::SvcdPluginClient;

/// 宿主 `svcd.job_*` 返回的作业视图。
#[derive(Debug, Clone, PartialEq)]
pub struct HostJobView {
    pub id: String,
    pub state: String,
    pub result: Option<Value>,
    pub failure: Option<Value>,
}

/// 解析宿主作业视图（兼容直接对象与 JSON 字符串）。
pub fn parse_host_job_view(mut value: Value) -> Result<HostJobView, String> {
    if let Value::String(text) = &value {
        if let Ok(parsed) = serde_json::from_str::<Value>(text) {
            value = parsed;
        }
    }
    let object = value
        .as_object()
        .ok_or_else(|| format!("宿主作业视图不是对象：{value}"))?;
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "宿主作业视图缺少 id".to_string())?
        .to_string();
    let state = object
        .get("state")
        .and_then(Value::as_str)
        .filter(|state| !state.is_empty())
        .ok_or_else(|| format!("宿主作业视图缺少 state：{value}"))?
        .to_string();
    Ok(HostJobView {
        id,
        state,
        result: object.get("result").cloned().filter(|value| !value.is_null()),
        failure: object.get("failure").cloned().filter(|value| !value.is_null()),
    })
}

/// 通过宿主 `svcd.job_*` 能力挂接调用作业的后端实现。
pub struct HostJobBackend {
    client: Arc<SvcdPluginClient>,
}

impl HostJobBackend {
    pub fn new(client: Arc<SvcdPluginClient>) -> Self {
        Self { client }
    }
}

#[async_trait::async_trait]
impl RemoteJobBackend for HostJobBackend {
    async fn wait_job(&self, id: &str, wait_ms: u64) -> Result<RemoteJobStatus, String> {
        let budget = (wait_ms > 0).then_some(wait_ms);
        let value = self
            .client
            .call_with_budget(
                "svcd.job_wait",
                json!({"id": id, "wait_ms": wait_ms}),
                budget,
            )
            .await
            .map_err(|error| error.to_string())?;
        let view = parse_host_job_view(value)?;
        Ok(RemoteJobStatus {
            state: view.state,
            result: view.result,
            failure: view.failure,
        })
    }

    async fn cancel_job(&self, id: &str) -> Result<(), String> {
        self.client
            .call_with_budget("svcd.job_cancel", json!({"id": id}), None)
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}
