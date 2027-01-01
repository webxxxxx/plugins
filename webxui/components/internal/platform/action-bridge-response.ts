/**
 * svcd 202/200 响应的归一化：run_id 与 accepted 字段兼容 snake/camel。
 */
import { isRecord } from "../../../shared/json";
import { ActionBridgeError } from "./action-bridge-error";

export interface FlowStartResult {
  readonly runId: string;
}

export interface RunAccepted {
  readonly runId: string;
  readonly accepted: boolean;
  /**
   * 重复 wait_id 的幂等响应是 200 + 当前 RunView（而不是 202 accepted）：
   * 带上它让运行 UI 立刻追到当前视图。
   */
  readonly view?: Record<string, unknown>;
}

export function acceptedResult(response: unknown, fallbackRunId: string, fn: string): RunAccepted {
  if (!isRecord(response)) {
    throw new ActionBridgeError({
      code: "invalid_response",
      message: "服务端返回的不是对象",
      functionName: fn,
    });
  }
  const runId =
    (typeof response["run_id"] === "string" && response["run_id"] !== ""
      ? response["run_id"]
      : undefined) ??
    (typeof response["runId"] === "string" && response["runId"] !== ""
      ? response["runId"]
      : undefined) ??
    fallbackRunId;
  const view =
    typeof response["status"] === "string" && typeof response["run_id"] === "string"
      ? response
      : undefined;
  return {
    runId,
    accepted: response["accepted"] !== false,
    ...(view === undefined ? {} : { view }),
  };
}

export function startResult(response: unknown, fn: string): FlowStartResult {
  if (!isRecord(response)) {
    throw new ActionBridgeError({
      code: "invalid_response",
      message: "服务端返回的不是对象",
      functionName: fn,
    });
  }
  const runId =
    (typeof response["run_id"] === "string" && response["run_id"] !== ""
      ? response["run_id"]
      : undefined) ??
    (typeof response["runId"] === "string" && response["runId"] !== ""
      ? response["runId"]
      : undefined);
  if (runId === undefined) {
    throw new ActionBridgeError({
      code: "invalid_response",
      message: "起跑响应缺少 run_id",
      functionName: fn,
    });
  }
  return { runId };
}
