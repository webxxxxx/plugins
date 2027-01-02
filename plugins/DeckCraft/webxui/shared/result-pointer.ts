/**
 * 宿主动作返回值写回 dataModel 的固定约定（ADR-0014 增补）：
 * - `capability.invoke` → `/capability/address/<address>`
 * - `flow.start` → `/flow/address/<address>`
 *
 * 地址整段作为一个 JSON Pointer 段（点号保留），避免能力名里的 `/`、`~`
 * 破坏路径。runtime、AOT、导出岛与编辑器预览共用这一份规则。
 */
export function escapePointerSegment(segment: string): string {
  return segment.replaceAll("~", "~0").replaceAll("/", "~1");
}

export function resultPointerOf(
  name: string,
  args: Record<string, unknown>,
): string | null {
  if (name !== "capability.invoke" && name !== "flow.start") return null;
  const address = typeof args["address"] === "string" ? args["address"].trim() : "";
  if (address === "") return null;
  // 工作流在能力目录里的地址是 flow:<id>；起跑返回的 runId 与 flow.start、
  // FlowResult 的绑定统一落在 /flow/address/<flowId>，不能写进 capability 路径。
  if (name === "capability.invoke" && address.startsWith("flow:")) {
    const flowId = address.slice("flow:".length).trim();
    return flowId === "" ? null : `/flow/address/${escapePointerSegment(flowId)}`;
  }
  const prefix = name === "capability.invoke" ? "/capability/address" : "/flow/address";
  return `${prefix}/${escapePointerSegment(address)}`;
}
