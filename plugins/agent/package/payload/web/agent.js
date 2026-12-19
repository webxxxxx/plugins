import { pluginUI } from './plugin-ui.mjs';
import { renderMarkdown } from './agent-markdown.js';

const ui = pluginUI();
const byId = (id) => document.querySelector(`[data-a2ui-id="${id}"]`);
const promptInput = () => byId('prompt_input')?.querySelector('textarea');
const sessionList = () => byId('session_list');
const messagesEl = () => byId('messages');

const view = {
  sessionId: null,
  running: false,
  workspace: '',
  model: '',
  baseUrl: '',
  apiKeySource: 'missing',
  usage: null,
  revealSupported: false,
  sessions: [],
  projects: [],
  project: null,
  selectedProject: null,
  showArchived: false,
  stream: null,
  collapsedProjects: new Set(loadCollapsedProjects()),
  childTabs: [],
  activeTab: 'main',
  mainMessages: [],
  childMessages: new Map(),
  childTitles: new Map(),
  subagents: { children: [], pending: [] },
  tasks: [],
  headerUi: null,
  chatTabs: null,
  pollTimer: null,
  turnRail: {
    turns: [],
    hasMore: false,
    loading: false,
    busyTurn: null,
    activeTurn: null,
    previewTurn: null,
    pointerInside: false,
    extended: false,
    generation: 0,
    sessionId: null,
  },
};

function setText(id, text) {
  const el = byId(id);
  if (!el) return;
  const target = el.querySelector('.wx-text-content') ?? el;
  target.textContent = text ?? '';
}

function escapeText(value) {
  return value == null ? '' : String(value);
}

function formatSessionTime(value) {
  const ms = Number(value);
  if (!Number.isFinite(ms) || ms <= 0) return '—';
  const date = new Date(ms);
  const now = new Date();
  const pad = (number) => String(number).padStart(2, '0');
  const time = `${pad(date.getHours())}:${pad(date.getMinutes())}`;
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();
  if (sameDay) return `今天 ${time}`;
  const yesterday = new Date(now);
  yesterday.setDate(now.getDate() - 1);
  const sameYesterday =
    date.getFullYear() === yesterday.getFullYear() &&
    date.getMonth() === yesterday.getMonth() &&
    date.getDate() === yesterday.getDate();
  if (sameYesterday) return `昨天 ${time}`;
  const day = `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${time}`;
  return date.getFullYear() === now.getFullYear()
    ? day
    : `${date.getFullYear()}-${day}`;
}

function scrollToBottom() {
  const scroller = byId('messages_scroll');
  if (scroller) scroller.scrollTop = scroller.scrollHeight;
}

function showError(message) {
  const container = messagesEl();
  if (!container) return;
  const node = document.createElement('div');
  node.className = 'agent-error';
  node.textContent = escapeText(message);
  container.append(node);
  scrollToBottom();
}

function parseCommand(content) {
  const text = String(content ?? '');
  const match = text.match(/^\s*\/(skill:)?([A-Za-z0-9][A-Za-z0-9_-]*)([\s\S]*)$/);
  if (!match) return null;
  const name = match[2];
  const isSkill = !(match[1] === undefined && (name === 'clear' || name === 'compact'));
  return {
    token: `/${match[1] ?? ''}${name}`,
    rest: match[3] ?? '',
    name,
    isSkill,
  };
}

function loadCollapsedProjects() {
  try {
    const raw = window.localStorage.getItem('agent.collapsedProjects');
    const value = raw ? JSON.parse(raw) : [];
    return Array.isArray(value) ? value.filter((item) => typeof item === 'string') : [];
  } catch {
    return [];
  }
}

function saveCollapsedProjects() {
  try {
    window.localStorage.setItem(
      'agent.collapsedProjects',
      JSON.stringify([...view.collapsedProjects]),
    );
  } catch {
    // 存储不可用时只保留当前会话内折叠状态。
  }
}

function positionHeaderPopover() {
  const ui = view.headerUi;
  if (!ui || !ui.open) return;
  const button = ui.open === 'subagents' ? ui.subButton : ui.taskButton;
  const rect = button.getBoundingClientRect();
  ui.popover.style.top = `${Math.min(rect.bottom + 6, window.innerHeight - 80)}px`;
  ui.popover.style.right = `${Math.max(12, window.innerWidth - rect.right)}px`;
}

function closeHeaderPopover() {
  const ui = view.headerUi;
  if (!ui) return;
  ui.open = null;
  ui.popover.hidden = true;
  ui.popover.replaceChildren();
}

function renderHeaderPopover() {
  const ui = view.headerUi;
  if (!ui || !ui.open) return;
  ui.popover.replaceChildren();
  const title = document.createElement('div');
  title.className = 'agent-popover-title';
  title.textContent = ui.open === 'subagents' ? '子会话' : '后台任务';
  ui.popover.append(title);
  if (ui.open === 'subagents') {
    const { children, pending } = view.subagents;
    if (children.length === 0 && pending.length === 0) {
      const empty = document.createElement('div');
      empty.className = 'agent-popover-empty';
      empty.textContent = '暂无子会话';
      ui.popover.append(empty);
    }
    for (const item of pending) {
      const row = document.createElement('div');
      row.className = 'agent-popover-row running';
      const dot = document.createElement('span');
      dot.className = 'agent-session-dot running';
      const text = document.createElement('div');
      text.className = 'agent-popover-row-main';
      const label = document.createElement('span');
      label.className = 'agent-popover-label';
      label.textContent = '子代理运行中';
      const detail = document.createElement('span');
      detail.className = 'agent-popover-detail';
      detail.textContent = item.label || '';
      text.append(label, detail);
      row.append(dot, text);
      ui.popover.append(row);
    }
    for (const child of children) {
      const row = document.createElement('button');
      row.type = 'button';
      row.className = 'agent-popover-row agent-popover-clickable';
      row.style.paddingLeft = `${10 + Math.max(0, (child.depth ?? 1) - 1) * 14}px`;
      const dot = document.createElement('span');
      dot.className = 'agent-session-dot';
      const text = document.createElement('div');
      text.className = 'agent-popover-row-main';
      const label = document.createElement('span');
      label.className = 'agent-popover-label';
      label.textContent = child.title || child.prompt || child.id;
      const detail = document.createElement('span');
      detail.className = 'agent-popover-detail';
      detail.textContent = child.prompt || child.workspace || '';
      text.append(label, detail);
      row.append(dot, text);
      row.addEventListener('click', () => openChildTab(child));
      ui.popover.append(row);
    }
  } else {
    const tasks = view.tasks;
    if (tasks.length === 0) {
      const empty = document.createElement('div');
      empty.className = 'agent-popover-empty';
      empty.textContent = '暂无后台任务';
      ui.popover.append(empty);
    }
    for (const task of tasks) {
      const clickable = Boolean(task.session_id) && task.kind === 'subagent';
      const row = document.createElement(clickable ? 'button' : 'div');
      if (clickable) {
        row.type = 'button';
        row.className = 'agent-popover-row agent-popover-clickable';
      } else {
        row.className = 'agent-popover-row';
      }
      if (task.status === 'running') row.classList.add('running');
      const dot = document.createElement('span');
      dot.className = `agent-session-dot${task.status === 'running' ? ' running' : ''}`;
      const text = document.createElement('div');
      text.className = 'agent-popover-row-main';
      const label = document.createElement('span');
      label.className = 'agent-popover-label';
      label.textContent = task.label || task.id;
      const detail = document.createElement('span');
      detail.className = 'agent-popover-detail';
      detail.textContent = [
        task.kind === 'session' ? '主会话' : task.kind === 'subagent' ? '子会话' : task.kind,
        task.status === 'running' ? '运行中' : '已完成',
        task.detail || '',
      ]
        .filter(Boolean)
        .join(' · ');
      text.append(label, detail);
      row.append(dot, text);
      if (clickable) {
        row.addEventListener('click', () =>
          openChildTab({ id: task.session_id, title: task.label }),
        );
      }
      ui.popover.append(row);
    }
  }
}

function toggleHeaderPopover(kind) {
  const ui = view.headerUi;
  if (!ui) return;
  if (ui.open === kind) {
    closeHeaderPopover();
    return;
  }
  ui.open = kind;
  renderHeaderPopover();
  ui.popover.hidden = false;
  positionHeaderPopover();
}

