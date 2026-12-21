// pdf-edit 网页：上传 PDF → 按需渲染当前页 → 把 inspect 的 bbox 叠成框点选；
// 选中的文字行可以整行改文本、改字号 / 颜色 / 粗体（票 09）；表单字段按 type 出控件
// （text 输入框 / checkbox 勾选 / choice 用 inspect 的 options 出下拉，signature / unknown 只读），
// 图片只能上传新图替换、保持原位置与原显示尺寸（票 10）—— 改动都攒进内存里的草稿清单。
// 点「保存」把全部草稿一次 `edit`（output: "blob"）提交并下载改好的 PDF，点「另存」写到
// write_root 下的相对路径（票 11）—— 提交成功后源换成刚产出的文件，草稿清空，重新 inspect + 渲染。
// 提交失败时把结构化的 `errors[]` 按 `kind` + 下标指回草稿项标红，映射不上的列在页面顶部（票 12）。
// 插件自己的失败是一次**结果**（`{"ok":false,…}`，退出 0）：宿主的失败文本只有退出码、原因只在
// `-hooks.log`，所以失败信封由结果里认（`failureOf` / `parseCommitErrors`），不解析宿主的错误文本。
//
// 文件怎么进来：浏览器先把文件上传成宿主内容库里的一个 blob（plugin-ui.mjs 的 uploadBlob），
// 拿到 `sha256:…`；调用 inspect / render / edit 时把 `ui.blobArg(id)` 塞进 path，宿主把它解析成
// `{"$blob": id, "path": …}` 的临时只读副本再交给插件 —— 控制帧里始终只有小 JSON。
// 另存成功之后源换成一个磁盘路径（write_root 下的那份文件），之后 path 直接传路径字符串。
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
// 颜色选择器的初值：黑色（`#rrggbb`）。等于它说明用户没动颜色，别当成改动提交。
const DEFAULT_COLOR = '#000000';
// 源 blob 失效（2 小时 TTL）时给用户的那句话：`explain` 与「不再发调用」两处共用。
const EXPIRED_NOTE = '源文件已过期（blob 只有 2 小时有效）：请重新上传这份 PDF。';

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
    // 提交时这条草稿进 `edit` 的哪个数组、怎么拼 —— 草稿 → 入参只在这里写一遍。
    editArray: 'edits',
    editItem: (draft) => {
      const item = { id: draft.id };
      if (draft.text !== undefined) item.text = draft.text;
      if (draft.font_size !== undefined) item.font_size = draft.font_size;
      if (draft.color !== undefined) item.color = draft.color;
      if (draft.weight !== undefined) item.weight = draft.weight;
      return item;
    },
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
    editArray: 'fields',
    editItem: (draft) => ({ id: draft.id, value: draft.value }),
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
    // 图片草稿（替换用的新图）由票 10 落地：那时它的 blob 挂在草稿的哪个字段，按票 10 的模型对齐。
    editArray: 'images',
    editItem: (draft) => ({ id: draft.id, path: ui.blobArg(draft.blobId) }),
  },
];

