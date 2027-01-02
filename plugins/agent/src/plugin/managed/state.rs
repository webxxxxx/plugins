//! 托管回合 worker 的持久状态与 worker_context 快照（ADR-0187）。

use crate::plugin::*;
use serde_json::Value;

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// 托管回合内的显式失败（class 进入 flow finish 的 error.class）。
#[derive(Clone, Debug)]
pub(crate) struct Failure {
    pub class: &'static str,
    pub detail: String,
}

impl Failure {
    pub(crate) fn new(class: &'static str, detail: impl Into<String>) -> Self {
        Self {
            class,
            detail: detail.into(),
        }
    }
}

/// 分段开始前由 Agent 确定性执行的一次插件能力调用（ADR-0216）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SegmentStartAction {
    pub tool: String,
    #[serde(default)]
    pub arguments: Value,
}

/// WorkUnit 输入里固定的 prompt 引用：插件 id + prompt 文件名 + 解析时版本与内容哈希。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PromptRef {
    pub plugin: String,
    pub name: String,
    pub version: String,
    pub sha256: String,
}

/// 受管会话在 `session-meta.json` 中的标记；带标记的会话只能经 flow 回答。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ManagedSessionMarker {
    pub work_unit_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct PolicyTools {
    #[serde(default)]
    pub auto_approve: bool,
}

impl Default for PolicyTools {
    fn default() -> Self {
        Self {
            auto_approve: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct PolicyQuestions {
    #[serde(default)]
    pub stages: Vec<String>,
    #[serde(default = "default_question_mode")]
    pub mode: String,
}

fn default_question_mode() -> String {
    "recommended".to_string()
}

impl Default for PolicyQuestions {
    fn default() -> Self {
        Self {
            stages: Vec::new(),
            mode: default_question_mode(),
        }
    }
}

/// 规范化后的托管策略：来自 WebXUI 领域数据 `auto_approval` + 活动阶段。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct ManagedPolicy {
    #[serde(default)]
    pub tools: PolicyTools,
    #[serde(default)]
    pub questions: PolicyQuestions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum PendingRequest {
    Question {
        request_id: String,
        interaction_id: String,
        source_message_index: usize,
    },
    Approval {
        request_id: String,
        tool_call_id: String,
        tool_name: String,
        arguments_sha256: String,
        #[serde(default)]
        arguments_preview: String,
    },
    Gate {
        request_id: String,
        gate_id: String,
    },
}

impl PendingRequest {
    pub(crate) fn request_id(&self) -> &str {
        match self {
            PendingRequest::Question { request_id, .. }
            | PendingRequest::Approval { request_id, .. }
            | PendingRequest::Gate { request_id, .. } => request_id,
        }
    }
}

/// 一个阶段的可强制人工门。配置来自 managed_turn 输入，首次 Attempt 固定后
/// 随 WorkUnit 与 worker_context 持久化，回答 Attempt 不再从输入重取。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StageGateOption {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StageGate {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub approve: String,
    pub options: Vec<StageGateOption>,
}

/// 等待中的 RequestGroup 与回答映射（只存 id/索引/哈希，不存大参数）。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(crate) struct PendingRequests {
    pub group_id: String,
    pub attempt_id: String,
    #[serde(default)]
    pub requests: Vec<PendingRequest>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ApprovalGrant {
    pub tool_name: String,
    pub arguments_sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(crate) struct AttemptRecord {
    /// running / finished / interrupted / discarded
    #[serde(default)]
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default)]
    pub started_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// 该 Attempt 回答的 RequestGroup id；flow recovery retry 继承 `{answers}` 时用它判断
    /// 回答是否已在本 WorkUnit 的这一次回答中被消费（避免重复提交已持久化的交互 metadata）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_group: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(crate) struct ManagedWorkUnit {
    #[serde(default)]
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<PromptRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<ManagedPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate: Option<StageGate>,
    #[serde(default)]
    pub gate_approved: bool,
    #[serde(default)]
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<PendingRequests>,
    #[serde(default)]
    pub attempts: std::collections::BTreeMap<String, AttemptRecord>,
    #[serde(default)]
    pub approval_grants: Vec<ApprovalGrant>,
    #[serde(default)]
    pub remembered_tools: Vec<String>,
    /// 按票分段时当前（或下一次要执行的）segment 下标；跨 Attempt 保留。
    #[serde(default)]
    pub segment_index: usize,
    /// 已渲染的分段 prompt；回答 Attempt 的输入可能只有 answers，需要从这里恢复分段列表。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segment_prompts: Vec<String>,
    /// 与 `segment_prompts` 对齐的开工动作；回答 Attempt 从本地持久状态恢复。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segment_starts: Vec<Option<SegmentStartAction>>,
    #[serde(default)]
    pub created_at_ms: u64,
    #[serde(default)]
    pub updated_at_ms: u64,
}

/// 写进 flow `worker_context.managed` 的快照；flow 是恢复时的事实来源。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(crate) struct ManagedSnapshot {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<PromptRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<ManagedPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate: Option<StageGate>,
    #[serde(default)]
    pub gate_approved: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<PendingRequests>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_attempt_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_status: Option<String>,
}

