// 任务面板入口：独立运行在 Agent 的 panel iframe 中，只通过自身 RPC 调
// deck 能力、通过 postMessage 消息桥与 Agent 交互；不访问 Agent DOM 或宿主内部状态。

import { pluginUI } from './plugin-ui.mjs';
import { renderMarkdown } from './deck-markdown.js';
import { fallbackLabelFor, issueActionMeta } from './deck-prompts.js';
import {
  canComment,
  canEdit,
  containerActionMeta,
  containerStateOf,
  currentRouteItem,
  environmentSummaryItem,
  filterAndSortTickets,
  isAbsoluteLocalPath,
  isClosedStatus,
  issuePrompt,
  joinLocalPath,
  labelTone,
  LIST_PAGE_SIZE,
  locationArgs,
  mapPrompt,
  mapViewFromSnapshot,
  mergeRemoteSnapshot,
  normalizeLocalPath,
  normalizeTheme,
  paginateList,
  parentTicketOf,
  promptTicketRef,
  resolveBlockers,
  splitTrackerPath,
  statusLabel,
  summaryItems,
  ticketCounts,
  ticketGroupOf,
  ticketLabels,
  unifiedListItems,
} from './deck-panel-model.js';

const ui = pluginUI();
const panel = createPanel();

function createPanel() {
  const state = {
    snapshot: null,
    mapView: null,
    detail: null,
    activeEffort: null,
    activeContainer: '',
    activeIssueId: null,
    loading: false,
    global: true,
    environment: false,
    mapsOnly: false,
    listLimit: LIST_PAGE_SIZE,
    hasMore: false,
    loadingMore: false,
    remotePage: 0,
    remoteHasMore: false,
    chooserOpen: false,
    chooserCurrentSession: false,
    chooserFiles: [],
    detailBackStack: [],
    pendingView: null,
    error: '',
    notice: '',
    filter: 'all',
    labelFilter: '',
    sort: 'number',
    locations: {},
    backends: {},
    picker: {
      open: false,
      path: '',
      parent: null,
      entries: [],
      truncated: false,
      loading: false,
      error: '',
      input: '',
    },
    backendPicker: {
      open: false,
      options: [],
      loading: false,
      error: '',
    },
    commentDraft: '',
    hosted: false,
    pinned: false,
    pendingFilter: null,
    workRoute: null,
    snapshotJson: '',
    host: {
      workspace: '',
      sessionId: null,
      theme: 'light',
      locale: 'zh-CN',
    },
  };
  let noticeTimer = null;
  let refreshTimer = null;
  let lastFocusRefreshAt = 0;
  const FOCUS_REFRESH_MIN_MS = 5000;

  const byId = (id) => document.getElementById(id);
  const el = (tag, className, text) => {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text != null) node.textContent = text;
    return node;
  };
  const clear = (node) => {
    if (node) node.replaceChildren();
  };

  function resetListLimit() {
    state.listLimit = LIST_PAGE_SIZE;
    state.hasMore = false;
  }

  function loadMoreLabel(page) {
    return state.remoteHasMore
      ? `已显示 ${page.items.length} 条，滚动到底加载更多`
      : `已显示 ${page.items.length} / ${page.total} 条，滚动到底加载更多`;
  }

  function sendToHost(message) {
    const payload = { source: 'agent-panel', version: 1, ...message };
    try {
      (globalThis.parent ?? globalThis).postMessage(payload, '*');
    } catch (error) {
      console.warn('向 Agent 发送面板消息失败', error);
    }
  }

  function applyTheme(theme) {
    document.documentElement.setAttribute('data-theme', normalizeTheme(theme));
  }

  function applyPinned(pinned) {
    state.pinned = pinned;
    const button = byId('pin_button');
    if (!button) return;
    button.classList.toggle('active', pinned);
    button.setAttribute('aria-pressed', String(pinned));
    const label = pinned ? '取消常驻面板' : '常驻面板';
    button.title = label;
    button.setAttribute('aria-label', label);
  }

  function showNotice(text) {
    state.notice = text;
    if (noticeTimer) clearTimeout(noticeTimer);
    renderNotice();
    noticeTimer = setTimeout(() => {
      state.notice = '';
      renderNotice();
      noticeTimer = null;
    }, 3200);
  }

  function applyHostMessage(data) {
    if (!data || typeof data !== 'object' || data.source !== 'agent-host' || data.version !== 1) {
      return;
    }
    if (data.type === 'init') {
      state.hosted = true;
      state.host.workspace = typeof data.workspace === 'string' ? data.workspace : '';
      state.host.sessionId = data.sessionId ?? null;
      state.host.locale = typeof data.locale === 'string' ? data.locale : 'zh-CN';
      state.picker = { ...state.picker, open: false, error: '' };
      state.backendPicker = { ...state.backendPicker, open: false, error: '' };
      state.global = true;
      state.environment = data.view === 'environment';
      state.mapsOnly = data.view === 'maps';
      state.pendingView = data.view === 'task' ? 'task' : null;
      state.pendingFilter = normalizeHostFilter(data.filter);
      state.detailBackStack = [];
      state.activeContainer = '';
      applyTheme(data.theme);
      applyPinned(data.pinned === true);
      sendToHost({ type: 'ready' });
      loadWorkspaceState({ resetSelection: true });
      return;
    }
    if (data.type === 'theme') {
      applyTheme(data.theme);
      return;
    }
    if (data.type === 'refresh') {
      scheduleRefresh();
      return;
    }
    if (data.type === 'userPrompt') {
      const ref = promptTicketRef(data.text);
      if (ref) {
        void syncPromptTicket(ref, {
          sessionId: data.sessionId ?? null,
          workspace: typeof data.workspace === 'string' ? data.workspace : '',
        });
      }
      return;
    }
    if (data.type === 'workspaceRenamed') {
      void migrateWorkspacePreferences(data.oldWorkspace, data.newWorkspace);
      return;
    }
    if (data.type === 'filter') {
      const filter = normalizeHostFilter(data.filter);
      if (!filter) return;
      state.filter = filter.group;
      state.labelFilter = filter.label;
      state.global = true;
      state.environment = false;
      state.mapsOnly = false;
      state.activeEffort = null;
      state.activeContainer = '';
      state.activeIssueId = null;
      state.detail = null;
      state.detailBackStack = [];
      resetListLimit();
      render();
      return;
    }
    if (data.type === 'view') {
      const view = data.view;
      if (view === 'task') {
        state.pendingView = 'task';
        void openCurrentTask().then((opened) => {
          if (!opened) render();
        });
        return;
      }
      state.environment = view === 'environment';
      state.mapsOnly = view === 'maps';
      state.pendingView = null;
      state.global = true;
      state.activeEffort = null;
      state.activeContainer = '';
      state.activeIssueId = null;
      state.detail = null;
      state.detailBackStack = [];
      resetListLimit();
      render();
      return;
    }
    if (data.type === 'context') {
      const nextWorkspace = typeof data.workspace === 'string' ? data.workspace : '';
      const nextSession = data.sessionId ?? null;
      const changed = nextWorkspace !== state.host.workspace;
      const sessionChanged = nextSession !== state.host.sessionId;
      state.host.workspace = nextWorkspace;
      state.host.sessionId = nextSession;
      if (changed) {
        state.picker = { ...state.picker, open: false, error: '' };
        state.backendPicker = { ...state.backendPicker, open: false, error: '' };
        state.filter = 'all';
        state.labelFilter = '';
        state.global = true;
        state.environment = false;
        state.mapsOnly = false;
        state.pendingView = null;
        state.commentDraft = '';
        state.detailBackStack = [];
        state.activeContainer = '';
        resetListLimit();
        loadWorkspaceState({ resetSelection: true });
      } else if (sessionChanged) {
        // 同一工作区切换会话时也要重取当前会话的在办路线，不能沿用上一个会话的胶囊。
        state.workRoute = null;
        renderHeader();
        void fetchWorkRoute().then(() => {
          sendSummary();
          renderHeader();
        });
      } else {
        renderHeader();
      }
    }
  }

  function normalizeHostFilter(value) {
    if (!value || typeof value !== 'object') return null;
    if (
      !['all', 'open', 'triage', 'takeable', 'claimed', 'blocked', 'closed'].includes(
        value.group,
      )
    ) {
      return null;
    }
    return {
      group: value.group,
      label: typeof value.label === 'string' ? value.label : '',
    };
  }

  function sendSummary() {
    if (!state.hosted) return;
    const items = state.snapshot
      ? summaryItems(state.snapshot, state.workRoute)
      : [environmentSummaryItem()];
    sendToHost({ type: 'summary', items });
  }

  async function fetchWorkRoute() {
    try {
      const result = await rpc('work_route', { sessionId: state.host.sessionId ?? '' });
      state.workRoute = result?.data && typeof result.data === 'object' ? result.data : null;
    } catch {
      state.workRoute = null;
    }
  }

  function isLocalBackend(id) {
    const value = String(id ?? '').trim();
    return !value || value === 'local-markdown';
  }

  function currentLocation() {
    const key = state.host.workspace || '';
    const saved = state.locations[key];
    if (saved) return saved;
    return { workspace: state.host.workspace || '', trackerRoot: '', label: '' };
  }

  function locationLabel(location = currentLocation()) {
    return (
      location.label ||
      joinLocalPath(location.workspace || state.host.workspace, location.trackerRoot) ||
      state.host.workspace ||
      ''
    );
  }

  function applyWorkspacePreferences(workspaceKey, preferences) {
    const locations = { ...state.locations };
    if (preferences?.location) locations[workspaceKey] = preferences.location;
    else delete locations[workspaceKey];
    state.locations = locations;
    const backends = { ...state.backends };
    if (preferences?.backend) backends[workspaceKey] = preferences.backend;
    else delete backends[workspaceKey];
    state.backends = backends;
  }

  async function loadPreferences(workspaceKey) {
    if (!workspaceKey) return;
    try {
      const raw = await ui.invoke('preferences_get', { workspace: workspaceKey });
      applyWorkspacePreferences(workspaceKey, JSON.parse(raw));
    } catch (error) {
      showNotice(`读取 Deck 偏好失败：${error.message ?? error}`);
    }
  }

  async function savePreferences(patch) {
    const workspaceKey = state.host.workspace || '';
    const raw = await ui.invoke('preferences_set', { workspace: workspaceKey, ...patch });
    const preferences = JSON.parse(raw);
    applyWorkspacePreferences(workspaceKey, preferences);
    return preferences;
  }

  async function migrateWorkspacePreferences(oldWorkspace, newWorkspace) {
    const oldKey = String(oldWorkspace ?? '').trim();
    const newKey = String(newWorkspace ?? '').trim();
    if (!oldKey || !newKey || oldKey === newKey) return;
    try {
      const oldPrefs = JSON.parse(
        await ui.invoke('preferences_get', { workspace: oldKey }),
      );
      if (!oldPrefs?.location && !oldPrefs?.backend) return;
      const patch = {};
      if (oldPrefs.location) patch.location = oldPrefs.location;
      if (oldPrefs.backend) patch.backend = oldPrefs.backend;
      await ui.invoke('preferences_set', { workspace: newKey, ...patch });
      // 迁移完成后清掉旧工作区键，避免偏好残留在已不存在的项目路径下。
      await ui.invoke('preferences_set', {
        workspace: oldKey,
        location: null,
        backend: null,
      });
      // 同步本地缓存，后续 context 刷新会按新工作区重新加载。
      const locations = { ...state.locations };
      delete locations[oldKey];
      if (oldPrefs.location) locations[newKey] = oldPrefs.location;
      state.locations = locations;
      const backends = { ...state.backends };
      delete backends[oldKey];
      if (oldPrefs.backend) backends[newKey] = oldPrefs.backend;
      state.backends = backends;
    } catch {
      // 迁移失败不阻断项目重命名；现有最近位置回退仍可保证数据可见。
    }
  }

  async function loadWorkspaceState({ resetSelection = false, refresh = false } = {}) {
    await loadPreferences(state.host.workspace || '');
    await loadSnapshot({ resetSelection, refresh });
  }

  async function rememberLocation(location) {
    try {
      await savePreferences({ location });
      return true;
    } catch (error) {
      pickerError(`保存 Tracker 位置失败：${error.message ?? error}`);
      return false;
    }
  }

  function currentBackend() {
    return state.backends[state.host.workspace || ''] || '';
  }

  async function rememberBackend(id) {
    try {
      await savePreferences({ backend: id || null });
      return true;
    } catch (error) {
      state.backendPicker = {
        ...state.backendPicker,
        error: `保存后端选择失败：${error.message ?? error}`,
      };
      render();
      return false;
    }
  }

  async function rpcAt(location, name, args = {}) {
    if (!location?.workspace) {
      throw new Error('缺少当前会话工作区，无法定位 tracker（面板不会回退到 Deck 插件配置）');
    }
    const payload = { ...locationArgs(location), ...args };
    const backend = currentBackend();
    if (backend) payload.backend = backend;
    const raw = await ui.invoke(name, payload);
    return JSON.parse(raw);
  }

  async function rpc(name, args = {}) {
    return rpcAt(currentLocation(), name, args);
  }

  async function probeLocation(location) {
    try {
      const snapshot = await rpcAt(location, 'snapshot', {});
      return snapshot && typeof snapshot === 'object' ? snapshot : null;
    } catch {
      return null;
    }
  }

  function pickerError(message) {
    state.picker = { ...state.picker, open: true, loading: false, error: message };
    render();
  }

  async function associateLocation(rawValue) {
    const raw = normalizeLocalPath(rawValue);
    if (!raw) {
      pickerError('请输入或选择 Tracker 位置。');
      return;
    }
    if (!isAbsoluteLocalPath(raw)) {
      pickerError('请输入绝对路径，例如 D:\\project 或 D:\\project\\.scratch。');
      return;
    }
    const workspaceLocation = { workspace: raw, trackerRoot: '', label: raw };
    const workspaceSnapshot = await probeLocation(workspaceLocation);
    let found = null;
    if (workspaceSnapshot) {
      found = workspaceLocation;
      const parts = splitTrackerPath(raw);
      if (parts) {
        const trackerLocation = {
          workspace: parts.parent,
          trackerRoot: parts.name,
          label: raw,
        };
        const trackerSnapshot = await probeLocation(trackerLocation);
        const hasEfforts =
          Array.isArray(trackerSnapshot?.efforts) && trackerSnapshot.efforts.length > 0;
        if (hasEfforts || parts.name.toLowerCase() === '.scratch') {
          found = trackerLocation;
        }
      }
    }
    if (!found) {
      pickerError('该位置不存在或不可访问；请输入已存在的项目目录或 tracker 根目录的绝对路径。');
      return;
    }
    if (!(await rememberLocation(found))) return;
    state.picker = { ...state.picker, open: false, error: '', loading: false };
    await loadSnapshot({ resetSelection: true });
  }

  async function useWorkspaceLocation() {
    try {
      await savePreferences({ location: null });
    } catch (error) {
      pickerError(`清除 Tracker 位置失败：${error.message ?? error}`);
      return;
    }
    state.picker = { ...state.picker, open: false, error: '', loading: false };
    await loadSnapshot({ resetSelection: true });
  }

  async function fetchDirectory(path) {
    const raw = path ? await ui.invoke('list_directories', { path }) : await ui.invoke('list_directories', {});
    return JSON.parse(raw);
  }

  async function loadPickerDirectory(path, { fallbackRoots = false } = {}) {
    state.picker = { ...state.picker, loading: true, error: '' };
    render();
    try {
      let data;
      try {
        data = await fetchDirectory(path);
      } catch (error) {
        if (fallbackRoots && path) data = await fetchDirectory('');
        else throw error;
      }
      state.picker = {
        open: true,
        path: typeof data.path === 'string' ? data.path : '',
        parent: typeof data.parent === 'string' ? data.parent : null,
        entries: Array.isArray(data.entries) ? data.entries : [],
        truncated: Boolean(data.truncated),
        loading: false,
        error: '',
        input: typeof data.path === 'string' ? data.path : '',
      };
    } catch (error) {
      state.picker = {
        ...state.picker,
        loading: false,
        error: `读取目录失败：${error.message ?? error}`,
      };
    }
    render();
  }

  function openBuiltInLocationPicker() {
    state.picker = {
      open: true,
      path: '',
      parent: null,
      entries: [],
      truncated: false,
      loading: true,
      error: '',
      input: '',
    };
    render();
    const start = currentLocation().workspace || state.host.workspace || '';
    loadPickerDirectory(start, { fallbackRoots: true });
  }

  async function openLocationPicker() {
    let result = null;
    try {
      const raw = await ui.invoke(
        'pick_directory',
        { initialPath: currentLocation().workspace || state.host.workspace || '' },
        { timeoutMs: 300000 },
      );
      result = JSON.parse(raw);
    } catch (error) {
      showNotice('系统文件夹选择器不可用，已切换内置目录选择器');
      openBuiltInLocationPicker();
      return;
    }
    if (result?.cancelled) return;
    if (result?.path) {
      await associateLocation(result.path);
      return;
    }
    openBuiltInLocationPicker();
  }

  function closeLocationPicker() {
    state.picker = { ...state.picker, open: false, error: '', loading: false };
    render();
  }

  function goToPickerInput() {
    const raw = normalizeLocalPath(state.picker.input);
    loadPickerDirectory(raw);
  }

  async function openBackendPicker() {
    state.backendPicker = { open: true, options: [], loading: true, error: '' };
    render();
    try {
      const raw = await ui.invoke('list_backends', {});
      const data = JSON.parse(raw);
      state.backendPicker = {
        open: true,
        options: Array.isArray(data.backends) ? data.backends : [],
        loading: false,
        error: '',
      };
    } catch (error) {
      state.backendPicker = {
        open: true,
        options: [],
        loading: false,
        error: `读取后端列表失败：${error.message ?? error}`,
      };
    }
    render();
  }

  function closeBackendPicker() {
    state.backendPicker = { ...state.backendPicker, open: false, error: '' };
    render();
  }

  async function chooseBackend(id) {
    if (!(await rememberBackend(id))) return;
    state.backendPicker = { ...state.backendPicker, open: false, error: '' };
    await loadSnapshot({ resetSelection: true });
  }

  async function fetchSnapshotPages(pageCount = 1, { refresh = false } = {}) {
    const count = Math.max(1, Math.trunc(Number(pageCount)) || 1);
    let merged = null;
    for (let page = 1; page <= count; page += 1) {
      const part = await rpc('snapshot', refresh ? { page, refresh: true } : { page });
      merged = merged ? mergeRemoteSnapshot(merged, part) : part;
      if (!part?.pagination || !part.pagination.hasMore) break;
    }
    return merged;
  }

  async function loadSnapshot({ resetSelection = false, silent = false, refresh = false } = {}) {
    if (!silent) {
      state.loading = true;
      state.error = '';
      render();
    }
    const pendingFilter = state.pendingFilter;
    state.pendingFilter = null;
    let changed = true;
    try {
      const pages = resetSelection ? 1 : Math.max(1, state.remotePage || 1);
      const snapshot = await fetchSnapshotPages(pages, { refresh });
      const serialized = JSON.stringify(snapshot);
      if (silent && serialized === state.snapshotJson) {
        changed = false;
        state.snapshot = snapshot;
        await fetchWorkRoute();
        sendSummary();
        return;
      }
      state.snapshot = snapshot;
      state.snapshotJson = serialized;
      const pagination = snapshot?.pagination;
      if (resetSelection) {
        resetListLimit();
        state.remotePage = pagination ? Number(pagination.page ?? 1) : 0;
        state.remoteHasMore = Boolean(pagination?.hasMore);
        state.loadingMore = false;
        state.detailBackStack = [];
        state.activeEffort = null;
        state.activeContainer = '';
        state.activeIssueId = null;
        state.mapView = null;
        state.detail = null;
        state.global = true;
        state.commentDraft = '';
        if (!pendingFilter) {
          state.filter = 'all';
          state.labelFilter = '';
        }
      } else if (pagination) {
        state.remotePage = Number(pagination.page ?? 0) || 0;
        state.remoteHasMore = Boolean(pagination.hasMore);
      } else {
        state.remotePage = 0;
        state.remoteHasMore = false;
      }
      const efforts = Array.isArray(snapshot.efforts) ? snapshot.efforts : [];
      if (
        state.activeEffort &&
        !efforts.some((effort) => effort.slug === state.activeEffort)
      ) {
        state.activeEffort = null;
        state.activeContainer = '';
        state.activeIssueId = null;
        state.mapView = null;
        state.detail = null;
        state.global = true;
        if (!pendingFilter) {
          state.filter = 'all';
          state.labelFilter = '';
        }
      }
      if (pendingFilter) {
        state.filter = pendingFilter.group;
        state.labelFilter = pendingFilter.label;
        state.global = true;
        state.environment = false;
        state.activeEffort = null;
        state.activeContainer = '';
        resetListLimit();
      }
      if (state.activeEffort && !state.global) {
        await loadEffort(state.activeEffort, { keepIssue: !resetSelection });
      }
      await fetchWorkRoute();
      if (state.pendingView === 'task') {
        state.pendingView = null;
        await openCurrentTask();
      }
      sendSummary();
    } catch (error) {
      if (!silent) {
        state.error = `读取 Deck 数据失败：${error.message ?? error}`;
        state.snapshot = null;
        state.snapshotJson = '';
        sendSummary();
      }
    } finally {
      if (!silent) state.loading = false;
      if (!silent || changed) render();
    }
  }

  function scheduleRefresh() {
    if (refreshTimer) return;
    refreshTimer = globalThis.setTimeout(() => {
      refreshTimer = null;
      void refreshFromEvent();
    }, 120);
  }

  async function refreshFromEvent() {
    if (
      !state.hosted ||
      state.loading ||
      state.picker.open ||
      state.backendPicker.open ||
      document.visibilityState === 'hidden'
    ) {
      return;
    }
    try {
      await loadSnapshot({ resetSelection: false, silent: true });
    } catch {
      // 事件刷新失败不打断当前界面；下一次事件或手动刷新再重试。
    }
  }

  async function loadMoreRemotePage() {
    const next = Math.max(1, state.remotePage || 1) + 1;
    state.loadingMore = true;
    try {
      const part = await rpc('snapshot', { page: next });
      state.snapshot = mergeRemoteSnapshot(state.snapshot, part);
      state.snapshotJson = JSON.stringify(state.snapshot);
      state.remotePage = part?.pagination ? next : 0;
      state.remoteHasMore = Boolean(part?.pagination?.hasMore);
      if (!state.global && state.activeEffort) {
        const view = mapViewFromSnapshot(state.snapshot, state.activeEffort);
        if (view) state.mapView = view;
      }
      // 等远端返回期间用户可能已经往上滚走；按渲染前的当前位置恢复，
      // 不能再用发起加载时捕获的旧底部位置把人拉回去。
      const top = byId('main_area')?.scrollTop ?? 0;
      state.listLimit += LIST_PAGE_SIZE;
      render();
      const nextMain = byId('main_area');
      if (nextMain) nextMain.scrollTop = top;
    } catch (error) {
      showNotice(`加载下一页失败：${error.message ?? error}`);
    } finally {
      state.loadingMore = false;
    }
  }

  async function loadEffort(slug, { keepIssue = true } = {}) {
    state.activeEffort = slug;
    try {
      const view = !isLocalBackend(state.snapshot?.backend)
        ? mapViewFromSnapshot(state.snapshot, slug)
        : await rpc('map_tickets', { effort: slug });
      if (!view) throw new Error(`找不到需求：${slug}`);
      state.mapView = view;
      if (state.activeContainer === 'spec' && view.spec) state.activeContainer = 'spec';
      else if (state.activeContainer === 'map' && view.map) state.activeContainer = 'map';
      else state.activeContainer = view.map ? 'map' : view.spec ? 'spec' : '';
      const tickets = Array.isArray(view.tickets) ? view.tickets : [];
      const existing = keepIssue && tickets.some((ticket) => ticket.id === state.activeIssueId);
      if (!existing) {
        state.activeIssueId = null;
        state.detail = null;
        state.commentDraft = '';
      }
      if (state.activeIssueId) {
        await loadDetail(state.activeIssueId);
      }
    } catch (error) {
      state.error = `读取地图失败：${error.message ?? error}`;
    }
  }

  async function loadDetail(id, { refresh = false } = {}) {
    state.activeIssueId = id;
    try {
      state.detail = await rpc(
        'issue_detail',
        refresh ? { id, refresh: true } : { id },
      );
    } catch (error) {
      state.error = `读取任务详情失败：${error.message ?? error}`;
      state.detail = null;
    }
  }

  async function refreshCurrentView() {
    if (state.activeIssueId) {
      state.loading = true;
      state.error = '';
      render();
      try {
        await loadDetail(state.activeIssueId, { refresh: true });
      } finally {
        state.loading = false;
        render();
      }
      return;
    }
    await loadWorkspaceState({ resetSelection: false, refresh: true });
  }

  async function selectEffort(slug, containerKind = '') {
    state.loading = true;
    state.error = '';
    state.activeIssueId = null;
    state.detail = null;
    state.commentDraft = '';
    state.activeEffort = slug;
    state.activeContainer =
      containerKind === 'spec' || containerKind === 'map' ? containerKind : '';
    state.mapView = null;
    state.filter = 'all';
    state.labelFilter = '';
    state.global = false;
    state.environment = false;
    state.detailBackStack = [];
    resetListLimit();
    render();
    try {
      await loadEffort(slug, { keepIssue: false });
    } finally {
      state.loading = false;
      render();
    }
  }

  async function openCurrentTask() {
    const current = currentRouteItem(state.workRoute);
    if (!current?.ticketKey) return false;
    const key = String(current.ticketKey).replace(/^#/, '');
    const items = unifiedListItems(state.snapshot);
    const issues = items.filter((item) => !item.mapItem);
    const match =
      issues.find((item) => item.title && item.title === current.title) ??
      issues.find(
        (item) => String(item.number) === key || item.slug === key || item.id === key,
      );
    if (!match) {
      const effort = Array.isArray(state.snapshot?.efforts)
        ? state.snapshot.efforts.find((item) => item.slug === key)
        : null;
      if (effort) {
        await selectEffort(effort.slug);
        return true;
      }
      return false;
    }
    const history = captureViewState();
    state.environment = false;
    state.mapsOnly = false;
    state.global = true;
    state.activeEffort = null;
    state.activeContainer = '';
    await selectIssue(match.id, { history });
    return true;
  }

  function captureViewState() {
    return {
      activeIssueId: state.activeIssueId,
      detail: state.detail,
      global: state.global,
      environment: state.environment,
      mapsOnly: state.mapsOnly,
      activeEffort: state.activeEffort,
      activeContainer: state.activeContainer,
      mapView: state.mapView,
      filter: state.filter,
      labelFilter: state.labelFilter,
      sort: state.sort,
      listLimit: state.listLimit,
      hasMore: state.hasMore,
      scrollTop: byId('main_area')?.scrollTop ?? 0,
    };
  }

  async function selectIssue(id, { history = null } = {}) {
    const origin = history ?? captureViewState();
    state.detailBackStack.push(origin);
    state.loading = true;
    state.error = '';
    state.commentDraft = '';
    state.activeIssueId = id;
    state.detail = null;
    render();
    try {
      await loadDetail(id);
    } finally {
      state.loading = false;
      render();
    }
  }

  function backToList() {
    const previous = state.detailBackStack.pop();
    if (previous) {
      Object.assign(state, previous);
      state.error = '';
      state.loading = false;
    } else {
      state.activeIssueId = null;
      state.detail = null;
    }
    state.commentDraft = '';
    render();
    if (previous) {
      const main = byId('main_area');
      if (main) main.scrollTop = previous.scrollTop ?? 0;
    }
  }

  async function submitComment() {
    if (!state.detail) return;
    const body = state.commentDraft.trim();
    if (!body) return;
    try {
      await rpc('comment_add', { id: state.detail.id, body });
      state.commentDraft = '';
      sendToHost({ type: 'notify', message: '已添加评论', level: 'success' });
      await loadSnapshot();
    } catch (error) {
      state.error = `添加评论失败：${error.message ?? error}`;
      sendToHost({ type: 'notify', message: `添加评论失败：${error.message ?? error}`, level: 'error' });
      render();
    }
  }

  async function markCurrentTicket(issue) {
    const sessionId = state.host.sessionId;
    if (!issue || issue.mapItem || !sessionId) return;
    const key = issue.number != null ? String(issue.number) : String(issue.slug || issue.id || '');
    if (!key) return;
    try {
      await rpc('issue_report', {
        key,
        effort: issue.effort,
        sessionId,
      });
      await fetchWorkRoute();
      sendSummary();
    } catch {
      // 当前会话可能已切换/不可写；不阻断提示词注入，由 Agent 的 deck_issue_report 兜底。
    }
  }

  async function syncPromptTicket(ref, fallback = {}) {
    const sessionId = fallback.sessionId || state.host.sessionId;
    if (!ref?.key || !sessionId) return;
    if (!state.host.sessionId && fallback.sessionId) state.host.sessionId = fallback.sessionId;
    if (!state.host.workspace && fallback.workspace) state.host.workspace = fallback.workspace;
    try {
      const location = currentLocation();
      if (!location.workspace && fallback.workspace) location.workspace = fallback.workspace;
      let effort = ref.effort;
      if (!effort && state.snapshot?.efforts) {
        // 旧数据可能存在跨 effort 重号；裸 `#N` 优先选当前唯一未关闭的那张。
        const matches = state.snapshot.efforts.flatMap((item) =>
          (Array.isArray(item?.issues) ? item.issues : []).filter(
            (issue) => String(issue?.number ?? '') === String(ref.key),
          ),
        );
        if (matches.length === 1) effort = String(matches[0]?.effort ?? '').trim();
        else if (matches.length > 1) {
          const open = matches.filter((issue) => issue?.isOpen !== false);
          if (open.length === 1) effort = String(open[0]?.effort ?? '').trim();
        }
      }
      const result = await rpcAt(location, 'issue_report', {
        key: ref.key,
        ...(effort ? { effort } : {}),
        sessionId,
      });
      if (result?.status && result.status !== 'ok') return;
      await fetchWorkRoute();
      sendSummary();
    } catch {
      // 用户输入里的票号解析/上报失败不影响发送；Agent 仍可在 deck 写工具时同步路线。
    }
  }

  function promptIssue(mode) {
    if (!state.detail) return;
    if (!state.detail.mapItem) void markCurrentTicket(state.detail);
    sendToHost({
      type: 'insertPrompt',
      text: issuePrompt(state.detail, mode, state.snapshot?.workspace ?? ''),
      send: false,
    });
    showNotice('已把提示词填入 Agent 输入框');
  }

  function promptIssueNewSession() {
    if (!state.detail) return;
    const title = issueDisplayTitle(state.detail);
    sendToHost({
      type: 'newSession',
      text: issuePrompt(state.detail, 'start', state.snapshot?.workspace ?? ''),
      ...(title ? { title } : {}),
    });
    showNotice('已在新会话中打开并填入提示词');
  }

  function effortFor(slug) {
    return (Array.isArray(state.snapshot?.efforts) ? state.snapshot.efforts : []).find(
      (effort) => effort?.slug === slug,
    ) ?? null;
  }

  function containerViewFor(item) {
    const effort = effortFor(item.effort);
    if (state.mapView && state.mapView.effort === item.effort) return state.mapView;
    return {
      effort: item.effort,
      title: item.title,
      map: effort?.map ?? null,
      spec: effort?.spec ?? null,
      tickets: Array.isArray(effort?.issues) ? effort.issues : [],
      edges: [],
    };
  }

  function promptForItem(item) {
    if (item?.mapItem) {
      const view = containerViewFor(item);
      const kind = item.containerKind || (view.map ? 'map' : 'spec');
      return mapPrompt(
        item.effort,
        view,
        'continue',
        state.snapshot?.workspace ?? '',
        kind,
      );
    }
    return issuePrompt(item, 'start', state.snapshot?.workspace ?? '');
  }

  function promptItem(item) {
    if (!item) return;
    const text = promptForItem(item);
    if (!text) return;
    if (!item.mapItem) void markCurrentTicket(item);
    sendToHost({ type: 'insertPrompt', text, send: false });
    showNotice('已把提示词填入 Agent 输入框');
  }

  function promptItemNewSession(item) {
    if (!item) return;
    const text = promptForItem(item);
    if (!text) return;
    const title = item.mapItem
      ? String(item.title || item.effort || '').trim()
      : issueDisplayTitle(item);
    sendToHost({ type: 'newSession', text, ...(title ? { title } : {}) });
    showNotice('已在新会话中打开并填入提示词');
  }

  function openTarget(open, path) {
    if (open?.url) {
      globalThis.open(open.url, '_blank', 'noopener,noreferrer');
      return;
    }
    const localPath = open?.path || path;
    if (localPath) openFile(localPath);
  }

  function openOriginal(item) {
    openTarget(item?.open, item?.path);
  }

  function openContainerDetail(doc) {
    if (!isLocalBackend(state.snapshot?.backend) && String(doc?.path ?? '').startsWith('#')) {
      void selectIssue(doc.path);
      return;
    }
    openTarget(doc?.open, doc?.path);
  }

  function promptMap(mode) {
    if (!state.activeEffort || !state.mapView) return;
    const kind =
      state.activeContainer === 'spec' && state.mapView.spec
        ? 'spec'
        : state.mapView.map
          ? 'map'
          : 'spec';
    sendToHost({
      type: 'insertPrompt',
      text: mapPrompt(
        state.activeEffort,
        state.mapView,
        mode,
        state.snapshot?.workspace ?? '',
        kind,
      ),
      send: false,
    });
    showNotice(
      kind === 'spec' ? '已把规格提示词填入 Agent 输入框' : '已把地图提示词填入 Agent 输入框',
    );
  }

  function containerTargetKind() {
    const view = state.mapView;
    if (!view) return '';
    if (state.activeContainer === 'spec' && view.spec) return 'spec';
    if (state.activeContainer === 'map' && view.map) return 'map';
    return view.map ? 'map' : view.spec ? 'spec' : '';
  }

  function ticketsForEffort(slug) {
    if (state.mapView && state.mapView.effort === slug && Array.isArray(state.mapView.tickets)) {
      return state.mapView.tickets;
    }
    const effort = effortFor(slug);
    return Array.isArray(effort?.issues) ? effort.issues : [];
  }

  function createWorkspace() {
    return (
      state.snapshot?.workspace ||
      currentLocation().workspace ||
      state.host.workspace ||
      ''
    );
  }

  function newRequirementPrompt(kind) {
    const workspace = createWorkspace();
    if (kind === 'spec') {
      return `/grill-with-docs
请帮我讨论一个需求（严格遵循 grill-with-docs 技能规则）。

从第一性原理出发。

仓库（已自动填入当前工作区）：${workspace}

## 调查（建议先查后问）
- [ ] 建议先阅读本票正文、评论及仓内相关内容后再提问。
- [ ] 建议优先复用仓内既有相关笔记（查找与存放均循仓内习惯），复用时仅记录路径与一句话结论，不粘贴全文。
- [ ] 确认已找到的既有笔记无法回答本次问题后，再按 /research 规则新查一次，并用一句话说明不适用的原因，新笔记路径回填至正文。
- [ ] 提问前用一句话说明已查阅范围。

## 讨论收尾（下面这些动作由用户手动执行，不要替用户做）
- [ ] 讨论结束、结论对齐后，提醒用户手动执行一次 /to-spec，把结论生成规格 issue。
- [ ] 在规格 issue 生成后，再提醒用户手动执行一次 /to-tickets，把规格 issue 拆成实施 issue。

## 工具
- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。
- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。
- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。\n\n需求描述：`;
    }
    return `/wayfinder
请帮我处理一个需求（严格遵循 wayfinder 技能规则）。

从第一性原理出发。

仓库（已自动填入当前工作区）：${workspace}

## 调查（建议先查后问）
- [ ] 建议先阅读本票正文、评论及仓内相关内容后再提问。
- [ ] 建议优先复用仓内既有相关笔记（查找与存放均循仓内习惯），复用时仅记录路径与一句话结论，不粘贴全文。
- [ ] 确认已找到的既有笔记无法回答本次问题后，再按 /research 规则新查一次，并用一句话说明不适用的原因，新笔记路径回填至正文。
- [ ] 提问前用一句话说明已查阅范围。

## 并行与串行
- [ ] 画 map、定 sub-issue 时，就把各个 sub-issue 之间的并行与串行关系一次想清楚：能同时开工、互不等待的是并行，不用另外标注——并行就是彼此之间不连 blockedBy 边；必须等前一个办完才能开工的才是串行，后一个的 blockedBy 指着前一个。
- [ ] 串行只留在真有先后要求的地方：后一个要用前一个的结论、共用同一组文件或接口、合拢会打架的，先串行；各自独立、合拢不打架的，才并行。

## 收尾
- [ ] 结束前先把各个 sub-issue 的并行与串行关系再查一遍：blockedBy 是否不多不少、串行链条有没有断开或绕圈、并行的 sub-issue 是否真能同时开工；对不上的先把边改对。
- [ ] 再把这次讨论的结论告诉用户：建了新 map 就写明编号，并说清哪些 sub-issue 并行、哪些串行、谁等谁；没建成就写明下一步。

## 工具
- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。
- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。
- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。\n\n需求描述：`;
  }

  function newBugPrompt() {
    const workspace = createWorkspace();
    return `/wayfinder
请帮我新增一个 BUG 单（按 wayfinder 技能规则处理）。

从第一性原理出发。

仓库：${workspace}
新建的单子必须带上 bug 标签；如果还没有经过诊断，同时带上 needs-triage 标签。远端后端按原生标签方式打标签，本地 Markdown 后端在正文加标签行（例如 Labels: bug, needs-triage）。


## 澄清
- [ ] 有假设先用 grilling 澄清，不默认；已给的不重问；四项全空时不建单、先回问报告人，有现象但字段不全则建单并标 needs-info

## 调查（建议先查后问）
- [ ] 建议先阅读本票正文、评论及仓内相关内容后再提问。
- [ ] 建议优先复用仓内既有相关笔记（查找与存放均循仓内习惯），复用时仅记录路径与一句话结论，不粘贴全文。
- [ ] 确认已找到的既有笔记无法回答本次问题后，再按 /research 规则新查一次，并用一句话说明不适用的原因，新笔记路径回填至正文。
- [ ] 提问前用一句话说明已查阅范围。

## 查重
- [ ] 收齐「实际」后，扫一遍工具能看见的全部 BUG 单：先调 deck_issue_list（state=open、labels=['bug']、limit=200）一次取全，再调一次（state=closed、labels=['bug']、limit=200）一次取全；看返回的编号、标题、标签和更新时间，不要只看前几条。
- [ ] 这两次是全扫，不要用关键词搜索代替：同一个问题可能用完全不同的说法描述，关键词会漏。
- [ ] 标题像的再调 deck_issue_get 看正文；工具回执说清单可能不全时，把这句记下来。
- [ ] 有命中时不要自己先下结论：把最多 3 张候选（编号、标题、像在哪里）列给报告人，问一句「这些是不是同一个问题」，等到回答再决定。
- [ ] 报告人确认是同一问题、旧单还开着：不建新单，在旧单下评论补充这次的现象和复现步骤；旧单不关闭。
- [ ] 报告人确认是同一问题、旧单已关闭：按回归处理，建新单并在正文写明「回归：原单 #编号」，关联旧单。
- [ ] 报告人确认不是，或没有命中：建新单，正文写明看过的候选和报告人的回答。
- [ ] 报告人不确定：把旧单链接发给报告人再看一眼；仍不能判断时按新建处理并关联候选、标 needs-info。
- [ ] 两次扫描与查重记录是建单的前置条件：缺任何一步，先补完再建单；工具本身报错时，把错误写进查重记录再建单。

## 查重记录
- [ ] 新单正文固定加一节「## 查重记录」，没有命中也要写；按实际查重过程填，不要编造。
- [ ] 扫描：查了哪些状态与标签、各拿到多少张；工具说清单可能不全，就写在这里。
- [ ] 命中：候选的编号与标题；没有就写「无」。
- [ ] 报告人确认：报告人怎么回答的。
- [ ] 结论：新建 / 关联哪张旧单 / 按回归新建。

## 自查
- [ ] 逐项核对无遗漏；查重记录已写进正文（或已在旧单评论）；结束前写明真实状态

## 工具
- [ ] issue 相关操作优先使用 deck_ 开头的工具处理，如果deck_工具异常，根据当前工作区选择合适方式处理。
- [ ] 及时使用 deck_issue_report 工具上报处理过、处理中的 issue 编号。
- [ ] 每轮回复收尾时先判断一次：用户接下来几乎一定会做什么？想得到就调用 suggest_next_steps 给出 2~4 条最可能被他选中的做法；这一轮在等用户拍板时，其中一条把每题的推荐答案列好；想不到就不调用。` + `

下面四项是帮报告人把情况说清楚的提示，不是四道必答题：知道多少写多少，说不清的可以空着。
四项全空时先回问报告人，不要替他编；只答出一部分时照常建单，缺的地方标 needs-info。

实际（看到了什么现象；知道影响范围就一并写上）：
期望（原本预期是什么样；和实际看到的差异写清楚）：
复现步骤（能说清前置条件和场景就先写，再按编号步骤写；只是偶发的话写下大概频率）：
环境信息（知道的话写上 OS 版本、软件版本、运行环境）：`;
  }

  function resetChooser() {
    state.chooserOpen = false;
    state.chooserCurrentSession = false;
    state.chooserFiles = [];
  }

  function openNewSessionWithText(text, notice, attachments = []) {
    resetChooser();
    render();
    sendToHost({
      type: 'newSession',
      text,
      ...(attachments.length ? { attachments } : {}),
    });
    showNotice(notice);
  }

  function insertCurrentSessionWithText(text, notice, attachments = []) {
    resetChooser();
    render();
    sendToHost({
      type: 'insertPrompt',
      text,
      send: false,
      ...(attachments.length ? { attachments } : {}),
    });
    sendToHost({ type: 'close' });
    showNotice(notice);
  }

  function promptNewRequirement(kind, currentSession = false) {
    const text = newRequirementPrompt(kind);
    const attachments = [...state.chooserFiles];
    if (currentSession) {
      insertCurrentSessionWithText(
        text,
        kind === 'spec' ? '已把实施地图提示词填入当前输入框' : '已把探索地图提示词填入输入框',
        attachments,
      );
      return;
    }
    openNewSessionWithText(
      text,
      kind === 'spec' ? '已在新会话中填入实施地图提示词' : '已在新会话中填入探索地图提示词',
      attachments,
    );
  }

  function promptNewBug() {
    openNewSessionWithText(newBugPrompt(), '已在新会话中填入新建 BUG 单提示词');
  }

  function absoluteOpenPath(path) {
    const base =
      state.snapshot?.workspace || currentLocation().workspace || state.host.workspace || '';
    return joinLocalPath(base, path);
  }

  function openFile(path) {
    if (!path) return;
    const workspace = state.snapshot?.workspace || currentLocation().workspace || '';
    sendToHost({ type: 'openFile', path: absoluteOpenPath(path), workspace });
  }

  function revealFile(path) {
    if (!path) return;
    const workspace = state.snapshot?.workspace || currentLocation().workspace || '';
    sendToHost({ type: 'revealPath', path: absoluteOpenPath(path), workspace });
  }

  function renderHeader() {
    const refresh = byId('refresh_button');
    if (refresh) refresh.disabled = state.loading;
  }

  function renderNotice() {
    const node = byId('notice_line');
    if (!node) return;
    node.textContent = state.notice || '';
    node.hidden = !state.notice;
  }



  function labelChip(label) {
    return el('span', `deck-label is-${labelTone(label)}`, label);
  }

  function labelList(labels) {
    const wrap = el('div', 'deck-labels');
    for (const label of labels ?? []) {
      wrap.append(labelChip(label));
    }
    return wrap;
  }

  function markdownNode(source, extraClass = '') {
    const node = el('div', extraClass ? `deck-markdown ${extraClass}` : 'deck-markdown');
    node.innerHTML = renderMarkdown(source);
    return node;
  }

  function doneCheck() {
    const node = el('span', 'deck-check', '✓');
    node.title = '已完成';
    node.setAttribute('aria-label', '已完成');
    return node;
  }

  function displayStatus(issue) {
    return issue?.isOpen === false ? '已完成' : statusLabel(issue);
  }

  // 详情/列表已经有独立的 #票号 展示；本地 Markdown 票面标题常自带 “14: …”/“02: …” 前缀，
  // 允许前导零，避免显示成 “#14 14: …” 或 “#2 02: …”。
  function issueDisplayTitle(issue) {
    const raw = String(issue?.title || issue?.slug || issue?.id || '').trim();
    const number = issue?.number;
    if (number == null || !raw) return raw;
    const escaped = String(number).replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const stripped = raw
      .replace(new RegExp(`^(?:#\\s*)?0*${escaped}\\s*(?:[:：.、\\-–—]\\s*|\\s+)`), '')
      .trim();
    return stripped || raw;
  }

  // 每个 tracker 内票号全局递增，展示与注入统一用短票号 `#票号`（不再带 effort 前缀）。
  function issueNumberLabel(issue, fallback = '#') {
    if (issue?.number != null) return `#${issue.number}`;
    const key = String(issue?.slug ?? '').trim();
    return key ? `#${key}` : fallback;
  }

  function actionButton(label, onClick, title = '') {
    const button = el('button', 'deck-button', label);
    button.type = 'button';
    if (title) button.title = title;
    button.addEventListener('click', onClick);
    return button;
  }

  function actionIconButton(label, svg, onClick, title = '') {
    const button = el('button', 'deck-button deck-action-button');
    button.type = 'button';
    button.title = title || label;
    button.innerHTML = `${svg}<span></span>`;
    button.querySelector('span').textContent = label;
    button.addEventListener('click', onClick);
    return button;
  }

  function iconActionButton(label, icon, onClick, title = '') {
    const button = el('button', 'deck-button deck-primary deck-action-button');
    button.type = 'button';
    if (title) button.title = title;
    button.innerHTML = `${icon}<span></span>`;
    button.querySelector('span').textContent = label;
    button.addEventListener('click', onClick);
    return button;
  }

  const ACTION_IMPLEMENT_ICON =
    '<svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><path d="M9.7 2.1 13.9 6.3l-1.4 1.4-1.1-1.1-6.9 6.9a1.2 1.2 0 0 1-1.7-1.7l6.9-6.9-1.1-1.1 1.1-1.7Z" fill="currentColor"/></svg>';
  const ACTION_NEW_SESSION_ICON =
    '<svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><path d="M9 2h5v5h-1.5V4.6L6.8 10.3 5.7 9.2l5.7-5.7H9V2ZM3 4.5A1.5 1.5 0 0 1 4.5 3H8v1.5H4.5v8H12V9h1.5v3.5A1.5 1.5 0 0 1 12 14H4.5A1.5 1.5 0 0 1 3 12.5v-8Z" fill="currentColor"/></svg>';
  const ACTION_OPEN_ICON =
    '<svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true"><path d="M6.5 3H2.5v10h10V9M9 2h5v5M14 2 7 9" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/></svg>';

  function actionIcon(name) {
    if (name === 'chat') {
      return '<svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><path d="M2.5 3.5h11v7h-6L4 13v-2.5H2.5v-7Z" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"/></svg>';
    }
    if (name === 'play') {
      return '<svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><path d="M5 3l8 5-8 5V3Z" fill="currentColor"/></svg>';
    }
    if (name === 'search') {
      return '<svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><circle cx="7" cy="7" r="4" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M10 10l3.5 3.5" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/></svg>';
    }
    if (name === 'prototype') {
      return '<svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><rect x="2.5" y="5.5" width="7.5" height="5.5" rx="1" fill="none" stroke="currentColor" stroke-width="1.3"/><rect x="5.5" y="2.5" width="8" height="6" rx="1" fill="none" stroke="currentColor" stroke-width="1.3"/></svg>';
    }
    if (name === 'branch') {
      return '<svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><path d="M4 2.5v11M4 6h4a2 2 0 0 1 2 2v3M10 9.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3ZM4 11.5a1.5 1.5 0 1 0 0 3 1.5 1.5 0 0 0 0-3Z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/></svg>';
    }
    if (name === 'check') {
      return '<svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true"><path d="m3 8.5 3.2 3.2L13 4.8" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>';
    }
    return ACTION_IMPLEMENT_ICON;
  }

  function rowPrimaryButton(label, iconName, onClick, title, tone) {
    const button = el(
      'button',
      `deck-row-action deck-row-primary is-${tone || 'blue'}`,
    );
    button.type = 'button';
    button.title = title || label;
    button.dataset.rowAction = 'primary';
    button.innerHTML = `${actionIcon(iconName)}<span></span>`;
    button.querySelector('span').textContent = label;
    button.addEventListener('click', (event) => {
      event.stopPropagation();
      onClick();
    });
    return button;
  }

  function rowTextButton(label, onClick, title) {
    const button = el('button', 'deck-row-action', label);
    button.type = 'button';
    button.title = title || label;
    button.addEventListener('click', (event) => {
      event.stopPropagation();
      onClick();
    });
    return button;
  }

  function rowIconButton(label, svg, onClick) {
    const button = el('button', 'deck-inline-icon deck-row-icon', '');
    button.type = 'button';
    button.title = label;
    button.setAttribute('aria-label', label);
    button.innerHTML = svg;
    button.addEventListener('click', (event) => {
      event.stopPropagation();
      onClick();
    });
    return button;
  }

  function renderMapCard(container) {
    const view = state.mapView;
    if (!view) return;
    const kind = containerTargetKind();
    if (!kind) return;
    const target = kind === 'spec' ? view.spec : view.map;
    if (!target) return;
    const card = el('section', 'deck-card deck-map-card');
    const head = el('div', 'deck-card-head');
    const titleBox = el('div');
    titleBox.append(
      el('div', 'deck-card-title', target.title || view.title || state.activeEffort),
    );
    const metaParts = [`effort ${view.effort}`];
    if (target.status) metaParts.push(target.status);
    if (view.map?.path) metaParts.push(`map ${view.map.path}`);
    if (view.spec?.path) metaParts.push(`spec ${view.spec.path}`);
    titleBox.append(el('div', 'deck-card-meta', metaParts.join(' · ')));
    head.append(titleBox);
    const tickets = Array.isArray(view.tickets) ? view.tickets : [];
    const closed = isClosedStatus(target.status);
    const actions = el('div', 'deck-actions');
    if (!closed) {
      const actionMeta = containerActionMeta(kind, containerStateOf(tickets));
      const primary = iconActionButton(
        actionMeta.label,
        actionIcon(actionMeta.icon),
        () => promptMap('continue'),
        actionMeta.tip,
      );
      primary.classList.add(`is-${actionMeta.tone}`);
      primary.dataset.containerAction = kind;
      actions.append(primary);
    }
    if (view.map?.open?.url || view.map?.open?.path || view.map?.path) {
      actions.append(
        actionButton('查看地图详情', () => openContainerDetail(view.map)),
      );
    }
    if (view.spec?.open?.url || view.spec?.open?.path || view.spec?.path) {
      actions.append(
        actionButton('查看规格正文', () => openContainerDetail(view.spec)),
      );
    }
    if (actions.childElementCount) head.append(actions);
    card.append(head);
    const labels = Array.isArray(target.labels) ? [...target.labels] : [];
    if (kind === 'map' && !labels.includes('wayfinder:map')) labels.push('wayfinder:map');
    if (labels.length) card.append(labelList(labels));
    const counts = ticketCounts(tickets);
    card.append(
      el(
        'div',
        'deck-card-stats',
        kind === 'spec'
          ? `本规格 ${counts.total} 张实施票（已完成 ${counts.closed} 张） · 可接 ${counts.takeable} · 被阻塞 ${counts.blocked}`
          : `本图 ${counts.total} 张子票（已完成 ${counts.closed} 张） · 可接 ${counts.takeable} · 被阻塞 ${counts.blocked}`,
      ),
    );
    if (typeof target.progress === 'number') {
      const wrap = el('div', 'deck-progress-wrap');
      wrap.append(
        el(
          'span',
          'deck-progress-label',
          `${kind === 'spec' ? '规格进度' : '地图进度'} ${target.progress}%`,
        ),
      );
      const progress = el('div', 'deck-progress deck-progress-wide');
      const fill = el('span', 'deck-progress-fill');
      fill.style.width = `${Math.max(0, Math.min(100, target.progress))}%`;
      progress.append(fill);
      wrap.append(progress);
      card.append(wrap);
    }
    container.append(card);
  }

  function renderToolbar(container, tickets) {
    const toolbar = el('div', 'deck-toolbar');
    const filters = el('div', 'deck-filters');
    const filterItems = [
      ['all', '全部'],
      ['open', 'Open'],
      ['closed', '已关闭'],
      ['blocked', '阻塞'],
      ['takeable', '可接'],
      ['triage', '诊断'],
    ];
    for (const [key, label] of filterItems) {
      const button = el('button', `deck-filter${state.filter === key ? ' active' : ''}`, label);
      button.type = 'button';
      button.dataset.filter = key;
      button.addEventListener('click', () => {
        state.filter = key;
        resetListLimit();
        render();
      });
      filters.append(button);
    }
    toolbar.append(filters);

    const sortRow = el('div', 'deck-filters deck-sort-filters');
    for (const [value, label] of [
      ['updated', '更新'],
      ['created', '创建'],
      ['number', '编号↓'],
      ['title', '标题'],
    ]) {
      const button = el(
        'button',
        `deck-filter deck-sort-filter${state.sort === value ? ' active' : ''}`,
        label,
      );
      button.type = 'button';
      button.dataset.sort = value;
      button.addEventListener('click', () => {
        state.sort = value;
        resetListLimit();
        render();
      });
      sortRow.append(button);
    }
    toolbar.append(sortRow);

    const labels = ticketLabels(tickets);
    if (labels.length) {
      const labelRow = el('div', 'deck-filters deck-label-filters');
      const all = el(
        'button',
        `deck-filter${state.labelFilter === '' ? ' active' : ''}`,
        '全部',
      );
      all.type = 'button';
      all.addEventListener('click', () => {
        state.labelFilter = '';
        resetListLimit();
        render();
      });
      labelRow.append(all);
      for (const label of labels) {
        const button = el(
          'button',
          `deck-filter deck-label-filter is-${labelTone(label)}${state.labelFilter === label ? ' active' : ''}`,
          label,
        );
        button.type = 'button';
        button.dataset.label = label;
        button.addEventListener('click', () => {
          state.labelFilter = state.labelFilter === label ? '' : label;
          resetListLimit();
          render();
        });
        labelRow.append(button);
      }
      toolbar.append(labelRow);
    }
    container.append(toolbar);
  }

  function blockerRow(issue, tickets) {
    const blockers = resolveBlockers(issue, tickets);
    if (blockers.length === 0) return null;
    const wrap = el('div', 'deck-blockers');
    wrap.append(el('span', 'deck-blockers-label', '被阻塞：'));
    for (const blocker of blockers) {
      const idLabel =
        blocker.number != null || blocker.slug ? issueNumberLabel(blocker) : '';
      const title = issueDisplayTitle(blocker);
      const button = el(
        'button',
        `deck-blocker${blocker.isOpen === false ? ' resolved' : ''}`,
        `${idLabel ? `${idLabel} ` : ''}${title}${blocker.isOpen === true ? '（未完成）' : blocker.isOpen === false ? '（已完成）' : '（未知）'}`,
      );
      button.type = 'button';
      button.dataset.blockerId = blocker.id;
      button.addEventListener('click', () => selectIssue(blocker.id));
      wrap.append(button);
    }
    return wrap;
  }

  function renderTicketRow(issue, tickets) {
    const row = el(
      'div',
      `deck-ticket${issue.isOpen === false ? ' done' : ''}`,
    );
    row.setAttribute('role', 'button');
    row.tabIndex = 0;
    row.dataset.issueId = issue.id;
    const top = el('div', 'deck-ticket-top');
    top.append(
      el(
        'span',
        'deck-ticket-number',
        issue.mapItem
          ? issue.containerKind === 'spec'
            ? '规格'
            : '地图'
          : issueNumberLabel(issue),
      ),
    );
    top.append(el('span', 'deck-ticket-title', issueDisplayTitle(issue)));
    if (issue.isOpen === false) top.append(doneCheck());
    top.append(
      el(
        'span',
        `deck-pill is-${issue.isOpen === false ? 'closed' : 'open'}`,
        displayStatus(issue),
      ),
    );
    row.append(top);
    const meta = el('div', 'deck-ticket-meta');
    if (issue.mapItem && issue.stats) {
      const total = Number(issue.stats.total ?? 0);
      const closed = Number(issue.stats.closed ?? 0);
      meta.append(
        el(
          'span',
          'deck-container-stats',
          `${issue.containerKind === 'spec' ? '实施票' : '子票'} ${closed}/${total}`,
        ),
      );
    }
    let parent = issue.mapItem ? null : parentTicketOf(issue, tickets);
    if (!parent && !issue.mapItem && !state.global && state.activeEffort && state.mapView) {
      const kind =
        state.activeContainer === 'spec' && state.mapView.spec
          ? 'spec'
          : state.mapView.map
            ? 'map'
            : 'spec';
      const container = kind === 'spec' ? state.mapView.spec : state.mapView.map;
      if (container) {
        parent = {
          number: state.activeEffort,
          title: container.title || state.mapView.title || state.activeEffort,
          kind,
        };
      }
    }
    if (parent) {
      const parentTag = el(
        'span',
        `deck-parent-ticket is-${parent.kind === 'spec' ? 'spec' : 'map'}`,
        `#${parent.number}`,
      );
      parentTag.title = `父票标题：${parent.title}`;
      parentTag.setAttribute('aria-label', `父票 #${parent.number}：${parent.title}`);
      meta.append(parentTag);
    }
    for (const label of issue.labels ?? []) meta.append(labelChip(label));
    const fallbackLabel = issue.mapItem ? '' : fallbackLabelFor(issue);
    if (fallbackLabel) {
      const fallback = labelChip(fallbackLabel);
      fallback.classList.add('deck-fallback-label');
      fallback.title = '按动作类别补齐的英文标签';
      meta.append(fallback);
    }
    if (issue.commentsCount) meta.append(el('span', 'deck-comment-count', `评论 ${issue.commentsCount}`));
    const blocked = !issue.mapItem && ticketGroupOf(issue, tickets) === 'blocked';
    if (blocked) {
      const badge = el('span', 'deck-blocked-badge', '被阻塞');
      const blockerIds = resolveBlockers(issue, tickets)
        .filter((blocker) => blocker.isOpen === true)
        .map((blocker) =>
          blocker.number != null || blocker.slug ? issueNumberLabel(blocker) : blocker.id,
        );
      if (blockerIds.length) badge.title = `被阻塞：${blockerIds.join('、')}`;
      meta.append(badge);
    }
    row.append(meta);
    if (!issue.mapItem && Array.isArray(issue.blockedBy) && issue.blockedBy.length && !blockerRow(issue, tickets)) {
      row.append(el('div', 'deck-blockers', `阻塞引用：${issue.blockedBy.join('、')}`));
    }
    const actions = el('div', 'deck-ticket-actions');
    if (issue.isOpen !== false) {
      if (!blocked) {
        const actionMeta = issue.mapItem
          ? containerActionMeta(issue.containerKind, containerStateOf(issue.stats))
          : issueActionMeta(issue);
        actions.append(
          rowPrimaryButton(
            actionMeta.label,
            actionMeta.icon,
            () => promptItem(issue),
            actionMeta.tip,
            actionMeta.tone,
          ),
        );
      }
      actions.append(
        rowTextButton(
          '新会话',
          () => promptItemNewSession(issue),
          '在新会话中打开并填入提示词',
        ),
      );
    }
    const canOpen =
      Boolean(issue.open?.url) ||
      (issue.isOpen !== false && Boolean(issue.open?.path || issue.path));
    if (canOpen) {
      actions.append(rowIconButton('打开原票', ACTION_OPEN_ICON, () => openOriginal(issue)));
    }
    if (actions.childElementCount) row.append(actions);
    const activate = () =>
      issue.mapItem && issue.effort
        ? selectEffort(issue.effort, issue.containerKind)
        : selectIssue(issue.id);
    row.addEventListener('click', activate);
    row.addEventListener('keydown', (event) => {
      if (event.target !== row) return;
      if (event.key === 'Enter' || event.key === ' ') {
        event.preventDefault();
        activate();
      }
    });
    return row;
  }

  function renderTickets(container, tickets) {
    if (tickets.length === 0) {
      container.append(el('div', 'deck-empty', '当前 tracker 还没有任务。'));
      return;
    }
    const groups = [
      ['takeable', '可接'],
      ['claimed', '已认领'],
      ['blocked', '被阻塞'],
      ['closed', '已完成'],
    ];
    const prepared = [];
    if (state.filter === 'all' && tickets.some((ticket) => ticket.mapItem)) {
      prepared.push({
        key: 'containers',
        label: '地图 / 规格',
        items: filterAndSortTickets(
          tickets.filter((ticket) => ticket.mapItem),
          {
            tickets,
            group: 'all',
            label: state.labelFilter,
            sort: state.sort,
          },
        ),
      });
    }
    if (state.filter === 'open' || state.filter === 'triage') {
      const label = state.filter === 'triage' ? '诊断' : 'Open';
      prepared.push({
        key: state.filter,
        label,
        items: filterAndSortTickets(tickets, {
          tickets,
          group: state.filter,
          label: state.labelFilter,
          sort: state.sort,
        }),
      });
    } else {
      for (const [key, label] of groups) {
        if (state.filter !== 'all' && state.filter !== key) continue;
        prepared.push({
          key,
          label,
          items: filterAndSortTickets(tickets, {
            tickets,
            group: key,
            label: state.labelFilter,
            sort: state.sort,
          }),
        });
      }
    }
    const allItems = prepared.flatMap((group) => group.items);
    const page = paginateList(allItems, state.listLimit);
    state.hasMore = page.hasMore || state.remoteHasMore;
    let rendered = 0;
    let offset = 0;
    for (const group of prepared) {
      const items = page.items.slice(offset, offset + group.items.length);
      offset += items.length;
      if (items.length === 0) continue;
      rendered += items.length;
      const section = el('section', `deck-ticket-group is-${group.key}`);
      section.append(el('h3', 'deck-section-title', `${group.label}（${group.items.length}）`));
      const list = el('div', 'deck-ticket-list');
      for (const issue of items) list.append(renderTicketRow(issue, tickets));
      section.append(list);
      container.append(section);
    }
    if (rendered === 0) {
      container.append(el('div', 'deck-empty', '没有符合筛选条件的任务。'));
    } else if (state.hasMore) {
      container.append(el('div', 'deck-load-more', loadMoreLabel(page)));
    } else if (page.total > LIST_PAGE_SIZE) {
      container.append(el('div', 'deck-load-more', `已显示全部 ${page.total} 条`));
    }
  }

  function renderEffortView(container) {
    const bar = el('div', 'deck-back-bar');
    bar.append(
      actionButton(state.mapsOnly ? '← 需求' : '← 全部任务', () => {
        state.global = true;
        state.activeEffort = null;
        state.activeContainer = '';
        state.mapView = null;
        state.filter = 'all';
        state.labelFilter = '';
        state.activeIssueId = null;
        state.detail = null;
        resetListLimit();
        render();
      }),
    );
    container.append(bar);
    renderMapCard(container);
    const view = state.mapView;
    if (!view) return;
    const tickets = Array.isArray(view.tickets) ? view.tickets : [];
    renderToolbar(container, tickets);
    renderTickets(container, tickets);
  }

  function renderGlobalView(container) {
    if (state.mapsOnly) {
      const bar = el('div', 'deck-back-bar');
      bar.append(
        actionButton('← 全部任务', () => {
          state.mapsOnly = false;
          state.global = true;
          resetListLimit();
          render();
        }),
      );
      container.append(bar);
      const allMaps = filterAndSortTickets(
        unifiedListItems(state.snapshot).filter((item) => item.mapItem),
        { group: 'all', sort: 'updated' },
      );
      const page = paginateList(allMaps, state.listLimit);
      state.hasMore = page.hasMore || state.remoteHasMore;
      const section = el('section', 'deck-ticket-group is-map-list');
      section.append(el('h3', 'deck-section-title', `需求（${allMaps.length}）`));
      const list = el('div', 'deck-ticket-list');
      for (const map of page.items) list.append(renderTicketRow(map, allMaps));
      section.append(list);
      container.append(section);
      if (allMaps.length === 0) {
        container.append(el('div', 'deck-empty', '当前 tracker 还没有地图。'));
      } else if (state.hasMore) {
        container.append(el('div', 'deck-load-more', loadMoreLabel(page)));
      } else if (page.total > LIST_PAGE_SIZE) {
        container.append(el('div', 'deck-load-more', `已显示全部 ${page.total} 条`));
      }
      return;
    }
    const tickets = unifiedListItems(state.snapshot);
    renderToolbar(container, tickets);
    renderTickets(container, tickets);
  }

  function renderEnvironmentView(container) {
    state.hasMore = false;
    const bar = el('div', 'deck-back-bar');
    bar.append(
      actionButton('← 返回任务列表', () => {
        state.environment = false;
        state.mapsOnly = false;
        state.global = true;
        resetListLimit();
        render();
      }),
    );
    container.append(bar);
    const head = el('section', 'deck-card deck-env-head');
    head.append(el('div', 'deck-card-title', '设置'));
    head.append(
      el(
        'div',
        'deck-card-meta',
        state.host.workspace
          ? `当前工作区：${state.host.workspace}`
          : '未收到当前会话工作区',
      ),
    );
    container.append(head);

    const backendCard = el('section', 'deck-card deck-env-card');
    backendCard.append(el('div', 'deck-env-label', '后端'));
    const override = currentBackend();
    const backendLine = el(
      'div',
      'deck-env-value',
      override
        ? `已选择：${override}`
        : `跟随插件配置（${state.snapshot?.backend || 'local-markdown'}）`,
    );
    backendLine.id = 'env_backend_line';
    backendCard.append(backendLine);
    const remoteBackend = !isLocalBackend(state.snapshot?.backend);
    backendCard.append(
      el(
        'div',
        'deck-card-meta',
        remoteBackend
          ? `远端仓库：${state.snapshot?.trackerRoot || ''}；选择按当前工作区保存。`
          : '切换本地 Markdown 或托管 Issues 后端；选择按当前工作区保存。',
      ),
    );
    const backendButton = actionButton('切换后端', openBackendPicker);
    backendButton.id = 'env_backend_button';
    backendButton.classList.add('deck-primary');
    backendButton.disabled = state.loading || !state.host.workspace;
    backendCard.append(backendButton);
    container.append(backendCard);
    if (remoteBackend) return;

    const locationCard = el('section', 'deck-card deck-env-card');
    locationCard.append(el('div', 'deck-env-label', 'Tracker 位置'));
    const locationLine = el(
      'div',
      'deck-env-value',
      locationLabel()
        ? `当前位置：${locationLabel()}`
        : '等待 Agent 工作区',
    );
    locationLine.id = 'env_location_line';
    locationCard.append(locationLine);
    locationCard.append(
      el('div', 'deck-card-meta', '关联已有 tracker 目录，或清除关联后跟随当前会话工作区。'),
    );
    const locationButton = actionButton('更改 Tracker 位置', openLocationPicker);
    locationButton.id = 'env_location_button';
    locationButton.classList.add('deck-primary');
    locationButton.disabled = state.loading || !state.host.workspace;
    locationCard.append(locationButton);
    container.append(locationCard);
  }

  function renderIssuePage(container) {
    state.hasMore = false;
    const detail = state.detail;
    if (!detail) {
      container.append(
        el('div', 'deck-empty', state.loading ? '正在读取任务详情…' : '任务详情不可用。'),
      );
      return;
    }
    const backBar = el('div', 'deck-back-bar');
    backBar.append(actionButton('返回', backToList));
    container.append(backBar);
    const card = el('section', 'deck-card deck-detail-card');
    const head = el('div', 'deck-card-head');
    const titleBox = el('div');
    const titleLine = el('div', 'deck-card-title');
    titleLine.append(
      el('span', 'deck-detail-number', issueNumberLabel(detail, '') ? `${issueNumberLabel(detail)} ` : ''),
      document.createTextNode(issueDisplayTitle(detail)),
    );
    titleBox.append(titleLine);
    titleBox.append(
      el(
        'div',
        'deck-card-meta',
        [detail.path, detail.effort, detail.type].filter(Boolean).join(' · '),
      ),
    );
    head.append(titleBox);
    const actions = el('div', 'deck-actions');
    const containerDetail = detail.type === 'map' || detail.type === 'spec';
    if (detail.isOpen !== false && !containerDetail) {
      const actionMeta = issueActionMeta(detail);
      const mainAction = iconActionButton(
        actionMeta.label,
        actionIcon(actionMeta.icon),
        () => promptIssue('start'),
        actionMeta.tip,
      );
      mainAction.classList.add(`is-${actionMeta.tone}`);
      mainAction.dataset.actionKind = actionMeta.kind;
      actions.append(mainAction);
      actions.append(
        iconActionButton(
          '新会话',
          ACTION_NEW_SESSION_ICON,
          () => promptIssueNewSession(),
          '在新会话中打开并填入提示词',
        ),
      );
    }
    if (detail.open?.url || detail.open?.path || detail.path) {
      if (detail.open?.url) {
        actions.append(
          actionIconButton(
            '打开原票',
            ACTION_OPEN_ICON,
            () => openOriginal(detail),
            '在浏览器打开远端 issue',
          ),
        );
      } else {
        actions.append(
          actionButton('打开原票', () => openOriginal(detail), '打开原票文件'),
        );
      }
    }
    if (actions.childElementCount) head.append(actions);
    card.append(head);

    const metaRow = el('div', 'deck-detail-meta');
    metaRow.append(
      el(
        'span',
        `deck-pill is-${detail.isOpen === false ? 'closed' : 'open'}`,
        displayStatus(detail),
      ),
    );
    if (detail.isOpen === false) metaRow.append(doneCheck());
    if (Array.isArray(detail.labels)) {
      for (const label of detail.labels) metaRow.append(labelChip(label));
    }
    const fallbackLabel = fallbackLabelFor(detail);
    if (fallbackLabel) {
      const fallback = labelChip(fallbackLabel);
      fallback.classList.add('deck-fallback-label');
      fallback.title = '按动作类别补齐的英文标签';
      metaRow.append(fallback);
    }
    if (!canEdit(state.snapshot)) {
      metaRow.append(el('span', 'deck-pill is-readonly', '只读'));
    }
    card.append(metaRow);

    const blockers = blockerRow(detail, ticketsForEffort(detail.effort));
    if (blockers) {
      card.append(blockers);
    } else if (Array.isArray(detail.blockedBy) && detail.blockedBy.length) {
      card.append(
        el('div', 'deck-blockers', `被阻塞：${detail.blockedBy.join('、')}`),
      );
    }
    card.append(el('div', 'deck-section-title', '描述'));
    if (detail.body) {
      card.append(markdownNode(detail.body));
    } else {
      card.append(el('div', 'deck-empty', '无描述'));
    }

    const comments = Array.isArray(detail.comments) ? detail.comments : [];
    const commentBox = el('div', 'deck-comments');
    commentBox.append(el('div', 'deck-section-title', `评论（${comments.length}）`));
    if (comments.length === 0) commentBox.append(el('div', 'deck-empty', '无评论'));
    for (const comment of comments) {
      const item = el('div', 'deck-comment');
      item.append(el('div', 'deck-comment-author', comment.author || '说明'));
      item.append(markdownNode(comment.body || '', 'deck-comment-body'));
      commentBox.append(item);
    }
    if (canComment(state.snapshot)) {
      const form = el('div', 'deck-comment-form');
      const textarea = document.createElement('textarea');
      textarea.className = 'deck-textarea';
      textarea.rows = 3;
      textarea.placeholder = '写下评论，支持 Markdown（Ctrl+Enter 发送）';
      textarea.value = state.commentDraft;
      const send = actionButton(
        '发送',
        () => submitComment(),
        '发送评论',
      );
      send.classList.add('deck-primary');
      send.disabled = !state.commentDraft.trim();
      textarea.addEventListener('input', () => {
        state.commentDraft = textarea.value;
        send.disabled = !state.commentDraft.trim();
      });
      textarea.addEventListener('keydown', (event) => {
        if ((event.ctrlKey || event.metaKey) && event.key === 'Enter') {
          event.preventDefault();
          submitComment();
        }
      });
      form.append(textarea, send);
      commentBox.append(form);
    }
    card.append(commentBox);
    container.append(card);
  }

  function renderLocationPicker() {
    if (!state.picker.open) return;
    const backdrop = el('div', 'deck-picker-backdrop');
    backdrop.id = 'deck_location_picker';
    backdrop.setAttribute('role', 'dialog');
    backdrop.setAttribute('aria-modal', 'true');
    backdrop.addEventListener('click', (event) => {
      if (event.target === backdrop) closeLocationPicker();
    });
    const dialog = el('div', 'deck-picker');
    const head = el('div', 'deck-picker-head');
    head.append(el('div', 'deck-picker-title', '选择 Tracker 位置'));
    const close = el('button', 'deck-icon-button', '×');
    close.type = 'button';
    close.title = '关闭';
    close.setAttribute('aria-label', '关闭');
    close.addEventListener('click', closeLocationPicker);
    head.append(close);
    dialog.append(head);
    dialog.append(
      el(
        'div',
        'deck-picker-hint',
        state.host.workspace
          ? `当前会话工作区：${state.host.workspace}`
          : '未收到当前会话工作区',
      ),
    );
    const toolbar = el('div', 'deck-picker-toolbar');
    const up = el('button', 'deck-button', '上一级');
    up.type = 'button';
    up.disabled = !state.picker.parent || state.picker.loading;
    up.addEventListener('click', () => {
      if (state.picker.parent) loadPickerDirectory(state.picker.parent);
    });
    toolbar.append(up);
    const pathInput = document.createElement('input');
    pathInput.type = 'text';
    pathInput.className = 'deck-input deck-picker-path';
    pathInput.placeholder = '输入绝对路径';
    pathInput.value = state.picker.input;
    pathInput.setAttribute('aria-label', '目录路径');
    pathInput.addEventListener('input', () => {
      state.picker.input = pathInput.value;
    });
    pathInput.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') {
        event.preventDefault();
        goToPickerInput();
      }
    });
    toolbar.append(pathInput);
    const go = el('button', 'deck-button', '转到');
    go.type = 'button';
    go.disabled = state.picker.loading;
    go.addEventListener('click', goToPickerInput);
    toolbar.append(go);
    const currentWorkspace = el('button', 'deck-button', '当前工作区');
    currentWorkspace.type = 'button';
    currentWorkspace.disabled = !state.host.workspace || state.picker.loading;
    currentWorkspace.addEventListener('click', () => loadPickerDirectory(state.host.workspace));
    toolbar.append(currentWorkspace);
    dialog.append(toolbar);

    const list = el('div', 'deck-picker-list');
    if (state.picker.loading) {
      list.append(el('div', 'deck-empty', '正在读取目录…'));
    } else if (state.picker.entries.length === 0) {
      list.append(el('div', 'deck-empty', '此目录下没有子目录。'));
    } else {
      for (const entry of state.picker.entries) {
        const item = el('button', 'deck-picker-entry');
        item.type = 'button';
        item.title = entry.path;
        item.append(el('span', 'deck-picker-folder', '📁'));
        item.append(el('span', null, entry.name));
        item.addEventListener('click', () => loadPickerDirectory(entry.path));
        list.append(item);
      }
    }
    if (state.picker.truncated) {
      list.append(el('div', 'deck-warning', '子目录过多，只显示前 500 项。'));
    }
    dialog.append(list);
    if (state.picker.error) {
      dialog.append(el('div', 'deck-error-text', state.picker.error));
    }
    const foot = el('div', 'deck-picker-foot');
    const currentPath = el(
      'div',
      'deck-picker-current',
      state.picker.path ? `当前目录：${state.picker.path}` : '请选择一个盘符或目录',
    );
    foot.append(currentPath);
    const footActions = el('div', 'deck-actions');
    const cancel = el('button', 'deck-button', '取消');
    cancel.type = 'button';
    cancel.addEventListener('click', closeLocationPicker);
    footActions.append(cancel);
    const reset = el('button', 'deck-button', '使用当前工作区');
    reset.type = 'button';
    reset.disabled = !state.host.workspace || state.loading;
    reset.addEventListener('click', useWorkspaceLocation);
    footActions.append(reset);
    const choose = el('button', 'deck-button deck-primary', '选择此目录');
    choose.type = 'button';
    choose.disabled = !state.picker.path || state.picker.loading;
    choose.addEventListener('click', () => associateLocation(state.picker.path));
    footActions.append(choose);
    foot.append(footActions);
    dialog.append(foot);
    backdrop.append(dialog);
    document.body.append(backdrop);
  }

  function renderBackendPicker() {
    if (!state.backendPicker.open) return;
    const backdrop = el('div', 'deck-picker-backdrop');
    backdrop.id = 'deck_backend_picker';
    backdrop.setAttribute('role', 'dialog');
    backdrop.setAttribute('aria-modal', 'true');
    backdrop.addEventListener('click', (event) => {
      if (event.target === backdrop) closeBackendPicker();
    });
    const dialog = el('div', 'deck-picker deck-picker-narrow');
    const head = el('div', 'deck-picker-head');
    head.append(el('div', 'deck-picker-title', '切换 Deck 后端'));
    const close = el('button', 'deck-icon-button', '×');
    close.type = 'button';
    close.title = '关闭';
    close.setAttribute('aria-label', '关闭');
    close.addEventListener('click', closeBackendPicker);
    head.append(close);
    dialog.append(head);
    dialog.append(
      el(
        'div',
        'deck-picker-hint',
        state.snapshot?.backend
          ? `当前后端：${state.snapshot.backend}${currentBackend() ? '（面板选择）' : '（插件配置）'}`
          : '正在读取后端…',
      ),
    );
    const list = el('div', 'deck-backend-list');
    if (state.backendPicker.loading) {
      list.append(el('div', 'deck-empty', '正在读取后端列表…'));
    } else if (state.backendPicker.error) {
      list.append(el('div', 'deck-error-text', state.backendPicker.error));
    } else {
      const override = currentBackend();
      const follow = el(
        'button',
        `deck-backend-option${override ? '' : ' active'}`,
      );
      follow.type = 'button';
      follow.append(el('span', 'deck-backend-name', '跟随插件配置'));
      follow.append(el('span', 'deck-backend-id', state.snapshot?.backend || 'local-markdown'));
      follow.addEventListener('click', () => chooseBackend(''));
      list.append(follow);
      for (const option of state.backendPicker.options) {
        const button = el('button', `deck-backend-option${override === option.id ? ' active' : ''}`);
        button.type = 'button';
        button.append(el('span', 'deck-backend-name', option.label || option.id));
        button.append(el('span', 'deck-backend-id', option.id));
        button.addEventListener('click', () => chooseBackend(option.id));
        list.append(button);
      }
    }
    dialog.append(list);
    const foot = el('div', 'deck-picker-foot');
    const footActions = el('div', 'deck-actions');
    const cancel = el('button', 'deck-button', '取消');
    cancel.type = 'button';
    cancel.addEventListener('click', closeBackendPicker);
    footActions.append(cancel);
    foot.append(footActions);
    dialog.append(foot);
    backdrop.append(dialog);
    document.body.append(backdrop);
  }

  function render() {
    renderHeader();
    renderNotice();
    const errorBox = byId('error_box');
    if (errorBox) {
      errorBox.hidden = !state.error;
      errorBox.replaceChildren();
      if (state.error) {
        errorBox.append(el('span', null, state.error));
        errorBox.append(actionButton('重试', () => loadSnapshot()));
      }
    }
    const main = byId('main_area');
    if (!main) return;
    clear(main);
    if (!state.snapshot) {
      if (state.environment) {
        renderEnvironmentView(main);
        renderOverlays();
        return;
      }
      if (state.loading) main.append(el('div', 'deck-empty', '正在读取本地 tracker…'));
      else if (!state.error) main.append(el('div', 'deck-empty', '等待 Agent 面板上下文…'));
      renderOverlays();
      return;
    }
    const warnings = (Array.isArray(state.snapshot.warnings) ? state.snapshot.warnings : []).filter(
      (warning) => !String(warning).startsWith('未找到本地 Markdown tracker 目录：'),
    );
    if (warnings.length) {
      const warning = el('div', 'deck-warning');
      warning.textContent = warnings.join(' · ');
      main.append(warning);
    }
    if (state.environment) {
      renderEnvironmentView(main);
      renderOverlays();
      return;
    }
    if (!Array.isArray(state.snapshot.efforts) || state.snapshot.efforts.length === 0) {
      if (!isLocalBackend(state.snapshot.backend)) {
        const empty = el('section', 'deck-card deck-init');
        empty.append(el('div', 'deck-card-title', '远端仓库还没有可显示的 issue'));
        empty.append(
          el(
            'div',
            'deck-empty',
            `当前后端 ${state.snapshot.backend} 读取 ${state.snapshot.trackerRoot || '远端仓库'} 没有拿到地图/规格或任务票。检查仓库路径、访问令牌与 issue 状态后，点刷新或切回本地后端。`,
          ),
        );
        main.append(empty);
        renderOverlays();
        return;
      }
      const hasOverride = Boolean(state.locations[state.host.workspace || '']);
      const init = el('section', 'deck-card deck-init');
      init.append(
        el(
          'div',
          'deck-card-title',
          hasOverride ? '关联的位置还没有需求' : '当前工作空间还没有需求',
        ),
      );
      init.append(
        el(
          'div',
          'deck-empty',
          hasOverride
            ? '可以改选其它位置，或在这里创建第一个需求。'
            : '创建需求后，需求地图或规格会出现在这里。',
        ),
      );
      const row = el('div', 'deck-init-row');
      const createButton = actionButton('创建需求', () => {
        state.chooserFiles = [];
        state.chooserOpen = true;
        state.chooserCurrentSession = true;
        render();
      });
      createButton.id = 'empty_create_requirement_button';
      createButton.classList.add('deck-primary');
      createButton.disabled = state.loading;
      row.append(createButton);
      init.append(row);
      main.append(init);
      renderOverlays();
      return;
    }
    if (state.activeIssueId) renderIssuePage(main);
    else if (state.global) renderGlobalView(main);
    else renderEffortView(main);
    renderOverlays();
  }

  const MAX_CHOOSER_ATTACHMENTS = 8;
  const MAX_CHOOSER_ATTACHMENT_BYTES = 20 * 1024 * 1024;

  function addChooserFiles(fileList) {
    const incoming = Array.from(fileList ?? []).filter(Boolean);
    if (incoming.length === 0) return false;
    const valid = incoming.filter((file) => file.size <= MAX_CHOOSER_ATTACHMENT_BYTES);
    if (valid.length < incoming.length) showNotice('附件过大：单个文件最大 20MB');
    if (valid.length === 0) return false;
    const room = MAX_CHOOSER_ATTACHMENTS - state.chooserFiles.length;
    if (room <= 0) {
      showNotice(`最多添加 ${MAX_CHOOSER_ATTACHMENTS} 个附件`);
      return false;
    }
    const accepted = valid.slice(0, room);
    if (valid.length > accepted.length) {
      showNotice(`最多添加 ${MAX_CHOOSER_ATTACHMENTS} 个附件`);
    }
    state.chooserFiles = [...state.chooserFiles, ...accepted];
    return accepted.length > 0;
  }

  function renderChooser() {
    if (!state.chooserOpen) return;
    const backdrop = el('div', 'deck-chooser-backdrop');
    backdrop.addEventListener('click', (event) => {
      if (event.target === backdrop) {
        resetChooser();
        render();
      }
    });
    const chooser = el('div', 'deck-chooser');
    chooser.setAttribute('role', 'dialog');
    chooser.setAttribute('aria-label', '新建需求');
    const head = el('div', 'deck-chooser-head');
    head.append(el('div', 'deck-chooser-title', '这条需求，你现在能说清要做什么吗？'));
    const close = el('button', 'deck-chooser-close', '×');
    close.type = 'button';
    close.title = '关闭';
    close.setAttribute('aria-label', '关闭');
    close.addEventListener('click', () => {
      resetChooser();
      render();
    });
    head.append(close);
    chooser.append(head);
    const attachRow = el('div', 'deck-chooser-attachments');
    const fileInput = document.createElement('input');
    fileInput.id = 'deck-chooser-files';
    fileInput.type = 'file';
    fileInput.multiple = true;
    fileInput.hidden = true;
    fileInput.addEventListener('change', () => {
      const files = Array.from(fileInput.files ?? []);
      fileInput.value = '';
      if (addChooserFiles(files)) render();
    });
    const attachButton = el('button', 'deck-chooser-attach', '添加图片/附件');
    attachButton.type = 'button';
    attachButton.addEventListener('click', () => fileInput.click());
    attachRow.append(
      fileInput,
      attachButton,
      el('span', 'deck-chooser-hint', '支持粘贴截图，最多 8 个，单个 ≤20MB'),
    );
    if (state.chooserFiles.length > 0) {
      const fileList = el('ul', 'deck-chooser-file-list');
      state.chooserFiles.forEach((file, index) => {
        const item = el('li', 'deck-chooser-file');
        const name = el(
          'span',
          'deck-chooser-file-name',
          file.name || `screenshot-${index + 1}.png`,
        );
        name.title = name.textContent;
        const remove = el('button', 'deck-chooser-file-remove', '×');
        remove.type = 'button';
        remove.title = '移除附件';
        remove.setAttribute('aria-label', `移除附件 ${name.textContent}`);
        remove.addEventListener('click', () => {
          state.chooserFiles = state.chooserFiles.filter(
            (_, fileIndex) => fileIndex !== index,
          );
          render();
        });
        item.append(name, remove);
        fileList.append(item);
      });
      attachRow.append(fileList);
    }
    chooser.append(attachRow);
    chooser.tabIndex = -1;
    chooser.addEventListener('paste', (event) => {
      const files = Array.from(event.clipboardData?.files ?? []);
      if (files.length === 0) return;
      event.preventDefault();
      if (addChooserFiles(files)) render();
    });
    const cards = [
      {
        kind: 'explore',
        eyebrow: '探索地图',
        state: '目标大而模糊',
        body: '想清楚了要做什么，没想清楚细节，也没想清楚做到什么程度。',
      },
      {
        kind: 'spec',
        eyebrow: '实施地图',
        state: '目标明确清晰',
        body: '要做什么、细节和做到什么程度都想清楚了，还没写成规格。',
      },
    ];
    for (const card of cards) {
      const button = el(
        'button',
        `deck-chooser-card${card.kind === 'spec' ? ' is-spec' : ''}`,
      );
      button.type = 'button';
      button.dataset.entryCard = card.kind;
      const cardHead = el('div', 'deck-chooser-card-head');
      cardHead.append(el('span', 'deck-chooser-card-eyebrow', card.eyebrow));
      cardHead.append(el('span', 'deck-chooser-card-state', card.state));
      button.append(cardHead);
      button.append(el('div', 'deck-chooser-card-body', card.body));
      button.addEventListener('click', () =>
        promptNewRequirement(card.kind, state.chooserCurrentSession),
      );
      chooser.append(button);
    }
    backdrop.append(chooser);
    document.body.append(backdrop);
    chooser.focus({ preventScroll: true });
  }

  function renderOverlays() {
    document.querySelectorAll('.deck-picker-backdrop').forEach((node) => node.remove());
    document.querySelectorAll('.deck-chooser-backdrop').forEach((node) => node.remove());
    renderLocationPicker();
    renderBackendPicker();
    renderChooser();
  }

  function bind() {
    byId('refresh_button')?.addEventListener('click', () => {
      void refreshCurrentView();
    });
    const pinButton = byId('pin_button');
    pinButton?.addEventListener('click', () => {
      applyPinned(!state.pinned);
      sendToHost({ type: 'pin', pinned: state.pinned });
    });
    byId('close_button')?.addEventListener('click', () => sendToHost({ type: 'close' }));
    byId('new_requirement_button')?.addEventListener('click', () => {
      if (state.chooserOpen) {
        resetChooser();
      } else {
        state.chooserFiles = [];
        state.chooserOpen = true;
        state.chooserCurrentSession = false;
      }
      render();
    });
    byId('new_bug_button')?.addEventListener('click', () => {
      resetChooser();
      promptNewBug();
    });
    globalThis.addEventListener('message', (event) => applyHostMessage(event.data));
    const mainArea = byId('main_area');
    mainArea?.addEventListener('scroll', () => {
      if (!state.hasMore || state.loadingMore) return;
      if (mainArea.scrollTop + mainArea.clientHeight < mainArea.scrollHeight - 80) return;
      if (state.remoteHasMore) {
        void loadMoreRemotePage();
        return;
      }
      state.loadingMore = true;
      const top = mainArea.scrollTop;
      state.listLimit += LIST_PAGE_SIZE;
      render();
      const nextMain = byId('main_area');
      if (nextMain) nextMain.scrollTop = top;
      state.loadingMore = false;
    });
    document.addEventListener('click', (event) => {
      const button =
        event.target && typeof event.target.closest === 'function'
          ? event.target.closest('.md-copy')
          : null;
      if (!button) return;
      const code = button.closest('.md-code-block')?.querySelector('code')?.textContent ?? '';
      if (globalThis.navigator?.clipboard?.writeText) {
        globalThis.navigator.clipboard
          .writeText(code)
          .then(() => showNotice('已复制代码'))
          .catch(() => {});
      }
    });
    globalThis.addEventListener('keydown', (event) => {
      if (event.key !== 'Escape') return;
      if (state.chooserOpen) {
        resetChooser();
        render();
      } else if (state.picker.open) closeLocationPicker();
      else if (state.backendPicker.open) closeBackendPicker();
    });
    const refreshOnFocus = () => {
      const now = Date.now();
      if (now - lastFocusRefreshAt < FOCUS_REFRESH_MIN_MS) return;
      lastFocusRefreshAt = now;
      scheduleRefresh();
    };
    globalThis.addEventListener('focus', refreshOnFocus);
    document.addEventListener('visibilitychange', () => {
      if (document.visibilityState === 'visible') refreshOnFocus();
    });
  }

  return {
    start() {
      bind();
      render();
    },
  };
}

panel.start();
