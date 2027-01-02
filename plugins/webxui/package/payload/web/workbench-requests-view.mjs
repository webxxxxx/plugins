// Flow Request 待办 DOM 渲染（ADR-0189）：只读 controller 状态与回调，不直接请求。

import {
  describeRequestSchema,
  questionDescriptionIntro,
  templateForRequest,
} from "./workbench-request-schema.mjs";
import {
  deadlineInfo,
  formatAnswer,
  formatApprovalAnswer,
  requestKindLabel,
  requestOutcomeLabel,
  requestStatusLabel,
  requestTitleLabel,
  templateLabel,
} from "./workbench-requests-model.mjs";
import { renderField } from "./workbench-request-fields.mjs";
import { el } from "./workbench-dom.mjs";

const byId = (id) => document.getElementById(id);

function badge(text, variant = "") {
  return el("span", variant ? `wb-badge ${variant}` : "wb-badge", text);
}

function encodeGroupKey(key) {
  return encodeURIComponent(key);
}

function isApprovalRequest(request) {
  return request?.kind === "approval";
}

function isQuestionRequest(request) {
  return request?.kind === "question";
}

function isGateRequest(request) {
  return request?.kind === "gate";
}

function isRecoveryRequest(request) {
  return request?.kind === "recovery";
}

function isSelectionRequest(request) {
  return isQuestionRequest(request) || isGateRequest(request) || isRecoveryRequest(request);
}

function visibleRequestDescription(request) {
  if (isApprovalRequest(request)) return "";
  if (isSelectionRequest(request)) {
    return questionDescriptionIntro(request.description);
  }
  return request.description || "";
}

function renderReadOnlySelection(request) {
  const wrap = el("div", "wb-request-readonly-question");
  const answer = request.answer;
  const answers = answer && typeof answer === "object" && !Array.isArray(answer) ? answer : {};
  const form = describeRequestSchema(request);
  let renderedOptions = false;
  let renderedText = false;
  for (const field of form.fields) {
    const raw = answers[field.name];
    const selected = new Set(
      Array.isArray(raw)
        ? raw.filter((value) => typeof value === "string")
        : typeof raw === "string" && raw
          ? [raw]
          : [],
    );
    if (field.options?.length) {
      renderedOptions = true;
      const fieldset = el("fieldset", "wb-request-options wb-request-options-readonly");
      fieldset.append(el("legend", "", field.label));
      for (const option of field.options) {
        const chosen = selected.has(option.value);
        const row = el(
          "div",
          `wb-option wb-option-readonly${chosen ? " is-selected" : ""}`,
        );
        row.dataset.optionValue = option.value;
        row.append(el("span", "wb-option-text", option.label));
        if (option.recommended) {
          row.append(el("span", "wb-badge wb-option-recommended", "推荐"));
        }
        if (chosen) row.append(el("span", "wb-badge done", "已选"));
        fieldset.append(row);
      }
      wrap.append(fieldset);
    } else if (field.kind === "string") {
      const text = typeof raw === "string" ? raw.trim() : "";
      if (text) {
        wrap.append(el("p", "wb-meta wb-request-readonly-text", `${field.label}：${text}`));
        renderedText = true;
      }
    } else if (
      field.kind === "json" &&
      Object.prototype.hasOwnProperty.call(answers, field.name) &&
      raw !== undefined
    ) {
      const label = field.name === "output" ? "输出" : field.label;
      wrap.append(el("p", "wb-meta", `${label}：`));
      const output = el("pre", "wb-request-answer");
      output.textContent = formatAnswer(raw);
      wrap.append(output);
      renderedText = true;
    }
  }
  if (Object.keys(answers).length === 0 || (!renderedOptions && !renderedText)) {
    wrap.append(el("p", "wb-meta", `（未提交答案 · ${requestOutcomeLabel(request)}）`));
  }
  return wrap;
}

function decodeGroupKey(value) {
  try {
    return decodeURIComponent(value || "");
  } catch {
    return value || "";
  }
}

