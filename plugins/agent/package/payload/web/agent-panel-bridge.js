// 面板扩展 iframe postMessage 消息桥协议 v1。
// 这里只做纯协议校验与消息构造，不访问 DOM，方便单测与后续面板复用。

export const PANEL_PROTOCOL_VERSION = 1;
export const PANEL_MAX_MESSAGE_CHARS = 16 * 1024;
export const PANEL_MAX_PROMPT_CHARS = 8000;
export const PANEL_MAX_PATH_CHARS = 4096;
export const PANEL_MAX_NOTIFY_CHARS = 1000;
const PANEL_MAX_TOKEN_CHARS = 512;
const PANEL_MAX_TTL_SECS = 7 * 24 * 60 * 60;

const PANEL_MESSAGE_TYPES = new Set([
  'ready',
  'insertPrompt',
  'newSession',
  'openFile',
  'revealPath',
  'notify',
  'close',
]);

const PANEL_SCHEMAS = {
  ready: { fields: [], required: [], permission: null },
  close: { fields: [], required: [], permission: null },
  insertPrompt: {
    fields: ['text', 'send'],
    required: ['text'],
    permission: 'composer.insert',
  },
  newSession: {
    fields: ['text'],
    required: ['text'],
    permission: 'composer.insert',
  },
  openFile: { fields: ['path'], required: ['path'], permission: 'file.open' },
  revealPath: { fields: ['path'], required: ['path'], permission: 'file.reveal' },
  notify: { fields: ['message', 'level'], required: ['message'], permission: null },
};

const ENVELOPE_KEYS = ['source', 'version', 'type'];

function isObject(value) {
  return Boolean(value) && typeof value === 'object' && !Array.isArray(value);
}

function charLength(value) {
  return [...String(value)].length;
}

function validText(value, max) {
  return (
    typeof value === 'string' &&
    value.trim().length > 0 &&
    charLength(value) <= max &&
    !value.includes('\u0000')
  );
}

function validPath(value) {
  return (
    validText(value, PANEL_MAX_PATH_CHARS) &&
    !/[\u0000-\u001f\u007f]/.test(value)
  );
}

/**
 * 校验面板发给 Agent 的消息。
 * @returns {{ok: true, message: object} | {ok: false, error: string}}
 */
export function validatePanelMessage(raw, permissions = []) {
  if (!isObject(raw)) return { ok: false, error: '面板消息必须是对象' };
  let serialized = '';
  try {
    serialized = JSON.stringify(raw);
  } catch {
    return { ok: false, error: '面板消息无法序列化' };
  }
  if (serialized.length > PANEL_MAX_MESSAGE_CHARS) {
    return { ok: false, error: '面板消息超过大小限制' };
  }
  if (raw.source !== 'agent-panel') {
    return { ok: false, error: '面板消息来源标识无效' };
  }
  if (raw.version !== PANEL_PROTOCOL_VERSION) {
    return { ok: false, error: `不支持的协议版本：${String(raw.version ?? '')}` };
  }
  if (typeof raw.type !== 'string' || !PANEL_MESSAGE_TYPES.has(raw.type)) {
    return { ok: false, error: `未知消息类型：${String(raw.type ?? '')}` };
  }
  const schema = PANEL_SCHEMAS[raw.type];
  const allowed = new Set([...ENVELOPE_KEYS, ...schema.fields]);
  for (const key of Object.keys(raw)) {
    if (!allowed.has(key)) return { ok: false, error: `消息包含未知字段：${key}` };
  }
  for (const key of schema.required) {
    if (!(key in raw)) return { ok: false, error: `消息缺少字段：${key}` };
  }
  const requiredPermission = schema.permission;
  if (
    requiredPermission &&
    !(Array.isArray(permissions) ? permissions : []).includes(requiredPermission)
  ) {
    return { ok: false, error: `缺少权限：${requiredPermission}` };
  }
  if (raw.type === 'insertPrompt') {
    if (!validText(raw.text, PANEL_MAX_PROMPT_CHARS)) {
      return { ok: false, error: 'insertPrompt.text 必须为 1..8000 个非空字符' };
    }
    if (raw.send !== undefined && typeof raw.send !== 'boolean') {
      return { ok: false, error: 'insertPrompt.send 必须是布尔值' };
    }
    return {
      ok: true,
      message: { type: raw.type, text: raw.text, send: raw.send === true },
    };
  }
  if (raw.type === 'newSession') {
    if (!validText(raw.text, PANEL_MAX_PROMPT_CHARS)) {
      return { ok: false, error: 'newSession.text 必须为 1..8000 个非空字符' };
    }
    return { ok: true, message: { type: raw.type, text: raw.text } };
  }
  if (raw.type === 'openFile' || raw.type === 'revealPath') {
    if (!validPath(raw.path)) {
      return { ok: false, error: `${raw.type}.path 必须为 1..4096 个合法路径字符` };
    }
    return { ok: true, message: { type: raw.type, path: raw.path } };
  }
  if (raw.type === 'notify') {
    if (!validText(raw.message, PANEL_MAX_NOTIFY_CHARS)) {
      return { ok: false, error: 'notify.message 必须为 1..1000 个非空字符' };
    }
    const level = raw.level ?? 'info';
    if (!['info', 'success', 'warning', 'error'].includes(level)) {
      return { ok: false, error: 'notify.level 不合法' };
    }
    return {
      ok: true,
      message: { type: raw.type, message: raw.message, level },
    };
  }
  return { ok: true, message: { type: raw.type } };
}

