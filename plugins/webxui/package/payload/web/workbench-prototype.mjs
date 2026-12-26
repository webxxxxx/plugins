// 原型页面 CRUD 的 DOM 渲染：页面列表（含 G2 确认状态）与页面编辑表单。

function byId(id) {
  return document.getElementById(id);
}

export function renderPrototypePages(pages, handlers) {
  const list = byId("wb-prototype-pages");
  const empty = byId("wb-prototype-pages-empty");
  const rows = Array.isArray(pages) ? pages : [];
  empty.hidden = rows.length > 0;
  list.replaceChildren(
    ...rows.map((page) => {
      const item = document.createElement("li");
      item.className = "wb-page-item";
      const head = document.createElement("div");
      head.className = "wb-page-head";
      const title = document.createElement("strong");
      title.textContent = page.title || page.name;
      const name = document.createElement("span");
      name.className = "wb-meta";
      name.textContent = page.name;
      const badge = document.createElement("span");
      badge.className = `wb-badge ${page.confirmed ? "done" : "pending"}`;
      badge.textContent = page.confirmed ? "已确认" : "待确认";
      head.append(title, name, badge);
      const actions = document.createElement("div");
      actions.className = "wb-row";
      const edit = document.createElement("button");
      edit.type = "button";
      edit.className = "wb-btn";
      edit.textContent = "编辑";
      edit.addEventListener("click", () => handlers.onEdit(page));
      const remove = document.createElement("button");
      remove.type = "button";
      remove.className = "wb-btn danger";
      remove.textContent = "删除";
      remove.addEventListener("click", () => handlers.onDelete(page));
      actions.append(edit, remove);
      item.append(head, actions);
      return item;
    }),
  );
}

export function renderPrototypePageEditor(page, isNew) {
  const editor = byId("wb-prototype-page-editor");
  editor.hidden = false;
  byId("wb-prototype-page-editor-title").textContent = isNew ? "新增页面" : `编辑页面 ${page?.name || ""}`;
  byId("wb-prototype-page-name").value = page?.name || "";
  byId("wb-prototype-page-title-input").value = page?.title || "";
  const snapshot = page?.snapshot ?? { surfaceId: page?.name || "", components: [] };
  byId("wb-prototype-page-snapshot").value = JSON.stringify(snapshot, null, 2);
  byId("wb-prototype-page-editor-meta").textContent = isNew ? "" : page?.name || "";
  byId("wb-prototype-page-name").focus();
}

export function hidePrototypePageEditor() {
  byId("wb-prototype-page-editor").hidden = true;
  byId("wb-prototype-page-editor-meta").textContent = "";
}

export function readPrototypePageForm() {
  const name = byId("wb-prototype-page-name").value.trim();
  if (!name) throw new Error("页面 name 不能为空");
  const title = byId("wb-prototype-page-title-input").value.trim();
  let snapshot;
  try {
    snapshot = JSON.parse(byId("wb-prototype-page-snapshot").value || "{}");
  } catch {
    throw new Error("页面 snapshot 不是有效 JSON");
  }
  if (!snapshot || typeof snapshot !== "object" || Array.isArray(snapshot)) {
    throw new Error("页面 snapshot 必须是 JSON 对象");
  }
  if (!snapshot.surfaceId) snapshot.surfaceId = name;
  if (!Array.isArray(snapshot.components)) snapshot.components = [];
  return { name, title: title || name, snapshot };
}
