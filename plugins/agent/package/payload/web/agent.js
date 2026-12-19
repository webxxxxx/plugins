import { pluginUI } from './plugin-ui.mjs';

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

function updateChrome() {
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
  setText('session_title', view.sessionId ? `会话 ${shortSession(view.sessionId)}` : '新会话');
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
  if (send) send.disabled = view.running;
  if (cancel) cancel.disabled = !view.running;
  if (compact) compact.disabled = view.running;
  renderSessions();
}

function renderSessions() {
  const list = sessionList();
  if (!list) return;
  list.replaceChildren();
  const row = document.createElement('div');
  row.className = 'agent-session-row active';
  const title = document.createElement('span');
  title.className = 'agent-session-title';
  title.textContent = view.sessionId ? '当前会话' : '新会话';
  const meta = document.createElement('span');
  meta.className = 'agent-session-meta';
  meta.textContent = view.sessionId ? shortSession(view.sessionId) : '发送第一条消息后创建';
  row.append(title, meta);
  list.append(row);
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
  node.textContent = escapeText(content);
  container.append(node);
  scrollToBottom();
}

function appendToolCard(container, call) {
  const details = document.createElement('details');
  details.className = 'agent-tool-card';
  const summary = document.createElement('summary');
  summary.textContent = `调用工具 ${call.name || '未知'}`;
  details.append(summary);
  const pre = document.createElement('pre');
  pre.textContent = typeof call.arguments === 'string'
    ? call.arguments
    : JSON.stringify(call.arguments ?? {}, null, 2);
  details.append(pre);
  container.append(details);
}

function appendToolResult(container, message) {
  const details = document.createElement('details');
  details.className = 'agent-tool-result';
  const summary = document.createElement('summary');
  summary.textContent = `工具结果 ${message.tool_call_id || ''}`;
  details.append(summary);
  const pre = document.createElement('pre');
  pre.textContent = escapeText(message.content);
  details.append(pre);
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
    content.textContent = escapeText(message.content);
    node.append(content);
  }
  for (const call of message.tool_calls ?? []) appendToolCard(node, call);
  container.append(node);
}

function renderMessages(messages) {
  clearMessages();
  const visible = (messages ?? []).filter((message) => message.role !== 'system');
  if (visible.length === 0) {
    appendEmpty();
    return;
  }
  for (const message of visible) {
    const container = messagesEl();
    if (!container) return;
    if (message.role === 'user') {
      appendUser(message.content);
      continue;
    }
    const wrapper = document.createElement('div');
    wrapper.className = 'agent-msg';
    if (message.role === 'assistant') {
      appendAssistantMessage(wrapper, message);
    } else if (message.role === 'tool') {
      appendToolResult(wrapper, message);
    } else {
      const content = document.createElement('div');
      content.className = 'agent-content';
      content.textContent = escapeText(message.content);
      wrapper.append(content);
    }
    container.append(wrapper);
  }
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
  view.stream = { node, reasoning, reasoningBody, content, text: '', reasoningText: '' };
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

function appendStreamingContent(text, className, extra) {
  const container = messagesEl();
  if (!container) return;
  const node = document.createElement('div');
  node.className = className;
  node.textContent = text;
  if (extra) Object.assign(node, extra);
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
  updateChrome();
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
    appendStreamingContent(`加载状态失败：${error.message ?? error}`, 'agent-error');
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
    await ui.invoke('chat', { prompt: text }, { timeoutMs: 30000 });
  } catch (error) {
    view.running = false;
    updateChrome();
    appendStreamingContent(`发送失败：${error.message ?? error}`, 'agent-error');
  }
}

async function newSession() {
  try {
    const raw = await ui.invoke('session_new', {}, { timeoutMs: 30000 });
    const data = JSON.parse(raw);
    view.sessionId = data.session_id ?? null;
    view.running = false;
    view.stream = null;
    view.usage = null;
    updateChrome();
    await refresh();
  } catch (error) {
    appendStreamingContent(`新建会话失败：${error.message ?? error}`, 'agent-error');
  }
}

async function cancelRun() {
  try {
    await ui.invoke('cancel', {}, { timeoutMs: 15000 });
  } catch (error) {
    appendStreamingContent(`停止失败：${error.message ?? error}`, 'agent-error');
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
      stream.content.textContent = stream.text;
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
      appendStreamingContent(`错误：${event.message ?? '未知错误'}`, 'agent-error');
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
    case 'turn_finished':
    case 'model_done':
    case 'turn_started':
    case 'model_started':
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
      if (!view.sessionId || params.session_id === view.sessionId) appendApproval(params.request ?? {});
      break;
    case 'approval_timeout':
      appendStreamingContent('审批超时，已按拒绝处理。', 'agent-compaction');
      break;
    case 'transcript':
      if (params.session_id && view.sessionId && params.session_id !== view.sessionId) return;
      view.stream = null;
      view.running = Boolean(params.running);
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
  compact?.addEventListener('click', () => sendPrompt('/compact', { visible: false }));
  cancel?.addEventListener('click', cancelRun);
  refreshButton?.addEventListener('click', refresh);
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
