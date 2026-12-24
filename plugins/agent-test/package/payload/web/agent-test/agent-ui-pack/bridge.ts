/** Agent UI Pack 读取宿主扩展桥的稳定入口；桥本体由 Agent host 创建。 */
export interface AgentQuestionQuery {
  readonly sessionId: string;
  readonly kind: string;
  readonly interactionId: string;
  readonly sourceMessageIndex: number;
}

export interface AgentInteractionStore {
  subscribe(listener: () => void): () => void;
  selectionFor(query: AgentQuestionQuery): readonly string[];
  answerFor(query: AgentQuestionQuery): { readonly selected?: readonly unknown[] } | null;
  isAnswered(query: AgentQuestionQuery): boolean;
  toggle(query: AgentQuestionQuery, optionId: string, multiple: boolean): readonly string[];
  clearSelection(query: AgentQuestionQuery): void;
}

export interface AgentExtensionBridge {
  readonly revision: number;
  subscribe(listener: () => void): () => void;
  renderFence(unit: Record<string, unknown>, extra?: Record<string, unknown>): Promise<unknown>;
  renderMath(unit: Record<string, unknown>, extra?: Record<string, unknown>): Promise<unknown>;
  enhanceText(root: Element, extra?: Record<string, unknown>): Promise<unknown>;
  activeExtensions(type?: string | null): readonly Record<string, unknown>[];
  readonly interactions?: { readonly store?: AgentInteractionStore };
  readonly extensionHost?: {
    snapshot?(): {
      readonly sessionId?: unknown;
      readonly workspace?: unknown;
      readonly theme?: unknown;
      readonly locale?: unknown;
    };
    subscribe?(listener: (kind: string, snapshot: Record<string, unknown>) => void): () => void;
  };
  readonly extensionClient?: {
    readonly state: { readonly extensions?: readonly Record<string, unknown>[] };
    subscribe?(listener: () => void): () => void;
  };
  readonly ui?: {
    hostRequest?(path: string, init?: Record<string, unknown>): Promise<unknown>;
  };
}

const GLOBAL_KEY = "__agentWebxuiExtensionBridge";

export function getExtensionBridge(): AgentExtensionBridge | null {
  const value = (globalThis as Record<string, unknown>)[GLOBAL_KEY];
  return typeof value === "object" && value !== null ? (value as AgentExtensionBridge) : null;
}
