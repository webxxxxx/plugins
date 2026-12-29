// 交付工作台视图层（票 09）：只把传入数据渲染成 DOM，用户动作交给回调；
// 不读控制器 state、不调用 RPC。与 workbench.js 分层，保持每个函数 ≤60 行。

import {
  STATUS_LABELS,
  decisionAnswerSummary,
  decisionFailureReason,
  decisionQuestionTitle,
  decisionStatusLabel,
  decisionTimes,
  formatLocalTimestamp,
  selectedQuestionFreeText,
  selectedQuestionOptions,
  ticketRows,
  ticketStatusTone,
} from "./workbench-model.mjs";
import { renderMarkdown } from "./workbench-markdown.mjs";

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

function questionOrdinal(question, index) {
  return Number.isInteger(question.ordinal) ? question.ordinal : index + 1;
}

/** 题目自带 "Q10 ..." 时去掉重复题号，题号统一由卡片徽标展示。 */
function questionTitleText(question, index, ordinal) {
  const raw = String(question.title || question.key || "").trim();
  const duplicate = new RegExp(`^[Qq]\\s*${ordinal}(?!\\d)\\s*[.、．:：)）\\-]?\\s*`);
  const stripped = raw.replace(duplicate, "").trim();
  return stripped || raw || `问题 ${ordinal}`;
}

function createOptionLabel(option, name, multiple, checked = false, disabled = false) {
  const label = document.createElement("label");
  label.className = "wb-option";
  const input = document.createElement("input");
  input.type = multiple ? "checkbox" : "radio";
  input.name = name;
  input.value = option.id;
  input.checked = checked;
  input.disabled = disabled;
  const text = document.createElement("span");
  text.className = "wb-option-text";
  text.textContent = option.label || option.id;
  label.append(input, text);
  return label;
}

function renderOptionRows(options, name, multiple, selected = [], disabled = false) {
  const rows = document.createElement("div");
  rows.className = "wb-options";
  const chosen = new Set(selected);
  for (const option of options || []) {
    rows.append(createOptionLabel(option, name, multiple, chosen.has(option.id), disabled));
  }
  return rows;
}

function renderAnswerProgress() {
  const meta = document.createElement("div");
  meta.className = "wb-answer-meta";
  const text = document.createElement("span");
  text.className = "wb-answer-progress";
  text.dataset.role = "answer-progress";
  const track = document.createElement("span");
  track.className = "wb-answer-track";
  const fill = document.createElement("span");
  fill.className = "wb-answer-fill";
  fill.dataset.role = "answer-fill";
  track.append(fill);
  meta.append(text, track);
  return meta;
}

function syncAnswerProgress(item) {
  const cards = [...item.querySelectorAll(".wb-question")];
  if (cards.length === 0) return;
  let answered = 0;
  for (const card of cards) {
    const hasSelection = [...card.querySelectorAll('input[type="radio"], input[type="checkbox"]')].some(
      (input) => input.checked,
    );
    const freeText = card.querySelector('[data-role="question-free-text"]')?.value.trim();
    const done = hasSelection || Boolean(freeText);
    card.classList.toggle("answered", done);
    if (done) answered += 1;
  }
  const progress = item.querySelector('[data-role="answer-progress"]');
  if (progress) {
    progress.textContent =
      answered === cards.length ? `已全部回答 ${answered}/${cards.length}` : `已回答 ${answered}/${cards.length}`;
  }
  const fill = item.querySelector('[data-role="answer-fill"]');
  if (fill) fill.style.width = `${cards.length ? (answered / cards.length) * 100 : 0}%`;
  const submit = item.querySelector(".wb-decision-actions .wb-btn.primary");
  if (submit) submit.disabled = answered < cards.length;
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
  const name = `decision-${decision.id}`;
  for (const option of decision.options || []) {
    options.append(createOptionLabel(option, name, false));
  }
  return options;
}