function ensureHeaderControls() {
  if (view.headerUi?.root?.isConnected) return view.headerUi;
  const actions = byId('header_actions');
  if (!actions) return null;
  const root = document.createElement('div');
  root.className = 'agent-header-controls';
  const subButton = document.createElement('button');
  subButton.type = 'button';
  subButton.className = 'agent-header-action';
  subButton.title = '查看子会话';
  const taskButton = document.createElement('button');
  taskButton.type = 'button';
  taskButton.className = 'agent-header-action';
  taskButton.title = '查看后台任务';
  root.append(subButton, taskButton);
  actions.prepend(root);
  const popover = document.createElement('div');
  popover.className = 'agent-header-popover';
  popover.hidden = true;
  document.body.append(popover);
  subButton.addEventListener('click', () => toggleHeaderPopover('subagents'));
  taskButton.addEventListener('click', () => toggleHeaderPopover('tasks'));
  document.addEventListener('click', (event) => {
    const ui = view.headerUi;
    if (!ui?.open) return;
    const target = event.target instanceof Node ? event.target : null;
    if (!target) return;
    if (ui.root.contains(target) || ui.popover.contains(target)) return;
    closeHeaderPopover();
  });
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') closeHeaderPopover();
  });
  window.addEventListener('resize', closeHeaderPopover);
  view.headerUi = {
    root,
    subButton,
    taskButton,
    popover,
    open: null,
  };
  return view.headerUi;
}

function updateHeaderControls() {
  const ui = ensureHeaderControls();
  if (!ui) return;
  const subagentCount =
    (view.subagents.children?.length ?? 0) + (view.subagents.pending?.length ?? 0);
  const runningSubagents = view.subagents.pending?.length ?? 0;
  ui.subButton.replaceChildren();
  const subLabel = document.createElement('span');
  subLabel.textContent = `子会话 ${subagentCount}`;
  ui.subButton.append(subLabel);
  if (runningSubagents > 0) {
    const dot = document.createElement('span');
    dot.className = 'agent-session-dot running';
    ui.subButton.append(dot);
  }
  const runningTasks = view.tasks.filter((task) => task.status === 'running').length;
  ui.taskButton.replaceChildren();
  const taskLabel = document.createElement('span');
  taskLabel.textContent = `后台任务 ${runningTasks > 0 ? runningTasks : view.tasks.length}`;
  ui.taskButton.append(taskLabel);
  if (runningTasks > 0) {
    const dot = document.createElement('span');
    dot.className = 'agent-session-dot running';
    ui.taskButton.append(dot);
  }
}

async function refreshHeaderData() {
  const sessionId = view.sessionId;
  if (!sessionId) {
    view.subagents = { children: [], pending: [] };
    view.tasks = [];
    updateHeaderControls();
    return;
  }
  try {
    const [subRaw, taskRaw] = await Promise.all([
      ui.invoke('subagent_children', { session_id: sessionId }, { timeoutMs: 15000 }),
      ui.invoke('background_tasks', { session_id: sessionId }, { timeoutMs: 15000 }),
    ]);
    if (view.sessionId !== sessionId) return;
    const subagents = JSON.parse(subRaw);
    const tasks = JSON.parse(taskRaw);
    view.subagents = {
      children: Array.isArray(subagents.children) ? subagents.children : [],
      pending: Array.isArray(subagents.pending) ? subagents.pending : [],
    };
    view.tasks = Array.isArray(tasks.tasks) ? tasks.tasks : [];
    updateHeaderControls();
    if (view.headerUi?.open) {
      renderHeaderPopover();
      positionHeaderPopover();
    }
  } catch {
    // 子会话/任务摘要读取失败时保留入口，不打断主对话。
  }
}

function ensureChatTabs() {
  if (view.chatTabs?.isConnected) return view.chatTabs;
  const main = byId('main');
  const header = byId('header');
  if (!main || !header) return null;
  const tabs = document.createElement('div');
  tabs.className = 'agent-chat-tabs';
  tabs.hidden = true;
  main.insertBefore(tabs, header.nextSibling);
  view.chatTabs = tabs;
  return tabs;
}

function renderChatTabs() {
  const tabs = ensureChatTabs();
  if (!tabs) return;
  const show = view.childTabs.length > 0;
  tabs.hidden = !show;
  tabs.replaceChildren();
  if (!show) return;
  const mainTitle =
    view.sessions.find((session) => session.id === view.sessionId)?.title || '主会话';
  const mainTab = document.createElement('button');
  mainTab.type = 'button';
  mainTab.className = `agent-chat-tab${view.activeTab === 'main' ? ' active' : ''}`;
  mainTab.title = mainTitle;
  const mainLabel = document.createElement('span');
  mainLabel.className = 'agent-chat-tab-label';
  mainLabel.textContent = mainTitle;
  mainTab.append(mainLabel);
  if (view.running) {
    const dot = document.createElement('span');
    dot.className = 'agent-session-dot running';
    mainTab.append(dot);
  }
  mainTab.addEventListener('click', () => setActiveTab('main'));
  tabs.append(mainTab);
  for (const tab of view.childTabs) {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = `agent-chat-tab${view.activeTab === tab.id ? ' active' : ''}`;
    button.title = tab.title || tab.id;
    const label = document.createElement('span');
    label.className = 'agent-chat-tab-label';
    label.textContent = `↳ ${tab.title || tab.id}`;
    button.append(label);
    if (tab.running) {
      const dot = document.createElement('span');
      dot.className = 'agent-session-dot running';
      button.append(dot);
    }
    const close = document.createElement('button');
    close.type = 'button';
    close.className = 'agent-chat-tab-close';
    close.title = '关闭子会话标签';
    close.textContent = '×';
    close.addEventListener('click', (event) => {
      event.stopPropagation();
      closeChildTab(tab.id);
    });
    const holder = document.createElement('span');
    holder.className = 'agent-chat-tab-holder';
    holder.append(button, close);
    tabs.append(holder);
  }
}

function hideTurnRail() {
  const dom = turnRailDom;
  if (!dom) return;
  dom.nav.hidden = true;
  dom.inner.replaceChildren();
  hideTurnPreview();
}

async function loadChildSession(id) {
  try {
    const raw = await ui.invoke('session_view', { session_id: id }, { timeoutMs: 30000 });
    const data = JSON.parse(raw);
    view.childMessages.set(id, data.messages ?? []);
    view.childTitles.set(id, data.title || id);
    const tab = view.childTabs.find((item) => item.id === id);
    if (tab) {
      tab.title = data.title || tab.title;
      tab.running = Boolean(data.running);
    }
    if (view.activeTab === id) {
      renderMessages(view.childMessages.get(id) ?? []);
      updateChrome();
    }
    renderChatTabs();
  } catch (error) {
    showError(`读取子会话失败：${error.message ?? error}`);
  }
}

async function openChildTab(entry) {
  const id = typeof entry === 'string' ? entry : entry?.id;
  if (!id) return;
  const title =
    (typeof entry === 'object' && entry?.title) ||
    view.childTitles.get(id) ||
    id;
  if (!view.childTabs.some((tab) => tab.id === id)) {
    view.childTabs.push({ id, title });
  }
  closeHeaderPopover();
  if (view.activeTab === id) {
    await loadChildSession(id);
    return;
  }
  view.activeTab = id;
  hideTurnRail();
  renderChatTabs();
  await loadChildSession(id);
  updateChrome();
}

function closeChildTab(id) {
  view.childTabs = view.childTabs.filter((tab) => tab.id !== id);
  view.childMessages.delete(id);
  view.childTitles.delete(id);
  if (view.activeTab === id) {
    setActiveTab('main');
  } else {
    renderChatTabs();
  }
}

async function setActiveTab(id) {
  if (view.activeTab === id) return;
  view.activeTab = id;
  if (id === 'main') {
    renderMessages(view.mainMessages ?? []);
    resetTurnRailState();
    loadTurnRail({ reset: true });
    updateChrome();
    refreshHeaderData();
  } else {
    hideTurnRail();
    renderMessages(view.childMessages.get(id) ?? []);
    updateChrome();
    await loadChildSession(id);
  }
  renderChatTabs();
}

function renderActiveChat() {
  if (view.activeTab === 'main') {
    renderMessages(view.mainMessages ?? []);
  } else {
    hideTurnRail();
    renderMessages(view.childMessages.get(view.activeTab) ?? []);
  }
  updateChrome();
  renderChatTabs();
}

