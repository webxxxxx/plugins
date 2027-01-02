// Flow Request 待办的纯逻辑：分组、投影、deadline、答案 payload 与错误文案（ADR-0189）。

import {
  REQUEST_KIND_LABELS,
  REQUEST_TEMPLATE_LABELS,
  buildRequestAnswer,
  initialDraft,
  templateForRequest,
} from "./workbench-request-schema.mjs";

export const REQUEST_STATUS_LABELS = {
  pending: "待处理",
  open: "待处理",
  resolved: "已处理",
  cancelled: "已取消",
  closed: "已关闭",
  skipped: "已跳过",
};

export { REQUEST_KIND_LABELS, REQUEST_TEMPLATE_LABELS, templateForRequest };

export function requestStatus(row) {
  const value = row?.status ?? row?.state ?? "pending";
  return String(value);
}

export function isPendingRequest(row) {
  const status = requestStatus(row);
  return status === "pending" || status === "open";
}

export function requestKindLabel(row) {
  return REQUEST_KIND_LABELS[row?.kind] || row?.kind || "请求";
}

const DELIVERY_NODE_LABELS = {
  require: "需求与规格",
  proto: "原型",
  tickets: "拆票",
  dev: "开发",
  integrate: "集成",
  quality: "质量检查",
  build: "构建",
  publish: "发布",
};

const DELIVERY_STAGE_RANK = {
  require: 0,
  proto: 1,
  tickets: 2,
  dev: 3,
  integrate: 4,
  quality: 5,
  build: 6,
  publish: 7,
};

/** 固定英文恢复标题的展示中文；不改写宿主保存的原始标题。 */
export function requestTitleLabel(request) {
  const raw = String(request?.title || request?.id || "请求");
  const match = /^Recovery decision for activity (.+)$/.exec(raw);
  if (!match) return raw;
  const node = String(request?.node || match[1]);
  const stage = DELIVERY_NODE_LABELS[node];
  return stage ? `${stage}阶段恢复裁决` : `恢复裁决：${match[1]}`;
}

export function templateLabel(template) {
  return REQUEST_TEMPLATE_LABELS[template] || template || "通用表单";
}

export function requestStatusLabel(row) {
  return REQUEST_STATUS_LABELS[requestStatus(row)] || requestStatus(row);
}

export function requestOutcomeLabel(request) {
  const kind = request?.kind;
  const status = requestStatus(request);
  if (isPendingRequest(request)) return requestStatusLabel(request);
  const answer = request?.answer;
  const hasAnswer =
    answer !== undefined &&
    answer !== null &&
    answer !== "" &&
    !(typeof answer === "object" && !Array.isArray(answer) && Object.keys(answer).length === 0);
  if (hasAnswer && typeof answer === "object" && !Array.isArray(answer)) {
    if (kind === "approval") {
      if (answer.decision === "approve") return "已批准";
      if (answer.decision === "deny") return "已拒绝";
      if (answer.decision === "skip") return "已跳过";
    }
    if (kind === "gate") {
      if (answer.decision === "approve") return "已批准";
      if (answer.decision === "rework") return "已返工";
      if (answer.decision === "deny") return "已拒绝";
    }
    if (kind === "recovery") {
      const recovery = {
        retry: "已重试",
        fail: "已标记失败",
        mark_success: "已标记成功",
        cancel: "已取消",
      };
      if (recovery[answer.command]) return recovery[answer.command];
    }
    if (kind === "question") return "已回答";
    return "已处理";
  }
  if (kind === "question" && hasAnswer) return "已回答";
  if (status === "cancelled") return "已取消";
  if (status === "closed") return "已关闭";
  if (status === "skipped") return "已跳过";
  if (status === "resolved") return "已处理";
  return requestStatusLabel(request);
}

export function groupOutcomeLabel(requests) {
  const rows = Array.isArray(requests) ? requests.filter(Boolean) : [];
  if (rows.length === 0) return "";
  if (rows.every(isPendingRequest)) return "待处理";
  const labels = rows.map(requestOutcomeLabel);
  if (labels.every((label) => label === labels[0])) return labels[0];
  if (rows.every((row) => row?.kind === "approval")) {
    const decisions = rows.map((row) => row?.answer?.decision);
    if (
      decisions.some((decision) => decision === "approve") &&
      decisions.some((decision) => decision === "deny")
    ) {
      return "部分批准";
    }
  }
  return "部分已处理";
}

