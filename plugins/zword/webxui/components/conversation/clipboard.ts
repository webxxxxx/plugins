export async function copyText(text: string): Promise<boolean> {
  try {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText !== undefined) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // 权限/非安全上下文下降级，不中断会话。
  }
  return false;
}

export function downloadText(text: string, filename: string): boolean {
  try {
    if (typeof document === "undefined" || typeof URL === "undefined") return false;
    if (typeof URL.createObjectURL !== "function") return false;
    const blob = new Blob([text], { type: "text/plain;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = filename;
    anchor.rel = "noopener";
    anchor.click();
    URL.revokeObjectURL(url);
    return true;
  } catch {
    return false;
  }
}
