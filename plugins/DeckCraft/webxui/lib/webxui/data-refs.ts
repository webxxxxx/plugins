/**
 * 数据模型内的引用：`{ "$wxRef": "/path/to/value" }`。
 *
 * - 只认「恰好一个 key 为 `$wxRef`，值是 `/` 开头的 JSON Pointer」的普通对象；
 * - 普通字符串永远按字面量处理，不会因为长得像路径就被当成引用；
 * - 引用可以嵌套在对象/数组中，目标也可以是对象/数组；按当前数据实时取值；
 * - 目标缺失、路径非法、循环引用都解析为 `undefined`，不抛错。
 */

export const DATA_REF_KEY = "$wxRef";

const PROTOTYPE_KEYS = new Set(["__proto__", "prototype", "constructor"]);

type PlainObject = Record<string, unknown>;

function isPlainObject(value: unknown): value is PlainObject {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

/** 是否是合法的数据引用标记。 */
export function isDataRef(value: unknown): value is { readonly $wxRef: string } {
  if (!isPlainObject(value)) return false;
  const keys = Object.keys(value);
  if (keys.length !== 1 || keys[0] !== DATA_REF_KEY) return false;
  const pointer = value[DATA_REF_KEY];
  return typeof pointer === "string" && pointer.startsWith("/");
}

/** 是否有任何字段使用 `$wxRef` 引用（用于运行时快速跳过无引用页面）。 */
export function dataModelHasRefs(root: unknown): boolean {
  const seen = new WeakSet<object>();
  const visit = (value: unknown, depth: number): boolean => {
    if (depth > 64) return false;
    if (isDataRef(value)) return true;
    if (typeof value !== "object" || value === null) return false;
    if (seen.has(value)) return false;
    seen.add(value);
    if (Array.isArray(value)) return value.some((item) => visit(item, depth + 1));
    return Object.values(value).some((item) => visit(item, depth + 1));
  };
  return visit(root, 0);
}

function readPointer(root: unknown, pointer: string): unknown {
  if (typeof root !== "object" || root === null) return undefined;
  const parts =
    pointer === "/"
      ? []
      : pointer
          .slice(1)
          .split("/")
          .map((part) => part.replace(/~1/g, "/").replace(/~0/g, "~"));
  let current: unknown = root;
  for (const part of parts) {
    if (PROTOTYPE_KEYS.has(part)) return undefined;
    if (typeof current !== "object" || current === null) return undefined;
    if (Array.isArray(current)) {
      const index = Number(part);
      if (!Number.isInteger(index) || index < 0) return undefined;
      current = current[index];
      continue;
    }
    current = Object.hasOwn(current, part)
      ? (current as Record<string, unknown>)[part]
      : undefined;
  }
  return current;
}

/**
 * 递归解析数据值里的 `$wxRef`。
 *
 * 没有引用的子树返回原引用；含引用的对象/数组返回新对象，避免改写原始
 * dataModel（引用定义本身必须保留，才能继续跟随目标变化）。
 */
export function resolveDataRefs(value: unknown, root: unknown): unknown {
  return resolveValue(value, root, []);
}

function resolveValue(value: unknown, root: unknown, stack: readonly string[]): unknown {
  if (isDataRef(value)) {
    const pointer = value[DATA_REF_KEY];
    if (stack.includes(pointer)) return undefined;
    const target = readPointer(root, pointer);
    return resolveValue(target, root, [...stack, pointer]);
  }
  if (Array.isArray(value)) {
    let changed = false;
    const next = value.map((item) => {
      const resolved = resolveValue(item, root, stack);
      if (resolved !== item) changed = true;
      return resolved;
    });
    return changed ? next : value;
  }
  if (isPlainObject(value)) {
    let changed = false;
    const next: PlainObject = {};
    for (const [key, item] of Object.entries(value)) {
      const resolved = resolveValue(item, root, stack);
      if (resolved !== item) changed = true;
      next[key] = resolved;
    }
    return changed ? next : value;
  }
  return value;
}

/**
 * 给 Svelte `$state` 数据对象套一层只读解引用的视图：读取属性时按根数据实时
 * 解析 `$wxRef`，写入仍落到原绑定路径（与原运行时语义一致）。
 *
 * 根对象必须是响应式 `$state` 对象；Proxy 的 get 会读取根上的目标字段，
 * 因此模板/派生值会随目标字段变化重新计算。
 */
export function bindDataRefs<T extends object>(root: T): T {
  if (typeof Proxy === "undefined") return root;
  return new Proxy(root, {
    get(target, property, receiver) {
      const value = Reflect.get(target, property, receiver);
      return resolveDataRefs(value, target);
    },
    set(target, property, value) {
      return Reflect.set(target, property, value);
    },
  }) as T;
}
