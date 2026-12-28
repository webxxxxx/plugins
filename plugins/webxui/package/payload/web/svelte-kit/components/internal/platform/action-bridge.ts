/**
 * 平台组件使用的能力/flow 动作桥：通过 svcd 同源 HTTP/SSE 调用宿主能力。
 *
 * 文档里只出现固定函数名和参数；URL、Cookie/CSRF 与错误映射都在这里。
 * 编辑器预览、runtime 与 AOT 导出共用同一个 `createActionBridge` 实现。
 */
import {
  createHttpClient,
  type HttpClient,
  type HttpClientOptions,
} from "../../../shared/http";
import { isRecord } from "../../../shared/json";
import { publishRunStarted } from "./run-hub";
import {
  asArgumentsObject,
  nonEmptyText,
  optionalRecord,
  optionalText,
  runIdArg,
  textArg,
  waitIdArg,
} from "./action-bridge-args";
import {
  ActionBridgeError,
  actionErrorDetail,
  guardAction as guard,
  toActionBridgeError,
} from "./action-bridge-error";
import {
  acceptedResult,
  startResult,
  type FlowStartResult,
  type RunAccepted,
} from "./action-bridge-response";
import { resultPointerOf } from "./result-sync";
import { downloadCapabilityResult } from "./action-bridge-download";
import { cancelRun, controlRun, runPath } from "./action-bridge-runs";
import { decodeLiteralArgs } from "../../../shared/literal-args";
import {
  subscribeRunEvents,
  type RunEventStreamOptions,
  type RunEventSubscription,
} from "./run-events";

export const ACTION_BRIDGE_FUNCTIONS = [
  "capability.invoke",
  "flow.start",
  "flow.submit",
  "flow.approve",
  "flow.signal",
  "run.pause",
  "run.continue",
  "run.cancel",
] as const;

export type ActionBridgeFunction = (typeof ACTION_BRIDGE_FUNCTIONS)[number];

const ACTION_BRIDGE_FUNCTION_SET: ReadonlySet<string> = new Set(ACTION_BRIDGE_FUNCTIONS);

export function isActionBridgeFunction(name: string): name is ActionBridgeFunction {
  return ACTION_BRIDGE_FUNCTION_SET.has(name);
}

export type { FlowStartResult, RunAccepted } from "./action-bridge-response";

export interface ActionBridgeOptions extends HttpClientOptions {
  /** 经 `functions` 注册表调用时的结果回调（编辑器预览据此展示结果）。 */
  readonly onResult?: (name: ActionBridgeFunction, result: unknown) => void;
  /** 失败回调；错误已统一成 `ActionBridgeError`。 */
  readonly onError?: (name: ActionBridgeFunction, error: ActionBridgeError) => void;
}

export interface FunctionRegistryEntry {
  readonly callableFrom?: string;
  run(args: Record<string, unknown>): Promise<unknown>;
}

export type FunctionRegistry = Record<string, FunctionRegistryEntry>;

export interface ActionBridge {
  readonly client: HttpClient;
  readonly functions: FunctionRegistry;
  invokeCapability(args: Record<string, unknown>): Promise<unknown>;
  startFlow(args: Record<string, unknown>): Promise<FlowStartResult>;
  submitFlow(args: Record<string, unknown>): Promise<RunAccepted>;
  approveFlow(args: Record<string, unknown>): Promise<RunAccepted>;
  signalFlow(args: Record<string, unknown>): Promise<RunAccepted>;
  pauseRun(runId: string): Promise<RunAccepted>;
  continueRun(runId: string): Promise<RunAccepted>;
  cancelRun(runId: string, reason?: string): Promise<RunAccepted>;
  subscribeRunEvents(
    runId: string,
    options?: RunEventStreamOptions,
  ): RunEventSubscription;
  invokeFunction(name: string, args?: Record<string, unknown>): Promise<unknown>;
}

export interface HostFunctionHandlerOptions extends ActionBridgeOptions {
  /** 是否派发 window 上的 `webxui-action-result` / `webxui-action-error`；默认 true。 */
  readonly dispatchEvents?: boolean;
}

export interface HostFunctionHandler {
  readonly bridge: ActionBridge;
  /** 固定宿主函数返回 true 并交给桥；其它名字返回 false。 */
  invoke(name: string, args: Record<string, unknown>): boolean;
  /**
   * 调用固定宿主函数，成功后按约定把返回值写回 dataModel；
   * 非固定函数返回 null。
   */
  invokeAndSync(
    name: string,
    args: Record<string, unknown>,
    setData: (path: string, value: unknown) => void,
  ): Promise<unknown> | null;
}

