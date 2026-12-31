/**
 * 仅放行已知安全协议和站内相对路径，避免文档里的 `javascript:` / `data:`
 * 链接变成可点击的 XSS 入口。Table 的 link 单元格和 Button 的 href 共用。
 *
 * 允许：http(s)、mailto、tel、`/path`、`path`、`./`、`../`、`#hash`、`?query`。
 * 拒绝：`//host` 协议相对外链、其它任何带 scheme 的地址。
 */
import { parseQueryPairs, serializeQueryPairs } from "../shared/query";

const ALLOWED_SCHEME = /^(https?|mailto|tel):/i;
const HAS_SCHEME = /^[a-zA-Z][a-zA-Z0-9+.-]*:/;
const PROTOTYPE_KEYS = new Set(["__proto__", "prototype", "constructor"]);

export function safeHref(raw: unknown): string | undefined {
  if (typeof raw !== "string") return undefined;
  const value = raw.trim();
  if (value === "" || value.startsWith("//")) return undefined;
  // 控制字符（Tab/换行/NUL 等）会被浏览器 URL 解析折叠，可能把 `java\tscript:`
  // 变成 `javascript:`；一律拒绝。
  if (/[\x00-\x1f]/.test(value)) return undefined;
  if (HAS_SCHEME.test(value)) return ALLOWED_SCHEME.test(value) ? value : undefined;
  return value;
}

type MutableQueryPair = [string, string];

function removeQueryKey(pairs: MutableQueryPair[], key: string): void {
  for (let index = pairs.length - 1; index >= 0; index -= 1) {
    if (pairs[index]?.[0] === key) pairs.splice(index, 1);
  }
}

function appendQueryValue(pairs: MutableQueryPair[], key: string, value: unknown): void {
  if (value === undefined || value === null) return;
  if (Array.isArray(value)) {
    for (const item of value) appendQueryValue(pairs, key, item);
    return;
  }
  if (typeof value === "object") {
    pairs.push([key, JSON.stringify(value)]);
    return;
  }
  pairs.push([key, String(value)]);
}

function applyQuery(pairs: MutableQueryPair[], query: unknown): boolean {
  if (query === undefined || query === null) return false;
  if (typeof query === "string") {
    const seen = new Set<string>();
    let changed = false;
    for (const [key, value] of parseQueryPairs(query)) {
      if (key === "" || PROTOTYPE_KEYS.has(key)) continue;
      if (!seen.has(key)) {
        removeQueryKey(pairs, key);
        seen.add(key);
      }
      pairs.push([key, value]);
      changed = true;
    }
    return changed;
  }
  if (typeof query !== "object" || Array.isArray(query)) return false;
  let changed = false;
  for (const [key, value] of Object.entries(query as Record<string, unknown>)) {
    if (key === "" || PROTOTYPE_KEYS.has(key) || value === undefined || value === null) continue;
    removeQueryKey(pairs, key);
    appendQueryValue(pairs, key, value);
    changed = true;
  }
  return changed;
}

/**
 * 把组件上的 `query` 属性合并进 href：对象转成 `?key=value`，查询串原样合并；
 * 数组按重复键展开，嵌套对象 JSON 编码；query 里的同名键覆盖 href 原有键。
 * 只有 query 真的带了参数时才改写 href，mailto/tel 与 `#hash` 链接保持原样。
 */
export function hrefWithQuery(rawHref: unknown, query: unknown): string | undefined {
  const href = safeHref(rawHref);
  if (href === undefined || query === undefined || query === null) return href;
  if (href.startsWith("#") || /^(mailto|tel):/i.test(href)) return href;

  const hashIndex = href.indexOf("#");
  const hash = hashIndex < 0 ? "" : href.slice(hashIndex);
  const base = hashIndex < 0 ? href : href.slice(0, hashIndex);
  const queryIndex = base.indexOf("?");
  const path = queryIndex < 0 ? base : base.slice(0, queryIndex);
  const pairs: MutableQueryPair[] = parseQueryPairs(
    queryIndex < 0 ? "" : base.slice(queryIndex + 1),
  ).map(([key, value]): MutableQueryPair => [key, value]);
  if (!applyQuery(pairs, query)) return href;
  const text = serializeQueryPairs(pairs);
  return `${path}${text === "" ? "" : `?${text}`}${hash}`;
}

/**
 * iframe 的 `src` 白名单：只允许 http(s) 与站内相对路径。
 *
 * `safeHref` 对 Link 还允许 mailto/tel，但 iframe 加载这两个 scheme 没有意义，
 * 且 `javascript:` / `data:` 会在嵌入上下文里执行，因此这里再收紧一层。
 */
export function safeFrameSrc(raw: unknown): string | undefined {
  const value = safeHref(raw);
  if (value === undefined) return undefined;
  if (/^(mailto|tel):/i.test(value)) return undefined;
  return value;
}
