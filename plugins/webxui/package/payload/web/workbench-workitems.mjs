// 开发 tab 的工作项渲染：实施票与 bug 聚合列表、类型筛选、实施按钮与新增表单。

import { iconButton } from "./workbench-icons.mjs";

const STATUS_LABELS = {
  todo: "待实施",
  doing: "实施中",
  blocked: "被阻塞",
  done: "已完成",
};

function byId(id) {
  return document.getElementById(id);
}

function statusLabel(status) {
  return STATUS_LABELS[status] || status || "";
}

export function renderWorkItems(items, filter, handlers) {
  const all = Array.isArray(items) ? items : [];
  const rows = all.filter((item) => filter === "all" || (item.kind || "ticket") === filter);
  const list = byId("wb-tickets");
  const meta = byId("wb-tickets-meta");
  byId("wb-tickets-empty").hidden = rows.length > 0;
  byId("wb-tickets-empty").textContent = all.length > 0 ? "当前筛选下没有票据。" : "暂无实施票或缺陷。";
  const open = all.filter((item) => item.status !== "done").length;
  meta.textContent = all.length
    ? `共 ${all.length} 项 · 未完成 ${open} · 实施票 ${all.filter((item) => item.kind !== "bug").length} · 缺陷 ${all.filter((item) => item.kind === "bug").length}`
    : "";
  list.replaceChildren(
    ...rows.map((item) => {
      const row = document.createElement("tr");
      row.className = "wb-table-row";

      const main = document.createElement("td");
      main.className = "wb-cell-main";
      const title = document.createElement("strong");
      title.textContent = `#${item.id} ${item.title || ""}`;
      const metaLine = document.createElement("div");
      metaLine.className = "wb-cell-sub";
      metaLine.textContent = `来源需求：${item.requirement_title || item.requirement_id || "未归属"} · effort ${item.effort || ""}`;
      main.append(title, metaLine);
      const attachments = Array.isArray(item.attachments) ? item.attachments : [];
      if (attachments.length > 0) {
        const attachmentList = document.createElement("div");
        attachmentList.className = "wb-cell-attachments";
        attachmentList.replaceChildren(
          ...attachments.map((attachment) => {
            const open = document.createElement("button");
            open.type = "button";
            open.className = "wb-link wb-attachment-link";
            open.textContent = attachment.name || "附件";
            open.title = attachment.name || "附件";
            open.addEventListener("click", () => handlers.onViewAttachment(attachment));
            return open;
          }),
        );
        main.append(attachmentList);
      }

      const kindCell = document.createElement("td");
      const kind = document.createElement("span");
      kind.className = `wb-badge ${item.kind === "bug" ? "danger" : "pending"}`;
      kind.textContent = item.kind === "bug" ? "缺陷" : "实施票";
      kindCell.append(kind);

      const statusCell = document.createElement("td");
      const status = document.createElement("span");
      status.className = `wb-badge ${item.status === "done" ? "done" : "pending"}`;
      status.textContent = statusLabel(item.status);
      statusCell.append(status);

      const actions = document.createElement("td");
      actions.className = "wb-col-actions";
      const bar = document.createElement("div");
      bar.className = "wb-table-actions";
      const fileInput = document.createElement("input");
      fileInput.type = "file";
      fileInput.multiple = true;
      fileInput.hidden = true;
      fileInput.addEventListener("change", () => {
        const files = Array.from(fileInput.files ?? []);
        fileInput.value = "";
        handlers.onAttach(item, files);
      });
      const implement = iconButton({
        icon: "play",
        label: `实施票据 #${item.id}`,
        title: !(item.status === "todo" && item.ready === true)
          ? item.status !== "todo"
            ? `当前状态：${statusLabel(item.status)}`
            : "被阻塞项未完成"
          : "实施",
        disabled: !(item.status === "todo" && item.ready === true),
        onClick: () => handlers.onImplement(item),
      });
      const attach = iconButton({
        icon: "paperclip",
        label: `为票据 #${item.id} 添加图片/附件`,
        title: "添加图片/附件",
        onClick: () => fileInput.click(),
      });
      bar.append(implement, attach, fileInput);
      actions.append(bar);
      row.append(main, kindCell, statusCell, actions);
      return row;
    }),
  );
}

export function renderWorkItemForm(requirements) {
  const editor = byId("wb-work-item-editor");
  editor.hidden = false;
  const select = byId("wb-work-item-requirement");
  const options = [
    { value: "", label: "不关联需求（未归属开发）" },
    ...(requirements || [])
      .filter((requirement) => requirement.effort)
      .map((requirement) => ({
        value: requirement.id,
        label: `${requirement.title || requirement.id}（需求 ${requirement.id}）`,
      })),
  ];
  select.replaceChildren(
    ...options.map((option) => {
      const node = document.createElement("option");
      node.value = option.value;
      node.textContent = option.label;
      return node;
    }),
  );
  byId("wb-work-item-title").value = "";
  byId("wb-work-item-body").value = "";
  byId("wb-work-item-kind").value = "ticket";
  byId("wb-work-item-editor-meta").textContent = "";
  byId("wb-work-item-title").focus();
}

export function hideWorkItemForm() {
  byId("wb-work-item-editor").hidden = true;
}

export function readWorkItemForm() {
  const title = byId("wb-work-item-title").value.trim();
  if (!title) throw new Error("票据标题不能为空");
  const kind = byId("wb-work-item-kind").value;
  const requirementId = byId("wb-work-item-requirement").value;
  return {
    kind,
    title,
    body: byId("wb-work-item-body").value.trim(),
    ...(requirementId ? { requirement_id: requirementId } : {}),
  };
}
