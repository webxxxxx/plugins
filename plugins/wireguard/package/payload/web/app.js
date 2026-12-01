import { pluginUI } from './plugin-ui.mjs';

const ui = pluginUI();
const $ = (id) => document.getElementById(id);

let settingsDirty = false;
let currentConfig = '';
let currentPeerName = '';
let toastTimer = 0;
let firstLoad = true;

async function call(name, args = {}, timeoutMs = 30000) {
  const text = await ui.invoke(name, args, { timeoutMs });
  try {
    return JSON.parse(text);
  } catch {
    return text;
  }
}

function toast(message, kind = 'ok') {
  const el = $('toast');
  el.textContent = message;
  el.dataset.kind = kind;
  el.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {
    el.hidden = true;
  }, kind === 'error' ? 6000 : 3000);
}

// 插件页可能被宿主套在 iframe 里，或跑在不被视作安全上下文的地址上，
// navigator.clipboard 会直接拒绝。先用同步的 execCommand 保住用户手势，
// 失败后再退到 Clipboard API。
function legacyCopy(text) {
  if (typeof document.execCommand !== 'function') return false;
  const active = document.activeElement;
  const selection = document.getSelection();
  const previous = selection && selection.rangeCount ? selection.getRangeAt(0) : null;
  const area = document.createElement('textarea');
  area.value = text;
  area.setAttribute('readonly', '');
  area.setAttribute('aria-hidden', 'true');
  area.style.cssText = 'position:fixed;top:0;left:0;width:1px;height:1px;padding:0;border:0;opacity:0;';
  document.body.append(area);
  area.focus({ preventScroll: true });
  area.select();
  area.setSelectionRange(0, text.length);
  let copied = false;
  try {
    copied = document.execCommand('copy');
  } catch {
    copied = false;
  }
  area.remove();
  if (previous && selection) {
    try {
      selection.removeAllRanges();
      selection.addRange(previous);
    } catch {}
  }
  if (active instanceof HTMLElement && active.isConnected) {
    active.focus({ preventScroll: true });
  }
  return copied;
}

async function copyText(text) {
  if (!text) return false;
  if (legacyCopy(text)) return true;
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {}
  return false;
}

async function copyWithToast(text, message) {
  const ok = await copyText(text);
  toast(ok ? message : '复制失败，请长按文本手动复制', ok ? 'ok' : 'error');
  return ok;
}

function setBusy(busy) {
  for (const id of ['save', 'add', 'refresh']) $(id).disabled = busy;
}

function setSaveState(text, dirty = false) {
  const el = $('settings-state');
  el.textContent = text;
  el.classList.toggle('dirty', dirty);
}

function implLabel(impl) {
  if (impl === 'kernel') return '内核模块';
  if (impl === 'userspace') return 'gotatun';
  return '后端未知';
}

function statusPill(status) {
  const pill = $('status-pill');
  const dot = $('status-dot');
  const text = $('status-text');
  const show = (kind, message) => {
    pill.dataset.kind = kind;
    dot.className = `dot ${kind}`;
    text.textContent = message;
  };
  if (!status || !status.interface_up) {
    show('bad', status?.last_error ? `接口未运行：${status.last_error}` : '接口未运行');
    return;
  }
  if (!status.guardian) {
    show('warn', status?.last_error ? `接口在，看守循环未运行：${status.last_error}` : '接口在，看守循环未运行');
    return;
  }
  show('ok', `运行中 · ${status.active_peers} 个活动 peer · ${implLabel(status.impl)}`);
}

function allowedMode(value) {
  const normalized = String(value || '').replace(/\s+/g, '');
  if (normalized === '0.0.0.0/0,::/0' || normalized === '0.0.0.0/0,0:0:0:0:0:0:0:0/0') {
    return 'all';
  }
  return 'custom';
}

function syncAllowedMode() {
  const mode = $('allowed_ips_mode').value;
  const input = $('allowed_ips');
  if (mode === 'all') {
    input.value = '0.0.0.0/0,::/0';
    input.disabled = true;
  } else {
    input.disabled = false;
  }
}