function dispatchWindowEvent(type: string, detail: Record<string, unknown>): void {
  if (typeof window === "undefined") return;
  window.dispatchEvent(new CustomEvent(type, { detail }));
}

function invokeCapability(client: HttpClient, args: Record<string, unknown>): Promise<unknown> {
  return guard("capability.invoke", async () => {
    const address = textArg(args, ["address"], "address", "capability.invoke");
    const input = asArgumentsObject(args["input"]);
    // 工作流在能力目录里的地址是 flow:<id>：走同一条 capability.invoke 入口，
    // 底层换成 /api/v1/runs（工作流没有 service.capability 形式）。
    if (address.startsWith("flow:")) {
      const flowId = address.slice("flow:".length).trim();
      if (flowId === "") {
        throw new ActionBridgeError({
          code: "invalid_arguments",
          message: "工作流能力地址缺少 flow id",
          functionName: "capability.invoke",
        });
      }
      const bindings = optionalRecord(args["bindings"], "bindings", "capability.invoke") ?? {};
      const response = await client.request("/api/v1/runs", {
        method: "POST",
        body: { flow: flowId, bindings, input },
      });
      return startResult(response, "capability.invoke");
    }
    const result = await client.request("/api/v1/call", {
      method: "POST",
      body: { name: address, arguments: input },
    });
    downloadCapabilityResult(result, args);
    return result;
  });
}

function startFlow(client: HttpClient, args: Record<string, unknown>): Promise<FlowStartResult> {
  return guard("flow.start", async () => {
    const address = textArg(args, ["address"], "address", "flow.start");
    const version = optionalText(args, "version", "flow.start");
    const bindings = optionalRecord(args["bindings"], "bindings", "flow.start") ?? {};
    const body: Record<string, unknown> = {
      flow: address,
      bindings,
      ...(version === undefined ? {} : { version }),
      ...(args["input"] === undefined ? {} : { input: args["input"] }),
    };
    const response = await client.request("/api/v1/runs", { method: "POST", body });
    return startResult(response, "flow.start");
  });
}

function submitFlow(client: HttpClient, args: Record<string, unknown>): Promise<RunAccepted> {
  return guard("flow.submit", async () => {
    const runId = runIdArg(args, "flow.submit");
    const waitId = waitIdArg(args, "flow.submit");
    const values = asArgumentsObject(args["input"]);
    const response = await client.request(runPath(runId, "submit"), {
      method: "POST",
      body: { wait_id: waitId, values },
    });
    return acceptedResult(response, runId, "flow.submit");
  });
}

function approveFlow(client: HttpClient, args: Record<string, unknown>): Promise<RunAccepted> {
  return guard("flow.approve", async () => {
    const runId = runIdArg(args, "flow.approve");
    const waitId = waitIdArg(args, "flow.approve");
    const response = await client.request(runPath(runId, "approve"), {
      method: "POST",
      body: { wait_id: waitId },
    });
    return acceptedResult(response, runId, "flow.approve");
  });
}

function signalFlow(client: HttpClient, args: Record<string, unknown>): Promise<RunAccepted> {
  return guard("flow.signal", async () => {
    const runId = runIdArg(args, "flow.signal");
    const waitId = waitIdArg(args, "flow.signal");
    const payload = args["payload"] !== undefined ? args["payload"] : args["input"];
    const response = await client.request(runPath(runId, "signal"), {
      method: "POST",
      body: {
        wait_id: waitId,
        ...(payload === undefined ? {} : { payload }),
      },
    });
    return acceptedResult(response, runId, "flow.signal");
  });
}

function invokeBridgeFunction(
  bridge: ActionBridge,
  name: string,
  args: Record<string, unknown>,
): Promise<unknown> {
  return guard(name, async () => {
    if (!isRecord(args)) {
      throw new ActionBridgeError({
        code: "invalid_arguments",
        message: "参数必须是对象",
        functionName: name,
      });
    }
    switch (name) {
      case "capability.invoke":
        return await bridge.invokeCapability(args);
      case "flow.start":
        return await bridge.startFlow(args);
      case "flow.submit":
        return await bridge.submitFlow(args);
      case "flow.approve":
        return await bridge.approveFlow(args);
      case "flow.signal":
        return await bridge.signalFlow(args);
      case "run.pause":
        return await bridge.pauseRun(runIdArg(args, "run.pause"));
      case "run.continue":
        return await bridge.continueRun(runIdArg(args, "run.continue"));
      case "run.cancel": {
        const runId = runIdArg(args, "run.cancel");
        const reason = optionalText(args, "reason", "run.cancel");
        return await bridge.cancelRun(runId, reason);
      }
      default:
        throw new ActionBridgeError({
          code: "unknown_function",
          message: `未知宿主函数 ${name}`,
          functionName: name,
        });
    }
  });
}

