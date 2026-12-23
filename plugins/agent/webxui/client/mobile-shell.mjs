// Agent 测试页的移动端壳层：全屏工作区切换与折叠输入栏（对齐旧版工作台）。
const MOBILE_QUERY = "(max-width: 760px)";
const ICON_PATHS = {
  sidebar: "M4 4h16v16H4zM9 4v16",
  close: "M6 6l12 12M18 6L6 18",
  edit: "M4 20h4l10-10-4-4L4 16v4ZM13.5 6.5l4 4",
};

function iconSvg(name, size = 15) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "1.8");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", ICON_PATHS[name] ?? ICON_PATHS.edit);
  svg.append(path);
  return svg;
}

function mobileLayout() {
  return typeof window.matchMedia === "function" && window.matchMedia(MOBILE_QUERY).matches;
}

export function installMobileShell() {
  if (document.querySelector(".agent-mobile-sidebar-toggle")) {
    return () => {};
  }
  let sidebarOpen = false;
  let composerOpen = false;
  let ignoreScrollUntil = 0;
  let media = null;

  const toggle = document.createElement("button");
  toggle.type = "button";
  toggle.className = "agent-mobile-sidebar-toggle";
  toggle.addEventListener("click", () => {
    sidebarOpen = !sidebarOpen;
    if (sidebarOpen) composerOpen = false;
    apply();
  });
  document.body.append(toggle);

  const bar = document.createElement("div");
  bar.className = "agent-mobile-composer-bar";
  const start = document.createElement("button");
  start.type = "button";
  start.className = "agent-mobile-composer-trigger";
  start.append(iconSvg("edit", 15), document.createTextNode("开始输入"));
  start.addEventListener("click", () => {
    if (!mobileLayout()) return;
    composerOpen = true;
    ignoreScrollUntil = performance.now() + 500;
    apply();
    const input = document.querySelector(".wx-composer textarea");
    input?.focus();
    const scroller = document.querySelector(".wx-transcript-viewport");
    if (scroller) scroller.scrollTop = scroller.scrollHeight;
  });
  bar.append(start);
  const main = document.querySelector("[data-a2ui-id='main']");
  if (main) main.append(bar);

  function updateToggle() {
    const title = sidebarOpen ? "隐藏工作区" : "显示工作区";
    toggle.title = title;
    toggle.setAttribute("aria-label", title);
    toggle.setAttribute("aria-expanded", String(sidebarOpen));
    toggle.replaceChildren(iconSvg(sidebarOpen ? "close" : "sidebar", 18));
  }

  function apply() {
    const mobile = mobileLayout();
    if (!mobile) {
      sidebarOpen = false;
      composerOpen = false;
    }
    document.body.classList.toggle("agent-mobile-sidebar-open", mobile && sidebarOpen);
    document.body.classList.toggle("agent-mobile-composer-open", mobile && composerOpen);
    updateToggle();
  }

  function closeSidebar() {
    if (!sidebarOpen) return;
    sidebarOpen = false;
    apply();
  }

  function onDocumentClick(event) {
    if (!mobileLayout() || !sidebarOpen) return;
    const target = event.target instanceof Element ? event.target : null;
    if (target === null) return;
    if (target.closest(".agent-session-open, .agent-sidebar-new")) {
      closeSidebar();
    }
  }

  function onScrollIntent() {
    if (!mobileLayout() || !composerOpen) return;
    if (performance.now() < ignoreScrollUntil) return;
    composerOpen = false;
    apply();
  }

  document.addEventListener("click", onDocumentClick, true);
  document.addEventListener("wheel", onScrollIntent, true);
  document.addEventListener("touchmove", onScrollIntent, true);
  window.addEventListener("resize", apply);
  media = window.matchMedia(MOBILE_QUERY);
  media.addEventListener?.("change", apply);
  apply();

  return () => {
    document.removeEventListener("click", onDocumentClick, true);
    document.removeEventListener("wheel", onScrollIntent, true);
    document.removeEventListener("touchmove", onScrollIntent, true);
    window.removeEventListener("resize", apply);
    media?.removeEventListener?.("change", apply);
    bar.remove();
    toggle.remove();
    document.body.classList.remove("agent-mobile-sidebar-open", "agent-mobile-composer-open");
  };
}
