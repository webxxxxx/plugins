// Deck 任务板面板入口：独立运行在 Agent 的 panel iframe 中，只通过自身 RPC 调
// deck 能力、通过 postMessage 消息桥与 Agent 交互；不访问 Agent DOM 或宿主内部状态。

import { pluginUI } from './plugin-ui.mjs';
import {
  canEdit,
  groupIssues,
  isAbsoluteLocalPath,
  issueBlockedByOpen,
  issuePrompt,
  joinLocalPath,
  locationArgs,
  mapPrompt,
  nextStatus,
  normalizeLocalPath,
  normalizeTheme,
  readTrackerLocations,
  resolveBlockers,
  splitTrackerPath,
  statusLabel,
  summaryLine,
  writeTrackerLocations,
} from './deck-panel-model.js';

const ui = pluginUI();
const panel = createPanel();

function createPanel() {
  const state = {
    snapshot: null,
    mapView: null,
    detail: null,
    activeEffort: null,
    activeIssueId: null,
    loading: false,
    error: '',
    notice: '',
    initEffort: 'default',
    locations: {},
    locationOpen: false,
    locationDraft: '',
    locationError: '',
    hosted: false,
    host: {
      workspace: '',
      sessionId: null,
      theme: 'light',
      locale: 'zh-CN',
    },
  };
  let noticeTimer = null;

  function panelStorage() {
    try {
      return globalThis.localStorage ?? null;
    } catch {
      return null;
    }
  }
  state.locations = readTrackerLocations(panelStorage());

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

  function sendToHost(message) {
    const payload = { source: 'agent-panel', version: 1, ...message };
    try {
      (globalThis.parent ?? globalThis).postMessage(payload, '*');
    } catch (error) {
      console.warn('向 Agent 发送面板消息失败', error);
    }
  }

  function applyTheme(theme) {
    state.host.theme = normalizeTheme(theme);
    document.documentElement.setAttribute('data-theme', state.host.theme);
  }

  function showNotice(text) {
    state.notice = text;
    if (noticeTimer) clearTimeout(noticeTimer);
    renderNotice();
    noticeTimer = setTimeout(() => {
      state.notice = '';
      noticeTimer = null;
      renderNotice();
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
      applyTheme(data.theme);
      state.locationDraft = '';
      state.locationError = '';
      sendToHost({ type: 'ready' });
      loadSnapshot({ resetSelection: true });
      return;
    }
    if (data.type === 'theme') {
      applyTheme(data.theme);
      return;
    }
    if (data.type === 'context') {
      const nextWorkspace = typeof data.workspace === 'string' ? data.workspace : '';
      const changed = nextWorkspace !== state.host.workspace;
      state.host.workspace = nextWorkspace;
      state.host.sessionId = data.sessionId ?? null;
      if (changed) {
        state.locationOpen = false;
        state.locationDraft = '';
        state.locationError = '';
        loadSnapshot({ resetSelection: true });
      } else renderHeader();
    }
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

  function rememberLocation(location) {
    const key = state.host.workspace || '';
    state.locations = { ...state.locations, [key]: location };
    writeTrackerLocations(panelStorage(), state.locations);
  }

  function forgetLocation() {
    const key = state.host.workspace || '';
    const next = { ...state.locations };
    delete next[key];
    state.locations = next;
    writeTrackerLocations(panelStorage(), state.locations);
  }

  async function rpcAt(location, name, args = {}) {
    if (!location?.workspace) {
      throw new Error('缺少当前会话工作区，无法定位 tracker（面板不会回退到 Deck 插件配置）');
    }
    const raw = await ui.invoke(name, { ...locationArgs(location), ...args });
    return JSON.parse(raw);
  }

  async function probeLocation(location) {
    try {
      const snapshot = await rpcAt(location, 'snapshot', {});
      return snapshot && typeof snapshot === 'object' ? snapshot : null;
    } catch {
      return null;
    }
  }

  async function rpc(name, args = {}) {
    return rpcAt(currentLocation(), name, args);
  }

  async function associateLocation(rawValue) {
    const raw = normalizeLocalPath(rawValue);
    state.locationError = '';
    if (!raw) {
      state.locationError = '请输入 tracker 或项目目录的绝对路径。';
      render();
      return;
    }
    if (!isAbsoluteLocalPath(raw)) {
      state.locationError = '请输入绝对路径，例如 D:\\project 或 D:\\project\\.scratch。';
      render();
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
      state.locationError =
        '该位置不存在或不可访问；请输入已存在的项目目录或 tracker 根目录的绝对路径。';
      state.locationOpen = true;
      render();
      return;
    }
    rememberLocation(found);
    state.locationOpen = false;
    state.locationDraft = found.label;
    state.locationError = '';
    await loadSnapshot({ resetSelection: true });
  }

  function useWorkspaceLocation() {
    forgetLocation();
    state.locationOpen = false;
    state.locationError = '';
    state.locationDraft = '';
    loadSnapshot({ resetSelection: true });
  }

  async function loadSnapshot({ resetSelection = false } = {}) {
    state.loading = true;
    state.error = '';
    render();
    try {
      const snapshot = await rpc('snapshot', {});
      state.snapshot = snapshot;
      if (resetSelection) {
        state.activeEffort = null;
        state.activeIssueId = null;
        state.mapView = null;
        state.detail = null;
      }
      const efforts = Array.isArray(snapshot.efforts) ? snapshot.efforts : [];
      if (!state.activeEffort || !efforts.some((effort) => effort.slug === state.activeEffort)) {
        state.activeEffort = efforts[0]?.slug ?? null;
        state.activeIssueId = null;
        state.mapView = null;
        state.detail = null;
      }
      if (state.activeEffort) {
        await loadEffort(state.activeEffort, { keepIssue: !resetSelection });
      }
    } catch (error) {
      state.error = `读取 Deck 数据失败：${error.message ?? error}`;
    } finally {
      state.loading = false;
      render();
    }
  }

  async function loadEffort(slug, { keepIssue = true } = {}) {
    state.activeEffort = slug;
    try {
      const view = await rpc('map_tickets', { effort: slug });
      state.mapView = view;
      const tickets = Array.isArray(view.tickets) ? view.tickets : [];
      const existing = keepIssue && tickets.some((ticket) => ticket.id === state.activeIssueId);
      if (!existing) {
        const preferred = tickets.find((ticket) => ticket.isOpen !== false) ?? tickets[0];
        state.activeIssueId = preferred?.id ?? null;
        state.detail = null;
      }
      if (state.activeIssueId) {
        await loadDetail(state.activeIssueId);
      }
    } catch (error) {
      state.error = `读取地图失败：${error.message ?? error}`;
    }
  }

  async function loadDetail(id) {
    state.activeIssueId = id;
    try {
      state.detail = await rpc('issue_detail', { id });
      state.error = '';
    } catch (error) {
      state.detail = null;
      state.error = `读取任务详情失败：${error.message ?? error}`;
    }
  }

  async function initializeTracker(name) {
    if (!state.snapshot?.writable) {
      state.error = '当前后端为只读，不能初始化本地 tracker';
      render();
      return;
    }
    const effort = String(name ?? '').trim() || 'default';
    state.loading = true;
    state.error = '';
    render();
    try {
      const result = await rpc('init_tracker', { effort });
      sendToHost({
        type: 'notify',
        message: `已初始化本地 tracker：${result.path}`,
        level: 'success',
      });
      await loadSnapshot({ resetSelection: true });
    } catch (error) {
      state.error = `初始化本地 tracker 失败：${error.message ?? error}`;
    } finally {
      state.loading = false;
      render();
    }
  }

  async function selectEffort(slug) {
    state.loading = true;
    state.error = '';
    render();
    try {
      await loadEffort(slug, { keepIssue: false });
    } finally {
      state.loading = false;
      render();
    }
  }

  async function selectIssue(id) {
    state.loading = true;
    render();
    try {
      await loadDetail(id);
    } finally {
      state.loading = false;
      render();
    }
  }

  async function toggleStatus() {
    if (!state.detail || !canEdit(state.snapshot)) return;
    const target = nextStatus(state.detail);
    try {
      const updated = await rpc('issue_update', {
        id: state.detail.id,
        status: target,
      });
      state.detail = updated;
      sendToHost({
        type: 'notify',
        message: `已更新任务状态：${updated.title}（${statusLabel(updated)}）`,
        level: 'success',
      });
      await loadSnapshot();
    } catch (error) {
      state.error = `更新任务状态失败：${error.message ?? error}`;
      sendToHost({
        type: 'notify',
        message: `更新任务状态失败：${error.message ?? error}`,
        level: 'error',
      });
      render();
    }
  }

  function promptIssue(mode) {
    if (!state.detail) return;
    sendToHost({
      type: 'insertPrompt',
      text: issuePrompt(state.detail, mode, state.snapshot?.workspace ?? ''),
      send: false,
    });
    showNotice('已把提示词填入 Agent 输入框');
  }

  function promptMap(mode) {
    if (!state.activeEffort || !state.mapView) return;
    sendToHost({
      type: 'insertPrompt',
      text: mapPrompt(
        state.activeEffort,
        state.mapView,
        mode,
        state.snapshot?.workspace ?? '',
      ),
      send: false,
    });
    showNotice('已把地图提示词填入 Agent 输入框');
  }

  function absoluteOpenPath(path) {
    const base =
      state.snapshot?.workspace || currentLocation().workspace || state.host.workspace || '';
    return joinLocalPath(base, path);
  }

  function openFile(path) {
    if (!path) return;
    sendToHost({ type: 'openFile', path: absoluteOpenPath(path) });
  }

  function revealFile(path) {
    if (!path) return;
    sendToHost({ type: 'revealPath', path: absoluteOpenPath(path) });
  }

  function renderHeader() {
    const status = byId('status_line');
    if (status) {
      if (!state.snapshot) status.textContent = state.hosted ? '正在读取本地 tracker…' : '等待 Agent 面板上下文…';
      else status.textContent = summaryLine(state.snapshot);
    }
    const workspace = byId('workspace_line');
    if (workspace) {
      const label = locationLabel();
      workspace.textContent = label ? `Tracker 位置：${label}` : 'Tracker 位置：等待 Agent 工作区';
    }
    const refresh = byId('refresh_button');
    if (refresh) refresh.disabled = state.loading;
    const location = byId('location_button');
    if (location) location.disabled = state.loading;
  }

  function renderNotice() {
    const node = byId('notice_line');
    if (!node) return;
    node.textContent = state.notice || '';
    node.hidden = !state.notice;
  }

  function renderSidebar() {
    const list = byId('effort_list');
    if (!list) return;
    clear(list);
    if (!state.snapshot) return;
    const efforts = Array.isArray(state.snapshot.efforts) ? state.snapshot.efforts : [];
    if (efforts.length === 0) return;
    for (const effort of efforts) {
      const button = el('button', `deck-effort${effort.slug === state.activeEffort ? ' active' : ''}`);
      button.type = 'button';
      button.dataset.effort = effort.slug;
      button.title = effort.path;
      const head = el('div', 'deck-effort-head');
      head.append(el('span', 'deck-effort-title', effort.title || effort.slug));
      const issues = Array.isArray(effort.issues) ? effort.issues : [];
      const openCount = issues.filter((issue) => issue.isOpen !== false).length;
      head.append(el('span', 'deck-effort-count', `${openCount}/${issues.length}`));
      const meta = el('div', 'deck-effort-meta', `${effort.slug} · ${effort.map ? 'map' : '无 map'}${effort.spec ? ' · spec' : ''}`);
      button.append(head, meta);
      const progress = effort.map?.progress ?? null;
      if (typeof progress === 'number') {
        const bar = el('div', 'deck-progress');
        const fill = el('span', 'deck-progress-fill');
        fill.style.width = `${Math.max(0, Math.min(100, progress))}%`;
        bar.append(fill);
        button.append(bar);
      }
      button.addEventListener('click', () => selectEffort(effort.slug));
      list.append(button);
    }
  }

  function labelList(labels) {
    const wrap = el('div', 'deck-labels');
    for (const label of labels ?? []) {
      wrap.append(el('span', 'deck-label', label));
    }
    return wrap;
  }

  function actionButton(label, onClick, title = '') {
    const button = el('button', 'deck-button', label);
    button.type = 'button';
    if (title) button.title = title;
    button.addEventListener('click', onClick);
    return button;
  }

  function renderMapSummary(container) {
    const view = state.mapView;
    if (!view) return;
    const card = el('section', 'deck-card deck-map-card');
    const head = el('div', 'deck-card-head');
    const titleBox = el('div');
    titleBox.append(el('div', 'deck-card-title', view.title || state.activeEffort));
    const metaParts = [`effort ${view.effort}`];
    if (view.map?.status) metaParts.push(view.map.status);
    if (view.spec?.path) metaParts.push(`spec ${view.spec.path}`);
    titleBox.append(el('div', 'deck-card-meta', metaParts.join(' · ')));
    head.append(titleBox);
    const actions = el('div', 'deck-actions');
    actions.append(actionButton('继续地图', () => promptMap('continue'), '把地图继续模板填入 Agent 输入框'));
    if (view.map?.open?.path) {
      actions.append(actionButton('打开地图', () => openFile(view.map.open.path)));
      actions.append(actionButton('定位地图', () => revealFile(view.map.open.path)));
    }
    if (view.spec?.open?.path) {
      actions.append(actionButton('打开规格', () => openFile(view.spec.open.path)));
    }
    head.append(actions);
    card.append(head);
    if (view.map?.labels?.length) card.append(labelList(view.map.labels));
    if (typeof view.map?.progress === 'number') {
      const progress = el('div', 'deck-progress deck-progress-wide');
      const fill = el('span', 'deck-progress-fill');
      fill.style.width = `${Math.max(0, Math.min(100, view.map.progress))}%`;
      progress.append(fill);
      card.append(progress);
    }
    const mapBody = el('details', 'deck-map-body');
    const summary = el('summary', null, '查看地图正文');
    if (view.map?.body) {
      mapBody.append(summary, el('pre', 'deck-body', view.map.body));
      card.append(mapBody);
    }
    container.append(card);
  }

  function blockerRow(issue, tickets) {
    const blockers = resolveBlockers(issue, tickets);
    if (blockers.length === 0) return null;
    const wrap = el('div', 'deck-blockers');
    wrap.append(el('span', 'deck-blockers-label', '被阻塞：'));
    for (const blocker of blockers) {
      const button = el(
        'button',
        `deck-blocker${blocker.isOpen === false ? ' resolved' : ''}`,
        `${blocker.title}${blocker.isOpen === true ? '（未完成）' : blocker.isOpen === false ? '（已完成）' : '（未知）'}`,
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
      'button',
      `deck-ticket${issue.id === state.activeIssueId ? ' active' : ''}${issue.isOpen === false ? ' done' : ''}`,
    );
    row.type = 'button';
    row.dataset.issueId = issue.id;
    const top = el('div', 'deck-ticket-top');
    top.append(el('span', 'deck-ticket-number', issue.number != null ? `#${issue.number}` : '#'));
    top.append(el('span', 'deck-ticket-title', issue.title || issue.slug));
    top.append(el('span', `deck-pill is-${issue.isOpen === false ? 'closed' : 'open'}`, statusLabel(issue)));
    row.append(top);
    const meta = el('div', 'deck-ticket-meta');
    if (issue.issueType) meta.append(el('span', 'deck-type', issue.issueType));
    for (const label of issue.labels ?? []) meta.append(el('span', 'deck-label', label));
    if (issue.commentsCount) meta.append(el('span', 'deck-comment-count', `评论 ${issue.commentsCount}`));
    row.append(meta);
    if (issueBlockedByOpen(issue, tickets)) {
      const blockers = resolveBlockers(issue, tickets).filter((item) => item.isOpen === true);
      row.append(
        el(
          'div',
          'deck-blocked-badge',
          `阻塞中${blockers.length ? `：${blockers.map((item) => item.title).join('、')}` : ''}`,
        ),
      );
    }
    row.addEventListener('click', () => selectIssue(issue.id));
    return row;
  }

  function renderTickets(container) {
    const tickets = Array.isArray(state.mapView?.tickets) ? state.mapView.tickets : [];
    if (tickets.length === 0) {
      container.append(el('div', 'deck-empty', '这个 effort 还没有 issue 文件。'));
      return;
    }
    const groups = groupIssues(tickets);
    for (const [key, label, items] of [
      ['open', `未完成（${groups.open.length}）`, groups.open],
      ['closed', `已完成（${groups.closed.length}）`, groups.closed],
    ]) {
      if (items.length === 0) continue;
      const section = el('section', `deck-ticket-group is-${key}`);
      section.append(el('h3', 'deck-section-title', label));
      const list = el('div', 'deck-ticket-list');
      for (const issue of items) list.append(renderTicketRow(issue, tickets));
      section.append(list);
      container.append(section);
    }
  }

  function renderDetail(container) {
    const detail = state.detail;
    if (!detail) {
      container.append(el('div', 'deck-empty', '选择左侧或上方的任务查看详情。'));
      return;
    }
    const card = el('section', 'deck-card deck-detail-card');
    const head = el('div', 'deck-card-head');
    const titleBox = el('div');
    const titleLine = el('div', 'deck-card-title');
    titleLine.append(
      el('span', 'deck-detail-number', detail.number != null ? `#${detail.number} ` : ''),
      document.createTextNode(detail.title || detail.slug || detail.id),
    );
    titleBox.append(titleLine);
    titleBox.append(
      el(
        'div',
        'deck-card-meta',
        [detail.path, detail.effort, detail.issueType].filter(Boolean).join(' · '),
      ),
    );
    head.append(titleBox);
    const actions = el('div', 'deck-actions');
    if (detail.open?.path) {
      actions.append(actionButton('打开文件', () => openFile(detail.open.path)));
      actions.append(actionButton('定位文件', () => revealFile(detail.open.path)));
    }
    actions.append(
      actionButton(
        detail.isOpen === false ? '重新开始' : '开始处理',
        () => promptIssue('start'),
        '把任务处理提示词填入 Agent 输入框',
      ),
    );
    actions.append(
      actionButton('继续处理', () => promptIssue('continue'), '把任务继续提示词填入 Agent 输入框'),
    );
    if (canEdit(state.snapshot)) {
      actions.append(
        actionButton(detail.isOpen === false ? '重新打开' : '标记完成', () => toggleStatus()),
      );
    }
    head.append(actions);
    card.append(head);

    const metaRow = el('div', 'deck-detail-meta');
    metaRow.append(
      el(
        'span',
        `deck-pill is-${detail.isOpen === false ? 'closed' : 'open'}`,
        statusLabel(detail),
      ),
    );
    if (Array.isArray(detail.labels)) {
      for (const label of detail.labels) metaRow.append(el('span', 'deck-label', label));
    }
    if (!state.snapshot?.writable) metaRow.append(el('span', 'deck-pill is-readonly', '只读'));
    card.append(metaRow);

    const blockers = blockerRow(detail, state.mapView?.tickets ?? []);
    if (blockers) card.append(blockers);

    if (detail.body) {
      card.append(el('div', 'deck-section-title', '正文'));
      card.append(el('pre', 'deck-body', detail.body));
    } else {
      card.append(el('div', 'deck-empty', '（任务没有正文）'));
    }

    const comments = Array.isArray(detail.comments) ? detail.comments : [];
    const commentBox = el('div', 'deck-comments');
    commentBox.append(el('div', 'deck-section-title', `评论（${comments.length}）`));
    if (comments.length === 0) {
      commentBox.append(el('div', 'deck-empty', '还没有评论。'));
    } else {
      for (const comment of comments) {
        const item = el('div', 'deck-comment');
        item.append(el('div', 'deck-comment-author', comment.author || '说明'));
        item.append(el('pre', 'deck-comment-body', comment.body || ''));
        commentBox.append(item);
      }
    }
    card.append(commentBox);
    container.append(card);
  }

  function renderLocationEditor(container) {
    if (!state.locationOpen) return;
    const location = currentLocation();
    const card = el('section', 'deck-card deck-location');
    const head = el('div', 'deck-card-head');
    const titleBox = el('div');
    titleBox.append(el('div', 'deck-card-title', 'Tracker 位置'));
    titleBox.append(
      el(
        'div',
        'deck-card-meta',
        state.host.workspace
          ? `当前会话工作区：${state.host.workspace}`
          : '未收到当前会话工作区',
      ),
    );
    head.append(titleBox);
    const actions = el('div', 'deck-actions');
    const reset = actionButton('使用当前工作区', () => useWorkspaceLocation());
    reset.disabled = !state.host.workspace || state.loading;
    actions.append(reset);
    head.append(actions);
    card.append(head);
    card.append(
      el(
        'div',
        'deck-empty',
        '关联已有 tracker 的项目目录或 tracker 根目录；可选其它项目路径。读写范围以 Deck 后端权限为准，打开/定位外部文件时由 Agent 权限决定。',
      ),
    );
    const row = el('div', 'deck-init-row');
    const input = document.createElement('input');
    input.type = 'text';
    input.className = 'deck-input';
    input.placeholder = '例如 D:\\project 或 D:\\project\\.scratch';
    input.value = state.locationDraft || location.label || state.host.workspace || '';
    input.setAttribute('aria-label', 'Tracker 位置');
    input.addEventListener('input', () => {
      state.locationDraft = input.value;
    });
    input.addEventListener('keydown', (event) => {
      if (event.key === 'Enter') associateLocation(input.value);
    });
    const associate = actionButton('关联位置', () => associateLocation(input.value));
    associate.classList.add('deck-primary');
    associate.disabled = state.loading;
    row.append(input, associate);
    card.append(row);
    if (state.locationError) {
      card.append(el('div', 'deck-error-text', state.locationError));
    }
    container.append(card);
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
    renderSidebar();
    const main = byId('main_area');
    if (!main) return;
    clear(main);
    if (!state.snapshot) {
      if (state.loading) main.append(el('div', 'deck-empty', '正在读取本地 tracker…'));
      else if (!state.error) main.append(el('div', 'deck-empty', '等待 Agent 面板上下文…'));
      return;
    }
    renderLocationEditor(main);
    const warnings = (Array.isArray(state.snapshot.warnings) ? state.snapshot.warnings : []).filter(
      (warning) => !String(warning).startsWith('未找到本地 Markdown tracker 目录：'),
    );
    if (warnings.length) {
      const warning = el('div', 'deck-warning');
      warning.textContent = warnings.join(' · ');
      main.append(warning);
    }
    if (!state.activeEffort) {
      const hasOverride = Boolean(state.locations[state.host.workspace || '']);
      const init = el('section', 'deck-card deck-init');
      init.append(
        el(
          'div',
          'deck-card-title',
          hasOverride ? '关联的位置尚未包含 tracker' : '当前工作空间尚未初始化 tracker',
        ),
      );
      init.append(
        el(
          'div',
          'deck-empty',
          hasOverride
            ? '该位置还没有 .scratch/<effort>/；可以改选其它位置，或直接在这里初始化。'
            : '关联已有的 tracker 位置，或直接在下方创建 .scratch/<effort>/ 的 map.md、spec.md 与 issues 目录骨架。',
        ),
      );
      const row = el('div', 'deck-init-row');
      const input = document.createElement('input');
      input.type = 'text';
      input.className = 'deck-input';
      input.placeholder = 'effort 名称（默认 default）';
      input.value = state.initEffort || 'default';
      input.setAttribute('aria-label', 'effort 名称');
      input.addEventListener('input', () => {
        state.initEffort = input.value;
      });
      const initButton = actionButton('初始化本地 tracker', () =>
        initializeTracker(input.value),
      );
      initButton.classList.add('deck-primary');
      initButton.disabled = !state.snapshot.writable || state.loading;
      row.append(input, initButton);
      init.append(row);
      if (!state.snapshot.writable) {
        init.append(el('div', 'deck-empty', '当前后端只读，无法初始化本地 tracker。'));
      }
      main.append(init);
      return;
    }
    renderMapSummary(main);
    const layout = el('div', 'deck-main-grid');
    const ticketsBox = el('div', 'deck-tickets-pane');
    renderTickets(ticketsBox);
    const detailBox = el('div', 'deck-detail-pane');
    renderDetail(detailBox);
    layout.append(ticketsBox, detailBox);
    main.append(layout);
  }

  function bind() {
    byId('refresh_button')?.addEventListener('click', () => loadSnapshot());
    byId('location_button')?.addEventListener('click', () => {
      state.locationOpen = !state.locationOpen;
      state.locationError = '';
      if (state.locationOpen) {
        state.locationDraft = currentLocation().label || state.host.workspace || '';
      }
      render();
    });
    byId('close_button')?.addEventListener('click', () => sendToHost({ type: 'close' }));
    globalThis.addEventListener('message', (event) => applyHostMessage(event.data));
  }

  return {
    start() {
      bind();
      applyTheme(state.host.theme);
      render();
    },
    state,
  };
}

panel.start();
