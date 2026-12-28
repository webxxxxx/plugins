/**
 * 手机窄屏上的项目树折叠。
 *
 * 展开时树占满页面上方；选中页面后自动收起，把主窗口让给预览。折叠后只在
 * 主窗口顶栏左侧保留展开图标，点击展开。桌面端由 CSS 忽略折叠状态。
 */
const MOBILE_QUERY = "(max-width: 760px)";

export function createTreeFold() {
  const app = document.querySelector(".app");
  const collapse = document.getElementById("tree-collapse");
  const expand = document.getElementById("tree-expand");

  function isMobile() {
    return typeof window.matchMedia === "function" && window.matchMedia(MOBILE_QUERY).matches;
  }

  function set(collapsed) {
    app?.classList.toggle("is-tree-collapsed", collapsed);
    collapse?.setAttribute("aria-expanded", String(!collapsed));
    expand?.setAttribute("aria-expanded", String(!collapsed));
  }

  collapse?.addEventListener("click", () => {
    set(true);
    expand?.focus({ preventScroll: true });
  });
  expand?.addEventListener("click", () => {
    set(false);
    collapse?.focus({ preventScroll: true });
  });

  return { set, isMobile };
}
