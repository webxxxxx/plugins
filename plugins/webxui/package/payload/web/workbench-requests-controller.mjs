// Flow Request operator HTTP 控制器（ADR-0189）：分页、组成员刷新、幂等提交与错误态。
// 只依赖注入的 request(path, init) 与回调，不碰 DOM。

import {
  buildGroupAnswers,
  groupRequests,
  initialGroupDrafts,
  isPendingRequest,
  normalizeRequestError,
  pendingGroupCount,
  requestGroupKey,
  requestGroupPayload,
} from "./workbench-requests-model.mjs";

function defaultSubmissionId() {
  const uuid = globalThis.crypto?.randomUUID?.();
  if (uuid) return `webxui-${uuid}`;
  return `webxui-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`;
}

function queryString(params) {
  const query = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value === undefined || value === null || value === "") continue;
    query.set(key, String(value));
  }
  const text = query.toString();
  return text ? `?${text}` : "";
}

export function createFlowRequestsController({
  request,
  now = () => Date.now(),
  newSubmissionId = () => defaultSubmissionId(),
  pageSize = 100,
  maxPages = 50,
  onChange = () => {},
} = {}) {
  if (typeof request !== "function") throw new Error("Flow Requests controller 需要 request 函数");
  const limit = Math.min(1000, Math.max(1, Number(pageSize) || 100));
  const state = {
    mode: "pending",
    loading: false,
    historyLoading: false,
    loaded: false,
    historyLoaded: false,
    pendingError: "",
    historyError: "",
    pendingGroups: [],
    historyGroups: [],
    historyRows: [],
    historyCursor: null,
    historyHasMore: false,
    selectedKey: null,
    details: new Map(),
    notice: "",
    noticeKind: "info",
    lastLoadedAt: 0,
  };
  let pendingInFlight = null;
  let historyInFlight = null;
  const groupInFlight = new Map();
  let noticeTimer = null;

  function notify() {
    try {
      onChange();
    } catch (error) {
      console.error("Flow Requests UI 更新失败", error);
    }
  }

  function clearNotice() {
    if (noticeTimer !== null) {
      clearTimeout(noticeTimer);
      noticeTimer = null;
    }
    state.notice = "";
    state.noticeKind = "info";
  }

  function showNotice(text, kind = "info") {
    clearNotice();
    state.notice = text;
    state.noticeKind = kind;
    if (kind === "success") {
      const timer = setTimeout(() => {
        noticeTimer = null;
        if (state.notice === text) {
          state.notice = "";
          state.noticeKind = "info";
          notify();
        }
      }, 4000);
      timer?.unref?.();
      noticeTimer = timer;
    }
  }

  async function fetchPage(filters, cursor = null) {
    const page = await request(
      `flow/requests${queryString({ ...filters, limit, cursor })}`,
    );
    if (!page || !Array.isArray(page.requests)) {
      const error = new Error("Flow Request 列表响应无效");
      error.local = true;
      throw error;
    }
    return {
      rows: page.requests,
      next: typeof page.next === "string" && page.next ? page.next : null,
    };
  }

  async function fetchAllRows(filters) {
    const rows = [];
    let cursor = null;
    let pages = 0;
    for (;;) {
      if (pages >= maxPages) {
        const error = new Error("Flow Request 分页超过上限，请缩小过滤范围");
        error.local = true;
        throw error;
      }
      const page = await fetchPage(filters, cursor);
      rows.push(...page.rows);
      if (!page.next) break;
      cursor = page.next;
      pages += 1;
    }
    return rows;
  }

  async function doRefreshPending({ silent }) {
    const showLoading = !silent;
    const previousGroups = JSON.stringify(state.pendingGroups);
    const previousError = state.pendingError;
    const wasLoaded = state.loaded;
    if (showLoading) {
      state.loading = true;
      state.pendingError = "";
      notify();
    }
    let changed = showLoading;
    try {
      const rows = (await fetchAllRows({ status: "pending" })).filter(isPendingRequest);
      const nextGroups = groupRequests(rows);
      state.pendingGroups = nextGroups;
      state.loaded = true;
      state.lastLoadedAt = now();
      state.pendingError = "";
      if (
        state.selectedKey &&
        state.mode === "pending" &&
        !state.pendingGroups.some((group) => group.key === state.selectedKey)
      ) {
        state.selectedKey = null;
      }
      changed =
        changed ||
        !wasLoaded ||
        JSON.stringify(nextGroups) !== previousGroups ||
        previousError !== "";
    } catch (error) {
      state.pendingError = normalizeRequestError(error, { operation: "list" }).message;
      changed = changed || state.pendingError !== previousError;
    } finally {
      state.loading = false;
      if (changed) notify();
    }
    return state.pendingGroups;
  }

  async function refreshPending({ silent = false, force = false } = {}) {
    if (pendingInFlight) {
      if (!force) return pendingInFlight;
      await pendingInFlight;
    }
    pendingInFlight = doRefreshPending({ silent }).finally(() => {
      pendingInFlight = null;
    });
    return pendingInFlight;
  }

  function historyRowKey(row) {
    return `${row?.run_id ?? row?.run ?? ""}\u0000${row?.id ?? ""}`;
  }

  async function doHistoryPage({ silent, reset }) {
    const showLoading = !silent;
    const previousGroups = JSON.stringify(state.historyGroups);
    const previousError = state.historyError;
    const previousCursor = state.historyCursor;
    const previousHasMore = state.historyHasMore;
    const wasLoaded = state.historyLoaded;
    if (showLoading) {
      state.historyLoading = true;
      if (reset) state.historyError = "";
      notify();
    }
    let changed = showLoading;
    try {
      const page = await fetchPage({ status: "all" }, reset ? null : state.historyCursor);
      const rows = page.rows.filter((row) => !isPendingRequest(row));
      const merged = reset ? rows : [...state.historyRows, ...rows];
      const seen = new Set();
      const deduped = merged.filter((row) => {
        const key = historyRowKey(row);
        if (key.endsWith("\u0000") || seen.has(key)) return false;
        seen.add(key);
        return true;
      });
      const nextGroups = groupRequests(deduped);
      state.historyRows = deduped;
      state.historyGroups = nextGroups;
      state.historyCursor = page.next;
      state.historyHasMore = Boolean(page.next);
      state.historyLoaded = true;
      state.historyError = "";
      changed =
        changed ||
        !wasLoaded ||
        JSON.stringify(nextGroups) !== previousGroups ||
        state.historyCursor !== previousCursor ||
        state.historyHasMore !== previousHasMore ||
        previousError !== "";
    } catch (error) {
      state.historyError = normalizeRequestError(error, { operation: "list" }).message;
      changed = changed || state.historyError !== previousError;
    } finally {
      state.historyLoading = false;
      if (changed) notify();
    }
    return state.historyGroups;
  }

  async function refreshHistory({ silent = false, force = false } = {}) {
    if (historyInFlight) {
      if (!force) return historyInFlight;
      await historyInFlight;
    }
    historyInFlight = doHistoryPage({ silent, reset: true }).finally(() => {
      historyInFlight = null;
    });
    return historyInFlight;
  }

  async function loadMoreHistory({ silent = false, force = false } = {}) {
    if (!state.historyHasMore) return state.historyGroups;
    if (historyInFlight) {
      if (!force) return historyInFlight;
      await historyInFlight;
    }
    historyInFlight = doHistoryPage({ silent, reset: false }).finally(() => {
      historyInFlight = null;
    });
    return historyInFlight;
  }

  async function refreshAll(options = {}) {
    await refreshPending(options);
    if (state.mode === "history" || state.historyLoaded) await refreshHistory(options);
  }

  function setMode(mode) {
    const next = mode === "history" ? "history" : "pending";
    if (state.mode === next) return;
    state.mode = next;
    clearNotice();
    notify();
  }

  function summaryFor(key) {
    return (
      state.pendingGroups.find((group) => group.key === key) ||
      state.historyGroups.find((group) => group.key === key) ||
      state.details.get(key)?.group ||
      null
    );
  }

  async function doOpenGroup(key) {
    const detail = state.details.get(key) || {
      key,
      group: summaryFor(key),
      loaded: false,
      loading: false,
      error: "",
      submitError: "",
      fieldErrors: {},
      submitting: false,
      drafts: new Map(),
      submissionId: "",
      lastResult: null,
    };
    state.details.set(key, detail);
    state.selectedKey = key;
    clearNotice();
    detail.loading = true;
    detail.error = "";
    notify();
    try {
      const summary = detail.group || summaryFor(key);
      if (!summary) {
        const error = new Error("请求组摘要不存在，请刷新待办");
        error.local = true;
        throw error;
      }
      const candidates =
        summary.runId && summary.workUnitId
          ? await fetchAllRows({
              run: summary.runId,
              work_unit_id: summary.workUnitId,
              status: "all",
            })
          : state.pendingGroups
              .concat(state.historyGroups)
              .find((group) => group.key === key)?.requests ?? [];
      const members = candidates.filter((row) => requestGroupKey(row) === key);
      if (members.length === 0) {
        const error = new Error("该请求组已不存在，可能已被清理");
        error.local = true;
        throw error;
      }
      const refreshed = await Promise.all(
        members.map((row) =>
          request(
            `flow/requests/${encodeURIComponent(row.id)}?run=${encodeURIComponent(
              row.run_id ?? row.run ?? summary.runId,
            )}`,
          ),
        ),
      );
      const group = groupRequests(refreshed).find((item) => item.key === key);
      if (!group) {
        const error = new Error("请求组详情与列表不一致，请刷新待办");
        error.local = true;
        throw error;
      }
      detail.group = group;
      detail.drafts = initialGroupDrafts(group, detail.drafts);
      detail.loaded = true;
      detail.fieldErrors = {};
      detail.error = "";
      if (!group.answerable) {
        detail.submissionId = "";
        detail.submitError = "";
      }
      if (group.state !== "open" && state.pendingGroups.some((item) => item.key === key)) {
        await refreshPending({ silent: true });
      }
      return true;
    } catch (error) {
      detail.loaded = false;
      detail.error = normalizeRequestError(error, { operation: "detail" }).message;
      return false;
    } finally {
      detail.loading = false;
      notify();
    }
  }

  async function openGroup(key, { force = false } = {}) {
    if (!key) return false;
    if (groupInFlight.has(key)) {
      if (!force) return groupInFlight.get(key);
      await groupInFlight.get(key);
    }
    const task = doOpenGroup(key).finally(() => {
      groupInFlight.delete(key);
    });
    groupInFlight.set(key, task);
    return task;
  }

  function setField(requestId, field, value) {
    const detail = state.selectedKey ? state.details.get(state.selectedKey) : null;
    if (!detail?.loaded || !detail.group?.answerable) return;
    const request = detail.group.requests.find((item) => item.id === requestId);
    if (!request) return;
    const draft = detail.drafts.get(requestId) || initialGroupDrafts(detail.group).get(requestId);
    draft.fields[field] = value;
    detail.drafts.set(requestId, draft);
    detail.submitError = "";
  }

  async function submitGroup(key = state.selectedKey) {
    const detail = key ? state.details.get(key) : null;
    if (!detail) return { ok: false, error: "请先打开请求组" };
    if (detail.loading) return { ok: false, error: "正在加载请求组，请稍候" };
    if (detail.submitting) return { ok: false, error: "提交进行中，请稍候" };
    if (!detail.loaded) {
      return { ok: false, error: detail.error || "请求组尚未加载，请先打开并刷新" };
    }
    const group = detail.group;
    const checked = buildGroupAnswers(group, detail.drafts);
    detail.fieldErrors = checked.errors ?? {};
    if (!checked.ok) {
      detail.submitError = checked.error || "请修正表单中的问题后再提交";
      notify();
      return { ok: false, error: detail.submitError, errors: detail.fieldErrors };
    }
    if (!detail.submissionId) detail.submissionId = newSubmissionId(group);
    detail.submitting = true;
    detail.submitError = "";
    notify();
    try {
      const result = await request("flow/requests/answer", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(
          requestGroupPayload(group, checked.answers, detail.submissionId),
        ),
      });
      detail.lastResult = result ?? null;
      detail.submissionId = "";
      detail.drafts = new Map();
      showNotice("已提交，等待 workflow 继续。", "success");
      if (state.selectedKey === key) state.selectedKey = null;
      await refreshPending({ silent: true, force: true });
      if (state.historyLoaded || state.mode === "history") {
        await refreshHistory({ silent: true, force: true });
      }
      return { ok: true, result };
    } catch (error) {
      const normalized = normalizeRequestError(error, { operation: "answer" });
      detail.submitError = normalized.message;
      if (normalized.refresh) {
        showNotice(normalized.message, "error");
        await refreshPending({ silent: true, force: true });
        if (state.historyLoaded || state.mode === "history") {
          await refreshHistory({ silent: true, force: true });
        }
      }
      return { ok: false, error: normalized.message, code: normalized.code };
    } finally {
      detail.submitting = false;
      notify();
    }
  }

  function closeGroup() {
    if (!state.selectedKey) return;
    state.selectedKey = null;
    notify();
  }

  function groupsForMode(mode = state.mode) {
    return mode === "history" ? state.historyGroups : state.pendingGroups;
  }

  function counts() {
    return {
      pendingGroups: pendingGroupCount(state.pendingGroups),
      pendingRequests: state.pendingGroups.reduce((sum, group) => sum + group.pendingCount, 0),
      historyGroups: state.historyGroups.length,
    };
  }

  return {
    state,
    refreshPending,
    refreshHistory,
    loadMoreHistory,
    refreshAll,
    setMode,
    openGroup,
    setField,
    submitGroup,
    closeGroup,
    groupsForMode,
    detailFor: (key) => state.details.get(key) || null,
    counts,
    hasPending: () => pendingGroupCount(state.pendingGroups) > 0,
  };
}
