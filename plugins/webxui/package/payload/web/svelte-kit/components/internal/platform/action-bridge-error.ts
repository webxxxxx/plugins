/**
 * 宿主动作桥的结构化错误与展示格式化。
 *
 * 桥把 HTTP 错误、参数校验失败与事件流异常统一成 `ActionBridgeError`：
 * `code` 供程序判断，`path` / `issues` 供表单定位字段，`message` 给人看。
 */
import { HttpRequestError, type HttpErrorIssue } from "../../../shared/http";

export interface ActionFieldIssue {
  readonly path?: string;
  readonly message: string;
  readonly code?: string;
}

export interface ActionBridgeErrorInit {
  readonly code: string;
  readonly message: string;
  readonly status?: number;
  readonly path?: string;
  readonly issues?: readonly ActionFieldIssue[];
  readonly details?: unknown;
  readonly functionName?: string;
}

export class ActionBridgeError extends Error {
  readonly code: string;
  readonly status?: number;
  readonly path?: string;
  readonly issues?: readonly ActionFieldIssue[];
  readonly details?: unknown;
  readonly functionName?: string;

  constructor(init: ActionBridgeErrorInit) {
    super(init.message);
    this.name = "ActionBridgeError";
    this.code = init.code;
    this.status = init.status;
    this.path = init.path;
    this.issues = init.issues;
    this.details = init.details;
    this.functionName = init.functionName;
  }
}

function fieldIssues(issues: readonly HttpErrorIssue[] | undefined): ActionFieldIssue[] | undefined {
  if (issues === undefined || issues.length === 0) return undefined;
  return issues.map((issue) => ({
    ...(typeof issue.path === "string" ? { path: issue.path } : {}),
    message: typeof issue.message === "string" ? issue.message : "输入不合法",
    ...(typeof issue.code === "string" ? { code: issue.code } : {}),
  }));
}

/** 把动作实现里的任意异常统一成桥错误，并标上固定函数名。 */
export async function guardAction<T>(fn: string, run: () => Promise<T>): Promise<T> {
  try {
    return await run();
  } catch (error) {
    throw toActionBridgeError(error, fn);
  }
}

/** 任意异常 → 桥错误；`HttpRequestError` 的 status/path/issues 原样保留。 */
export function toActionBridgeError(error: unknown, functionName?: string): ActionBridgeError {
  if (error instanceof ActionBridgeError) {
    if (functionName === undefined || error.functionName === functionName) return error;
    return new ActionBridgeError({
      code: error.code,
      message: error.message,
      ...(error.status === undefined ? {} : { status: error.status }),
      ...(error.path === undefined ? {} : { path: error.path }),
      ...(error.issues === undefined ? {} : { issues: error.issues }),
      ...(error.details === undefined ? {} : { details: error.details }),
      functionName,
    });
  }
  if (error instanceof HttpRequestError) {
    const issues = fieldIssues(error.issues);
    return new ActionBridgeError({
      code: error.code,
      message: error.message,
      status: error.status,
      ...(error.path === undefined ? {} : { path: error.path }),
      ...(issues === undefined ? {} : { issues }),
      ...(error.details === undefined ? {} : { details: error.details }),
      ...(functionName === undefined ? {} : { functionName }),
    });
  }
  if (error instanceof Error) {
    return new ActionBridgeError({
      code: "unknown",
      message: error.message,
      ...(functionName === undefined ? {} : { functionName }),
      details: error,
    });
  }
  return new ActionBridgeError({
    code: "unknown",
    message: String(error),
    ...(functionName === undefined ? {} : { functionName }),
  });
}

/** 给用户看的一行错误：保留 code、字段路径与逐条校验问题。 */
export function formatActionBridgeError(error: unknown): string {
  const bridgeError = toActionBridgeError(error);
  let text = `[${bridgeError.code}] ${bridgeError.message}`;
  if (bridgeError.path !== undefined && bridgeError.path !== "") {
    text += `（字段 ${bridgeError.path}）`;
  }
  if (bridgeError.issues !== undefined && bridgeError.issues.length > 0) {
    const details = bridgeError.issues
      .map((issue) => {
        const where = issue.path === undefined || issue.path === "" ? "" : `${issue.path}：`;
        return `${where}${issue.message}`;
      })
      .join("；");
    text += `：${details}`;
  }
  return text;
}

/** 事件 `webxui-action-error` 用的纯数据投影（可跨 iframe/事件序列化）。 */
export function actionErrorDetail(error: ActionBridgeError): Record<string, unknown> {
  return {
    code: error.code,
    message: error.message,
    ...(error.status === undefined ? {} : { status: error.status }),
    ...(error.path === undefined ? {} : { path: error.path }),
    ...(error.issues === undefined ? {} : { issues: error.issues }),
    ...(error.details === undefined ? {} : { details: error.details }),
    ...(error.functionName === undefined ? {} : { functionName: error.functionName }),
  };
}

/** 动作结果的可见文本；大对象截断，避免把整页数据塞进提示条。 */
export function formatActionBridgeResult(result: unknown): string {
  if (result === undefined) return "（无返回）";
  let text: string;
  if (typeof result === "string") {
    text = result;
  } else {
    try {
      text = JSON.stringify(result) ?? String(result);
    } catch {
      text = String(result);
    }
  }
  return text.length > 500 ? `${text.slice(0, 500)}…` : text;
}
