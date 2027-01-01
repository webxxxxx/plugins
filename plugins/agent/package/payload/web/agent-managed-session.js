// Agent 受管会话的只读判定与 WebXUI Flow 待办跳转（ADR-0189）。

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

/**
 * 由 `POST /api/v1/plugins/webxui/ui-token` 的响应构造工作台待办地址。
 * 只接受同源 `/plugin-ui/webxui/<token>/`，避免把宿主响应当成任意跳转。
 */
export function flowRequestsTodoUrl(tokenResponse, origin) {
  const raw = tokenResponse?.url;
  if (typeof raw !== "string" || !raw.trim()) {
    throw new Error("宿主没有返回 WebXUI 页面地址");
  }
  const base = new URL(origin);
  const target = new URL(raw, base);
  if (
    target.origin !== base.origin ||
    !target.pathname.startsWith("/plugin-ui/webxui/") ||
    target.pathname === "/plugin-ui/webxui/"
  ) {
    throw new Error("宿主返回的 WebXUI 地址无效");
  }
  target.pathname = `${target.pathname.replace(/\/+$/, "")}/workbench.html`;
  target.search = "todo=1";
  target.hash = "";
  return target.toString();
}