function fillSettings(s) {
  $('lan_interface').value = s.lan_interface || '';
  $('port').value = s.port ?? '';
  $('network').value = s.network || '';
  $('address').value = s.address || '';
  $('mtu').value = s.mtu ?? '';
  $('table').value = s.table ?? '';
  $('endpoint').value = s.endpoint || '';
  $('dns').value = s.dns || '';
  $('keepalive').value = s.keepalive ?? 25;
  $('allowed_ips_mode').value = allowedMode(s.allowed_ips);
  $('allowed_ips').value = s.allowed_ips || '';
  syncAllowedMode();
  setSaveState('已同步');
}

function readSettings() {
  const number = (id) => {
    const value = Number.parseInt($(id).value, 10);
    return Number.isFinite(value) ? value : NaN;
  };
  const body = {
    lan_interface: $('lan_interface').value.trim(),
    port: number('port'),
    network: $('network').value.trim(),
    address: $('address').value.trim(),
    mtu: number('mtu'),
    table: number('table'),
    endpoint: $('endpoint').value.trim(),
    dns: $('dns').value.trim(),
    allowed_ips: $('allowed_ips_mode').value === 'all'
      ? '0.0.0.0/0,::/0'
      : $('allowed_ips').value.trim().replace(/\s+/g, ''),
    keepalive: number('keepalive'),
  };
  for (const [key, value] of Object.entries(body)) {
    if (value === '' && ['dns', 'endpoint'].includes(key)) continue;
    if (typeof value === 'number' && Number.isNaN(value)) {
      toast(`${key} 需要填数字`, 'error');
      return null;
    }
    if (typeof value === 'string' && !value) {
      toast(`${key} 不能为空`, 'error');
      return null;
    }
  }
  if (!body.allowed_ips) {
    toast('AllowedIPs 不能为空', 'error');
    return null;
  }
  return body;
}

function endpointWarning(s) {
  const warn = $('endpoint-warning');
  const endpoint = s.settings?.endpoint || '';
  warn.hidden = Boolean(endpoint);
}

function renderPeers(peers) {
  const body = $('peers');
  body.replaceChildren();
  const badge = $('peer-count');
  badge.textContent = String(peers.length);
  badge.hidden = peers.length === 0;
  if (!peers.length) {
    const empty = document.createElement('div');
    empty.className = 'empty';
    const title = document.createElement('strong');
    title.textContent = '还没有 Peer';
    const hint = document.createElement('span');
    hint.textContent = '在上面给新设备起个名字，添加后会立即生成二维码。';
    empty.append(title, hint);
    body.append(empty);
    return;
  }
  for (const peer of peers) {
    const name = peer.name || `peer ${peer.id}`;
    const card = document.createElement('article');
    card.className = 'peer';

    const avatar = document.createElement('span');
    avatar.className = 'peer-avatar';
    avatar.setAttribute('aria-hidden', 'true');
    avatar.textContent = Array.from(name)[0] || '·';
    card.append(avatar);

    const main = document.createElement('div');
    main.className = 'peer-main';
    const title = document.createElement('div');
    title.className = 'peer-name';
    title.textContent = name;
    title.title = name;
    const meta = document.createElement('div');
    meta.className = 'peer-meta';
    const address = document.createElement('code');
    address.className = 'peer-address';
    address.textContent = peer.address || '—';
    const pub = document.createElement('span');
    pub.className = 'peer-key';
    pub.textContent = peer.public_key ? `公钥 ${peer.public_key}` : '';
    pub.title = peer.public_key || '';
    meta.append(address, pub);
    main.append(title, meta);
    card.append(main);

    const actions = document.createElement('div');
    actions.className = 'peer-actions';
    const show = document.createElement('button');
    show.type = 'button';
    show.className = 'btn ghost small';
    show.textContent = '二维码';
    show.dataset.action = 'config';
    show.dataset.id = String(peer.id);
    show.dataset.name = name;
    const remove = document.createElement('button');
    remove.type = 'button';
    remove.className = 'icon-btn danger';
    remove.title = `删除 ${name}`;
    remove.setAttribute('aria-label', `删除 ${name}`);
    remove.innerHTML = '<svg viewBox="0 0 24 24" fill="none" aria-hidden="true"><path d="M5 7h14M10 7V5h4v2M8 7l.7 12h6.6L16 7M10.5 10.5v5M13.5 10.5v5" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>';
    remove.dataset.action = 'remove';
    remove.dataset.id = String(peer.id);
    remove.dataset.name = name;
    actions.append(show, remove);
    card.append(actions);

    body.append(card);
  }
}

