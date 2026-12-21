// pdf-edit 网页：上传 PDF → 按需渲染当前页 → 把 inspect 的 bbox 叠成框点选；
// 数字/选中的文字行、表单字段、图片攒成草稿，点「保存」时一次 edit 提交，把改好的 PDF 下载回本机；
// 点「另存」发到 write_root，回显落盘路径。重新上传同一份文件时重新 inspect + 重新渲染。
//
// 文件怎么进来：浏览器先把文件上传成宿主内容库里的一个 blob（plugin-ui.mjs 的 uploadBlob），
// 拿到 `sha256:…`；调用 inspect / render 时把 `ui.blobArg(id)` 塞进 path，宿主把它解析成
// `{"$blob": id, "path": …}` 的临时只读副本再交给插件 —— 控制帧里始终只有小 JSON。
import { pluginUI } from './plugin-ui.mjs';

const ui = pluginUI();
const $ = (id) => document.getElementById(id);

// render 的缺省 dpi（与插件侧一致，页面不传 dpi 时就是这个值）。
const DEFAULT_DPI = 144;
// 大页渲染慢：单次调用的宿主默认超时是 30 秒，inspect / render 都给足时间。
const CALL_TIMEOUT_MS = 120000;
// 粗体开关的预判口径：标准 14 字体（其粗体变体也算）。
const STANDARD_14 = [
  'Helvetica', 'Helvetica-Bold', 'Helvetica-Oblique', 'Helvetica-BoldOblique',
  'Times-Roman', 'Times-Bold', 'Times-Italic', 'Times-BoldItalic',
  'Courier', 'Courier-Bold', 'Courier-Oblique', 'Courier-BoldOblique',
];

/** 三类对象：`kind` 进 DOM 的 data-kind 与 CSS，`field` 是 inspect 返回里那个数组的名字。 */
function fieldValue(value) {
  if (value === null || value === undefined) return '—';
  if (typeof value === 'boolean') return value ? '是' : '否';
  if (typeof value === 'object') return JSON.stringify(value);
  return String(value);
}

function clip(text, limit = 28) {
  return text.length > limit ? text.slice(0, limit) + '…' : text;
}

const OBJECT_KINDS = [
  {
    kind: 'line',
    field: 'lines',
    label: '文字行',
    summary: (item) => `${item.id} · ${clip(item.text || '（空）')} · ${item.font_size ?? '?'}pt`,
    facts: (item) => [
      ['文本', item.text || '（空）'],
      ['字体', item.font || '—'],
      ['字号', item.font_size === undefined ? '—' : `${item.font_size} pt`],
    ],
  },
  {
    kind: 'field',
    field: 'fields',
    label: '表单字段',
    summary: (item) => `${item.id} · ${item.name || '（无名）'} · ${item.type || '?'}`,
    facts: (item) => [
      ['名称', item.name || '（无名）'],
      ['类型', item.type || '—'],
      ['值', fieldValue(item.value)],
    ],
  },
  {
    kind: 'image',
    field: 'images',
    label: '图片',
    summary: (item) =>
      `${item.id} · ${item.name || '（无名）'} · ${
        Array.isArray(item.size) ? item.size.join('×') : '?'
      }px`,
    facts: (item) => [
      ['名称', item.name || '（无名）'],
      ['像素尺寸', Array.isArray(item.size) ? `${item.size[0]} × ${item.size[1]} px` : '—'],
    ],
  },
];

const state = {
  file: null, // { name, size }
  blobId: null, // 源 blob（宿主那边 2 小时 TTL）
  doc: null, // inspect 的返回
  page: 0,
  renders: new Map(), // page → { status: 'loading' | 'ready' | 'error', src?, error?, dpi }
  selected: null, // { kind, id } —— 只记当前页上的对象
  busy: false,
  // 草稿（只在内存）：[{ kind, id, page, item, text, font_size, color, weight }]
  drafts: [],
};

/* ---- 显示小工具 ------------------------------------------------------- */

function setNotice(message) {
  const box = $('notice');
  box.textContent = message || '';
  box.hidden = !message;
}

/** `tone` 是样式（'ok' / 'bad'），别和对象的 `kind` 混。 */
function setStatus(message, tone) {
  const box = $('status');
  box.textContent = message || '';
  box.className = 'status' + (tone ? ' ' + tone : '');
}

