// 交付工作台的 hash 路由表（票 09）：纯函数，不碰 DOM/window，Node 可直接 import 单测。
// 页面控制器只通过 build/match 读写 hash，避免在业务代码里手拼路由字面量。

export const WORKBENCH_ROUTES = Object.freeze({
  project: Object.freeze({
    name: "project",
    hashKey: "project",
    param: "id",
  }),
});

function decodeParam(raw) {
  try {
    return decodeURIComponent(raw);
  } catch {
    // 非法转义（如 "%E0%A4%A"）当作不匹配，不让导航因坏 hash 抛异常。
    return null;
  }
}

function parseHashParams(hash) {
  const raw = typeof hash === "string" ? hash.replace(/^#/, "") : "";
  if (!raw) return null;
  const params = new Map();
  for (const part of raw.split("&")) {
    const index = part.indexOf("=");
    if (index <= 0) continue;
    const value = part.slice(index + 1);
    if (!value) continue;
    const decoded = decodeParam(value);
    if (decoded === null) return null;
    params.set(part.slice(0, index), decoded);
  }
  return params;
}

/** 解析 hash 成 { name, params }；空、未知或损坏的 hash 返回 null。 */
export function matchWorkbenchPath(hash) {
  const params = parseHashParams(hash);
  if (!params) return null;
  for (const route of Object.values(WORKBENCH_ROUTES)) {
    const value = params.get(route.hashKey);
    if (value === undefined) continue;
    return { name: route.name, params: { [route.param]: value } };
  }
  return null;
}

/** 按路由表生成 hash；缺参数返回空串（用于清除地址里的项目选择）。 */
export function buildWorkbenchPath(name, params = {}) {
  const route = WORKBENCH_ROUTES[name];
  if (!route) throw new Error(`未知工作台路由：${name}`);
  const value = params?.[route.param];
  if (typeof value !== "string" || !value) return "";
  return `#${route.hashKey}=${encodeURIComponent(value)}`;
}
