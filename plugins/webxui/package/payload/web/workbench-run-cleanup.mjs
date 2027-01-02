// 删除复杂项目前清理关联 flow run：终态直接删，活跃 run 先取消并等待终态。

export const TERMINAL_RUN_STATUSES = new Set(["succeeded", "failed", "cancelled"]);

function messageOf(error) {
  return error instanceof Error ? error.message : String(error ?? "未知错误");
}

export function httpStatusOf(error) {
  const match = /HTTP\s+(\d{3})/.exec(messageOf(error));
  if (match) return Number(match[1]);
  const status = Number(error?.status ?? 0);
  return Number.isFinite(status) ? status : 0;
}

function isNotFound(error) {
  return httpStatusOf(error) === 404;
}

function defaultSleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

export async function deleteProjectWithAgentRetry({
  invokeDelete,
  sleep = defaultSleep,
  attempts = 20,
  delayMs = 500,
} = {}) {
  if (typeof invokeDelete !== "function") {
    throw new Error("deleteProjectWithAgentRetry 需要 invokeDelete");
  }
  const limit = Math.max(1, Number(attempts) || 1);
  for (let attempt = 0; ; attempt += 1) {
    try {
      return await invokeDelete();
    } catch (error) {
      const message = messageOf(error);
      if (attempt + 1 < limit && message.includes("Agent 会话仍在运行")) {
        await sleep(delayMs);
        continue;
      }
      throw error;
    }
  }
}

export async function deleteProjectFlowRuns({
  runIds,
  hostRequest,
  sleep = defaultSleep,
  now = () => Date.now(),
  timeoutMs = 30000,
  pollMs = 500,
} = {}) {
  if (typeof hostRequest !== "function") {
    throw new Error("deleteProjectFlowRuns 需要 hostRequest");
  }
  const deleted = [];
  const cancelled = [];
  const failed = [];
  const unique = [
    ...new Set(
      (Array.isArray(runIds) ? runIds : []).map((id) => String(id ?? "")).filter(Boolean),
    ),
  ];
  for (const runId of unique) {
    const path = `/api/v1/runs/${encodeURIComponent(runId)}`;
    let status = "";
    try {
      const view = await hostRequest(path, { method: "GET" });
      status = String(view?.status ?? "");
    } catch (error) {
      if (isNotFound(error)) {
        deleted.push(runId);
        continue;
      }
      failed.push({ runId, error: messageOf(error) });
      continue;
    }
    if (!TERMINAL_RUN_STATUSES.has(status)) {
      let cancelError = "";
      try {
        await hostRequest(
          `${path}/cancel?reason=${encodeURIComponent("删除 WebXUI 项目")}`,
          {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: "{}",
          },
        );
        cancelled.push(runId);
      } catch (error) {
        if (isNotFound(error)) {
          deleted.push(runId);
          continue;
        }
        cancelError = messageOf(error);
      }
      const deadline = now() + timeoutMs;
      let terminal = false;
      let gone = false;
      for (;;) {
        try {
          const view = await hostRequest(path, { method: "GET" });
          status = String(view?.status ?? "");
          if (TERMINAL_RUN_STATUSES.has(status)) {
            terminal = true;
            break;
          }
        } catch (error) {
          if (isNotFound(error)) {
            gone = true;
            break;
          }
          cancelError = messageOf(error);
        }
        if (now() >= deadline) break;
        await sleep(pollMs);
      }
      if (gone) {
        deleted.push(runId);
        continue;
      }
      if (!terminal) {
        failed.push({
          runId,
          error: cancelError || `取消等待超时（当前状态：${status || "未知"}）`,
        });
        continue;
      }
    }
    try {
      await hostRequest(path, { method: "DELETE" });
      deleted.push(runId);
    } catch (error) {
      if (isNotFound(error)) deleted.push(runId);
      else failed.push({ runId, error: messageOf(error) });
    }
  }
  return { deleted, cancelled, failed };
}
