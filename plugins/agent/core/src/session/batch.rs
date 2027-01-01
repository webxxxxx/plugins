use super::*;
use serde_json::json;

impl SessionInner {
    async fn flush_batch_parallel(
        &self,
        in_flight: &mut JoinSet<(usize, ToolRunOutcome)>,
        task_index: &mut HashMap<tokio::task::Id, usize>,
        names: &[Option<String>],
        results: &mut Vec<Option<Value>>,
        tool_refs: &mut Vec<String>,
    ) -> bool {
        while let Some(joined) = in_flight.join_next().await {
            match joined {
                Ok((index, outcome)) => {
                    let name = names.get(index).and_then(|value| value.as_deref()).unwrap_or("");
                    if self.record_batch_outcome(index, name, outcome, results, tool_refs) {
                        return true;
                    }
                }
                Err(error) => {
                    let index = task_index.remove(&error.id()).unwrap_or(0);
                    let name = names.get(index).and_then(|value| value.as_deref()).unwrap_or("");
                    if let Some(slot) = results.get_mut(index) {
                        *slot = Some(batch_sub_item(
                            index,
                            name,
                            false,
                            "failed",
                            format!("子工具任务异常终止：{error}"),
                        ));
                    }
                }
            }
        }
        false
    }

    fn record_batch_outcome(
        &self,
        index: usize,
        name: &str,
        outcome: ToolRunOutcome,
        results: &mut Vec<Option<Value>>,
        tool_refs: &mut Vec<String>,
    ) -> bool {
        let ToolRunOutcome {
            call,
            success,
            kind,
            mut content,
            tool_references,
            cancelled,
            ..
        } = outcome;
        if cancelled {
            return true;
        }
        if success && call.name == "Skill" {
            if let Some(skill) = skill_name_from_call(&call) {
                let mut loaded = self
                    .loaded_skills
                    .lock()
                    .expect("loaded skills lock poisoned");
                if loaded.iter().any(|existing| existing == &skill) {
                    content = format!(
                        "技能 {skill} 已在当前会话加载，无需重复读取正文；如需技能资源请按技能目录路径读取，或等待压缩后的活跃状态重挂。"
                    );
                } else {
                    loaded.push(skill);
                }
            }
        }
        for reference in tool_references {
            if !tool_refs.contains(&reference) {
                tool_refs.push(reference);
            }
        }
        if let Some(slot) = results.get_mut(index) {
            *slot = Some(batch_sub_item(index, name, success, kind, content));
        }
        false
    }

