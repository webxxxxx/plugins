// Agent 托管会话内联的 Flow 待办面板（Phase 1：仅含 approval 的待办组）。
// question-only 组继续由 Agent 问题卡片回答；G1–G4 gate 与 recovery 仍走 WebXUI。

const DECISION_LABELS = { approve: "批准", deny: "拒绝" };
const SUPPORTED_KINDS = new Set(["question", "approval"]);

function isObject(value) {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

export function parseOptionLabels(description) {
  const labels = {};
  const text = String(description ?? "");
  const pattern = /^\s*[-*]\s*([^:：\n]+?)\s*[:：]\s*(.+?)\s*$/gm;
  for (const match of text.matchAll(pattern)) {
    const id = match[1].trim();
    const label = match[2].trim();
    if (id && label && id.length <= 120) labels[id] = label;
  }
  return labels;
}

export function questionIntro(description) {
  const text = String(description ?? "");
  const match = text.match(/(^|\n)选项：\s*\n/);
  return (match ? text.slice(0, match.index) : text).trim();
}

function schemaProperties(request) {
  const schema = isObject(request?.schema) ? request.schema : {};
  return isObject(schema.properties) ? schema.properties : {};
}

export function initialDraft(request) {
  const properties = schemaProperties(request);
  const fields = {};
  for (const [name, raw] of Object.entries(properties)) {
    const spec = isObject(raw) ? raw : {};
    if (spec.default !== undefined) {
      fields[name] = Array.isArray(spec.default) ? [...spec.default] : spec.default;
      continue;
    }
    if (spec.type === "array") fields[name] = [];
    else if (spec.type === "boolean") fields[name] = false;
    else if (spec.type === "integer" || spec.type === "number") fields[name] = "";
    else if (spec.type === "string") fields[name] = "";
    else fields[name] = "";
  }
  if (request?.kind === "question") {
    if (!Array.isArray(fields.selected)) fields.selected = [];
    if (typeof fields.freeText !== "string") fields.freeText = "";
  }
  if (request?.kind === "approval") {
    if (typeof fields.decision !== "string") fields.decision = "";
    if (typeof fields.remember !== "boolean") fields.remember = false;
    if (typeof fields.note !== "string") fields.note = "";
  }
  return { fields };
}

export function buildRequestAnswer(request, fields) {
  const value = isObject(fields) ? fields : {};
  if (request?.kind === "question") {
    const selected = Array.isArray(value.selected)
      ? value.selected.filter((item) => typeof item === "string")
      : [];
    const freeText = typeof value.freeText === "string" ? value.freeText : "";
    if (selected.length === 0 && freeText.trim() === "") {
      return { ok: false, error: "请选择选项或填写回答" };
    }
    const answer = {};
    if (selected.length > 0) answer.selected = selected;
    if (freeText.trim() !== "") answer.freeText = freeText;
    return { ok: true, value: answer };
  }
  if (request?.kind === "approval") {
    if (value.decision !== "approve" && value.decision !== "deny") {
      return { ok: false, error: "请选择批准或拒绝" };
    }
    const answer = { decision: value.decision };
    if (value.remember === true) answer.remember = true;
    if (typeof value.note === "string" && value.note.trim() !== "") {
      answer.note = value.note.trim();
    }
    return { ok: true, value: answer };
  }
  return { ok: false, error: "当前面板只支持 question / approval 待办" };
}

export function groupPendingApprovalRows(rows) {
  const groups = new Map();
  for (const row of Array.isArray(rows) ? rows : []) {
    if (!isObject(row)) continue;
    const groupId = String(row.group_id || row.id || "");
    if (!groupId) continue;
    if (!groups.has(groupId)) {
      groups.set(groupId, { id: groupId, requests: [], unsupported: false });
    }
    const group = groups.get(groupId);
    if (!SUPPORTED_KINDS.has(row.kind)) {
      // 含 gate/recovery 的组整组交给 WebXUI，不能只提交 question/approval 造成半组答案。
      group.unsupported = true;
      continue;
    }
    group.requests.push(row);
  }
  const result = [];
  for (const group of groups.values()) {
    if (group.unsupported) continue;
    if (!group.requests.some((request) => request.kind === "approval")) continue;
    group.requests.sort((left, right) =>
      String(left.id || "").localeCompare(String(right.id || "")),
    );
    delete group.unsupported;
    group.title =
      group.requests.length === 1
        ? String(group.requests[0].title || "Flow 待办")
        : `Flow 待办 · ${group.requests.length} 项`;
    result.push(group);
  }
  result.sort((left, right) => left.id.localeCompare(right.id));
  return result;
}

function draftKey(groupId, requestId) {
  return `${groupId}\u0000${requestId}`;
}

function hashAnswers(groupId, answers) {
  const text = `${groupId}:${JSON.stringify(answers)}`;
  let hash = 2166136261;
  for (let index = 0; index < text.length; index += 1) {
    hash ^= text.charCodeAt(index);
    hash = Math.imul(hash, 16777619);
  }
  return (hash >>> 0).toString(16).padStart(8, "0");
}

export function submissionIdFor(groupId, answers) {
  return `agent-ui-${groupId}-${hashAnswers(groupId, answers)}`;
}

export function buildGroupAnswerPayload(group, drafts, submissionId) {
  const answers = {};
  for (const request of group.requests) {
    const draft = drafts.get(draftKey(group.id, request.id));
    const checked = buildRequestAnswer(request, draft?.fields);
    if (!checked.ok) {
      return { ok: false, error: `${request.title || request.kind || "待办"}：${checked.error}` };
    }
    answers[String(request.id)] = checked.value;
  }
  return {
    ok: true,
    payload: {
      group_id: group.id,
      submission_id: submissionId || submissionIdFor(group.id, answers),
      answers,
    },
  };
}

function fieldTitle(name, spec) {
  return typeof spec?.title === "string" && spec.title.trim() ? spec.title.trim() : name;
}

function makeLabel(text, required) {
  const label = document.createElement("label");
  label.className = "agent-flow-field-label";
  label.append(document.createTextNode(text));
  if (required) {
    const mark = document.createElement("span");
    mark.className = "agent-flow-required";
    mark.textContent = " *";
    label.append(mark);
  }
  return label;
}

function renderField(request, groupId, name, spec, value, required, onField) {
  const wrap = document.createElement("div");
  wrap.className = "agent-flow-field";
  const raw = isObject(spec) ? spec : {};
  const labels = parseOptionLabels(request.description);
  const set = (next) => onField(groupId, request.id, name, next);

  if (raw.type === "array" && isObject(raw.items) && Array.isArray(raw.items.enum)) {
    wrap.append(makeLabel(fieldTitle(name, raw), required));
    const options = raw.items.enum.filter((item) => typeof item === "string");
    const multiple = raw.maxItems !== 1;
    const selected = Array.isArray(value) ? value : [];
    const list = document.createElement("div");
    list.className = "agent-flow-options";
    for (const option of options) {
      const label = document.createElement("label");
      label.className = "agent-flow-option";
      const input = document.createElement("input");
      input.type = multiple ? "checkbox" : "radio";
      input.name = `${groupId}-${request.id}-${name}`;
      input.value = option;
      input.checked = selected.includes(option);
      input.addEventListener("change", () => {
        if (!multiple) {
          set([option]);
          return;
        }
        const current = [...wrap.querySelectorAll('input[type="checkbox"]:checked')].map(
          (control) => control.value,
        );
        if (Number.isInteger(raw.maxItems) && current.length > raw.maxItems) {
          input.checked = false;
          return;
        }
        set(current);
      });
      label.append(input, document.createTextNode(labels[option] || option));
      list.append(label);
    }
    wrap.append(list);
    return wrap;
  }

  if (raw.type === "string" && Array.isArray(raw.enum)) {
    wrap.append(makeLabel(fieldTitle(name, raw), required));
    const list = document.createElement("div");
    list.className = "agent-flow-options";
    const groupName = `${groupId}-${request.id}-${name}`;
    for (const option of raw.enum.filter((item) => typeof item === "string")) {
      const label = document.createElement("label");
      label.className = "agent-flow-option";
      const input = document.createElement("input");
      input.type = "radio";
      input.name = groupName;
      input.value = option;
      input.checked = value === option;
      input.addEventListener("change", () => set(option));
      label.append(
        input,
        document.createTextNode(
          name === "decision"
            ? DECISION_LABELS[option] || option
            : labels[option] || option,
        ),
      );
      list.append(label);
    }
    wrap.append(list);
    return wrap;
  }

  if (raw.type === "boolean") {
    const label = document.createElement("label");
    label.className = "agent-flow-check";
    const input = document.createElement("input");
    input.type = "checkbox";
    input.checked = value === true;
    input.addEventListener("change", () => set(input.checked));
    label.append(input, document.createTextNode(fieldTitle(name, raw)));
    wrap.append(label);
    return wrap;
  }

  wrap.append(makeLabel(fieldTitle(name, raw), required));
  const multiline =
    ["freeText", "note", "feedback"].includes(name) ||
    (Number.isFinite(raw.maxLength) && raw.maxLength > 120) ||
    raw.type === "object";
  const control = document.createElement(multiline ? "textarea" : "input");
  if (!multiline) control.type = raw.type === "number" || raw.type === "integer" ? "number" : "text";
  control.className = multiline ? "agent-flow-textarea" : "agent-flow-input";
  if (multiline) control.rows = name === "freeText" ? 2 : 3;
  if (Number.isFinite(raw.maxLength)) control.maxLength = raw.maxLength;
  control.value = value === undefined || value === null ? "" : String(value);
  control.addEventListener("input", () => {
    if (raw.type === "number" || raw.type === "integer") {
      set(control.value === "" ? "" : Number(control.value));
    } else {
      set(control.value);
    }
  });
  wrap.append(control);
  return wrap;
}

export function createAgentFlowRequestsPanel({
  container = () => document.querySelector('[data-agent-id="flow_requests"]'),
  hostRequest,
  onSubmitted = () => {},
} = {}) {
  if (typeof hostRequest !== "function") throw new Error("Flow 待办面板需要 hostRequest");
  let workUnitId = null;
  let active = false;
  let groups = [];
  let drafts = new Map();
  let errors = new Map();
  let submitting = new Set();
  let signature = "";
  let version = 0;
  let loadError = "";

  function root() {
    return typeof container === "function" ? container() : container;
  }

  async function fetchRows() {
    const rows = [];
    let cursor = null;
    for (let page = 0; page < 50; page += 1) {
      const query = new URLSearchParams({
        work_unit_id: workUnitId,
        status: "pending",
        limit: "100",
      });
      if (cursor) query.set("cursor", cursor);
      const data = await hostRequest(`/api/v1/flow/requests?${query}`);
      if (!Array.isArray(data?.requests)) throw new Error("Flow 待办列表响应无效");
      rows.push(...data.requests);
      cursor = typeof data.next === "string" && data.next ? data.next : null;
      if (!cursor) break;
    }
    return rows;
  }

  function groupSignature(nextGroups) {
    return nextGroups
      .map((group) => `${group.id}:${group.requests.map((request) => request.id).join(",")}`)
      .join("|");
  }

  function render() {
    const node = root();
    if (!node) return;
    node.replaceChildren();
    const visible = active && (groups.length > 0 || loadError);
    node.hidden = !visible;
    if (!visible) return;
    const head = document.createElement("div");
    head.className = "agent-flow-requests-head";
    const title = document.createElement("strong");
    title.textContent = "Flow 待办";
    const hint = document.createElement("span");
    hint.textContent =
      "审批与混合待办可直接在这里处理；G1–G4 门禁与恢复裁决请到 WebXUI 工作台处理。";
    head.append(title, hint);
    node.append(head);
    if (loadError) {
      const error = document.createElement("div");
      error.className = "agent-flow-error";
      error.textContent = loadError;
      node.append(error);
    }
    for (const group of groups) {
      const card = document.createElement("section");
      card.className = "agent-flow-request";
      const header = document.createElement("div");
      header.className = "agent-flow-request-head";
      const name = document.createElement("strong");
      name.textContent = group.title || group.id;
      header.append(name);
      card.append(header);
      for (const request of group.requests) {
        const block = document.createElement("div");
        block.className = "agent-flow-request-item";
        const requestTitle = document.createElement("div");
        requestTitle.className = "agent-flow-request-title";
        requestTitle.textContent = request.title || request.kind || request.id;
        block.append(requestTitle);
        const intro =
          request.kind === "question"
            ? questionIntro(request.description)
            : String(request.description || "").trim();
        if (intro) {
          const description = document.createElement("div");
          description.className = "agent-flow-description";
          description.textContent = intro;
          block.append(description);
        }
        const key = draftKey(group.id, request.id);
        const draft = drafts.get(key) || initialDraft(request);
        drafts.set(key, draft);
        const properties = schemaProperties(request);
        const required = new Set(
          Array.isArray(request.schema?.required) ? request.schema.required : [],
        );
        const onField = (groupId, requestId, fieldName, value) => {
          const fieldKey = draftKey(groupId, requestId);
          const current = drafts.get(fieldKey) || initialDraft(request);
          current.fields[fieldName] = value;
          drafts.set(fieldKey, current);
        };
        for (const [fieldName, spec] of Object.entries(properties)) {
          block.append(
            renderField(
              request,
              group.id,
              fieldName,
              spec,
              draft.fields[fieldName],
              required.has(fieldName),
              onField,
            ),
          );
        }
        card.append(block);
      }
      if (errors.get(group.id)) {
        const error = document.createElement("div");
        error.className = "agent-flow-error";
        error.textContent = errors.get(group.id);
        card.append(error);
      }
      const button = document.createElement("button");
      button.type = "button";
      button.className = "agent-flow-submit";
      button.textContent = submitting.has(group.id) ? "提交中…" : "提交并继续";
      button.disabled = submitting.has(group.id);
      button.addEventListener("click", () => void submit(group.id));
      card.append(button);
      node.append(card);
    }
  }

  async function submit(groupId) {
    const group = groups.find((item) => item.id === groupId);
    if (!group || submitting.has(groupId)) return;
    const checked = buildGroupAnswerPayload(group, drafts);
    if (!checked.ok) {
      errors.set(groupId, checked.error);
      render();
      return;
    }
    submitting.add(groupId);
    errors.delete(groupId);
    render();
    try {
      await hostRequest("/api/v1/flow/requests/answer", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(checked.payload),
      });
      for (const request of group.requests) drafts.delete(draftKey(group.id, request.id));
      errors.delete(groupId);
      await refresh();
      onSubmitted(groupId);
    } catch (error) {
      errors.set(groupId, `提交失败：${error?.message ?? error}`);
    } finally {
      submitting.delete(groupId);
      render();
    }
  }

  async function refresh() {
    if (!active || !workUnitId) {
      if (groups.length || loadError) {
        groups = [];
        drafts.clear();
        errors.clear();
        signature = "";
        loadError = "";
        render();
      }
      return;
    }
    const current = ++version;
    try {
      const rows = await fetchRows();
      if (current !== version) return;
      loadError = "";
      const nextGroups = groupPendingApprovalRows(rows);
      const nextSignature = groupSignature(nextGroups);
      if (nextSignature !== signature) {
        const nextDrafts = new Map();
        for (const group of nextGroups) {
          for (const request of group.requests) {
            const key = draftKey(group.id, request.id);
            nextDrafts.set(key, drafts.get(key) || initialDraft(request));
          }
        }
        const ids = new Set(nextGroups.map((group) => group.id));
        for (const id of [...errors.keys()]) if (!ids.has(id)) errors.delete(id);
        groups = nextGroups;
        drafts = nextDrafts;
        signature = nextSignature;
        render();
      }
    } catch (error) {
      if (current !== version) return;
      loadError = `读取 Flow 待办失败：${error?.message ?? error}`;
      render();
    }
  }

  function setContext(nextWorkUnitId, nextActive) {
    const next = nextWorkUnitId || null;
    const changed = next !== workUnitId || Boolean(nextActive) !== active;
    workUnitId = next;
    active = Boolean(nextActive && next);
    if (!active) {
      groups = [];
      drafts = new Map();
      errors = new Map();
      submitting = new Set();
      signature = "";
      loadError = "";
      render();
      return;
    }
    if (changed) {
      groups = [];
      drafts = new Map();
      errors = new Map();
      submitting = new Set();
      signature = "";
      loadError = "";
      render();
      void refresh();
    }
  }

  return { setContext, refresh, render };
}