impl ManagedWorkUnit {
    pub(crate) fn previous_attempt(
        &self,
        current_attempt: &str,
    ) -> Option<(String, AttemptRecord)> {
        self.attempts
            .iter()
            .filter(|(id, _)| id.as_str() != current_attempt)
            .max_by_key(|(_, record)| record.started_at_ms)
            .map(|(id, record)| (id.clone(), record.clone()))
    }

    pub(crate) fn snapshot(&self) -> ManagedSnapshot {
        ManagedSnapshot {
            session_id: self.session_id.clone(),
            prompt: self.prompt.clone(),
            workspace: self.workspace.clone(),
            project: self.project.clone(),
            preset: self.preset.clone(),
            policy: self.policy.clone(),
            gate: self.gate.clone(),
            gate_approved: self.gate_approved,
            pending: self.pending.clone(),
            last_attempt_id: self
                .attempts
                .iter()
                .max_by_key(|(_, record)| record.started_at_ms)
                .map(|(id, _)| id.clone()),
            last_status: self.attempts.values().max_by_key(|record| record.started_at_ms).and_then(|record| record.outcome.clone()),
        }
    }

    /// 用 flow 快照补齐会话/prompt/策略字段；不覆盖本地 approval grant 与 attempt 记录。
    pub(crate) fn apply_snapshot(&mut self, snapshot: &ManagedSnapshot) -> Result<(), String> {
        if let (Some(local), Some(remote)) = (&self.gate, &snapshot.gate) {
            if local != remote {
                return Err(format!(
                    "本地 gate {} 与 worker_context gate {} 配置冲突",
                    local.id, remote.id
                ));
            }
        }
        if !snapshot.session_id.is_empty() {
            self.session_id = snapshot.session_id.clone();
        }
        if snapshot.prompt.is_some() {
            self.prompt = snapshot.prompt.clone();
        }
        if snapshot.workspace.is_some() {
            self.workspace = snapshot.workspace.clone();
        }
        if snapshot.project.is_some() {
            self.project = snapshot.project.clone();
        }
        if snapshot.preset.is_some() {
            self.preset = snapshot.preset.clone();
        }
        if self.policy.is_none() {
            self.policy = snapshot.policy.clone();
        }
        if snapshot.gate.is_some() {
            self.gate = snapshot.gate.clone();
        }
        self.gate_approved = self.gate_approved || snapshot.gate_approved;
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(crate) struct ManagedStore {
    #[serde(default)]
    pub work_units: std::collections::BTreeMap<String, ManagedWorkUnit>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub(crate) struct ManagedWorkerStatus {
    #[serde(default)]
    pub registered: bool,
    #[serde(default)]
    pub worker_session_id: Option<String>,
    #[serde(default)]
    pub capacity: usize,
    #[serde(default)]
    pub lease_ms: u64,
    #[serde(default)]
    pub heartbeat_ms: u64,
    #[serde(default)]
    pub last_register_error: Option<String>,
    #[serde(default)]
    pub last_claim_error: Option<String>,
    #[serde(default)]
    pub last_finish_error: Option<String>,
    #[serde(default)]
    pub registered_at_ms: Option<u64>,
}

pub(crate) struct ActiveLease {
    pub attempt_id: String,
    pub work_unit_id: String,
    pub lease_id: String,
    pub fence: u64,
    pub expires_at_ms: AtomicU64,
    pub cancel_requested: AtomicBool,
    pub lost: AtomicBool,
}

impl ActiveLease {
    pub(crate) fn new(
        attempt_id: String,
        work_unit_id: String,
        lease_id: String,
        fence: u64,
        expires_at_ms: u64,
    ) -> Self {
        Self {
            attempt_id,
            work_unit_id,
            lease_id,
            fence,
            expires_at_ms: AtomicU64::new(expires_at_ms),
            cancel_requested: AtomicBool::new(false),
            lost: AtomicBool::new(false),
        }
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({
            "attempt_id": self.attempt_id,
            "work_unit_id": self.work_unit_id,
            "lease_id": self.lease_id,
            "fence": self.fence,
            "lease_expires_at_ms": self.expires_at_ms.load(Ordering::Relaxed),
            "cancel_requested": self.cancel_requested.load(Ordering::Relaxed),
            "lost": self.lost.load(Ordering::Relaxed),
        })
    }
}

/// flow worker 的进程内共享状态：本地持久映射 + 注册状态 + 活跃 lease。
pub(crate) struct ManagedRuntime {
    pub(crate) data_dir: PathBuf,
    pub(crate) store: StdMutex<ManagedStore>,
    pub(crate) status: StdMutex<ManagedWorkerStatus>,
    pub(crate) active: StdMutex<HashMap<String, Arc<ActiveLease>>>,
    pub(crate) started: AtomicBool,
    pub(crate) stop: AtomicBool,
    pub(crate) worker: StdMutex<Option<std::thread::JoinHandle<()>>>,
}

impl ManagedRuntime {
    pub(crate) fn load(data_dir: &Path) -> Self {
        let path = data_dir.join("managed-worker.json");
        let store = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|error| {
                log_warn!("managed-worker.json 格式无效，按空处理：{error}");
                ManagedStore::default()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => ManagedStore::default(),
            Err(error) => {
                log_warn!("读取 managed-worker.json 失败：{error}");
                ManagedStore::default()
            }
        };
        Self {
            data_dir: data_dir.to_path_buf(),
            store: StdMutex::new(store),
            status: StdMutex::new(ManagedWorkerStatus::default()),
            active: StdMutex::new(HashMap::new()),
            started: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            worker: StdMutex::new(None),
        }
    }

    pub(crate) fn save_locked(&self, store: &ManagedStore) {
        match serde_json::to_string_pretty(store) {
            Ok(text) => {
                if let Err(error) = write_text_atomic(&self.data_dir.join("managed-worker.json"), &text)
                {
                    log_warn!("保存 managed-worker.json 失败：{error}");
                }
            }
            Err(error) => log_warn!("序列化 managed-worker.json 失败：{error}"),
        }
    }

    /// 在锁内修改一个 WorkUnit 记录并立即落盘。
    pub(crate) fn update_unit<R>(
        &self,
        work_unit_id: &str,
        update: impl FnOnce(&mut ManagedWorkUnit) -> R,
    ) -> R {
        let mut store = self.store.lock().expect("managed store lock poisoned");
        let unit = store.work_units.entry(work_unit_id.to_string()).or_default();
        if unit.created_at_ms == 0 {
            unit.created_at_ms = now_ms();
        }
        let result = update(unit);
        unit.updated_at_ms = now_ms();
        self.save_locked(&store);
        result
    }

    pub(crate) fn unit_snapshot(&self, work_unit_id: &str) -> Option<ManagedWorkUnit> {
        self.store
            .lock()
            .expect("managed store lock poisoned")
            .work_units
            .get(work_unit_id)
            .cloned()
    }

    /// worker 启动或会话失效时：所有仍在 running 的 Attempt 记为 interrupted，不自动重跑。
    pub(crate) fn mark_running_interrupted(&self) -> Vec<(String, String)> {
        let mut store = self.store.lock().expect("managed store lock poisoned");
        let mut marked = Vec::new();
        let now = now_ms();
        for (work_unit_id, unit) in store.work_units.iter_mut() {
            for (attempt_id, record) in unit.attempts.iter_mut() {
                if record.state == "running" {
                    record.state = "interrupted".to_string();
                    record.ended_at_ms = Some(now);
                    marked.push((work_unit_id.clone(), attempt_id.clone()));
                }
            }
        }
        if !marked.is_empty() {
            self.save_locked(&store);
        }
        marked
    }

    pub(crate) fn active_snapshot(&self) -> Vec<Arc<ActiveLease>> {
        self.active
            .lock()
            .expect("managed active lock poisoned")
            .values()
            .cloned()
            .collect()
    }

    pub(crate) fn mark_all_active_lost(&self) {
        for lease in self.active_snapshot() {
            lease.lost.store(true, Ordering::Release);
        }
    }
}