function showConfig(name, config) {
  currentConfig = config;
  currentPeerName = name;
  $('dialog-title').textContent = `${name} 的客户端配置`;
  $('dialog-sub').textContent = '用 WireGuard 客户端扫下面的二维码，或复制 / 下载配置。';
  $('config-text').textContent = config;

  const box = $('qr');
  box.replaceChildren();
  try {
    const qr = qrcode(0, 'M');
    qr.addData(config);
    qr.make();
    const holder = document.createElement('div');
    holder.innerHTML = qr.createSvgTag(4, 4);
    box.append(...holder.childNodes);
  } catch (error) {
    const p = document.createElement('p');
    p.className = 'muted';
    p.textContent = `二维码生成失败：${error.message}`;
    box.append(p);
  }
  const dialog = $('peer-dialog');
  if (dialog.open) dialog.close();
  dialog.showModal();
}

async function openPeer(id, name) {
  try {
    const config = await call('peer_config', { peer_id: Number(id) });
    if (typeof config !== 'string' || !config.trim()) {
      throw new Error('配置为空');
    }
    showConfig(name, config);
  } catch (error) {
    toast(`读取配置失败：${error.message}`, 'error');
  }
}

let confirmResolver = null;
function askRemove(name) {
  const text = $('confirm-text');
  const strong = document.createElement('strong');
  strong.textContent = name;
  text.replaceChildren(
    document.createTextNode('删除 peer '),
    strong,
    document.createTextNode(' 后，这台客户端会立即断开，且不能恢复。'),
  );
  $('confirm-dialog').showModal();
  return new Promise((resolve) => {
    confirmResolver = resolve;
  });
}
function settleConfirm(value) {
  const resolve = confirmResolver;
  confirmResolver = null;
  if ($('confirm-dialog').open) $('confirm-dialog').close();
  if (resolve) resolve(value);
}

async function removePeer(id, name) {
  if (!(await askRemove(name))) return;
  setBusy(true);
  try {
    await call('remove_peer', { peer_id: Number(id) });
    toast('已删除');
    await refresh();
  } catch (error) {
    toast(`删除失败：${error.message}`, 'error');
  } finally {
    setBusy(false);
  }
}

async function refresh() {
  try {
    const state = await call('state');
    if (!state || typeof state !== 'object') throw new Error('返回格式不对');
    const peers = Array.isArray(state.peers) ? state.peers : [];
    statusPill(state.status);
    $('stat-iface').textContent = state.status?.interface_up ? 'wg0' : '未运行';
    $('stat-port').textContent = state.settings?.port ? `${state.settings.port} / UDP` : '—';
    $('stat-peers').textContent = `${state.status?.active_peers ?? 0} / ${peers.length}`;
    $('stat-pub').textContent = state.server_public_key || '尚未生成';
    $('stat-pub').title = state.server_public_key || '';
    endpointWarning(state);
    if (!settingsDirty) {
      fillSettings(state.settings || {});
      if (firstLoad) settingsDirty = false;
    }
    renderPeers(peers);
    firstLoad = false;
  } catch (error) {
    $('status-pill').dataset.kind = 'bad';
    $('status-dot').className = 'dot bad';
    $('status-text').textContent = '读取失败';
    if (firstLoad) toast(`读取设置失败：${error.message}`, 'error');
    firstLoad = false;
  }
}

