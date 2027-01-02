// Agent 受管会话判定（只读约束已由 ADR-0217 放开）。

/** 当前会话是否由 flow 托管；只读 sessions_list 已有投影。 */
export function managedSessionInfo(sessions, sessionId) {
  const id = sessionId === null || sessionId === undefined ? "" : String(sessionId);
  if (!id || !Array.isArray(sessions)) return { managed: false, workUnitId: null };
  const row = sessions.find((session) => String(session?.id ?? "") === id);
  return {
    managed: Boolean(row?.managed),
    workUnitId:
      row?.managed_work_unit_id === null || row?.managed_work_unit_id === undefined
        ? null
        : String(row.managed_work_unit_id),
  };
}
