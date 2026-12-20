// 设置页的“扩展”列表：通用渲染，不认识具体 panel/content/interactive。
// 插件自己的配置仍归来源插件/扩展自己的 UI，这里只提供启用开关与入口。

const STATUS_LABELS = {
  active: '已启用',
  disabled: '已停用',
  'plugin-disabled': '来源插件已停用',
  missing: '来源缺失',
  incompatible: '不兼容',
};

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
}

function sourceText(extension) {
  const source = extension.source || {};
  const version = source.version ? ` v${source.version}` : '';
  if (source.kind === 'builtin') return `内置${version}`;
  return `插件 ${source.pluginId || extension.pluginId}${version}`;
}

function permissionText(extension) {
  const permissions = Array.isArray(extension.permissions) ? extension.permissions : [];
  return permissions.length ? `权限：${permissions.join('、')}` : '权限：无';
}

function renderHeader(actions) {
  const head = el('div', 'agent-settings-tab-head');
  const text = el('div');
  text.append(el('h3', null, '扩展'));
  text.append(
    el(
      'p',
      null,
      '扩展由来源插件声明，启用状态保存在 Agent 这里；模型、MCP、预设与项目仍在各自设置页管理，插件配置归来源插件自己。',
    ),
  );
  const actionWrap = el('div', 'agent-settings-actions');
  const refresh = el('button', 'agent-ext-refresh', actions.loading ? '刷新中…' : '刷新');
  refresh.type = 'button';
  refresh.disabled = Boolean(actions.loading);
  refresh.title = '重新发现插件扩展声明';
  refresh.setAttribute('aria-label', '刷新扩展列表');
  refresh.addEventListener('click', () => actions.onRefresh?.());
  actionWrap.append(refresh);
  head.append(text, actionWrap);
  return head;
}

function renderCard(extension, actions) {
  const card = el('article', 'agent-ext-card');
  const info = el('div', 'agent-ext-info');
  const titleRow = el('div', 'agent-ext-title-row');
  const title = el('span', 'agent-ext-title', extension.title || extension.id);
  const id = el('code', 'agent-ext-id', extension.id);
  titleRow.append(title, id);
  const status = el(
    'span',
    `agent-ext-status is-${extension.status || 'unknown'}`,
    STATUS_LABELS[extension.status] || extension.status || '未知状态',
  );
  if (extension.reason) status.title = extension.reason;
  titleRow.append(status);
  info.append(titleRow);
  if (extension.description) {
    info.append(el('div', 'agent-ext-desc', extension.description));
  }
  const meta = el('div', 'agent-ext-meta');
  meta.textContent = `${sourceText(extension)} · ${extension.typeLabel || extension.type || '未知类型'} · ${permissionText(extension)}`;
  info.append(meta);
  if (extension.reason) {
    info.append(el('div', 'agent-ext-reason', extension.reason));
  }
  const actionsRow = el('div', 'agent-ext-actions');
  if (extension.source?.kind === 'plugin' && extension.configurable) {
    const open = el('button', 'agent-ext-open', '打开来源插件');
    open.type = 'button';
    open.title = '在来源插件自己的页面中配置（不在 Agent 设置里重复）';
    open.setAttribute('aria-label', `打开来源插件 ${extension.source.pluginId}`);
    open.addEventListener('click', () => actions.onOpenSource?.(extension));
    actionsRow.append(open);
  }
  const toggle = el('button', `agent-ext-switch${extension.enabled ? ' on' : ''}`);
  toggle.type = 'button';
  toggle.setAttribute('role', 'switch');
  toggle.setAttribute('aria-checked', String(Boolean(extension.enabled)));
  toggle.setAttribute('aria-label', `${extension.enabled ? '停用' : '启用'}扩展 ${extension.title || extension.id}`);
  toggle.title = extension.enabled ? '点击停用扩展' : '点击启用扩展';
  const unavailable = extension.status === 'missing' || extension.status === 'incompatible';
  toggle.disabled = Boolean(actions.busyId) || unavailable;
  toggle.addEventListener('click', () => {
    if (toggle.disabled) return;
    actions.onToggle?.(extension, !extension.enabled);
  });
  actionsRow.append(toggle);
  card.append(info, actionsRow);
  return card;
}

/**
 * 渲染扩展设置页。
 * @param {HTMLElement} container
 * @param {{ data: object, loading?: boolean, error?: string, busyId?: string|null,
 *   onRefresh?: () => void, onToggle?: (extension: object, enabled: boolean) => void,
 *   onOpenSource?: (extension: object) => void }} options
 */
export function renderExtensionSettings(container, options = {}) {
  if (!container) return;
  const data = options.data || { types: [], extensions: [], warnings: [] };
  const actions = {
    loading: Boolean(options.loading),
    busyId: options.busyId || null,
    onRefresh: options.onRefresh,
    onToggle: options.onToggle,
    onOpenSource: options.onOpenSource,
  };
  container.replaceChildren();
  container.append(renderHeader(actions));
  if (options.error) {
    container.append(el('div', 'agent-settings-error', options.error));
  }
  if (options.loading && !data.loaded) {
    const status = el('div', 'agent-settings-empty', '正在读取扩展…');
    status.setAttribute('role', 'status');
    container.append(status);
    return;
  }
  const warnings = Array.isArray(data.warnings) ? data.warnings : [];
  if (warnings.length) {
    const warningBox = el('div', 'agent-ext-warning');
    warningBox.append(el('strong', null, '部分扩展声明被忽略：'));
    const list = el('ul');
    for (const warning of warnings) list.append(el('li', null, warning));
    warningBox.append(list);
    container.append(warningBox);
  }
  const extensions = Array.isArray(data.extensions) ? data.extensions : [];
  if (extensions.length === 0) {
    container.append(
      el(
        'div',
        'agent-settings-empty',
        '还没有可用的 Agent 扩展。安装声明了扩展的插件后，会出现在这里。',
      ),
    );
    return;
  }
  const list = el('div', 'agent-ext-list');
  for (const extension of extensions) list.append(renderCard(extension, actions));
  container.append(list);
}
