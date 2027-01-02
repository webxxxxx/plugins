/**
 * 浏览器侧请求的统一封装。
 *
 * 所有管理面请求（描述符、宿主动作桥）都经过这里：同源 Cookie、写请求的
 * CSRF 头、超时、401 回调与 `{ error: { code, message } }` 错误体解析只写一份
 * （ADR-0014）。不依赖 Svelte/DOM，测试可通过 `fetch` 注入替换网络。
 */

import { isRecord } from "./json";

export type FetchLike = (input: RequestInfo | URL, init?: RequestInit) => Promise<Response>;

/** 服务端结构化错误里的一条字段级问题（提交校验错误等）。 */
export interface HttpErrorIssue {
  readonly path?: string;
  readonly message?: string;
  readonly code?: string;
  readonly [key: string]: unknown;
}

export interface HttpRequestErrorInit {
  readonly status: number;
  readonly code: string;
  readonly message: string;
  readonly path?: string;
  readonly issues?: readonly HttpErrorIssue[];
  readonly details?: unknown;
  readonly body?: unknown;
}

/** 非 2xx、超时、网络失败统一成带 code/status/path 的错误。 */
export class HttpRequestError extends Error {
  readonly status: number;
  readonly code: string;
  readonly path?: string;
  readonly issues?: readonly HttpErrorIssue[];
  readonly details?: unknown;
  readonly body?: unknown;

  constructor(init: HttpRequestErrorInit) {
    super(init.message);
    this.name = "HttpRequestError";
    this.status = init.status;
    this.code = init.code;
    this.path = init.path;
    this.issues = init.issues;
    this.details = init.details;
    this.body = init.body;
  }
}

export interface HttpClientOptions {
  /** 同源默认空前缀；测试可传绝对地址。 */
  readonly baseUrl?: string;
  readonly timeoutMs?: number;
  readonly fetch?: FetchLike;
  /** 401 统一处理（例如弹出登录框）；错误本身仍抛给调用方。 */
  readonly onUnauthorized?: () => void;
}

export interface HttpRequestOptions {
  readonly method?: string;
  readonly body?: unknown;
  readonly headers?: Readonly<Record<string, string>>;
  readonly signal?: AbortSignal;
  readonly timeoutMs?: number;
}

export interface HttpClient {
  readonly baseUrl: string;
  request(path: string, options?: HttpRequestOptions): Promise<unknown>;
  /** 打开响应流（SSE）；仅在响应头返回前套超时，之后的流由调用方关闭。 */
  stream(path: string, options?: HttpRequestOptions): Promise<Response>;
  /** 相对路径的完整地址解析；桥只拼固定路径，不接受文档里的 URL。 */
  url(path: string): string;
}

const DEFAULT_TIMEOUT_MS = 15000;
const CSRF_HEADER = "X-Svcd-Csrf";
const CSRF_VALUE = "1";

/** 浏览器侧统一超时封装；第 4 个参数供测试注入 fetch。 */
export async function fetchWithTimeout(
  input: RequestInfo | URL,
  init: RequestInit = {},
  timeoutMs = DEFAULT_TIMEOUT_MS,
  fetchImpl: FetchLike = globalThis.fetch,
): Promise<Response> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  const external = init.signal;
  const signalApi = AbortSignal as unknown as {
    any?: (signals: AbortSignal[]) => AbortSignal;
  };
  // 有外部 signal 时合成：外部取消在响应头之后仍能中止流；没有 any 的旧环境
  // 退回外部 signal 本身（取消优先，不额外套超时）。
  const signal =
    external !== undefined && external !== null && typeof signalApi.any === "function"
      ? signalApi.any([external, controller.signal])
      : (external ?? controller.signal);
  try {
    return await fetchImpl(input, {
      ...init,
      signal,
    });
  } finally {
    clearTimeout(timer);
  }
}

function text(value: unknown): string | undefined {
  return typeof value === "string" && value !== "" ? value : undefined;
}

function parseIssues(value: unknown): HttpErrorIssue[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const issues: HttpErrorIssue[] = [];
  for (const item of value) {
    if (!isRecord(item)) continue;
    const path = text(item.path) ?? text(item.pointer) ?? text(item.field);
    const message = text(item.message) ?? text(item.msg) ?? "";
    const code = text(item.code);
    issues.push({
      ...item,
      ...(path === undefined ? {} : { path }),
      ...(message === "" ? {} : { message }),
      ...(code === undefined ? {} : { code }),
    });
  }
  return issues.length > 0 ? issues : undefined;
}

