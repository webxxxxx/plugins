const SCROLL_SELECTOR = "[data-webxui-scroll]";
function documentOf(root) {
  if (root instanceof Document) return root;
  return root.ownerDocument ?? document;
}
function cssString(value) {
  return value.replaceAll("\\", "\\\\").replaceAll('"', '\\"');
}
function escapedId(value, doc) {
  const css = doc.defaultView?.CSS;
  if (css !== void 0 && typeof css.escape === "function") return css.escape(value);
  return value.replace(/[^a-zA-Z0-9_-]/g, "\\$&");
}
function elementPath(root, element) {
  const parts = [];
  let current = element;
  while (current !== null && current !== root && current !== document.documentElement) {
    const parent = current.parentElement;
    if (parent === null) break;
    const index = [...parent.children].indexOf(current) + 1;
    parts.unshift(`${current.tagName.toLowerCase()}:nth-child(${index})`);
    current = parent;
  }
  return parts.join(" > ");
}
function selectorOf(element, doc) {
  if (element === null || element === doc.body) return null;
  const a2uiId = element.getAttribute("data-a2ui-id");
  if (a2uiId !== null && a2uiId !== "") {
    return `[data-a2ui-id="${cssString(a2uiId)}"]`;
  }
  const id = element.getAttribute("id");
  if (id !== null && id !== "") return `#${escapedId(id, doc)}`;
  const owner = element.closest("[data-a2ui-id]");
  if (owner !== null) {
    const ownerId = owner.getAttribute("data-a2ui-id");
    if (ownerId !== null && ownerId !== "") {
      const tag = element.tagName.toLowerCase();
      return `[data-a2ui-id="${cssString(ownerId)}"] ${tag}`;
    }
  }
  return null;
}
function containerKeys(root) {
  const keys = /* @__PURE__ */ new Map();
  for (const element of root.querySelectorAll(SCROLL_SELECTOR)) {
    const explicit = element.getAttribute("data-webxui-scroll");
    const key = explicit !== null && explicit !== "" ? explicit : elementPath(root, element);
    keys.set(key, element);
  }
  return keys;
}
function captureScroll(root, win) {
  const doc = documentOf(root);
  const containers = {};
  for (const [key, element] of containerKeys(root)) {
    containers[key] = { x: element.scrollLeft, y: element.scrollTop };
  }
  const active = doc.activeElement;
  const focus = active instanceof Element && root.contains(active) ? selectorOf(active, doc) : null;
  return {
    x: win.scrollX,
    y: win.scrollY,
    ...Object.keys(containers).length > 0 ? { containers } : {},
    focus
  };
}
function restoreScroll(snapshot, root, win) {
  if (snapshot === void 0) return;
  try {
    win.scrollTo(snapshot.x, snapshot.y);
  } catch {
  }
  if (snapshot.containers === void 0) return;
  const elements = containerKeys(root);
  for (const [key, position] of Object.entries(snapshot.containers)) {
    const element = elements.get(key);
    if (element === void 0) continue;
    element.scrollLeft = position.x;
    element.scrollTop = position.y;
  }
}
function resetScroll(win) {
  try {
    win.scrollTo(0, 0);
  } catch {
  }
}
function restoreFocus(selector, root) {
  if (selector === null || selector === void 0) return false;
  const element = root.querySelector(selector);
  if (!(element instanceof HTMLElement)) return false;
  element.focus();
  const doc = documentOf(root);
  return doc.activeElement === element || element.contains(doc.activeElement);
}
export {
  captureScroll,
  resetScroll,
  restoreFocus,
  restoreScroll
};
