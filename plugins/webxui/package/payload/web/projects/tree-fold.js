/**
 * 手机窄屏上的项目列表/主窗口切换。
 *
 * 默认只显示项目列表；选中项目、分组、页面或数据表后收起列表，只显示主窗口。
 * 主窗口顶栏左侧的返回按钮把界面切回项目列表。桌面端由 CSS 忽略该状态，
 * 始终同时显示左右两栏。
 */
const MOBILE_QUERY = "(max-width: 760px)";

export function createTreeFold() {
  const app = document.querySelector(".app");
  const back = document.getElementById("tree-expand");

  function isMobile() {
    return typeof window.matchMedia === "function" && window.matchMedia(MOBILE_QUERY).matches;
  }

  function set(collapsed) {
    app?.classList.toggle("is-tree-collapsed", collapsed);
    back?.setAttribute("aria-expanded", String(!collapsed));
  }

  back?.addEventListener("click", () => {
    set(false);
    const firstRow = app?.querySelector("#tree .row");
    (firstRow ?? document.getElementById("new-project"))?.focus({ preventScroll: true });
  });

  return { set, isMobile };
}
