// 面板扩展 iframe postMessage 消息桥协议 v1。
// 这里只做纯协议校验与消息构造，不访问 DOM，方便单测与后续面板复用。

export const PANEL_PROTOCOL_VERSION = 1;
export const PANEL_MAX_MESSAGE_CHARS = 16 * 1024;
export const PANEL_MAX_PROMPT_CHARS = 8000;
export const PANEL_MAX_TITLE_CHARS = 160;
export const PANEL_MAX_PATH_CHARS = 4096;
export const PANEL_MAX_NOTIFY_CHARS = 1000;
const PANEL_MAX_ATTACHMENTS = 8;
const PANEL_MAX_ATTACHMENT_BYTES = 20 * 1024 * 1024;
const PANEL_MAX_TOKEN_CHARS = 512;
const PANEL_MAX_TTL_SECS = 7 * 24 * 60 * 60;

const PANEL_MESSAGE_TYPES = new Set([
  'ready',
  'insertPrompt',
  'newSession',
  'openFile',
  'revealPath',
  'notify',
  'summary',
  'pin',
  'close',
]);

const PANEL_SCHEMAS = {
  ready: { fields: [], required: [], permission: null },
  close: { fields: [], required: [], permission: null },
  insertPrompt: {
    fields: ['text', 'send', 'attachments'],
    required: ['text'],
    permission: 'composer.insert',
  },
  newSession: {
    fields: ['text', 'title', 'attachments'],
    required: ['text'],
    permission: 'composer.insert',
  },
  openFile: { fields: ['path', 'workspace'], required: ['path'], permission: 'file.open' },
  revealPath: { fields: ['path', 'workspace'], required: ['path'], permission: 'file.reveal' },
  notify: { fields: ['message', 'level'], required: ['message'], permission: null },
  summary: { fields: ['items'], required: ['items'], permission: 'context.read' },
  pin: { fields: ['pinned'], required: ['pinned'], permission: null },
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

function validPanelAttachments(value) {
  if (value === undefined) return { ok: true, attachments: [] };
  if (!Array.isArray(value)) return { ok: false, error: 'attachments 必须是数组' };
  if (value.length > PANEL_MAX_ATTACHMENTS) {
    return { ok: false, error: `attachments 最多 ${PANEL_MAX_ATTACHMENTS} 个文件` };
  }
  for (const item of value) {
    if (
      !isObject(item) ||
      !validText(item.name, 255) ||
      typeof item.size !== 'number' ||
      !Number.isFinite(item.size) ||
      item.size < 0 ||
      item.size > PANEL_MAX_ATTACHMENT_BYTES ||
      typeof item.arrayBuffer !== 'function' ||
      (item.type !== undefined && typeof item.type !== 'string')
    ) {
      return {
        ok: false,
        error: `attachments 每项必须是 ≤20MB 的文件（最多 ${PANEL_MAX_ATTACHMENTS} 个）`,
      };
    }
  }
  return { ok: true, attachments: value };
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
    const attachments = validPanelAttachments(raw.attachments);
    if (!attachments.ok) return attachments;
    return {
      ok: true,
      message: {
        type: raw.type,
        text: raw.text,
        send: raw.send === true,
        ...(attachments.attachments.length ? { attachments: attachments.attachments } : {}),
      },
    };
  }
  if (raw.type === 'newSession') {
    if (!validText(raw.text, PANEL_MAX_PROMPT_CHARS)) {
      return { ok: false, error: 'newSession.text 必须为 1..8000 个非空字符' };
    }
    if (raw.title !== undefined) {
      if (
        typeof raw.title !== 'string' ||
        !validText(raw.title, PANEL_MAX_TITLE_CHARS) ||
        /[\u0000-\u001f\u007f]/.test(raw.title)
      ) {
        return { ok: false, error: 'newSession.title 必须为 1..160 个非空字符' };
      }
    }
    const attachments = validPanelAttachments(raw.attachments);
    if (!attachments.ok) return attachments;
    return {
      ok: true,
      message: {
        type: raw.type,
        text: raw.text,
        ...(raw.title === undefined ? {} : { title: raw.title.trim() }),
        ...(attachments.attachments.length ? { attachments: attachments.attachments } : {}),
      },
    };
  }
  if (raw.type === 'openFile' || raw.type === 'revealPath') {
    if (!validPath(raw.path)) {
      return { ok: false, error: `${raw.type}.path 必须为 1..4096 个合法路径字符` };
    }
    if (raw.workspace !== undefined && raw.workspace !== '' && !validPath(raw.workspace)) {
      return { ok: false, error: `${raw.type}.workspace 必须为 1..4096 个合法路径字符` };
    }
    const workspace = typeof raw.workspace === 'string' ? raw.workspace : '';
    return {
      ok: true,
      message: { type: raw.type, path: raw.path, ...(workspace ? { workspace } : {}) },
    };
  }
  if (raw.type === 'summary') {
    if (!Array.isArray(raw.items) || raw.items.length > 12) {
      return { ok: false, error: 'summary.items 必须是最多 12 项的数组' };
    }
    const items = [];
    for (const item of raw.items) {
      if (!isObject(item)) return { ok: false, error: 'summary.items 项必须是对象' };
      const allowedItemKeys = ['id', 'label', 'count', 'tone', 'icon', 'title', 'action'];
      for (const key of Object.keys(item)) {
        if (!allowedItemKeys.includes(key)) {
          return { ok: false, error: `summary.items 项包含未知字段：${key}` };
        }
      }
      if (!validText(item.id, 64) || !/^[a-z0-9][a-z0-9_-]*$/.test(item.id)) {
        return { ok: false, error: 'summary.items[].id 必须是 slug' };
      }
      const label = item.label ?? '';
      if (typeof label !== 'string' || label.length > 64) {
        return { ok: false, error: 'summary.items[].label 必须是 0..64 个字符' };
      }
      const title = item.title ?? '';
      if (typeof title !== 'string' || charLength(title) > 200) {
        return { ok: false, error: 'summary.items[].title 必须是 0..200 个字符' };
      }
      const tone = item.tone ?? 'gray';
      if (!['green', 'red', 'amber', 'purple', 'blue', 'cyan', 'gray'].includes(tone)) {
        return { ok: false, error: 'summary.items[].tone 不合法' };
      }
      const icon = item.icon ?? '';
      if (typeof icon !== 'string' || icon.length > 32) {
        return { ok: false, error: 'summary.items[].icon 必须是 0..32 个字符' };
      }
      const count = item.count;
      if (
        count !== undefined &&
        (!Number.isInteger(count) || count < 0 || count > 999_999)
      ) {
        return { ok: false, error: 'summary.items[].count 必须是 0..999999 的整数' };
      }
      let action = null;
      if (item.action !== undefined && item.action !== null) {
        const rawAction = item.action;
        if (!isObject(rawAction)) {
          return { ok: false, error: 'summary.items[].action 必须是对象' };
        }
        if (rawAction.type === 'open') {
          for (const key of Object.keys(rawAction)) {
            if (!['type', 'view'].includes(key)) {
              return { ok: false, error: `summary action 包含未知字段：${key}` };
            }
          }
          if (
            rawAction.view !== undefined &&
            (typeof rawAction.view !== 'string' || rawAction.view.length === 0 || rawAction.view.length > 64)
          ) {
            return { ok: false, error: 'summary action view 必须是 1..64 个字符' };
          }
          action = { type: 'open', ...(rawAction.view ? { view: rawAction.view } : {}) };
        } else if (rawAction.type === 'filter') {
          for (const key of Object.keys(rawAction)) {
            if (!['type', 'filter', 'label'].includes(key)) {
              return { ok: false, error: `summary action 包含未知字段：${key}` };
            }
          }
          if (
            !['all', 'open', 'triage', 'takeable', 'claimed', 'blocked', 'closed'].includes(
              rawAction.filter,
            )
          ) {
            return { ok: false, error: 'summary action filter 不合法' };
          }
          const filterLabel = rawAction.label ?? '';
          if (typeof filterLabel !== 'string' || filterLabel.length > 100) {
            return { ok: false, error: 'summary action label 必须是 0..100 个字符' };
          }
          action = { type: 'filter', filter: rawAction.filter, label: filterLabel };
        } else if (rawAction.type === 'insertPrompt' || rawAction.type === 'newSession') {
          const allowedActionKeys =
            rawAction.type === 'newSession'
              ? ['type', 'text', 'title']
              : ['type', 'text'];
          for (const key of Object.keys(rawAction)) {
            if (!allowedActionKeys.includes(key)) {
              return { ok: false, error: `summary action 包含未知字段：${key}` };
            }
          }
          if (!validText(rawAction.text, PANEL_MAX_PROMPT_CHARS)) {
            return { ok: false, error: 'summary action text 必须是 1..8000 个非空字符' };
          }
          if (
            rawAction.title !== undefined &&
            (typeof rawAction.title !== 'string' ||
              !validText(rawAction.title, PANEL_MAX_TITLE_CHARS) ||
              /[\u0000-\u001f\u007f]/.test(rawAction.title))
          ) {
            return { ok: false, error: 'summary action title 必须是 1..160 个非空字符' };
          }
          action = {
            type: rawAction.type,
            text: rawAction.text,
            ...(rawAction.title === undefined ? {} : { title: rawAction.title.trim() }),
          };
        } else {
          return { ok: false, error: 'summary action type 不合法' };
        }
      }
      items.push({
        id: item.id,
        label,
        title,
        tone,
        icon,
        ...(count === undefined ? {} : { count }),
        ...(action ? { action } : {}),
      });
    }
    return { ok: true, message: { type: 'summary', items } };
  }
  if (raw.type === 'pin') {
    if (typeof raw.pinned !== 'boolean') {
      return { ok: false, error: 'pin.pinned 必须是布尔值' };
    }
    return { ok: true, message: { type: 'pin', pinned: raw.pinned } };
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
    const filter =
      snapshot.filter &&
      ['all', 'open', 'triage', 'takeable', 'claimed', 'blocked', 'closed'].includes(
        snapshot.filter.group,
      ) &&
      typeof snapshot.filter.label === 'string'
        ? { group: snapshot.filter.group, label: snapshot.filter.label.slice(0, 100) }
        : undefined;
    return {
      source: 'agent-host',
      version: PANEL_PROTOCOL_VERSION,
      type: 'init',
      sessionId: canReadContext ? (snapshot.sessionId ?? null) : null,
      workspace: canReadContext ? String(snapshot.workspace ?? '') : '',
      theme,
      locale,
      pinned: snapshot.pinned === true,
      ...(filter ? { filter } : {}),
      ...(typeof snapshot.view === 'string' && snapshot.view
        ? { view: snapshot.view.slice(0, 64) }
        : {}),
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
