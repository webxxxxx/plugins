// 工作台表格操作图标：统一 SVG 与可访问标签，避免各列表各写一套按钮。

const PATHS = {
  plus: '<path d="M8 3v10M3 8h10"/>',
  edit: '<path d="M3 13h10M4.5 10.5 10.5 4.5l1 1-6 6H4.5z"/>',
  openEditor:
    '<path d="M6.5 3H13v6.5M13 3 7 9M11 9v3.5H3V4.5h4"/>',
  trash:
    '<path d="M3 5h10M6 5V3h4v2M4.5 5l.6 8h5.8l.6-8M6.5 7.5v3M9.5 7.5v3"/>',
  check: '<path d="M3 8.4 6.4 11.8 13 4.6"/>',
  submit: '<path d="M2.5 8 13 3l-2.8 10L7.7 9.3zM7.7 9.3 13 3"/>',
  play: '<path d="M5 3.2 12.5 8 5 12.8z"/>',
  triage:
    '<circle cx="7" cy="7" r="4"/><path d="m10 10 3.5 3.5M5.5 7h3M7 5.5v3"/>',
  paperclip:
    '<path d="M10.5 5 5.8 9.7a2 2 0 0 0 2.8 2.8L13.5 7.6a3.5 3.5 0 0 0-5-5L3.6 7.5a5 5 0 0 0 7.1 7.1l4.1-4.1"/>',
  info: '<circle cx="8" cy="8" r="6"/><path d="M8 7v4M8 5h.01"/>',
  download: '<path d="M8 2v8M5 7l3 3 3-3M3 12.5h10"/>',
  folder: '<path d="M2 4.5h4l1.2 1.5H14v7H2z"/>',
  map: '<path d="M2.5 4.5 6 3l4 1.7L13.5 3v9L10 13.7 6 12 2.5 13.5zM6 3v9M10 4.7v9"/>',
};

export function iconSvg(name) {
  const path = PATHS[name];
  if (!path) return "";
  return `<svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" focusable="false" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">${path}</svg>`;
}

export function iconButton({
  icon,
  label,
  title = label,
  onClick,
  disabled = false,
  className = "",
  variant = "",
}) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = ["wb-icon-btn", variant, className].filter(Boolean).join(" ");
  button.innerHTML = iconSvg(icon);
  button.title = title;
  button.setAttribute("aria-label", label);
  button.disabled = disabled;
  if (onClick) button.addEventListener("click", onClick);
  return button;
}