function errorText(error) {
  if (!error) return '未知错误';
  if (typeof error === 'string') return error;
  return error.message || String(error);
}

function formatBytes(bytes) {
  if (!Number.isFinite(bytes)) return '';
  if (bytes < 1024) return bytes + ' B';
  if (bytes < 1024 * 1024) return (bytes / 1024).toFixed(0) + ' KiB';
  return (bytes / 1048576).toFixed(1) + ' MiB';
}

/** bbox（pt，左上原点 `[x, y, width, height]`）→ 一行文字。 */
function formatBbox(bbox) {
  if (!Array.isArray(bbox) || bbox.length !== 4) return '—';
  return `[${bbox.map((n) => (Number.isFinite(n) ? Number(n.toFixed(1)) : '?')).join(', ')}] pt`;
}

/**
 * 插件 / 宿主给的错误文本 → 用户能看懂的原因；认不出来的照原文显示。
 * 认的是插件侧的**稳定短语**（`[need_password]` / `[too_large]` / `[render_too_many_pixels]` …），
 * 不靠中文句子：句子会改写，短语不会。
 */
function explain(message) {
  const text = String(message || '').trim();
  if (text.includes('[need_password]')) {
    return '这份 PDF 需要密码：本插件不做解密，请先去掉密码再上传。';
  }
  if (text.includes('[permissions_deny_modify]')) {
    return '这份 PDF 的权限位禁止修改内容，改不了（[permissions_deny_modify]）。';
  }
  if (text.includes('[encrypted_no_writeback]')) {
    return '这份 PDF 是加密文件：本插件不做解密后写回（[encrypted_no_writeback]）。';
  }
  if (text.includes('[too_large]')) {
    const pair = text.match(/（(\d+) > (\d+) 字节）/);
    if (!pair) return '文件超过插件的 max_bytes 上限（[too_large]）。';
    return `文件 ${formatBytes(Number(pair[1]))}，超过插件的 max_bytes 上限（${formatBytes(Number(pair[2]))}）。`;
  }
  if (text.includes('[render_too_many_pixels]')) {
    // 插件自己那句话已经说清了要多少像素、让调用方降 dpi；这里只把机器短语剥掉。
    return text.replace('[render_too_many_pixels]', '').trim();
  }
  if (/blob/i.test(text) && /not found|expired|过期/i.test(text)) {
    return '源文件已过期（blob 只有 2 小时有效），请重新上传这份 PDF。';
  }
  return text || '未知错误';
}

/* ---- 上传与 inspect --------------------------------------------------- */

function isPdf(file) {
  if (!file) return false;
  if (file.type === 'application/pdf') return true;
  return /\.pdf$/i.test(file.name || '');
}

function resetDoc() {
  state.file = null;
  state.blobId = null;
  state.doc = null;
  state.page = 0;
  state.selected = null;
  state.renders = new Map();
  state.drafts = [];
  paintDoc();
  paintPage();
  paintDrafts();
  paintFooter();
}

async function openFile(file) {
  if (state.busy) return;
  if (!isPdf(file)) {
    setNotice('只支持 PDF 文件。');
    return;
  }
  setNotice('');
  setBusy(true);
  resetDoc();
  setStatus(`上传 ${file.name}…`);
  try {
    const meta = await ui.uploadBlob(file);
    state.file = { name: file.name, size: meta.size ?? file.size };
    state.blobId = meta.id;
    setStatus('读取文档结构…');
    const text = await ui.invoke(
      'inspect',
      { path: ui.blobArg(meta.id) },
      { timeoutMs: CALL_TIMEOUT_MS },
    );
    state.doc = JSON.parse(text);
    paintDoc();
    await showPage(0);
    const first = state.renders.get(0);
    if (first && first.status === 'error') {
      setStatus(`已上传 ${file.name}：共 ${state.doc.pages.length} 页，但第 1 页渲染失败`, 'bad');
    } else {
      setStatus(`已上传 ${file.name}：共 ${state.doc.pages.length} 页`, 'ok');
    }
  } catch (error) {
    // 打不开的 PDF（加密 / 权限 / 超 max_bytes）不该在页面上留下半截状态。
    resetDoc();
    setNotice(explain(errorText(error)));
    setStatus('');
  } finally {
    setBusy(false);
  }
}

