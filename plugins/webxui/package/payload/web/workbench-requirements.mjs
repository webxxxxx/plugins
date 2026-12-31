// 需求 tab 的 DOM 渲染：多需求列表、编辑表单、详情、deck 地图详情。
// 状态与 RPC 编排留在 workbench.js；这里只负责把已有数据渲染成 DOM。

import { iconButton } from "./workbench-icons.mjs";
import { closeDialog, openDialog } from "./dialogs.mjs";
import { renderMarkdown } from "./workbench-markdown.mjs";
import {
  flowRunActions,
  flowRunPauseHint,
  flowRunStatusLabel,
  flowRunStepText,
  flowStepStateLabel,
  requirementPendingFailureNote,
  requirementRetryControl,
  requirementRetryDisabled,
} from "./workbench-model.mjs";

const STATUS_LABELS = {
  pending: "待实施",
  blocked: "已阻塞",
  requirement_breaking: "需求拆解中",
  g1: "待确认需求 (G1)",
  prototype: "原型设计中",
  g2: "待确认原型 (G2)",
  spec_review: "规格复核/拆票中",
  development: "开发中",
  completion_check: "完成核对中",
  completed: "已完成",
  stopped_failed: "已停止/失败",
};

export function requirementStatusLabel(status) {
  return STATUS_LABELS[status] || status || "待实施";
}

function statusTone(status) {
  if (status === "completed") return "done";
  if (status === "blocked" || status === "stopped_failed") return "danger";
  return "pending";
}

function byId(id) {
  return document.getElementById(id);
}

function textBadge(label, tone = "pending") {
  const node = document.createElement("span");
  node.className = `wb-badge ${tone}`;
  node.textContent = label;
  return node;
}

function excerpt(text, max = 80) {
  const value = String(text ?? "").replace(/\s+/g, " ").trim();
  return value.length > max ? `${value.slice(0, max)}…` : value;
}

