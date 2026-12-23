/** Agent UI Pack 读取宿主扩展桥的稳定入口；桥本体由 Agent host 创建。 */
export interface AgentExtensionBridge {
  readonly revision: number;
  subscribe(listener: () => void): () => void;
  renderFence(unit: Record<string, unknown>, extra?: Record<string, unknown>): Promise<unknown>;
  renderMath(unit: Record<string, unknown>, extra?: Record<string, unknown>): Promise<unknown>;
  enhanceText(root: Element, extra?: Record<string, unknown>): Promise<unknown>;
  activeExtensions(type?: string | null): readonly Record<string, unknown>[];
}

const GLOBAL_KEY = "__agentWebxuiExtensionBridge";

export function getExtensionBridge(): AgentExtensionBridge | null {
  const value = (globalThis as Record<string, unknown>)[GLOBAL_KEY];
  return typeof value === "object" && value !== null ? (value as AgentExtensionBridge) : null;
}