$('settings-form').addEventListener('input', () => {
  settingsDirty = true;
  setSaveState('有未保存的更改', true);
});
$('allowed_ips_mode').addEventListener('change', () => {
  settingsDirty = true;
  setSaveState('有未保存的更改', true);
  if ($('allowed_ips_mode').value === 'custom' && $('allowed_ips').value === '0.0.0.0/0,::/0') {
    $('allowed_ips').value = '';
  }
  syncAllowedMode();
});

$('settings-form').addEventListener('submit', async (event) => {
  event.preventDefault();
  const body = readSettings();
  if (!body) return;
  setBusy(true);
  try {
    const result = await call('save_settings', body, 30000);
    settingsDirty = false;
    setSaveState('已保存');
    if (result?.restart) {
      // 接口 / 端口 / 网段变了：钩子只把设置落盘，重建由宿主重启这个插件来做
      // （停整组 → stop 撤干净 → start → 重新起看守）。
      toast('已保存，正在重启插件重建隧道…');
      await ui.restartSelf();
    } else {
      toast('已保存');
    }
    await refresh();
  } catch (error) {
    toast(`保存失败：${error.message}`, 'error');
  } finally {
    setBusy(false);
  }
});

$('add-form').addEventListener('submit', async (event) => {
  event.preventDefault();
  const name = $('peer-name').value.trim();
  if (!name) return;
  setBusy(true);
  try {
    const result = await call('add_peer', { peer_name: name }, 30000);
    if (typeof result === 'string') throw new Error(result);
    toast('已添加 peer');
    $('peer-name').value = '';
    await refresh();
    showConfig(result.peer.name, result.config);
  } catch (error) {
    toast(`添加失败：${error.message}`, 'error');
  } finally {
    setBusy(false);
  }
});

$('peers').addEventListener('click', (event) => {
  const button = event.target.closest('button[data-action]');
  if (!button) return;
  const { action, id, name } = button.dataset;
  if (action === 'config') openPeer(id, name);
  if (action === 'remove') removePeer(id, name);
});

$('close-dialog').addEventListener('click', () => $('peer-dialog').close());
$('peer-dialog').addEventListener('click', (event) => {
  if (event.target === $('peer-dialog')) $('peer-dialog').close();
});
$('confirm-cancel').addEventListener('click', () => settleConfirm(false));
$('confirm-ok').addEventListener('click', () => settleConfirm(true));
$('confirm-dialog').addEventListener('cancel', (event) => {
  event.preventDefault();
  settleConfirm(false);
});
$('confirm-dialog').addEventListener('click', (event) => {
  if (event.target === $('confirm-dialog')) settleConfirm(false);
});
$('refresh').addEventListener('click', async () => {
  const button = $('refresh');
  if (button.disabled) return;
  button.disabled = true;
  button.classList.add('spin');
  await refresh();
  button.classList.remove('spin');
  button.disabled = false;
});

$('copy-config').addEventListener('click', () => {
  copyWithToast(currentConfig, '配置已复制');
});

$('download-config').addEventListener('click', () => {
  const safe = (currentPeerName || 'peer').replace(/[^\w.-]+/g, '_');
  const blob = new Blob([currentConfig], { type: 'text/plain' });
  const href = URL.createObjectURL(blob);
  const anchor = document.createElement('a');
  anchor.href = href;
  anchor.download = `${safe}.conf`;
  anchor.click();
  setTimeout(() => URL.revokeObjectURL(href), 1000);
});

async function copyServerKey() {
  const pub = $('stat-pub').textContent.trim();
  if (!pub || pub === '尚未生成') {
    toast('服务端公钥还未生成', 'error');
    return;
  }
  await copyWithToast(pub, '服务端公钥已复制');
}

$('pub-card').addEventListener('click', copyServerKey);
$('pub-card').addEventListener('keydown', (event) => {
  if (event.key === 'Enter' || event.key === ' ') {
    event.preventDefault();
    copyServerKey();
  }
});

syncAllowedMode();
refresh();
setInterval(() => {
  if (document.hidden) return;
  refresh();
}, 8000);
