// 需求 tab 的 DOM 渲染：多需求列表、编辑表单、详情、deck 地图详情。
// 状态与 RPC 编排留在 workbench.js；这里只负责把已有数据渲染成 DOM。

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
      const item = document.createElement("li");
      item.className = `wb-req-item${requirement.id === selectedId ? " selected" : ""}`;
      const button = document.createElement("button");
      button.type = "button";
      button.className = "wb-req-select";
      button.setAttribute("aria-pressed", String(requirement.id === selectedId));
      const head = document.createElement("span");
      head.className = "wb-req-item-head";
      const title = document.createElement("strong");
      title.textContent = requirement.title || requirement.id;
      head.append(title, textBadge(requirementStatusLabel(requirement.status), statusTone(requirement.status)));
      const body = document.createElement("span");
      body.className = "wb-req-item-body";
      body.textContent = excerpt(requirement.body);
      button.append(head, body);
      if (requirement.blocked) {
        const blocked = document.createElement("span");
        blocked.className = "wb-meta";
        blocked.textContent = `被阻塞：${(requirement.blocked_by_unmet || []).join("、") || "有未完成的前置需求"}`;
        button.append(blocked);
      }
      button.addEventListener("click", () => handlers.onSelect(requirement.id));
      item.append(button);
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

export function renderRequirementDetail(requirement, handlers) {
  const detail = byId("wb-requirement-detail");
  if (!requirement) {
    detail.hidden = true;
    return;
  }
  detail.hidden = false;
  byId("wb-requirement-detail-title").textContent = requirement.title || requirement.id;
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
  const implement = byId("wb-requirement-implement");
  implement.disabled = requirement.status !== "pending" || requirement.blocked === true;
  implement.title = requirement.blocked
    ? "被前置需求阻塞，暂无实施"
    : requirement.status !== "pending"
      ? `当前状态：${requirementStatusLabel(requirement.status)}`
      : "";
  byId("wb-requirement-edit").disabled =
    requirement.status === "development" || requirement.status === "completed";
  byId("wb-requirement-delete").disabled = !["pending", "blocked", "completed", "stopped_failed"].includes(
    requirement.status,
  );
  const deckButton = byId("wb-requirement-deck");
  deckButton.disabled = !requirement.effort;
  deckButton.title = requirement.effort ? "" : "尚未实施，暂无 deck 地图";
  const tickets = Array.isArray(requirement.related_tickets) ? requirement.related_tickets : [];
  byId("wb-requirement-detail-tickets-empty").hidden = tickets.length > 0;
  byId("wb-requirement-detail-tickets").replaceChildren(
    ...tickets.map((ticket) => {
      const item = document.createElement("li");
      const kind = ticket.kind === "bug" ? "缺陷" : "实施票";
      item.textContent = `#${ticket.id} [${kind}] ${ticket.title || ""} · ${
        ticket.open ? "未完成" : "已完成"
      }`;
      return item;
    }),
  );
}

export function renderRequirementEditor({ editingId, requirements, requirement, title, body, blockers }) {
  const editor = byId("wb-requirement-editor");
  editor.hidden = false;
  byId("wb-requirement-editor-title").textContent = editingId ? "编辑需求" : "新增需求";
  byId("wb-requirement-title").value = title ?? requirement?.title ?? "";
  byId("wb-requirement-body").value = body ?? requirement?.body ?? "";
  renderRequirementBlockers(requirements, editingId, blockers ?? requirement?.blocked_by ?? []);
  byId("wb-requirement-form-meta").textContent = editingId ? requirement?.id || editingId : "";
  byId("wb-requirement-body").focus();
}

export function hideRequirementEditor() {
  byId("wb-requirement-editor").hidden = true;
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
  const body = document.createElement("pre");
  body.className = "wb-deck-doc-body";
  body.textContent = doc ? doc.body || doc.title || "（空）" : "（还没有）";
  section.append(body);
  return section;
}

export function renderRequirementDeckDetail(detail) {
  const panel = byId("wb-requirement-deck-detail");
  if (!detail || detail.available === false) {
    panel.hidden = false;
    byId("wb-deck-detail-meta").textContent = detail?.message || "还没有 deck 地图";
    byId("wb-deck-detail-map").replaceChildren();
    byId("wb-deck-detail-spec").replaceChildren();
    byId("wb-deck-detail-issues").replaceChildren();
    byId("wb-deck-detail-issues-empty").hidden = false;
    return;
  }
  panel.hidden = false;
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
  byId("wb-requirement-deck-detail").hidden = true;
}