function updateChrome() {
  const active = view.sessions.find((session) => session.id === view.sessionId);
  const childActive = view.activeTab !== 'main';
  const childTitle = childActive
    ? view.childTitles.get(view.activeTab) ||
      view.childTabs.find((tab) => tab.id === view.activeTab)?.title ||
      '子会话'
    : '';
  setText('workspace_value', view.workspace || '（未配置）');
  const modelLine = view.model
    ? `${view.model}${view.apiKeySource === 'missing' ? ' · 未配置 Key' : ''}`
    : '';
  setText('model_value', modelLine);
  if (view.usage) {
    setText(
      'usage_value',
      `tokens ${view.usage.total_tokens ?? 0} · 入 ${view.usage.input_tokens ?? 0} / 出 ${view.usage.output_tokens ?? 0}`,
    );
  } else {
    setText('usage_value', '');
  }
  setText(
    'session_title',
    childActive ? childTitle : active?.title || (view.sessionId ? '会话' : '新会话'),
  );
  setText(
    'status_text',
    childActive
      ? '子会话 · 只读'
      : view.running
        ? '运行中…'
        : view.apiKeySource === 'missing'
          ? '就绪 · 未配置 API Key'
          : '就绪',
  );
  const send = byId('send_button');
  const cancel = byId('cancel_button');
  const compact = byId('compact_button');
  const newSession = byId('new_session');
  const input = promptInput();
  if (input) {
    input.disabled = childActive;
    input.placeholder = childActive
      ? '子会话为只读视图，切回主会话后可继续输入'
      : '输入指令，Enter 发送，Shift+Enter 换行';
  }
  if (send) send.disabled = view.running || childActive;
  if (cancel) cancel.disabled = !view.running || childActive;
  if (compact) compact.disabled = view.running || childActive;
  if (newSession) newSession.disabled = view.running;
  updateHeaderControls();
  renderChatTabs();
  renderSessions();
  if (view.running && !view.pollTimer) {
    view.pollTimer = window.setInterval(() => {
      refreshHeaderData();
      if (view.activeTab !== 'main') loadChildSession(view.activeTab);
    }, 2000);
  }
  if (!view.running && view.pollTimer) {
    window.clearInterval(view.pollTimer);
    view.pollTimer = null;
    refreshHeaderData();
  }
}

function makeActionButton(label, title, handler, disabled = false) {
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'agent-session-action';
  button.textContent = label;
  button.title = title;
  button.disabled = disabled;
  button.addEventListener('click', (event) => {
    event.stopPropagation();
    handler();
  });
  return button;
}

function renderSessions() {
  const list = sessionList();
  if (!list) return;
  list.replaceChildren();
  const createProjectButton = document.createElement('button');
  createProjectButton.type = 'button';
  createProjectButton.className = 'agent-project-create';
  createProjectButton.textContent = '＋ 新建项目';
  createProjectButton.title = '在工作空间根目录下创建项目文件夹';
  createProjectButton.addEventListener('click', createProject);
  list.append(createProjectButton);

  const visible = view.sessions.filter((session) => view.showArchived || !session.archived);
  const knownProjects = new Set(view.projects.map((project) => project.name));
  const groups = view.projects.map((project) => ({
    name: project.name,
    path: project.path,
    count: project.session_count ?? 0,
    legacy: false,
    sessions: visible.filter((session) => session.project === project.name),
  }));
  const ungrouped = visible.filter(
    (session) => !session.project || !knownProjects.has(session.project),
  );
  if (ungrouped.length > 0) {
    groups.push({
      name: null,
      path: '根目录遗留会话',
      count: ungrouped.length,
      legacy: true,
      sessions: ungrouped,
    });
  }
  if (groups.length === 0) {
    const empty = document.createElement('div');
    empty.className = 'agent-session-empty';
    empty.textContent = view.sessions.length === 0 ? '暂无项目与会话' : '没有未归档会话';
    list.append(empty);
  }
  for (const group of groups) {
    const header = document.createElement('div');
    header.className = [
      'agent-project-row',
      !group.legacy && view.selectedProject === group.name ? 'active' : '',
      group.legacy ? 'legacy' : '',
    ]
      .filter(Boolean)
      .join(' ');
    const collapseKey = group.name ?? '\u0000ungrouped';
    const collapsed = view.collapsedProjects.has(collapseKey);
    const toggle = document.createElement('button');
    toggle.type = 'button';
    toggle.className = 'agent-project-toggle';
    toggle.title = collapsed ? '展开分组' : '折叠分组';
    toggle.setAttribute('aria-expanded', String(!collapsed));
    toggle.setAttribute('aria-label', collapsed ? `展开 ${group.name || '未分组'}` : `折叠 ${group.name || '未分组'}`);
    toggle.textContent = collapsed ? '▸' : '▾';
    toggle.addEventListener('click', (event) => {
      event.stopPropagation();
      if (view.collapsedProjects.has(collapseKey)) view.collapsedProjects.delete(collapseKey);
      else view.collapsedProjects.add(collapseKey);
      saveCollapsedProjects();
      renderSessions();
    });
    const name = document.createElement('span');
    name.className = 'agent-project-title';
    name.textContent = group.name || '未分组';
    name.title = group.path || '未分组';
    const count = document.createElement('span');
    count.className = 'agent-project-count';
    count.textContent = String(group.count);
    header.append(toggle, name, count);
    header.addEventListener('click', () => {
      if (group.legacy) {
        if (view.collapsedProjects.has(collapseKey)) view.collapsedProjects.delete(collapseKey);
        else view.collapsedProjects.add(collapseKey);
        saveCollapsedProjects();
        renderSessions();
        return;
      }
      if (view.selectedProject === group.name) return;
      view.selectedProject = group.name;
      renderSessions();
    });
    list.append(header);
    if (collapsed) continue;

    const rows = document.createElement('div');
    rows.className = 'agent-project-sessions';
    for (const session of group.sessions) {
      const active = session.id === view.sessionId || session.active;
      const row = document.createElement('div');
      row.className = [
        'agent-session-row',
        active ? 'active' : '',
        session.archived ? 'archived' : '',
      ]
        .filter(Boolean)
        .join(' ');
      const top = document.createElement('div');
      top.className = 'agent-session-top';
      const running =
        Boolean(session.running) || Number(session.running_subagents ?? 0) > 0;
      const statusDot = document.createElement('span');
      statusDot.className = `agent-session-dot${running ? ' running' : ''}`;
      if (running) {
        statusDot.title = session.running ? '会话运行中' : '子会话运行中';
      }
      const title = document.createElement('span');
      title.className = 'agent-session-title';
      title.textContent = session.title || '新会话';
      title.title = session.title || '新会话';
      const actions = document.createElement('span');
      actions.className = 'agent-session-actions';
      actions.append(
        makeActionButton('✎', '重命名会话', () => renameSession(session), view.running),
        makeActionButton(
          session.archived ? '取消归档' : '归档',
          session.archived ? '取消归档会话' : '归档会话',
          () => toggleArchive(session),
          view.running || active,
        ),
        makeActionButton('删', '删除会话', () => deleteSession(session), view.running),
      );
      top.append(statusDot, title, actions);
      const meta = document.createElement('span');
      meta.className = 'agent-session-meta';
      const metaParts = [];
      if (session.running) metaParts.push('运行中…');
      else if (Number(session.running_subagents ?? 0) > 0) metaParts.push('子会话运行中…');
      if (session.archived) metaParts.push('已归档');
      if (Number(session.subagent_count ?? 0) > 0) {
        metaParts.push(`子会话 ${session.subagent_count}`);
      }
      metaParts.push(formatSessionTime(session.last_user_at));
      meta.textContent = metaParts.join(' · ');
      row.append(top, meta);
      row.addEventListener('click', () => {
        if (view.running) {
          showError('当前会话正在运行，请先停止或等待完成');
          return;
        }
        if (session.id !== view.sessionId) switchSession(session.id);
      });
      rows.append(row);
    }
    if (group.sessions.length === 0) {
      const emptyRow = document.createElement('div');
      emptyRow.className = 'agent-project-empty';
      emptyRow.textContent = '暂无会话';
      rows.append(emptyRow);
    }
    list.append(rows);
  }
  const archivedCount = view.sessions.filter((session) => session.archived).length;
  if (archivedCount > 0) {
    const toggle = document.createElement('button');
    toggle.type = 'button';
    toggle.className = 'agent-archived-toggle';
    toggle.textContent = view.showArchived
      ? '隐藏已归档'
      : `显示已归档 (${archivedCount})`;
    toggle.addEventListener('click', () => {
      view.showArchived = !view.showArchived;
      renderSessions();
    });
    list.append(toggle);
  }
}

const TURN_RAIL_DEFAULT_LIMIT = 20;
const TURN_RAIL_MORE_LIMIT = 10;
let turnRailDom = null;

