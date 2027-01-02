/** 文本类控件（TextField/Textarea）把绑定值转成可显示文本：对象/数组用 JSON。 */
export function displayTextValue(raw: unknown): string {
  if (raw === undefined || raw === null) return "";
  if (typeof raw === "string") return raw;
  if (typeof raw === "object") {
    try {
      return JSON.stringify(raw);
    } catch {
      return String(raw);
    }
  }
  return String(raw);
}
