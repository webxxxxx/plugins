// 交付工作台视图层（票 09）：只把传入数据渲染成 DOM，用户动作交给回调；
// 不读控制器 state、不调用 RPC。与 workbench.js 分层，保持每个函数 ≤60 行。

import { STATUS_LABELS, ticketRows } from "./workbench-model.mjs";

const byId = (id) => document.getElementById(id);

function createBadge(text, variant) {
  const badge = document.createElement("span");
  badge.className = variant ? `wb-badge ${variant}` : "wb-badge";
  badge.textContent = text;
  return badge;
}

function createItemTitle(text, ...badges) {
  const title = document.createElement("p");
  title.className = "wb-item-title";
  title.textContent = text;
  title.append(...badges);
  return title;
}

function renderProjectItem(project, selectedId, handlers) {
  const item = document.createElement("li");
  const title = createItemTitle(
    project.title || project.id,
    createBadge(project.kind === "complex" ? "复杂" : "简单"),
  );
  if (project.id === selectedId) title.append(createBadge("当前", "pending"));
  const meta = document.createElement("p");
  meta.className = "wb-meta";
  meta.textContent = project.workspace;
  const open = document.createElement("button");
  open.type = "button";
  open.className = "wb-btn";
  open.textContent = "打开";
  open.setAttribute("aria-label", `打开项目 ${project.title || project.id}`);
  open.addEventListener("click", () => handlers.onSelectProject(project.id));
  item.append(title, meta, open);
  return item;
}

export function renderProjects(projects, selectedId, handlers) {
  byId("wb-projects").replaceChildren(
    ...projects.map((project) => renderProjectItem(project, selectedId, handlers)),
  );
  byId("wb-projects-empty").hidden = projects.length > 0;
}

function renderDecisionOptions(decision) {
  const options = document.createElement("fieldset");
  options.className = "wb-options";
  const legend = document.createElement("legend");
  legend.textContent = "选择答案";
  options.append(legend);
  for (const option of decision.options || []) {
    const label = document.createElement("label");
    const input = document.createElement("input");
    input.type = "radio";
    input.name = `decision-${decision.id}`;
    input.value = option.id;
    label.append(input, document.createTextNode(option.label || option.id));
    options.append(label);
  }
  return options;
}

function renderQuestionOptions(decision, question, index) {
  const options = document.createElement("fieldset");
  options.className = "wb-options";
  const legend = document.createElement("legend");
  const ordinal = Number.isInteger(question.ordinal) ? question.ordinal : index + 1;
  legend.textContent = `Q${ordinal} ${question.title || question.key || ""}${
    question.multiple ? "（多选）" : ""
  }`;
  options.append(legend);
  const name = `decision-${decision.id}-q${index}`;
  for (const option of question.options || []) {
    const label = document.createElement("label");
    const input = document.createElement("input");
    input.type = question.multiple ? "checkbox" : "radio";
    input.name = name;
    input.value = option.id;
    label.append(input, document.createTextNode(option.label || option.id));
    options.append(label);
  }
  return options;
}

function collectQuestionAnswers(decision, item) {
  return (decision.questions || []).map((question, index) => {
    const name = `decision-${CSS.escape(decision.id)}-q${index}`;
    const checked = [...item.querySelectorAll(`input[name="${name}"]:checked`)];
    return { key: question.key, selected: checked.map((input) => input.value) };
  });
}

function renderFreeText() {
  const label = document.createElement("label");
  label.textContent = "自由文本";
  const input = document.createElement("input");
  input.type = "text";
  input.placeholder = "也可以直接填写自己的答案";
  input.dataset.role = "free-text";
  label.append(input);
  return label;
}

function renderResolveAction(decision, item, handlers) {
  const actions = document.createElement("div");
  actions.className = "wb-actions";
  const resolve = document.createElement("button");
  resolve.type = "button";
  resolve.className = "wb-btn primary";
  resolve.textContent = "提交决定";
  const hasQuestions = Array.isArray(decision.questions) && decision.questions.length > 0;
  resolve.textContent = hasQuestions ? "一次提交全部回答" : "提交决定";
  resolve.addEventListener("click", () => {
    const free = item.querySelector('[data-role="free-text"]');
    if (hasQuestions) {
      handlers.onResolve(decision, { answers: collectQuestionAnswers(decision, item) });
      return;
    }
    const checked = item.querySelector(`input[name="decision-${CSS.escape(decision.id)}"]:checked`);
    handlers.onResolve(decision, {
      optionId: checked?.value || "",
      freeText: free?.value || "",
    });
  });
  actions.append(resolve);
  return actions;
}

function renderReopenAction(decision, handlers) {
  const actions = document.createElement("div");
  actions.className = "wb-actions";
  const reopen = document.createElement("button");
  reopen.type = "button";
  reopen.className = "wb-btn";
  reopen.textContent = "重开";
  reopen.addEventListener("click", () => handlers.onReopen(decision));
  actions.append(reopen);
  return actions;
}