export function renderRequirementList(requirements, selectedId, handlers) {
  const list = byId("wb-requirements");
  const empty = byId("wb-requirements-empty");
  const meta = byId("wb-requirements-meta");
  empty.hidden = requirements.length > 0;
  meta.textContent = requirements.length ? `共 ${requirements.length} 条需求` : "";
  list.replaceChildren(
    ...requirements.map((requirement) => {
      const item = document.createElement("tr");
      item.className = `wb-table-row${requirement.id === selectedId ? " selected" : ""}`;
      const select = () => handlers.onSelect(requirement.id);
      item.addEventListener("click", (event) => {
        if (!event.target.closest("button")) select();
      });

      const main = document.createElement("td");
      main.className = "wb-cell-main";
      const title = document.createElement("button");
      title.type = "button";
      title.className = "wb-link";
      title.textContent = requirement.title || requirement.id;
      title.addEventListener("click", select);
      main.append(title);

      const description = document.createElement("td");
      description.className = "wb-cell-description";
      description.dataset.label = "说明";
      const body = document.createElement("div");
      body.className = "wb-cell-sub";
      body.textContent = excerpt(requirement.body, 120) || "—";
      description.append(body);
      if (requirement.blocked) {
        const blocked = document.createElement("div");
        blocked.className = "wb-cell-sub wb-cell-warning";
        blocked.textContent = `被阻塞：${(requirement.blocked_by_unmet || []).join("、") || "有未完成的前置需求"}`;
        description.append(blocked);
      }
      if (requirement.flow_error?.message) {
        const error = document.createElement("div");
        error.className = "wb-cell-sub wb-cell-error";
        error.textContent = `流程失败：${requirement.flow_error.message}`;
        error.title = error.textContent;
        description.append(error);
      }
      const pendingNote = requirementPendingFailureNote(requirement);
      if (pendingNote) {
        const pending = document.createElement("div");
        pending.className = "wb-cell-sub wb-cell-warning";
        pending.textContent = pendingNote;
        pending.title = pendingNote;
        description.append(pending);
      }

      const statusCell = document.createElement("td");
      statusCell.dataset.label = "状态";
      statusCell.append(textBadge(requirementStatusLabel(requirement.status), statusTone(requirement.status)));

      const actions = document.createElement("td");
      actions.className = "wb-col-actions";
      const bar = document.createElement("div");
      bar.className = "wb-table-actions";
      const active = requirement.flow_active === true;
      const retry = requirement.status === "stopped_failed" || (!active && requirement.status !== "pending");
      bar.append(
        iconButton({
          icon: "play",
          label: `${
            requirement.status === "completion_check"
              ? "完成核对"
              : retry
                ? "重新启动流程"
                : "实施需求"
          } ${requirement.title || requirement.id}`,
          title: requirement.blocked
            ? "被前置需求阻塞，暂无实施"
            : pendingNote
              ? pendingNote
              : active
                ? "流程正在运行"
                : requirement.status === "completion_check"
                  ? "启动完成核对"
                  : retry
                    ? requirement.status === "stopped_failed"
                      ? "流程失败，重新启动"
                      : "继续/重新启动流程"
                    : "实施需求",
          disabled: requirementRetryDisabled(requirement, active),
          onClick: () => handlers.onImplement(requirement),
        }),
        iconButton({
          icon: "edit",
          label: `编辑需求 ${requirement.title || requirement.id}`,
          title: "编辑需求",
          disabled: requirement.status === "development" || requirement.status === "completed",
          onClick: () => handlers.onEdit(requirement),
        }),
        iconButton({
          icon: "map",
          label: `打开 deck 地图详情 ${requirement.title || requirement.id}`,
          title: requirement.effort ? "打开 deck 地图详情" : "尚未实施，暂无 deck 地图",
          disabled: !requirement.effort,
          onClick: () => handlers.onDeck(requirement),
        }),
        iconButton({
          icon: "trash",
          label: `删除需求 ${requirement.title || requirement.id}`,
          title: "删除需求",
          variant: "danger",
          disabled: !["pending", "blocked", "completed", "stopped_failed"].includes(requirement.status),
          onClick: () => handlers.onDelete(requirement),
        }),
      );
      actions.append(bar);
      item.append(main, description, statusCell, actions);
      return item;
    }),
  );
}

export function renderRequirementBlockers(requirements, selfId, selected) {
  const root = byId("wb-requirement-blockers");
  const rows = requirements.filter((requirement) => requirement.id !== selfId);
  if (rows.length === 0) {
    const empty = document.createElement("p");
    empty.className = "wb-meta";
    empty.textContent = "还没有其他需求可设为前置需求";
    root.replaceChildren(empty);
    return;
  }
  const chosen = new Set(selected || []);
  root.replaceChildren(
    ...rows.map((requirement) => {
      const label = document.createElement("label");
      label.className = "wb-check";
      const input = document.createElement("input");
      input.type = "checkbox";
      input.name = "wb-requirement-blocker";
      input.value = requirement.id;
      input.checked = chosen.has(requirement.id);
      const text = document.createElement("span");
      text.textContent = `${requirement.title || requirement.id}（${requirementStatusLabel(requirement.status)}）`;
      label.append(input, text);
      return label;
    }),
  );
}

export function selectedBlockers() {
  return [...document.querySelectorAll('input[name="wb-requirement-blocker"]:checked')].map(
    (input) => input.value,
  );
}