/** 解析 PM 的 `{error:{code,message,data}}` 与契约可能新增的顶层字段。 */
export function parseHttpError(status: number, body: unknown): HttpRequestError {
  const record = isRecord(body) ? body : {};
  const errorValue = record["error"];
  const error = isRecord(errorValue) ? errorValue : undefined;
  const data = isRecord(error?.["data"]) ? (error["data"] as Record<string, unknown>) : undefined;
  const code =
    text(error?.["code"]) ??
    text(record["code"]) ??
    (typeof errorValue === "string" ? errorValue : undefined) ??
    `http_${status}`;
  const message =
    text(error?.["message"]) ??
    text(record["message"]) ??
    (typeof errorValue === "string" ? errorValue : undefined) ??
    `HTTP ${status}`;
  const issueSource =
    error?.["issues"] ??
    error?.["errors"] ??
    data?.["issues"] ??
    data?.["errors"] ??
    record["issues"] ??
    record["errors"];
  const issues = parseIssues(issueSource);
  const path =
    text(error?.["path"]) ??
    text(data?.["path"]) ??
    text(record["path"]) ??
    issues?.[0]?.path;
  return new HttpRequestError({
    status,
    code,
    message,
    ...(path === undefined ? {} : { path }),
    ...(issues === undefined ? {} : { issues }),
    details: data ?? error ?? body,
    body,
  });
}

function isAbortError(error: unknown): boolean {
  return (
    typeof error === "object" &&
    error !== null &&
    "name" in error &&
    (error as { name?: unknown }).name === "AbortError"
  );
}

function parseBody(textValue: string): unknown {
  if (textValue.trim() === "") return null;
  try {
    return JSON.parse(textValue) as unknown;
  } catch {
    return textValue;
  }
}

function isWriteMethod(method: string): boolean {
  return method === "POST" || method === "PUT" || method === "PATCH" || method === "DELETE";
}

function resolveUrl(baseUrl: string, path: string): string {
  if (/^https?:\/\//i.test(path)) return path;
  if (baseUrl === "") return path;
  return `${baseUrl.replace(/\/+$/, "")}/${path.replace(/^\/+/, "")}`;
}

interface HttpClientConfig {
  readonly baseUrl: string;
  readonly timeoutMs: number;
  readonly fetchImpl: FetchLike;
  readonly onUnauthorized?: () => void;
}

function requestInitOf(method: string, init: HttpRequestOptions, accept: string): RequestInit {
  const headers: Record<string, string> = {
    Accept: accept,
    ...(isWriteMethod(method) ? { [CSRF_HEADER]: CSRF_VALUE } : {}),
    ...(init.body === undefined ? {} : { "Content-Type": "application/json" }),
    ...init.headers,
  };
  return {
    method,
    headers,
    credentials: "same-origin",
    ...(init.body === undefined ? {} : { body: JSON.stringify(init.body) }),
    ...(init.signal === undefined ? {} : { signal: init.signal }),
  };
}

async function sendRequest(
  config: HttpClientConfig,
  path: string,
  init: HttpRequestOptions,
  accept: string,
): Promise<Response> {
  const method = (init.method ?? "GET").toUpperCase();
  const timeoutMs = init.timeoutMs ?? config.timeoutMs;
  let response: Response;
  try {
    response = await fetchWithTimeout(
      resolveUrl(config.baseUrl, path),
      requestInitOf(method, init, accept),
      timeoutMs,
      config.fetchImpl,
    );
  } catch (error) {
    if (init.signal?.aborted) {
      throw new HttpRequestError({ status: 0, code: "aborted", message: "请求已取消" });
    }
    if (isAbortError(error)) {
      throw new HttpRequestError({
        status: 0,
        code: "timeout",
        message: `请求超时：${path} 在 ${Math.round(timeoutMs / 1000)} 秒内没有响应`,
      });
    }
    const detail = error instanceof Error ? error.message : String(error);
    throw new HttpRequestError({ status: 0, code: "network", message: `请求失败：${detail}` });
  }
  if (!response.ok) {
    let body: unknown = null;
    try {
      body = parseBody(await response.text());
    } catch {
      body = null;
    }
    if (response.status === 401) config.onUnauthorized?.();
    throw parseHttpError(response.status, body);
  }
  return response;
}

async function readResponseText(response: Response): Promise<string> {
  try {
    return await response.text();
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    throw new HttpRequestError({
      status: response.status,
      code: "network",
      message: `读取响应失败：${detail}`,
      body: null,
    });
  }
}

export function createHttpClient(options: HttpClientOptions = {}): HttpClient {
  const config: HttpClientConfig = {
    baseUrl: options.baseUrl ?? "",
    timeoutMs: options.timeoutMs ?? DEFAULT_TIMEOUT_MS,
    fetchImpl: options.fetch ?? globalThis.fetch,
    ...(options.onUnauthorized === undefined ? {} : { onUnauthorized: options.onUnauthorized }),
  };
  return {
    baseUrl: config.baseUrl,
    url: (path) => resolveUrl(config.baseUrl, path),
    async request(path, init) {
      const response = await sendRequest(config, path, init ?? {}, "application/json");
      return parseBody(await readResponseText(response));
    },
    async stream(path, init) {
      const headers = { Accept: "text/event-stream", ...init?.headers };
      return sendRequest(config, path, { ...init, headers }, "text/event-stream");
    },
  };
}
