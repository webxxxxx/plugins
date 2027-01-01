/**
 * run 事件流客户端（ADR-0014）。
 *
 * 用 fetch 流读取 `/api/v1/runs/{id}/events`：Cookie 同源、401 走统一
 * HttpClient、`Last-Event-ID` 可续传。SSE 解析与网络读取分开，解析器是纯
 * 逻辑，契约测试可以直接喂任意切分的文本帧。
 */
import type { HttpClient } from "../../../shared/http";
import { isRecord } from "../../../shared/json";
import { createSseParser, type SseParser, type SseMessage } from "../../../shared/sse";
import { ActionBridgeError, toActionBridgeError } from "./action-bridge-error";

export { createSseParser };
export type { SseParser };
export type RunSseMessage = SseMessage;

export interface RunEvent {
  readonly event: string;
  readonly data: Record<string, unknown>;
  readonly id?: string;
}

export interface RunEventStreamOptions {
  /** 断线续传游标；缺省从头（先收到 snapshot）。 */
  readonly lastEventId?: string | number;
  readonly signal?: AbortSignal;
  readonly onSnapshot?: (view: Record<string, unknown>) => void;
  readonly onEvent?: (event: RunEvent) => void;
  readonly onMessage?: (message: {
    readonly event: string;
    readonly data: unknown;
    readonly id?: string;
  }) => void;
  readonly onError?: (error: ActionBridgeError) => void;
  readonly onClose?: () => void;
}

export interface RunEventSubscription {
  readonly runId: string;
  /** 最近一次收到的事件 id（续传用）。 */
  readonly lastEventId: string | null;
  close(): void;
  readonly done: Promise<void>;
}

type ParsedRunSse =
  | { readonly kind: "snapshot"; readonly view: Record<string, unknown>; readonly id?: string }
  | { readonly kind: "event"; readonly event: RunEvent; readonly id?: string };

function invalidEvent(message: string): ActionBridgeError {
  return new ActionBridgeError({
    code: "invalid_event",
    message,
    functionName: "run.events",
  });
}

function parseRunSseMessage(
  message: RunSseMessage,
  options: RunEventStreamOptions,
): ParsedRunSse | null {
  let parsed: unknown;
  try {
    parsed = JSON.parse(message.data) as unknown;
  } catch {
    options.onError?.(invalidEvent(`run 事件 ${message.event} 的 data 不是合法 JSON`));
    return null;
  }
  if (!isRecord(parsed)) {
    const detail =
      message.event === "snapshot" ? "snapshot 不是对象" : `${message.event} 的 payload 不是对象`;
    options.onError?.(invalidEvent(`run 事件 ${detail}`));
    return null;
  }
  const id = message.id === undefined ? {} : { id: message.id };
  if (message.event === "snapshot") {
    return { kind: "snapshot", view: parsed, ...id };
  }
  return { kind: "event", event: { event: message.event, data: parsed, ...id }, ...id };
}

function createRunSseHandler(
  options: RunEventStreamOptions,
  rememberId: (id: string) => void,
): (message: RunSseMessage) => void {
  return (message) => {
    if (message.id !== undefined) rememberId(message.id);
    const parsed = parseRunSseMessage(message, options);
    if (parsed === null) return;
    if (parsed.kind === "snapshot") {
      options.onSnapshot?.(parsed.view);
      options.onMessage?.({
        event: "snapshot",
        data: parsed.view,
        ...(parsed.id === undefined ? {} : { id: parsed.id }),
      });
      return;
    }
    options.onEvent?.(parsed.event);
    options.onMessage?.({
      event: parsed.event.event,
      data: parsed.event.data,
      ...(parsed.event.id === undefined ? {} : { id: parsed.event.id }),
    });
  };
}

async function readEventStream(
  response: Response,
  parser: SseParser,
  isClosed: () => boolean,
  options: RunEventStreamOptions,
): Promise<void> {
  const reader = response.body?.getReader();
  if (reader === undefined) {
    options.onError?.(
      new ActionBridgeError({
        code: "invalid_response",
        message: "run 事件流没有响应体",
        functionName: "run.events",
      }),
    );
    return;
  }
  const decoder = new TextDecoder();
  while (!isClosed()) {
    const chunk = await reader.read();
    if (chunk.done) break;
    parser.push(decoder.decode(chunk.value, { stream: true }));
  }
  if (!isClosed()) {
    parser.push(decoder.decode());
    parser.end();
  }
}

async function openEventStream(
  client: HttpClient,
  runId: string,
  lastEventId: string | undefined,
  signal: AbortSignal,
): Promise<Response> {
  const headers: Record<string, string> = {};
  if (lastEventId !== undefined && lastEventId !== "") {
    headers["Last-Event-ID"] = lastEventId;
  }
  return client.stream(`/api/v1/runs/${encodeURIComponent(runId)}/events`, {
    method: "GET",
    headers,
    signal,
  });
}

/** 订阅一条 run 的 SSE；返回可关闭句柄，错误统一走 onError。 */
export function subscribeRunEvents(
  client: HttpClient,
  runId: string,
  options: RunEventStreamOptions = {},
): RunEventSubscription {
  let closed = false;
  let closeNotified = false;
  let lastEventId =
    options.lastEventId === undefined ? undefined : String(options.lastEventId);
  const abort = new AbortController();

  const notifyClose = (): void => {
    if (closeNotified) return;
    closeNotified = true;
    options.onClose?.();
  };
  const close = (): void => {
    if (closed) return;
    closed = true;
    abort.abort();
  };
  const onExternalAbort = (): void => close();
  options.signal?.addEventListener("abort", onExternalAbort, { once: true });

  const done = (async () => {
    try {
      const response = await openEventStream(client, runId, lastEventId, abort.signal);
      if (closed) {
        await response.body?.cancel().catch(() => {});
        return;
      }
      const parser = createSseParser(
        createRunSseHandler(options, (id) => {
          lastEventId = id;
        }),
      );
      await readEventStream(response, parser, () => closed, options);
    } catch (error) {
      if (!closed) options.onError?.(toActionBridgeError(error, "run.events"));
    } finally {
      options.signal?.removeEventListener("abort", onExternalAbort);
      closed = true;
      notifyClose();
    }
  })();

  return {
    runId,
    get lastEventId() {
      return lastEventId ?? null;
    },
    close,
    done,
  };
}