export function renderRequirementDetail(requirement, handlers = {}) {
  const detail = byId("wb-requirement-detail");
  if (!requirement) {
    detail.hidden = true;
    return;
  }
  detail.hidden = false;
  byId("wb-requirement-detail-title").textContent = requirement.title || requirement.id;
  const deckButton = byId("wb-requirement-detail-deck");
  if (deckButton) deckButton.hidden = !requirement.effort;
  const status = byId("wb-requirement-detail-status");
  status.textContent = requirementStatusLabel(requirement.status);
  status.className = `wb-badge ${statusTone(requirement.status)}`;
  byId("wb-requirement-detail-body").textContent = requirement.body || "";
  const blocked = byId("wb-requirement-detail-blocked");
  const unmet = requirement.blocked_by_unmet || [];
  blocked.textContent = unmet.length
    ? `被阻塞：等待 ${unmet.join("、")} 完成`
    : requirement.blocked_by?.length
      ? `前置需求：${requirement.blocked_by.join("、")}`
      : "";
  blocked.hidden = !blocked.textContent;
  byId("wb-requirement-detail-meta").textContent = requirement.effort
    ? `effort：${requirement.effort}`
    : "尚未实施，暂无 deck effort";
  const flowError = byId("wb-requirement-detail-flow-error");
  if (flowError) {
    const message = requirement.flow_error?.message || "";
    const pendingNote = requirementPendingFailureNote(requirement);
    flowError.hidden = !message && !pendingNote;
    flowError.textContent = [
      message ? `流程失败：${message}` : "",
      pendingNote,
    ]
      .filter(Boolean)
      .join("；");
    flowError.title = flowError.textContent;
  }
  const retry = byId("wb-requirement-detail-retry");
  if (retry) {
    const control = requirementRetryControl(requirement);
    retry.hidden = !control.visible;
    retry.disabled = control.disabled;
    retry.textContent = control.label;
    retry.title = control.title;
    retry.setAttribute("aria-label", `${control.label} ${requirement.title || requirement.id}`);
    retry.onclick = () => handlers.onImplement?.(requirement);
  }
  renderFlowRun(requirement, handlers);
  const tickets = Array.isArray(requirement.related_tickets) ? requirement.related_tickets : [];
  byId("wb-requirement-detail-tickets-empty").hidden = tickets.length > 0;
  byId("wb-requirement-detail-tickets").replaceChildren(
    ...tickets.map((ticket) => {
      const item = document.createElement("li");
      const link = document.createElement("button");
      link.type = "button";
      link.className = "wb-related-ticket";
      const kind = ticket.kind === "bug" ? "缺陷" : "实施票";
      link.textContent = `#${ticket.id} [${kind}] ${ticket.title || ""} · ${
        ticket.open ? "未完成" : "已完成"
      }`;
      link.title = "打开票据详情";
      link.addEventListener("click", () => handlers.onOpenTicket?.(ticket));
      item.append(link);
      return item;
    }),
  );
}

function renderFlowRun(requirement, handlers = {}) {
  const container = byId("wb-requirement-flow-run");
  if (!container) return;
  const run = requirement.flow_run;
  const status = byId("wb-flow-run-status");
  const current = byId("wb-flow-run-current");
  const hint = byId("wb-flow-run-hint");
  const actions = byId("wb-flow-run-actions");
  const steps = byId("wb-flow-run-steps");
  if (!run) {
    container.hidden = true;
    if (status) status.textContent = "";
    if (current) current.textContent = "";
    if (hint) {
      hint.textContent = "";
      hint.hidden = true;
    }
    actions?.replaceChildren();
    steps?.replaceChildren();
    return;
  }
  container.hidden = false;
  if (status) {
    status.textContent = flowRunStatusLabel(run);
    status.className = `wb-flow-run-status ${run.status || ""}`;
  }
  const list = Array.isArray(run.steps) ? run.steps : [];
  const currentStep = list.find((step) => step.id === run.current_step);
  if (current) {
    const parts = [];
    if (currentStep) parts.push(`当前步骤：${currentStep.label}`);
    if (run.pause_node) parts.push(`节点 ${run.pause_node}`);
    current.textContent = parts.join(" · ");
  }
  if (hint) {
    const pauseHint = flowRunPauseHint(run);
    hint.textContent = pauseHint;
    hint.hidden = !pauseHint;
  }
  if (actions) {
    actions.replaceChildren(
      ...flowRunActions(run).map((action) => {
        const button = document.createElement("button");
        button.type = "button";
        button.className = `wb-btn${action.danger ? " danger" : ""}`;
        button.textContent = action.label;
        button.title = action.title || action.label;
        button.setAttribute(
          "aria-label",
          `${action.label} ${requirement.title || requirement.id} 的流程`,
        );
        button.disabled = typeof handlers.onRunAction !== "function";
        button.addEventListener("click", () => handlers.onRunAction?.(action.id, requirement));
        return button;
      }),
    );
  }
  if (steps) {
    steps.replaceChildren(
      ...list.map((step, index) => {
        const item = document.createElement("li");
        item.className = "wb-flow-step";
        item.dataset.state = step.state || "pending";
        if (step.id === run.current_step) item.setAttribute("aria-current", "step");
        const stateLabel = `${step.label}：${flowStepStateLabel(step.state)}`;
        item.title = stateLabel;
        item.setAttribute("aria-label", stateLabel);
        const marker = document.createElement("span");
        marker.className = "wb-flow-step-marker";
        marker.setAttribute("aria-hidden", "true");
        marker.textContent = step.state === "done" ? "✓" : String(index + 1);
        const label = document.createElement("span");
        label.className = "wb-flow-step-label";
        label.textContent = flowRunStepText(step, requirement);
        item.append(marker, label);
        return item;
      }),
    );
  }
}