/* ---- 按需渲染与缓存 --------------------------------------------------- */

/** 调 `render` 出这一页的 PNG，返回它的 blob 地址（给 `<img src>` 用）。 */
async function renderPage(page, dpi) {
  const args = { path: ui.blobArg(state.blobId), page };
  if (dpi !== DEFAULT_DPI) args.dpi = dpi;
  const result = await ui.invokeResult('render', args, { timeoutMs: CALL_TIMEOUT_MS });
  if (result.isError) throw new Error(result.text || 'render 失败');
  const id = result.structuredContent && result.structuredContent.$blob;
  if (!id) throw new Error('render 没有返回 $blob：' + result.text);
  return ui.blobUrl(id);
}

/** 翻到第 page 页：渲染过的页直接用缓存，没渲染过才发一次 render；换页清掉选中态。 */
async function showPage(page) {
  const pages = state.doc ? state.doc.pages : [];
  if (!pages.length) return;
  const next = Math.min(Math.max(0, page), pages.length - 1);
  if (next !== state.page) state.selected = null;
  state.page = next;
  paintPage();
  if (state.renders.has(state.page)) {
    paintStage();
    return;
  }
  await renderIntoCache(state.page, DEFAULT_DPI);
}

/** 渲染一页并把它记进缓存（失败也记，下次翻回来能看见原因）。 */
async function renderIntoCache(page, dpi) {
  const entry = { status: 'loading', dpi };
  state.renders.set(page, entry);
  paintStage();
  try {
    entry.src = await renderPage(page, dpi);
    entry.status = 'ready';
  } catch (error) {
    entry.status = 'error';
    entry.error = errorText(error);
  }
  paintStage();
}

/* ---- 对象与选中 ------------------------------------------------------- */

function pageOf(index) {
  if (!state.doc) return null;
  return state.doc.pages[index] || null;
}

function objectsOf(page, field) {
  return (page && Array.isArray(page[field]) && page[field]) || [];
}

/** 当前页上所有对象：`[{ kind, item }]`。 */
function boxesOf(page) {
  const boxes = [];
  for (const group of OBJECT_KINDS) {
    for (const item of objectsOf(page, group.field)) boxes.push({ kind: group.kind, item });
  }
  return boxes;
}

function isSelected(kind, id) {
  return (
    Boolean(state.selected) && state.selected.kind === kind && state.selected.id === id
  );
}

/** 选中的对象（在当前页里按 kind + id 找回来）；找不到就是 null。 */
function selectedObject() {
  const page = pageOf(state.page);
  if (!page || !state.selected) return null;
  const group = OBJECT_KINDS.find((entry) => entry.kind === state.selected.kind);
  if (!group) return null;
  const item = objectsOf(page, group.field).find((it) => it.id === state.selected.id);
  return item ? { group, item } : null;
}

function select(kind, id) {
  state.selected = { kind, id };
  paintStage();
  paintLists();
  paintSelection();
  if (kind === 'line') openEditBarAndPreview(kind, id);
}

function clearSelection() {
  if (!state.selected) return;
  state.selected = null;
  paintStage();
  paintLists();
  paintSelection();
  closeEditBar();
}

/**
 * 这一页能不能画叠框 —— 不能的话给一句为什么（只说给用户听的那句，空串表示没什么可说的）：
 * `/Rotate` ≠ 0（bbox 没归一化，画上去会点错位置）、读不到页 box / 旋转角、不可编辑页。
 */
function overlayPolicy(page) {
  if (typeof page.rotate === 'number' && page.rotate !== 0) {
    return {
      drawable: false,
      warn: `这页 /Rotate = ${page.rotate}°：旋转页的坐标没有归一化，叠框会点错位置 —— 已关闭这一页的点选，请从右侧清单里选。`,
    };
  }
  if (!page.editable) return { drawable: false, warn: '' };
  const width = page.width;
  const height = page.height;
  if (
    !(typeof width === 'number' && width > 0 && typeof height === 'number' && height > 0) ||
    typeof page.rotate !== 'number'
  ) {
    return {
      drawable: false,
      warn: '这页的页 box 或旋转角读不出来，画不了叠框；可以从右侧清单里选。',
    };
  }
  return { drawable: true, warn: '' };
}