    pub(super) async fn run_batch_tool_call(
        &self,
        _index: usize,
        call: ToolCall,
        turn_id: TurnId,
        cancel: &CancelToken,
        tx: &mpsc::Sender<AgentEvent>,
    ) -> ToolRunOutcome {
        let started = std::time::Instant::now();
        let parsed: Value = match serde_json::from_str(&call.arguments) {
            Ok(value) => value,
            Err(error) => {
                return ToolRunOutcome::immediate(
                    call,
                    false,
                    "invalid_arguments",
                    format!("batch 参数解析失败：{error}"),
                );
            }
        };
        let Some(calls) = parsed.get("calls").and_then(Value::as_array) else {
            return ToolRunOutcome::immediate(
                call,
                false,
                "invalid_arguments",
                "batch 需要 calls 数组".to_string(),
            );
        };
        if calls.is_empty() || calls.len() > BATCH_MAX_CALLS {
            return ToolRunOutcome::immediate(
                call,
                false,
                "invalid_arguments",
                format!("batch 需要 1..={BATCH_MAX_CALLS} 个子调用"),
            );
        }
        let count = calls.len();
        let mut names: Vec<Option<String>> = Vec::with_capacity(count);
        let mut args_texts: Vec<Option<String>> = Vec::with_capacity(count);
        let mut results: Vec<Option<Value>> = vec![None; count];
        for (sub_index, item) in calls.iter().enumerate() {
            let Some(object) = item.as_object() else {
                names.push(None);
                args_texts.push(None);
                results[sub_index] = Some(batch_sub_item(
                    sub_index,
                    "",
                    false,
                    "invalid_arguments",
                    "batch 子调用必须是对象".to_string(),
                ));
                continue;
            };
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if name.is_empty() {
                names.push(None);
                args_texts.push(None);
                results[sub_index] = Some(batch_sub_item(
                    sub_index,
                    "",
                    false,
                    "invalid_arguments",
                    "batch 子调用缺少 name".to_string(),
                ));
                continue;
            }
            if name == "batch" {
                names.push(Some(name.clone()));
                args_texts.push(None);
                results[sub_index] = Some(batch_sub_item(
                    sub_index,
                    &name,
                    false,
                    "forbidden",
                    "batch 不能嵌套 batch".to_string(),
                ));
                continue;
            }
            let value = object.get("arguments").cloned().unwrap_or(json!({}));
            let args_text = match value {
                Value::String(text) => text,
                other => other.to_string(),
            };
            names.push(Some(name));
            args_texts.push(Some(args_text));
        }
        let mut tool_refs: Vec<String> = Vec::new();
        let mut in_flight: JoinSet<(usize, ToolRunOutcome)> = JoinSet::new();
        let mut task_index: HashMap<tokio::task::Id, usize> = HashMap::new();
        for sub_index in 0..count {
            if results[sub_index].is_some() {
                continue;
            }
            let name = names[sub_index].clone().unwrap_or_default();
            let synthetic = ToolCall::new(
                format!("{}:batch:{}", call.id, sub_index),
                name.clone(),
                args_texts[sub_index]
                    .clone()
                    .unwrap_or_else(|| "{}".to_string()),
            );
            let (resolved_synthetic, tool, arguments, permission, concurrency_safe) =
                match self.resolve_tool_call(&synthetic) {
                    ResolvedToolCall::Ready {
                        call,
                        tool,
                        arguments,
                        permission,
                        concurrency_safe,
                    } => (call, tool, arguments, permission, concurrency_safe),
                    ResolvedToolCall::Outcome {
                        success,
                        kind,
                        content,
                    } => {
                        results[sub_index] =
                            Some(batch_sub_item(sub_index, &name, success, kind, content));
                        continue;
                    }
                };
            let parallel_read = permission == ToolPermission::ReadOnly && concurrency_safe;
            if parallel_read {
                match batch_authorize_outcome(
                    sub_index,
                    &name,
                    self.authorize_tool_call(
                        turn_id,
                        &resolved_synthetic,
                        permission,
                        &arguments,
                        cancel,
                    )
                    .await,
                ) {
                    BatchAuthorize::Allowed => {
                        let context = self.build_tool_context(cancel.clone(), tx);
                        let abort = in_flight.spawn(run_tool_call_managed(
                            sub_index,
                            resolved_synthetic,
                            tool,
                            arguments,
                            context,
                            cancel.clone(),
                            Arc::clone(&self.deps.job_manager),
                            self.deps.tool_wait_ms,
                        ));
                        task_index.insert(abort.id(), sub_index);
                    }
                    BatchAuthorize::Failed(item) => results[sub_index] = Some(item),
                    BatchAuthorize::Cancelled => {
                        return ToolRunOutcome::cancelled(
                            call,
                            started.elapsed().as_millis() as u64,
                        );
                    }
                    BatchAuthorize::Deferred => return ToolRunOutcome::deferred(call),
                }
                continue;
            }
            if self
                .flush_batch_parallel(
                    &mut in_flight,
                    &mut task_index,
                    &names,
                    &mut results,
                    &mut tool_refs,
                )
                .await
            {
                return ToolRunOutcome::cancelled(call, started.elapsed().as_millis() as u64);
            }
            match batch_authorize_outcome(
                sub_index,
                &name,
                self.authorize_tool_call(
                    turn_id,
                    &resolved_synthetic,
                    permission,
                    &arguments,
                    cancel,
                )
                .await,
            ) {
                BatchAuthorize::Allowed => {
                    let context = self.build_tool_context(cancel.clone(), tx);
                    let (_, outcome) = run_tool_call_managed(
                        sub_index,
                        resolved_synthetic,
                        tool,
                        arguments,
                        context,
                        cancel.clone(),
                        Arc::clone(&self.deps.job_manager),
                        self.deps.tool_wait_ms,
                    )
                    .await;
                    if self.record_batch_outcome(
                        sub_index,
                        &name,
                        outcome,
                        &mut results,
                        &mut tool_refs,
                    ) {
                        return ToolRunOutcome::cancelled(
                            call,
                            started.elapsed().as_millis() as u64,
                        );
                    }
                }
                BatchAuthorize::Failed(item) => results[sub_index] = Some(item),
                BatchAuthorize::Cancelled => {
                    return ToolRunOutcome::cancelled(call, started.elapsed().as_millis() as u64);
                }
                BatchAuthorize::Deferred => return ToolRunOutcome::deferred(call),
            }
        }
        if self
            .flush_batch_parallel(
                &mut in_flight,
                &mut task_index,
                &names,
                &mut results,
                &mut tool_refs,
            )
            .await
        {
            return ToolRunOutcome::cancelled(call, started.elapsed().as_millis() as u64);
        }
        let items: Vec<Value> = results
            .into_iter()
            .enumerate()
            .map(|(sub_index, item)| {
                item.unwrap_or_else(|| {
                    batch_sub_item(
                        sub_index,
                        names.get(sub_index).and_then(|value| value.as_deref()).unwrap_or(""),
                        false,
                        "not_run",
                        "子调用未执行".to_string(),
                    )
                })
            })
            .collect();
        let spill = if self.context_policy().spill_enabled {
            self.spill.clone()
        } else {
            None
        };
        let mut total = 0usize;
        let mut any_truncated = false;
        let mut final_items: Vec<Value> = Vec::with_capacity(items.len());
        for (index, mut item) in items.into_iter().enumerate() {
            let field = if item.get("content").is_some() {
                "content"
            } else {
                "error"
            };
            let text = item.get(field).and_then(Value::as_str).unwrap_or("").to_string();
            let original_chars = text.chars().count();
            let remaining = BATCH_TOTAL_PREVIEW_CHARS.saturating_sub(total);
            if original_chars > BATCH_PER_RESULT_PREVIEW_CHARS || original_chars > remaining {
                any_truncated = true;
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_string();
                let label = format!("batch-{}-{}-{}", call.id, index + 1, name);
                let spill_result = match &spill {
                    Some(store) => store
                        .write_text(&label, &text)
                        .await
                        .map_err(|error| format!("写入 spill 失败：{error}")),
                    None => Err("当前会话未启用或未配置 spill 存储".to_string()),
                };
                let marker = batch_spill_marker(
                    original_chars,
                    spill_result.as_ref().ok(),
                    spill_result.as_ref().err().map(String::as_str),
                );
                let marker_chars = marker.chars().count();
                let preview_budget =
                    BATCH_PER_RESULT_PREVIEW_CHARS.min(remaining).saturating_sub(marker_chars);
                let preview_chars = preview_budget.min(original_chars);
                let preview: String = text.chars().take(preview_chars).collect();
                let final_text = if preview.is_empty() {
                    marker
                } else {
                    format!("{preview}\n\n{marker}")
                };
                total += final_text.chars().count();
                item[field] = json!(final_text);
                item["truncated"] = json!(true);
                item["original_chars"] = json!(original_chars);
                item["preview_chars"] = json!(preview_chars);
                match &spill_result {
                    Ok(file) => {
                        item["spill_path"] = json!(file.path.to_string_lossy());
                        if file.truncated {
                            item["spill_truncated"] = json!(true);
                        }
                    }
                    Err(error) => {
                        item["spill_error"] = json!(error);
                    }
                }
            } else {
                total += original_chars;
            }
            final_items.push(item);
        }
        let content = serde_json::to_string(&json!({
            "calls": final_items,
            "truncated": any_truncated
        }))
        .unwrap_or_else(|error| format!("batch 结果序列化失败：{error}"));
        ToolRunOutcome {
            call,
            success: true,
            is_error: false,
            kind: "ok",
            content,
            tool_references: tool_refs,
            duration_ms: started.elapsed().as_millis() as u64,
            cancelled: false,
        }
    }
}

