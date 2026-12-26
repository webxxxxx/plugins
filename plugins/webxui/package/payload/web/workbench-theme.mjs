// 系统主题桥（票 09）：生成的设计 token 只认 [data-theme="dark"]，
// 这里把 prefers-color-scheme 同步到 <html data-theme>，不手写任何颜色。

export function syncSystemTheme(
  root = document.documentElement,
  media = globalThis.matchMedia?.("(prefers-color-scheme: dark)"),
) {
  if (!root || !media) return () => {};
  const apply = () => {
    root.dataset.theme = media.matches ? "dark" : "";
  };
  apply();
  media.addEventListener?.("change", apply);
  return () => media.removeEventListener?.("change", apply);
}