function reportOutcome(
  name: string,
  pending: Promise<unknown>,
  options: ActionBridgeOptions,
): void {
  if (!isActionBridgeFunction(name)) return;
  void pending
    .then(
      (result) => {
        try {
          options.onResult?.(name, result);
        } catch {
          // 宿主展示回调失败不能变成未处理拒绝。
        }
      },
      (error: unknown) => {
        try {
          options.onError?.(name, toActionBridgeError(error, name));
        } catch {
          // 同上
        }
      },
    )
    .catch(() => {});
}

/**
 * 创建动作桥。`functions` 可直接交给 `renderSurface({ functions })` 或
 * `SurfaceView`；编辑器预览用 `onResult` / `onError` 展示结果与结构化错误。
 */
export function createActionBridge(options: ActionBridgeOptions = {}): ActionBridge {
  const client = createHttpClient(options);
  const functions: FunctionRegistry = {};

  const invokeFunction = (name: string, args: Record<string, unknown> = {}): Promise<unknown> => {
    const pending = invokeBridgeFunction(
      bridge,
      name,
      decodeLiteralArgs(isRecord(args) ? args : {}),
    );
    reportOutcome(name, pending, options);
    return pending;
  };

  const bridge: ActionBridge = {
    client,
    functions,
    invokeCapability: (args) => invokeCapability(client, args),
    startFlow: async (args) => {
      const result = await startFlow(client, args);
      const address = typeof args["address"] === "string" ? args["address"].trim() : "";
      if (address !== "") {
        publishRunStarted({
          flow: address,
          version: typeof args["version"] === "string" ? args["version"] : null,
          runId: result.runId,
        });
      }
      return result;
    },
    submitFlow: (args) => submitFlow(client, args),
    approveFlow: (args) => approveFlow(client, args),
    signalFlow: (args) => signalFlow(client, args),
    pauseRun: (runId) => controlRun(client, "pause", "run.pause", runId),
    continueRun: (runId) => controlRun(client, "continue", "run.continue", runId),
    cancelRun: (runId, reason) => cancelRun(client, runId, reason),
    subscribeRunEvents: (runId, eventOptions = {}) => {
      const id = nonEmptyText(runId, "runId", "run.events");
      return subscribeRunEvents(client, id, eventOptions);
    },
    invokeFunction,
  };

  for (const name of ACTION_BRIDGE_FUNCTIONS) {
    functions[name] = {
      callableFrom: "any",
      run: (args) => bridge.invokeFunction(name, isRecord(args) ? args : {}),
    };
  }

  return bridge;
}

/**
 * AOT 宿主（hydrated host / vanilla / 导出岛）共用：固定函数交桥，其它名字
 * 返回 false 交给既有宿主事件出口。结果/错误默认派发 window 事件。
 */
export function createHostFunctionHandler(
  options: HostFunctionHandlerOptions = {},
): HostFunctionHandler {
  const dispatchEvents = options.dispatchEvents !== false;
  const bridge = createActionBridge({
    ...options,
    onResult:
      options.onResult ??
      (dispatchEvents
        ? (name, result) => dispatchWindowEvent("webxui-action-result", { name, result })
        : undefined),
    onError:
      options.onError ??
      (dispatchEvents
        ? (name, error) =>
            dispatchWindowEvent("webxui-action-error", {
              name,
              error: actionErrorDetail(error),
            })
        : undefined),
  });
  return {
    bridge,
    invoke(name, args) {
      if (!isActionBridgeFunction(name)) return false;
      void bridge.invokeFunction(name, args).catch(() => {});
      return true;
    },
    invokeAndSync(name, args, setData) {
      if (!isActionBridgeFunction(name)) return null;
      return bridge.invokeFunction(name, args).then((result) => {
        const pointer = resultPointerOf(name, args);
        if (pointer !== null && result !== undefined) setData(pointer, result);
        return result;
      });
    },
  };
}

/** 默认同源地址上的桥（无回调）；需要注入 fetch/回调时用 `createActionBridge`。 */
export function actionBridgeFunctions(options: ActionBridgeOptions = {}): FunctionRegistry {
  return createActionBridge(options).functions;
}