function ensureTurnRail() {
  if (turnRailDom?.nav?.isConnected) return turnRailDom;
  const main = byId('main');
  if (!main) return null;
  const nav = document.createElement('nav');
  nav.className = 'agent-turn-rail';
  nav.setAttribute('aria-label', '对话历史导航');
  nav.hidden = true;
  const inner = document.createElement('div');
  inner.className = 'agent-turn-rail-inner';
  const preview = document.createElement('div');
  preview.className = 'agent-turn-preview';
  preview.setAttribute('role', 'tooltip');
  preview.hidden = true;
  nav.append(inner, preview);
  main.append(nav);
  turnRailDom = { nav, inner, preview };
  nav.addEventListener('pointerenter', () => {
    view.turnRail.pointerInside = true;
  });
  nav.addEventListener('pointerleave', () => {
    view.turnRail.pointerInside = false;
    hideTurnPreview();
  });
  inner.addEventListener('pointerover', (event) => {
    const target = event.target instanceof Element ? event.target : null;
    const mark = target?.closest('.agent-turn-mark');
    if (mark) showTurnPreview(Number(mark.dataset.turn));
  });
  inner.addEventListener('pointerleave', hideTurnPreview);
  inner.addEventListener('focusin', (event) => {
    const target = event.target instanceof Element ? event.target : null;
    const mark = target?.closest('.agent-turn-mark');
    if (mark) showTurnPreview(Number(mark.dataset.turn));
  });
  inner.addEventListener('focusout', hideTurnPreview);
  inner.addEventListener('click', (event) => {
    const target = event.target instanceof Element ? event.target : null;
    const mark = target?.closest('.agent-turn-mark');
    if (mark) handleTurnMarkClick(mark);
  });
  inner.addEventListener('scroll', updateTurnRailFades, { passive: true });
  positionTurnRail();
  return turnRailDom;
}

function positionTurnRail() {
  const dom = turnRailDom;
  if (!dom) return;
  const scroll = byId('messages_scroll');
  const main = byId('main');
  if (!scroll || !main) return;
  const mainRect = main.getBoundingClientRect();
  const scrollRect = scroll.getBoundingClientRect();
  dom.nav.style.top = `${Math.max(0, scrollRect.top - mainRect.top + 32)}px`;
  dom.nav.style.height = `${Math.max(0, scrollRect.height - 64)}px`;
}

function hideTurnPreview() {
  const dom = turnRailDom;
  view.turnRail.previewTurn = null;
  if (!dom?.preview) return;
  dom.preview.hidden = true;
  dom.preview.replaceChildren();
}

function showTurnPreview(turnNumber) {
  const dom = turnRailDom;
  const turn = view.turnRail.turns.find((item) => item.turn === turnNumber);
  if (!dom || !turn) return;
  const { preview, inner, nav } = dom;
  view.turnRail.previewTurn = turnNumber;
  preview.replaceChildren();
  const prompt = document.createElement('div');
  prompt.className = 'agent-turn-preview-prompt';
  prompt.textContent = turn.prompt || `第 ${turn.turn} 轮`;
  preview.append(prompt);
  if (turn.response) {
    const response = document.createElement('div');
    response.className = 'agent-turn-preview-response';
    response.textContent = turn.response;
    preview.append(response);
  }
  preview.hidden = false;
  const mark = inner.querySelector(`.agent-turn-mark[data-turn="${turnNumber}"]`);
  if (!mark) return;
  const navRect = nav.getBoundingClientRect();
  const markRect = mark.getBoundingClientRect();
  const previewHeight = preview.offsetHeight || 100;
  const center = markRect.top + markRect.height / 2 - navRect.top;
  preview.style.top = `${Math.max(0, Math.min(center - previewHeight / 2, Math.max(0, navRect.height - previewHeight)))}px`;
}

function updateTurnRailFades() {
  const dom = turnRailDom;
  if (!dom) return;
  const { inner } = dom;
  inner.classList.toggle('fade-top', inner.scrollTop > 1);
  inner.classList.toggle(
    'fade-bottom',
    inner.scrollTop + inner.clientHeight < inner.scrollHeight - 1,
  );
}

function ensureTurnMarkVisible(turnNumber) {
  const dom = turnRailDom;
  if (!dom) return;
  const mark = dom.inner.querySelector(
    `.agent-turn-mark[data-turn="${turnNumber}"]`,
  );
  if (!mark) return;
  const top = mark.offsetTop;
  const bottom = top + mark.offsetHeight;
  const viewTop = dom.inner.scrollTop;
  const viewBottom = viewTop + dom.inner.clientHeight;
  if (top < viewTop) dom.inner.scrollTop = Math.max(0, top - 6);
  else if (bottom > viewBottom) dom.inner.scrollTop = bottom - dom.inner.clientHeight + 6;
  updateTurnRailFades();
}

function ensureActiveTurnMarkVisible() {
  const rail = view.turnRail;
  if (rail.activeTurn === null || rail.pointerInside) return;
  ensureTurnMarkVisible(rail.activeTurn);
}

function renderTurnRail() {
  const dom = ensureTurnRail();
  if (!dom) return;
  const { nav, inner } = dom;
  const rail = view.turnRail;
  positionTurnRail();
  const turns = rail.turns;
  const visible = turns.length >= 2;
  nav.hidden = !visible;
  if (!visible) {
    hideTurnPreview();
    inner.replaceChildren();
    return;
  }
  inner.replaceChildren();
  for (const turn of turns) {
    const mark = document.createElement('button');
    mark.type = 'button';
    mark.className = 'agent-turn-mark';
    mark.dataset.turn = String(turn.turn);
    const isOldest = turn.turn === turns[0].turn;
    if (turn.turn === rail.activeTurn) {
      mark.classList.add('is-active');
      mark.setAttribute('aria-current', 'true');
    }
    if (turn.turn === rail.busyTurn) {
      mark.classList.add('is-busy');
      mark.setAttribute('aria-busy', 'true');
    }
    if (rail.hasMore && isOldest) mark.classList.add('has-more');
    mark.setAttribute(
      'aria-label',
      rail.hasMore && isOldest
        ? `跳到第 ${turn.turn} 轮并加载更早的 ${TURN_RAIL_MORE_LIMIT} 轮`
        : `跳到第 ${turn.turn} 轮`,
    );
    inner.append(mark);
  }
  updateTurnRailFades();
  ensureActiveTurnMarkVisible();
  if (
    !rail.previewTurn ||
    !turns.some((turn) => turn.turn === rail.previewTurn)
  ) {
    hideTurnPreview();
  }
}

function updateActiveTurn() {
  const scroll = byId('messages_scroll');
  const container = messagesEl();
  if (!scroll || !container) return;
  const anchors = [...container.querySelectorAll('[data-agent-turn]')];
  let active = null;
  if (anchors.length > 0) {
    const nearBottom =
      scroll.scrollTop + scroll.clientHeight >= scroll.scrollHeight - 24;
    if (nearBottom) {
      active = Number(anchors[anchors.length - 1].dataset.agentTurn);
    } else {
      const rect = scroll.getBoundingClientRect();
      const threshold = rect.top + Math.min(96, rect.height * 0.3);
      active = Number(anchors[0].dataset.agentTurn);
      for (const anchor of anchors) {
        if (anchor.getBoundingClientRect().top <= threshold) {
          active = Number(anchor.dataset.agentTurn);
        } else {
          break;
        }
      }
    }
  }
  if (view.turnRail.activeTurn === active) return;
  view.turnRail.activeTurn = active;
  const dom = turnRailDom;
  if (dom) {
    dom.inner.querySelectorAll('.agent-turn-mark').forEach((mark) => {
      const current = Number(mark.dataset.turn) === active;
      mark.classList.toggle('is-active', current);
      if (current) mark.setAttribute('aria-current', 'true');
      else mark.removeAttribute('aria-current');
    });
  }
  ensureActiveTurnMarkVisible();
}

function scrollToTurn(turnNumber) {
  const scroll = byId('messages_scroll');
  const container = messagesEl();
  if (!scroll || !container) return;
  const anchor = container.querySelector(
    `[data-agent-turn="${turnNumber}"]`,
  );
  if (!anchor) return;
  const top =
    anchor.getBoundingClientRect().top -
    scroll.getBoundingClientRect().top +
    scroll.scrollTop -
    16;
  const reduceMotion =
    typeof matchMedia === 'function' &&
    matchMedia('(prefers-reduced-motion: reduce)').matches;
  scroll.scrollTo({
    top: Math.max(0, top),
    behavior: reduceMotion ? 'auto' : 'smooth',
  });
  updateActiveTurn();
}

function handleTurnMarkClick(mark) {
  const turnNumber = Number(mark.dataset.turn);
  if (!Number.isFinite(turnNumber)) return;
  const rail = view.turnRail;
  const oldest = rail.turns[0]?.turn;
  if (turnNumber === oldest && rail.hasMore) {
    loadOlderTurns(turnNumber);
  }
  scrollToTurn(turnNumber);
}

