// OCR 网页：拖入文件、粘贴截图或贴地址，调本插件的 `ocr` 能力识别，
// 结果可以一键复制 / 下载，历史存在浏览器本地。
//
// 图片怎么进来：浏览器先 POST /api/v1/blobs（plugin-ui.mjs 的 uploadBlob），
// 拿到 `sha256:…`；调用能力时把 `{"$blob": id}` 塞进 image，宿主会把它
// 解析成临时文件路径再交给插件——控制帧里始终只有小 JSON。
// 地址则由宿主的 `url.get` 下载成 blob，页面上只借用它的下载能力。
import { pluginUI } from './plugin-ui.mjs';

const ui = pluginUI();
const $ = (id) => document.getElementById(id);

const STORE = 'ocr.history';
const HISTORY_LIMIT = 20;
const TIMEOUT_MS = 120000;

const state = {
  data: null,
  view: 'markdown',
  history: [],
  busy: false
};

/* ---- 小工具 --------------------------------------------------------- */

function setNotice(message) {
  const box = $('notice');
  box.textContent = message || '';
  box.hidden = !message;
}

function setStatus(message, kind) {
  const box = $('status');
  box.textContent = message || '';
  box.className = 'status' + (kind ? ' ' + kind : '');
}

function errorText(error) {
  if (!error) return '未知错误';
  if (error.name === 'AbortError') {
    return '识别超时：宿主单次调用默认 30 秒，大图/多页 PDF 可能来不及；可以在 svcd.conf 调大 default_timeout';
  }
  if (typeof error === 'string') return error;
  return error.message || String(error);
}

function formatBytes(bytes) {
  if (!Number.isFinite(bytes)) return '';
  if (bytes < 1024) return bytes + ' B';
  if (bytes < 1024 * 1024) return (bytes / 1024).toFixed(0) + ' KiB';
  return (bytes / 1048576).toFixed(1) + ' MiB';
}

