/**
 * RFC 6901 JSON Pointer（子集）：空串与 `/` 都指向根。
 * WebXUI 共享这一份 JSON Pointer 解析，避免语义漂移。
 */
export function parseJsonPointer(pointer: string): string[] {
  if (pointer === "" || pointer === "/") return [];
  if (!pointer.startsWith("/")) {
    throw new Error(`JSON Pointer 必须以 / 开头：${pointer}`);
  }
  return pointer.split("/").slice(1).map(decodeSegment);
}

export function decodeSegment(segment: string): string {
  return segment.replace(/~1/g, "/").replace(/~0/g, "~");
}