async function loadOlderTurns(topTurn) {
  const rail = view.turnRail;
  if (rail.loading || !rail.hasMore) return;
  const sessionId = view.sessionId;
  if (!sessionId) return;
  const generation = rail.generation;
  rail.loading = true;
  rail.busyTurn = topTurn;
  renderTurnRail();
  try {
    const raw = await ui.invoke(
      'history_turns',
      {
        session_id: sessionId,
        before_turn: topTurn,
        limit: TURN_RAIL_MORE_LIMIT,
      },
      { timeoutMs: 30000 },
    );
    const data = JSON.parse(raw);
    if (view.sessionId !== sessionId || rail.generation !== generation) return;
    const older = Array.isArray(data.turns) ? data.turns : [];
    const byTurn = new Map(rail.turns.map((turn) => [turn.turn, turn]));
    for (const turn of older) byTurn.set(turn.turn, turn);
    rail.turns = [...byTurn.values()].sort((left, right) => left.turn - right.turn);
    rail.hasMore = Boolean(data.has_more);
    if (older.length > 0) rail.extended = true;
    rail.loading = false;
    rail.busyTurn = null;
    renderTurnRail();
    ensureTurnMarkVisible(topTurn);
  } catch (error) {
    if (view.sessionId === sessionId && rail.generation === generation) {
      rail.loading = false;
      rail.busyTurn = null;
      renderTurnRail();
      showError(`加载更早对话失败：${error.message ?? error}`);
    }
  }
}

async function loadTurnRail({ reset = true } = {}) {
  const sessionId = view.sessionId;
  const rail = view.turnRail;
  if (!sessionId) {
    resetTurnRailState();
    return;
  }
  if (rail.sessionId !== sessionId) reset = true;
  if (reset) {
    rail.generation += 1;
    rail.loading = false;
    rail.busyTurn = null;
    rail.previewTurn = null;
    rail.extended = false;
  }
  rail.sessionId = sessionId;
  const generation = rail.generation;
  try {
    const raw = await ui.invoke(
      'history_turns',
      { session_id: sessionId, limit: TURN_RAIL_DEFAULT_LIMIT },
      { timeoutMs: 30000 },
    );
    const data = JSON.parse(raw);
    if (view.sessionId !== sessionId || rail.generation !== generation) return;
    const incoming = Array.isArray(data.turns) ? data.turns : [];
    if (reset) {
      rail.turns = incoming;
      rail.hasMore = Boolean(data.has_more);
    } else if (!rail.extended) {
      rail.turns = incoming;
      rail.hasMore = Boolean(data.has_more);
    } else {
      const previousOldest = rail.turns[0]?.turn;
      const incomingOldest = incoming[0]?.turn;
      const byTurn = new Map(rail.turns.map((turn) => [turn.turn, turn]));
      for (const turn of incoming) byTurn.set(turn.turn, turn);
      rail.turns = [...byTurn.values()].sort((left, right) => left.turn - right.turn);
      if (
        previousOldest === undefined ||
        incomingOldest === undefined ||
        previousOldest >= incomingOldest
      ) {
        rail.hasMore = Boolean(data.has_more);
      }
    }
    renderTurnRail();
    updateActiveTurn();
  } catch (error) {
    if (view.sessionId === sessionId && rail.generation === generation) {
      if (reset) {
        rail.turns = [];
        rail.hasMore = false;
      }
      renderTurnRail();
      showError(`加载历史导航失败：${error.message ?? error}`);
    }
  }
}

function resetTurnRailState() {
  const rail = view.turnRail;
  rail.turns = [];
  rail.hasMore = false;
  rail.loading = false;
  rail.busyTurn = null;
  rail.activeTurn = null;
  rail.previewTurn = null;
  rail.pointerInside = false;
  rail.extended = false;
  rail.generation += 1;
  rail.sessionId = null;
  hideTurnPreview();
  renderTurnRail();
}

function clearMessages() {
  const container = messagesEl();
  if (container) container.replaceChildren();
}

function appendEmpty() {
  const container = messagesEl();
  if (!container) return;
  const empty = document.createElement('div');
  empty.className = 'agent-empty';
  empty.textContent = '在下方输入任务，开始与 agent 对话。';
  container.append(empty);
}

function appendUser(content, turnNumber) {
  const container = messagesEl();
  if (!container) return;
  const node = document.createElement('div');
  node.className = 'agent-msg agent-user';
  if (Number.isFinite(turnNumber)) node.dataset.agentTurn = String(turnNumber);
  const command = parseCommand(content);
  if (command) {
    node.classList.add('agent-command');
    const chip = document.createElement('span');
    chip.className = 'agent-skill-chip';
    chip.textContent = command.token;
    chip.title = command.isSkill ? `技能 ${command.name}` : '命令';
    node.append(chip);
    if (command.rest) node.append(document.createTextNode(command.rest));
    if (command.isSkill) {
      const note = document.createElement('div');
      note.className = 'agent-skill-note';
      note.textContent = `已加载技能 ${command.name}`;
      node.append(note);
    }
  } else {
    node.textContent = escapeText(content);
  }
  container.append(node);
  scrollToBottom();
}

function parseToolArguments(call) {
  try {
    return typeof call?.arguments === 'string'
      ? JSON.parse(call.arguments)
      : call?.arguments ?? {};
  } catch {
    return {};
  }
}

function filePathFromCall(call) {
  if (call?.name !== 'write_file' && call?.name !== 'edit_file') return '';
  const args = parseToolArguments(call);
  return typeof args.path === 'string' ? args.path.trim() : '';
}

function baseName(filePath) {
  const parts = String(filePath ?? '').split(/[\\/]/).filter(Boolean);
  return parts.length > 0 ? parts[parts.length - 1] : String(filePath ?? '');
}

function escapeRegExp(value) {
  return String(value).replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function createFileChip(filePath, label) {
  const wrap = document.createElement('span');
  wrap.className = 'agent-file-chip';
  const name = document.createElement('button');
  name.type = 'button';
  name.className = 'agent-file-name';
  name.dataset.filePath = filePath;
  name.textContent = label || baseName(filePath);
  name.title = filePath;
  wrap.append(name);
  if (view.revealSupported) {
    const reveal = document.createElement('button');
    reveal.type = 'button';
    reveal.className = 'agent-file-reveal';
    reveal.dataset.filePath = filePath;
    reveal.title = '在资源管理器中定位';
    reveal.setAttribute('aria-label', `在资源管理器中定位 ${filePath}`);
    reveal.textContent = '↗';
    wrap.append(reveal);
  }
  return wrap;
}

function writtenFilesByTurn(messages) {
  const result = new Map();
  let turn = 0;
  for (const message of messages ?? []) {
    if (message.role === 'user') {
      turn += 1;
      continue;
    }
    if (message.role !== 'assistant') continue;
    for (const call of message.tool_calls ?? []) {
      const filePath = filePathFromCall(call);
      if (!filePath) continue;
      const files = result.get(turn) ?? [];
      if (!files.includes(filePath)) files.push(filePath);
      result.set(turn, files);
    }
  }
  return result;
}

function highlightFileLinks(root, filePaths) {
  if (!root || !Array.isArray(filePaths) || filePaths.length === 0) return;
  const mapping = new Map();
  for (const raw of filePaths) {
    const path = String(raw ?? '').trim();
    if (!path) continue;
    mapping.set(path, path);
    const name = baseName(path);
    if (name && !mapping.has(name)) mapping.set(name, path);
  }
  if (mapping.size === 0) return;
  const candidates = [...mapping.keys()].sort((left, right) => right.length - left.length);
  const pattern = new RegExp(candidates.map(escapeRegExp).join('|'), 'g');
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, (node) => {
    const parent = node.parentElement;
    if (!parent) return NodeFilter.FILTER_REJECT;
    if (parent.closest('pre, a, button, .agent-file-chip, .md-code-block')) {
      return NodeFilter.FILTER_REJECT;
    }
    return node.nodeValue && node.nodeValue.trim()
      ? NodeFilter.FILTER_ACCEPT
      : NodeFilter.FILTER_REJECT;
  });
  const nodes = [];
  while (walker.nextNode()) nodes.push(walker.currentNode);
  for (const node of nodes) {
    const text = node.nodeValue ?? '';
    pattern.lastIndex = 0;
    if (!pattern.test(text)) continue;
    pattern.lastIndex = 0;
    const fragment = document.createDocumentFragment();
    let lastIndex = 0;
    let match;
    while ((match = pattern.exec(text)) !== null) {
      if (match.index > lastIndex) {
        fragment.append(document.createTextNode(text.slice(lastIndex, match.index)));
      }
      const filePath = mapping.get(match[0]);
      const chip = createFileChip(filePath, match[0]);
      chip.classList.add('inline');
      fragment.append(chip);
      lastIndex = match.index + match[0].length;
    }
    if (lastIndex < text.length) {
      fragment.append(document.createTextNode(text.slice(lastIndex)));
    }
    node.replaceWith(fragment);
  }
}

