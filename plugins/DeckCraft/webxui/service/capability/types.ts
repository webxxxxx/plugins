import type { JsonSchemaValue, JsonValue } from "../../shared/json";

/** SPK capability 类型；未声明时由上层归一化为 request。 */
export type CapabilityKind = "request" | "stream" | "blob";

export type CapabilityErrorCode =
  | "UNKNOWN_CAPABILITY"
  | "NOT_GRANTED"
  | "PERMISSION_DENIED"
  | "INVALID_INPUT"
  | "INVALID_OUTPUT"
  | "KIND_MISMATCH"
  | "TRANSPORT_UNSUPPORTED"
  | "TRANSPORT_FAILED"
  | "LISTENER_FAILED"
  | "ABORTED"
  | "DISPOSED";

export interface CapabilityErrorDetails {
  readonly capability?: string;
  readonly path?: string;
  readonly cause?: unknown;
}

export class CapabilityError extends Error {
  readonly code: CapabilityErrorCode;
  readonly capability?: string;
  readonly path?: string;
  override readonly cause?: unknown;

  constructor(code: CapabilityErrorCode, message: string, details: CapabilityErrorDetails = {}) {
    super(message);
    this.name = "CapabilityError";
    this.code = code;
    this.capability = details.capability;
    this.path = details.path;
    this.cause = details.cause;
  }
}

export interface CapabilityCallOptions {
  readonly signal?: AbortSignal;
}

export interface CapabilitySubscribeOptions extends CapabilityCallOptions {
  readonly onError?: (error: CapabilityError) => void;
  readonly onClose?: () => void;
}

/** 运行时内部的归一化能力描述；SPK manifest 的解析在 pack/catalog 层完成。 */
export interface CapabilityDescriptor {
  readonly kind: CapabilityKind;
  readonly inputSchema?: JsonSchemaValue;
  readonly outputSchema?: JsonSchemaValue;
}

export interface CapabilityAuthorizationRequest {
  readonly capability: string;
  readonly kind: CapabilityKind;
  readonly descriptor: CapabilityDescriptor;
}

export interface CapabilityHostPolicy {
  /** 宿主额外允许的 capability 子集；缺省允许 descriptors 中全部能力。 */
  readonly allowedCapabilities?: readonly string[];
  /** 宿主自定义授权；返回 false 或字符串原因拒绝。 */
  readonly authorize?: (request: CapabilityAuthorizationRequest) => boolean | string;
}

export interface CapabilityStreamRuntimeOptions {
  readonly reconnectAttempts?: number;
  readonly reconnectDelayMs?: number;
  readonly maxQueuedEvents?: number;
}

export interface CapabilityRuntimeOptions {
  readonly capabilities: Readonly<Record<string, CapabilityDescriptor>>;
  readonly transport: CapabilityTransport;
  readonly host?: CapabilityHostPolicy;
  readonly streams?: CapabilityStreamRuntimeOptions;
}

export interface CapabilityTransportContext {
  readonly capability: string;
  readonly descriptor: CapabilityDescriptor;
  readonly signal: AbortSignal;
  readonly lastEventId?: string;
}

export interface CapabilityTransportStream {
  onEvent(listener: (event: JsonValue, id?: string) => void): () => void;
  onError?(listener: (error: unknown) => void): () => void;
  onClose?(listener: (reason?: unknown) => void): () => void;
  pause?(): void;
  resume?(): void;
  cancel(): void | Promise<void>;
}

/** 宿主传输边界：只负责原始 request / subscribe / blob，不做 schema、重连或鉴权。 */
export interface CapabilityTransport {
  request(
    capability: string,
    input: JsonValue | undefined,
    context: CapabilityTransportContext,
  ): Promise<JsonValue>;
  blob?(
    capability: string,
    input: JsonValue | undefined,
    context: CapabilityTransportContext,
  ): Promise<JsonValue>;
  subscribe?(
    capability: string,
    input: JsonValue | undefined,
    context: CapabilityTransportContext,
  ): CapabilityTransportStream;
}

export interface CapabilitySubscription {
  readonly lastEventId?: string;
  readonly dropped: number;
  readonly paused: boolean;
  dispose(): void | Promise<void>;
}

export interface CapabilityRuntime {
  readonly descriptors: Readonly<Record<string, CapabilityDescriptor>>;
  request(
    capability: string,
    input?: JsonValue,
    options?: CapabilityCallOptions,
  ): Promise<JsonValue>;
  blob(
    capability: string,
    input?: JsonValue,
    options?: CapabilityCallOptions,
  ): Promise<JsonValue>;
  subscribe(
    capability: string,
    input: JsonValue | undefined,
    listener: (event: JsonValue) => void,
    options?: CapabilitySubscribeOptions,
  ): CapabilitySubscription;
  dispose(): void;
}