function groupIdOf(row) {
  return String(row?.group_id ?? row?.id ?? "");
}

export function requestGroupKey(row) {
  const run = String(row?.run_id ?? row?.run ?? "");
  return `${run}\u0000${groupIdOf(row)}`;
}

function compareRows(left, right) {
  const leftDeadline = left.deadline_ms ?? left.deadline;
  const rightDeadline = right.deadline_ms ?? right.deadline;
  return (
    (Number.isFinite(leftDeadline) ? leftDeadline : Number.MAX_SAFE_INTEGER) -
      (Number.isFinite(rightDeadline) ? rightDeadline : Number.MAX_SAFE_INTEGER) ||
    String(left.run_id ?? left.run ?? "").localeCompare(String(right.run_id ?? right.run ?? "")) ||
    String(left.id ?? "").localeCompare(String(right.id ?? ""))
  );
}

function compareGroups(left, right) {
  return (
    (Number.isFinite(left.deadlineMs) ? left.deadlineMs : Number.MAX_SAFE_INTEGER) -
      (Number.isFinite(right.deadlineMs) ? right.deadlineMs : Number.MAX_SAFE_INTEGER) ||
    left.runId.localeCompare(right.runId) ||
    left.groupId.localeCompare(right.groupId)
  );
}

/** 按 `(run_id, group_id)` 合并 Request 行；默认按最早 deadline 升序，历史用 order:"desc" 整体倒序。 */
export function groupRequests(rows, { order = "asc" } = {}) {
  const groups = new Map();
  const ordered = Array.isArray(rows) ? [...rows].filter(Boolean).sort(compareRows) : [];
  for (const row of ordered) {
    if (typeof row !== "object") continue;
    const key = requestGroupKey(row);
    if (!key || key.endsWith("\u0000")) continue;
    let group = groups.get(key);
    if (!group) {
      group = { key, runId: String(row.run_id ?? row.run ?? ""), groupId: groupIdOf(row), requests: [] };
      groups.set(key, group);
    }
    group.requests.push(row);
  }
  const result = [];
  for (const group of groups.values()) {
    const first = group.requests[0];
    const groupState = String(first.group_state ?? "open");
    const allPending = group.requests.every(isPendingRequest);
    const state =
      groupState === "open" || groupState === "resolved" || groupState === "closed"
        ? groupState
        : allPending
          ? "open"
          : "closed";
    const kind = String(first.group_kind ?? first.kind ?? "question");
    const firstTitle = requestTitleLabel(first) || group.groupId || "请求组";
    const title =
      kind === "question" && group.requests.length > 1
        ? state === "open"
          ? `待回答 ${group.requests.length} 个问题`
          : `${group.requests.length} 个问题`
        : group.requests.length > 1
          ? `${firstTitle} 等 ${group.requests.length} 项`
          : firstTitle;
    result.push({
      ...group,
      first,
      state,
      stateLabel: REQUEST_STATUS_LABELS[state] || state,
      answerable: state === "open" && allPending,
      allPending,
      title,
      kind,
      template: templateForRequest(first),
      templateLabel: templateLabel(templateForRequest(first)),
      flow: String(first.flow ?? ""),
      flowVersion: String(first.flow_version ?? ""),
      node: String(first.node ?? ""),
      provider: String(first.provider ?? ""),
      workUnitId: String(first.work_unit_id ?? ""),
      attemptId: String(first.attempt_id ?? ""),
      runStatus: String(first.run_status ?? ""),
      owner: String(first.owner ?? ""),
      role: String(first.role ?? ""),
      submissionId: String(first.submission_id ?? ""),
      deadlineMs: first.deadline_ms ?? first.deadline ?? null,
      pendingCount: group.requests.filter(isPendingRequest).length,
      outcomeLabel: groupOutcomeLabel(group.requests),
    });
  }
  if (order === "desc") result.sort((left, right) => compareGroups(right, left));
  else result.sort(compareGroups);
  return result;
}

export function pendingGroupCount(groups) {
  return (Array.isArray(groups) ? groups : []).filter((group) => group.state === "open").length;
}

function runStartedAt(runId) {
  const match = /^run-(\d+)(?:-|$)/.exec(String(runId ?? ""));
  return match ? Number(match[1]) : null;
}

