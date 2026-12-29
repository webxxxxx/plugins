use super::*;

impl SessionInner {
    /// 压缩无收益时的统一跳过/提示分支；返回 `Some` 表示跳过本次摘要。
    pub(super) async fn skip_unprofitable_compaction(
        &self,
        turn_id: TurnId,
        tx: &mpsc::Sender<AgentEvent>,
        policy: ContextPolicy,
        trigger: CompactionTrigger,
        old_messages: &[Message],
        tokens_before: u64,
    ) -> Option<ToolLoopControl> {
        if old_messages.is_empty()
            || (trigger == CompactionTrigger::Pressure
                && old_messages
                    .iter()
                    .all(|message| message.role == Role::System))
        {
            if trigger == CompactionTrigger::Pressure && policy.profitable_compaction_guard {
                let detail = "上下文已达到压缩阈值，但当前没有可压缩的历史消息；压缩无收益，已跳过并保留现有上下文。建议新建会话继续。";
                if let Err(error) = self
                    .advise_new_session(turn_id, tx, detail, tokens_before)
                    .await
                {
                    send_store_error(tx, turn_id, error).await;
                    return Some(ToolLoopControl::Stop);
                }
            }
            return Some(ToolLoopControl::Continue);
        }
        if trigger != CompactionTrigger::Overflow
            && policy.min_reclaim_tokens > 0
            && estimate_context_tokens(old_messages) <= policy.min_reclaim_tokens
        {
            // 即使把旧消息全部压成空摘要也达不到最小回收量，直接保留稳定前缀。
            if trigger == CompactionTrigger::Pressure && policy.profitable_compaction_guard {
                let detail = format!(
                    "上下文已达到压缩阈值，但预计摘要回收低于最小收益阈值 {} tokens；压缩会打断提示缓存却收益不足，已跳过。建议新建会话继续。",
                    policy.min_reclaim_tokens
                );
                if let Err(error) = self
                    .advise_new_session(turn_id, tx, &detail, tokens_before)
                    .await
                {
                    send_store_error(tx, turn_id, error).await;
                    return Some(ToolLoopControl::Stop);
                }
            }
            return Some(ToolLoopControl::Continue);
        }
        None
    }
}