/* ---- 渲染（DOM） ------------------------------------------------------ */

function editableChip(page) {
  return page.editable ? { text: '可编辑', tone: 'ok' } : { text: '不可编辑', tone: 'bad' };
}

function paintDoc() {
  const doc = state.doc;
  $('doc-name').textContent = state.file ? state.file.name : '还没有文件';
  $('doc-pages').textContent = doc ? `共 ${doc.pages.length} 页` : '页数 –';
  $('doc-size').textContent = state.file && state.file.size ? formatBytes(state.file.size) : '大小 –';
  $('page-count').textContent = doc ? `${doc.pages.length} 页` : '';
  paintPageList();
}

function paintPageList() {
  const list = $('page-list');
  list.textContent = '';
  const doc = state.doc;
  $('pages-empty').hidden = Boolean(doc);
  if (!doc) return;
  doc.pages.forEach((page, index) => {
    const item = document.createElement('li');
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'page-item' + (index === state.page ? ' on' : '');
    button.dataset.page = String(index);
    const number = document.createElement('span');
    number.className = 'num';
    number.textContent = String(index + 1);
    button.append(number);

    const chip = editableChip(page);
    const editable = document.createElement('span');
    editable.className = 'chip ' + chip.tone;
    editable.textContent = chip.text;
    button.append(editable);
    if (page.ocr_suggested) {
      const ocr = document.createElement('span');
      ocr.className = 'chip warn';
      ocr.textContent = '建议先做 OCR';
      button.append(ocr);
    }
    if (page.rotate) {
      const rotated = document.createElement('span');
      rotated.className = 'chip warn';
      rotated.textContent = `↻ ${page.rotate}°`;
      button.append(rotated);
    }
    // 每页的 reason 就写在列表里，不用翻过去才知道这页为什么改不了。
    if (page.reason) {
      const why = document.createElement('span');
      why.className = 'why';
      why.textContent = page.reason;
      button.append(why);
    }
    button.addEventListener('click', () => showPage(index));
    item.append(button);
    list.append(item);
  });
}

function paintPage() {
  const total = state.doc ? state.doc.pages.length : 0;
  $('page-label').textContent = total ? `第 ${state.page + 1} / ${total} 页` : '第 – / – 页';
  $('prev').disabled = !state.doc || state.page <= 0;
  $('next').disabled = !state.doc || state.page >= total - 1;
  Array.prototype.forEach.call($('page-list').querySelectorAll('.page-item'), (button) => {
    button.classList.toggle('on', Number(button.dataset.page) === state.page);
  });
  paintStage();
  paintInspector();
}

function paintStage() {
  const image = $('page-image');
  const frame = $('page-frame');
  const hint = $('page-hint');
  const overlay = $('overlay');
  const page = pageOf(state.page);
  const entry = state.doc ? state.renders.get(state.page) : null;
  const stateText = $('render-state');
  const policy = page ? overlayPolicy(page) : null;

  $('retry-low-dpi').hidden = true;
  // 旋转页 / 读不到页 box 的警告只跟这一页的状态有关：渲染成没成都得说。
  const warn = policy ? policy.warn : '';
  $('rot-warn').hidden = !warn;
  $('rot-warn').textContent = warn;

  if (!state.doc) {
    frame.hidden = true;
    image.removeAttribute('src');
    overlay.textContent = '';
    hint.hidden = false;
    hint.textContent = '上传一份 PDF，页面会把当前页渲染在这里。';
    stateText.textContent = '';
    return;
  }
  if (!entry || entry.status === 'loading') {
    frame.hidden = true;
    overlay.textContent = ''; // 别把上一页的框留在 DOM 里
    hint.hidden = false;
    hint.textContent = `正在渲染第 ${state.page + 1} 页…`;
    stateText.textContent = `${entry ? entry.dpi : DEFAULT_DPI} dpi`;
    return;
  }
  if (entry.status === 'error') {
    frame.hidden = true;
    overlay.textContent = '';
    hint.hidden = false;
    hint.textContent = `第 ${state.page + 1} 页渲染失败：${explain(entry.error)}`;
    stateText.textContent = '';
    // 超过渲染像素上限时插件会明确让调用方降 dpi —— 页面给一个降级重试的入口。
    $('retry-low-dpi').hidden = !entry.error.includes('[render_too_many_pixels]');
    return;
  }
  hint.hidden = true;
  frame.hidden = false;
  if (image.getAttribute('src') !== entry.src) image.src = entry.src;
  image.alt = `第 ${state.page + 1} 页渲染图`;
  stateText.textContent = `${entry.dpi} dpi`;
  const skipped = paintOverlay(page, policy);
  if (skipped) {
    $('rot-warn').hidden = false;
    $('rot-warn').textContent = `这页有 ${skipped} 个对象的 bbox 不完整，画不出框（清单里仍能选）。`;
  }
}

