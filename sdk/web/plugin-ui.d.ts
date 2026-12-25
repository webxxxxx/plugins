export declare class PluginRpcError extends Error {
  readonly code: number;
  readonly data?: unknown;
  constructor(code: number, message: string, data?: unknown);
}

export interface Subscription {
  close(): void;
  readonly readyState: number;
}

export interface SocketSubscription {
  close(): void;
  /** `tools/call` over this socket; resolves to the raw JSON-RPC result. */
  invoke(name: string, args?: Record<string, unknown>): Promise<unknown>;
}

export interface CallResult {
  text: string;
  isError: boolean;
  content: Array<{ type: string; text?: string; uri?: string; name?: string; mimeType?: string }>;
  structuredContent: { $blob?: string; size?: number } | null;
  raw: unknown;
}

export interface BlobMeta {
  id: string;
  size: number;
}

export type JobState = 'running' | 'completed' | 'failed' | 'cancelled' | 'interrupted';

export interface JobFailure {
  class: string;
  retry: unknown;
  detail: string;
}

export interface JobView {
  id: string;
  state: JobState;
  service: string;
  capability: string;
  purpose?: string;
  /** Owner key, e.g. `ui:webxui`. */
  owner: string;
  timeout_ms: number;
  created_at_ms: number;
  started_at_ms?: number;
  finished_at_ms?: number;
  result?: unknown;
  failure?: JobFailure;
}

export interface PluginUI {
  /** Absolute URL of a package-local asset. */
  url(path: string): string;
  /** Tools/call over POST ./rpc. Resolves to the joined text content. */
  invoke(name: string, args?: Record<string, unknown>, options?: { timeoutMs?: number }): Promise<string>;
  /** Tools/call that keeps the whole result (blob results lose their id otherwise). */
  invokeResult(
    name: string,
    args?: Record<string, unknown>,
    options?: { timeoutMs?: number },
  ): Promise<CallResult>;
  /**
   * Start a capability as a host call job. `options.timeoutMs` is the job's
   * execution budget (`timeout_ms`), not a local request timeout.
   */
  startJob(
    service: string,
    capability: string,
    args?: Record<string, unknown>,
    options?: { timeoutMs?: number; signal?: AbortSignal },
  ): Promise<JobView>;
  getJob(id: string, options?: { requestTimeoutMs?: number; signal?: AbortSignal }): Promise<JobView>;
  waitJob(
    id: string,
    options?: { waitMs?: number; requestTimeoutMs?: number; signal?: AbortSignal },
  ): Promise<JobView>;
  cancelJob(id: string, options?: { requestTimeoutMs?: number; signal?: AbortSignal }): Promise<JobView>;
  /** Start a job and wait for its terminal view; local abort never cancels it. */
  runJob(
    service: string,
    capability: string,
    args?: Record<string, unknown>,
    options?: {
      timeoutMs?: number;
      waitMs?: number;
      requestTimeoutMs?: number;
      signal?: AbortSignal;
      onState?: (view: JobView) => void;
    },
  ): Promise<JobView>;
  http: {
    text(path: string, init?: RequestInit): Promise<string>;
    json<T = unknown>(path: string, init?: RequestInit): Promise<T>;
  };
  /** Server push over SSE; the browser resumes with Last-Event-ID automatically. */
  subscribe(handlers?: {
    onMessage?: (method: string, params: unknown, message: unknown, seq: number | null) => void;
    onReset?: (info: unknown) => void;
    onError?: (event: Event) => void;
  }): Subscription;
  /** Symmetric WebSocket: notifications in, `tools/call` out on one socket. */
  subscribeWebSocket(handlers?: {
    onMessage?: (method: string, params: unknown, message: unknown, seq: number | null) => void;
    onReset?: (info: unknown) => void;
    onOpen?: () => void;
    onClose?: (retryDelayMs: number) => void;
  }): SocketSubscription;
  /** Upload raw bytes to POST /api/v1/blobs and get the content address back. */
  uploadBlob(file: Blob): Promise<BlobMeta>;
  /** Resumable upload of one blob (<= 512 MiB) through a part session. */
  uploadBlobResumable(
    file: Blob,
    options?: {
      partSize?: number;
      concurrency?: number;
      uploadId?: string | null;
      onProgress?: (progress: {
        sent: number;
        total: number;
        partCount: number;
        partNumber?: number;
        resumed?: number;
      }) => void;
    },
  ): Promise<BlobMeta>;
  /** Resumable upload of a file package (`/api/v1/file`, up to 16 GiB). */
  uploadFilePackage(
    file: File | Blob,
    options?: {
      name?: string;
      mimeType?: string;
      partSize?: number;
      concurrency?: number;
      uploadId?: string | null;
      onProgress?: (progress: {
        sent: number;
        total: number;
        partCount: number;
        partNumber?: number;
        resumed?: number;
      }) => void;
    },
  ): Promise<BlobMeta & { name?: string; mimeType?: string }>;
  /** DELETE a part session and its temp files. */
  abortUpload(kind: 'blob' | 'file', uploadId: string): Promise<void>;
  /** GET /api/v1/blobs/<id>; returns the Blob and triggers a download in a browser. */
  downloadBlob(id: string, options?: { filename?: string }): Promise<Blob>;
  /** GET /api/v1/file/<id>; the server streams the parts. */
  downloadFile(id: string, options?: { filename?: string }): Promise<Blob>;
  /** `{ $blob: id }` — the argument shape a capability expects for blob input. */
  blobArg(id: string): { $blob: string };
  /** `{ $file: id }` — the argument shape for a file package (not a blob). */
  fileArg(id: string): { $file: string };
}

export function pluginUI(options?: { base?: string }): PluginUI;
