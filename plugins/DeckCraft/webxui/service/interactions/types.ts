/**
 * interactions provider 服务契约：按 kind 注册匹配/解析与 Svelte component。
 * 服务只拥有 provider 注册表与变更通知；答案状态、消息索引与 chat payload 归调用方/provider。
 */
import type { Component } from "svelte";

export type InteractionActions = Record<string, (context?: Record<string, unknown>) => void>;

export interface InteractionUnit {
  readonly kind: string;
  readonly lang?: string;
  readonly code: string;
}

export interface InteractionContext {
  readonly messageId?: string;
  readonly messageIndex?: number;
  readonly readOnly?: boolean;
  readonly signal?: AbortSignal;
}

export interface InteractionProviderProps {
  readonly interaction: unknown;
  readonly selected: readonly string[];
  readonly disabled?: boolean;
  readonly submitting?: boolean;
  readonly actions?: InteractionActions;
  readonly context?: InteractionContext;
}

export interface InteractionProvider {
  readonly id: string;
  readonly kind: string;
  readonly match?: (unit: InteractionUnit, context: InteractionContext) => boolean;
  readonly parse?: (code: string, unit: InteractionUnit) => unknown | null;
  readonly component: Component<InteractionProviderProps>;
}

export interface InteractionMatch {
  readonly provider: InteractionProvider;
  readonly definition: unknown;
}

export interface InteractionsService {
  registerProvider(provider: InteractionProvider): () => void;
  resolveProvider(kind: string): InteractionProvider | undefined;
  match(unit: InteractionUnit, context?: InteractionContext): InteractionMatch | undefined;
  parse(kind: string, code: string, unit?: InteractionUnit): unknown | undefined;
  listProviders(): readonly InteractionProvider[];
  subscribe(listener: () => void): () => void;
  dispose(): void;
}
