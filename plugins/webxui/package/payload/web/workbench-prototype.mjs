// 原型页面 CRUD 的 DOM 渲染：页面列表（含 G2 确认状态）与页面编辑表单。

import { iconButton } from "./workbench-icons.mjs";
import { closeDialog, openDialog } from "./dialogs.mjs";

function byId(id) {
  return document.getElementById(id);
}

export function renderPrototypePages(pages, handlers, { stageClosed = false } = {}) {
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
      nameCell.dataset.label = "页面名";
      nameCell.textContent = page.name;

      const statusCell = document.createElement("td");
      statusCell.dataset.label = "状态";
      const badge = document.createElement("span");
      const confirmed = stageClosed || page.confirmed === true;
      badge.className = `wb-badge ${confirmed ? "done" : "pending"}`;
      badge.textContent = confirmed ? "已确认" : "待确认";
      if (stageClosed) {
        badge.title = "原型已在 G2 确认；开发阶段源码变化不会回退为待确认";
      }
      statusCell.append(badge);

      const actions = document.createElement("td");
      actions.className = "wb-col-actions";
      const bar = document.createElement("div");
      bar.className = "wb-table-actions";
      if (!confirmed && page.requirement_id) {
        bar.append(
          iconButton({
            icon: "check",
            label: `确认页面 ${page.title || page.name}`,
            title: "确认这个原型页面（该需求最后一面确认后自动完成 G2）",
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

export function renderPrototypePageEditor(page, isNew, { requirements = [], requirementId = "" } = {}) {
  const editor = byId("wb-prototype-page-editor");
  openDialog(editor);
  byId("wb-prototype-page-editor-title").textContent = isNew ? "新增页面" : `编辑页面 ${page?.name || ""}`;
  byId("wb-prototype-page-name").value = page?.name || "";
  byId("wb-prototype-page-title-input").value = page?.title || "";
  const target = byId("wb-prototype-page-requirement");
  if (target) {
    target.replaceChildren(
      ...requirements.map((requirement) => {
        const option = document.createElement("option");
        option.value = requirement.id;
        option.textContent = requirement.title || requirement.id;
        return option;
      }),
    );
    target.value =
      page?.requirement_id || requirementId || requirements[0]?.id || "";
    target.disabled = requirements.length === 0;
  }
  // 列表 API 把原始页面放在 page.page 下；兼容直接传页面对象的调用。
  const source = page?.page ?? page;
  byId("wb-prototype-page-snapshot").value = source?.source ?? page?.source ?? "";
  byId("wb-prototype-page-editor-meta").textContent = isNew ? "" : page?.name || "";
  byId("wb-prototype-page-name").focus();
}

export function hidePrototypePageEditor() {
  closeDialog(byId("wb-prototype-page-editor"));
  byId("wb-prototype-page-editor-meta").textContent = "";
}

export function defaultPrototypePageSource(title) {
  const safeTitle = JSON.stringify(String(title || ""));
  return `<script lang="ts">\n  let data = $state({ "title": ${safeTitle} });\n</script>\n\n<div data-wx-id="root" style="min-height:100vh;padding:24px;box-sizing:border-box;">\n</div>\n`;
}

export function readPrototypePageForm() {
  const name = byId("wb-prototype-page-name").value.trim();
  if (!name) throw new Error("页面 name 不能为空");
  const title = byId("wb-prototype-page-title-input").value.trim() || name;
  const rawSource = byId("wb-prototype-page-snapshot").value;
  const source = rawSource.trim() === "" ? defaultPrototypePageSource(title) : rawSource;
  const requirementId = byId("wb-prototype-page-requirement")?.value || "";
  return { name, title, source, requirement_id: requirementId };
}