function renderRequestItem(detail, request, position = null) {
  const item = document.createElement("fieldset");
  item.className = "wb-request-item";
  item.dataset.requestItem = request.id;
  const legend = document.createElement("legend");
  const showTitle = (detail.group?.requests?.length ?? 0) > 1;
  if (position) {
    legend.append(
      el("span", "wb-request-question-index", `${position.index}/${position.total}`),
    );
  }
  if (showTitle) {
    legend.append(el("span", "wb-request-item-title", requestTitleLabel(request)));
  }
  if (legend.childNodes.length > 0) item.append(legend);
  else item.setAttribute("aria-label", request.title || request.id);
  const description = visibleRequestDescription(request);
  if (description) {
    item.append(el("p", "wb-meta wb-request-description", description));
  }
  const draft = detail.drafts.get(request.id);
  const form = describeRequestSchema(request);
  const recovery = templateForRequest(request) === "recovery";
  for (const field of form.fields) {
    const control = renderField(request.id, field, draft?.fields?.[field.name], detail.submitting);
    if (
      recovery &&
      field.name === "output" &&
      draft?.fields?.command !== "mark_success"
    ) {
      control.hidden = true;
    }
    item.append(control);
  }
  const errors = detail.fieldErrors?.[request.id];
  if (Array.isArray(errors) && errors.length > 0) {
    const box = el("p", "wb-request-error");
    box.setAttribute("role", "alert");
    box.textContent = errors.join("；");
    item.append(box);
  }
  return item;
}

function readOnlyAnswerText(request) {
  const answer = request.answer;
  if (answer === undefined || answer === null || answer === "") {
    return `（未提交答案 · ${requestOutcomeLabel(request)}）`;
  }
  if (isApprovalRequest(request)) {
    return formatApprovalAnswer(answer, { includeDecision: false });
  }
  if (typeof answer === "string") return answer;
  if (typeof answer === "number" || typeof answer === "boolean") return String(answer);
  return formatAnswer(answer);
}

function renderReadOnlyItem(request, { showTitle = true, showStatus = true } = {}) {
  const item = el("section", "wb-request-readonly");
  if (showTitle) item.append(el("h5", "wb-request-item-title", requestTitleLabel(request)));
  if (showStatus) item.append(el("p", "wb-meta", `状态：${requestOutcomeLabel(request)}`));
  const description = visibleRequestDescription(request);
  if (description) {
    item.append(el("p", "wb-meta wb-request-description", description));
  }
  const selectionForm = isSelectionRequest(request) ? describeRequestSchema(request) : null;
  const hasOptions = selectionForm?.fields?.some((field) => field.options?.length > 0) ?? false;
  if (hasOptions) {
    item.append(renderReadOnlySelection(request));
  } else {
    const text = readOnlyAnswerText(request);
    if (text) {
      const answer = el("pre", "wb-request-answer");
      answer.textContent = text;
      item.append(answer);
    }
  }
  return item;
}

function renderTechnicalInfo(group) {
  const details = el("details", "wb-request-tech");
  details.append(el("summary", "wb-request-tech-summary", "技术信息"));
  const meta = el("div", "wb-request-meta");
  const first = [
    group.flow || "未命名 flow",
    `run ${group.runId}`,
    group.node ? `node ${group.node}` : "",
    group.flowVersion ? `v${group.flowVersion}` : "",
    `模板 ${templateLabel(group.template)}`,
  ]
    .filter(Boolean)
    .join(" · ");
  meta.append(el("p", "wb-meta", first));
  const second = [
    group.provider ? `provider ${group.provider}` : "",
    group.workUnitId ? `工作单元 ${group.workUnitId}` : "",
    group.attemptId ? `Attempt ${group.attemptId}` : "",
  ]
    .filter(Boolean)
    .join(" · ");
  if (second) meta.append(el("p", "wb-meta", second));
  const deadline = deadlineInfo(group.deadlineMs);
  const line = el("p", "wb-meta wb-request-state-line");
  line.append(
    el("span", `wb-request-state tone-${group.state}`, group.stateLabel || group.state),
    document.createTextNode(` · ${deadline.label}`),
  );
  if (group.owner) line.append(document.createTextNode(` · 负责人 ${group.owner}`));
  if (group.role) line.append(document.createTextNode(` · 角色 ${group.role}`));
  if (group.submissionId) line.append(document.createTextNode(` · 提交标识 ${group.submissionId}`));
  if (deadline.tone === "overdue") line.classList.add("is-overdue");
  meta.append(line);
  for (const request of Array.isArray(group.requests) ? group.requests : []) {
    if (!isApprovalRequest(request) || !request.description) continue;
    meta.append(el("p", "wb-meta", `工具审批参数：${request.title || request.id}`));
    meta.append(el("pre", "wb-request-answer", request.description));
  }
  details.append(meta);
  return details;
}

