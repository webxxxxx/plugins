use super::*;

impl ApprovalBridge {
    pub(super) fn new(auto_approve: bool, timeout: Duration) -> Self {
        Self {
            pending: StdMutex::new(HashMap::new()),
            auto_approve: AtomicBool::new(auto_approve),
            timeout_secs: AtomicU64::new(timeout.as_secs().max(1)),
            policies: StdMutex::new(HashMap::new()),
            remembered: StdMutex::new(HashMap::new()),
            notifier: StdMutex::new(None),
        }
    }

    /// 审批事件通知（WebXUI 审批桥）；失败不能影响 agent 审批本身。
    pub(super) fn set_notifier(&self, notifier: Arc<dyn Fn(&str, Value) + Send + Sync>) {
        *self
            .notifier
            .lock()
            .expect("approval notifier lock poisoned") = Some(notifier);
    }

    pub(super) fn notify(&self, event: &str, payload: Value) {
        let notifier = self
            .notifier
            .lock()
            .expect("approval notifier lock poisoned")
            .clone();
        if let Some(notifier) = notifier {
            notifier(event, payload);
        }
    }

    pub(super) fn set_session_policy(&self, session_id: SessionId, policy: SessionPolicy) {
        self.policies
            .lock()
            .expect("approval policy lock poisoned")
            .insert(session_id, policy);
    }

    pub(super) fn remove_session_policy(&self, session_id: SessionId) {
        self.policies
            .lock()
            .expect("approval policy lock poisoned")
            .remove(&session_id);
        self.remembered
            .lock()
            .expect("approval memory lock poisoned")
            .remove(&session_id);
    }

    pub(super) fn remember_key(request: &PendingApproval) -> String {
        if request.tool_name == "tools_call" {
            request
                .arguments
                .get("name")
                .and_then(Value::as_str)
                .map(|target| format!("tools_call:{}", target.trim()))
                .unwrap_or_else(|| "tools_call:".to_string())
        } else {
            request.tool_name.clone()
        }
    }

    pub(super) fn find_pending_key(
        &self,
        session_id: Option<SessionId>,
        tool_call_id: &str,
    ) -> Result<ApprovalKey, String> {
        let pending = self.pending.lock().expect("approval lock poisoned");
        if let Some(session_id) = session_id {
            let key = (session_id, tool_call_id.to_string());
            if pending.contains_key(&key) {
                return Ok(key);
            }
            return Err(format!("没有待处理的审批：{tool_call_id}"));
        }
        let mut matches = pending
            .keys()
            .filter(|(_, id)| id == tool_call_id)
            .cloned();
        let Some(first) = matches.next() else {
            return Err(format!("没有待处理的审批：{tool_call_id}"));
        };
        if matches.next().is_some() {
            return Err(format!(
                "存在多个同名待审批调用，请提供 session_id：{tool_call_id}"
            ));
        }
        Ok(first)
    }

    pub(super) fn remember_tool(&self, session_id: SessionId, tool_name: &str) {
        self.remembered
            .lock()
            .expect("approval memory lock poisoned")
            .entry(session_id)
            .or_default()
            .insert(tool_name.to_string());
    }

    pub(super) fn pending_remember_target(
        &self,
        key: &ApprovalKey,
    ) -> Option<(ApprovalKey, String)> {
        let pending = self.pending.lock().expect("approval lock poisoned");
        let entry = pending.get(key)?;
        let session_id = entry
            .request
            .root_session_id
            .unwrap_or(entry.request.session_id);
        Some(((session_id, key.1.clone()), Self::remember_key(&entry.request)))
    }

    pub(super) fn take_pending(&self, key: &ApprovalKey) -> Option<PendingApprovalEntry> {
        self.pending
            .lock()
            .expect("approval lock poisoned")
            .remove(key)
    }

    pub(super) fn set_remembered(&self, session_id: SessionId, tools: &[String]) {
        let mut remembered = self
            .remembered
            .lock()
            .expect("approval memory lock poisoned");
        if tools.is_empty() {
            remembered.remove(&session_id);
        } else {
            remembered.insert(session_id, tools.iter().cloned().collect());
        }
    }

    pub(super) fn set_policy(&self, auto_approve: bool, timeout: Duration) {
        self.auto_approve.store(auto_approve, Ordering::Relaxed);
        self.timeout_secs
            .store(timeout.as_secs().max(1), Ordering::Relaxed);
    }

    pub(super) fn clear_pending_for_session(&self, session_id: SessionId) {
        self.pending
            .lock()
            .expect("approval lock poisoned")
            .retain(|_, entry| {
                entry.request.session_id != session_id
                    && entry.request.root_session_id != Some(session_id)
            });
    }

    pub(super) fn pending_for_session(&self, session_id: SessionId) -> Vec<Value> {
        let pending = self.pending.lock().expect("approval lock poisoned");
        let mut items: Vec<Value> = pending
            .values()
            .filter(|entry| {
                entry.request.session_id == session_id
                    || entry.request.root_session_id == Some(session_id)
            })
            .map(|entry| {
                json!({
                    "session_id": entry
                        .request
                        .root_session_id
                        .unwrap_or(entry.request.session_id)
                        .to_string(),
                    "tool_call_id": entry.request.tool_call_id,
                    "tool_name": entry.request.tool_name,
                    "arguments": entry.request.arguments,
                    "requires_write": entry.request.requires_write,
                    "permission": entry.request.permission,
                })
            })
            .collect();
        items.sort_by(|left, right| {
            left["tool_call_id"]
                .as_str()
                .unwrap_or("")
                .cmp(right["tool_call_id"].as_str().unwrap_or(""))
        });
        items
    }
}