function renderSystemContext(message) {
  const text = String(message.content ?? '');
  const match = text.match(/<skill_content\s+name="([^"]+)"/);
  const details = document.createElement('details');
  details.className = 'agent-context-row';
  const summary = document.createElement('summary');
  summary.textContent = match ? `已注入技能 · ${match[1]}` : '上下文注入';
  const body = document.createElement('pre');
  body.className = 'agent-context-body';
  body.textContent = text;
  details.append(summary, body);
  return details;
}

function appendToolCard(container, call) {
  const details = document.createElement('details');
  details.className = 'agent-tool-card';
  const summary = document.createElement('summary');
  const name = call.name || '未知';
  const filePath = filePathFromCall(call);
  if (name === 'Skill') {
    const args = parseToolArguments(call);
    const skillName = args.name || '';
    summary.textContent = skillName ? `加载技能 · ${skillName}` : '加载技能';
  } else if (filePath) {
    summary.append(document.createTextNode(name === 'write_file' ? '写入文件 · ' : '编辑文件 · '));
    const highlighted = document.createElement('span');
    highlighted.className = 'agent-file-name-highlight';
    highlighted.textContent = baseName(filePath);
    summary.append(highlighted);
  } else {
    summary.textContent = `调用工具 ${name}`;
  }
  details.append(summary);
  if (filePath) {
    const files = document.createElement('div');
    files.className = 'agent-tool-files';
    files.append(createFileChip(filePath));
    details.append(files);
  }
  const pre = document.createElement('pre');
  pre.textContent =
    typeof call.arguments === 'string'
      ? call.arguments
      : JSON.stringify(call.arguments ?? {}, null, 2);
  details.append(pre);
  container.append(details);
}

function appendToolResult(container, message, toolName) {
  const details = document.createElement('details');
  details.className = toolName === 'Skill' ? 'agent-skill-row' : 'agent-tool-result';
  const summary = document.createElement('summary');
  if (toolName === 'Skill') {
    summary.textContent = '技能正文';
  } else {
    summary.textContent = `工具结果 ${message.tool_call_id || ''}`;
  }
  details.append(summary);
  const content = document.createElement('div');
  content.className = 'agent-tool-content';
  content.innerHTML = renderMarkdown(message.content);
  details.append(content);
  container.append(details);
}

function appendAssistantMessage(container, message, filePaths = []) {
  const node = document.createElement('div');
  node.className = 'agent-msg agent-assistant';
  const role = document.createElement('div');
  role.className = 'agent-role';
  role.textContent = 'Agent';
  node.append(role);
  if (message.content) {
    const content = document.createElement('div');
    content.className = 'agent-content';
    content.innerHTML = renderMarkdown(message.content);
    highlightFileLinks(content, filePaths);
    node.append(content);
  }
  for (const call of message.tool_calls ?? []) appendToolCard(node, call);
  container.append(node);
}

function renderMessages(messages) {
  clearMessages();
  const container = messagesEl();
  if (!container) return;
  const pendingContexts = [];
  const toolNames = new Map();
  const turnFiles = writtenFilesByTurn(messages ?? []);
  let rendered = 0;
  let turnNumber = 0;
  const flushContexts = () => {
    for (const message of pendingContexts.splice(0)) {
      container.append(renderSystemContext(message));
      rendered += 1;
    }
  };
  for (const message of messages ?? []) {
    if (message.role === 'system') {
      pendingContexts.push(message);
      continue;
    }
    if (message.role === 'user') {
      turnNumber += 1;
      appendUser(message.content, turnNumber);
      flushContexts();
      rendered += 1;
      continue;
    }
    flushContexts();
    if (message.role === 'assistant') {
      for (const call of message.tool_calls ?? []) toolNames.set(call.id, call.name);
      const wrapper = document.createElement('div');
      wrapper.className = 'agent-msg';
      appendAssistantMessage(wrapper, message, turnFiles.get(turnNumber) ?? []);
      container.append(wrapper);
      rendered += 1;
    } else if (message.role === 'tool') {
      const wrapper = document.createElement('div');
      wrapper.className = 'agent-msg';
      appendToolResult(wrapper, message, toolNames.get(message.tool_call_id));
      container.append(wrapper);
      rendered += 1;
    } else {
      const wrapper = document.createElement('div');
      wrapper.className = 'agent-msg';
      const content = document.createElement('div');
      content.className = 'agent-content';
      content.innerHTML = renderMarkdown(message.content);
      wrapper.append(content);
      container.append(wrapper);
      rendered += 1;
    }
  }
  flushContexts();
  if (rendered === 0) appendEmpty();
  updateActiveTurn();
  positionTurnRail();
  scrollToBottom();
}

function ensureStreamingAssistant() {
  const container = messagesEl();
  if (!container) return null;
  if (view.stream?.node && view.stream.node.isConnected) return view.stream;
  const node = document.createElement('div');
  node.className = 'agent-msg agent-assistant';
  const role = document.createElement('div');
  role.className = 'agent-role';
  role.textContent = 'Agent';
  const reasoning = document.createElement('details');
  reasoning.className = 'agent-reasoning';
  reasoning.hidden = true;
  const summary = document.createElement('summary');
  summary.textContent = '思考过程';
  const reasoningBody = document.createElement('div');
  reasoning.append(summary, reasoningBody);
  const content = document.createElement('div');
  content.className = 'agent-content';
  node.append(role, reasoning, content);
  container.append(node);
  view.stream = {
    node,
    reasoning,
    reasoningBody,
    content,
    text: '',
    reasoningText: '',
  };
  scrollToBottom();
  return view.stream;
}

function appendStreamingTool(call) {
  const container = messagesEl();
  if (!container) return;
  const node = document.createElement('div');
  node.className = 'agent-msg agent-assistant';
  const role = document.createElement('div');
  role.className = 'agent-role';
  role.textContent = 'Agent';
  node.append(role);
  appendToolCard(node, call);
  container.append(node);
  view.stream = null;
  scrollToBottom();
}

function appendStreamingContent(text, className) {
  const container = messagesEl();
  if (!container) return;
  const node = document.createElement('div');
  node.className = className;
  node.textContent = escapeText(text);
  container.append(node);
  scrollToBottom();
}

function appendApproval(request) {
  const container = messagesEl();
  if (!container) return;
  const node = document.createElement('div');
  node.className = 'agent-approval';
  const title = document.createElement('div');
  title.className = 'agent-approval-title';
  title.textContent = `工具审批 · ${request.tool_name ?? '未知工具'}`;
  const meta = document.createElement('div');
  meta.className = 'agent-approval-meta';
  meta.textContent = request.requires_write ? '该调用会写入工作区' : '该调用只读';
  const pre = document.createElement('pre');
  try {
    pre.textContent = JSON.stringify(request.arguments ?? {}, null, 2);
  } catch {
    pre.textContent = escapeText(request.arguments);
  }
  const actions = document.createElement('div');
  actions.className = 'agent-approval-actions';
  const approve = document.createElement('button');
  approve.className = 'approve';
  approve.textContent = '批准';
  const deny = document.createElement('button');
  deny.className = 'deny';
  deny.textContent = '拒绝';
  const finish = (error) => {
    if (error) {
      meta.textContent = `审批失败：${error.message ?? error}`;
      approve.disabled = false;
      deny.disabled = false;
      return;
    }
    node.remove();
  };
  const decide = async (decision) => {
    approve.disabled = true;
    deny.disabled = true;
    try {
      await ui.invoke('approve', { tool_call_id: request.tool_call_id, decision });
      finish();
    } catch (error) {
      finish(error);
    }
  };
  approve.addEventListener('click', () => decide('approve'));
  deny.addEventListener('click', () => decide('deny'));
  actions.append(approve, deny);
  node.append(title, meta, pre, actions);
  container.append(node);
  scrollToBottom();
}

let fileModal = null;

function formatFileSize(size) {
  const value = Number(size);
  if (!Number.isFinite(value) || value < 0) return '';
  if (value < 1024) return `${value} B`;
  if (value < 1024 * 1024) return `${(value / 1024).toFixed(1)} KB`;
  return `${(value / (1024 * 1024)).toFixed(1)} MB`;
}