enum BatchAuthorize {
    Allowed,
    Cancelled,
    Deferred,
    Failed(Value),
}

fn batch_authorize_outcome(
    sub_index: usize,
    name: &str,
    outcome: PolicyOutcome,
) -> BatchAuthorize {
    match outcome {
        PolicyOutcome::Allowed => BatchAuthorize::Allowed,
        PolicyOutcome::Cancelled => BatchAuthorize::Cancelled,
        PolicyOutcome::ApprovalDeferred => BatchAuthorize::Deferred,
        PolicyOutcome::Early { kind, content } => BatchAuthorize::Failed(batch_sub_item(
            sub_index, name, false, kind, content,
        )),
        PolicyOutcome::ApprovalDenied => BatchAuthorize::Failed(batch_sub_item(
            sub_index,
            name,
            false,
            "denied",
            "审批被拒绝".to_string(),
        )),
        PolicyOutcome::ApprovalHandlerMissing => BatchAuthorize::Failed(batch_sub_item(
            sub_index,
            name,
            false,
            "approval_handler_missing",
            "缺少审批处理器".to_string(),
        )),
        PolicyOutcome::StoreError(error) => BatchAuthorize::Failed(batch_sub_item(
            sub_index,
            name,
            false,
            "store_error",
            format!("记录审批/审计失败：{error}"),
        )),
    }
}

const BATCH_MAX_CALLS: usize = 10;
const BATCH_PER_RESULT_PREVIEW_CHARS: usize = 8 * 1024;
const BATCH_TOTAL_PREVIEW_CHARS: usize = 32 * 1024;

/// 子结果被截断时的明确恢复标记：完整内容在 spill 路径，或说明为何未保存。
fn batch_spill_marker(
    original_chars: usize,
    spilled: Option<&crate::spill::SpillFile>,
    spill_error: Option<&str>,
) -> String {
    match spilled {
        Some(file) => {
            let mut marker = format!(
                "[... batch 子结果已截断：原文 {original_chars} 字符；完整内容保存到: {} ...]",
                file.path.display()
            );
            if file.truncated {
                marker.push_str("\n[... spill 文件达到单文件字节上限，保存内容也不完整 ...]");
            }
            marker.push_str(
                "\n[... 使用 read_file 的 offset/limit（长单行用 byte_offset/byte_limit）或 grep 读取该文件以恢复省略内容；省略部分不可猜测 ...]",
            );
            marker
        }
        None => format!(
            "[... batch 子结果已截断：原文 {original_chars} 字符；未保存完整内容（{}）...]\n[... 请缩小查询范围或单独调用该工具；省略部分不可猜测 ...]",
            spill_error.unwrap_or("spill 不可用")
        ),
    }
}

fn batch_sub_item(
    index: usize,
    name: &str,
    success: bool,
    kind: &str,
    content: String,
) -> Value {
    if success {
        json!({
            "index": index,
            "name": name,
            "ok": true,
            "content": content
        })
    } else {
        json!({
            "index": index,
            "name": name,
            "ok": false,
            "error": content,
            "kind": kind
        })
    }
}
