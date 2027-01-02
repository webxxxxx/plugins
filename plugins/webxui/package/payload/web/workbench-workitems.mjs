// 开发 tab 的工作项渲染：实施票与 bug 聚合列表、类型筛选与新增表单。

import { iconButton } from "./workbench-icons.mjs";
import { closeDialog, openDialog } from "./dialogs.mjs";
import { ticketStatusTone } from "./workbench-model.mjs";

const STATUS_LABELS = {
  todo: "待实施",
  doing: "实施中",
  triage: "分诊中",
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
      const openDetail = () => handlers.onOpenDetail(item);
      row.addEventListener("click", (event) => {
        if (!event.target.closest("button")) openDetail();
      });

      const idCell = document.createElement("td");
      idCell.className = "wb-cell-id";
      idCell.dataset.label = "编号";
      idCell.textContent = `#${item.id}`;

      const titleCell = document.createElement("td");
      titleCell.className = "wb-cell-main";
      const title = document.createElement("button");
      title.type = "button";
      title.className = "wb-link";
      title.textContent = item.title || "（无标题）";
      title.addEventListener("click", openDetail);
      titleCell.append(title);

      const kindCell = document.createElement("td");
      kindCell.dataset.label = "类型";
      const kind = document.createElement("span");
      kind.className = "wb-kind";
      kind.textContent = item.kind === "bug" ? "缺陷" : "实施票";
      kindCell.append(kind);

      const statusCell = document.createElement("td");
      statusCell.dataset.label = "状态";
      const status = document.createElement("span");
      const triageActive = item.bugfix_active && item.bugfix_stage === "triage";
      const displayStatus =
        item.status === "done"
          ? "done"
          : triageActive
            ? "triage"
            : item.bugfix_active
              ? "doing"
              : item.status;
      status.className = `wb-badge ${ticketStatusTone(displayStatus)}`;
      status.textContent = statusLabel(displayStatus);
      statusCell.append(status);

      const actions = document.createElement("td");
      actions.className = "wb-col-actions";
      const bar = document.createElement("div");
      bar.className = "wb-table-actions";
      if (item.kind === "bug" && item.status !== "done") {
        const implement = document.createElement("button");
        implement.type = "button";
        implement.className = "wb-btn primary";
        const activeLabel = triageActive ? "分诊中" : "实施中";
        implement.textContent = item.bugfix_active ? activeLabel : "实施";
        implement.disabled = Boolean(item.bugfix_active);
        implement.title = item.bugfix_active
          ? triageActive
            ? "缺陷轻量分诊正在运行"
            : "缺陷实施流程正在运行"
          : `实施缺陷 #${item.id}`;
        if (!item.bugfix_active) {
          implement.addEventListener("click", () => handlers.onImplementBug?.(item));
        }
        bar.append(implement);
      }
      const detail = iconButton({
        icon: "info",
        label: `查看票据 #${item.id} 详情`,
        title: "查看详情",
        onClick: openDetail,
      });
      bar.append(detail);
      actions.append(bar);
      row.append(idCell, titleCell, kindCell, statusCell, actions);
      return row;
    }),
  );
}

export function renderWorkItemForm(requirements) {
  const editor = byId("wb-work-item-editor");
  openDialog(editor);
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
  closeDialog(byId("wb-work-item-editor"));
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