const state = {
  file: null, // { name, size }
  blobId: null, // 源 blob（宿主那边 2 小时 TTL）；另存产出文件之后源换成 state.path
  path: null, // 源的磁盘路径（另存之后）；与 blobId 二者只有一个非空（见 setSource）
  doc: null, // inspect 的返回
  expired: false, // 源 blob 已经被宿主清掉：不再发必然失败的调用
  page: 0,
  renders: new Map(), // page → { status: 'loading' | 'ready' | 'error', src?, error?, dpi }
  selected: null, // { kind, id } —— 只记当前页上的对象
  busy: false,
  // 编辑栏上的临时状态（不进草稿）：粗体开关是否点亮、颜色选择器是否动过。
  boldOn: false,
  colorTouched: false,
  // 草稿（只在内存），三种形状；上一轮提交失败时多一个 `errors: [原因…]`（标红用）：
  //   文字行 { kind: 'line', id, page, item, text?, font_size?, color?, weight? }
  //   字段   { kind: 'field', id, page, item, value }          // text/choice 字符串、checkbox 布尔
  //   图片   { kind: 'image', id, page, item, blobId, fileName }
  // 文字行的每个字段只在改过时才存在（undefined = 没改）；字段与图片各只有一个值，改过才有草稿。
  drafts: [],
  // 上一轮提交失败的三处落点：草稿级的挂在各条 `draft.errors` 上（草稿清单 / 叠框 / 对象清单标红），
  // 结构化的但对不上草稿的进 `unmappedErrors`（页面顶部兜底列出），整批级的纯文本原因
  // （参数校验 / 目标已存在 / 源过期…）进 `fatalError`（只由结论那行小字说，不进顶部列表）。
  unmappedErrors: [],
  fatalError: null,
  // 结论那行小字是不是「按失败落点算出来的」：是的话，用户改 / 移除草稿时要跟着重算。
  noteIsFailure: false,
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
 * 宿主的报错是不是「这个 blob 取不到」（2 小时 TTL 过期 / 被清）。
 * 认它一次，两处用：`explain` 给出「请重新上传」，以及把源标成失效、不再发必然失败的调用。
 */
function isExpiredError(message) {
  const text = String(message || '');
  return /blob/i.test(text) && /not found|expired|过期/i.test(text);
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
  if (isExpiredError(text)) {
    return EXPIRED_NOTE;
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
  setSource({});
  state.file = null;
  state.expired = false;
  state.page = 0;
  state.drafts = [];
  clearDraftErrors();
  closeAllBars();
  clearCommitResult();
  forgetDoc();
  paintErrorMarks();
}

/** 换源：上传 / 保存产物是 blob，另存产物是磁盘路径 —— 两者只有一个非空。 */
function setSource({ blob = null, path = null } = {}) {
  state.blobId = blob;
  state.path = path;
}

/**
 * 当前源的 `path` 入参：上传来的源是 blob（`ui.blobArg(id)`），另存产出的文件是磁盘路径。
 * inspect / render / edit 都从这里取，切源之后三处自动跟着走。
 */
function sourceArg() {
  return state.blobId ? ui.blobArg(state.blobId) : state.path;
}

/** 读一次 `inspect`，把快照放进 state；文件大小跟着快照里的 `bytes` 走。 */
async function loadSnapshot() {
  if (!sourceUsable()) throw new Error(EXPIRED_NOTE);
  const text = await ui.invoke(
    'inspect',
    { path: sourceArg() },
    { timeoutMs: CALL_TIMEOUT_MS },
  );
  const failure = failureOf(text);
  if (failure) throw new Error(failure.message || text);
  state.doc = JSON.parse(text);
  // 新快照 → 旧的渲染缓存整份作废（按新源重新渲染当前页）。
  state.renders = new Map();
  if (state.file) state.file.size = state.doc.bytes ?? state.file.size;
}

/** 把当前快照从页面上忘掉（内容清空，但源还留着）：读不回来的时候用。 */
function forgetDoc() {
  state.doc = null;
  state.renders = new Map();
  state.selected = null;
  closeAllBars();
  paintDoc();
  paintPage();
  paintDrafts();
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
    setSource({ blob: meta.id });
    setStatus('读取文档结构…');
    await loadSnapshot();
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
  const args = { path: sourceArg(), page };
  if (dpi !== DEFAULT_DPI) args.dpi = dpi;
  const result = await ui.invokeResult('render', args, { timeoutMs: CALL_TIMEOUT_MS });
  if (result.isError) throw new Error(result.text || 'render 失败');
  const failure = failureOf(result.text);
  if (failure) throw new Error(failure.message || 'render 失败');
  const id = result.structuredContent && result.structuredContent.$blob;
  if (!id) throw new Error('render 没有返回 $blob：' + result.text);
  return ui.blobUrl(id);
}

/** 翻到第 page 页：渲染过的页直接用缓存，没渲染过才发一次 render；换页清掉选中态与编辑器。 */
async function showPage(page) {
  const pages = state.doc ? state.doc.pages : [];
  if (!pages.length) return;
  const next = Math.min(Math.max(0, page), pages.length - 1);
  if (next !== state.page) {
    state.selected = null;
    closeAllBars();
  }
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
  if (!sourceUsable()) {
    // 源已经失效：再发 render 只会再失败一次，直接说原因。
    entry.status = 'error';
    entry.error = EXPIRED_NOTE;
  } else {
    try {
      entry.src = await renderPage(page, dpi);
      entry.status = 'ready';
    } catch (error) {
      entry.status = 'error';
      entry.error = errorText(error);
      if (isExpiredError(entry.error)) markSourceExpired();
    }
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
  if (!state.selected) return null;
  return findOnPage(state.selected.kind, state.selected.id);
}

function select(kind, id) {
  state.selected = { kind, id };
  paintStage();
  paintLists();
  paintSelection();
  // 按对象类型打开对应的编辑块；不可改的对象就把编辑块收掉，
  // 别让上一次的行 / 字段留在那儿能被「记入」。
  const found = selectedObject();
  if (found) openBarFor(found);
  else closeAllBars();
}

/** 按对象类型打开对应的编辑块：文字行 / 表单字段 / 图片替换（先全收掉，只留这一块）。 */
function openBarFor(found) {
  hideAllBars();
  const kind = found.group.kind;
  if (kind === 'line') openLineBar(found);
  else if (kind === 'field') openFieldBar(found);
  else openImageBar(found);
}

function clearSelection() {
  if (!state.selected) return;
  state.selected = null;
  paintStage();
  paintLists();
  paintSelection();
  closeAllBars();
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
  paintWriteRootWarn();
  paintSaveControls();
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
    box.className = `box ${kind}` + markSuffix(kind, item.id);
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
        row.className = 'row' + markSuffix(group.kind, item.id);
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

/** CJK 字符：宽度大约 1em（与插件侧 `is_cjk` 同一套区段）。 */
const CJK_CHAR = /[\u1100-\u11ff\u2e80-\u302f\u3040-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uac00-\ud7af\uf900-\ufaff\uff00-\uff60]/;

/** 标准 14 字体（粗体变体也算）：插件 `bold_variant` 的同一张表，只有这些字体能加粗。 */
function isStandard14(font) {
  return typeof font === 'string' && STANDARD_14.includes(font);
}

/**
 * 一段文字在给定字号下的宽度估算（pt）。页面没有字体度量，只能 CJK 按 1em、
 * 其余按 0.5em —— 只用来看会不会溢出行宽，不当精确值。
 */
function estimateWidth(text, fontSize) {
  let em = 0;
  for (const ch of text) em += CJK_CHAR.test(ch) ? 1 : 0.5;
  return em * fontSize;
}

/** 这一行可用的行宽（pt）：与插件缺省同口径 —— 页宽 − 2 × 本行起点 x（取不到就 null）。 */
function lineWidthOf(draft) {
  const page = pageOf(draft.page);
  const x = Array.isArray(draft.item.bbox) ? draft.item.bbox[0] : NaN;
  if (!page || !(page.width > 0) || !Number.isFinite(x)) return null;
  return page.width - 2 * x;
}

/** 这条草稿有没有样式改动（字号 / 颜色 / 粗体）。草稿里每个字段都只在改过时才存在。 */
function hasStyleChange(draft) {
  return draft.font_size !== undefined || draft.color !== undefined || draft.weight !== undefined;
}

/**
 * 这条草稿会不会把内容改到需要重排：文字变了、且按**原字号**估算的宽度超出行宽
 * （插件测重排用的也是原字号）。拿不到行宽时判「不会」——不拿猜的去拦人。
 */
function mayNeedReflow(draft) {
  if (draft.kind !== 'line' || draft.text === undefined) return false;
  const width = lineWidthOf(draft);
  if (width === null) return false;
  const size = draft.item.font_size ?? 12;
  return estimateWidth(draft.text, size) > width;
}

/**
 * 预检：同一条草稿里既有样式改动、又有会把内容改到需要重排的改动 → 标红。
 * 插件侧确实会把这种条目整批打回（重排成多行后样式定位不到），所以要在这里拦下。
 */
function preflight(draft) {
  if (!hasStyleChange(draft) || !mayNeedReflow(draft)) return '';
  return '这一行既有样式改动、又有要重排的内容改动：请拆成两次提交（先改样式，再改文字）。';
}

/** 草稿改成什么了（草稿清单那一行的一句摘要）。 */
function draftSummary(draft) {
  if (draft.kind === 'field') {
    return `${fieldDisplay(draft.item, draft.item.value)} → ${fieldDisplay(draft.item, draft.value)}`;
  }
  if (draft.kind === 'image') return `换成 ${draft.fileName}（保持原位置与尺寸）`;
  if (draft.kind !== 'line') return '';
  const parts = [];
  if (draft.text !== undefined) {
    parts.push(`「${clip(draft.item.text ?? '', 14)}」→「${clip(draft.text, 14)}」`);
  }
  if (draft.font_size !== undefined) {
    parts.push(`字号 ${draft.item.font_size ?? '?'} → ${draft.font_size}`);
  }
  if (draft.color !== undefined) parts.push(`颜色 ${draft.color}`);
  if (draft.weight !== undefined) parts.push('加粗');
  return parts.join(' · ');
}

function draftOf(kind, id) {
  return state.drafts.find((d) => d.kind === kind && d.id === id) || null;
}

/**
 * 记一条草稿：同 kind + id 已有就原地改（改主意 = 原地改，不新开一条），没有才新建；
 * 顺手刷新草稿清单 / 标红并说一句。`note` 是接在「已记进草稿：<id>」后面的补充。
 */
function putDraft(kind, item, payload, note = '') {
  const existing = draftOf(kind, item.id);
  if (existing) {
    Object.assign(existing, payload);
    delete existing.errors; // 改过了：上一轮的标红作废（再提交会重新判）
  } else {
    state.drafts.push({ kind, id: item.id, page: state.page, item, ...payload });
  }
  paintErrorMarks();
  refreshFailureNote();
  setStatus(`已记进草稿：${item.id}${note}`);
}

/** 按 kind + id 在当前页上找对象：`{ group, item }`，找不到是 null。 */
function findOnPage(kind, id) {
  const page = pageOf(state.page);
  if (!page) return null;
  const group = OBJECT_KINDS.find((entry) => entry.kind === kind);
  if (!group) return null;
  const item = objectsOf(page, group.field).find((it) => it.id === id);
  return item ? { group, item } : null;
}

function removeDraft(draft) {
  state.drafts = state.drafts.filter((d) => d !== draft);
  paintErrorMarks();
  refreshFailureNote();
  // 移除的正好是当前选中的对象 → 编辑块也要跟着回到「还没草稿」的样子。
  const found = selectedObject();
  if (found && found.group.kind === draft.kind && found.item.id === draft.id) openBarFor(found);
  setStatus(`已移除草稿：${draft.id}`);
}

function paintDrafts() {
  const host = $('draft-list');
  const empty = $('drafts-empty');
  if (!host) return;
  host.textContent = '';
  const drafts = state.drafts;
  $('drafts-count').textContent = drafts.length ? `${drafts.length} 条` : '';
  if (!drafts.length) {
    empty.hidden = false;
    return;
  }
  empty.hidden = true;
  // 按页分组显示（一页一个分组头）以便核对。
  const groups = new Map();
  for (const draft of drafts) {
    if (!groups.has(draft.page)) groups.set(draft.page, []);
    groups.get(draft.page).push(draft);
  }
  for (const [p, items] of groups) {
    const head = document.createElement('p');
    head.className = 'group-head';
    head.textContent = `第 ${p + 1} 页 · ${items.length} 条`;
    host.append(head);
    for (const draft of items) host.append(draftRow(draft));
  }
}

/** 一条草稿：点它跳到那一页并选中那个对象（原地改），右边是单独移除；
 *  预检不过时下面多一行标红，上一轮提交失败的落点也逐条贴在下面（红字）。 */
function draftRow(draft) {
  const row = document.createElement('div');
  const errors = draft.errors || [];
  row.className = 'draft-row' + (errors.length ? ' bad' : '');
  row.dataset.kind = draft.kind;
  row.dataset.id = draft.id;

  const group = OBJECT_KINDS.find((entry) => entry.kind === draft.kind);
  const open = document.createElement('button');
  open.type = 'button';
  open.className = 'draft-open';
  const label = document.createElement('span');
  label.className = 'draft-label';
  label.textContent = `${group ? group.label : draft.kind} ${draft.id}`;
  const summary = document.createElement('span');
  summary.className = 'draft-summary';
  summary.textContent = draftSummary(draft);
  open.append(label, summary);
  open.addEventListener('click', () => focusDraft(draft));
  row.append(open);

  const remove = document.createElement('button');
  remove.type = 'button';
  remove.className = 'draft-remove';
  remove.textContent = '移除';
  remove.addEventListener('click', () => removeDraft(draft));
  row.append(remove);

  const why = preflight(draft);
  if (why) {
    const whyEl = document.createElement('span');
    whyEl.className = 'draft-why';
    whyEl.textContent = why;
    row.append(whyEl);
  }
  // 上一轮提交失败时插件给的原因：逐条贴在那一行下面，草稿内容原样留着，改完能再提交。
  for (const message of errors) {
    const err = document.createElement('span');
    err.className = 'draft-error';
    err.textContent = message;
    row.append(err);
  }
  return row;
}

/** 原地改一条草稿：跳到它那一页、选中那个对象；编辑栏会回填草稿里的值。 */
async function focusDraft(draft) {
  if (draft.page !== state.page) await showPage(draft.page);
  select(draft.kind, draft.id);
}

/* ---- 提交失败按项标红（票 12） ---------------------------------------- */

/**
 * 这次调用的结果文本是不是插件说「它失败了」的信封（`{"ok":false,…}`）。
 * 插件的失败是一次**结果**（hook 契约里 stdout 原文就是结果，非零退出只回退出码、原因只进
 * `-hooks.log`），所以失败原因在这里认，不靠宿主拼的错误文本。
 */
function failureOf(text) {
  try {
    const parsed = JSON.parse(String(text ?? ''));
    if (parsed && parsed.ok === false) return parsed;
  } catch (error) {
    // 不是 JSON：那就是别的结果（inspect 的快照、$blobPath 对象、纯文本）。
  }
  return null;
}

/**
 * `edit` 失败的文本 → `{ structured, errors }`：插件把**逐项**失败包成
 * `{"ok":false,"errors":[{message, kind, index, id?}]}`，其中 `kind` 是入参数组名（`edits` / `fields` /
 * `images`）、`index` 是那一组里的下标（0 起）。`{"ok":false,"message":"…"}` 与纯文本是**整批级**失败
 * （参数校验 / 目标已存在 / 源过期）：它本来就不属于任何一条草稿，只由结论那行小字说原因，
 * 不进顶部那排「对不上草稿项」。
 */
function parseCommitErrors(message) {
  const text = String(message ?? '').trim();
  // 信封外面可能还包着宿主的话（宿主把这次调用算失败时是 `the hook exited exit code: 1: {…}`，
  // 通道形态的 `isError` 也会把错误文本原样带回来），所以先按整段解析，不行再把 `{…}` 切出来试。
  const candidates = [text];
  const start = text.indexOf('{');
  const end = text.lastIndexOf('}');
  if (start >= 0 && end > start) candidates.push(text.slice(start, end + 1));
  for (const candidate of candidates) {
    let parsed = null;
    try {
      parsed = JSON.parse(candidate);
    } catch (error) {
      // 这一段不是 JSON：接着试下一段，都不成就是整批级失败（走下面的分支）。
    }
    if (!parsed || typeof parsed !== 'object') continue;
    if (Array.isArray(parsed.errors) && parsed.errors.length) {
      return {
        structured: true,
        errors: parsed.errors.map((raw) => ({
          kind: typeof raw?.kind === 'string' ? raw.kind : null,
          index: Number.isInteger(raw?.index) ? raw.index : null,
          id: typeof raw?.id === 'string' ? raw.id : null,
          // 用户看到的每一处原因都过同一条 `explain`（机器短语 → 人话），免得顶部是原文、结论是译文。
          message: explain(String(raw?.message ?? '（插件没给原因）')),
        })),
      };
    }
    if (typeof parsed.message === 'string' && parsed.message) {
      return batchFailure(parsed.message);
    }
  }
  return batchFailure(text);
}

/** 整批级失败：一句话，不属于任何一条草稿。 */
function batchFailure(message) {
  return {
    structured: false,
    errors: [{ kind: null, index: null, id: null, message: explain(message || '未知错误') }],
  };
}

/**
 * 一条结构化错误指的是哪条草稿。`kind` 是入参数组名，`index` 是**提交时**那一组的顺序 ——
 * 所以必须拿提交那一刻的快照（`submitted`）来对，不能拿现在的草稿顺序（用户可能已经改过草稿）。
 * `id` 只用来交叉核对：下标那条对得上就用它，对不上（或没有下标）就按 id 在这一组里找。
 */
function draftForError(error, submitted) {
  if (!error.kind || !submitted) return null;
  const group = OBJECT_KINDS.find((entry) => entry.editArray === error.kind);
  const drafts = submitted[error.kind];
  if (!group || !Array.isArray(drafts)) return null;
  const byIndex = Number.isInteger(error.index) ? drafts[error.index] : null;
  if (byIndex && (!error.id || byIndex.id === error.id)) return byIndex;
  return error.id ? drafts.find((draft) => draft.id === error.id) || null : null;
}

/** 这条草稿是不是上一轮失败的落点：草稿清单、叠框与对象清单三处都要标红。 */
function hasDraftError(kind, id) {
  const draft = draftOf(kind, id);
  return Boolean(draft && draft.errors && draft.errors.length);
}

/** 叠框与对象清单共用的 class 后缀：选中 `on`、上一轮失败 `bad`（两处都只在这里拼）。 */
function markSuffix(kind, id) {
  return (isSelected(kind, id) ? ' on' : '') + (hasDraftError(kind, id) ? ' bad' : '');
}

/** 清掉上一轮的失败落点（草稿内容不动）：草稿级 + 顶部兜底 + 整批级那句。只改状态，不画。 */
function clearDraftErrors() {
  for (const draft of state.drafts) delete draft.errors;
  state.unmappedErrors = [];
  state.fatalError = null;
}

/** 重画一遍失败标红：草稿清单、顶部兜底、叠框与对象清单。 */
function paintErrorMarks() {
  paintDrafts();
  paintUnmappedErrors();
  paintStage();
  paintLists();
}

/** 顶部兜底错误区：结构化但对不上任何草稿项的那些，照原样列出来，一条都不丢。 */
function paintUnmappedErrors() {
  const box = $('commit-errors');
  if (!box) return;
  const list = state.unmappedErrors;
  box.textContent = '';
  box.hidden = !list.length;
  if (!list.length) return;
  const head = document.createElement('strong');
  head.textContent = `这 ${list.length} 条错误对不上任何草稿项（照原样列在这里）：`;
  box.append(head);
  const items = document.createElement('ul');
  for (const text of list) {
    const item = document.createElement('li');
    item.textContent = text;
    items.append(item);
  }
  box.append(items);
}

/**
 * 把一轮失败落到草稿上：能指回草稿项的挂成 `draft.errors`（标红到那一行），
 * 对不上的进 `state.unmappedErrors`（页面顶部兜底），整批级的进 `state.fatalError`（结论那行小字）。
 */
function placeCommitErrors(parsed, submitted) {
  clearDraftErrors();
  if (!parsed.structured) {
    state.fatalError = parsed.errors[0].message;
    paintErrorMarks();
    return;
  }
  const unmapped = [];
  for (const error of parsed.errors) {
    const draft = draftForError(error, submitted);
    // 提交时那条草稿还在吗？飞行中点「移除」会把它删掉 —— 那就退回兜底，别静默丢。
    if (draft && state.drafts.includes(draft)) {
      if (!draft.errors) draft.errors = [];
      draft.errors.push(error.message);
    } else {
      unmapped.push(error.message);
    }
  }
  state.unmappedErrors = unmapped;
  paintErrorMarks();
}

/** 失败结论那行小字：按**现在**还挂着的落点算 —— 用户改掉 / 移除一条草稿，计数就少一条。 */
function failureNoteOf() {
  if (state.fatalError) return state.fatalError;
  const marked = state.drafts.reduce(
    (n, draft) => n + ((draft.errors && draft.errors.length) || 0),
    0,
  );
  const unmapped = state.unmappedErrors.length;
  if (!marked && !unmapped) {
    return '上一轮的失败标红已经清掉了（改过 / 移除过那几条草稿）：再提交会重新判。';
  }
  if (!unmapped) return `${marked} 条失败都标红在草稿清单里了。`;
  if (!marked) return `${unmapped} 条失败都对不上草稿项：见页面顶部。`;
  return `${marked + unmapped} 条失败：${marked} 条标红在草稿清单里，${unmapped} 条见页面顶部。`;
}

/** 用户改 / 移除了上一轮带红的草稿：结论那行小字跟着还挂着的标红重算，别停在一句过时的话上。 */
function refreshFailureNote() {
  if (!state.noteIsFailure) return;
  const note = $('save-result').querySelector('.save-note');
  if (note) note.textContent = failureNoteOf();
}

/* ---- 保存与另存（一次 edit 提交全部草稿） ------------------------------ */

/** 插件配的 write_root（`inspect` 回显；`null` = 未配置）。只从快照读一份，不另存副本。 */
function writeRootOf() {
  return (state.doc && state.doc.write_root) || null;
}

/** `write_root` 未配置时顶部显式提示「另存可写到任意路径」；配了就不提，别制造噪音。
 *  顺手改「另存路径」的占位文案：没有 write_root 就没有默认落点，留空是不行的。 */
function paintWriteRootWarn() {
  const box = $('write-root-warn');
  const warn = Boolean(state.doc) && !writeRootOf();
  box.hidden = !warn;
  box.textContent = warn ? '插件的 write_root 未配置：另存可写到任意路径（没有边界保护）。' : '';
  $('save-path').placeholder = warn
    ? '必须填一个路径（write_root 未配置，没有默认落点）'
    : '留空 = write_root 下的原文件名';
}

/** 两个提交按钮能不能点：要有文档、不在忙、源没过期。 */
function paintSaveControls() {
  const usable = Boolean(state.doc) && !state.busy && !state.expired;
  $('btn-save').disabled = !usable;
  $('btn-save-as').disabled = !usable;
}

/** 源还能不能发调用 —— blob 已经被宿主清掉就别再发必然失败的请求，只说原因。 */
function sourceUsable() {
  if (!state.expired) return true;
  setNotice(EXPIRED_NOTE);
  return false;
}

function clearCommitResult() {
  const line = $('save-result');
  line.hidden = true;
  line.textContent = '';
  line.className = 'save-result';
  const warnings = $('save-warnings');
  warnings.hidden = true;
  warnings.textContent = '';
  state.noteIsFailure = false;
}

/** 提交结果区：一句结论 + 可选的小字说明（计数 / 约束）+ 降级提示 `warnings`。 */
function showCommitResult(tone, line, note, warnings) {
  clearCommitResult();
  const box = $('save-result');
  box.hidden = false;
  box.className = 'save-result ' + tone;
  box.textContent = line;
  if (note) {
    const span = document.createElement('span');
    span.className = 'save-note';
    span.textContent = note;
    box.append(span);
  }
  if (Array.isArray(warnings) && warnings.length) {
    const list = $('save-warnings');
    list.hidden = false;
    for (const text of warnings) {
      const item = document.createElement('li');
      item.textContent = text;
      list.append(item);
    }
  }
}

/**
 * 草稿 → `edit` 的入参：每种对象进哪个数组、这一条怎么拼，都写在 `OBJECT_KINDS` 上。
 * 同时返回**提交快照**（`submitted[kind] = [草稿…]`，顺序就是入参数组里的顺序）——
 * 失败回来时按 `kind` + `index` 指回草稿项，靠的就是这份快照。
 */
function draftArgs(drafts) {
  const args = {};
  const submitted = {};
  for (const draft of drafts) {
    const group = OBJECT_KINDS.find((entry) => entry.kind === draft.kind);
    if (!group) continue;
    if (!args[group.editArray]) args[group.editArray] = [];
    args[group.editArray].push(group.editItem(draft));
    if (!submitted[group.editArray]) submitted[group.editArray] = [];
    submitted[group.editArray].push(draft);
  }
  return { args, submitted };
}

/** 一个路径的最后一段（下载文件名 / 另存之后的文件名）。 */
function baseName(raw) {
  return (
    String(raw || '')
      .split(/[\\/]/)
      .filter(Boolean)
      .pop() || 'edited.pdf'
  );
}

/** 源 blob 已经被宿主清掉（2h TTL）：之后不再发必然失败的调用，直接让用户重新上传。 */
function markSourceExpired() {
  if (state.expired) return;
  state.expired = true;
  setNotice(EXPIRED_NOTE);
  setStatus('');
  paintSaveControls();
}

/** `edit` 失败（`isError`，或结果里的 `{"ok":false,…}`）：插件整批不写盘 —— 源不变、草稿不动，
 *  只把原因说出来。结构化的 `errors[]` 按 `kind` + 下标指回草稿项标红；对不上的列在页面顶部，不静默丢。 */
function failCommit(message, submitted) {
  if (isExpiredError(message)) markSourceExpired();
  placeCommitErrors(parseCommitErrors(message), submitted);
  showCommitResult(
    'bad',
    '提交失败：没有写入任何文件，源与草稿都没动。',
    failureNoteOf(),
  );
  state.noteIsFailure = true; // 这行小字是按失败落点算的：用户改 / 移除草稿时要跟着重算
  setStatus('提交失败：没有写入任何文件（草稿还在）。', 'bad');
}

/**
 * `edit` 已经返回成功，但页面没能把结果接上（解析 / 下载出错）。
 * 这时**不能**说「没有写入任何文件」—— 插件那边可能已经写盘 / 产出了 blob。
 */
function commitUnfinished(message) {
  clearDraftErrors();
  paintErrorMarks();
  showCommitResult(
    'bad',
    '提交已经返回成功，但页面没能把结果接上：草稿还在，源仍是提交前那份。',
    explain(message),
  );
  setStatus('提交返回成功，但页面接结果时出错：源与草稿都没切过去。', 'bad');
}

/** 页面上先拦一道：有草稿过不了预检、或没有草稿可提交时，说明原因并且不发调用。 */
function commitBlocker(mode) {
  const blocked = state.drafts.filter((draft) => preflight(draft));
  if (blocked.length) {
    return `有 ${blocked.length} 条草稿过不了预检：请按草稿清单里的红字拆成两次提交。`;
  }
  if (!state.drafts.length) {
    return '还没有改动可提交：草稿清单是空的 —— 先在右侧改一处文字或字段（没改、改回原值都不攒草稿）。';
  }
  if (mode === 'save-as') {
    const rel = $('save-path').value.trim();
    // 没有 write_root 就没有「默认落点」：留空时插件只能把产物指回源文件自己（那份已存在 → 报错），
    // 所以在页面上先拦下来说清楚，别把一个看不懂的失败丢回给用户。
    if (!rel && !writeRootOf()) {
      return '插件的 write_root 未配置：另存要填一个路径（没有 write_root 就没有默认落点）。';
    }
    if (!rel && state.path) {
      // 源已经是 write_root 下那份文件：out 留空会指回它自己（要么覆盖自己，要么报「目标已存在」）。
      return '源已经是 write_root 下那份文件：另存请填一个新的相对路径。';
    }
  }
  return '';
}

/**
 * 提交一次 `edit`：`save` = 保存（`output: "blob"` + 下载），`save-as` = 另存
 * （`output: "file"` + `out` 填 write_root 相对路径）。成功才切源、清草稿、重新 inspect +
 * 渲染；`isError` 或结果里的 `{"ok":false,…}` 时源与草稿原样保留。
 */
async function commit(mode) {
  if (state.busy || !state.doc || !sourceUsable()) return;
  // 右侧改了还留在输入框里、没点「记入草稿」的那一处，提交前先收编成草稿 —— 改了字直接点
  // 保存不该白改，也不该只回一句「没有改动」。
  adoptPendingInput();
  const blocked = commitBlocker(mode);
  if (blocked) {
    showCommitResult('bad', blocked, '');
    setStatus(blocked, 'bad');
    return;
  }
  const { args: draftLists, submitted: submittedDrafts } = draftArgs(state.drafts);
  const args = { path: sourceArg(), ...draftLists };
  // 保存走 blob 模式（产物作为 $blob 交回，页面 downloadBlob）；另存走 file 模式（写 write_root）。
  args.output = mode === 'save' ? 'blob' : 'file';
  if (mode === 'save-as') {
    const rel = $('save-path').value.trim();
    if (rel) args.out = rel;
    // 源是刚上传的 blob 时，插件拿到的只是宿主落出来的一份临时副本（名字是内容哈希）——
    // 认不出原文件名，所以「留空 = 原文件名」这一步在页面上补成显式的 out。
    else if (state.blobId && state.file) args.out = state.file.name;
    if ($('save-overwrite').checked) args.overwrite = true;
  }
  const draftCount = state.drafts.length;
  setBusy(true);
  setStatus(mode === 'save' ? '提交草稿并生成下载…' : '提交草稿并另存…');
  try {
    const result = await ui.invokeResult('edit', args, { timeoutMs: CALL_TIMEOUT_MS });
    if (result.isError) {
      failCommit(result.text || 'edit 失败', submittedDrafts);
      return;
    }
    // 插件自己的失败也是一次**结果**（`{"ok":false,…}`，退出 0）：宿主的失败文本只有退出码，
    // 原因在结果里 —— 先认这个信封，再走成功收尾。
    if (failureOf(result.text)) {
      failCommit(result.text, submittedDrafts);
      return;
    }
    const outcome =
      mode === 'save' ? await finishSave(result, draftCount) : await finishSaveAs(result);
    await afterCommit();
    showCommitResult('ok', outcome.line, outcome.note, outcome.warnings);
  } catch (error) {
    commitUnfinished(errorText(error));
  } finally {
    setBusy(false);
  }
}

/** 保存的收尾：下载产物，并把源换成那个 blob（下一次保存不会把旧草稿重放一遍）。 */
async function finishSave(result, draftCount) {
  const id = result.structuredContent && result.structuredContent.$blob;
  if (!id) throw new Error('edit 的返回里没有 $blob：' + result.text);
  const name = baseName(state.file && state.file.name);
  await ui.downloadBlob(id, { filename: name });
  setSource({ blob: id });
  return {
    line: `已提交 ${draftCount} 条草稿并下载 ${name}，源已换成刚产出的文件。`,
    note: '保存走 output:"blob"：插件的返回里带不出 edits / fields / images 计数与 warnings，要看计数请用「另存」。',
    warnings: [],
  };
}

/** 另存的收尾：源换成 write_root 下那份文件（能不能读回来取决于 read_root 覆不覆盖它）。 */
async function finishSaveAs(result) {
  const payload = JSON.parse(result.text);
  setSource({ path: payload.out });
  state.file = { name: baseName(payload.out), size: null };
  return {
    line: `已另存到 ${payload.out}，源已换成这个文件。`,
    note: `本次提交：文字改写 ${payload.edits} 处 · 字段 ${payload.fields} 个 · 图片 ${payload.images} 张`,
    warnings: payload.warnings || [],
  };
}

/** 提交成功之后：清草稿、收掉选中与编辑器，按新源重新 inspect + 渲染。 */
async function afterCommit() {
  clearDraftErrors(); // 提交成功：上一轮的标红作废
  state.drafts = [];
  state.selected = null;
  closeAllBars();
  paintErrorMarks();
  await reloadDoc();
  setStatus('提交成功：草稿已清空，视图按新快照刷新。', 'ok');
}

/** 源变了之后重新 `inspect`：取新快照，渲染缓存整份作废（按新源重新渲染当前页）。 */
async function reloadDoc() {
  try {
    await loadSnapshot();
    paintDoc();
    const page = Math.min(state.page, Math.max(0, state.doc.pages.length - 1));
    await showPage(page);
  } catch (error) {
    // 另存出来的那份文件能不能读回来，取决于 read_root 覆不覆盖 write_root。
    forgetDoc();
    closeAllBars();
    setNotice(
      `提交成功，但新产物读不回来：${explain(errorText(error))}` +
        '（另存出来的文件要能被 inspect 读到，read_root 得覆盖 write_root）。',
    );
  }
}

/* ---- 启动 ------------------------------------------------------------- */

function setBusy(busy) {
  state.busy = busy;
  $('drop').classList.toggle('busy', busy);
  paintSaveControls();
}

/* ---- 文字行编辑器（在「选中对象」卡里） -------------------------------- */

/** 把粗体开关画成当前状态：不是标准 14 的字体就禁用，并在旁边写明原因。 */
function paintBoldControl(item) {
  const canBold = isStandard14(item.font);
  const button = $('edit-bold');
  const note = $('edit-bold-note');
  button.disabled = !canBold;
  button.classList.toggle('on', canBold && state.boldOn);
  button.textContent = state.boldOn ? '已粗体' : '粗体';
  note.hidden = canBold;
  note.textContent = canBold
    ? ''
    : `字体 ${item.font || '（未知）'} 不是标准 14：不能加粗（插件只认标准 14 的粗体变体）`;
}

/** 打开文字行编辑器：预填当前值；这条已经有草稿就回填草稿里的值（改主意就是原地改）。 */
function openLineBar(found) {
  const { group, item } = found;
  const draft = draftOf(group.kind, item.id);
  $('editbar').hidden = false;
  $('editbar-target').textContent = `${group.label} ${item.id}`;
  $('editbar-text').value = draft?.text ?? item.text ?? '';
  const size = draft?.font_size ?? item.font_size;
  $('edit-font-size').value = typeof size === 'number' ? size : '';
  $('edit-color').value = draft?.color ?? DEFAULT_COLOR;
  state.colorTouched = draft?.color !== undefined;
  state.boldOn = draft?.weight === 'bold';
  paintBoldControl(item);
}

/** 三块编辑块（文字行 / 字段 / 图片）：收的时候一起收，别再各写一遍。 */
const EDIT_BARS = ['editbar', 'fieldbar', 'imagebar'];

function hideAllBars() {
  for (const id of EDIT_BARS) $(id).hidden = true;
}

/** 关掉编辑块（三块都收），顺手把编辑栏上的临时状态清掉。 */
function closeAllBars() {
  hideAllBars();
  state.colorTouched = false;
  state.boldOn = false;
}

/**
 * 「记入草稿」：只把真改过的字段写进草稿（整行 text，不暴露 insert / delete）。
 * 全都改回原值 → 这条草稿删掉（等于撤销）；本来没草稿就什么都不建，不攒空条目。
 */
function applyEditBar() {
  const found = selectedObject();
  if (!found || found.group.kind !== 'line') return;
  const { item } = found;
  const sizeRaw = Number($('edit-font-size').value);
  const changes = {
    text: $('editbar-text').value !== (item.text ?? '') ? $('editbar-text').value : undefined,
    font_size:
      Number.isFinite(sizeRaw) && sizeRaw > 0 && sizeRaw !== item.font_size ? sizeRaw : undefined,
    color: state.colorTouched ? $('edit-color').value : undefined,
    weight: state.boldOn && isStandard14(item.font) ? 'bold' : undefined,
  };
  const existing = draftOf('line', item.id);
  if (Object.values(changes).every((v) => v === undefined)) {
    if (existing) removeDraft(existing);
    else setStatus('这一行没有改动，还没进草稿。');
    return;
  }
  putDraft('line', item, changes);
}

/* ---- 表单字段与图片替换（票 10，同样在「选中对象」卡里） ---------------- */

/** 插件能改写的三种字段：`row` 是控件那一行，`fill` 把当前值填进控件，`read` 从控件读值。 */
const FIELD_CONTROLS = {
  text: {
    row: 'field-row-text',
    fill: (item, draft) => {
      $('field-text').value = String((draft ? draft.value : item.value) ?? '');
    },
    read: () => $('field-text').value,
  },
  checkbox: {
    row: 'field-row-checkbox',
    fill: (item, draft) => {
      $('field-checkbox').checked = Boolean(draft ? draft.value : item.value);
    },
    read: () => $('field-checkbox').checked,
  },
  choice: {
    row: 'field-row-choice',
    fill: (item, draft) => fillChoiceOptions(item, draft),
    read: () => $('field-choice').value,
  },
};

/** 其余类型只读显示，并把原因写出来（不静默留个点不动的控件）。 */
const FIELD_READONLY_NOTE =
  'signature / unknown 这类字段不支持改写：插件只写 text / checkbox / choice 的 /V（勾选还写 /AS、下拉还写 /I）。';

/** 字段值的显示口径：下拉优先显示显示值（导出值不同时括在后面），其余照原样。 */
function fieldDisplay(item, value) {
  if (item && item.type === 'choice' && Array.isArray(item.options)) {
    const hit = item.options.find((option) => option.value === value);
    if (hit && hit.label && hit.label !== hit.value) return `${hit.label}（${hit.value}）`;
  }
  return fieldValue(value);
}

function setFieldNote(note) {
  const box = $('field-note');
  box.textContent = note || '';
  box.hidden = !note;
}

/**
 * 把下拉填成 inspect 回来的 `options`：只能从 `/Opt` 里选（不让人手填注定被打回的值）。
 * 返回候选个数 —— 0 表示这个字段没有 `/Opt`，没得选。
 */
function fillChoiceOptions(item, draft) {
  const picker = $('field-choice');
  picker.textContent = '';
  const options = Array.isArray(item.options) ? item.options : [];
  const current = draft ? draft.value : item.value;
  const matched = options.some((option) => option.value === current);
  if (!matched) {
    const none = document.createElement('option');
    none.value = '';
    none.textContent = options.length ? '（先选一个候选值）' : '（这个字段没有 /Opt）';
    none.disabled = true;
    none.selected = true;
    picker.append(none);
  }
  for (const option of options) {
    const el = document.createElement('option');
    el.value = option.value;
    el.textContent = option.label || option.value;
    picker.append(el);
  }
  picker.value = matched ? current : '';
  return options.length;
}

/** 打开表单字段编辑器：按 `type` 查 `FIELD_CONTROLS` 出控件；查不到的类型只说明不可编辑。 */
function openFieldBar(found) {
  const { group, item } = found;
  const draft = draftOf('field', item.id);
  const control = FIELD_CONTROLS[item.type] || null;
  $('fieldbar').hidden = false;
  $('fieldbar-target').textContent = `${group.label} ${group.summary(item)}`;
  for (const entry of Object.values(FIELD_CONTROLS)) $(entry.row).hidden = entry !== control;
  $('field-apply').hidden = !control;
  $('field-apply').disabled = false;
  setFieldNote(control ? '' : FIELD_READONLY_NOTE);
  if (!control) return;
  if (control.fill(item, draft) === 0) {
    setFieldNote('这个下拉字段没有 /Opt 候选值：没有可选项，改不了。');
    $('field-apply').disabled = true;
  }
}

/**
 * 「记入草稿」：值改回原值就删掉这条草稿（等于撤销），没改就不攒空条目。
 * 草稿的 `value` 就是 `edit` 的 `fields[].value`：文本 / 下拉是字符串，勾选框是布尔。
 */
function applyFieldBar() {
  const found = selectedObject();
  if (!found || found.group.kind !== 'field') return;
  const { item } = found;
  const control = FIELD_CONTROLS[item.type] || null;
  if (!control) {
    setStatus(FIELD_READONLY_NOTE);
    return;
  }
  const value = control.read();
  if (item.type === 'choice' && !value) {
    setStatus('先从下拉里选一个候选值（只能是这个字段 /Opt 里的项）。');
    return;
  }
  const existing = draftOf('field', item.id);
  if (value === item.value) {
    if (existing) removeDraft(existing);
    else setStatus('这个字段没有改动，还没进草稿。');
    return;
  }
  putDraft('field', item, { value });
}

/**
 * 把右侧编辑栏里**还没「记入草稿」**的输入收编成草稿：点「保存」/「另存」前先跑一遍。
 * 只在对应的编辑栏开着、且选中的确实是那一类对象时才动手 —— 用户改了字直接点保存，
 * 输入框里的东西就跟着进这次提交，而不是被丢掉再听一句「没有改动」。
 */
function adoptPendingInput() {
  const found = selectedObject();
  if (!found) return;
  const kind = found.group.kind;
  if (kind === 'line' && !$('editbar').hidden) applyEditBar();
  else if (kind === 'field' && !$('fieldbar').hidden) applyFieldBar();
}

function paintImageControls(draft) {
  $('image-remove').hidden = !draft;
  $('image-note').textContent = draft
    ? `已选新图：${draft.fileName}（提交时保持原位置与原显示尺寸）`
    : '上传新图替换：默认保持原位置与原显示尺寸（不提供拖框定位）。只收 PNG / JPEG。';
}

/** 打开图片替换：上传新图 → 草稿；位置与尺寸保持原样。 */
function openImageBar(found) {
  const { group, item } = found;
  $('imagebar').hidden = false;
  $('imagebar-target').textContent = `${group.label} ${group.summary(item)}`;
  $('image-file').value = '';
  paintImageControls(draftOf('image', item.id));
}

function isReplaceableImage(file) {
  if (!file) return false;
  if (['image/png', 'image/jpeg'].includes(file.type)) return true;
  return /\.(png|jpe?g)$/i.test(file.name || '');
}

/**
 * 选好新图 → 上传成宿主 blob → 草稿记 `blobId`（`edit` 的 `images[].path` 吃 `{$blob: id}`）。
 * 不给 `bbox`：这一版只做替换，位置与尺寸沿用原图。
 */
async function replaceImage(file) {
  if (state.busy) return;
  const found = selectedObject();
  if (!found || found.group.kind !== 'image') return;
  if (!isReplaceableImage(file)) {
    setStatus('替换用的新图只收 PNG / JPEG（插件解不了别的格式）。', 'bad');
    return;
  }
  setBusy(true);
  setStatus(`上传新图 ${file.name}…`);
  try {
    const meta = await ui.uploadBlob(file);
    putDraft('image', found.item, { blobId: meta.id, fileName: file.name }, ` 换成 ${file.name}`);
    paintImageControls(draftOf('image', found.item.id));
  } catch (error) {
    setStatus(`上传新图失败：${explain(errorText(error))}`, 'bad');
  } finally {
    setBusy(false);
  }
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

  // 文字行编辑器：粗体开关（只有标准 14 的行能点）/ 颜色动过没 / 记入草稿 / 取消。
  $('edit-bold').addEventListener('click', () => {
    const found = selectedObject();
    if (!found || found.group.kind !== 'line') return;
    state.boldOn = !state.boldOn;
    paintBoldControl(found.item);
  });
  $('edit-color').addEventListener('input', () => {
    state.colorTouched = true;
  });
  $('edit-apply').addEventListener('click', applyEditBar);
  $('edit-cancel').addEventListener('click', closeAllBars);
  // 输入框里按回车也算「记入草稿」：改完直接敲回车，不用再去点按钮。
  for (const id of ['editbar-text', 'edit-font-size']) {
    $(id).addEventListener('keydown', (event) => {
      if (event.key !== 'Enter') return;
      event.preventDefault();
      applyEditBar();
    });
  }
  $('field-text').addEventListener('keydown', (event) => {
    if (event.key !== 'Enter') return;
    event.preventDefault();
    applyFieldBar();
  });

  // 表单字段：按 type 出的控件（下拉只能是 options 里的项）→ 记入草稿 / 取消。
  $('field-apply').addEventListener('click', applyFieldBar);
  $('field-cancel').addEventListener('click', closeAllBars);
  // 图片替换：选好新图就上传成 blob 并记草稿；草稿可单独移除。
  $('image-file').addEventListener('change', (event) => {
    const file = event.target.files && event.target.files[0];
    if (file) replaceImage(file);
    event.target.value = '';
  });
  $('image-remove').addEventListener('click', () => {
    const found = selectedObject();
    if (!found || found.group.kind !== 'image') return;
    const draft = draftOf('image', found.item.id);
    if (draft) removeDraft(draft);
  });

  // 保存（下载）/ 另存（write_root 落盘）：都是一次 edit 把全部草稿提交。
  $('btn-save').addEventListener('click', () => commit('save'));
  $('btn-save-as').addEventListener('click', () => commit('save-as'));
}

function boot() {
  bind();
  paintDoc();
  paintPage();
  paintDrafts();
  setStatus('传一份 PDF 上来，页面按需渲染当前页；点渲染图上的框选中对象。');
}

boot();
