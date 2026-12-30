// 会话 state 事件与子代理状态展示：从 agent.js 抽出的纯状态处理，便于独立测试。

export function subagentStatusTone(status) {
  if (status === 'failed') return 'failed';
  if (status === 'interrupted') return 'interrupted';
  if (status === 'running') return 'running';
  if (status === 'done') return 'done';
  return '';
}

export function subagentStatusLabel(status) {
  if (status === 'failed') return '失败';
  if (status === 'interrupted') return '已中断';
  if (status === 'running') return '运行中';
  if (status === 'done') return '已完成';
  return '';
}

export function applySessionState(
  params,
  { view, saveUnreadSessionSets, renderSessions, updateChrome, refreshHeaderData },
) {
  const running = Boolean(params.running);
  const sid = params.session_id ? String(params.session_id) : '';
  if (params.session_id && sid !== String(view.sessionId ?? '')) {
    if (running) {
      view.sessionRunningStates.set(sid, true);
      view.unreadDoneSessions.delete(sid);
      view.unreadInterruptedSessions.delete(sid);
      view.unreadFailedSessions.delete(sid);
      saveUnreadSessionSets();
      const background = view.sessions?.find((session) => String(session.id) === sid);
      if (background) background.running = true;
      renderSessions();
    }
    return;
  }
  view.running = running;
  if (running && sid) view.sessionRunningStates.set(sid, true);
  const active = view.sessions?.find((session) => String(session.id) === String(view.sessionId ?? ''));
  if (active) active.running = running;
  if (!view.running) view.turnStartedAt = null;
  else {
    const started = Number(params.turn_started_at_ms);
    if (Number.isFinite(started) && started > 0) view.turnStartedAt = started;
    else if (!view.turnStartedAt) view.turnStartedAt = Date.now();
  }
  updateChrome();
  if (Array.isArray(params.user_prompts)) view.userPrompts = params.user_prompts;
  if (Array.isArray(params.user_attachments)) view.userAttachments = params.user_attachments;
  if (Array.isArray(params.user_message_times)) view.userTimes = params.user_message_times;
  if (params.last_user_at !== undefined) view.lastUserAt = params.last_user_at;
  if (params.session_id && String(params.session_id) === String(view.sessionId ?? '')) {
    refreshHeaderData?.();
  }
}

export function handleSessionPushEvent(
  event,
  { view, applyContextUsage, refreshHeaderData, loadChildSession },
) {
  if (!event) return false;
  if (event.type === 'subagent_progress') {
    if (
      event.session_id &&
      view.childTabs?.some((tab) => tab.id === event.session_id)
    ) {
      void loadChildSession(event.session_id);
    }
    return true;
  }
  if (event.type === 'context_usage') {
    if (event.session_id === view.sessionId) applyContextUsage(event);
    return true;
  }
  if (event.type === 'job_changed') {
    if (!event.session_id || event.session_id === view.sessionId) {
      refreshHeaderData();
    }
    return true;
  }
  return false;
}