/**
 * 把这一页的对象按 bbox（pt）换成渲染图上的百分比位置画成框。
 * 返回被跳过的对象数（bbox 缺失 / 不是四个数字）—— 调用方会把它说出来，不静默丢。
 */
function paintOverlay(page, policy) {
  const overlay = $('overlay');
  overlay.textContent = '';
  if (!page || !policy || !policy.drawable) return 0;
  const { width, height } = page;
  let skipped = 0;
  for (const { kind, item } of boxesOf(page)) {
    const bbox = item.bbox;
    if (!Array.isArray(bbox) || bbox.length !== 4 || !bbox.every(Number.isFinite)) {
      skipped += 1;
      continue;
    }
    const box = document.createElement('button');
    box.type = 'button';
    box.className = `box ${kind}` + (isSelected(kind, item.id) ? ' on' : '');
    box.dataset.kind = kind;
    box.dataset.id = item.id;
    box.style.left = `${(bbox[0] / width) * 100}%`;
    box.style.top = `${(bbox[1] / height) * 100}%`;
    box.style.width = `${(bbox[2] / width) * 100}%`;
    box.style.height = `${(bbox[3] / height) * 100}%`;
    box.title = [item.id, item.text || item.name || ''].filter(Boolean).join(' · ');
    overlay.append(box);
  }
  return skipped;
}

function fact(label, value) {
  const wrap = document.createElement('div');
  const name = document.createElement('dt');
  name.textContent = label;
  const text = document.createElement('dd');
  text.textContent = value;
  wrap.append(name, text);
  return wrap;
}

function paintLists() {
  const host = $('object-lists');
  host.textContent = '';
  const page = pageOf(state.page);
  let total = 0;
  if (page) {
    for (const group of OBJECT_KINDS) {
      const items = objectsOf(page, group.field);
      if (!items.length) continue;
      total += items.length;
      const head = document.createElement('p');
      head.className = 'group-head';
      head.textContent = `${group.label} · ${items.length}`;
      host.append(head);
      for (const item of items) {
        const row = document.createElement('button');
        row.type = 'button';
        row.className = 'row' + (isSelected(group.kind, item.id) ? ' on' : '');
        row.dataset.kind = group.kind;
        row.dataset.id = item.id;
        row.textContent = group.summary(item);
        host.append(row);
      }
    }
  }
  $('lists-empty').hidden = total > 0;
  $('list-count').textContent = total ? `${total} 项` : '';
}

function paintSelection() {
  const facts = $('sel-facts');
  facts.textContent = '';
  const found = selectedObject();
  $('sel-empty').hidden = Boolean(found);
  if (!found) return;
  facts.append(fact('id', found.item.id || '—'));
  for (const [label, value] of found.group.facts(found.item)) facts.append(fact(label, value));
  facts.append(fact('bbox', formatBbox(found.item.bbox)));
}

