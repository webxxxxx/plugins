// 原型页面 CRUD 的 DOM 渲染：页面列表（含 G2 确认状态）与页面编辑表单。

import { iconButton } from "./workbench-icons.mjs";
import { closeModal, openModal } from "./workbench-dialogs.mjs";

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
      const item = document.createElement("tr");
      item.className = "wb-table-row";

      const main = document.createElement("td");
      main.className = "wb-cell-main";
      const title = document.createElement("strong");
      title.textContent = page.title || page.name;
      main.append(title);

      const nameCell = document.createElement("td");
      nameCell.className = "wb-cell-mono";
      nameCell.textContent = page.name;

      const statusCell = document.createElement("td");
      const badge = document.createElement("span");
      badge.className = `wb-badge ${page.confirmed ? "done" : "pending"}`;
      badge.textContent = page.confirmed ? "已确认" : "待确认";
      statusCell.append(badge);

      const actions = document.createElement("td");
      actions.className = "wb-col-actions";
      const bar = document.createElement("div");
      bar.className = "wb-table-actions";
      if (!page.confirmed) {
        bar.append(
          iconButton({
            icon: "submit",
            label: `提交原型 ${page.title || page.name}`,
            title: "提交原型（进入 G2 审核，推进 flow）",
            onClick: () => handlers.onSubmit(page),
          }),
          iconButton({
            icon: "check",
            label: `确认页面 ${page.title || page.name}`,
            title: "确认页面（写入 G2 确认快照，不推进 flow）",
            onClick: () => handlers.onConfirm(page),
          }),
        );
      }
      bar.append(
        iconButton({
          icon: "openEditor",
          label: `在 WebXUI 编辑器中打开页面 ${page.title || page.name}`,
          title: "在 WebXUI 编辑器中打开",
          onClick: () => handlers.onOpenEditor(page),
        }),
        iconButton({
          icon: "edit",
          label: `编辑页面 ${page.title || page.name}`,
          title: "编辑页面（工作台内容编辑）",
          onClick: () => handlers.onEdit(page),
        }),
        iconButton({
          icon: "trash",
          label: `删除页面 ${page.title || page.name}`,
          title: "删除页面",
          variant: "danger",
          onClick: () => handlers.onDelete(page),
        }),
      );
      actions.append(bar);
      item.append(main, nameCell, statusCell, actions);
      return item;
    }),
  );
}

export function renderPrototypePageEditor(page, isNew) {
  const editor = byId("wb-prototype-page-editor");
  openModal(editor);
  byId("wb-prototype-page-editor-title").textContent = isNew ? "新增页面" : `编辑页面 ${page?.name || ""}`;
  byId("wb-prototype-page-name").value = page?.name || "";
  byId("wb-prototype-page-title-input").value = page?.title || "";
  // 列表 API 把原始页面（含 snapshot）放在 page.page 下；兼容直接传页面对象的调用。
  const source = page?.page ?? page;
  const snapshot = source?.snapshot ?? page?.snapshot ?? {
    surfaceId: source?.name || page?.name || "",
    components: [],
  };
  byId("wb-prototype-page-snapshot").value = JSON.stringify(snapshot, null, 2);
  byId("wb-prototype-page-editor-meta").textContent = isNew ? "" : page?.name || "";
  byId("wb-prototype-page-name").focus();
}

export function hidePrototypePageEditor() {
  closeModal(byId("wb-prototype-page-editor"));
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