function renderQuestionFreeText(ordinal, value = "", readOnly = false) {
  const label = document.createElement("label");
  label.className = "wb-free-text wb-question-free-text";
  const caption = document.createElement("span");
  caption.textContent = "或者不选，直接填写自己的想法";
  const input = document.createElement("textarea");
  input.rows = 2;
  input.maxLength = 4000;
  input.placeholder = "不选选项也可以，直接写下你的想法";
  input.dataset.role = "question-free-text";
  input.value = value;
  input.disabled = readOnly;
  input.setAttribute("aria-label", `Q${ordinal} 自由填写`);
  label.append(caption, input);
  return label;
}

function renderQuestionOptions(
  decision,
  question,
  index,
  selected = [],
  readOnly = false,
  freeText = "",
) {
  const card = document.createElement("section");
  card.className = `wb-question${selected.length > 0 || freeText ? " answered" : ""}${readOnly ? " readonly" : ""}`;
  card.dataset.questionIndex = String(index);
  const ordinal = questionOrdinal(question, index);
  const titleText = questionTitleText(question, index, ordinal);
  card.setAttribute("aria-label", `Q${ordinal} ${titleText}`);

  const head = document.createElement("div");
  head.className = "wb-question-head";
  const ordinalBadge = document.createElement("span");
  ordinalBadge.className = "wb-question-num";
  ordinalBadge.textContent = `Q${ordinal}`;
  const title = document.createElement("h4");
  title.className = "wb-question-title";
  title.textContent = titleText;
  head.append(ordinalBadge, title);
  if (question.multiple) {
    const tag = document.createElement("span");
    tag.className = "wb-question-tag";
    tag.textContent = "多选";
    head.append(tag);
  }
  card.append(head);
  if (question.description) {
    const description = document.createElement("p");
    description.className = "wb-question-desc";
    description.textContent = question.description;
    card.append(description);
  }
  card.append(
    renderOptionRows(
      question.options,
      `decision-${decision.id}-q${index}`,
      question.multiple,
      selected,
      readOnly,
    ),
    renderQuestionFreeText(ordinal, freeText, readOnly),
  );
  return card;
}

function collectQuestionAnswers(decision, item) {
  return (decision.questions || []).map((question, index) => {
    const name = `decision-${CSS.escape(decision.id)}-q${index}`;
    const card = item.querySelector(`.wb-question[data-question-index="${index}"]`);
    const checked = [...(card?.querySelectorAll(`input[name="${name}"]:checked`) || [])];
    const freeText = card?.querySelector('[data-role="question-free-text"]')?.value.trim();
    return {
      key: question.key,
      selected: checked.map((input) => input.value),
      ...(freeText ? { freeText } : {}),
    };
  });
}

function renderFreeText() {
  const label = document.createElement("label");
  label.className = "wb-free-text";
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
  actions.className = "wb-actions wb-decision-actions";
  const skip = document.createElement("button");
  skip.type = "button";
  skip.className = "wb-btn";
  skip.textContent = "跳过";
  skip.title = "忽略这个待办，历史中记为已跳过";
  skip.addEventListener("click", () => handlers.onSkip?.(decision));
  const resolve = document.createElement("button");
  resolve.type = "button";
  resolve.className = "wb-btn primary";
  resolve.textContent = "提交";
  const hasQuestions = Array.isArray(decision.questions) && decision.questions.length > 0;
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
  actions.append(skip, resolve);
  return actions;
}

const HISTORY_CHEVRON =
  '<svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 6.5 8 10.5l4-4"/></svg>';

function appendDecisionTime(container, decision, status) {
  const { created, processed } = decisionTimes(decision);
  if (!created) return;
  const time = document.createElement("p");
  time.className = "wb-decision-time";
  const parts = [`创建 ${formatLocalTimestamp(created)}`];
  if (decision.status !== "pending" && processed) {
    parts.push(`${status} ${formatLocalTimestamp(processed)}`);
  }
  time.textContent = parts.join(" · ");
  time.title = parts.join(" · ");
  container.append(time);
}