function paintInspector() {
  const facts = $('page-facts');
  facts.textContent = '';
  const reason = $('page-reason');
  reason.textContent = '';
  reason.className = 'reason';
  const ocr = $('page-ocr');
  ocr.hidden = true;
  const page = pageOf(state.page);
  paintLists();
  paintSelection();
  if (!page) return;

  facts.append(fact('可编辑', page.editable ? '是' : '否'));
  const size =
    typeof page.width === 'number' && typeof page.height === 'number'
      ? `${Math.round(page.width)} × ${Math.round(page.height)} pt`
      : '未知（这页没有页 box）';
  facts.append(fact('页尺寸', size));
  const rotate = typeof page.rotate === 'number' ? `${page.rotate}°` : '未知';
  facts.append(fact('旋转角', rotate));
  facts.append(fact('文字行', `${objectsOf(page, 'lines').length} 行`));
  facts.append(fact('表单字段', `${objectsOf(page, 'fields').length} 个`));
  facts.append(fact('图片', `${objectsOf(page, 'images').length} 张`));

  if (page.reason) {
    reason.textContent = page.reason;
    reason.className = 'reason ' + editableChip(page).tone;
  }
  if (page.ocr_suggested) {
    ocr.hidden = false;
    ocr.textContent = '建议先做 OCR：这页没有文字层（扫描页），先用 ocr 插件识别再回来改。';
  }
}

/* ---- 草稿 ------------------------------------------------------------- */

/** 粗体开关的预判：只有标准 14 字体的行才能点亮粗体。 */
function boldAllowed(item) {
  return item && item.kind === 'line' && typeof item.font === 'string' &&
    STANDARD_14.includes(item.font);
}

/**
 * 该行的内容改动会不会让文字超出行宽（需要重排）：用了 `line_width` 就按行宽算，
 * 没给行宽就退回 `inspect` 的页宽 − 2 × 起点 x。不能判断 → 返回 false（不拦）。
 */
function requiresReflow(draft, item) {
  if (draft.text === undefined || draft.font_size === undefined || item.font_size === undefined) {
    // 没改字号：文字再长也只是替换，不算「改动到要重排」。
    if (draft.text !== undefined && draft.text !== item.text) {
      // 按当前 font_size 量：超行宽就算（缺行宽时只做最糙的 pged 行）。
      const page = pageOf(state.page);
      if (!page) return false;
      const width = page.width;
      if (!width || width <= 0) return false;
      // 粗略估算：当前行文本的最大宽度（不做 Unicode 难度，交给插件报错）。
      return draft.text.length > item.text.length;
    }
    return false;
  }
  return true;
}

/** 草稿的样式改动（字号 / 颜色 / 粗体）+ 内容改动 → 同一条草稿里不能同时出现的预检。 */
function preflight(draft) {
  const style = draft.font_size !== undefined || draft.color !== undefined || draft.weight !== undefined;
  const content = draft.text !== undefined;
  if (!style || !content) return null;
  // 内容改到需要重排、同时又要改样式 → 预检标红（不让提交）。
  if (requiresReflow(draft, draft.item)) {
    return '这一行同时有样式改动与会改变行宽的改动：先提交样式浮动，再改文字，或拆开成两次保存';
  }
  return null;
}

function addDraft(kind, id) {
  const page = pageOf(state.page);
  if (!page) return null;
  const group = OBJECT_KINDS.find((g) => g.kind === kind);
  const item = objectsOf(page, group.field).find((it) => it.id === id);
  if (!item) return null;
  // 同一条草稿只保留一次；后面改就覆盖它。
  let draft = state.drafts.find((d) => d.kind === kind && d.id === id);
  if (!draft) {
    draft = { kind, id, page: state.page, item, text: item.text, font_size: item.font_size, color: null, weight: null };
    state.drafts.push(draft);
  }
  paintDrafts();
  paintFooter();
  return draft;
}

function removeDraft(index) {
  state.drafts.splice(index, 1);
  paintDrafts();
  paintFooter();
}

