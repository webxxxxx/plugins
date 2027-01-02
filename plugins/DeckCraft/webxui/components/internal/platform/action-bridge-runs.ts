/** 工作流 run 控制面：路径拼接与 pause/continue/cancel 的动作桥辅助。 */
import type { HttpClient } from "../../../shared/http";
import { acceptedResult, type RunAccepted } from "./action-bridge-response";
import { guardAction } from "./action-bridge-error";
import { nonEmptyText } from "./action-bridge-args";

export function runPath(runId: string, action: string): string {
  return `/api/v1/runs/${encodeURIComponent(runId)}/${action}`;
}

export function controlRun(
  client: HttpClient,
  action: "pause" | "continue",
  fn: string,
  runId: string,
): Promise<RunAccepted> {
  return guardAction(fn, async () => {
    const id = nonEmptyText(runId, "runId", fn);
    const response = await client.request(runPath(id, action), { method: "POST", body: {} });
    return acceptedResult(response, id, fn);
  });
}

export function cancelRun(
  client: HttpClient,
  runId: string,
  reason?: string,
): Promise<RunAccepted> {
  return guardAction("run.cancel", async () => {
    const id = nonEmptyText(runId, "runId", "run.cancel");
    const query = reason === undefined || reason === "" ? "" : `?reason=${encodeURIComponent(reason)}`;
    const response = await client.request(`${runPath(id, "cancel")}${query}`, {
      method: "POST",
      body: {},
    });
    return acceptedResult(response, id, "run.cancel");
  });
}