function renderDecisionItem(decision, handlers) {
  const item = document.createElement("li");
  item.className = decision.status === "pending" ? "wb-decision pending" : "wb-decision resolved";
  item.dataset.decisionId = decision.id;
  const variant = decision.status === "pending" ? "pending" : "done";
  const status = STATUS_LABELS[decision.status] || decision.status;
  const title = createItemTitle(decision.question || decision.id, createBadge(status, variant));
  if (decision.status !== "pending") {
    const row = document.createElement("div");
    row.className = "wb-decision-resolved";
    row.append(title, renderReopenAction(decision, handlers));
    item.append(row);
    return item;
  }
  item.append(title);
  if (decision.source === "agent.approval" && (decision.tool_target || decision.tool_name)) {
    const tool = document.createElement("div");
    tool.className = "wb-decision-tool";
    const method = document.createElement("div");
    method.className = "wb-decision-tool-name";
    const label = document.createElement("span");
    label.textContent = "调用工具";
    const name = document.createElement("code");
    name.textContent = decision.tool_target || decision.tool_name;
    method.append(label, name);
    tool.append(method);
    if (decision.tool_arguments_summary) {
      const args = document.createElement("pre");
      args.className = "wb-decision-tool-args";
      args.textContent = decision.tool_arguments_summary;
      tool.append(args);
    }
    item.append(tool);
  }
  if (decision.ai_recommendation?.answer) {
    const recommendation = document.createElement("p");
    recommendation.className = "wb-meta";
    recommendation.textContent = `AI 建议：${JSON.stringify(decision.ai_recommendation.answer)}`;
    item.append(recommendation);
  }
  const questions = Array.isArray(decision.questions) ? decision.questions : [];
  if (questions.length > 0) {
    questions.forEach((question, index) => {
      const fieldset = renderQuestionOptions(decision, question, index);
      if (question.description) {
        const description = document.createElement("p");
        description.className = "wb-meta";
        description.textContent = question.description;
        fieldset.insertBefore(description, fieldset.children[1] || null);
      }
      item.append(fieldset);
    });
  } else {
    item.append(renderDecisionOptions(decision));
  }
  if (decision.allow_free_text) item.append(renderFreeText());
  item.append(renderResolveAction(decision, item, handlers));
  return item;
}

export function renderDecisions(decisions, handlers, filter = "pending") {
  const rows = Array.isArray(decisions) ? decisions : [];
  const pending = rows.filter((row) => row.status === "pending").length;
  const visible = rows.filter((row) =>
    filter === "history" ? row.status !== "pending" : row.status === "pending",
  );
  const history = rows.length - pending;
  byId("wb-decisions-count").textContent = `待处理 ${pending} · 历史 ${history}`;
  const empty = byId("wb-decisions-empty");
  empty.hidden = visible.length > 0;
  empty.textContent = filter === "history" ? "暂无历史待办。" : "当前没有待处理的待办。";
  byId("wb-decisions").replaceChildren(
    ...visible.map((decision) => renderDecisionItem(decision, handlers)),
  );
}

export function renderRequirementAttachments(existing, pending, handlers) {
  const list = byId("wb-requirement-attachments");
  const rows = [
    ...(existing || []).map((attachment, index) => ({
      name: attachment?.name || "附件",
      stateLabel: "已保存",
      onRemove: () => handlers.onRemoveExisting(index),
    })),
    ...(pending || []).map((file, index) => ({
      name: file?.name || "附件",
      stateLabel: "待上传",
      onRemove: () => handlers.onRemovePending(index),
    })),
  ];
  list.hidden = rows.length === 0;
  list.replaceChildren(
    ...rows.map((row) => {
      const item = document.createElement("li");
      item.className = "wb-attachment";
      const name = document.createElement("span");
      name.className = "wb-attachment-name";
      name.textContent = row.name;
      name.title = row.name;
      const stateLabel = document.createElement("span");
      stateLabel.className = "wb-attachment-state";
      stateLabel.textContent = row.stateLabel;
      const remove = document.createElement("button");
      remove.type = "button";
      remove.className = "wb-btn";
      remove.textContent = "移除";
      remove.setAttribute("aria-label", `移除附件 ${row.name}`);
      remove.addEventListener("click", row.onRemove);
      item.append(name, stateLabel, remove);
      return item;
    }),
  );
}

export function renderTickets(tickets) {
  const rows = ticketRows(tickets);
  const done = rows.filter((row) => row.status === "done").length;
  byId("wb-tickets-meta").textContent = rows.length ? `完成 ${done}/${rows.length}` : "";
  byId("wb-tickets-empty").hidden = rows.length > 0;
  byId("wb-tickets").replaceChildren(
    ...rows.map((ticket) => {
      const item = document.createElement("li");
      item.append(
        createItemTitle(
          `${ticket.id} ${ticket.title}`,
          createBadge(ticket.statusLabel, ticket.status === "done" ? "done" : "pending"),
        ),
      );
      if (ticket.blockers.length) {
        const blockers = document.createElement("p");
        blockers.className = "wb-meta";
        blockers.textContent = `阻塞于：${ticket.blockers.join(", ")}`;
        item.append(blockers);
      }
      return item;
    }),
  );
}