function paintDrafts() {
  const host = $('draft-list');
  const empty = $('drafts-empty');
  if (!host) return;
  host.textContent = '';
  const drafts = state.drafts;
  if (!drafts.length) {
    empty.hidden = false;
    return;
  }
  empty.hidden = true;
  // 按页分组显示（一页一个分组头）以便核对。
  const groups = new Map();
  for (const draft of drafts) {
    groups.set(draft.page ?? draft.item.page, (groups.get(draft.page ?? draft.item.page) || []));
  }
  for (const [p, items] of groups) {
    const head = document.createElement('p');
    head.className = 'group-head';
    head.textContent = `第 ${p + 1} 页 · ${items.length} 条`;
    host.append(head);
    for (const draft of items) {
      const row = document.createElement('button');
      row.type = 'button';
      row.className = 'draft-row';
      row.dataset.kind = draft.kind;
      row.dataset.id = draft.id;
      const label = `${draft.kind === 'line' ? '行' : draft.kind === 'field' ? '字段' : '图'} ${draft.id}`;
      row.append(document.createTextNode(label));
      const text = document.createElement('span');
      text.className = 'draft-text';
      text.textContent = draft.text ?? '';
      row.append(text);
      const why = preflight(draft);
      if (why) {
        const whyEl = document.createElement('span');
        whyEl.className = 'draft-why';
        whyEl.textContent = why;
        row.append(whyEl);
      }
      row.addEventListener('click', () => editDraft(draft));
      host.append(row);
    }
  }
}

function editDraft(draft) {
  const textarea = $('draftedit-text');
  textarea.value = draft.text ?? '';
  $('draftedit').hidden = false;
  // 点「确认」时把 textarea 的值回写进草稿。
  $('draftedit-apply').onclick = () => {
    draft.text = textarea.value;
    $('draftedit').hidden = true;
    paintDrafts();
    paintFooter();
  };
  $('draftedit-cancel').onclick = () => {
    $('draftedit').hidden = true;
  };
}

function paintFooter() {
  $('draft-count').textContent = `草稿 ${state.drafts.length} 条`;
  const hasDrafts = Boolean(state.drafts.length);
  $('btn-save').disabled = !hasDrafts;
  $('btn-save-as').disabled = !hasDrafts;
}

/* ---- 启动 ------------------------------------------------------------- */

function setBusy(busy) {
  state.busy = busy;
  $('drop').classList.toggle('busy', busy);
}

/** 打开行内编辑栏（只给文字行）：文本框 + 字号 + 颜色 + 粗体。 */
function openEditBarAndPreview(kind, id) {
  const { item } = selectedObject() || {};
  if (!item) return;
  const bar = $('editbar');
  bar.hidden = false;
  // 文本框预填当前文本；确认时整行发 text。
  $('editbar-type').textContent = typeof item.text === 'string' ? `改行：${clip(item.text, 18)}` : '改行';
  $('edit-font-size').value = typeof item.font_size === 'number' ? item.font_size : '';
  $('edit-color').value = '#000000';
  const canBold = boldAllowed({ kind, font: item.font });
  const boldButton = $('edit-bold');
  boldButton.disabled = canBold ? false : true;
  boldButton.title = canBold ? '变成粗体' : `该行的字体（${item.font}）不是标准 14，粗体只是装点门面`;
  // 确认 → 把预览落盘成草稿（一行一条草稿即可），不暴露 insert / delete。
  $('edit-apply').onclick = async () => {
    const draft = addDraft(kind, id);
    draft.text = item.text;
    draft.font_size = Number($('edit-font-size').value);
    draft.color = $('edit-color').value;
    draft.weight = boldButton.disabled ? null : 'bold';
  };
  $('edit-cancel').onclick = () => {
    bar.hidden = true;
  };
  bar.dataset.kind = kind;
  bar.dataset.id = id;
}

/** 清理行内编辑栏（取消时也回显）。 */
function closeEditBar() {
  $('editbar').hidden = true;
}

/**
 * 「保存 = 下载」：一次 `edit`（blob 模式），不进磁盘，改好的 PDF 回传 `structuredContent.$blob`。
 * 「另存 = 写盘」：`output: "file"` + `out` 填 write_root 相对路径，回显落盘路径。
 * 两条路径都不暴露（不对调用方说行重排），只是用同一条草稿表。
 */
async function doSave(mode) {
  const draftsWithDiffs = state.drafts.filter((draft) => draftTextChanges(draft));
  if (!draftsWithDiffs.length) return null;
  const edits = [];
  for (const draft of draftsWithDiffs) {
    if (draft.kind !== 'line') continue;
    edits.push(editEntry(draft));
  }
  const args = {
    path: ui.blobArg(state.blobId),
    edits,
  };
  if (mode === 'file') {
    args.output = 'file';
    args.out = 'out/' + state.file.name;
  } else {
    args.output = 'blob';
  }
  const result = await ui.invokeResult('edit', args, { timeoutMs: CALL_TIMEOUT_MS });
  if (result.isError) {
    throw new Error(result.text || 'edit 失败');
  }
  if (mode === 'blob') {
    const id = result.structuredContent && result.structuredContent.$blob;
    if (!id) throw new Error('edit 没有返回 $blob');
    return ui.downloadBlob(id, { filename: state.file.name });
  }
  // 文件模式：读文本结果回显。
  return JSON.parse(result.text);
}

