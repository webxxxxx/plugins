// 原型页面列表的 DOM 渲染：页面来自标准 Svelte 工程 webxui/pages/*.svelte，
// G2 确认状态来自源码基线 hash；页面编辑在新 Svelte 编辑器中完成。

import { iconButton } from "./workbench-icons.mjs";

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
      const confirmed = page.confirmed === true || page.status === "confirmed";
      badge.className = `wb-badge ${confirmed ? "done" : "pending"}`;
      badge.textContent = confirmed ? "已确认" : "草稿";
      statusCell.append(badge);

      const actions = document.createElement("td");
      actions.className = "wb-col-actions";
      const bar = document.createElement("div");
      bar.className = "wb-table-actions";
      bar.append(
        iconButton({
          icon: "openEditor",
          label: `在 Svelte 编辑器中打开页面 ${page.title || page.name}`,
          title: "在 Svelte 编辑器中打开",
          onClick: () => handlers.onOpenEditor(page),
        }),
      );
      actions.append(bar);
      item.append(main, nameCell, statusCell, actions);
      return item;
    }),
  );
}