function ensureFileModal() {
  if (fileModal?.overlay?.isConnected) return fileModal;
  const overlay = document.createElement('div');
  overlay.className = 'agent-file-modal-overlay';
  overlay.hidden = true;
  const dialog = document.createElement('div');
  dialog.className = 'agent-file-modal';
  dialog.setAttribute('role', 'dialog');
  dialog.setAttribute('aria-modal', 'true');
  const header = document.createElement('div');
  header.className = 'agent-file-modal-header';
  const title = document.createElement('div');
  title.className = 'agent-file-modal-title';
  const name = document.createElement('span');
  name.className = 'agent-file-modal-name';
  const meta = document.createElement('span');
  meta.className = 'agent-file-modal-meta';
  title.append(name, meta);
  const actions = document.createElement('div');
  actions.className = 'agent-file-modal-actions';
  const reveal = document.createElement('button');
  reveal.type = 'button';
  reveal.className = 'agent-file-modal-button';
  reveal.textContent = '定位';
  reveal.title = '在资源管理器中定位';
  const download = document.createElement('button');
  download.type = 'button';
  download.className = 'agent-file-modal-button';
  download.textContent = '下载';
  const close = document.createElement('button');
  close.type = 'button';
  close.className = 'agent-file-modal-button';
  close.textContent = '关闭';
  actions.append(reveal, download, close);
  header.append(title, actions);
  const body = document.createElement('div');
  body.className = 'agent-file-modal-body';
  dialog.append(header, body);
  overlay.append(dialog);
  document.body.append(overlay);
  overlay.addEventListener('click', (event) => {
    if (event.target === overlay) closeFileModal();
  });
  close.addEventListener('click', closeFileModal);
  reveal.addEventListener('click', () => {
    if (fileModal?.path) revealFilePath(fileModal.path);
  });
  download.addEventListener('click', () => {
    if (fileModal?.path) downloadFilePath(fileModal.path);
  });
  fileModal = { overlay, dialog, name, meta, reveal, download, close, body, path: null };
  return fileModal;
}

function closeFileModal() {
  if (!fileModal) return;
  fileModal.overlay.hidden = true;
  fileModal.body.replaceChildren();
  fileModal.path = null;
}

function showFilePreview(data) {
  const modal = ensureFileModal();
  modal.path = data.path;
  modal.name.textContent = data.name || baseName(data.path);
  modal.meta.textContent = [
    data.kind === 'image' ? '图片' : '文本',
    formatFileSize(data.size),
    data.mime || '',
  ]
    .filter(Boolean)
    .join(' · ');
  modal.reveal.hidden = !view.revealSupported;
  modal.body.replaceChildren();
  if (data.kind === 'image' && data.data_url) {
    const image = document.createElement('img');
    image.src = data.data_url;
    image.alt = data.name || '图片预览';
    modal.body.append(image);
  } else {
    const pre = document.createElement('pre');
    pre.className = 'agent-file-preview-text';
    pre.textContent = data.text ?? '';
    modal.body.append(pre);
  }
  modal.overlay.hidden = false;
}

async function openFilePath(filePath) {
  if (!filePath) return;
  try {
    const raw = await ui.invoke(
      'file_preview',
      { session_id: view.sessionId, path: filePath },
      { timeoutMs: 30000 },
    );
    const data = JSON.parse(raw);
    if (data.kind === 'other') {
      await downloadFilePath(filePath);
      return;
    }
    showFilePreview(data);
  } catch (error) {
    showError(`打开文件失败：${error.message ?? error}`);
  }
}

async function downloadFilePath(filePath) {
  try {
    const raw = await ui.invoke(
      'file_download',
      { session_id: view.sessionId, path: filePath },
      { timeoutMs: 60000 },
    );
    const data = JSON.parse(raw);
    const binary = atob(data.base64 ?? '');
    const bytes = new Uint8Array(binary.length);
    for (let index = 0; index < binary.length; index += 1) {
      bytes[index] = binary.charCodeAt(index);
    }
    const blob = new Blob([bytes], {
      type: data.mime || 'application/octet-stream',
    });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = data.name || baseName(filePath);
    document.body.append(anchor);
    anchor.click();
    anchor.remove();
    setTimeout(() => URL.revokeObjectURL(url), 2000);
  } catch (error) {
    showError(`下载文件失败：${error.message ?? error}`);
  }
}

async function revealFilePath(filePath) {
  if (!view.revealSupported) return;
  try {
    await ui.invoke(
      'reveal_path',
      { session_id: view.sessionId, path: filePath },
      { timeoutMs: 15000 },
    );
  } catch (error) {
    showError(`定位文件失败：${error.message ?? error}`);
  }
}

function applyState(data) {
  const previousSession = view.sessionId;
  view.sessionId = data.session_id ?? null;
  if (previousSession && data.session_id && previousSession !== data.session_id) {
    view.childTabs = [];
    view.activeTab = 'main';
    view.childMessages.clear();
    view.childTitles.clear();
  }
  view.running = Boolean(data.running);
  view.workspace = data.workspace ?? '';
  view.model = data.model ?? '';
  view.baseUrl = data.base_url ?? '';
  view.apiKeySource = data.api_key ?? 'missing';
  view.revealSupported = Boolean(data.reveal_supported);
  view.usage = data.usage ?? null;
  if (Array.isArray(data.sessions)) view.sessions = data.sessions;
  if (Array.isArray(data.projects)) view.projects = data.projects;
  if (data.project !== undefined) view.project = data.project ?? null;
  if (data.selected_project) {
    view.selectedProject = data.selected_project;
  } else if (view.project) {
    view.selectedProject = view.project;
  }
  if (
    view.selectedProject &&
    !view.projects.some((project) => project.name === view.selectedProject)
  ) {
    view.selectedProject = view.projects[0]?.name ?? null;
  }
  if (!view.selectedProject && view.projects.length > 0) {
    view.selectedProject = view.projects[0].name;
  }
  updateChrome();
}

async function refreshSessions() {
  try {
    const raw = await ui.invoke('sessions_list', {}, { timeoutMs: 15000 });
    const data = JSON.parse(raw);
    if (Array.isArray(data.sessions)) {
      view.sessions = data.sessions;
      updateChrome();
    }
  } catch {
    // 状态刷新失败时保留上一次会话列表，不打断当前对话。
  }
}

async function refresh() {
  try {
    const raw = await ui.invoke('state', {}, { timeoutMs: 30000 });
    const data = JSON.parse(raw);
    applyState(data);
    view.stream = null;
    view.mainMessages = data.messages ?? [];
    if (view.activeTab === 'main') {
      renderMessages(view.mainMessages);
      resetTurnRailState();
      await loadTurnRail({ reset: true });
    } else {
      renderActiveChat();
    }
    updateChrome();
    await refreshHeaderData();
  } catch (error) {
    setText('status_text', `连接失败：${error.message ?? error}`);
    showError(`加载状态失败：${error.message ?? error}`);
  }
}

async function sendPrompt(prompt, { visible = true } = {}) {
  const text = String(prompt ?? '').trim();
  if (!text || view.running) return;
  view.running = true;
  view.stream = null;
  if (visible) appendUser(text);
  else appendStreamingContent(`执行 ${text}`, 'agent-compaction');
  updateChrome();
  try {
    const raw = await ui.invoke('chat', { prompt: text }, { timeoutMs: 30000 });
    const data = JSON.parse(raw);
    if (!view.sessionId && data.session_id) {
      view.sessionId = data.session_id;
      await refreshSessions();
    }
  } catch (error) {
    view.running = false;
    updateChrome();
    showError(`发送失败：${error.message ?? error}`);
  }
}

async function newSession() {
  if (view.running) return;
  try {
    const args = view.selectedProject ? { project: view.selectedProject } : {};
    await ui.invoke('session_new', args, { timeoutMs: 30000 });
    view.stream = null;
    view.usage = null;
    await refresh();
  } catch (error) {
    showError(`新建会话失败：${error.message ?? error}`);
  }
}

async function createProject() {
  const name = window.prompt('新建项目（工作空间下的文件夹名）');
  if (name === null) return;
  try {
    const raw = await ui.invoke('project_create', { name }, { timeoutMs: 15000 });
    const data = JSON.parse(raw);
    await refresh();
    if (data.project?.name) {
      view.selectedProject = data.project.name;
      renderSessions();
    }
  } catch (error) {
    showError(`新建项目失败：${error.message ?? error}`);
  }
}