function formatTime(at) {
  const date = new Date(at);
  const pad = (value) => String(value).padStart(2, '0');
  return `${date.getMonth() + 1}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

function shortName(url) {
  try {
    const parsed = new URL(url);
    const name = parsed.pathname.split('/').filter(Boolean).pop() || parsed.hostname;
    return decodeURIComponent(name);
  } catch (_) {
    return url;
  }
}

function setBusy(busy) {
  state.busy = busy;
  $('url-go').disabled = busy;
  updateActions();
}

function updateActions() {
  const has = Boolean(state.data);
  $('copy').disabled = !has || state.busy;
  $('download').disabled = !has || state.busy;
}

/* ---- 识别结果 ------------------------------------------------------- */

/** 统一图片（单页）和 PDF（pages[]）两种返回形状。 */
function normalize(result, meta) {
  const pages = Array.isArray(result.pages) ? result.pages : null;
  const text = typeof result.text === 'string'
    ? result.text
    : pages ? pages.map((page) => page.text || '').join('\n\n') : '';
  const markdown = typeof result.markdown === 'string'
    ? result.markdown
    : pages ? pages.map((page) => page.markdown || '').join('\n\n') : '';
  const lines = pages
    ? pages.flatMap((page) => (page.lines || []).map((line) => Object.assign({ page: page.page }, line)))
    : (result.lines || []);
  return {
    name: meta.name,
    bytes: meta.bytes,
    at: Date.now(),
    pages: pages ? pages.length : 1,
    text,
    markdown,
    lines,
    raw: result
  };
}

function viewText(view) {
  const data = state.data;
  if (!data) return '';
  switch (view) {
    case 'markdown':
      return data.markdown || '（这次没有 Markdown 输出，切到「文本」看看）';
    case 'text':
      return data.text || '（没有文本）';
    case 'lines':
      if (!data.lines.length) return '（没有按行的结果）';
      return data.lines
        .map((line, index) => {
          const page = line.page ? `p${line.page} ` : '';
          const score = typeof line.confidence === 'number' ? line.confidence.toFixed(2) : '--';
          return `${String(index + 1).padStart(3, ' ')}. ${page}[${score}] ${line.text}`;
        })
        .join('\n');
    default:
      return JSON.stringify(data.raw, null, 2);
  }
}

function render() {
  const data = state.data;
  if (!data) {
    $('source').textContent = '还没有识别结果';
    $('source-meta').textContent = '';
    $('stats').textContent = '还没有结果';
    $('result').textContent = '拖入一张图片、粘贴截图，或贴一个地址，识别结果会显示在这里。';
    updateActions();
    return;
  }
  $('source').textContent = data.name;
  $('source-meta').textContent = [
    formatTime(data.at),
    data.pages > 1 ? data.pages + ' 页' : null,
    data.lines.length ? data.lines.length + ' 行' : null,
    data.bytes ? formatBytes(data.bytes) : null
  ].filter(Boolean).join(' · ');
  $('stats').textContent = data.lines.length
    ? data.lines.length + ' 行 · ' + (data.pages > 1 ? data.pages + ' 页' : '单页')
    : '没有识别到行';
  $('result').textContent = viewText(state.view);
  $('result').scrollTop = 0;
  updateActions();
}

function setView(view) {
  state.view = view;
  Array.prototype.forEach.call($('tabs').querySelectorAll('[data-view]'), (button) => {
    const on = button.getAttribute('data-view') === view;
    button.classList.toggle('on', on);
    button.setAttribute('aria-selected', on ? 'true' : 'false');
  });
  render();
}

/* ---- 来源：文件 / 粘贴 / 地址 ---------------------------------------- */

async function recognize(file, meta) {
  setBusy(true);
  setNotice('');
  setStatus('上传 ' + meta.name + '…');
  try {
    const blob = await ui.uploadBlob(file);
    setStatus('识别中…（本机 CPU，第一次会加载模型）');
    const started = performance.now();
    const text = await ui.invoke(
      'ocr',
      { image: { $blob: blob.id }, format: 'json' },
      { timeoutMs: TIMEOUT_MS }
    );
    const elapsed = ((performance.now() - started) / 1000).toFixed(1);
    const data = normalize(JSON.parse(text), { name: meta.name, bytes: blob.size });
    state.data = data;
    render();
    setStatus(`识别完成：${data.pages > 1 ? data.pages + ' 页 · ' : ''}${data.lines.length} 行 · ${elapsed} s`, 'ok');
    pushHistory(data);
  } catch (error) {
    setStatus('识别失败：' + errorText(error), 'bad');
  } finally {
    setBusy(false);
  }
}

async function fromUrl(rawUrl) {
  const url = String(rawUrl || '').trim();
  if (!url) return;
  if (!/^https?:\/\//i.test(url)) {
    setNotice('地址要以 http:// 或 https:// 开头');
    return;
  }
  setBusy(true);
  setNotice('');
  setStatus('下载地址…');
  try {
    const info = await ui.hostRequest('call', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ name: 'url.get', arguments: { url } })
    });
    const id = info && info.blob && info.blob.$blob;
    if (!id) {
      throw new Error('这个地址没有返回图片/PDF（url.get 的 content_type 是 ' + (info && info.content_type) + '）');
    }
    setStatus('识别中…（本机 CPU，第一次会加载模型）');
    const started = performance.now();
    const text = await ui.invoke('ocr', { image: { $blob: id }, format: 'json' }, { timeoutMs: TIMEOUT_MS });
    const elapsed = ((performance.now() - started) / 1000).toFixed(1);
    const data = normalize(JSON.parse(text), { name: shortName(url), bytes: info.bytes });
    data.url = url;
    state.data = data;
    render();
    $('url').value = '';
    setStatus(`识别完成：${data.pages > 1 ? data.pages + ' 页 · ' : ''}${data.lines.length} 行 · ${elapsed} s`, 'ok');
    pushHistory(data);
  } catch (error) {
    setStatus('识别失败：' + errorText(error), 'bad');
  } finally {
    setBusy(false);
  }
}

function pickFile(file, name) {
  if (!file) return;
  const label = name || file.name || '粘贴的截图';
  if (!/^(image\/|application\/pdf)/i.test(file.type) && !/\.(png|jpe?g|webp|gif|bmp|tiff?|pdf)$/i.test(label)) {
    setNotice('只支持图片和 PDF');
    return;
  }
  recognize(file, { name: label });
}

/* ---- 复制 / 下载 ----------------------------------------------------- */

async function copyResult() {
  const text = viewText(state.view);
  if (!text) return;
  try {
    await navigator.clipboard.writeText(text);
    setStatus('已复制 ' + (state.view === 'json' ? 'JSON' : state.view === 'lines' ? '按行结果' : state.view === 'text' ? '文本' : 'Markdown'), 'ok');
  } catch (_) {
    // 无 HTTPS/无权限：退回到一个临时 textarea。
    const area = document.createElement('textarea');
    area.value = text;
    area.style.position = 'fixed';
    area.style.opacity = '0';
    document.body.append(area);
    area.select();
    const ok = document.execCommand && document.execCommand('copy');
    area.remove();
    setStatus(ok ? '已复制' : '复制失败：浏览器不允许写剪贴板', ok ? 'ok' : 'bad');
  }
}

function downloadResult() {
  const data = state.data;
  if (!data) return;
  const text = viewText(state.view);
  const ext = state.view === 'markdown' ? 'md' : state.view === 'json' ? 'json' : 'txt';
  const base = (data.name || 'ocr').replace(/\.[^.]+$/, '').replace(/[\\/:*?"<>|]+/g, '_').slice(0, 60);
  const stamp = new Date(data.at).toISOString().slice(0, 19).replace(/[:T]/g, '-');
  const blob = new Blob([text], { type: 'text/plain;charset=utf-8' });
  const href = URL.createObjectURL(blob);
  const anchor = document.createElement('a');
  anchor.href = href;
  anchor.download = `${base}-${stamp}.${ext}`;
  anchor.click();
  URL.revokeObjectURL(href);
  setStatus('已下载 ' + anchor.download, 'ok');
}

/* ---- 历史 ----------------------------------------------------------- */

function loadHistory() {
  try {
    const raw = window.localStorage.getItem(STORE);
    state.history = raw ? JSON.parse(raw) : [];
  } catch (_) {
    state.history = [];
  }
  if (!Array.isArray(state.history)) state.history = [];
  renderHistory();
}

function saveHistory() {
  try {
    window.localStorage.setItem(STORE, JSON.stringify(state.history));
  } catch (_) {
    // 配额满了就丢掉最旧的一半再存一次。
    state.history = state.history.slice(0, Math.ceil(state.history.length / 2));
    try {
      window.localStorage.setItem(STORE, JSON.stringify(state.history));
    } catch (_) {
      // 还是存不下就不存，页面功能不受影响。
    }
  }
}

function pushHistory(data) {
  const entry = {
    id: data.at + '-' + Math.random().toString(36).slice(2, 8),
    name: data.name,
    at: data.at,
    pages: data.pages,
    lines: data.lines,
    text: data.text.slice(0, 200000),
    markdown: data.markdown.slice(0, 200000),
    bytes: data.bytes || null
  };
  state.history = [entry, ...state.history].slice(0, HISTORY_LIMIT);
  saveHistory();
  renderHistory();
}

function restore(entry) {
  state.data = {
    name: entry.name,
    at: entry.at,
    bytes: entry.bytes,
    pages: entry.pages,
    lines: entry.lines || [],
    text: entry.text || '',
    markdown: entry.markdown || '',
    raw: { text: entry.text || '', markdown: entry.markdown || '', lines: entry.lines || [], pages: entry.pages || 1 }
  };
  render();
  setStatus('历史记录：' + entry.name, 'ok');
}

function renderHistory() {
  const list = $('history');
  list.innerHTML = '';
  for (const entry of state.history) {
    const item = document.createElement('li');
    const button = document.createElement('button');
    button.type = 'button';
    const name = document.createElement('span');
    name.className = 'name';
    name.textContent = entry.name;
    const when = document.createElement('span');
    when.className = 'when';
    when.textContent = formatTime(entry.at) + (entry.pages > 1 ? ' · ' + entry.pages + ' 页' : '') +
      (entry.lines ? ' · ' + entry.lines.length + ' 行' : '');
    button.append(name, when);
    button.addEventListener('click', () => restore(entry));
    item.append(button);
    list.append(item);
  }
  $('history-empty').hidden = state.history.length > 0;
}

function clearHistory() {
  if (!state.history.length) return;
  if (typeof window.confirm === 'function' && !window.confirm('清空 ' + state.history.length + ' 条识别历史？')) return;
  state.history = [];
  saveHistory();
  renderHistory();
  setStatus('历史已清空');
}

/* ---- 启动 ----------------------------------------------------------- */

function bind() {
  const drop = $('drop');
  drop.addEventListener('click', () => $('file').click());
  drop.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      $('file').click();
    }
  });
  $('file').addEventListener('change', (event) => {
    const file = event.target.files && event.target.files[0];
    if (file) pickFile(file);
    event.target.value = '';
  });

  ['dragenter', 'dragover'].forEach((name) => {
    drop.addEventListener(name, (event) => {
      event.preventDefault();
      drop.classList.add('over');
    });
  });
  ['dragleave', 'drop'].forEach((name) => {
    drop.addEventListener(name, (event) => {
      event.preventDefault();
      drop.classList.remove('over');
    });
  });
  drop.addEventListener('drop', (event) => {
    const file = event.dataTransfer && event.dataTransfer.files && event.dataTransfer.files[0];
    if (file) pickFile(file);
  });

  // 粘贴：优先图片，其次 http(s) 地址。
  document.addEventListener('paste', (event) => {
    const items = Array.prototype.slice.call((event.clipboardData && event.clipboardData.items) || []);
    const image = items.find((item) => item.type && item.type.startsWith('image/'));
    if (image) {
      event.preventDefault();
      pickFile(image.getAsFile(), '粘贴的截图.png');
      return;
    }
    const text = event.clipboardData && event.clipboardData.getData('text');
    if (text && /^https?:\/\/\S+$/i.test(text.trim()) && document.activeElement !== $('url')) {
      event.preventDefault();
      $('url').value = text.trim();
      fromUrl(text.trim());
    }
  });

  $('url-go').addEventListener('click', () => fromUrl($('url').value));
  $('url').addEventListener('keydown', (event) => {
    if (event.key === 'Enter') {
      event.preventDefault();
      fromUrl($('url').value);
    }
  });

  $('tabs').addEventListener('click', (event) => {
    const button = event.target.closest('[data-view]');
    if (button) setView(button.getAttribute('data-view'));
  });
  $('copy').addEventListener('click', copyResult);
  $('download').addEventListener('click', downloadResult);
  $('clear').addEventListener('click', clearHistory);
}

function boot() {
  bind();
  loadHistory();
  render();
  setStatus('支持 PNG/JPEG/WebP/PDF；识别在本机 CPU 上完成，不会上传到外部服务。');
}

boot();