function renderGroupActions(detail, group) {
  const actions = el("div", "wb-request-actions");
  if (detail?.loaded && group.answerable) {
    const refresh = el("button", "wb-btn", detail.submitting ? "刷新中…" : "刷新请求组");
    refresh.type = "button";
    refresh.dataset.requestAction = "refresh-group";
    refresh.disabled = Boolean(detail.submitting);
    const submit = el("button", "wb-btn primary", detail.submitting ? "提交中…" : "提交答案");
    submit.type = "button";
    submit.dataset.requestAction = "submit";
    submit.disabled = Boolean(detail.submitting);
    actions.append(refresh, submit);
  } else {
    const refresh = el("button", "wb-btn", detail?.loading ? "刷新中…" : "刷新请求组");
    refresh.type = "button";
    refresh.dataset.requestAction = "refresh-group";
    refresh.disabled = Boolean(detail?.loading);
    const close = el("button", "wb-btn", "收起");
    close.type = "button";
    close.dataset.requestAction = "close";
    actions.append(refresh, close);
  }
  return actions;
}

function renderDetail(detail, group) {
  const wrap = el("div", "wb-request-detail");
  if (detail.loading) {
    wrap.append(el("p", "wb-meta", "正在加载请求组并刷新每个 Request…"));
    return wrap;
  }
  if (!detail.loaded) {
    const error = el("p", "wb-request-error");
    error.setAttribute("role", "alert");
    error.textContent = detail.error || "请求组加载失败";
    wrap.append(error, renderGroupActions(detail, group));
    return wrap;
  }
  if (group.answerable) {
    wrap.append(el("p", "wb-meta", "整组一次提交。确认后 flow 会原子写入答案，并在同一 WorkUnit 排队下一次 Attempt。"));
    const questionTotal = group.requests.filter(isQuestionRequest).length;
    let questionIndex = 0;
    for (const request of group.requests) {
      const position =
        isQuestionRequest(request) && questionTotal > 1
          ? { index: ++questionIndex, total: questionTotal }
          : null;
      wrap.append(renderRequestItem(detail, request, position));
    }
    if (detail.submitError) {
      const error = el("p", "wb-request-error");
      error.setAttribute("role", "alert");
      error.textContent = detail.submitError;
      wrap.append(error);
    }
    const actions = renderGroupActions(detail, group);
    wrap.append(actions);
  } else {
    const hasAnyAnswer = group.requests.some((request) => {
      const value = request.answer;
      return (
        value !== undefined &&
        value !== null &&
        value !== "" &&
        !(typeof value === "object" && !Array.isArray(value) && Object.keys(value).length === 0)
      );
    });
    wrap.append(
      el(
        "p",
        "wb-request-readonly-hint",
        hasAnyAnswer
          ? "该请求组已处理或已关闭，以下为 flow 投影的答案，只读。"
          : `该请求组已结束且未提交答案（${group.outcomeLabel || group.stateLabel}）；以下为只读记录。`,
      ),
    );
    const multiple = group.requests.length > 1;
    for (const request of group.requests) {
      wrap.append(renderReadOnlyItem(request, { showTitle: multiple, showStatus: multiple }));
    }
    if (detail.submitError) {
      const error = el("p", "wb-request-error");
      error.setAttribute("role", "alert");
      error.textContent = detail.submitError;
      wrap.append(error);
    }
    wrap.append(renderGroupActions(detail, group));
  }
  wrap.append(renderTechnicalInfo(group));
  return wrap;
}

