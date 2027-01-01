// Agent 受管会话的只读判定与 WebXUI Flow 待办跳转（ADR-0189）。

export const MANAGED_SEND_ERROR = "该会话由 flow 托管，请到 Flow 待办处理问题、审批与恢复";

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
export function flowRequestsTodoUrl(tokenResponse, origin, workspace = "") {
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
  if (typeof workspace === "string" && workspace.trim()) {
    target.searchParams.set("workspace", workspace.trim());
  }
  target.hash = "";
  return target.toString();
}

/**
 * 打开 WebXUI 工作台的 Flow 待办；依赖由 agent.js 注入，便于独立测试。
 * 先同步占窗口，避免等待 token 时被浏览器弹窗拦截。
 */
export async function openFlowRequestsTodo({
  ui,
  showToast,
  location,
  window: browserWindow,
  workspace = "",
}) {
  const popup = browserWindow.open("", "_blank");
  try {
    const info = await ui.hostRequest("/api/v1/plugins/webxui/ui-token", { method: "POST" });
    const url = flowRequestsTodoUrl(info, location.origin, workspace);
    if (popup) {
      popup.opener = null;
      popup.location.href = url;
    } else {
      browserWindow.open(url, "_blank", "noopener,noreferrer");
    }
  } catch (error) {
    try {
      popup?.close();
    } catch {
      // 弹窗已关闭时忽略。
    }
    showToast(`打开 Flow 待办失败：${error.message ?? error}`, 6000, { tone: "error" });
  }
}