export function renderRequirementEditor({ editingId, requirements, requirement, title, body, blockers }) {
  const editor = byId("wb-requirement-editor");
  openDialog(editor);
  byId("wb-requirement-editor-title").textContent = editingId ? "编辑需求" : "新增需求";
  byId("wb-requirement-title").value = title ?? requirement?.title ?? "";
  byId("wb-requirement-body").value = body ?? requirement?.body ?? "";
  renderRequirementBlockers(requirements, editingId, blockers ?? requirement?.blocked_by ?? []);
  byId("wb-requirement-form-meta").textContent = editingId ? requirement?.id || editingId : "";
  byId("wb-requirement-body").focus();
}

export function hideRequirementEditor() {
  closeDialog(byId("wb-requirement-editor"));
  byId("wb-requirement-form-meta").textContent = "";
}

function documentBlock(title, doc) {
  const section = document.createElement("section");
  section.className = "wb-deck-doc";
  const head = document.createElement("div");
  head.className = "wb-row";
  const h4 = document.createElement("h4");
  h4.textContent = title;
  head.append(h4);
  if (doc) head.append(textBadge(String(doc.status || "open")));
  section.append(head);
  const body = document.createElement("div");
  body.className = "wb-deck-doc-body wb-markdown";
  renderMarkdown(body, doc ? doc.body || doc.title || "（空）" : "（还没有）");
  section.append(body);
  return section;
}

export function renderRequirementDeckDetail(detail) {
  const panel = byId("wb-requirement-deck-detail");
  if (!detail || detail.available === false) {
    openDialog(panel);
    byId("wb-deck-detail-meta").textContent = detail?.message || "还没有 deck 地图";
    byId("wb-deck-detail-map").replaceChildren();
    byId("wb-deck-detail-spec").replaceChildren();
    byId("wb-deck-detail-issues").replaceChildren();
    byId("wb-deck-detail-issues-empty").hidden = false;
    return;
  }
  openDialog(panel);
  byId("wb-deck-detail-meta").textContent = `需求 ${detail.requirement_id} · effort ${detail.effort} · deck snapshot`;
  byId("wb-deck-detail-map").replaceChildren(documentBlock("地图 map.md", detail.map));
  byId("wb-deck-detail-spec").replaceChildren(documentBlock("规格 spec.md", detail.spec));
  const issues = Array.isArray(detail.issues) ? detail.issues : [];
  byId("wb-deck-detail-issues-empty").hidden = issues.length > 0;
  byId("wb-deck-detail-issues").replaceChildren(
    ...issues.map((issue) => {
      const item = document.createElement("li");
      const kind = issue.kind === "bug" ? "缺陷" : "实施票";
      item.textContent = `#${issue.id} [${kind}] ${issue.title || ""} · ${issue.status || ""}`;
      return item;
    }),
  );
}

export function hideRequirementDeckDetail() {
  closeDialog(byId("wb-requirement-deck-detail"));
}