#[async_trait]
impl ApprovalHandler for ApprovalBridge {
    fn allows_outside_workspace(
        &self,
        session_id: SessionId,
        root_session_id: Option<SessionId>,
    ) -> bool {
        let policies = self
            .policies
            .lock()
            .expect("approval policy lock poisoned");
        let policy = policies.get(&session_id).or_else(|| {
            root_session_id.and_then(|root| policies.get(&root))
        });
        policy.and_then(|policy| policy.mode.as_deref()) == Some("full_access")
    }

    fn is_read_only(
        &self,
        session_id: SessionId,
        root_session_id: Option<SessionId>,
    ) -> bool {
        let policies = self
            .policies
            .lock()
            .expect("approval policy lock poisoned");
        let policy = policies.get(&session_id).or_else(|| {
            root_session_id.and_then(|root| policies.get(&root))
        });
        policy.and_then(|policy| policy.mode.as_deref()) == Some("read_only")
    }

    async fn decide(&self, request: ApprovalRequest) -> ApprovalDecision {
        let policy = {
            let policies = self.policies.lock().expect("approval policy lock poisoned");
            policies
                .get(&request.session_id)
                .or_else(|| {
                    request
                        .root_session_id
                        .and_then(|root| policies.get(&root))
                })
                .cloned()
        };
        let session_auto = policy.as_ref().and_then(|policy| policy.auto_approve);
        let session_mode = policy.as_ref().and_then(|policy| policy.mode.clone());
        if session_mode.as_deref() == Some("read_only") && request.requires_write {
            return ApprovalDecision::Deny;
        }
        if session_mode.as_deref() == Some("full_access") {
            return ApprovalDecision::Approve;
        }
        let remembered_key = if request.tool_name == "tools_call" {
            request
                .arguments
                .get("name")
                .and_then(Value::as_str)
                .map(|target| format!("tools_call:{}", target.trim()))
                .unwrap_or_else(|| "tools_call:".to_string())
        } else {
            request.tool_name.clone()
        };
        let remembered = {
            let remembered = self
                .remembered
                .lock()
                .expect("approval memory lock poisoned");
            remembered
                .get(&request.session_id)
                .or_else(|| {
                    request
                        .root_session_id
                        .and_then(|root| remembered.get(&root))
                })
                .is_some_and(|tools| tools.contains(&remembered_key))
        };
        if remembered {
            return ApprovalDecision::Approve;
        }
        let auto_approve =
            session_auto.unwrap_or_else(|| self.auto_approve.load(Ordering::Relaxed));
        if auto_approve {
            return ApprovalDecision::Approve;
        }
        let tool_call_id = request.tool_call_id.clone();
        let display_session_id = request.root_session_id.unwrap_or(request.session_id);
        let session_id = display_session_id.to_string();
        let (sender, receiver) = oneshot::channel();
        let key: ApprovalKey = (display_session_id, tool_call_id.clone());
        self.pending
            .lock()
            .expect("approval lock poisoned")
            .insert(
                key.clone(),
                PendingApprovalEntry {
                    sender,
                    request: PendingApproval {
                        session_id: request.session_id,
                        root_session_id: request.root_session_id,
                        tool_call_id: request.tool_call_id.clone(),
                        tool_name: request.tool_name.clone(),
                        arguments: request.arguments.clone(),
                        requires_write: request.requires_write,
                        permission: request.permission,
                    },
                },
            );
        emit(
            "notifications/message",
            json!({
                "type": "approval_request",
                "session_id": session_id,
                "request": {
                    "tool_call_id": request.tool_call_id,
                    "tool_name": request.tool_name,
                    "arguments": request.arguments,
                    "requires_write": request.requires_write,
                    "permission": request.permission,
                },
            }),
        );
        self.notify(
            "requested",
            json!({
                "session_id": session_id,
                "tool_call_id": request.tool_call_id,
                "tool_name": request.tool_name,
                "arguments": request.arguments,
                "requires_write": request.requires_write,
                "permission": request.permission,
            }),
        );
        let timeout = Duration::from_secs(self.timeout_secs.load(Ordering::Relaxed).max(1));
        match tokio::time::timeout(timeout, receiver).await {
            Ok(Ok(decision)) => decision,
            Ok(Err(_)) => ApprovalDecision::Deny,
            Err(_) => {
                self.pending
                    .lock()
                    .expect("approval lock poisoned")
                    .remove(&key);
                emit(
                    "notifications/message",
                    json!({
                        "type": "approval_timeout",
                        "session_id": session_id,
                        "tool_call_id": tool_call_id,
                    }),
                );
                self.notify(
                    "resolved",
                    json!({
                        "session_id": session_id,
                        "tool_call_id": tool_call_id,
                        "decision": "deny",
                        "reason": "timeout",
                    }),
                );
                ApprovalDecision::Deny
            }
        }
    }
}