function appendDetailField(list, label, value) {
  const textValue =
    typeof value === "string" ? value.trim() : value == null ? "" : JSON.stringify(value);
  if (!textValue) return;
  const row = document.createElement("div");
  row.className = "wb-history-field";
  const term = document.createElement("dt");
  term.textContent = label;
  const detail = document.createElement("dd");
  detail.textContent = textValue;
  row.append(term, detail);
  list.append(row);
}

function decisionResolverText(resolver) {
  if (!resolver) return "";
  if (typeof resolver === "string") return resolver;
  return [resolver.kind, resolver.auto === true ? "自动" : resolver.auto === false ? "人工" : ""]
    .filter(Boolean)
    .join(" · ");
}

function appendHistoryTimeline(body, decision) {
  const history = Array.isArray(decision.history) ? decision.history : [];
  if (!history.length) return;
  const block = document.createElement("div");
  block.className = "wb-history-block";
  const heading = document.createElement("p");
  heading.className = "wb-history-block-title";
  heading.textContent = "历史时间线";
  const list = document.createElement("ol");
  list.className = "wb-history-timeline";
  for (const row of history) {
    const item = document.createElement("li");
    const time = formatLocalTimestamp(row.at_ms);
    item.textContent = [
      row.revision != null ? `#${row.revision}` : "",
      STATUS_LABELS[row.status] || row.status || "",
      time,
      row.source || "",
      row.reason || "",
    ]
      .filter(Boolean)
      .join(" · ");
    list.append(item);
  }
  block.append(heading, list);
  body.append(block);
}

function appendRawDecision(body, decision) {
  const details = document.createElement("details");
  details.className = "wb-history-raw";
  const summary = document.createElement("summary");
  summary.textContent = "原始 JSON";
  const raw = document.createElement("pre");
  raw.textContent = JSON.stringify(decision, null, 2);
  details.append(summary, raw);
  body.append(details);
}

function renderDecisionHistoryBody(decision, bodyId) {
  const body = document.createElement("div");
  body.className = "wb-history-answers";
  body.id = bodyId;
  body.hidden = true;
  const questions = Array.isArray(decision.questions) ? decision.questions : [];
  questions.forEach((question, index) => {
    body.append(
      renderQuestionOptions(
        decision,
        question,
        index,
        selectedQuestionOptions(decision, question),
        true,
        selectedQuestionFreeText(decision, question),
      ),
    );
  });
  const { created, processed } = decisionTimes(decision);
  const resolution = decision.resolution || {};
  const list = document.createElement("dl");
  list.className = "wb-history-details";
  appendDetailField(list, "问题", decisionQuestionTitle(decision));
  appendDetailField(list, "问题原因", decision.question_reason);
  appendDetailField(list, "状态", STATUS_LABELS[decision.status] || decision.status);
  appendDetailField(list, "来源", decision.source);
  appendDetailField(list, "处理来源", decisionResolverText(decision.resolver));
  appendDetailField(list, "处理理由", resolution.rationale);
  appendDetailField(list, "置信度", resolution.confidence);
  appendDetailField(list, "创建时间", formatLocalTimestamp(created));
  appendDetailField(list, "处理时间", formatLocalTimestamp(processed));
  appendDetailField(list, "答案", decisionAnswerSummary(decision));
  appendDetailField(
    list,
    "工具",
    [decision.tool_name, decision.tool_target].filter(Boolean).join(" · "),
  );
  appendDetailField(list, "工具参数摘要", decision.tool_arguments_summary);
  if (decision.ai_recommendation?.answer) {
    appendDetailField(
      list,
      "AI 建议",
      typeof decision.ai_recommendation.answer === "string"
        ? decision.ai_recommendation.answer
        : JSON.stringify(decision.ai_recommendation.answer),
    );
  }
  if (decision.links && Object.keys(decision.links).length > 0) {
    appendDetailField(list, "链接", decision.links);
  }
  body.append(list);
  appendHistoryTimeline(body, decision);
  appendRawDecision(body, decision);
  return body;
}