async function deleteSession(session) {
  if (view.running) return;
  const title = session.title || '新会话';
  if (
    !window.confirm(
      `删除会话“${title}”？会永久删除会话日志，无法恢复。`,
    )
  ) {
    return;
  }
  try {
    await ui.invoke(
      'session_delete',
      { session_id: session.id },
      { timeoutMs: 30000 },
    );
    view.stream = null;
    await refresh();
  } catch (error) {
    showError(`删除会话失败：${error.message ?? error}`);
  }
}

async function switchSession(id) {
  if (view.running) return;
  try {
    await ui.invoke('session_switch', { session_id: id }, { timeoutMs: 30000 });
    view.stream = null;
    await refresh();
  } catch (error) {
    showError(`切换会话失败：${error.message ?? error}`);
  }
}

async function renameSession(session) {
  if (view.running) return;
  const title = window.prompt('重命名会话', session.title || '');
  if (title === null) return;
  try {
    await ui.invoke(
      'session_rename',
      { session_id: session.id, title },
      { timeoutMs: 15000 },
    );
    await refresh();
  } catch (error) {
    showError(`重命名会话失败：${error.message ?? error}`);
  }
}

async function toggleArchive(session) {
  if (view.running) return;
  try {
    await ui.invoke(
      session.archived ? 'session_unarchive' : 'session_archive',
      { session_id: session.id },
      { timeoutMs: 15000 },
    );
    await refresh();
  } catch (error) {
    showError(`归档操作失败：${error.message ?? error}`);
  }
}

async function cancelRun() {
  try {
    await ui.invoke('cancel', {}, { timeoutMs: 15000 });
  } catch (error) {
    showError(`停止失败：${error.message ?? error}`);
  }
}

function handleAgentEvent(params) {
  if (params.session_id && view.sessionId && params.session_id !== view.sessionId) return;
  const event = params.event ?? {};
  switch (event.type) {
    case 'text_delta': {
      const stream = ensureStreamingAssistant();
      if (!stream) return;
      stream.text += event.delta ?? '';
      stream.content.innerHTML = renderMarkdown(stream.text);
      scrollToBottom();
      break;
    }
    case 'reasoning_delta': {
      const stream = ensureStreamingAssistant();
      if (!stream) return;
      stream.reasoningText += event.delta ?? '';
      stream.reasoning.hidden = false;
      stream.reasoningBody.textContent = stream.reasoningText;
      scrollToBottom();
      break;
    }
    case 'model_done': {
      const stream = view.stream;
      if (stream && !stream.text) {
        const content = event.message?.content ?? '';
        if (content) {
          stream.text = content;
          stream.content.innerHTML = renderMarkdown(content);
        }
      }
      break;
    }
    case 'tool_call_finished':
      appendStreamingTool({ name: event.name, arguments: event.arguments });
      if (event.name === 'subagent') window.setTimeout(refreshHeaderData, 250);
      break;
    case 'refusal':
      appendStreamingContent(`模型拒绝：${event.text ?? ''}`, 'agent-error');
      break;
    case 'model_error':
    case 'error':
      view.running = false;
      updateChrome();
      showError(`错误：${event.message ?? '未知错误'}`);
      break;
    case 'cancelled':
      view.running = false;
      updateChrome();
      appendStreamingContent('已停止', 'agent-cancelled');
      break;
    case 'compaction':
      appendStreamingContent(
        `上下文已压缩：${event.summarized_messages ?? 0} 条消息，${event.tokens_before ?? 0} → ${event.tokens_after ?? 0} tokens`,
        'agent-compaction',
      );
      break;
    case 'usage':
      if (event.session_usage) {
        view.usage = event.session_usage;
        updateChrome();
      }
      break;
    default:
      break;
  }
}

function handleMessage(method, params) {
  if (method !== 'notifications/message') return;
  switch (params.type) {
    case 'agent_event':
      handleAgentEvent(params);
      break;
    case 'approval_request':
      if (!view.sessionId || params.session_id === view.sessionId) {
        appendApproval(params.request ?? {});
      }
      break;
    case 'approval_timeout':
      appendStreamingContent('审批超时，已按拒绝处理。', 'agent-compaction');
      break;
    case 'transcript': {
      if (params.session_id && view.sessionId && params.session_id !== view.sessionId) return;
      const previousSession = view.sessionId;
      view.stream = null;
      view.running = Boolean(params.running);
      if (params.session_id) view.sessionId = params.session_id;
      if (previousSession && params.session_id && previousSession !== params.session_id) {
        view.childTabs = [];
        view.activeTab = 'main';
        view.childMessages.clear();
        view.childTitles.clear();
      }
      if (params.usage) view.usage = params.usage;
      view.mainMessages = params.messages ?? [];
      updateChrome();
      if (view.activeTab === 'main') {
        renderMessages(view.mainMessages);
        resetTurnRailState();
        loadTurnRail({ reset: true });
      }
      refreshHeaderData();
      break;
    }
    case 'turn_done':
      if (params.session_id && view.sessionId && params.session_id !== view.sessionId) return;
      view.stream = null;
      view.running = false;
      if (params.usage) view.usage = params.usage;
      view.mainMessages = params.messages ?? [];
      updateChrome();
      if (view.activeTab === 'main') {
        renderMessages(view.mainMessages);
        loadTurnRail({ reset: false });
      } else {
        loadChildSession(view.activeTab);
      }
      refreshSessions();
      refreshHeaderData();
      break;
    case 'state':
      if (params.session_id && view.sessionId && params.session_id !== view.sessionId) return;
      view.running = Boolean(params.running);
      updateChrome();
      break;
    default:
      break;
  }
}

function bindEvents() {
  const send = byId('send_button');
  const input = promptInput();
  const newSessionButton = byId('new_session');
  const cancel = byId('cancel_button');
  const compact = byId('compact_button');
  const refreshButton = byId('refresh_button');

  const submit = () => {
    const value = input?.value ?? '';
    if (!value.trim() || view.running) return;
    if (input) input.value = '';
    autoSize(input);
    sendPrompt(value);
  };
  send?.addEventListener('click', submit);
  input?.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault();
      submit();
    }
  });
  input?.addEventListener('input', () => autoSize(input));
  newSessionButton?.addEventListener('click', newSession);
  compact?.addEventListener('click', () =>
    sendPrompt('/compact', { visible: false }),
  );
  cancel?.addEventListener('click', cancelRun);
  refreshButton?.addEventListener('click', refresh);
  const messagesScroll = byId('messages_scroll');
  let railFrame = null;
  messagesScroll?.addEventListener(
    'scroll',
    () => {
      if (typeof requestAnimationFrame !== 'function') {
        updateActiveTurn();
        return;
      }
      if (railFrame !== null) return;
      railFrame = requestAnimationFrame(() => {
        railFrame = null;
        updateActiveTurn();
      });
    },
    { passive: true },
  );
  window.addEventListener('resize', () => {
    positionTurnRail();
    updateActiveTurn();
  });
  if (typeof ResizeObserver === 'function' && messagesScroll) {
    const observer = new ResizeObserver(() => {
      positionTurnRail();
      updateActiveTurn();
    });
    observer.observe(messagesScroll);
  }
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape' && fileModal && !fileModal.overlay.hidden) {
      closeFileModal();
    }
  });
  messagesEl()?.addEventListener('click', async (event) => {
    const target = event.target instanceof Element ? event.target : null;
    const fileButton = target?.closest('.agent-file-name');
    if (fileButton) {
      event.preventDefault();
      openFilePath(fileButton.dataset.filePath);
      return;
    }
    const revealButton = target?.closest('.agent-file-reveal');
    if (revealButton) {
      event.preventDefault();
      event.stopPropagation();
      revealFilePath(revealButton.dataset.filePath);
      return;
    }
    const anchor = target?.closest('.agent-content a[href]');
    if (anchor) {
      const href = anchor.getAttribute('href') ?? '';
      if (!/^(https?:|mailto:|#)/i.test(href)) {
        event.preventDefault();
        openFilePath(href);
        return;
      }
    }
    const button = target?.closest('.md-copy');
    if (!button) return;
    const code = button.closest('.md-code-block')?.querySelector('pre code');
    if (!code) return;
    try {
      await navigator.clipboard.writeText(code.textContent ?? '');
      button.textContent = '已复制';
      setTimeout(() => {
        button.textContent = '复制';
      }, 1200);
    } catch {
      button.textContent = '复制失败';
      setTimeout(() => {
        button.textContent = '复制';
      }, 1200);
    }
  });
}

function autoSize(input) {
  if (!input) return;
  input.style.height = 'auto';
  input.style.height = `${Math.min(Math.max(input.scrollHeight, 64), 220)}px`;
}

ui.subscribe({
  onMessage: handleMessage,
  onReset: () => {
    refresh();
  },
});

bindEvents();
updateChrome();
refresh();
