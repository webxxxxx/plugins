// 主题初始化与切换：偏好写入 localStorage，未显式选择时跟随系统。
const STORAGE_KEY = "agent.theme";

function mediaQuery() {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return null;
  return window.matchMedia("(prefers-color-scheme: dark)");
}

function storedTheme() {
  if (typeof window === "undefined") return null;
  try {
    const value = window.localStorage.getItem(STORAGE_KEY);
    return value === "dark" || value === "light" ? value : null;
  } catch {
    return null;
  }
}

export function getTheme() {
  if (typeof document === "undefined") return "light";
  return document.documentElement.getAttribute("data-theme") === "dark" ? "dark" : "light";
}

export function applyTheme(theme, { persist = false } = {}) {
  const next = theme === "dark" ? "dark" : "light";
  if (typeof document !== "undefined") {
    document.documentElement.setAttribute("data-theme", next);
    globalThis.window?.dispatchEvent?.(
      new CustomEvent("agent-theme-change", { detail: { theme: next } }),
    );
  }
  if (persist && typeof window !== "undefined") {
    try {
      window.localStorage.setItem(STORAGE_KEY, next);
    } catch {
      // 隐私模式等无法写入存储时只切换当前会话的主题。
    }
  }
  return next;
}

export function initTheme() {
  const preferred = mediaQuery()?.matches === true ? "dark" : "light";
  applyTheme(storedTheme() ?? preferred);
  const query = mediaQuery();
  const onChange = (event) => {
    if (storedTheme() !== null) return;
    applyTheme(event.matches ? "dark" : "light");
  };
  query?.addEventListener?.("change", onChange);
  return () => query?.removeEventListener?.("change", onChange);
}

export function toggleTheme() {
  return applyTheme(getTheme() === "dark" ? "light" : "dark", { persist: true });
}