function renderGroupCard(controller, group) {
  const detail = controller.detailFor(group.key);
  const selected = controller.state.selectedKey === group.key;
  const card = el("article", "wb-flow-request");
  card.dataset.flowGroup = encodeGroupKey(group.key);
  card.dataset.groupId = group.groupId;
  card.dataset.runId = group.runId;
  const head = el("header", "wb-flow-request-head");
  const main = el("div", "wb-flow-request-main");
  const titleRow = el("div", "wb-request-title-row");
  titleRow.append(el("h4", "wb-request-title", group.title));
  titleRow.append(badge(requestKindLabel({ kind: group.kind })));
  if (controller.state.mode === "history") {
    const outcome = group.outcomeLabel || group.stateLabel;
    const variant = ["已通过", "已批准", "已回答", "已重试", "已标记成功", "已处理"].includes(
      outcome,
    )
      ? "done"
      : ["已拒绝", "已标记失败"].includes(outcome)
        ? "danger"
        : ["已返工", "部分通过", "部分批准", "部分已处理"].includes(outcome)
          ? "warning"
          : "skipped";
    titleRow.append(badge(outcome, variant));
  }
  main.append(titleRow);
  const deadline = deadlineInfo(group.deadlineMs);
  if (controller.state.mode !== "history" && deadline.tone !== "none") {
    const deadlineLine = el("p", "wb-meta wb-request-deadline", deadline.label);
    if (deadline.tone === "overdue") deadlineLine.classList.add("is-overdue");
    main.append(deadlineLine);
  }
  head.append(main);
  const button = el(
    "button",
    "wb-btn wb-request-open",
    detail?.loading ? "加载中…" : selected ? "收起" : group.answerable ? "处理" : "查看",
  );
  button.type = "button";
  button.dataset.requestAction = selected ? "close" : "open";
  button.disabled = Boolean(detail?.loading);
  head.append(button);
  card.append(head);
  if (selected && detail) card.append(renderDetail(detail, group));
  return card;
}

function setStatusLine(id, text, kind = "") {
  const node = byId(id);
  if (!node) return;
  node.hidden = !text;
  node.textContent = text || "";
  node.className = `wb-flow-requests-status${kind ? ` ${kind}` : ""}`;
}

function captureFieldFocus(root) {
  const active = document.activeElement;
  if (!active || !root.contains(active)) return null;
  const requestId = active.dataset?.requestId;
  const field = active.dataset?.requestField;
  if (!requestId || !field) return null;
  const focus = {
    requestId,
    field,
    kind: active.dataset.requestFieldKind || "",
    value: active.value,
  };
  if (typeof active.selectionStart === "number") {
    focus.selectionStart = active.selectionStart;
    focus.selectionEnd = active.selectionEnd;
  }
  return focus;
}

function restoreFieldFocus(root, focus) {
  if (!focus) return;
  const item = [...root.querySelectorAll("[data-request-item]")].find(
    (node) => node.dataset.requestItem === focus.requestId,
  );
  if (!item) return;
  const candidates = [...item.querySelectorAll("[data-request-field]")].filter(
    (node) => node.dataset.requestField === focus.field,
  );
  if (candidates.length === 0) return;
  const control =
    focus.kind === "enum" || focus.kind === "enum-array" || focus.kind === "boolean"
      ? candidates.find((node) => node.value === focus.value) || candidates[0]
      : candidates[0];
  control.focus();
  if (
    typeof control.setSelectionRange === "function" &&
    Number.isInteger(focus.selectionStart)
  ) {
    try {
      control.setSelectionRange(focus.selectionStart, focus.selectionEnd ?? focus.selectionStart);
    } catch {
      // number/select 等控件没有文本选区。
    }
  }
}