function finiteTime(...values) {
  for (const value of values) {
    const number = Number(value);
    if (value !== null && value !== undefined && Number.isFinite(number) && number > 0) {
      return number;
    }
  }
  return null;
}

function groupTimeline(group) {
  const first = group?.first ?? {};
  return {
    resolved: finiteTime(
      first.resolved_at_ms,
      first.resolvedAtMs,
      first.answered_at_ms,
      first.answeredAtMs,
      group?.resolvedAtMs,
    ),
    created: finiteTime(
      first.created_at_ms,
      first.createdAtMs,
      first.opened_at_ms,
      first.openedAtMs,
      group?.createdAtMs,
    ),
  };
}

function groupAttempt(group) {
  const attempt = String(group?.attemptId ?? group?.first?.attempt_id ?? "");
  const parts = attempt.split(":");
  const last = Number(parts[parts.length - 1]);
  return Number.isFinite(last) ? last : 0;
}

function compareHistoryGroups(left, right) {
  const leftTime = groupTimeline(left);
  const rightTime = groupTimeline(right);
  const leftEvent = leftTime.resolved ?? leftTime.created;
  const rightEvent = rightTime.resolved ?? rightTime.created;
  if (leftEvent !== null && rightEvent !== null && leftEvent !== rightEvent) {
    return rightEvent - leftEvent;
  }

  const leftRun = runStartedAt(left.runId);
  const rightRun = runStartedAt(right.runId);
  if (leftRun !== null && rightRun !== null && leftRun !== rightRun) {
    return rightRun - leftRun;
  }

  if (
    left.flow === "webxui.workbench.delivery" &&
    right.flow === "webxui.workbench.delivery" &&
    leftRun !== null &&
    rightRun !== null &&
    leftRun === rightRun
  ) {
    const leftRank = DELIVERY_STAGE_RANK[left.node];
    const rightRank = DELIVERY_STAGE_RANK[right.node];
    if (leftRank !== undefined && rightRank !== undefined && leftRank !== rightRank) {
      return rightRank - leftRank;
    }
    const attempt = groupAttempt(right) - groupAttempt(left);
    if (attempt !== 0) return attempt;
  }

  // 缺少可推导时间线时保留调用方传入的宿主/旧顺序，不猜测先后。
  return 0;
}

/** 历史可推导时间线倒序；优先真实时间字段，delivery 回退到阶段/attempt。 */
export function sortHistoryGroups(groups) {
  return Array.isArray(groups) ? [...groups].sort(compareHistoryGroups) : [];
}

export function deadlineInfo(value, now = Date.now()) {
  const ms = Number(value);
  if (value === null || value === undefined || !Number.isFinite(ms) || ms <= 0) {
    return { tone: "none", label: "无期限" };
  }
  const stamp = new Date(ms).toLocaleString("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
  if (ms <= now) return { tone: "overdue", label: `已超时 · ${stamp}` };
  const remaining = ms - now;
  if (remaining <= 60 * 60 * 1000) {
    const minutes = Math.max(1, Math.ceil(remaining / 60000));
    return { tone: "soon", label: `剩余 ${minutes} 分钟 · ${stamp}` };
  }
  return { tone: "normal", label: `期限 ${stamp}` };
}

export function formatAnswer(value) {
  if (value === undefined) return "";
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return String(value);
  }
}

export function formatApprovalAnswer(value, { includeDecision = true } = {}) {
  if (!value || typeof value !== "object" || Array.isArray(value)) return formatAnswer(value);
  const lines = [];
  if (includeDecision) {
    if (value.decision === "approve") lines.push("决定：通过");
    else if (value.decision === "deny") lines.push("决定：拒绝");
  }
  if (value.remember === true) lines.push("记住本工作单元授权：是");
  if (typeof value.note === "string" && value.note.trim()) {
    lines.push(`备注：${value.note.trim()}`);
  }
  if (lines.length > 0) return lines.join("\n");
  return includeDecision ? formatAnswer(value) : "";
}

export function initialGroupDrafts(group, previousDrafts = new Map()) {
  const drafts = new Map();
  for (const request of group?.requests ?? []) {
    const previous = previousDrafts?.get?.(request.id);
    if (previous && isPendingRequest(request)) drafts.set(request.id, previous);
    else drafts.set(request.id, initialDraft(request));
  }
  return drafts;
}

