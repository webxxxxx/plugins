// 开发 tab 的工作项渲染：实施票与 bug 聚合列表、类型筛选、实施按钮与新增表单。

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
      const row = document.createElement("li");
      const head = document.createElement("div");
      head.className = "wb-work-item-head";
      const title = document.createElement("strong");
      title.textContent = `#${item.id} ${item.title || ""}`;
      const kind = document.createElement("span");
      kind.className = `wb-badge ${item.kind === "bug" ? "danger" : "pending"}`;
      kind.textContent = item.kind === "bug" ? "缺陷" : "实施票";
      const status = document.createElement("span");
      status.className = `wb-badge ${item.status === "done" ? "done" : "pending"}`;
      status.textContent = statusLabel(item.status);
      head.append(title, kind, status);
      const metaLine = document.createElement("div");
      metaLine.className = "wb-meta";
      metaLine.textContent = `来源需求：${item.requirement_title || item.requirement_id || "未归属"} · effort ${item.effort || ""}`;
      const attachments = Array.isArray(item.attachments) ? item.attachments : [];
      const attachmentList = document.createElement("ul");
      attachmentList.className = "wb-attachments";
      attachmentList.hidden = attachments.length === 0;
      attachmentList.replaceChildren(
        ...attachments.map((attachment) => {
          const attachmentItem = document.createElement("li");
          attachmentItem.className = "wb-attachment";
          const open = document.createElement("button");
          open.type = "button";
          open.className = "wb-btn wb-attachment-name";
          open.textContent = attachment.name || "附件";
          open.title = attachment.name || "附件";
          open.addEventListener("click", () => handlers.onViewAttachment(attachment));
          attachmentItem.append(open);
          return attachmentItem;
        }),
      );
      const attachRow = document.createElement("div");
      attachRow.className = "wb-row";
      const fileInput = document.createElement("input");
      fileInput.type = "file";
      fileInput.multiple = true;
      fileInput.hidden = true;
      const attachButton = document.createElement("button");
      attachButton.type = "button";
      attachButton.className = "wb-btn";
      attachButton.textContent = "添加图片/附件";
      attachButton.addEventListener("click", () => fileInput.click());
      fileInput.addEventListener("change", () => {
        const files = Array.from(fileInput.files ?? []);
        fileInput.value = "";
        handlers.onAttach(item, files);
      });
      attachRow.append(fileInput, attachButton);
      const actions = document.createElement("div");
      actions.className = "wb-row";
      const implement = document.createElement("button");
      implement.type = "button";
      implement.className = "wb-btn primary";
      implement.textContent = "实施";
      implement.disabled = !(item.status === "todo" && item.ready === true);
      implement.title = implement.disabled
        ? item.status !== "todo"
          ? `当前状态：${statusLabel(item.status)}`
          : "被阻塞项未完成"
        : "";
      implement.addEventListener("click", () => handlers.onImplement(item));
      actions.append(implement);
      row.append(head, metaLine, attachmentList, attachRow, actions);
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