function createHistoryToggle(decision, status, variant, count, bodyId) {
  const toggle = document.createElement("button");
  toggle.type = "button";
  toggle.className = "wb-item-title wb-history-toggle";
  toggle.setAttribute("aria-expanded", "false");
  toggle.setAttribute("aria-controls", bodyId);
  toggle.title = "查看详情";
  const text = document.createElement("span");
  text.className = "wb-history-title";
  text.textContent = decisionQuestionTitle(decision) || decision.id;
  const countLabel = document.createElement("span");
  countLabel.className = "wb-history-count";
  countLabel.textContent = count > 0 ? `${count} 题` : "详情";
  const chevron = document.createElement("span");
  chevron.className = "wb-history-chevron";
  chevron.innerHTML = HISTORY_CHEVRON;
  toggle.append(text, createBadge(status, variant), countLabel, chevron);
  return toggle;
}

function renderDecisionItem(decision, handlers) {
  const item = document.createElement("li");
  item.className = decision.status === "pending" ? "wb-decision pending" : "wb-decision resolved";
  item.dataset.decisionId = decision.id;
  const approvalStatus = decisionStatusLabel(decision);
  const variant =
    decision.status === "pending"
      ? "pending"
      : decision.status === "skipped"
        ? "skipped"
        : approvalStatus?.variant || "done";
  const status = approvalStatus?.text || STATUS_LABELS[decision.status] || decision.status;
  if (decision.status !== "pending") {
    const row = document.createElement("div");
    row.className = "wb-decision-resolved";
    const historyQuestions = Array.isArray(decision.questions) ? decision.questions : [];
    const bodyId = `wb-history-details-${decision.id}`;
    const toggle = createHistoryToggle(decision, status, variant, historyQuestions.length, bodyId);
    const body = renderDecisionHistoryBody(decision, bodyId);
    toggle.addEventListener("click", () => {
      const expanded = toggle.getAttribute("aria-expanded") === "true";
      toggle.setAttribute("aria-expanded", String(!expanded));
      toggle.title = expanded ? "查看详情" : "收起详情";
      body.hidden = expanded;
    });
    row.append(toggle);
    item.append(row);
    appendDecisionTime(item, decision, status);
    item.append(body);
    return item;
  }
  item.append(
    createItemTitle(decisionQuestionTitle(decision) || decision.id, createBadge(status, variant)),
  );
  appendDecisionTime(item, decision, status);
  const failureReason = decisionFailureReason(decision);
  if (failureReason) item.append(renderFailureReason(failureReason));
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
  if (questions.length > 0) item.append(renderAnswerProgress());
  if (questions.length > 0) {
    questions.forEach((question, index) => {
      item.append(renderQuestionOptions(decision, question, index));
    });
  } else {
    item.append(renderDecisionOptions(decision));
  }
  if (decision.allow_free_text) item.append(renderFreeText());
  item.append(renderResolveAction(decision, item, handlers));
  if (questions.length > 0) {
    item.addEventListener("change", () => syncAnswerProgress(item));
    item.addEventListener("input", () => syncAnswerProgress(item));
    syncAnswerProgress(item);
  }
  return item;
}

function renderFailureReason(reason) {
  const details = document.createElement("details");
  details.className = "wb-decision-reason";
  const summary = document.createElement("summary");
  summary.textContent = "查看失败原因";
  const body = document.createElement("div");
  body.className = "wb-decision-reason-body wb-markdown";
  renderMarkdown(body, reason);
  details.append(summary, body);
  return details;
}

export function renderDecisions(decisions, handlers, filter = "pending", counts = null) {
  const rows = Array.isArray(decisions) ? decisions : [];
  const pending = counts?.pending ?? rows.filter((row) => row.status === "pending").length;
  const visible = rows.filter((row) =>
    filter === "history" ? row.status !== "pending" : row.status === "pending",
  );
  const history = counts?.history ?? rows.length - pending;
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
          createBadge(ticket.statusLabel, ticketStatusTone(ticket.status)),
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
