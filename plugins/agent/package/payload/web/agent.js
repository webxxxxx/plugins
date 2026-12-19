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
  sessions: [],
  showArchived: false,
  stream: null,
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

function shortSession(id) {
  if (!id) return '未开始';
  const raw = String(id);
  return raw.length > 18 ? `${raw.slice(0, 9)}…${raw.slice(-6)}` : raw;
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

function updateChrome() {
  const active = view.sessions.find((session) => session.id === view.sessionId);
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
  setText('session_title', active?.title || (view.sessionId ? '会话' : '新会话'));
  setText(
    'status_text',
    view.running
      ? '运行中…'
      : view.apiKeySource === 'missing'
        ? '就绪 · 未配置 API Key'
        : '就绪',
  );
  const send = byId('send_button');
  const cancel = byId('cancel_button');
  const compact = byId('compact_button');
  const newSession = byId('new_session');
  if (send) send.disabled = view.running;
  if (cancel) cancel.disabled = !view.running;
  if (compact) compact.disabled = view.running;
  if (newSession) newSession.disabled = view.running;
  renderSessions();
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
  const visible = view.sessions.filter((session) => view.showArchived || !session.archived);
  if (visible.length === 0) {
    const empty = document.createElement('div');
    empty.className = 'agent-session-empty';
    empty.textContent = view.sessions.length === 0 ? '暂无会话' : '没有未归档会话';
    list.append(empty);
  }
  for (const session of visible) {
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
    );
    top.append(title, actions);
    const meta = document.createElement('span');
    meta.className = 'agent-session-meta';
    meta.textContent = session.running
      ? '运行中…'
      : session.archived
        ? `已归档 · ${shortSession(session.id)}`
        : shortSession(session.id);
    row.append(top, meta);
    row.addEventListener('click', () => {
      if (view.running) {
        showError('当前会话正在运行，请先停止或等待完成');
        return;
      }
      if (session.id !== view.sessionId) switchSession(session.id);
    });
    list.append(row);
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

function appendUser(content) {
  const container = messagesEl();
  if (!container) return;
  const node = document.createElement('div');
  node.className = 'agent-msg agent-user';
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
  if (name === 'Skill') {
    let skillName = '';
    try {
      const args =
        typeof call.arguments === 'string'
          ? JSON.parse(call.arguments)
          : call.arguments ?? {};
      skillName = args.name || '';
    } catch {
      skillName = '';
    }
    summary.textContent = skillName ? `加载技能 · ${skillName}` : '加载技能';
  } else {
    summary.textContent = `调用工具 ${name}`;
  }
  details.append(summary);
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

function appendAssistantMessage(container, message) {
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
  let rendered = 0;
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
      appendUser(message.content);
      flushContexts();
      rendered += 1;
      continue;
    }
    flushContexts();
    if (message.role === 'assistant') {
      for (const call of message.tool_calls ?? []) toolNames.set(call.id, call.name);
      const wrapper = document.createElement('div');
      wrapper.className = 'agent-msg';
      appendAssistantMessage(wrapper, message);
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

function applyState(data) {
  view.sessionId = data.session_id ?? null;
  view.running = Boolean(data.running);
  view.workspace = data.workspace ?? '';
  view.model = data.model ?? '';
  view.baseUrl = data.base_url ?? '';
  view.apiKeySource = data.api_key ?? 'missing';
  view.usage = data.usage ?? null;
  if (Array.isArray(data.sessions)) view.sessions = data.sessions;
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
    renderMessages(data.messages ?? []);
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
    await ui.invoke('session_new', {}, { timeoutMs: 30000 });
    view.stream = null;
    view.usage = null;
    await refresh();
  } catch (error) {
    showError(`新建会话失败：${error.message ?? error}`);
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
    case 'transcript':
      if (params.session_id && view.sessionId && params.session_id !== view.sessionId) return;
      view.stream = null;
      view.running = Boolean(params.running);
      if (params.session_id) view.sessionId = params.session_id;
      if (params.usage) view.usage = params.usage;
      updateChrome();
      renderMessages(params.messages ?? []);
      break;
    case 'turn_done':
      if (params.session_id && view.sessionId && params.session_id !== view.sessionId) return;
      view.stream = null;
      view.running = false;
      if (params.usage) view.usage = params.usage;
      updateChrome();
      renderMessages(params.messages ?? []);
      refreshSessions();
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
  messagesEl()?.addEventListener('click', async (event) => {
    const target = event.target instanceof Element ? event.target : null;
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