/** 重新渲染整个 Flow Request 列表；controller 状态变化由 workbench.js 调用本函数。 */
export function renderFlowRequests(controller) {
  const root = byId("wb-flow-requests");
  if (!root) return;
  const state = controller.state;
  const mode = state.mode;
  for (const button of document.querySelectorAll("[data-request-filter]")) {
    const active = button.dataset.requestFilter === mode;
    button.classList.toggle("active", active);
    button.setAttribute("aria-selected", String(active));
  }
  const groups = controller.groupsForMode(mode);
  const counts = controller.counts();
  const countNode = byId("wb-flow-requests-count");
  if (countNode) {
    countNode.textContent =
      mode === "history"
        ? `共 ${counts.historyGroups} 组`
        : `待处理 ${counts.pendingGroups} 组 · ${counts.pendingRequests} 个请求`;
  }
  const loading = mode === "history" ? state.historyLoading : state.loading;
  const error = mode === "history" ? state.historyError : state.pendingError;
  setStatusLine("wb-flow-requests-status", loading ? "正在刷新 Flow 请求…" : error, error ? "is-error" : "");
  const notice = state.notice;
  const noticeNode = byId("wb-flow-requests-notice");
  if (noticeNode) {
    noticeNode.hidden = !notice;
    noticeNode.textContent = notice || "";
    noticeNode.className = `wb-flow-requests-notice ${state.noticeKind || "info"}`;
  }
  const empty = byId("wb-flow-requests-empty");
  if (empty) {
    empty.hidden = groups.length > 0;
    empty.textContent =
      mode === "history" ? "还没有已处理的 Flow 请求。" : "当前没有待处理的 Flow 请求。";
  }
  const focused = captureFieldFocus(root);
  root.replaceChildren(...groups.map((group) => renderGroupCard(controller, group)));
  restoreFieldFocus(root, focused);
}

/** 只绑定一次事件；通过 controller 的方法读写状态。 */
export function bindFlowRequestEvents(root, controller, { onToast } = {}) {
  if (!root) return;
  root.addEventListener("click", async (event) => {
    const button = event.target.closest?.("[data-request-action]");
    if (!button) return;
    const card = button.closest(".wb-flow-request");
    const key = decodeGroupKey(card?.dataset.flowGroup);
    if (!key) return;
    const action = button.dataset.requestAction;
    if (action === "open") {
      await controller.openGroup(key);
    } else if (action === "close") {
      if (controller.state.selectedKey === key) controller.closeGroup();
    } else if (action === "refresh-group") {
      await controller.openGroup(key, { force: true });
    } else if (action === "submit") {
      const result = await controller.submitGroup(key);
      if (result?.ok) onToast?.("已提交 Flow 请求");
    }
  });
  const updateField = (event) => {
    const input = event.target.closest?.("[data-request-field]");
    if (!input) return;
    const requestId = input.dataset.requestId;
    const field = input.dataset.requestField;
    const kind = input.dataset.requestFieldKind;
    if (!requestId || !field) return;
    if (kind === "enum-array") {
      const options = input.closest(".wb-request-options");
      const values = [...(options?.querySelectorAll("input:checked") ?? [])]
        .map((item) => item.value)
        .filter(Boolean);
      controller.setField(requestId, field, values);
    } else if (kind === "boolean") {
      controller.setField(requestId, field, Boolean(input.checked));
    } else {
      controller.setField(requestId, field, input.value);
    }
    if (field === "command") {
      const item = input.closest("[data-request-item]");
      const output = item?.querySelector('[data-request-field-wrapper="output"]');
      if (output) output.hidden = input.value !== "mark_success";
    }
  };
  root.addEventListener("input", updateField);
  root.addEventListener("change", updateField);
}