function draftFor(drafts, request) {
  if (drafts instanceof Map) return drafts.get(request.id);
  if (drafts && typeof drafts === "object") return drafts[request.id];
  return undefined;
}

/** 组内每个 Request 都必须有合法答案；返回按 request id 的精确映射。 */
export function buildGroupAnswers(group, drafts) {
  if (!group || !Array.isArray(group.requests) || group.requests.length === 0) {
    return { ok: false, errors: {}, error: "请求组不存在或没有 Request" };
  }
  if (!group.answerable) {
    return { ok: false, errors: {}, error: "请求组已处理或已关闭，请刷新" };
  }
  const answers = {};
  const errors = {};
  for (const request of group.requests) {
    if (!isPendingRequest(request)) {
      errors[request.id] = ["请求已不在待处理状态，请刷新"];
      continue;
    }
    const result = buildRequestAnswer(request, draftFor(drafts, request));
    if (result.ok) answers[request.id] = result.value;
    else errors[request.id] = result.errors;
  }
  if (Object.keys(errors).length > 0) return { ok: false, errors };
  return { ok: true, answers };
}

export function requestGroupPayload(group, answers, submissionId) {
  return {
    run: group.runId,
    group_id: group.groupId,
    submission_id: submissionId,
    answers,
  };
}

const REFRESH_CODES = new Set([
  "request_closed",
  "stale_request",
  "submission_conflict",
  "request_not_pending",
  "run_not_parked",
  "work_unit_busy",
  "not_found",
  "ambiguous_request",
]);

export function errorNeedsRefresh(code) {
  return REFRESH_CODES.has(String(code ?? ""));
}

function parseProblem(error) {
  if (!error || typeof error !== "object") return { text: String(error ?? "") };
  if (error.payload && typeof error.payload === "object") return error.payload;
  const raw = String(error.body ?? error.message ?? "");
  const start = raw.indexOf("{");
  if (start >= 0) {
    try {
      const parsed = JSON.parse(raw.slice(start));
      if (parsed && typeof parsed === "object") return parsed;
    } catch {
      // 非 JSON 错误体沿用 raw 文本。
    }
  }
  return { message: raw };
}

/** 把 hostRequest / operator HTTP 错误归一为可展示的 code、status 与文案。 */
export function normalizeRequestError(error, { operation = "" } = {}) {
  const raw = String(error?.message ?? error ?? "");
  const statusMatch = /HTTP\s+(\d{3})/.exec(raw);
  const status = Number(error?.status ?? statusMatch?.[1] ?? 0) || 0;
  const payload = parseProblem(error);
  const detail = payload?.error && typeof payload.error === "object" ? payload.error : payload;
  const code = String(detail?.code ?? error?.code ?? "");
  const serverMessage = String(detail?.message ?? payload?.message ?? raw).trim();
  const local = Boolean(error?.local);
  let message = serverMessage;
  if (operation === "list" && status === 404) {
    message = "当前宿主不支持 Flow Request 接口，请升级 svcd（需要 operator Request HTTP 面）。";
  } else if (code === "request_closed") {
    message = "该请求已关闭，迟到答案被拒绝；已刷新待办。";
  } else if (code === "stale_request") {
    message = "该请求已由另一次提交处理；已刷新待办。";
  } else if (code === "submission_conflict") {
    message = "同一个提交标识已用于不同答案；已刷新待办，请按最新状态处理。";
  } else if (code === "request_not_pending" || code === "work_unit_busy" || code === "run_not_parked") {
    message = "流程状态已变化，该请求当前不能提交；已刷新待办。";
  } else if (code === "request_forbidden") {
    message = "当前操作员无权回答该请求。";
  } else if (code === "ambiguous_request") {
    message = "请求 ID 跨 run 重名，请刷新后重试。";
  } else if (code === "invalid_input") {
    message = serverMessage || "回答内容未通过 flow 校验，请检查后重试。";
  } else if (!status && !code) {
    if (local) message = raw || "Flow Request 操作失败，请重试。";
    else if (operation === "answer") {
      message = "网络错误，提交结果未知；重试会复用同一提交标识。";
    } else {
      message = "网络错误，无法读取 Flow 请求，请稍后重试。";
    }
  } else if (!message) {
    message = "Flow Request 操作失败，请重试。";
  }
  return {
    status,
    code,
    message,
    refresh: errorNeedsRefresh(code) || (operation === "list" && status === 404),
  };
}
