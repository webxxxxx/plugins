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
  return '';
}

export function applySessionState(params, { view, saveUnreadSessionSets, renderSessions, updateChrome }) {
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
}
