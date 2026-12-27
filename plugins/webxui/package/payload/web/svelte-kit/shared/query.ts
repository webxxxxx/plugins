/**
 * URL 查询串的纯 JS 解析与编码。
 *
 * AOT 的 SSR 跑在 QuickJS 里，没有浏览器全局 `URLSearchParams`；组件和
 * runtime 的查询参数处理都必须走这份实现，不能直接依赖 Web API。
 */

export type QueryPair = readonly [string, string];

function decodeComponent(raw: string): string {
  const text = raw.replace(/\+/g, " ");
  try {
    return decodeURIComponent(text);
  } catch {
    // 损坏的百分号序列保持原文，避免整页渲染失败。
    return text;
  }
}

function encodeComponent(value: string): string {
  return encodeURIComponent(value).replace(/%20/g, "+");
}

/** 解析 `?a=1&b=2`；保留重复键与空值，忽略空片段。 */
export function parseQueryPairs(search: string): QueryPair[] {
  const raw = search.startsWith("?") ? search.slice(1) : search;
  if (raw === "") return [];
  const pairs: QueryPair[] = [];
  for (const part of raw.split("&")) {
    if (part === "") continue;
    const eq = part.indexOf("=");
    const key = decodeComponent(eq < 0 ? part : part.slice(0, eq));
    const value = decodeComponent(eq < 0 ? "" : part.slice(eq + 1));
    pairs.push([key, value]);
  }
  return pairs;
}

/** 把键值对序列化成 `a=1&b=2`（不带问号）。 */
export function serializeQueryPairs(pairs: readonly QueryPair[]): string {
  return pairs
    .map(([key, value]) => `${encodeComponent(key)}=${encodeComponent(value)}`)
    .join("&");
}