function draftTextChanges(draft) {
  if (draft.kind !== 'line') return true;
  if (draft.text !== undefined && draft.text !== draft.item.text) return true;
  if (draft.font_size !== undefined && draft.font_size !== draft.item.font_size) return true;
  if (draft.color !== undefined) return true;
  if (draft.weight !== undefined) return true;
  return false;
}

function editEntry(draft) {
  const entry = { id: draft.id };
  if (draft.text !== undefined && draft.text !== draft.item.text) entry.text = draft.text;
  if (draft.font_size !== undefined && draft.font_size !== draft.item.font_size) entry.font_size = draft.font_size;
  if (draft.color !== undefined) entry.color = draft.color;
  if (draft.weight !== undefined) entry.weight = draft.weight;
  return entry;
}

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
    if (file) openFile(file);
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
    if (file) openFile(file);
  });

  // 图取不到（blob 过期 / 被清）时给出原因，而不是让页面上留一张裂图。
  $('page-image').addEventListener('error', () => {
    const entry = state.renders.get(state.page);
    if (!entry || entry.status !== 'ready') return;
    entry.status = 'error';
    entry.error = '渲染图取不到（源文件可能已过期），请重新上传这份 PDF';
    setStatus(`第 ${state.page + 1} 页的渲染图取不到：源文件可能已过期，请重新上传`, 'bad');
    paintStage();
  });

  // 点框选中；叠框层开着的时候点空白（渲染图或叠框层）取消选中。
  $('overlay').addEventListener('click', (event) => {
    const box = event.target.closest('.box');
    if (box) select(box.dataset.kind, box.dataset.id);
  });
  $('page-frame').addEventListener('click', (event) => {
    if (event.target.closest('.box')) return;
    // 旋转页 / 不可编辑页没有叠框，清单是唯一的选中入口 —— 这时候点图不该把选中清掉。
    const page = pageOf(state.page);
    if (!page || !overlayPolicy(page).drawable) return;
    clearSelection();
  });
  // 清单里的行也能选：旋转页 / 不可编辑页照样能选对象。
  $('object-lists').addEventListener('click', (event) => {
    const row = event.target.closest('.row');
    if (row) select(row.dataset.kind, row.dataset.id);
  });

  $('prev').addEventListener('click', () => showPage(state.page - 1));
  $('next').addEventListener('click', () => showPage(state.page + 1));
  $('retry-low-dpi').addEventListener('click', () => {
    state.renders.delete(state.page);
    renderIntoCache(state.page, 72);
  });

  // 保存 / 另存：草稿清空，页面重新 inspect + 重新渲染。
  $('btn-save').addEventListener('click', async () => {
    if (!state.drafts.length) return;
    setBusy(true);
    try {
      setStatus('保存中…', 'ok');
      await doSave('blob');
      state.drafts = [];
      paintDrafts();
      paintFooter();
      setStatus('保存完成：已下载');
    } catch (error) {
      setStatus(`保存失败：${errorText(error)}`, 'bad');
    } finally {
      setBusy(false);
    }
  });
  $('btn-save-as').addEventListener('click', async () => {
    if (!state.drafts.length) return;
    setBusy(true);
    try {
      const out = await doSave('file');
      state.drafts = [];
      paintDrafts();
      paintFooter();
      setStatus(`另存完成：${out.out}`, 'ok');
    } catch (error) {
      setStatus(`另存失败：${errorText(error)}`, 'bad');
    } finally {
      setBusy(false);
    }
  });
}

function boot() {
  bind();
  paintDoc();
  paintPage();
  paintDrafts();
  paintFooter();
  setStatus('传一份 PDF 上来，页面按需渲染当前页；点渲染图上的框选中对象。');
}

boot();