/** 构造 Agent → 面板的消息；没有 context.read 权限时不发送会话/工作区。 */
export function buildPanelMessage(type, snapshot = {}, permissions = []) {
  if (!['init', 'theme', 'context'].includes(type)) {
    throw new Error(`未知宿主消息类型：${type}`);
  }
  const allowed = Array.isArray(permissions) ? permissions : [];
  const canReadContext = allowed.includes('context.read');
  const theme = snapshot.theme === 'dark' ? 'dark' : 'light';
  const locale = String(snapshot.locale || 'zh-CN');
  if (type === 'init') {
    return {
      source: 'agent-host',
      version: PANEL_PROTOCOL_VERSION,
      type: 'init',
      sessionId: canReadContext ? (snapshot.sessionId ?? null) : null,
      workspace: canReadContext ? String(snapshot.workspace ?? '') : '',
      theme,
      locale,
    };
  }
  if (type === 'theme') {
    return {
      source: 'agent-host',
      version: PANEL_PROTOCOL_VERSION,
      type: 'theme',
      theme,
      locale,
    };
  }
  return {
    source: 'agent-host',
    version: PANEL_PROTOCOL_VERSION,
    type: 'context',
    sessionId: canReadContext ? (snapshot.sessionId ?? null) : null,
    workspace: canReadContext ? String(snapshot.workspace ?? '') : '',
  };
}

/**
 * 校验来源插件 ui-token 响应：仅接受当前插件、同源、token 段匹配的 URL。
 */
export function validatePanelToken(data, pluginId, locationHref = 'http://localhost/') {
  if (typeof pluginId !== 'string' || !/^[a-z0-9][a-z0-9_-]*$/.test(pluginId)) {
    throw new Error('面板来源插件 id 非法');
  }
  if (!isObject(data)) throw new Error('ui-token 响应无效');
  const token = typeof data.token === 'string' ? data.token : '';
  if (!token || charLength(token) > PANEL_MAX_TOKEN_CHARS) {
    throw new Error('ui-token 令牌无效');
  }
  const rawUrl = typeof data.url === 'string' ? data.url : '';
  if (!rawUrl || rawUrl.startsWith('//') || /^[a-z][a-z0-9+.-]*:/i.test(rawUrl)) {
    throw new Error('ui-token 地址必须是同源相对路径');
  }
  const base = new URL(locationHref);
  const resolved = new URL(rawUrl, base);
  if (resolved.origin !== base.origin) {
    throw new Error('ui-token 地址与宿主不同源');
  }
  if (resolved.search || resolved.hash || resolved.username || resolved.password) {
    throw new Error('ui-token 地址不能携带查询参数或凭据');
  }
  const segments = resolved.pathname.split('/').filter(Boolean);
  if (
    segments.length < 3 ||
    segments[0] !== 'plugin-ui' ||
    decodeURIComponent(segments[1]) !== pluginId ||
    decodeURIComponent(segments[2]) !== token
  ) {
    throw new Error('ui-token 地址与来源插件或令牌不匹配');
  }
  const expiresIn = Number(data.expiresIn);
  if (!Number.isFinite(expiresIn) || expiresIn <= 0 || expiresIn > PANEL_MAX_TTL_SECS) {
    throw new Error('ui-token 有效期无效或已过期');
  }
  return {
    baseUrl: resolved.href.endsWith('/') ? resolved.href : `${resolved.href}/`,
    token,
    expiresIn: Math.floor(expiresIn),
  };
}

/** 解析面板入口并确保它不会逃出该插件带令牌的 web 根。 */
export function resolvePanelEntryUrl(entry, tokenBaseUrl) {
  if (typeof entry !== 'string' || !entry || entry.startsWith('/')) {
    throw new Error('面板入口必须是相对 web 根路径');
  }
  const base = new URL(tokenBaseUrl);
  const resolved = new URL(entry, base);
  if (resolved.origin !== base.origin || !resolved.pathname.startsWith(base.pathname)) {
    throw new Error('面板入口逃出了来源插件 web 根');
  }
  return resolved.href;
}

/** 面板入口挂载位置；未知/缺失回退 topbar。 */
export function panelPlacement(value) {
  return ['topbar', 'sidebar', 'drawer', 'composer'].includes(value) ? value : 'topbar';
}
