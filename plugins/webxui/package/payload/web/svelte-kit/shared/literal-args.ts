/**
 * 动作 args 里字面量的防歧义编码。
 *
 * WebXUI 把任意带字符串 `path` / `call` 属性的对象当成 PathRef / FunctionRef。
 * 能力 input schema 的参数却可能正好叫 `path`（例如 file.list 的 `path: "."`），
 * 或者字面量对象里带 `path` 字段。编辑器写常量时把这类值包成
 * `{ $literalJson: "<JSON>" }`，宿主动作桥调用前再解包；绑定的 `{ path: "/x" }`
 * 不经过这里，仍然按 PathRef 解析。
 */
export const LITERAL_JSON_KEY = "$literalJson";

type LiteralWrapper = { readonly [LITERAL_JSON_KEY]: string };

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function wrap(value: unknown): LiteralWrapper {
  return { [LITERAL_JSON_KEY]: JSON.stringify(value) };
}

/** 一个字段值：字段名本身是 path/call 且值为字符串时，避免父对象被当成 PathRef。 */
export function encodeLiteralField(key: string, value: unknown): unknown {
  if ((key === "path" || key === "call") && typeof value === "string") return wrap(value);
  return encodeLiteralValue(value);
}

/** 递归编码一个字面量值；整个对象会碰 PathRef/FunctionRef 判定时包住整个对象。 */
export function encodeLiteralValue(value: unknown): unknown {
  if (Array.isArray(value)) return value.map((item) => encodeLiteralValue(item));
  if (!isRecord(value)) return value;
  if (typeof value["path"] === "string" || typeof value["call"] === "string") {
    return wrap(value);
  }
  const encoded: Record<string, unknown> = {};
  for (const [key, item] of Object.entries(value)) {
    encoded[key] = encodeLiteralField(key, item);
  }
  return encoded;
}

/** 解包编辑器写入的字面量包装；其他值原样保留（绑定 PathRef 继续由运行时解析）。 */
export function decodeLiteralValue(value: unknown): unknown {
  if (Array.isArray(value)) return value.map((item) => decodeLiteralValue(item));
  if (!isRecord(value)) return value;
  const keys = Object.keys(value);
  if (
    keys.length === 1 &&
    keys[0] === LITERAL_JSON_KEY &&
    typeof value[LITERAL_JSON_KEY] === "string"
  ) {
    try {
      return decodeLiteralValue(JSON.parse(value[LITERAL_JSON_KEY] as string));
    } catch {
      return value;
    }
  }
  const decoded: Record<string, unknown> = {};
  for (const [key, item] of Object.entries(value)) decoded[key] = decodeLiteralValue(item);
  return decoded;
}

/** 宿主动作桥入口：解包 args 里的字面量包装。 */
export function decodeLiteralArgs(args: Record<string, unknown>): Record<string, unknown> {
  const decoded = decodeLiteralValue(args);
  return isRecord(decoded) ? decoded : args;
}
