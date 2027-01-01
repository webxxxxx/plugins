//! 宿主 agent 能力调用接缝（生产走插件桥 `agent.*`；测试可注入假实现）。
//!
//! 工作台只保留诊断等只读状态查询；流程执行、会话与审批由 Agent 托管和
//! flow WorkUnit 负责。

use serde_json::Value;
use svcd_plugin::Peer;

pub trait AgentHost: Send + Sync {
    fn call(&self, capability: &str, arguments: Value) -> Result<Value, String>;
}

pub struct PeerAgentHost {
    peer: Peer,
}

impl PeerAgentHost {
    pub fn new(peer: Peer) -> Self {
        PeerAgentHost { peer }
    }
}

impl AgentHost for PeerAgentHost {
    fn call(&self, capability: &str, arguments: Value) -> Result<Value, String> {
        let raw = self
            .peer
            .call("agent", capability, arguments)
            .map_err(|error| format!("agent.{capability} 失败：{error}"))?;
        crate::peer_json(raw).map_err(|error| format!("agent.{capability} 失败：{error}"))
    }
}

#[cfg(test)]
pub struct NoopAgentHost;

#[cfg(test)]
impl AgentHost for NoopAgentHost {
    fn call(&self, capability: &str, _arguments: Value) -> Result<Value, String> {
        Err(format!(
            "agent 宿主未配置（测试替身不提供 {capability}）"
        ))
    }
}
